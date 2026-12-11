mod actions;
mod audio_queue;
mod characters;
mod chat;
mod claude;
mod collect;
mod db;
mod error;
mod image_queue;
mod loudness;
mod media;
mod media_queue;
mod music;
mod music_bed;
mod profiles;
mod scene_changes;
mod scene_moves;
mod slot;
mod stats;
mod subtitles;
mod thumbnail;
mod upscale;
mod video;
mod youtube;

use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::{Mutex, MutexGuard};

use rusqlite::Connection;
use tauri::{Emitter, Manager, State};

use db::{Message, Scene, Story, StorySettings};
use error::AppError;
use slot::Slot;
use stats::StoryStats;

struct AppState {
    db: Mutex<Connection>,
    workspace: PathBuf,
    /// The one video export, draft or final, that may run; `cancel_export` stops it.
    export: Slot,
}

impl AppState {
    fn profiles_dir(&self) -> PathBuf {
        self.workspace.join("profiles")
    }
}

impl AppState {
    fn conn(&self) -> Result<MutexGuard<'_, Connection>, AppError> {
        self.db
            .lock()
            .map_err(|_| AppError::new("database lock poisoned"))
    }
}

const MODEL_SETTING: &str = "model";

#[derive(serde::Serialize)]
struct ModelsInfo {
    options: Vec<ModelOptionDto>,
    selected: String,
}

#[derive(serde::Serialize)]
struct ModelOptionDto {
    id: &'static str,
    label: &'static str,
}

fn selected_model(conn: &Connection) -> Result<String, AppError> {
    Ok(db::get_setting(conn, MODEL_SETTING)?
        .filter(|id| claude::is_known_model(id))
        .unwrap_or_else(|| claude::DEFAULT_MODEL.to_owned()))
}

#[derive(serde::Serialize)]
struct RevisionDto {
    id: i64,
    created_at: String,
    summary: String,
}

fn revision_summary(revision: &db::Revision) -> String {
    let count = serde_json::from_str::<Vec<serde_json::Value>>(&revision.payload)
        .map(|scenes| scenes.len())
        .unwrap_or(0);
    format!("{count} сцен")
}

#[derive(serde::Serialize)]
struct StoryDetail {
    story: Story,
    scenes: Vec<Scene>,
    messages: Vec<Message>,
    settings: StorySettings,
    stats: StoryStats,
}

fn load_detail(conn: &Connection, id: i64) -> Result<StoryDetail, AppError> {
    let story = db::get_story(conn, id)?;
    let scenes = db::list_scenes(conn, id)?;
    let settings = db::get_story_settings(conn, id, profiles::DEFAULT_PROFILE)?;
    Ok(StoryDetail {
        stats: stats::estimate(&story, &scenes, &settings),
        messages: db::list_messages(conn, id)?,
        story,
        scenes,
        settings,
    })
}

#[derive(serde::Serialize)]
struct InsertedScene {
    detail: StoryDetail,
    scene_id: i64,
}

#[derive(serde::Serialize)]
struct DeletedScene {
    detail: StoryDetail,
    /// Restoring this revision undoes the removal.
    revision_id: i64,
}

#[derive(serde::Serialize)]
struct ProfileDto {
    id: String,
    label: String,
    builtin: bool,
}

#[derive(serde::Serialize)]
struct ProfilesInfo {
    options: Vec<ProfileDto>,
    /// Folder where users can drop their own `.md` profiles.
    custom_dir: String,
}

#[tauri::command]
fn list_stories(state: State<'_, AppState>) -> Result<Vec<Story>, AppError> {
    db::list_stories(&*state.conn()?)
}

#[tauri::command]
fn create_story(
    state: State<'_, AppState>,
    title: String,
    text: String,
) -> Result<Story, AppError> {
    let (title, text) = (title.trim(), text.trim());
    if title.is_empty() || text.is_empty() {
        return Err(AppError::new("title and text must not be empty"));
    }
    db::create_story(&*state.conn()?, title, text)
}

#[tauri::command]
fn delete_story(state: State<'_, AppState>, id: i64) -> Result<(), AppError> {
    db::delete_story(&*state.conn()?, id)
}

#[tauri::command]
fn get_story(state: State<'_, AppState>, id: i64) -> Result<StoryDetail, AppError> {
    load_detail(&*state.conn()?, id)
}

#[tauri::command]
fn list_profiles(state: State<'_, AppState>) -> ProfilesInfo {
    let dir = state.profiles_dir();
    ProfilesInfo {
        options: profiles::list(&dir)
            .into_iter()
            .map(|p| ProfileDto {
                id: p.id,
                label: p.label,
                builtin: p.builtin,
            })
            .collect(),
        custom_dir: dir.display().to_string(),
    }
}

/// Saves audience, target length and writing profile. The Claude session is dropped so the
/// next message starts fresh under the new system prompt, rebuilt from the saved history.
#[tauri::command]
fn set_story_settings(
    state: State<'_, AppState>,
    id: i64,
    target_minutes: i64,
    age_group: String,
    profile: String,
) -> Result<StoryDetail, AppError> {
    if profiles::find(&state.profiles_dir(), &profile).is_none() {
        return Err(AppError::new(format!("unknown profile: {profile}")));
    }
    let conn = state.conn()?;
    db::get_story(&conn, id)?;
    let settings = StorySettings {
        target_minutes,
        age_group,
        profile,
    };
    db::set_story_settings(&conn, id, &settings)?;
    // The profile decides the voice of a story that has none chosen.
    media::retarget_queued(&conn, id)?;
    db::delete_session(&conn, id)?;
    load_detail(&conn, id)
}

