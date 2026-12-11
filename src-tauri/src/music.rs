//! The user's background music: a few tracks copied into `<workspace>/media/music` (story folders there are numbers,
//! so the name cannot collide), one of them selected for every export. The list is the folder itself; the selection and
//! the volume are rows of the `settings` table. How a track becomes the bed under a video is in `music_bed`.

use std::fs::OpenOptions;
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};

use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use tauri::State;

use crate::error::AppError;
use crate::{AppState, db, video};

const TRACK_SETTING: &str = "music_track";
const VOLUME_SETTING: &str = "music_volume";
const EXTENSIONS: [&str; 7] = ["mp3", "m4a", "aac", "wav", "flac", "ogg", "opus"];
/// The bytes cross from the UI as a JSON array, so the limit is kept moderate.
const MAX_TRACK_BYTES: usize = 50 * 1024 * 1024;
/// Keeps the stored name, with a number and an extension, within a file system's 255 bytes.
const MAX_STEM_BYTES: usize = 150;
const FALLBACK_STEM: &str = "track";

/// How loud the music is under the narration, which sits at -16 LUFS.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Volume {
    #[default]
    Quiet,
    Medium,
    Loud,
}

impl Volume {
    /// The integrated loudness the track is brought to.
    pub fn target_lufs(self) -> f64 {
        match self {
            Self::Quiet => -34.0,
            Self::Medium => -30.0,
            Self::Loud => -26.0,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Quiet => "quiet",
            Self::Medium => "medium",
            Self::Loud => "loud",
        }
    }

