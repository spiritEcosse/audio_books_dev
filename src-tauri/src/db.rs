use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use rusqlite::{Connection, params};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::error::AppError;
#[cfg(test)]
use crate::scene_moves;

const SCHEMA: &str = "
PRAGMA foreign_keys = ON;
CREATE TABLE IF NOT EXISTS stories (
    id         INTEGER PRIMARY KEY AUTOINCREMENT,
    title      TEXT NOT NULL,
    text       TEXT NOT NULL,
    created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
);
CREATE TABLE IF NOT EXISTS scenes (
    id           INTEGER PRIMARY KEY AUTOINCREMENT,
    story_id     INTEGER NOT NULL REFERENCES stories(id) ON DELETE CASCADE,
    position     INTEGER NOT NULL,
    text         TEXT NOT NULL,
    image_prompt TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS messages (
    id            INTEGER PRIMARY KEY AUTOINCREMENT,
    story_id      INTEGER NOT NULL REFERENCES stories(id) ON DELETE CASCADE,
    role          TEXT NOT NULL CHECK (role IN ('user', 'assistant')),
    content       TEXT NOT NULL,
    scenes_changed INTEGER NOT NULL DEFAULT 0,
    created_at    TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
);
CREATE INDEX IF NOT EXISTS idx_messages_story ON messages(story_id, id);
CREATE TABLE IF NOT EXISTS revisions (
    id         INTEGER PRIMARY KEY AUTOINCREMENT,
    story_id   INTEGER NOT NULL REFERENCES stories(id) ON DELETE CASCADE,
    kind       TEXT NOT NULL CHECK (kind IN ('story_text', 'scenes')),
    payload    TEXT NOT NULL,
    created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
);
CREATE INDEX IF NOT EXISTS idx_revisions_story ON revisions(story_id, id);
-- Earlier text and prompt pairs of one scene. No foreign key to the scenes: their rows are rewritten on every change,
-- and a removed scene that comes back with its id gets its history back. It does not always come back with it: only
-- removed scenes with media are remembered (parked_scenes), so one without that Claude drops and later adds again
-- gets a new id. A pair is saved only when a listed scene changes, so a removed scene that returns with different
-- content adds no entry for what it had.
CREATE TABLE IF NOT EXISTS scene_versions (
    id           INTEGER PRIMARY KEY AUTOINCREMENT,
    story_id     INTEGER NOT NULL REFERENCES stories(id) ON DELETE CASCADE,
    scene_id     INTEGER NOT NULL,
    text         TEXT NOT NULL,
    image_prompt TEXT NOT NULL,
    created_at   TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
);
CREATE INDEX IF NOT EXISTS idx_scene_versions ON scene_versions(story_id, scene_id, id);
CREATE TABLE IF NOT EXISTS pending_notes (
    id       INTEGER PRIMARY KEY AUTOINCREMENT,
    story_id INTEGER NOT NULL REFERENCES stories(id) ON DELETE CASCADE,
    text     TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS story_settings (
    story_id       INTEGER PRIMARY KEY REFERENCES stories(id) ON DELETE CASCADE,
    target_minutes INTEGER NOT NULL,
    age_group      TEXT NOT NULL,
    profile        TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS settings (
    key   TEXT PRIMARY KEY,
    value TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS chat_sessions (
    story_id   INTEGER PRIMARY KEY REFERENCES stories(id) ON DELETE CASCADE,
    session_id TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_scenes_story ON scenes(story_id, position);
CREATE TABLE IF NOT EXISTS story_media (
    story_id    INTEGER PRIMARY KEY REFERENCES stories(id) ON DELETE CASCADE,
    image_model TEXT,
    voice_id    TEXT
);
-- Keyed by scene position, not scene id: whatever changes the list moves these along with their scenes
-- (scene_moves.rs). Positions below zero belong to removed scenes.
-- 'source' is the scene text / image prompt the asset was requested for (staleness check).
CREATE TABLE IF NOT EXISTS scene_assets (
    story_id   INTEGER NOT NULL REFERENCES stories(id) ON DELETE CASCADE,
    position   INTEGER NOT NULL,
    kind       TEXT NOT NULL CHECK (kind IN ('image', 'audio')),
    status     TEXT NOT NULL CHECK (status IN ('requested', 'ready', 'failed')),
    file_path  TEXT,
    source     TEXT NOT NULL,
    model_id   TEXT NOT NULL,
    voice_id   TEXT,
    credits    REAL,
    estimate_credits REAL,
    started_at TEXT,
    error      TEXT,
    updated_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
    PRIMARY KEY (story_id, position, kind)
);
-- YouTube: the upload form of a story as JSON (`youtube/job.rs`). `upload` held the only upload of older builds;
-- it is moved to `youtube_uploads` once the channel is known.
CREATE TABLE IF NOT EXISTS youtube (
    story_id INTEGER PRIMARY KEY REFERENCES stories(id) ON DELETE CASCADE,
    form     TEXT,
    upload   TEXT
);
-- No foreign key to the channels: the records outlive a disconnect.
CREATE TABLE IF NOT EXISTS youtube_uploads (
    story_id   INTEGER NOT NULL REFERENCES stories(id) ON DELETE CASCADE,
    channel_id TEXT NOT NULL,
    upload     TEXT NOT NULL,
    PRIMARY KEY (story_id, channel_id)
);
-- The video cover of a story (`thumbnail.rs`): the saved settings as JSON and the generated picture. `session_id` and
-- `flow_id` are set while a paid generation waits to be collected; `launching` while one is being started, so that a
-- quit in between still shows that credits may have been charged.
CREATE TABLE IF NOT EXISTS thumbnails (
    story_id   INTEGER PRIMARY KEY REFERENCES stories(id) ON DELETE CASCADE,
    settings   TEXT,
    prompt     TEXT NOT NULL DEFAULT '',
    picture    TEXT,
    session_id TEXT,
    flow_id    TEXT,
    error      TEXT,
    launching  INTEGER NOT NULL DEFAULT 0
);
-- Names and pictures only: the tokens are in the Keychain.
CREATE TABLE IF NOT EXISTS youtube_channels (
    id        TEXT PRIMARY KEY,
    title     TEXT NOT NULL,
    thumbnail TEXT
);
CREATE TABLE IF NOT EXISTS scene_references (
    story_id  INTEGER NOT NULL REFERENCES stories(id) ON DELETE CASCADE,
    position  INTEGER NOT NULL,
    file_path TEXT NOT NULL,
    PRIMARY KEY (story_id, position)
);
CREATE TABLE IF NOT EXISTS parked_scenes (
    story_id     INTEGER NOT NULL REFERENCES stories(id) ON DELETE CASCADE,
    position     INTEGER NOT NULL,
    text         TEXT NOT NULL,
    image_prompt TEXT NOT NULL,
    PRIMARY KEY (story_id, position)
);
CREATE TABLE IF NOT EXISTS story_characters (
    id        INTEGER PRIMARY KEY AUTOINCREMENT,
    story_id  INTEGER NOT NULL REFERENCES stories(id) ON DELETE CASCADE,
    name      TEXT NOT NULL,
    file_path TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS scene_character_off (
    story_id     INTEGER NOT NULL REFERENCES stories(id) ON DELETE CASCADE,
    position     INTEGER NOT NULL,
    character_id INTEGER NOT NULL REFERENCES story_characters(id) ON DELETE CASCADE,
    PRIMARY KEY (story_id, position, character_id)
);
";

#[derive(Debug, Clone, Serialize)]
pub struct Story {
    pub id: i64,
    pub title: String,
    pub text: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct Scene {
    pub id: i64,
    pub position: i64,
    pub text: String,
    pub image_prompt: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct Message {
    pub id: i64,
    pub role: String,
    pub content: String,
    pub scenes_changed: bool,
    /// What a reply did to the scenes. Messages of older builds have none.
    pub changes: Option<SceneChanges>,
    /// The reply was not applied; `content` says why.
    pub rejected: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SceneChanges {
    pub edited: Vec<i64>,
    pub added: Vec<i64>,
    pub moved: Vec<i64>,
    /// Numbers the deleted scenes had before the reply.
    pub removed: Vec<i64>,
    /// Restoring this revision undoes the reply. Listed only while the scenes are still what the reply left.
    pub undo_revision_id: Option<i64>,
}

#[derive(Debug, Clone)]
pub struct Revision {
    pub id: i64,
    pub story_id: i64,
    pub kind: String,
    pub payload: String,
    pub created_at: String,
}

/// The text and image prompt a scene had before a change.
#[derive(Debug, Clone, Serialize)]
pub struct SceneVersion {
    pub id: i64,
    #[serde(skip)]
    pub scene_id: i64,
    pub text: String,
    pub image_prompt: String,
    pub created_at: String,
}

#[derive(Debug, Clone)]
pub struct Note {
    pub id: i64,
    pub text: String,
}

pub const AGE_GROUPS: [&str; 4] = ["up_to_5", "up_to_10", "up_to_15", "adult"];
pub const DEFAULT_AGE_GROUP: &str = "up_to_10";
pub const DEFAULT_TARGET_MINUTES: i64 = 10;
pub const MIN_TARGET_MINUTES: i64 = 1;
pub const MAX_TARGET_MINUTES: i64 = 600;

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct StorySettings {
    pub target_minutes: i64,
    pub age_group: String,
    pub profile: String,
}

/// Bounds each history shown to the user: the scene list's and every scene's.
const MAX_REVISIONS_LISTED: i64 = 100;

/// `revisions.kind` of a snapshot of the scene list. Older builds also saved `story_text` ones, which stay unused.
pub const REVISION_KIND_SCENES: &str = "scenes";

/// `settings` key: what builds with the old chat protocol left for Claude has been dropped.
const SINGLE_TEXT_UPGRADE_KEY: &str = "single_text_upgrade";

/// `settings` key: the sessions of builds that took only complete scene lists have been dropped.
const SCENE_CHANGES_UPGRADE_KEY: &str = "scene_changes_upgrade";

/// How the notes of those builds about proposals and restored story texts begin.
const OBSOLETE_NOTE_STARTS: [&str; 3] = [
    "The user ACCEPTED your proposed story text",
    "The user REJECTED your proposed story text",
    "The user restored an earlier version of the story text",
];

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq)]
pub struct NewScene {
    pub text: String,
    pub image_prompt: String,
}

/// A scene of a list that is about to be saved or was snapshotted in a revision.
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq)]
pub struct SceneEntry {
    /// The id the scene keeps; `None` gets a new one. Revisions of older builds have none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<i64>,
    #[serde(flatten)]
    pub scene: NewScene,
}

/// `pending_notes.kind` of the note that carries the current scenes; only the newest one is kept.
const NOTE_KIND_SCENES: &str = "scenes";

const BUSY_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(5);

/// Adds a column to a table created by an older build (there is no migration framework).
/// Callers pass compile-time constants only.
fn ensure_column(
    conn: &Connection,
    table: &str,
    column: &str,
    definition: &str,
) -> Result<(), AppError> {
    let exists = conn
        .prepare(&format!(
            "SELECT 1 FROM pragma_table_info('{table}') WHERE name = ?1"
        ))?
        .exists([column])?;
    if !exists {
        conn.execute(
            &format!("ALTER TABLE {table} ADD COLUMN {column} {definition}"),
            [],
        )?;
    }
    Ok(())
}

pub fn init(conn: &Connection) -> Result<(), AppError> {
    // The embedded Claude console may write to this file concurrently.
    conn.busy_timeout(BUSY_TIMEOUT)?;
    conn.execute_batch(SCHEMA)?;
    ensure_column(conn, "scene_assets", "estimate_credits", "REAL")?;
    ensure_column(conn, "scene_assets", "started_at", "TEXT")?;
    ensure_column(conn, "scene_assets", "session_id", "TEXT")?;
    ensure_column(conn, "scene_assets", "flow_id", "TEXT")?;
    // What `file_path` was made from while the row describes a newer request (see `media::request_asset`).
    ensure_column(conn, "scene_assets", "file_source", "TEXT")?;
    ensure_column(conn, "scene_assets", "file_model_id", "TEXT")?;
    ensure_column(conn, "scene_assets", "file_voice_id", "TEXT")?;
    ensure_column(conn, "parked_scenes", "scene_id", "INTEGER")?;
    ensure_column(conn, "pending_notes", "kind", "TEXT")?;
    ensure_column(conn, "messages", "changes", "TEXT")?;
    // Fingerprint of the scenes as the reply left them (`scenes_fingerprint`).
    ensure_column(conn, "messages", "scenes_after", "TEXT")?;
    ensure_column(conn, "messages", "rejected", "INTEGER")?;
    drop_old_protocol_leftovers(conn)?;
    drop_full_list_sessions(conn)?;
    Ok(())
}

/// Once per database: forgets the Claude sessions, as a resumed one keeps its old system prompt, which still asks for
/// `story_text`, and the unsent notes about that flow.
fn drop_old_protocol_leftovers(conn: &Connection) -> Result<(), AppError> {
    if get_setting(conn, SINGLE_TEXT_UPGRADE_KEY)?.is_some() {
        return Ok(());
    }
    let tx = conn.unchecked_transaction()?;
    tx.execute("DELETE FROM chat_sessions", [])?;
    for start in OBSOLETE_NOTE_STARTS {
        tx.execute(
            "DELETE FROM pending_notes WHERE instr(text, ?1) = 1",
            [start],
        )?;
    }
    set_setting(&tx, SINGLE_TEXT_UPGRADE_KEY, "done")?;
    tx.commit()?;
    Ok(())
}

/// Once per database: forgets the Claude sessions, as a resumed one keeps its old system prompt, which asks for
/// the complete scene list.
fn drop_full_list_sessions(conn: &Connection) -> Result<(), AppError> {
    if get_setting(conn, SCENE_CHANGES_UPGRADE_KEY)?.is_some() {
        return Ok(());
    }
    let tx = conn.unchecked_transaction()?;
    tx.execute("DELETE FROM chat_sessions", [])?;
    set_setting(&tx, SCENE_CHANGES_UPGRADE_KEY, "done")?;
    tx.commit()?;
    Ok(())
}

pub fn create_story(conn: &Connection, title: &str, text: &str) -> Result<Story, AppError> {
    conn.execute(
        "INSERT INTO stories (title, text) VALUES (?1, ?2)",
        params![title, text],
    )?;
    Ok(Story {
        id: conn.last_insert_rowid(),
        title: title.to_string(),
        text: text.to_string(),
    })
}

pub fn list_stories(conn: &Connection) -> Result<Vec<Story>, AppError> {
    let mut stmt = conn.prepare("SELECT id, title, text FROM stories ORDER BY id DESC")?;
    let rows = stmt.query_map([], |row| {
        Ok(Story {
            id: row.get(0)?,
            title: row.get(1)?,
            text: row.get(2)?,
        })
    })?;
    Ok(rows.collect::<Result<Vec<_>, _>>()?)
}

pub fn get_story(conn: &Connection, id: i64) -> Result<Story, AppError> {
    conn.query_row(
        "SELECT id, title, text FROM stories WHERE id = ?1",
        [id],
        |row| {
            Ok(Story {
                id: row.get(0)?,
                title: row.get(1)?,
                text: row.get(2)?,
            })
        },
    )
    .map_err(|_| AppError::new(format!("story {id} not found")))
}

pub fn delete_story(conn: &Connection, id: i64) -> Result<(), AppError> {
    conn.execute("DELETE FROM stories WHERE id = ?1", [id])?;
    Ok(())
}

pub fn list_scenes(conn: &Connection, story_id: i64) -> Result<Vec<Scene>, AppError> {
    let mut stmt = conn.prepare(
        "SELECT id, position, text, image_prompt FROM scenes
         WHERE story_id = ?1 ORDER BY position",
    )?;
    let rows = stmt.query_map([story_id], |row| {
        Ok(Scene {
            id: row.get(0)?,
            position: row.get(1)?,
            text: row.get(2)?,
            image_prompt: row.get(3)?,
        })
    })?;
    Ok(rows.collect::<Result<Vec<_>, _>>()?)
}

/// The scenes in the shape lists are edited and snapshotted in.
pub fn scene_entries(conn: &Connection, story_id: i64) -> Result<Vec<SceneEntry>, AppError> {
    Ok(list_scenes(conn, story_id)?
        .into_iter()
        .map(|s| SceneEntry {
            id: Some(s.id),
            scene: NewScene {
                text: s.text,
                image_prompt: s.image_prompt,
            },
        })
        .collect())
}

/// Tells whether two scene lists are the same: ids, order, texts and prompts.
fn scenes_fingerprint(scenes: &[SceneEntry]) -> Result<String, AppError> {
    let json = serde_json::to_vec(scenes)
        .map_err(|e| AppError::new(format!("cannot fingerprint scenes: {e}")))?;
    Ok(URL_SAFE_NO_PAD.encode(Sha256::digest(json)))
}

/// Atomically replaces all scenes of a story with a list that has no ids (Claude's). Each scene's media moves with
/// it, and a scene that continues an old one keeps its id. Tests set scenes up with it.
#[cfg(test)]
pub fn replace_scenes(
    conn: &mut Connection,
    story_id: i64,
    scenes: &[NewScene],
) -> Result<(), AppError> {
    let tx = conn.transaction()?;
    let entries = scene_moves::follow_and_identify(&tx, story_id, scenes)?;
    write_scenes(&tx, story_id, &entries)?;
    tx.commit()?;
    Ok(())
}

/// Writes the scene rows in list order and returns their ids. A scene that keeps its id but changes its text or
/// prompt has the previous pair saved to its history. The media is not touched: move it with `scene_moves` first,
/// in the same transaction.
pub fn write_scenes(
    conn: &Connection,
    story_id: i64,
    scenes: &[SceneEntry],
) -> Result<Vec<i64>, AppError> {
    save_scene_versions(conn, story_id, scenes)?;
    conn.execute("DELETE FROM scenes WHERE story_id = ?1", [story_id])?;
    let mut ids = Vec::with_capacity(scenes.len());
    for (index, entry) in scenes.iter().enumerate() {
        conn.execute(
            "INSERT INTO scenes (id, story_id, position, text, image_prompt) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                entry.id,
                story_id,
                index as i64,
                entry.scene.text,
                entry.scene.image_prompt
            ],
        )?;
        ids.push(conn.last_insert_rowid());
    }
    Ok(ids)
}

/// Call before the old rows are deleted.
fn save_scene_versions(
    conn: &Connection,
    story_id: i64,
    scenes: &[SceneEntry],
) -> Result<(), AppError> {
    for old in list_scenes(conn, story_id)? {
        let changed = scenes.iter().any(|entry| {
            entry.id == Some(old.id)
                && (entry.scene.text != old.text || entry.scene.image_prompt != old.image_prompt)
        });
        if changed && !(old.text.is_empty() && old.image_prompt.is_empty()) {
            conn.execute(
                "INSERT INTO scene_versions (story_id, scene_id, text, image_prompt) VALUES (?1, ?2, ?3, ?4)",
                params![story_id, old.id, old.text, old.image_prompt],
            )?;
        }
    }
    Ok(())
}

fn scene_version_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<SceneVersion> {
    Ok(SceneVersion {
        id: row.get(0)?,
        scene_id: row.get(1)?,
        text: row.get(2)?,
        image_prompt: row.get(3)?,
        created_at: row.get(4)?,
    })
}

/// Newest first.
pub fn list_scene_versions(
    conn: &Connection,
    story_id: i64,
    scene_id: i64,
) -> Result<Vec<SceneVersion>, AppError> {
    let mut stmt = conn.prepare(
        "SELECT id, scene_id, text, image_prompt, created_at FROM scene_versions
         WHERE story_id = ?1 AND scene_id = ?2 ORDER BY id DESC LIMIT ?3",
    )?;
    let rows = stmt.query_map(
        params![story_id, scene_id, MAX_REVISIONS_LISTED],
        scene_version_from_row,
    )?;
    Ok(rows.collect::<Result<Vec<_>, _>>()?)
}

/// A version of one of this story's scenes.
pub fn get_scene_version(
    conn: &Connection,
    story_id: i64,
    id: i64,
) -> Result<SceneVersion, AppError> {
    conn.query_row(
        "SELECT id, scene_id, text, image_prompt, created_at FROM scene_versions
         WHERE story_id = ?1 AND id = ?2",
        params![story_id, id],
        scene_version_from_row,
    )
    .map_err(|_| AppError::new(format!("scene version {id} not found")))
}

/// Saves a chat message and returns its id.
pub fn add_message(
    conn: &Connection,
    story_id: i64,
    role: &str,
    content: &str,
    scenes_changed: bool,
) -> Result<i64, AppError> {
    conn.execute(
        "INSERT INTO messages (story_id, role, content, scenes_changed) VALUES (?1, ?2, ?3, ?4)",
        params![story_id, role, content, scenes_changed],
    )?;
    Ok(conn.last_insert_rowid())
}

/// Records what a reply did to the scenes; `after` is the list it left.
pub fn set_message_changes(
    conn: &Connection,
    message_id: i64,
    changes: &SceneChanges,
    after: &[SceneEntry],
) -> Result<(), AppError> {
    let json = serde_json::to_string(changes)
        .map_err(|e| AppError::new(format!("cannot save the changes: {e}")))?;
    conn.execute(
        "UPDATE messages SET changes = ?2, scenes_after = ?3 WHERE id = ?1",
        params![message_id, json, scenes_fingerprint(after)?],
    )?;
    Ok(())
}

pub fn set_message_rejected(conn: &Connection, message_id: i64) -> Result<(), AppError> {
    conn.execute(
        "UPDATE messages SET rejected = 1 WHERE id = ?1",
        [message_id],
    )?;
    Ok(())
}

pub fn list_messages(conn: &Connection, story_id: i64) -> Result<Vec<Message>, AppError> {
    let now = scenes_fingerprint(&scene_entries(conn, story_id)?)?;
    let mut stmt = conn.prepare(
        "SELECT id, role, content, scenes_changed, changes, scenes_after, COALESCE(rejected, 0)
         FROM messages WHERE story_id = ?1 ORDER BY id",
    )?;
    let rows = stmt.query_map([story_id], |row| {
        let saved: Option<String> = row.get(4)?;
        let after: Option<String> = row.get(5)?;
        // Unreadable changes are only not shown: the chat itself stays usable.
        let mut changes: Option<SceneChanges> =
            saved.and_then(|json| serde_json::from_str(&json).ok());
        if let Some(changes) = &mut changes
            && after.as_ref() != Some(&now)
        {
            changes.undo_revision_id = None;
        }
        Ok(Message {
            id: row.get(0)?,
            role: row.get(1)?,
            content: row.get(2)?,
            scenes_changed: row.get(3)?,
            changes,
            rejected: row.get(6)?,
        })
    })?;
    Ok(rows.collect::<Result<Vec<_>, _>>()?)
}

pub fn add_revision(
    conn: &Connection,
    story_id: i64,
    kind: &str,
    payload: &str,
) -> Result<i64, AppError> {
    conn.execute(
        "INSERT INTO revisions (story_id, kind, payload) VALUES (?1, ?2, ?3)",
        params![story_id, kind, payload],
    )?;
    Ok(conn.last_insert_rowid())
}

fn revision_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<Revision> {
    Ok(Revision {
        id: row.get(0)?,
        story_id: row.get(1)?,
        kind: row.get(2)?,
        payload: row.get(3)?,
        created_at: row.get(4)?,
    })
}

/// The scene list's revisions, newest first.
pub fn list_revisions(conn: &Connection, story_id: i64) -> Result<Vec<Revision>, AppError> {
    let mut stmt = conn.prepare(
        "SELECT id, story_id, kind, payload, created_at FROM revisions
         WHERE story_id = ?1 AND kind = ?2 ORDER BY id DESC LIMIT ?3",
    )?;
    let rows = stmt.query_map(
        params![story_id, REVISION_KIND_SCENES, MAX_REVISIONS_LISTED],
        revision_from_row,
    )?;
    Ok(rows.collect::<Result<Vec<_>, _>>()?)
}

pub fn get_revision(conn: &Connection, id: i64) -> Result<Revision, AppError> {
    conn.query_row(
        "SELECT id, story_id, kind, payload, created_at FROM revisions WHERE id = ?1",
        [id],
        revision_from_row,
    )
    .map_err(|_| AppError::new(format!("revision {id} not found")))
}

/// A note that stays until a chat turn has sent it; nothing replaces it.
pub fn add_note(conn: &Connection, story_id: i64, text: &str) -> Result<(), AppError> {
    conn.execute(
        "INSERT INTO pending_notes (story_id, text) VALUES (?1, ?2)",
        params![story_id, text],
    )?;
    Ok(())
}

/// Replaces the pending note about the scenes. A new row, not an update: a chat turn that is running deletes the
/// ids it read, and the newer note must survive that.
pub fn set_scenes_note(conn: &Connection, story_id: i64, text: &str) -> Result<(), AppError> {
    delete_scenes_note(conn, story_id)?;
    conn.execute(
        "INSERT INTO pending_notes (story_id, text, kind) VALUES (?1, ?2, ?3)",
        params![story_id, text, NOTE_KIND_SCENES],
    )?;
    Ok(())
}

pub fn delete_scenes_note(conn: &Connection, story_id: i64) -> Result<(), AppError> {
    conn.execute(
        "DELETE FROM pending_notes WHERE story_id = ?1 AND kind = ?2",
        params![story_id, NOTE_KIND_SCENES],
    )?;
    Ok(())
}

pub fn list_notes(conn: &Connection, story_id: i64) -> Result<Vec<Note>, AppError> {
    let mut stmt =
        conn.prepare("SELECT id, text FROM pending_notes WHERE story_id = ?1 ORDER BY id")?;
    let rows = stmt.query_map([story_id], |row| {
        Ok(Note {
            id: row.get(0)?,
            text: row.get(1)?,
        })
    })?;
    Ok(rows.collect::<Result<Vec<_>, _>>()?)
}

pub fn delete_notes(conn: &Connection, ids: &[i64]) -> Result<(), AppError> {
    for id in ids {
        conn.execute("DELETE FROM pending_notes WHERE id = ?1", [id])?;
    }
    Ok(())
}

/// Per-story settings; stories without saved settings get the defaults.
pub fn get_story_settings(
    conn: &Connection,
    story_id: i64,
    default_profile: &str,
) -> Result<StorySettings, AppError> {
    let mut stmt = conn.prepare(
        "SELECT target_minutes, age_group, profile FROM story_settings WHERE story_id = ?1",
    )?;
    let mut rows = stmt.query([story_id])?;
    let saved = rows
        .next()?
        .map(|row| -> rusqlite::Result<StorySettings> {
            Ok(StorySettings {
                target_minutes: row.get(0)?,
                age_group: row.get(1)?,
                profile: row.get(2)?,
            })
        })
        .transpose()?;
    Ok(saved.unwrap_or_else(|| StorySettings {
        target_minutes: DEFAULT_TARGET_MINUTES,
        age_group: DEFAULT_AGE_GROUP.to_owned(),
        profile: default_profile.to_owned(),
    }))
}

/// Validates minutes and age group; the caller validates the profile id.
pub fn set_story_settings(
    conn: &Connection,
    story_id: i64,
    settings: &StorySettings,
) -> Result<(), AppError> {
    if !(MIN_TARGET_MINUTES..=MAX_TARGET_MINUTES).contains(&settings.target_minutes) {
        return Err(AppError::new(format!(
            "target length must be {MIN_TARGET_MINUTES}-{MAX_TARGET_MINUTES} minutes"
        )));
    }
    if !AGE_GROUPS.contains(&settings.age_group.as_str()) {
        return Err(AppError::new(format!(
            "unknown audience: {}",
            settings.age_group
        )));
    }
    conn.execute(
        "INSERT INTO story_settings (story_id, target_minutes, age_group, profile) VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT(story_id) DO UPDATE SET target_minutes = excluded.target_minutes,
            age_group = excluded.age_group, profile = excluded.profile",
        params![story_id, settings.target_minutes, settings.age_group, settings.profile],
    )?;
    Ok(())
}

/// Forgets the Claude session so the next turn rebuilds context from history
/// (a resumed session keeps its old system prompt).
pub fn delete_session(conn: &Connection, story_id: i64) -> Result<(), AppError> {
    conn.execute("DELETE FROM chat_sessions WHERE story_id = ?1", [story_id])?;
    Ok(())
}

pub fn get_session(conn: &Connection, story_id: i64) -> Result<Option<String>, AppError> {
    let mut stmt = conn.prepare("SELECT session_id FROM chat_sessions WHERE story_id = ?1")?;
    let mut rows = stmt.query([story_id])?;
    Ok(rows.next()?.map(|row| row.get(0)).transpose()?)
}

pub fn set_session(conn: &Connection, story_id: i64, session_id: &str) -> Result<(), AppError> {
    conn.execute(
        "INSERT INTO chat_sessions (story_id, session_id) VALUES (?1, ?2)
         ON CONFLICT(story_id) DO UPDATE SET session_id = excluded.session_id",
        params![story_id, session_id],
    )?;
    Ok(())
}

pub fn get_setting(conn: &Connection, key: &str) -> Result<Option<String>, AppError> {
    let mut stmt = conn.prepare("SELECT value FROM settings WHERE key = ?1")?;
    let mut rows = stmt.query([key])?;
    Ok(rows.next()?.map(|row| row.get(0)).transpose()?)
}

pub fn set_setting(conn: &Connection, key: &str, value: &str) -> Result<(), AppError> {
    conn.execute(
        "INSERT INTO settings (key, value) VALUES (?1, ?2)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        params![key, value],
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn memory_db() -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        init(&conn).unwrap();
        conn
    }

    fn scene(text: &str) -> NewScene {
        NewScene {
            text: text.into(),
            image_prompt: format!("prompt for {text}"),
        }
    }

    #[test]
    fn creates_and_lists_stories_newest_first() {
        let conn = memory_db();
        create_story(&conn, "A", "text a").unwrap();
        create_story(&conn, "B", "text b").unwrap();

        let titles: Vec<_> = list_stories(&conn)
            .unwrap()
            .into_iter()
            .map(|s| s.title)
            .collect();

        assert_eq!(titles, ["B", "A"]);
    }

    #[test]
    fn replace_scenes_overwrites_previous_and_keeps_order() {
        let mut conn = memory_db();
        let story = create_story(&conn, "A", "t").unwrap();
        replace_scenes(&mut conn, story.id, &[scene("old")]).unwrap();

        replace_scenes(&mut conn, story.id, &[scene("one"), scene("two")]).unwrap();

        let texts: Vec<_> = list_scenes(&conn, story.id)
            .unwrap()
            .into_iter()
            .map(|s| s.text)
            .collect();
        assert_eq!(texts, ["one", "two"]);
    }

    #[test]
    fn deleting_story_removes_its_scenes() {
        let mut conn = memory_db();
        let story = create_story(&conn, "A", "t").unwrap();
        replace_scenes(&mut conn, story.id, &[scene("one")]).unwrap();

        delete_story(&conn, story.id).unwrap();

        assert!(list_scenes(&conn, story.id).unwrap().is_empty());
    }

    #[test]
    fn get_story_errors_when_missing() {
        let conn = memory_db();
        assert!(get_story(&conn, 42).is_err());
    }

    #[test]
    fn messages_keep_order_and_cascade_on_story_delete() {
        let conn = memory_db();
        let story = create_story(&conn, "A", "t").unwrap();
        add_message(&conn, story.id, "user", "hi", false).unwrap();
        add_message(&conn, story.id, "assistant", "hello", true).unwrap();

        let messages = list_messages(&conn, story.id).unwrap();
        assert_eq!(
            messages
                .iter()
                .map(|m| m.content.as_str())
                .collect::<Vec<_>>(),
            ["hi", "hello"]
        );
        assert!(messages[1].scenes_changed);

        delete_story(&conn, story.id).unwrap();
        assert!(list_messages(&conn, story.id).unwrap().is_empty());
    }

    #[test]
    fn session_is_upserted_per_story() {
        let conn = memory_db();
        let story = create_story(&conn, "A", "t").unwrap();
        assert_eq!(get_session(&conn, story.id).unwrap(), None);

        set_session(&conn, story.id, "s1").unwrap();
        set_session(&conn, story.id, "s2").unwrap();

        assert_eq!(get_session(&conn, story.id).unwrap().as_deref(), Some("s2"));
    }

    #[test]
    fn ensure_column_adds_a_missing_column_once() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch("CREATE TABLE t (a INTEGER)").unwrap();
        ensure_column(&conn, "t", "b", "REAL").unwrap();
        ensure_column(&conn, "t", "b", "REAL").unwrap();
        conn.execute("INSERT INTO t (a, b) VALUES (1, 2.5)", [])
            .unwrap();
        let b: f64 = conn
            .query_row("SELECT b FROM t", [], |row| row.get(0))
            .unwrap();
        assert_eq!(b, 2.5);
    }

    #[test]
    fn init_upgrades_the_tables_of_an_older_build_and_keeps_their_rows() {
        let conn = memory_db();
        let story = create_story(&conn, "A", "t").unwrap();
        add_note(&conn, story.id, "kept").unwrap();
        conn.execute_batch(
            "ALTER TABLE pending_notes DROP COLUMN kind;
             ALTER TABLE parked_scenes DROP COLUMN scene_id;",
        )
        .unwrap();

        init(&conn).unwrap();
        set_scenes_note(&conn, story.id, "scenes").unwrap();

        let notes: Vec<String> = list_notes(&conn, story.id)
            .unwrap()
            .into_iter()
            .map(|n| n.text)
            .collect();
        assert_eq!(notes, ["kept", "scenes"]);
    }

    #[test]
    fn settings_are_upserted() {
        let conn = memory_db();
        assert_eq!(get_setting(&conn, "model").unwrap(), None);

        set_setting(&conn, "model", "a").unwrap();
        set_setting(&conn, "model", "b").unwrap();

        assert_eq!(get_setting(&conn, "model").unwrap().as_deref(), Some("b"));
    }

    #[test]
    fn story_settings_default_then_override_and_validate() {
        let conn = memory_db();
        let story = create_story(&conn, "A", "t").unwrap();
        let defaults = get_story_settings(&conn, story.id, "fairy_tale").unwrap();
        assert_eq!(
            (defaults.target_minutes, defaults.age_group.as_str()),
            (10, "up_to_10")
        );

        let custom = StorySettings {
            target_minutes: 5,
            age_group: "up_to_5".into(),
            profile: "novel".into(),
        };
        set_story_settings(&conn, story.id, &custom).unwrap();
        assert_eq!(
            get_story_settings(&conn, story.id, "fairy_tale").unwrap(),
            custom
        );

        let too_long = StorySettings {
            target_minutes: 9999,
            ..custom.clone()
        };
        assert!(set_story_settings(&conn, story.id, &too_long).is_err());
        let bad_age = StorySettings {
            age_group: "toddler".into(),
            ..custom
        };
        assert!(set_story_settings(&conn, story.id, &bad_age).is_err());
    }

    #[test]
    fn notes_about_the_old_story_text_flow_are_dropped_once_on_upgrade() {
        let conn = memory_db();
        let story = create_story(&conn, "A", "t").unwrap();
        for note in [
            "The user ACCEPTED your proposed story text; it is now the story's saved text.",
            "The user REJECTED your proposed story text; the saved story text is unchanged.",
            "The user restored an earlier version of the story text. The saved story text is now:\nx",
            "The user restored an earlier version of the scenes. The current scenes are now:\n[]",
        ] {
            add_note(&conn, story.id, note).unwrap();
        }
        conn.execute(
            "DELETE FROM settings WHERE key = ?1",
            [SINGLE_TEXT_UPGRADE_KEY],
        )
        .unwrap();

        init(&conn).unwrap();

        let left = list_notes(&conn, story.id).unwrap();
        assert_eq!(left.len(), 1);
        assert!(left[0].text.contains("version of the scenes"));
    }

    #[test]
    fn saved_sessions_are_dropped_once_on_upgrade() {
        let conn = memory_db();
        let story = create_story(&conn, "A", "t").unwrap();
        set_session(&conn, story.id, "old").unwrap();
        conn.execute(
            "DELETE FROM settings WHERE key = ?1",
            [SINGLE_TEXT_UPGRADE_KEY],
        )
        .unwrap();

        init(&conn).unwrap();
        assert_eq!(get_session(&conn, story.id).unwrap(), None);

        set_session(&conn, story.id, "new").unwrap();
        init(&conn).unwrap();
        assert_eq!(
            get_session(&conn, story.id).unwrap().as_deref(),
            Some("new")
        );
    }

    #[test]
    fn story_text_revisions_of_older_builds_do_not_use_up_the_listed_ones() {
        let conn = memory_db();
        let story = create_story(&conn, "A", "t").unwrap();
        let kept = add_revision(&conn, story.id, REVISION_KIND_SCENES, "[]").unwrap();
        for _ in 0..MAX_REVISIONS_LISTED {
            add_revision(&conn, story.id, "story_text", "old").unwrap();
        }

        let listed: Vec<i64> = list_revisions(&conn, story.id)
            .unwrap()
            .into_iter()
            .map(|r| r.id)
            .collect();

        assert_eq!(listed, [kept]);
    }

    #[test]
    fn delete_session_forgets_it() {
        let conn = memory_db();
        let story = create_story(&conn, "A", "t").unwrap();
        set_session(&conn, story.id, "s1").unwrap();
        delete_session(&conn, story.id).unwrap();
        assert_eq!(get_session(&conn, story.id).unwrap(), None);
    }

    #[test]
    fn messages_of_an_older_build_survive_the_upgrade() {
        let conn = memory_db();
        let story = create_story(&conn, "A", "t").unwrap();
        add_message(&conn, story.id, "assistant", "old", true).unwrap();
        set_session(&conn, story.id, "full list prompt").unwrap();
        conn.execute_batch(
            "ALTER TABLE messages DROP COLUMN changes;
             ALTER TABLE messages DROP COLUMN scenes_after;
             ALTER TABLE messages DROP COLUMN rejected;",
        )
        .unwrap();
        conn.execute(
            "DELETE FROM settings WHERE key = ?1",
            [SCENE_CHANGES_UPGRADE_KEY],
        )
        .unwrap();

        init(&conn).unwrap();

        let messages = list_messages(&conn, story.id).unwrap();
        assert_eq!(messages[0].content, "old");
        assert!(messages[0].scenes_changed && !messages[0].rejected);
        assert_eq!(messages[0].changes, None);
        assert_eq!(get_session(&conn, story.id).unwrap(), None);

        set_session(&conn, story.id, "new").unwrap();
        init(&conn).unwrap();
        assert_eq!(
            get_session(&conn, story.id).unwrap().as_deref(),
            Some("new")
        );
    }
}