#[tauri::command]
fn get_models(state: State<'_, AppState>) -> Result<ModelsInfo, AppError> {
    Ok(ModelsInfo {
        options: claude::MODELS
            .iter()
            .map(|m| ModelOptionDto {
                id: m.id,
                label: m.label,
            })
            .collect(),
        selected: selected_model(&*state.conn()?)?,
    })
}

#[tauri::command]
fn set_model(state: State<'_, AppState>, id: String) -> Result<(), AppError> {
    if !claude::is_known_model(&id) {
        return Err(AppError::new(format!("unknown model: {id}")));
    }
    db::set_setting(&*state.conn()?, MODEL_SETTING, &id)
}

#[tauri::command]
fn list_revisions(state: State<'_, AppState>, story_id: i64) -> Result<Vec<RevisionDto>, AppError> {
    Ok(db::list_revisions(&*state.conn()?, story_id)?
        .into_iter()
        .map(|r| RevisionDto {
            summary: revision_summary(&r),
            id: r.id,
            created_at: r.created_at,
        })
        .collect())
}

#[tauri::command]
fn restore_revision(state: State<'_, AppState>, revision_id: i64) -> Result<StoryDetail, AppError> {
    let mut conn = state.conn()?;
    let story_id = actions::restore_revision(&mut conn, revision_id)?;
    load_detail(&conn, story_id)
}

#[tauri::command]
fn list_scene_versions(
    state: State<'_, AppState>,
    story_id: i64,
    scene_id: i64,
) -> Result<Vec<db::SceneVersion>, AppError> {
    db::list_scene_versions(&*state.conn()?, story_id, scene_id)
}

#[tauri::command]
fn restore_scene_version(
    state: State<'_, AppState>,
    id: i64,
    version_id: i64,
) -> Result<StoryDetail, AppError> {
    let mut conn = state.conn()?;
    actions::restore_scene_version(&mut conn, id, version_id)?;
    load_detail(&conn, id)
}

#[tauri::command]
fn insert_scene(
    state: State<'_, AppState>,
    id: i64,
    after_scene_id: i64,
) -> Result<InsertedScene, AppError> {
    let mut conn = state.conn()?;
    let scene_id = actions::insert_scene(&mut conn, id, after_scene_id)?;
    Ok(InsertedScene {
        detail: load_detail(&conn, id)?,
        scene_id,
    })
}

#[tauri::command]
fn delete_scene(
    state: State<'_, AppState>,
    id: i64,
    scene_id: i64,
) -> Result<DeletedScene, AppError> {
    let mut conn = state.conn()?;
    let revision_id = actions::delete_scene(&mut conn, id, scene_id)?;
    Ok(DeletedScene {
        detail: load_detail(&conn, id)?,
        revision_id,
    })
}

#[tauri::command]
fn move_scene(
    state: State<'_, AppState>,
    id: i64,
    scene_id: i64,
    to: i64,
) -> Result<StoryDetail, AppError> {
    let mut conn = state.conn()?;
    actions::move_scene(&mut conn, id, scene_id, to)?;
    load_detail(&conn, id)
}

#[tauri::command]
fn update_scene(
    state: State<'_, AppState>,
    id: i64,
    scene_id: i64,
    text: String,
    image_prompt: String,
) -> Result<StoryDetail, AppError> {
    let mut conn = state.conn()?;
    actions::update_scene(&mut conn, id, scene_id, text, image_prompt)?;
    load_detail(&conn, id)
}

#[derive(serde::Serialize)]
struct MediaInfo {
    story_id: i64,
    image_model: String,
    image_models: &'static [media::ImageModel],
    voice_id: String,
    voices: &'static [media::Voice],
    speech_credits_per_char: f64,
    prices_measured_on: &'static str,
    media_dir: String,
    assets: Vec<media::SceneAsset>,
    references: Vec<media::SceneReference>,
    /// Recurring characters of the story and the scenes each one is switched off for.
    characters: Vec<characters::Character>,
    character_off: Vec<characters::SceneCharacterOff>,
    /// The exported video in the story's media folder, once there is one.
    video: Option<String>,
    /// The finished low-resolution draft, once there is one.
    draft: Option<String>,
    /// The draft was built after the final video, or there is no final video.
    draft_newer: bool,
}

fn load_media(state: &AppState, conn: &Connection, story_id: i64) -> Result<MediaInfo, AppError> {
    db::get_story(conn, story_id)?;
    let media_dir = media::story_media_dir(&state.workspace, story_id);
    Ok(MediaInfo {
        story_id,
        image_model: media::image_model(conn, story_id)?,
        image_models: &media::IMAGE_MODELS,
        voice_id: media::voice_id(conn, story_id)?,
        voices: &media::VOICES,
        speech_credits_per_char: media::SPEECH_CREDITS_PER_CHAR,
        prices_measured_on: media::PRICES_MEASURED_ON,
        media_dir: media_dir.display().to_string(),
        assets: media::list_assets(conn, story_id)?,
        references: media::list_references(conn, story_id)?,
        characters: characters::list(conn, story_id)?,
        character_off: characters::list_off(conn, story_id)?,
        video: video::existing_video(&media_dir),
        draft: video::existing_draft(&media_dir),
        draft_newer: video::draft_is_newer(&media_dir),
    })
}

#[tauri::command]
fn get_media(state: State<'_, AppState>, story_id: i64) -> Result<MediaInfo, AppError> {
    load_media(&state, &*state.conn()?, story_id)
}