    fn from_name(name: &str) -> Option<Self> {
        [Self::Quiet, Self::Medium, Self::Loud]
            .into_iter()
            .find(|volume| volume.name() == name)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Track {
    /// The stored file name.
    pub id: String,
    pub name: String,
    pub path: String,
    /// `None` when ffprobe is missing or cannot read the file.
    pub seconds: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct MusicSettings {
    pub tracks: Vec<Track>,
    /// `None` means no music.
    pub selected: Option<String>,
    pub volume: Volume,
}

/// The music an export is to use.
#[derive(Debug, Clone, PartialEq)]
pub struct Chosen {
    pub path: PathBuf,
    pub name: String,
    pub volume: Volume,
}

fn music_dir(workspace: &Path) -> PathBuf {
    workspace.join("media").join("music")
}

fn extension_of(file_name: &str) -> Option<String> {
    Path::new(file_name)
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .filter(|e| EXTENSIONS.contains(&e.as_str()))
}

/// The name a track is stored under, without its extension: the last part of what was given, with only characters that
/// are safe in a path and in a URL. Letters of any alphabet stay.
fn safe_stem(file_name: &str) -> String {
    let base = file_name.rsplit(['/', '\\']).next().unwrap_or_default();
    let stem = base.rsplit_once('.').map_or(base, |(stem, _)| stem);
    let mut safe = String::new();
    for c in stem.chars() {
        // macOS may hand over decomposed names, where the accent of «й» is a character of its own.
        let allowed =
            c.is_alphanumeric() || ('\u{300}'..='\u{36f}').contains(&c) || " -_().,'".contains(c);
        let c = if allowed { c } else { '_' };
        if safe.len() + c.len_utf8() > MAX_STEM_BYTES {
            break;
        }
        safe.push(c);
    }
    let safe = safe.trim_matches([' ', '.']);
    if safe.is_empty() {
        FALLBACK_STEM.to_owned()
    } else {
        safe.to_owned()
    }
}

/// The stored tracks, by name; their lengths are not read here (see `with_lengths`).
fn tracks(workspace: &Path) -> Result<Vec<Track>, AppError> {
    let dir = music_dir(workspace);
    let failed = |e: std::io::Error| AppError::new(format!("cannot read {}: {e}", dir.display()));
    let entries = match std::fs::read_dir(&dir) {
        Ok(entries) => entries,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(failed(e)),
    };
    let mut tracks = Vec::new();
    for entry in entries {
        let entry = entry.map_err(failed)?;
        let Ok(id) = entry.file_name().into_string() else {
            continue;
        };
        let is_track = entry.file_type().map_err(failed)?.is_file()
            && !id.starts_with('.')
            && extension_of(&id).is_some();
        if is_track {
            let name = id.rsplit_once('.').map_or(id.as_str(), |(stem, _)| stem);
            tracks.push(Track {
                name: name.to_owned(),
                path: entry.path().display().to_string(),
                seconds: None,
                id,
            });
        }
    }
    tracks.sort_by(|a, b| (a.name.to_lowercase(), &a.id).cmp(&(b.name.to_lowercase(), &b.id)));
    Ok(tracks)
}

fn selected_id(conn: &Connection) -> Result<Option<String>, AppError> {
    Ok(db::get_setting(conn, TRACK_SETTING)?.filter(|id| !id.is_empty()))
}

fn volume(conn: &Connection) -> Result<Volume, AppError> {
    Ok(db::get_setting(conn, VOLUME_SETTING)?
        .and_then(|name| Volume::from_name(&name))
        .unwrap_or_default())
}

pub fn settings(conn: &Connection, workspace: &Path) -> Result<MusicSettings, AppError> {
    Ok(MusicSettings {
        tracks: tracks(workspace)?,
        selected: selected_id(conn)?,
        volume: volume(conn)?,
    })
}

/// The stored track of this id. Only a name found in the folder passes, so an id can never point outside it.
fn find(workspace: &Path, id: &str) -> Result<Track, AppError> {
    tracks(workspace)?
        .into_iter()
        .find(|track| track.id == id)
        .ok_or_else(|| AppError::new("there is no such music track"))
}

/// Copies the bytes, unchanged, under a name no stored track has.
fn store(workspace: &Path, file_name: &str, bytes: &[u8]) -> Result<String, AppError> {
    let extension = extension_of(file_name).ok_or_else(|| {
        AppError::new(format!(
            "the music must be an audio file: {}",
            EXTENSIONS.join(", ")
        ))
    })?;
    if bytes.is_empty() || bytes.len() > MAX_TRACK_BYTES {
        return Err(AppError::new("the music file must be 1 byte to 50 MB"));
    }
    let dir = music_dir(workspace);
    std::fs::create_dir_all(&dir)
        .map_err(|e| AppError::new(format!("cannot create {}: {e}", dir.display())))?;
    let stem = safe_stem(file_name);
    let mut number = 1_u32;
    loop {
        let id = match number {
            1 => format!("{stem}.{extension}"),
            n => format!("{stem} ({n}).{extension}"),
        };
        let path = dir.join(&id);
        let failed =
            |e: std::io::Error| AppError::new(format!("cannot write {}: {e}", path.display()));
        match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(mut file) => {
                if let Err(e) = file.write_all(bytes) {
                    let _ = std::fs::remove_file(&path);
                    return Err(failed(e));
                }
                return Ok(id);
            }
            Err(e) if e.kind() == ErrorKind::AlreadyExists => number += 1,
            Err(e) => return Err(failed(e)),
        }
    }
}

/// Adds a track; the first one becomes the selected one.
pub fn add(
    conn: &Connection,
    workspace: &Path,
    file_name: &str,
    bytes: &[u8],
) -> Result<(), AppError> {
    let first = tracks(workspace)?.is_empty();
    let id = store(workspace, file_name, bytes)?;
    if first {
        db::set_setting(conn, TRACK_SETTING, &id)?;
    }
    Ok(())
}

/// Chooses the track every export uses; `None` switches music off.
pub fn select(conn: &Connection, workspace: &Path, id: Option<&str>) -> Result<(), AppError> {
    let id = match id {
        Some(id) => find(workspace, id)?.id,
        None => String::new(),
    };
    db::set_setting(conn, TRACK_SETTING, &id)
}

/// Deletes a stored track. Without the selected one there is no music.
pub fn remove(conn: &Connection, workspace: &Path, id: &str) -> Result<(), AppError> {
    let track = find(workspace, id)?;
    std::fs::remove_file(&track.path)
        .map_err(|e| AppError::new(format!("cannot delete {}: {e}", track.path)))?;
    if selected_id(conn)?.as_deref() == Some(id) {
        select(conn, workspace, None)?;
    }
    Ok(())
}

pub fn set_volume(conn: &Connection, volume: Volume) -> Result<(), AppError> {
    db::set_setting(conn, VOLUME_SETTING, volume.name())
}

/// What the next export is to play, or `None` without music. A selected track that is gone is an error, so a video is
/// never made silently without it.
pub fn chosen(conn: &Connection, workspace: &Path) -> Result<Option<Chosen>, AppError> {
    let Some(id) = selected_id(conn)? else {
        return Ok(None);
    };
    let track = find(workspace, &id).map_err(|_| {
        AppError::new(format!(
            "the selected music track «{id}» is missing. Choose another one or switch the music off in the settings"
        ))
    })?;
    Ok(Some(Chosen {
        path: PathBuf::from(track.path),
        name: track.name,
        volume: volume(conn)?,
    }))
}

/// Reads each track's length with ffprobe. Blocking.
fn with_lengths(mut settings: MusicSettings) -> MusicSettings {
    if settings.tracks.is_empty() {
        return settings;
    }
    if let Ok(ffprobe) = video::find_tool("ffprobe") {
        for track in &mut settings.tracks {
            track.seconds = video::audio_seconds(&ffprobe, Path::new(&track.path)).ok();
        }
    }
    settings
}

/// Applies a change and answers with the settings after it.
async fn changed(
    state: &AppState,
    change: impl FnOnce(&Connection, &Path) -> Result<(), AppError>,
) -> Result<MusicSettings, AppError> {
    let settings = {
        let conn = state.conn()?;
        change(&conn, &state.workspace)?;
        settings(&conn, &state.workspace)?
    };
    tauri::async_runtime::spawn_blocking(move || with_lengths(settings))
        .await
        .map_err(|e| AppError::new(format!("reading the music stopped: {e}")))
}

#[tauri::command]
pub async fn list_music(state: State<'_, AppState>) -> Result<MusicSettings, AppError> {
    changed(&state, |_, _| Ok(())).await
}

#[tauri::command]
pub async fn add_music_track(
    state: State<'_, AppState>,
    file_name: String,
    bytes: Vec<u8>,
) -> Result<MusicSettings, AppError> {
    changed(&state, |conn, workspace| {
        add(conn, workspace, &file_name, &bytes)
    })
    .await
}

#[tauri::command]
pub async fn select_music_track(
    state: State<'_, AppState>,
    id: Option<String>,
) -> Result<MusicSettings, AppError> {
    changed(&state, |conn, workspace| {
        select(conn, workspace, id.as_deref())
    })
    .await
}

#[tauri::command]
pub async fn remove_music_track(
    state: State<'_, AppState>,
    id: String,
) -> Result<MusicSettings, AppError> {
    changed(&state, |conn, workspace| remove(conn, workspace, &id)).await
}

#[tauri::command]
pub async fn set_music_volume(
    state: State<'_, AppState>,
    volume: Volume,
) -> Result<MusicSettings, AppError> {
    changed(&state, |conn, _| set_volume(conn, volume)).await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn setup(name: &str) -> (Connection, PathBuf) {
        let dir =
            std::env::temp_dir().join(format!("audiobooks-music-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let conn = Connection::open_in_memory().unwrap();
        db::init(&conn).unwrap();
        (conn, dir)
    }

    fn ids(conn: &Connection, workspace: &Path) -> Vec<String> {
        settings(conn, workspace)
            .unwrap()
            .tracks
            .into_iter()
            .map(|t| t.id)
            .collect()
    }

    #[test]
    fn there_is_no_music_and_the_volume_is_quiet_by_default() {
        let (conn, dir) = setup("default");
        let settings = settings(&conn, &dir).unwrap();
        assert!(settings.tracks.is_empty());
        assert_eq!(settings.selected, None);
        assert_eq!(settings.volume, Volume::Quiet);
        assert_eq!(chosen(&conn, &dir).unwrap(), None);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn the_first_track_is_selected_and_later_ones_never_overwrite() {
        let (conn, dir) = setup("add");
        add(&conn, &dir, "Calm.MP3", b"one").unwrap();
        add(&conn, &dir, "Calm.mp3", b"two").unwrap();
        let settings = settings(&conn, &dir).unwrap();
        assert_eq!(ids(&conn, &dir), ["Calm.mp3", "Calm (2).mp3"]);
        assert_eq!(settings.selected.as_deref(), Some("Calm.mp3"));
        assert_eq!(settings.tracks[0].name, "Calm");
        assert_eq!(std::fs::read(&settings.tracks[0].path).unwrap(), b"one");
        assert_eq!(std::fs::read(&settings.tracks[1].path).unwrap(), b"two");

        select(&conn, &dir, None).unwrap();
        add(&conn, &dir, "third.ogg", b"3").unwrap();
        assert_eq!(selected_id(&conn).unwrap(), None);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn removing_the_selected_track_means_no_music() {
        let (conn, dir) = setup("remove");
        add(&conn, &dir, "a.mp3", b"a").unwrap();
        add(&conn, &dir, "b.mp3", b"b").unwrap();
        remove(&conn, &dir, "b.mp3").unwrap();
        assert_eq!(selected_id(&conn).unwrap().as_deref(), Some("a.mp3"));
        remove(&conn, &dir, "a.mp3").unwrap();
        assert_eq!(selected_id(&conn).unwrap(), None);
        assert!(ids(&conn, &dir).is_empty());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn an_id_cannot_reach_outside_the_music_folder() {
        let (conn, dir) = setup("escape");
        add(&conn, &dir, "a.mp3", b"a").unwrap();
        let outside = dir.join("media").join("secret.mp3");
        std::fs::write(&outside, b"keep").unwrap();
        for id in [
            "../secret.mp3",
            outside.to_str().unwrap(),
            "",
            ".",
            "no.mp3",
        ] {
            assert!(remove(&conn, &dir, id).is_err(), "{id}");
            assert!(select(&conn, &dir, Some(id)).is_err(), "{id}");
        }
        assert!(outside.is_file());
        assert_eq!(selected_id(&conn).unwrap().as_deref(), Some("a.mp3"));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn names_are_cleaned_and_other_files_are_refused() {
        assert_eq!(safe_stem("../../etc/x.mp3"), "x");
        assert_eq!(safe_stem("C:\\music\\Тихий вечер.mp3"), "Тихий вечер");
        assert_eq!(safe_stem("a?b#c%d.mp3"), "a_b_c_d");
        assert_eq!(safe_stem("...mp3"), FALLBACK_STEM);
        assert!(safe_stem(&"ж".repeat(500)).len() <= MAX_STEM_BYTES);

        let (conn, dir) = setup("refused");
        assert!(add(&conn, &dir, "notes.txt", b"x").is_err());
        assert!(add(&conn, &dir, "noextension", b"x").is_err());
        assert!(add(&conn, &dir, "empty.mp3", b"").is_err());
        assert!(add(&conn, &dir, "big.mp3", &vec![0; MAX_TRACK_BYTES + 1]).is_err());
        assert!(ids(&conn, &dir).is_empty());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn the_export_gets_the_selected_track_at_the_chosen_volume() {
        let (conn, dir) = setup("chosen");
        add(&conn, &dir, "a.mp3", b"a").unwrap();
        set_volume(&conn, Volume::Loud).unwrap();
        let music = chosen(&conn, &dir).unwrap().unwrap();
        assert_eq!(music.path, music_dir(&dir).join("a.mp3"));
        assert_eq!(music.volume, Volume::Loud);

        std::fs::remove_file(music.path).unwrap();
        let error = chosen(&conn, &dir).unwrap_err().to_string();
        assert!(
            error.contains("«a.mp3»") && error.contains("missing"),
            "{error}"
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn volumes_are_named_as_the_frontend_sends_them() {
        for volume in [Volume::Quiet, Volume::Medium, Volume::Loud] {
            let json = format!("\"{}\"", volume.name());
            assert_eq!(serde_json::to_string(&volume).unwrap(), json);
            assert_eq!(serde_json::from_str::<Volume>(&json).unwrap(), volume);
        }
    }
}
