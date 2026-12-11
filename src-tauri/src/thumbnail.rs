//! The video cover of a story: a 1280x720 JPEG the frontend draws over a scene picture or a generated one, saved as
//! `<story media>/thumbnail.jpg`. Generating a picture is paid and works like the scene images: the flow and session
//! ids are saved as soon as the generation starts, so it is collected later and never started a second time.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use tauri::State;

use crate::collect::{self, Collected, PendingItem, StartReport};
use crate::error::AppError;
use crate::image_queue::{self, QueuedImage};
use crate::media::{self, KIND_IMAGE};
use crate::media_queue::{self, Outcome, Saved};
use crate::{AppState, db};

const FILE_NAME: &str = "thumbnail.jpg";
/// Where generated pictures are kept, inside the story's media folder.
const PICTURE_DIR: &str = "thumbnail";
const WIDTH: u16 = 1280;
const HEIGHT: u16 = 720;
/// YouTube's limit for a custom thumbnail.
const MAX_BYTES: usize = 2 * 1024 * 1024;
const MAX_PROMPT_CHARS: usize = 4000;
const ASPECT_RATIO: &str = "16:9";
/// The one picture of a request; scene positions mean nothing here.
const POSITION: i64 = 0;
/// Shown for a launch that never recorded how it went, because the app quit meanwhile.
const INTERRUPTED_MESSAGE: &str = "Запуск генерации прервался: кредиты ElevenLabs могли быть списаны. Проверьте \
                                   ElevenLabs, прежде чем генерировать заново.";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Source {
    Scene,
    Generated,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Style {
    Bottom,
    Left,
    None,
}

/// What the frontend drew the thumbnail from.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Settings {
    pub source: Source,
    pub scene_id: Option<i64>,
    pub text: String,
    pub text_edited: bool,
    pub style: Style,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    None,
    /// Paid for and not collected yet.
    Generating,
    Ready,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct GeneratedPicture {
    pub status: Status,
    /// The last prompt generated from.
    pub prompt: String,
    /// The last picture that arrived, also while a newer one is generating or after it failed.
    pub path: Option<String>,
    pub error: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct ScenePicture {
    pub scene_id: i64,
    pub number: i64,
    pub path: String,
}

#[derive(Debug, Serialize)]
pub struct ThumbnailState {
    pub settings: Option<Settings>,
    pub file: Option<String>,
    pub scenes: Vec<ScenePicture>,
    pub generated: GeneratedPicture,
    pub default_prompt: String,
}

/// Which stories have a generation being launched or collected, so that neither runs twice at once.
#[derive(Default)]
pub struct Launches(Arc<Mutex<Claims>>);

#[derive(Default)]
struct Claims {
    /// Story id to the number of the claim that holds it.
    held: HashMap<i64, u64>,
    last: u64,
}

/// One story's claim, freed when dropped.
struct Claim {
    claims: Arc<Mutex<Claims>>,
    story_id: i64,
    number: u64,
}

fn lock(claims: &Mutex<Claims>) -> MutexGuard<'_, Claims> {
    claims.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Launches {
    fn claim(&self, story_id: i64) -> Option<Claim> {
        let mut claims = lock(&self.0);
        if claims.held.contains_key(&story_id) {
            return None;
        }
        claims.last += 1;
        let number = claims.last;
        claims.held.insert(story_id, number);
        Some(Claim {
            claims: Arc::clone(&self.0),
            story_id,
            number,
        })
    }

    fn is_claimed(&self, story_id: i64) -> bool {
        lock(&self.0).held.contains_key(&story_id)
    }

    /// Takes the claim away from an abandoned generation, so that a new one need not wait for its polling to end.
    fn release(&self, story_id: i64) {
        lock(&self.0).held.remove(&story_id);
    }
}

impl Claim {
    /// False once the generation it was made for has been abandoned.
    fn is_held(&self) -> bool {
        lock(&self.claims).held.get(&self.story_id) == Some(&self.number)
    }
}

impl Drop for Claim {
    fn drop(&mut self) {
        let mut claims = lock(&self.claims);
        if claims.held.get(&self.story_id) == Some(&self.number) {
            claims.held.remove(&self.story_id);
        }
    }
}

#[derive(Debug, Default)]
struct Row {
    settings: Option<String>,
    prompt: String,
    picture: Option<String>,
    ids: Option<(String, String)>,
    error: Option<String>,
    launching: bool,
}

fn load_row(conn: &Connection, story_id: i64) -> Result<Row, AppError> {
    let row = conn
        .query_row(
            "SELECT settings, prompt, picture, flow_id, session_id, error, launching FROM thumbnails WHERE story_id = ?1",
            [story_id],
            |row| {
                let flow: Option<String> = row.get(3)?;
                let session: Option<String> = row.get(4)?;
                Ok(Row {
                    settings: row.get(0)?,
                    prompt: row.get(1)?,
                    picture: row.get(2)?,
                    ids: flow.zip(session),
                    error: row.get(5)?,
                    launching: row.get(6)?,
                })
            },
        )
        .optional()?;
    Ok(row.unwrap_or_default())
}

/// `claimed` tells a launch that is running from one that was cut off.
fn generated(row: &Row, claimed: bool) -> GeneratedPicture {
    let interrupted = row.launching && !claimed;
    let error = if interrupted {
        Some(INTERRUPTED_MESSAGE.to_owned())
    } else {
        row.error.clone()
    };
    let status = if row.ids.is_some() {
        Status::Generating
    } else if error.is_some() {
        Status::Failed
    } else if row.picture.is_some() {
        Status::Ready
    } else {
        Status::None
    };
    GeneratedPicture {
        status,
        prompt: row.prompt.clone(),
        path: row.picture.clone(),
        error,
    }
}

/// Scenes with a finished image file; one queued again still has its previous file.
fn scene_pictures(conn: &Connection, story_id: i64) -> Result<Vec<ScenePicture>, AppError> {
    let assets = media::list_assets(conn, story_id)?;
    Ok(db::list_scenes(conn, story_id)?
        .into_iter()
        .filter_map(|scene| {
            let path = assets
                .iter()
                .find(|a| a.position == scene.position && a.kind == KIND_IMAGE)?
                .file_path
                .clone()?;
            Some(ScenePicture {
                scene_id: scene.id,
                number: scene.position + 1,
                path,
            })
        })
        .collect())
}

fn default_prompt(conn: &Connection, story_id: i64) -> Result<String, AppError> {
    let title = db::get_story(conn, story_id)?.title;
    let scene = db::list_scenes(conn, story_id)?
        .into_iter()
        .map(|scene| scene.image_prompt.trim().to_owned())
        .find(|prompt| !prompt.is_empty())
        .unwrap_or_default();
    let prompt = format!(
        "YouTube thumbnail illustration for the story \"{title}\": one large, expressive main subject, bright and \
         high in contrast, a simple background with calm space for a title, no text, no letters, no watermark. {scene}"
    );
    Ok(prompt.trim().chars().take(MAX_PROMPT_CHARS).collect())
}

fn thumbnail_path(media_dir: &Path) -> PathBuf {
    media_dir.join(FILE_NAME)
}

/// The saved thumbnail, if the story has one.
pub fn read(media_dir: &Path) -> Result<Option<Vec<u8>>, AppError> {
    let path = thumbnail_path(media_dir);
    match std::fs::read(&path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(AppError::new(format!(
            "cannot read {}: {error}",
            path.display()
        ))),
    }
}

fn load_state(
    conn: &Connection,
    workspace: &Path,
    story_id: i64,
    claimed: bool,
) -> Result<ThumbnailState, AppError> {
    let default_prompt = default_prompt(conn, story_id)?;
    let row = load_row(conn, story_id)?;
    let file = thumbnail_path(&media::story_media_dir(workspace, story_id));
    Ok(ThumbnailState {
        settings: row
            .settings
            .as_deref()
            .and_then(|json| serde_json::from_str(json).ok()),
        file: file.is_file().then(|| file.display().to_string()),
        scenes: scene_pictures(conn, story_id)?,
        generated: generated(&row, claimed),
        default_prompt,
    })
}

fn source_path(
    conn: &Connection,
    story_id: i64,
    source: Source,
    scene_id: Option<i64>,
) -> Result<String, AppError> {
    match source {
        Source::Scene => scene_pictures(conn, story_id)?
            .into_iter()
            .find(|picture| Some(picture.scene_id) == scene_id)
            .map(|picture| picture.path)
            .ok_or_else(|| AppError::new("this scene has no picture")),
        Source::Generated => load_row(conn, story_id)?
            .picture
            .ok_or_else(|| AppError::new("no picture has been generated yet")),
    }
}

fn data_url(path: &Path) -> Result<String, AppError> {
    let extension = path
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase);
    let mime = match extension.as_deref() {
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("webp") => "image/webp",
        _ => "image/png",
    };
    let bytes = std::fs::read(path)
        .map_err(|e| AppError::new(format!("cannot read {}: {e}", path.display())))?;
    Ok(format!("data:{mime};base64,{}", STANDARD.encode(bytes)))
}

/// Width and height from the frame header of a JPEG.
fn jpeg_size(bytes: &[u8]) -> Option<(u16, u16)> {
    let mut rest = bytes.strip_prefix(&[0xFF, 0xD8])?;
    loop {
        rest = rest.strip_prefix(&[0xFF])?;
        let (&marker, after) = rest.split_first()?;
        rest = after;
        match marker {
            // A fill byte: it was the prefix of the next marker.
            0xFF => rest = &bytes[bytes.len() - rest.len() - 1..],
            // Markers without a length.
            0x01 | 0xD0..=0xD7 => {}
            // The picture data or its end, with no frame header before it.
            0xD9 | 0xDA => return None,
            _ => {
                let length = usize::from(u16::from_be_bytes([*rest.first()?, *rest.get(1)?]));
                let segment = rest.get(2..length)?;
                // Start of frame, which excludes the Huffman, extension and arithmetic coding tables.
                if matches!(marker, 0xC0..=0xCF) && !matches!(marker, 0xC4 | 0xC8 | 0xCC) {
                    let number = |at| {
                        Some(u16::from_be_bytes([
                            *segment.get(at)?,
                            *segment.get(at + 1)?,
                        ]))
                    };
                    return Some((number(3)?, number(1)?));
                }
                rest = rest.get(length..)?;
            }
        }
    }
}

/// Checks what the frontend drew and writes it in one step, so a half-written file is never uploaded.
fn write_thumbnail(media_dir: &Path, jpeg_base64: &str) -> Result<PathBuf, AppError> {
    let bytes = STANDARD
        .decode(jpeg_base64)
        .map_err(|e| AppError::new(format!("the thumbnail is not valid base64: {e}")))?;
    if bytes.len() > MAX_BYTES {
        return Err(AppError::new("the thumbnail is larger than 2 MB"));
    }
    if jpeg_size(&bytes) != Some((WIDTH, HEIGHT)) {
        return Err(AppError::new(format!(
            "the thumbnail must be a {WIDTH}x{HEIGHT} JPEG"
        )));
    }
    let path = thumbnail_path(media_dir);
    let partial = media_dir.join(format!("{FILE_NAME}.part"));
    std::fs::create_dir_all(media_dir)
        .and_then(|()| std::fs::write(&partial, bytes))
        .and_then(|()| std::fs::rename(&partial, &path))
        .map_err(|e| AppError::new(format!("cannot write {}: {e}", path.display())))?;
    Ok(path)
}

fn save_settings(conn: &Connection, story_id: i64, settings: &Settings) -> Result<(), AppError> {
    let json = serde_json::to_string(settings)
        .map_err(|e| AppError::new(format!("cannot save the thumbnail settings: {e}")))?;
    conn.execute(
        "INSERT INTO thumbnails (story_id, settings) VALUES (?1, ?2)
         ON CONFLICT(story_id) DO UPDATE SET settings = excluded.settings",
        params![story_id, json],
    )?;
    Ok(())
}

/// The request for one picture, with the story's image model and references.
fn picture_request(
    conn: &Connection,
    story_id: i64,
    prompt: &str,
) -> Result<QueuedImage, AppError> {
    db::get_story(conn, story_id)?;
    let prompt = prompt.trim();
    if prompt.is_empty() || prompt.chars().count() > MAX_PROMPT_CHARS {
        return Err(AppError::new(format!(
            "describe the picture in 1 to {MAX_PROMPT_CHARS} characters"
        )));
    }
    Ok(QueuedImage {
        position: POSITION,
        prompt: prompt.to_owned(),
        model_id: media::image_model(conn, story_id)?,
        estimate_credits: None,
        references: image_queue::story_references(conn, story_id)?,
        aspect_ratio: Some(ASPECT_RATIO),
    })
}

/// Refuses while a paid picture is waiting; otherwise remembers what is about to be asked for.
fn prepare_launch(conn: &Connection, story_id: i64, prompt: &str) -> Result<QueuedImage, AppError> {
    if load_row(conn, story_id)?.ids.is_some() {
        return Err(AppError::new(
            "a picture is already paid for: collect it, or abandon it first",
        ));
    }
    let item = picture_request(conn, story_id, prompt)?;
    conn.execute(
        "INSERT INTO thumbnails (story_id, prompt, launching) VALUES (?1, ?2, 1)
         ON CONFLICT(story_id) DO UPDATE SET prompt = excluded.prompt, error = NULL, launching = 1",
        params![story_id, item.prompt],
    )?;
    Ok(item)
}

/// Saves the ids of what was launched, or why nothing was.
fn record_launch(
    conn: &Connection,
    story_id: i64,
    outcome: Result<StartReport, AppError>,
) -> Result<(), AppError> {
    let started = outcome.map(|report| {
        let failure = report.failed.into_iter().next().map(|(_, message)| message);
        (report.started.into_iter().next(), failure)
    });
    let error = match started {
        Ok((Some(started), _)) => {
            conn.execute(
                "UPDATE thumbnails SET flow_id = ?2, session_id = ?3, error = NULL, launching = 0 WHERE story_id = ?1",
                params![story_id, started.flow_id, started.session_id],
            )?;
            return Ok(());
        }
        Ok((None, Some(message))) => message,
        Ok((None, None)) => {
            "Claude reported nothing; credits may already have been spent, check ElevenLabs".into()
        }
        Err(error) => format!("generation failed, credits may already have been spent: {error}"),
    };
    conn.execute(
        "UPDATE thumbnails SET error = ?2, launching = 0 WHERE story_id = ?1",
        params![story_id, error],
    )?;
    Ok(())
}

fn pending_item(conn: &Connection, story_id: i64) -> Result<Option<PendingItem>, AppError> {
    let row = load_row(conn, story_id)?;
    Ok(row.ids.map(|(flow_id, session_id)| PendingItem {
        position: POSITION,
        flow_id,
        session_id,
        expected_text: row.prompt,
        estimate_credits: None,
    }))
}

/// How collecting a picture ended.
#[derive(Debug, PartialEq)]
enum Verdict {
    Arrived(String),
    /// The generation itself failed: there is nothing left to collect.
    Failed(String),
    /// It was made but could not be saved: the ids stay, so it can be collected again.
    NotSaved(String),
    Pending,
}

fn collect_verdict(
    item: PendingItem,
    fetch: impl FnMut(&[PendingItem]) -> Result<Vec<(i64, Collected)>, AppError>,
    mut save: impl FnMut(&PendingItem, &Outcome) -> Result<Saved, String>,
    wait: impl FnMut(),
    max_rounds: u32,
) -> Verdict {
    let mut not_saved = false;
    let collection = collect::collect_until_done(
        vec![item],
        fetch,
        |item, outcome| {
            // The relaying model may return the prompt reworded; the paid picture is wanted all the same.
            let outcome = Outcome {
                prompt: None,
                ..outcome.clone()
            };
            save(item, &outcome).inspect_err(|_| not_saved = true)
        },
        wait,
        max_rounds,
    );
    match collection.finished.into_iter().next().map(|r| r.saved) {
        Some(Ok(saved)) => Verdict::Arrived(saved.path),
        Some(Err(message)) if not_saved => Verdict::NotSaved(message),
        Some(Err(message)) => Verdict::Failed(message),
        None => Verdict::Pending,
    }
}

/// Applies a verdict to the generation of `session_id`; one abandoned meanwhile is left alone.
fn apply_verdict(
    conn: &Connection,
    story_id: i64,
    session_id: &str,
    verdict: &Verdict,
) -> Result<(), AppError> {
    let (change, value) = match verdict {
        Verdict::Arrived(path) => (
            "picture = ?3, error = NULL, flow_id = NULL, session_id = NULL",
            path,
        ),
        Verdict::Failed(message) => ("error = ?3, flow_id = NULL, session_id = NULL", message),
        Verdict::NotSaved(message) => ("error = ?3", message),
        Verdict::Pending => return Ok(()),
    };
    conn.execute(
        &format!("UPDATE thumbnails SET {change} WHERE story_id = ?1 AND session_id = ?2"),
        params![story_id, session_id, value],
    )?;
    Ok(())
}

/// Forgets a paid picture that never arrived, so another can be generated (and paid for).
fn abandon(conn: &Connection, story_id: i64) -> Result<(), AppError> {
    let changed = conn.execute(
        "UPDATE thumbnails SET flow_id = NULL, session_id = NULL, error = NULL
         WHERE story_id = ?1 AND session_id IS NOT NULL",
        [story_id],
    )?;
    if changed == 0 {
        return Err(AppError::new("no picture is being generated"));
    }
    Ok(())
}

/// Collects the launched picture, if any (up to about ten minutes of waiting). The claim keeps a second collect
/// out; once it is taken away by an abandon, this one stops and changes nothing.
async fn collect_story(state: &State<'_, AppState>, claim: Claim) -> Result<(), AppError> {
    let story_id = claim.story_id;
    let Some(item) = pending_item(&*state.conn()?, story_id)? else {
        return Ok(());
    };
    let session_id = item.session_id.clone();
    let workspace = state.workspace.clone();
    let dir = media::story_media_dir(&workspace, story_id).join(PICTURE_DIR);
    let (verdict, claim) = tauri::async_runtime::spawn_blocking(move || {
        let verdict = collect_verdict(
            item,
            |pending| fetch_while_held(&claim, pending, |p| collect::fetch_status(&workspace, p)),
            |item, outcome| {
                media_queue::save_outcome(
                    KIND_IMAGE,
                    item.position,
                    &item.expected_text,
                    item.estimate_credits,
                    Some(outcome),
                    &dir,
                )
            },
            || std::thread::sleep(collect::POLL_INTERVAL),
            collect::MAX_ROUNDS,
        );
        (verdict, claim)
    })
    .await
    .map_err(|e| AppError::new(format!("collecting task failed: {e}")))?;
    let conn = state.conn()?;
    if claim.is_held() {
        apply_verdict(&conn, story_id, &session_id, &verdict)?;
    }
    Ok(())
}

/// Asks for the status unless the claim is gone, which ends the polling at once.
fn fetch_while_held(
    claim: &Claim,
    pending: &[PendingItem],
    fetch: impl FnOnce(&[PendingItem]) -> Result<Vec<(i64, Collected)>, AppError>,
) -> Result<Vec<(i64, Collected)>, AppError> {
    if claim.is_held() {
        fetch(pending)
    } else {
        Ok(vec![(POSITION, Collected::Failed("abandoned".into()))])
    }
}

fn current_state(
    state: &AppState,
    launches: &Launches,
    story_id: i64,
) -> Result<ThumbnailState, AppError> {
    let conn = state.conn()?;
    // Asked under the database lock: a launch clears its marker before it gives up the claim.
    let claimed = launches.is_claimed(story_id);
    load_state(&conn, &state.workspace, story_id, claimed)
}

#[tauri::command]
pub fn get_thumbnail(
    state: State<'_, AppState>,
    launches: State<'_, Launches>,
    story_id: i64,
) -> Result<ThumbnailState, AppError> {
    current_state(&state, &launches, story_id)
}

/// The picture as a `data:` URL, which does not taint the canvas it is drawn on.
#[tauri::command]
pub fn thumbnail_source(
    state: State<'_, AppState>,
    story_id: i64,
    source: Source,
    scene_id: Option<i64>,
) -> Result<String, AppError> {
    let path = source_path(&*state.conn()?, story_id, source, scene_id)?;
    data_url(Path::new(&path))
}

#[tauri::command]
pub fn save_thumbnail(
    state: State<'_, AppState>,
    story_id: i64,
    settings: Settings,
    jpeg_base64: String,
) -> Result<String, AppError> {
    let conn = state.conn()?;
    db::get_story(&conn, story_id)?;
    let media_dir = media::story_media_dir(&state.workspace, story_id);
    let path = write_thumbnail(&media_dir, &jpeg_base64)?;
    save_settings(&conn, story_id, &settings)?;
    Ok(path.display().to_string())
}

/// The price of one picture in credits (`estimate_only`, nothing is charged).
#[tauri::command]
pub async fn estimate_thumbnail(
    state: State<'_, AppState>,
    story_id: i64,
    prompt: String,
) -> Result<f64, AppError> {
    let item = picture_request(&*state.conn()?, story_id, &prompt)?;
    let workspace = state.workspace.clone();
    let estimates =
        tauri::async_runtime::spawn_blocking(move || image_queue::estimate(&workspace, &[item]))
            .await
            .map_err(|e| AppError::new(format!("estimate task failed: {e}")))??;
    estimates
        .first()
        .map(|(_, credits)| *credits)
        .ok_or_else(|| AppError::new("no price returned"))
}

/// Starts one paid picture, saves its ids at once and waits for it.
#[tauri::command]
pub async fn generate_thumbnail(
    state: State<'_, AppState>,
    launches: State<'_, Launches>,
    story_id: i64,
    prompt: String,
) -> Result<ThumbnailState, AppError> {
    let claim = launches
        .claim(story_id)
        .ok_or_else(|| AppError::new("the thumbnail is already being generated"))?;
    {
        let item = prepare_launch(&*state.conn()?, story_id, &prompt)?;
        let workspace = state.workspace.clone();
        let outcome =
            tauri::async_runtime::spawn_blocking(move || image_queue::start(&workspace, &[item]))
                .await
                .map_err(|e| AppError::new(format!("generation task failed: {e}")))
                .and_then(|inner| inner);
        record_launch(&*state.conn()?, story_id, outcome)?;
    }
    collect_story(&state, claim).await?;
    current_state(&state, &launches, story_id)
}

/// Fetches a picture that was paid for but has not arrived. Costs nothing. While one is already being launched or
/// collected this only reports the state.
#[tauri::command]
pub async fn collect_thumbnail(
    state: State<'_, AppState>,
    launches: State<'_, Launches>,
    story_id: i64,
) -> Result<ThumbnailState, AppError> {
    if let Some(claim) = launches.claim(story_id) {
        collect_story(&state, claim).await?;
    }
    current_state(&state, &launches, story_id)
}

#[tauri::command]
pub fn abandon_thumbnail(
    state: State<'_, AppState>,
    launches: State<'_, Launches>,
    story_id: i64,
) -> Result<ThumbnailState, AppError> {
    abandon(&*state.conn()?, story_id)?;
    launches.release(story_id);
    current_state(&state, &launches, story_id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::collect::Started;
    use crate::db::NewScene;

    const MAX_TEST_ROUNDS: u32 = 5;

    fn setup() -> (Connection, i64) {
        let mut conn = Connection::open_in_memory().unwrap();
        db::init(&conn).unwrap();
        let story = db::create_story(&conn, "The Fox", "body").unwrap().id;
        let scenes = ["a", "b"].map(|text| NewScene {
            text: text.into(),
            image_prompt: format!("prompt {text}"),
        });
        db::replace_scenes(&mut conn, story, &scenes).unwrap();
        (conn, story)
    }

    fn started() -> Result<StartReport, AppError> {
        Ok(StartReport {
            started: vec![Started {
                position: POSITION,
                flow_id: "f".into(),
                session_id: "s".into(),
            }],
            failed: Vec::new(),
        })
    }

    fn picture(conn: &Connection, story: i64) -> GeneratedPicture {
        generated(&load_row(conn, story).unwrap(), false)
    }

    fn completed(_: &[PendingItem]) -> Result<Vec<(i64, Collected)>, AppError> {
        let outcome = Outcome {
            position: POSITION,
            url: Some("u".into()),
            credits: None,
            prompt: None,
            error: None,
        };
        Ok(vec![(POSITION, Collected::Completed(outcome))])
    }

    /// A JPEG header of the given size, which is all the check reads.
    fn jpeg(width: u16, height: u16) -> Vec<u8> {
        let mut bytes = vec![
            0xFF, 0xD8, 0xFF, 0xE0, 0, 4, 0, 0, 0xFF, 0xFF, 0xC2, 0, 8, 8,
        ];
        bytes.extend(height.to_be_bytes());
        bytes.extend(width.to_be_bytes());
        bytes.extend([3, 0xFF, 0xD9]);
        bytes
    }

    #[test]
    fn a_paid_picture_is_never_launched_again_until_it_arrives_or_is_abandoned() {
        let (conn, story) = setup();
        prepare_launch(&conn, story, " a fox ").unwrap();
        record_launch(&conn, story, started()).unwrap();

        assert_eq!(picture(&conn, story).status, Status::Generating);
        assert!(prepare_launch(&conn, story, "another").is_err());
        let item = pending_item(&conn, story).unwrap().unwrap();
        assert_eq!(
            (item.session_id.as_str(), item.expected_text.as_str()),
            ("s", "a fox")
        );

        abandon(&conn, story).unwrap();
        assert_eq!(picture(&conn, story).status, Status::None);
        assert!(abandon(&conn, story).is_err());
        prepare_launch(&conn, story, "another").unwrap();
    }

    #[test]
    fn the_request_is_wide_and_drawn_after_the_characters() {
        let (conn, story) = setup();
        conn.execute(
            "INSERT INTO story_characters (story_id, name, file_path) VALUES (?1, 'Fox', '/c/fox.png')",
            [story],
        )
        .unwrap();

        let item = picture_request(&conn, story, "p").unwrap();

        assert_eq!(item.aspect_ratio, Some("16:9"));
        assert_eq!(item.references, [PathBuf::from("/c/fox.png")]);
        assert_eq!(item.model_id, media::DEFAULT_IMAGE_MODEL);
        assert!(picture_request(&conn, story, "  ").is_err());
    }

    #[test]
    fn a_failed_launch_says_so_and_can_be_tried_again() {
        let (conn, story) = setup();
        prepare_launch(&conn, story, "p").unwrap();
        record_launch(&conn, story, Err(AppError::new("claude exited"))).unwrap();

        let failed = picture(&conn, story);
        assert_eq!(failed.status, Status::Failed);
        assert!(
            failed
                .error
                .unwrap()
                .contains("may already have been spent")
        );
        prepare_launch(&conn, story, "p").unwrap();
        assert_eq!(load_row(&conn, story).unwrap().error, None);
    }

    #[test]
    fn collecting_keeps_the_ids_unless_the_generation_itself_is_over() {
        let (conn, story) = setup();
        prepare_launch(&conn, story, "p").unwrap();
        record_launch(&conn, story, started()).unwrap();
        let item = || pending_item(&conn, story).unwrap().unwrap();
        let apply = |verdict: &Verdict| apply_verdict(&conn, story, "s", verdict).unwrap();

        let not_saved = collect_verdict(
            item(),
            completed,
            |_, _| Err("download failed".into()),
            || {},
            1,
        );
        assert_eq!(not_saved, Verdict::NotSaved("download failed".into()));
        apply(&not_saved);
        assert_eq!(picture(&conn, story).status, Status::Generating);

        let arrived = collect_verdict(
            item(),
            completed,
            |_, _| {
                Ok(Saved {
                    path: "/m/p.png".into(),
                    credits: 0.0,
                })
            },
            || {},
            1,
        );
        apply(&arrived);
        let ready = picture(&conn, story);
        assert_eq!(
            (ready.status, ready.path.as_deref(), ready.error),
            (Status::Ready, Some("/m/p.png"), None)
        );

        prepare_launch(&conn, story, "p").unwrap();
        record_launch(&conn, story, started()).unwrap();
        let failed = collect_verdict(
            item(),
            |_| Ok(vec![(POSITION, Collected::Failed("moderated".into()))]),
            |_, _| unreachable!("nothing to save"),
            || {},
            1,
        );
        apply(&failed);
        let after = picture(&conn, story);
        assert_eq!(after.status, Status::Failed);
        assert_eq!(after.path.as_deref(), Some("/m/p.png"), "the old one stays");
        assert!(pending_item(&conn, story).unwrap().is_none());
    }

    #[test]
    fn an_abandoned_generation_does_not_overwrite_a_newer_one() {
        let (conn, story) = setup();
        prepare_launch(&conn, story, "p").unwrap();
        record_launch(&conn, story, started()).unwrap();

        apply_verdict(
            &conn,
            story,
            "older",
            &Verdict::Arrived("/m/old.png".into()),
        )
        .unwrap();

        assert_eq!(picture(&conn, story).status, Status::Generating);
        assert_eq!(picture(&conn, story).path, None);
    }

    #[test]
    fn one_launch_or_collect_per_story_until_it_ends_or_is_abandoned() {
        let launches = Launches::default();
        let first = launches.claim(1).unwrap();
        assert!(launches.claim(1).is_none());
        assert!(launches.claim(2).is_some());
        drop(first);
        let abandoned = launches.claim(1).unwrap();
        launches.release(1);
        let newer = launches.claim(1).unwrap();
        assert!(!abandoned.is_held());
        drop(abandoned);
        assert!(newer.is_held(), "the old one must not free the newer claim");
        assert!(launches.is_claimed(1));
    }

    #[test]
    fn an_abandoned_collect_stops_asking() {
        let (conn, story) = setup();
        prepare_launch(&conn, story, "p").unwrap();
        record_launch(&conn, story, started()).unwrap();
        let launches = Launches::default();
        let claim = launches.claim(story).unwrap();
        launches.release(story);

        let verdict = collect_verdict(
            pending_item(&conn, story).unwrap().unwrap(),
            |pending| fetch_while_held(&claim, pending, |_| unreachable!("no more asking")),
            |_, _| unreachable!("nothing to save"),
            || {},
            MAX_TEST_ROUNDS,
        );

        assert_eq!(verdict, Verdict::Failed("abandoned".into()));
    }

    #[test]
    fn a_reworded_prompt_does_not_lose_the_picture() {
        let (conn, story) = setup();
        prepare_launch(&conn, story, "p").unwrap();
        record_launch(&conn, story, started()).unwrap();
        let reworded = |pending: &[PendingItem]| {
            let mut states = completed(pending)?;
            if let Some((_, Collected::Completed(outcome))) = states.first_mut() {
                outcome.prompt = Some("other words".into());
            }
            Ok(states)
        };

        let verdict = collect_verdict(
            pending_item(&conn, story).unwrap().unwrap(),
            reworded,
            |_, outcome| {
                assert_eq!(outcome.prompt, None, "nothing left to compare");
                Ok(Saved {
                    path: "/m/p.png".into(),
                    credits: 0.0,
                })
            },
            || {},
            1,
        );

        assert_eq!(verdict, Verdict::Arrived("/m/p.png".into()));
    }

    #[test]
    fn a_launch_cut_off_by_a_quit_warns_that_credits_may_be_gone() {
        let (conn, story) = setup();
        prepare_launch(&conn, story, "p").unwrap();
        let row = || load_row(&conn, story).unwrap();

        assert_eq!(
            generated(&row(), true).status,
            Status::None,
            "still running"
        );
        let cut_off = generated(&row(), false);
        assert_eq!(cut_off.status, Status::Failed);
        assert_eq!(cut_off.error.as_deref(), Some(INTERRUPTED_MESSAGE));

        prepare_launch(&conn, story, "p").unwrap();
        record_launch(&conn, story, started()).unwrap();
        assert_eq!(picture(&conn, story).status, Status::Generating);
        assert_eq!(picture(&conn, story).error, None);

        abandon(&conn, story).unwrap();
        prepare_launch(&conn, story, "p").unwrap();
        record_launch(&conn, story, Err(AppError::new("boom"))).unwrap();
        assert!(!row().launching);
    }

    #[test]
    fn the_state_offers_scene_pictures_and_a_prompt_before_anything_is_saved() {
        let (conn, story) = setup();
        media::request_asset(&conn, story, 1, KIND_IMAGE).unwrap();
        conn.execute("UPDATE scene_assets SET file_path = '/m/b.png'", [])
            .unwrap();

        let state = load_state(&conn, Path::new("/nowhere"), story, false).unwrap();

        assert_eq!((state.settings, state.file), (None, None));
        assert_eq!(state.generated.status, Status::None);
        assert!(state.default_prompt.contains("The Fox"));
        assert!(state.default_prompt.ends_with("prompt a"));
        let [only] = state.scenes.as_slice() else {
            panic!("one scene has a picture: {:?}", state.scenes);
        };
        assert_eq!((only.number, only.path.as_str()), (2, "/m/b.png"));
        assert_eq!(
            source_path(&conn, story, Source::Scene, Some(only.scene_id)).unwrap(),
            "/m/b.png"
        );
        assert!(source_path(&conn, story, Source::Scene, None).is_err());
        assert!(source_path(&conn, story, Source::Generated, None).is_err());
    }

    #[test]
    fn only_a_small_jpeg_of_the_right_size_is_saved_with_its_settings() {
        let (conn, story) = setup();
        let workspace =
            std::env::temp_dir().join(format!("audiobooks-thumbnail-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&workspace);
        let dir = media::story_media_dir(&workspace, story);
        let save = |bytes: &[u8]| write_thumbnail(&dir, &STANDARD.encode(bytes));

        assert!(save(&jpeg(640, 360)).is_err());
        assert!(save(b"\x89PNG").is_err());
        assert!(save(&[jpeg(1280, 720), vec![0; MAX_BYTES]].concat()).is_err());
        assert!(write_thumbnail(&dir, "not base64!").is_err());
        assert_eq!(read(&dir).unwrap(), None);

        let path = save(&jpeg(1280, 720)).unwrap();
        let settings = Settings {
            source: Source::Scene,
            scene_id: Some(3),
            text: "Title".into(),
            text_edited: true,
            style: Style::None,
        };
        save_settings(&conn, story, &settings).unwrap();

        assert_eq!(read(&dir).unwrap(), Some(jpeg(1280, 720)));
        let state = load_state(&conn, &workspace, story, false).unwrap();
        assert_eq!(state.file, Some(path.display().to_string()));
        assert_eq!(state.settings, Some(settings));
        assert!(
            data_url(&path)
                .unwrap()
                .starts_with("data:image/jpeg;base64,/9j/")
        );
        std::fs::remove_dir_all(workspace).unwrap();
    }

    #[test]
    fn a_truncated_jpeg_has_no_size() {
        let whole = jpeg(1280, 720);
        assert_eq!(jpeg_size(&whole), Some((1280, 720)));
        for cut in 0..16 {
            assert_eq!(jpeg_size(&whole[..cut]), None, "{cut}");
        }
    }
}