#[tauri::command]
fn set_image_model(
    state: State<'_, AppState>,
    story_id: i64,
    model_id: String,
) -> Result<MediaInfo, AppError> {
    let conn = state.conn()?;
    media::set_image_model(&conn, story_id, &model_id)?;
    load_media(&state, &conn, story_id)
}

#[tauri::command]
fn set_voice(
    state: State<'_, AppState>,
    story_id: i64,
    voice_id: String,
) -> Result<MediaInfo, AppError> {
    let conn = state.conn()?;
    media::set_voice(&conn, story_id, &voice_id)?;
    load_media(&state, &conn, story_id)
}

#[tauri::command]
fn request_asset(
    state: State<'_, AppState>,
    story_id: i64,
    position: i64,
    kind: String,
) -> Result<MediaInfo, AppError> {
    let conn = state.conn()?;
    media::request_asset(&conn, story_id, position, &kind)?;
    load_media(&state, &conn, story_id)
}

#[tauri::command]
fn cancel_request(
    state: State<'_, AppState>,
    story_id: i64,
    position: i64,
    kind: String,
) -> Result<MediaInfo, AppError> {
    let conn = state.conn()?;
    media::cancel_request(&conn, story_id, position, &kind)?;
    load_media(&state, &conn, story_id)
}

#[tauri::command]
fn cancel_queue(state: State<'_, AppState>, story_id: i64) -> Result<MediaInfo, AppError> {
    let conn = state.conn()?;
    media::cancel_queue(&conn, story_id)?;
    load_media(&state, &conn, story_id)
}

/// Whether a scene position lies in the optional inclusive range (no bound = open end).
fn in_range(position: i64, from: Option<i64>, to: Option<i64>) -> bool {
    from.is_none_or(|f| position >= f) && to.is_none_or(|t| position <= t)
}

/// Measures the exact price of the queued narration through Claude's ElevenLabs connector.
/// Nothing is charged.
#[tauri::command]
async fn estimate_audio_queue(
    state: State<'_, AppState>,
    story_id: i64,
    from: Option<i64>,
    to: Option<i64>,
) -> Result<MediaInfo, AppError> {
    // One lock, so that `asked` describes exactly what is sent to be priced: a row that changes while Claude is
    // pricing (another voice or model, say) must not get the price.
    let (items, asked, tracked) = {
        let conn = state.conn()?;
        db::get_story(&conn, story_id)?;
        let items: Vec<audio_queue::QueuedAudio> = audio_queue::queued_audio(&conn, story_id)?
            .into_iter()
            .filter(|item| in_range(item.position, from, to) && item.estimate_credits.is_none())
            .collect();
        let positions: Vec<i64> = items.iter().map(|item| item.position).collect();
        let asked = media_queue::queued_rows(&conn, story_id, media::KIND_AUDIO)?;
        let tracked = media_queue::Tracked::new(&conn, story_id, media::KIND_AUDIO, &positions)?;
        (items, asked, tracked)
    };
    if items.is_empty() {
        // Pricing a whole story with nothing to price is a no-op; asking about one scene is a mistake.
        if from.is_none() && to.is_none() {
            let conn = state.conn()?;
            return load_media(&state, &conn, story_id);
        }
        return Err(AppError::new(
            "no unpriced narration is waiting for this scene",
        ));
    }
    let workspace = state.workspace.clone();
    let estimates =
        tauri::async_runtime::spawn_blocking(move || audio_queue::estimate(&workspace, &items))
            .await
            .map_err(|e| AppError::new(format!("estimate task failed: {e}")))??;
    let conn = state.conn()?;
    media_queue::save_estimates(
        &conn,
        story_id,
        media::KIND_AUDIO,
        &asked,
        &tracked,
        &estimates,
    )?;
    load_media(&state, &conn, story_id)
}

/// Launches the generation for the marked items, saves the ids of what started, then collects the results.
/// Whatever is still running afterwards keeps its ids and is collected later by `collect_media`.
async fn launch_and_collect<F>(
    state: &State<'_, AppState>,
    story_id: i64,
    kind: &'static str,
    positions: Vec<i64>,
    start: F,
) -> Result<(), AppError>
where
    F: FnOnce(&std::path::Path) -> Result<collect::StartReport, AppError> + Send + 'static,
{
    let tracked = {
        let conn = state.conn()?;
        media_queue::mark_started(&conn, story_id, kind, &positions)?;
        media_queue::Tracked::new(&conn, story_id, kind, &positions)?
    };
    let workspace = state.workspace.clone();
    let started = tauri::async_runtime::spawn_blocking(move || start(&workspace))
        .await
        .map_err(|e| AppError::new(format!("generation task failed: {e}")))
        .and_then(|inner| inner);
    {
        let conn = state.conn()?;
        match started {
            Err(err) => {
                let message =
                    format!("generation failed, credits may already have been spent: {err}");
                let mut current = Vec::new();
                for position in &positions {
                    current.extend(tracked.now(&conn, *position)?);
                }
                media_queue::fail_started(&conn, story_id, kind, &current, &message)?;
                return Ok(());
            }
            Ok(mut report) => {
                let mut failures: Vec<media_queue::ItemResult> = report
                    .failed
                    .iter()
                    .map(|(position, message)| media_queue::ItemResult {
                        position: *position,
                        saved: Err(message.clone()),
                    })
                    .collect();
                for position in &positions {
                    let known = report.started.iter().any(|s| s.position == *position)
                        || report.failed.iter().any(|(p, _)| p == position);
                    if !known {
                        failures.push(media_queue::ItemResult {
                            position: *position,
                            saved: Err("Claude reported nothing for this item; credits may already have been spent, check ElevenLabs".into()),
                        });
                    }
                }
                // The scenes may have moved while Claude was starting the generations.
                let mut started = Vec::new();
                for mut item in std::mem::take(&mut report.started) {
                    if let Some(now) = tracked.now(&conn, item.position)? {
                        item.position = now;
                        started.push(item);
                    }
                }
                collect::save_started(&conn, story_id, kind, &started)?;
                let failures = relocate(&conn, &tracked, failures)?;
                media_queue::apply_results(&conn, story_id, kind, &failures)?;
            }
        }
    }
    collect_story(state, story_id, kind).await
}

/// Collects the generations that were launched and not delivered yet (up to about ten minutes of waiting).
async fn collect_story(
    state: &State<'_, AppState>,
    story_id: i64,
    kind: &'static str,
) -> Result<(), AppError> {
    let (items, tracked) = {
        let conn = state.conn()?;
        let items = collect::pending_items(&conn, story_id, kind)?;
        let positions: Vec<i64> = items.iter().map(|item| item.position).collect();
        let tracked = media_queue::Tracked::new(&conn, story_id, kind, &positions)?;
        (items, tracked)
    };
    if items.is_empty() {
        return Ok(());
    }
    let workspace = state.workspace.clone();
    let media_dir = media::story_media_dir(&workspace, story_id);
    let collection = tauri::async_runtime::spawn_blocking(move || {
        collect::collect_pending(&workspace, &media_dir, kind, items)
    })
    .await
    .map_err(|e| AppError::new(format!("collecting task failed: {e}")))?;
    let conn = state.conn()?;
    let finished = relocate(&conn, &tracked, collection.finished)?;
    media_queue::apply_results(&conn, story_id, kind, &finished)
}

/// Points results at where their scenes are now; those whose request is gone are dropped.
fn relocate(
    conn: &Connection,
    tracked: &media_queue::Tracked,
    results: Vec<media_queue::ItemResult>,
) -> Result<Vec<media_queue::ItemResult>, AppError> {
    let mut current = Vec::new();
    for mut result in results {
        if let Some(position) = tracked.now(conn, result.position)? {
            result.position = position;
            current.push(result);
        }
    }
    Ok(current)
}

fn media_kind(kind: &str) -> Result<&'static str, AppError> {
    match kind {
        media::KIND_IMAGE => Ok(media::KIND_IMAGE),
        media::KIND_AUDIO => Ok(media::KIND_AUDIO),
        other => Err(AppError::new(format!("unknown media kind: {other}"))),
    }
}

/// Fetches the results of generations that were paid for but not delivered yet. Costs nothing.
#[tauri::command]
async fn collect_media(
    state: State<'_, AppState>,
    story_id: i64,
    kind: String,
) -> Result<MediaInfo, AppError> {
    collect_story(&state, story_id, media_kind(&kind)?).await?;
    let conn = state.conn()?;
    load_media(&state, &conn, story_id)
}

/// Gives up on a paid generation that never arrived, so it can be generated again (and paid for again).
#[tauri::command]
fn abandon_generation(
    state: State<'_, AppState>,
    story_id: i64,
    position: i64,
    kind: String,
) -> Result<MediaInfo, AppError> {
    let conn = state.conn()?;
    collect::abandon(&conn, story_id, position, media_kind(&kind)?)?;
    load_media(&state, &conn, story_id)
}

/// Generates the queued narration that already has an exact price (one take each). Spends credits.
#[tauri::command]
async fn generate_audio_queue(
    state: State<'_, AppState>,
    story_id: i64,
    from: Option<i64>,
    to: Option<i64>,
) -> Result<MediaInfo, AppError> {
    let items: Vec<audio_queue::QueuedAudio> = {
        let conn = state.conn()?;
        db::get_story(&conn, story_id)?;
        audio_queue::queued_audio(&conn, story_id)?
            .into_iter()
            .filter(|item| in_range(item.position, from, to))
            .collect()
    };
    if items.is_empty() {
        return Err(AppError::new("no narration is queued for generation"));
    }
    let positions: Vec<i64> = items.iter().map(|item| item.position).collect();
    launch_and_collect(
        &state,
        story_id,
        media::KIND_AUDIO,
        positions,
        move |workspace| audio_queue::start(workspace, &items),
    )
    .await?;
    let conn = state.conn()?;
    load_media(&state, &conn, story_id)
}

/// Measures the exact price of the queued images through Claude's ElevenLabs connector. Nothing is charged.
#[tauri::command]
async fn estimate_image_queue(
    state: State<'_, AppState>,
    story_id: i64,
    from: Option<i64>,
    to: Option<i64>,
) -> Result<MediaInfo, AppError> {
    // One lock, so that `asked` describes exactly what is sent to be priced: a row that changes while Claude is
    // pricing (another voice or model, say) must not get the price.
    let (items, asked, tracked) = {
        let conn = state.conn()?;
        db::get_story(&conn, story_id)?;
        let items: Vec<image_queue::QueuedImage> = image_queue::queued_images(&conn, story_id)?
            .into_iter()
            .filter(|item| in_range(item.position, from, to) && item.estimate_credits.is_none())
            .collect();
        let positions: Vec<i64> = items.iter().map(|item| item.position).collect();
        let asked = media_queue::queued_rows(&conn, story_id, media::KIND_IMAGE)?;
        let tracked = media_queue::Tracked::new(&conn, story_id, media::KIND_IMAGE, &positions)?;
        (items, asked, tracked)
    };
    if items.is_empty() {
        if from.is_none() && to.is_none() {
            let conn = state.conn()?;
            return load_media(&state, &conn, story_id);
        }
        return Err(AppError::new("no unpriced image is waiting for this scene"));
    }
    let workspace = state.workspace.clone();
    let estimates =
        tauri::async_runtime::spawn_blocking(move || image_queue::estimate(&workspace, &items))
            .await
            .map_err(|e| AppError::new(format!("estimate task failed: {e}")))??;
    let conn = state.conn()?;
    media_queue::save_estimates(
        &conn,
        story_id,
        media::KIND_IMAGE,
        &asked,
        &tracked,
        &estimates,
    )?;
    load_media(&state, &conn, story_id)
}

/// Generates the queued images that already have an exact price (one take each), with the anchor image and the
/// scene's custom reference wired in. The anchor scene (`image_queue::anchor_position`) goes first, so the other
/// scenes use its new image; if it fails or is still running, the rest stay queued. Spends credits.
#[tauri::command]
async fn generate_image_queue(
    state: State<'_, AppState>,
    story_id: i64,
    from: Option<i64>,
    to: Option<i64>,
) -> Result<MediaInfo, AppError> {
    let mut generated_any = false;
    for anchor_batch in [true, false] {
        let items: Vec<image_queue::QueuedImage> = {
            let conn = state.conn()?;
            db::get_story(&conn, story_id)?;
            let anchor = image_queue::anchor_position(&conn, story_id)?;
            image_queue::queued_images(&conn, story_id)?
                .into_iter()
                .filter(|item| {
                    in_range(item.position, from, to)
                        && (Some(item.position) == anchor) == anchor_batch
                })
                .collect()
        };
        if items.is_empty() {
            continue;
        }
        generated_any = true;
        let positions: Vec<i64> = items.iter().map(|item| item.position).collect();
        launch_and_collect(
            &state,
            story_id,
            media::KIND_IMAGE,
            positions.clone(),
            move |workspace| image_queue::start(workspace, &items),
        )
        .await?;
        if anchor_batch {
            let conn = state.conn()?;
            let anchor = image_queue::anchor_position(&conn, story_id)?;
            let anchor_done = media::list_assets(&conn, story_id)?.iter().any(|a| {
                a.kind == media::KIND_IMAGE
                    && Some(a.position) == anchor
                    && a.status == media::STATUS_READY
            });
            if !anchor_done {
                break;
            }
        }
    }
    if !generated_any {
        return Err(AppError::new("no images are queued for generation"));
    }
    let conn = state.conn()?;
    load_media(&state, &conn, story_id)
}

/// Where the bundled Upscayl may live: the app's resources, or the source tree when running in dev.
fn upscale_roots(app: &tauri::AppHandle) -> Vec<PathBuf> {
    let mut roots = Vec::new();
    if let Ok(dir) = app.path().resource_dir() {
        roots.push(dir);
    }
    roots.push(PathBuf::from(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/resources"
    )));
    roots
}

/// Finished images of a story (one scene, or all of them) that still lack the enlarged copy.
fn images_to_upscale(
    conn: &Connection,
    workspace: &std::path::Path,
    story_id: i64,
    position: Option<i64>,
) -> Result<Vec<(i64, PathBuf)>, AppError> {
    let media_dir = media::story_media_dir(workspace, story_id);
    Ok(media::list_assets(conn, story_id)?
        .into_iter()
        .filter(|a| a.kind == media::KIND_IMAGE && a.status == media::STATUS_READY)
        .filter(|a| position.is_none_or(|p| p == a.position))
        .filter_map(|a| a.file_path.map(|path| (a.position, PathBuf::from(path))))
        .filter(|(_, path)| path.starts_with(&media_dir) && !upscale::upscaled_path(path).is_file())
        .collect())
}

/// Enlarges every target, carrying on past a failed one; reports all failures together. Blocking.
fn upscale_all(roots: &[PathBuf], targets: &[(i64, PathBuf)]) -> Result<(), AppError> {
    let tools = upscale::find_tools(roots)?;
    let failures: Vec<String> = targets
        .iter()
        .filter_map(|(position, path)| {
            upscale::upscale(path, &tools)
                .err()
                .map(|e| format!("scene {position}: {e}"))
        })
        .collect();
    if failures.is_empty() {
        Ok(())
    } else {
        Err(AppError::new(failures.join("; ")))
    }
}

/// Upscayl + ffmpeg: writes `<image>-4k.png` next to the finished image(s). Free, local, ~25 s per image.
#[tauri::command]
async fn upscale_images(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    story_id: i64,
    position: Option<i64>,
) -> Result<MediaInfo, AppError> {
    let targets = {
        let conn = state.conn()?;
        images_to_upscale(&conn, &state.workspace, story_id, position)?
    };
    if !targets.is_empty() {
        let roots = upscale_roots(&app);
        tauri::async_runtime::spawn_blocking(move || upscale_all(&roots, &targets))
            .await
            .map_err(|e| AppError::new(format!("upscaling stopped: {e}")))??;
    }
    let conn = state.conn()?;
    load_media(&state, &conn, story_id)
}

/// What a video of the given quality is made of, in order. Both qualities need a finished image and narration in
/// every scene; the final one also needs them up to date and the image enlarged to 4K. The error names what each
/// scene lacks, counting scenes from 1.
fn export_sources(
    conn: &Connection,
    story_id: i64,
    quality: video::Quality,
) -> Result<Vec<video::SceneSource>, AppError> {
    let assets = media::list_assets(conn, story_id)?;
    let ready = |position: i64, kind: &str| {
        assets
            .iter()
            .find(|a| a.position == position && a.kind == kind && a.status == media::STATUS_READY)
    };
    let is_final = quality == video::Quality::Final;
    let mut voiced = media::voiced_texts(conn, story_id)?;
    let mut sources = Vec::new();
    let mut problems = Vec::new();
    for scene in db::list_scenes(conn, story_id)? {
        let image = ready(scene.position, media::KIND_IMAGE);
        let audio = ready(scene.position, media::KIND_AUDIO);
        let mut lacks = Vec::new();
        match image {
            Some(image) if image.file_path.is_some() => {
                if is_final && image.stale {
                    lacks.push("the image is outdated");
                }
                if is_final && image.upscaled.is_none() {
                    lacks.push("no 4K copy of the image");
                }
            }
            _ => lacks.push("no finished image"),
        }
        match audio {
            Some(audio) if audio.file_path.is_some() => {
                if is_final && audio.stale {
                    lacks.push("the narration is outdated");
                }
            }
            _ => lacks.push("no finished narration"),
        }
        let file = |asset: Option<&media::SceneAsset>| {
            asset.and_then(|a| a.file_path.as_ref()).map(PathBuf::from)
        };
        match (file(image), file(audio)) {
            (Some(image), Some(audio)) if lacks.is_empty() => sources.push(video::SceneSource {
                position: scene.position,
                image,
                audio,
                narration: voiced.remove(&scene.position),
            }),
            _ => problems.push(format!(
                "scene {}: {}",
                scene.position + 1,
                lacks.join(", ")
            )),
        }
    }
    if problems.is_empty() {
        Ok(sources)
    } else {
        Err(AppError::new(format!(
            "the video cannot be made yet. {}",
            problems.join("; ")
        )))
    }
}

const EXPORT_PROGRESS_EVENT: &str = "export-progress";

#[derive(Clone, serde::Serialize)]
struct ExportProgressEvent {
    story_id: i64,
    quality: video::Quality,
    #[serde(flatten)]
    progress: video::Progress,
}

/// Joins every scene (zoom/pan clip + narration, 1 s fades) into `video-4k.mp4`, or into the 640x360
/// `video-draft.mp4`. The final one is long: minutes to tens of minutes; clips of unchanged scenes are reused.
/// Only one export runs at a time.
#[tauri::command]
async fn export_video(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    story_id: i64,
    quality: video::Quality,
) -> Result<MediaInfo, AppError> {
    let (taken, cancel) = state.export.take("another video is being built")?;
    let (sources, music) = {
        let conn = state.conn()?;
        let sources = export_sources(&conn, story_id, quality)?;
        (sources, music::chosen(&conn, &state.workspace)?)
    };
    let media_dir = media::story_media_dir(&state.workspace, story_id);
    let outcome = tauri::async_runtime::spawn_blocking(move || {
        // Held by the render itself, so the slot stays taken for as long as ffmpeg works.
        let _taken = taken;
        let mut report = |progress| {
            let _ = app.emit(
                EXPORT_PROGRESS_EVENT,
                ExportProgressEvent {
                    story_id,
                    quality,
                    progress,
                },
            );
        };
        video::export(
            &sources,
            &media_dir,
            quality,
            music.as_ref(),
            &cancel,
            &mut report,
        )
    })
    .await
    .map_err(|e| AppError::new(format!("export stopped: {e}")))?;
    // A cancel is not an error: the finished clips stay cached and the panel just goes back to idle.
    match outcome {
        Ok(_) => {}
        Err(error) if video::was_cancelled(&error) => {}
        Err(error) => return Err(error),
    }
    let conn = state.conn()?;
    load_media(&state, &conn, story_id)
}

/// Stops the running video export (if any) within about a second.
#[tauri::command]
fn cancel_export(state: State<'_, AppState>) {
    state.export.cancel.store(true, Ordering::SeqCst);
}

#[tauri::command]
fn request_missing_assets(
    state: State<'_, AppState>,
    story_id: i64,
) -> Result<MediaInfo, AppError> {
    let conn = state.conn()?;
    media::request_missing(&conn, story_id)?;
    load_media(&state, &conn, story_id)
}

#[tauri::command]
fn set_scene_reference(
    state: State<'_, AppState>,
    story_id: i64,
    position: i64,
    file_name: String,
    bytes: Vec<u8>,
) -> Result<MediaInfo, AppError> {
    let path =
        media::save_reference_file(&state.workspace, story_id, position, &file_name, &bytes)?;
    let new_path = path.display().to_string();
    let conn = state.conn()?;
    let previous = media::set_reference(&conn, story_id, position, &new_path)?;
    if let Some(previous) = previous.filter(|old| *old != new_path) {
        let _ = std::fs::remove_file(previous);
    }
    load_media(&state, &conn, story_id)
}

/// Adds a recurring character: its picture goes to the image model with every scene it is not switched off for.
#[tauri::command]
fn add_character(
    state: State<'_, AppState>,
    story_id: i64,
    name: String,
    file_name: String,
    bytes: Vec<u8>,
) -> Result<MediaInfo, AppError> {
    let conn = state.conn()?;
    characters::add(&conn, &state.workspace, story_id, &name, &file_name, &bytes)?;
    load_media(&state, &conn, story_id)
}

/// Generates a character picture with the story's image model (spends credits, about the price of one scene image)
/// and adds it as a character. Name and description are checked first, so a bad input costs nothing.
#[tauri::command]
async fn generate_character(
    state: State<'_, AppState>,
    story_id: i64,
    name: String,
    prompt: String,
) -> Result<MediaInfo, AppError> {
    let (name, prompt, model_id) = {
        let conn = state.conn()?;
        let (name, prompt) = characters::prepare_generation(&conn, story_id, &name, &prompt)?;
        (name, prompt, media::image_model(&conn, story_id)?)
    };
    let workspace = state.workspace.clone();
    let dir = characters::character_dir(&workspace, story_id);
    std::fs::create_dir_all(&dir)
        .map_err(|e| AppError::new(format!("cannot create {}: {e}", dir.display())))?;
    let item = image_queue::QueuedImage {
        position: characters::GENERATION_POSITION,
        prompt,
        model_id,
        estimate_credits: None,
        references: Vec::new(),
        aspect_ratio: None,
    };
    let results = tauri::async_runtime::spawn_blocking(move || {
        image_queue::generate(&workspace, &dir, &[item])
    })
    .await
    .map_err(|e| AppError::new(format!("generation task failed: {e}")))??;
    let saved = results
        .into_iter()
        .next()
        .ok_or_else(|| AppError::new("Claude returned no result for the character"))?
        .saved
        .map_err(|message| {
            AppError::new(format!(
                "character generation failed, credits may already have been spent: {message}"
            ))
        })?;
    let conn = state.conn()?;
    characters::adopt_generated(&conn, story_id, &name, std::path::Path::new(&saved.path))?;
    load_media(&state, &conn, story_id)
}

#[tauri::command]
fn remove_character(
    state: State<'_, AppState>,
    story_id: i64,
    character_id: i64,
) -> Result<MediaInfo, AppError> {
    let conn = state.conn()?;
    if let Some(file) = characters::remove(&conn, story_id, character_id)? {
        let _ = std::fs::remove_file(file);
    }
    load_media(&state, &conn, story_id)
}

#[tauri::command]
fn set_scene_character(
    state: State<'_, AppState>,
    story_id: i64,
    position: i64,
    character_id: i64,
    included: bool,
) -> Result<MediaInfo, AppError> {
    let conn = state.conn()?;
    characters::set_in_scene(&conn, story_id, position, character_id, included)?;
    load_media(&state, &conn, story_id)
}

#[tauri::command]
fn clear_scene_reference(
    state: State<'_, AppState>,
    story_id: i64,
    position: i64,
) -> Result<MediaInfo, AppError> {
    let conn = state.conn()?;
    if let Some(previous) = media::clear_reference(&conn, story_id, position)? {
        let _ = std::fs::remove_file(previous);
    }
    load_media(&state, &conn, story_id)
}

/// One chat turn: saves the user message, asks Claude (resuming its session), applies any
/// scene changes and saves the answer. On failure the user message stays saved.
/// `open_scene_id` is the scene the user has open; an id that is no scene of the story is ignored.
#[tauri::command]
async fn send_message(
    state: State<'_, AppState>,
    id: i64,
    text: String,
    open_scene_id: Option<i64>,
) -> Result<StoryDetail, AppError> {
    let text = text.trim().to_owned();
    if text.is_empty() {
        return Err(AppError::new("message must not be empty"));
    }

    let (story, scenes, history, session_id, model, notes, settings) = {
        let conn = state.conn()?;
        let story = db::get_story(&conn, id)?;
        let scenes = db::list_scenes(&conn, id)?;
        let history = db::list_messages(&conn, id)?;
        let session_id = db::get_session(&conn, id)?;
        let model = selected_model(&conn)?;
        let notes = db::list_notes(&conn, id)?;
        let settings = db::get_story_settings(&conn, id, profiles::DEFAULT_PROFILE)?;
        db::add_message(&conn, id, "user", &text, false)?;
        (story, scenes, history, session_id, model, notes, settings)
    };

    let note_ids: Vec<i64> = notes.iter().map(|n| n.id).collect();
    let note_texts: Vec<String> = notes.into_iter().map(|n| n.text).collect();
    let prompt_text = chat::with_notes(&note_texts, &text);
    let open_scene = open_scene_id
        .and_then(|open| scenes.iter().position(|scene| scene.id == open))
        .map(|index| index + 1);
    let shown = scenes.clone();

    let workspace = state.workspace.clone();
    let profile = profiles::resolve(&state.profiles_dir(), &settings.profile);
    let turn = tauri::async_runtime::spawn_blocking(move || {
        chat::run_turn(&chat::TurnInput {
            cwd: &workspace,
            story: &story,
            scenes: &scenes,
            settings: &settings,
            profile: &profile,
            history: &history,
            session_id: session_id.as_deref(),
            model: &model,
            user_text: &prompt_text,
            open_scene,
        })
    })
    .await
    .map_err(|e| AppError::new(format!("chat task failed: {e}")))??;

    let mut conn = state.conn()?;
    if let Some(session_id) = &turn.session_id {
        db::set_session(&conn, id, session_id)?;
    }
    if let Err(err) =
        actions::finish_turn(&mut conn, id, &shown, &note_ids, &turn.reply, &turn.update)
    {
        // Claude's session now believes its changes were made, and its next numbers would name other scenes. The
        // error that matters is the first one, so a failure to forget the session is not reported over it.
        let _ = db::delete_session(&conn, id);
        return Err(err);
    }
    load_detail(&conn, id)
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .setup(|app| {
            let data_dir = app.path().app_data_dir()?;
            std::fs::create_dir_all(&data_dir)?;
            // Older builds wrote a CLAUDE.md here for the embedded console; it would now
            // contradict the chat protocol.
            let _ = std::fs::remove_file(data_dir.join("CLAUDE.md"));
            std::fs::create_dir_all(data_dir.join("profiles"))?;

            let conn = Connection::open(data_dir.join("audiobooks.db"))?;
            db::init(&conn)?;
            // Requests queued by an older build may still name a voice or model the user has since changed.
            media::retarget_all_queued(&conn)?;
            app.manage(AppState {
                db: Mutex::new(conn),
                workspace: data_dir,
                export: Slot::default(),
            });
            app.manage(youtube::commands::YoutubeState::default());
            app.manage(thumbnail::Launches::default());
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            list_stories,
            create_story,
            delete_story,
            get_story,
            get_models,
            list_profiles,
            set_story_settings,
            set_model,
            send_message,
            list_revisions,
            restore_revision,
            list_scene_versions,
            restore_scene_version,
            insert_scene,
            delete_scene,
            move_scene,
            update_scene,
            get_media,
            set_image_model,
            set_voice,
            request_asset,
            request_missing_assets,
            cancel_request,
            cancel_queue,
            estimate_audio_queue,
            generate_audio_queue,
            estimate_image_queue,
            generate_image_queue,
            collect_media,
            abandon_generation,
            set_scene_reference,
            clear_scene_reference,
            add_character,
            generate_character,
            remove_character,
            set_scene_character,
            upscale_images,
            export_video,
            cancel_export,
            music::list_music,
            music::add_music_track,
            music::select_music_track,
            music::remove_music_track,
            music::set_music_volume,
            thumbnail::get_thumbnail,
            thumbnail::thumbnail_source,
            thumbnail::save_thumbnail,
            thumbnail::estimate_thumbnail,
            thumbnail::generate_thumbnail,
            thumbnail::collect_thumbnail,
            thumbnail::abandon_thumbnail,
            youtube::accounts::youtube_channels,
            youtube::accounts::forget_legacy_youtube,
            youtube::accounts::connect_youtube,
            youtube::accounts::cancel_youtube_connect,
            youtube::accounts::disconnect_youtube,
            youtube::commands::get_youtube,
            youtube::commands::save_youtube_form,
            youtube::commands::upload_youtube,
            youtube::commands::cancel_youtube_upload,
            youtube::commands::retry_youtube_captions,
            youtube::commands::retry_youtube_thumbnail,
            youtube::commands::draft_youtube
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn export_and_subtitle_sources_follow_a_reorder() {
        let mut conn = Connection::open_in_memory().unwrap();
        db::init(&conn).unwrap();
        let story = db::create_story(&conn, "t", "body").unwrap().id;
        let scenes = ["one", "two"].map(|name| db::NewScene {
            text: name.into(),
            image_prompt: name.into(),
        });
        db::replace_scenes(&mut conn, story, &scenes).unwrap();
        for position in 0..2 {
            for kind in media::KINDS {
                media::request_asset(&conn, story, position, kind).unwrap();
            }
        }
        conn.execute(
            "UPDATE scene_assets SET status = 'ready', file_path = source || '.' || kind",
            [],
        )
        .unwrap();
        let first = db::list_scenes(&conn, story).unwrap()[0].id;

        actions::move_scene(&mut conn, story, first, 1).unwrap();

        let sources: Vec<_> = export_sources(&conn, story, video::Quality::Draft)
            .unwrap()
            .into_iter()
            .map(|s| (s.position, s.image, s.audio, s.narration.unwrap()))
            .collect();
        let expected = |position, name: &str| {
            (
                position,
                PathBuf::from(format!("{name}.image")),
                PathBuf::from(format!("{name}.audio")),
                name.to_owned(),
            )
        };
        assert_eq!(sources, [expected(0, "two"), expected(1, "one")]);
    }

    #[test]
    fn the_final_video_needs_current_4k_pictures_and_narration_and_a_draft_does_not() {
        let dir = std::env::temp_dir().join(format!("audiobooks-ready-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut conn = Connection::open_in_memory().unwrap();
        db::init(&conn).unwrap();
        let story = db::create_story(&conn, "t", "body").unwrap().id;
        let scenes = ["one", "two"].map(|name| db::NewScene {
            text: name.into(),
            image_prompt: name.into(),
        });
        db::replace_scenes(&mut conn, story, &scenes).unwrap();
        let error = |conn: &Connection, quality| {
            export_sources(conn, story, quality)
                .unwrap_err()
                .to_string()
        };
        assert_eq!(
            error(&conn, video::Quality::Draft),
            "the video cannot be made yet. scene 1: no finished image, no finished narration; \
             scene 2: no finished image, no finished narration"
        );

        for position in 0..2 {
            for kind in media::KINDS {
                media::request_asset(&conn, story, position, kind).unwrap();
            }
        }
        conn.execute(
            "UPDATE scene_assets SET status = 'ready', file_path = ?1 || '/' || source || '-' || kind || '.png'",
            [dir.display().to_string()],
        )
        .unwrap();
        assert_eq!(
            error(&conn, video::Quality::Final),
            "the video cannot be made yet. scene 1: no 4K copy of the image; \
             scene 2: no 4K copy of the image"
        );

        for name in ["one", "two"] {
            let image = dir.join(format!("{name}-image.png"));
            std::fs::write(upscale::upscaled_path(&image), b"x").unwrap();
        }
        let sources = export_sources(&conn, story, video::Quality::Final).unwrap();
        assert_eq!(sources.len(), 2);

        conn.execute(
            "UPDATE scene_assets SET source = 'older' WHERE position = 1",
            [],
        )
        .unwrap();
        assert_eq!(
            error(&conn, video::Quality::Final),
            "the video cannot be made yet. scene 2: the image is outdated, the narration is outdated"
        );
        assert_eq!(
            export_sources(&conn, story, video::Quality::Draft)
                .unwrap()
                .len(),
            2
        );
        std::fs::remove_dir_all(dir).unwrap();
    }
}
