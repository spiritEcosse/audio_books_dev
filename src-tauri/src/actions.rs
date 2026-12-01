//! State-changing operations that keep a revision trail, so every replacement can be undone.

use rusqlite::Connection;

use crate::chat::{self, Update};
use crate::db::{
    self, NewScene, REVISION_KIND_SCENES, Scene, SceneChanges, SceneEntry, scene_entries,
};
use crate::error::AppError;
use crate::scene_changes::{self, Change, Rejection};
use crate::{media, scene_moves};

/// Saves the scenes as a revision, ids included, so that restoring it gives each scene its own media back.
fn add_scenes_revision(
    conn: &Connection,
    story_id: i64,
    scenes: &[SceneEntry],
) -> Result<i64, AppError> {
    let json = serde_json::to_string(scenes)
        .map_err(|e| AppError::new(format!("cannot snapshot scenes: {e}")))?;
    db::add_revision(conn, story_id, REVISION_KIND_SCENES, &json)
}

fn snapshot_scenes(conn: &Connection, story_id: i64) -> Result<(), AppError> {
    let scenes = scene_entries(conn, story_id)?;
    if !scenes.is_empty() {
        add_scenes_revision(conn, story_id, &scenes)?;
    }
    Ok(())
}

/// Tells Claude, with the next chat message, what the scenes are after something the user did to them.
fn note_scenes(
    conn: &Connection,
    story_id: i64,
    what: &str,
    scenes: &[SceneEntry],
) -> Result<(), AppError> {
    let numbered = chat::numbered_scenes(
        scenes
            .iter()
            .map(|entry| (entry.scene.text.as_str(), entry.scene.image_prompt.as_str())),
    )?;
    db::set_scenes_note(
        conn,
        story_id,
        &format!("{what} The current scenes are now:\n{numbered}"),
    )
}

/// What a manual change of the scene list left behind.
struct Edited {
    /// The snapshot of the scenes as they were.
    revision_id: i64,
    /// The ids of the scenes as they are now, in order.
    scene_ids: Vec<i64>,
}

/// Applies a manual change in one transaction: revision, media moves, scenes and the note for Claude.
/// Returns `None`, having written nothing, when the change leaves the list as it was.
fn edit_scenes(
    conn: &mut Connection,
    story_id: i64,
    edit: impl FnOnce(&mut Vec<SceneEntry>) -> Result<(), AppError>,
) -> Result<Option<Edited>, AppError> {
    let tx = conn.transaction()?;
    db::get_story(&tx, story_id)?;
    let before = scene_entries(&tx, story_id)?;
    let mut after = before.clone();
    edit(&mut after)?;
    if after == before {
        return Ok(None);
    }
    let revision_id = add_scenes_revision(&tx, story_id, &before)?;
    scene_moves::follow_ids(&tx, story_id, &after)?;
    let scene_ids = db::write_scenes(&tx, story_id, &after)?;
    media::cancel_outdated_requests(&tx, story_id)?;
    note_scenes(&tx, story_id, "The user edited the scenes by hand.", &after)?;
    tx.commit()?;
    Ok(Some(Edited {
        revision_id,
        scene_ids,
    }))
}

fn index_of(scenes: &[SceneEntry], scene_id: i64) -> Result<usize, AppError> {
    scenes
        .iter()
        .position(|entry| entry.id == Some(scene_id))
        .ok_or_else(|| AppError::new(format!("scene with id {scene_id} not found")))
}

/// Adds an empty scene right after the given one and returns its id.
pub fn insert_scene(
    conn: &mut Connection,
    story_id: i64,
    after_scene_id: i64,
) -> Result<i64, AppError> {
    let mut index = 0;
    let edited = edit_scenes(conn, story_id, |scenes| {
        index = index_of(scenes, after_scene_id)? + 1;
        let empty = NewScene {
            text: String::new(),
            image_prompt: String::new(),
        };
        scenes.insert(
            index,
            SceneEntry {
                id: None,
                scene: empty,
            },
        );
        Ok(())
    })?;
    edited
        .and_then(|edited| edited.scene_ids.get(index).copied())
        .ok_or_else(|| AppError::new("the scene was not added"))
}

/// Removes a scene, keeping its media aside. Returns the revision that undoes the removal.
pub fn delete_scene(conn: &mut Connection, story_id: i64, scene_id: i64) -> Result<i64, AppError> {
    let edited = edit_scenes(conn, story_id, |scenes| {
        let index = index_of(scenes, scene_id)?;
        scenes.remove(index);
        Ok(())
    })?;
    edited
        .map(|edited| edited.revision_id)
        .ok_or_else(|| AppError::new("the scene was not removed"))
}

/// Moves a scene so that it ends up at the 0-based position `to`.
pub fn move_scene(
    conn: &mut Connection,
    story_id: i64,
    scene_id: i64,
    to: i64,
) -> Result<(), AppError> {
    edit_scenes(conn, story_id, |scenes| {
        let from = index_of(scenes, scene_id)?;
        let to = usize::try_from(to)
            .ok()
            .filter(|to| *to < scenes.len())
            .ok_or_else(|| AppError::new(format!("there is no position {to}")))?;
        let entry = scenes.remove(from);
        scenes.insert(to, entry);
        Ok(())
    })?;
    Ok(())
}

pub fn update_scene(
    conn: &mut Connection,
    story_id: i64,
    scene_id: i64,
    text: String,
    image_prompt: String,
) -> Result<(), AppError> {
    edit_scenes(conn, story_id, |scenes| {
        let index = index_of(scenes, scene_id)?;
        scenes[index].scene = NewScene { text, image_prompt };
        Ok(())
    })?;
    Ok(())
}

/// Saves Claude's complete list, the first split of a story, and returns the scene ids. Scenes there already are
/// saved as a revision first. A pending note about the scenes is dropped: it would describe a list that no longer
/// exists. Call inside a transaction.
fn apply_scenes(
    conn: &Connection,
    story_id: i64,
    scenes: &[NewScene],
) -> Result<Vec<i64>, AppError> {
    snapshot_scenes(conn, story_id)?;
    // Scenes removed earlier come back with their media.
    let entries = scene_moves::follow_and_identify(conn, story_id, scenes)?;
    let ids = db::write_scenes(conn, story_id, &entries)?;
    media::cancel_outdated_requests(conn, story_id)?;
    db::delete_scenes_note(conn, story_id)?;
    Ok(ids)
}

/// Applies Claude's operations to the list it was shown. Scenes they do not name stay as they are, with their media
/// and history. Returns `None`, having written nothing, when they leave the list as it was. Call inside a
/// transaction.
fn apply_changes(
    conn: &Connection,
    story_id: i64,
    before: &[SceneEntry],
    changes: &[Change],
) -> Result<Result<Option<SceneChanges>, Rejection>, AppError> {
    let plan = match scene_changes::plan(before, changes) {
        Ok(plan) => plan,
        Err(rejection) => return Ok(Err(rejection)),
    };
    if plan.scenes == before {
        return Ok(Ok(None));
    }
    let undo_revision_id = if before.is_empty() {
        None
    } else {
        Some(add_scenes_revision(conn, story_id, before)?)
    };
    scene_moves::follow_ids(conn, story_id, &plan.scenes)?;
    let ids = db::write_scenes(conn, story_id, &plan.scenes)?;
    media::cancel_outdated_requests(conn, story_id)?;
    let added: Vec<i64> = plan
        .scenes
        .iter()
        .zip(ids)
        .filter_map(|(entry, id)| entry.id.is_none().then_some(id))
        .collect();
    // A resumed session saw the list once; new numbers have to be told.
    if added.is_empty() && plan.moved.is_empty() && plan.removed.is_empty() {
        db::delete_scenes_note(conn, story_id)?;
    } else {
        note_scenes(
            conn,
            story_id,
            "Your changes were applied and the scene numbers changed.",
            &plan.scenes,
        )?;
    }
    Ok(Ok(Some(SceneChanges {
        edited: plan.edited,
        added,
        moved: plan.moved,
        removed: plan.removed,
        undo_revision_id,
    })))
}

/// Does what a reply asks for with the scenes, if it still can: `shown` is the list Claude was answering about.
fn apply_update(
    conn: &Connection,
    story_id: i64,
    shown: &[SceneEntry],
    update: &Update,
) -> Result<Result<Option<SceneChanges>, Rejection>, AppError> {
    match update {
        Update::Keep => Ok(Ok(None)),
        Update::Invalid(rejection) => Ok(Err(rejection.clone())),
        // The user may have changed the scenes while Claude was answering: its numbers would name others.
        _ if scene_entries(conn, story_id)? != shown => Ok(Err(Rejection::ScenesChangedMeanwhile)),
        Update::Scenes(_) if !shown.is_empty() => Ok(Err(Rejection::FullList)),
        Update::Scenes(scenes) => Ok(Ok(Some(SceneChanges {
            added: apply_scenes(conn, story_id, scenes)?,
            ..SceneChanges::default()
        }))),
        Update::Changes(changes) => apply_changes(conn, story_id, shown, changes),
    }
}

/// Saves Claude's answer and applies it, all or nothing, in one transaction. `shown` and `sent_notes` are the scenes
/// and the pending notes that went into the turn.
pub fn finish_turn(
    conn: &mut Connection,
    story_id: i64,
    shown: &[Scene],
    sent_notes: &[i64],
    reply: &str,
    update: &Update,
) -> Result<(), AppError> {
    let shown: Vec<SceneEntry> = shown
        .iter()
        .map(|s| SceneEntry {
            id: Some(s.id),
            scene: NewScene {
                text: s.text.clone(),
                image_prompt: s.image_prompt.clone(),
            },
        })
        .collect();
    let tx = conn.transaction()?;
    db::delete_notes(&tx, sent_notes)?;
    match apply_update(&tx, story_id, &shown, update)? {
        Ok(changes) => {
            let message = db::add_message(&tx, story_id, "assistant", reply, changes.is_some())?;
            if let Some(changes) = changes {
                let after = scene_entries(&tx, story_id)?;
                db::set_message_changes(&tx, message, &changes, &after)?;
            }
        }
        Err(rejection) => {
            let message = db::add_message(&tx, story_id, "assistant", &rejection.message(), false)?;
            db::set_message_rejected(&tx, message)?;
            db::add_note(&tx, story_id, &rejection.note())?;
        }
    }
    tx.commit()?;
    Ok(())
}

/// Brings back the text and image prompt a scene had, with the same effects as editing it by hand. Refuses a version
/// of another story or of a scene that is no longer there.
pub fn restore_scene_version(
    conn: &mut Connection,
    story_id: i64,
    version_id: i64,
) -> Result<(), AppError> {
    let version = db::get_scene_version(conn, story_id, version_id)?;
    update_scene(
        conn,
        story_id,
        version.scene_id,
        version.text,
        version.image_prompt,
    )
}

/// Restores an older version of the scene list. The current state is snapshotted first, so a restore can be
/// undone too. Returns the story id.
pub fn restore_revision(conn: &mut Connection, revision_id: i64) -> Result<i64, AppError> {
    let revision = db::get_revision(conn, revision_id)?;
    if revision.kind != REVISION_KIND_SCENES {
        return Err(AppError::new(
            "only versions of the scene list can be restored",
        ));
    }
    let story_id = revision.story_id;
    let scenes: Vec<SceneEntry> = serde_json::from_str(&revision.payload)
        .map_err(|e| AppError::new(format!("corrupt scenes revision: {e}")))?;
    let tx = conn.transaction()?;
    snapshot_scenes(&tx, story_id)?;
    scene_moves::follow(&tx, story_id, &scenes)?;
    db::write_scenes(&tx, story_id, &scenes)?;
    media::cancel_outdated_requests(&tx, story_id)?;
    note_scenes(
        &tx,
        story_id,
        "The user restored an earlier version of the scenes.",
        &scenes,
    )?;
    tx.commit()?;
    Ok(story_id)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn setup() -> (Connection, i64) {
        let conn = Connection::open_in_memory().unwrap();
        db::init(&conn).unwrap();
        let story = db::create_story(&conn, "T", "original").unwrap();
        (conn, story.id)
    }

    fn scene(text: &str) -> NewScene {
        NewScene {
            text: text.into(),
            image_prompt: "p".into(),
        }
    }

    #[test]
    fn applying_scenes_snapshots_the_previous_ones() {
        let (conn, id) = setup();
        apply_scenes(&conn, id, &[scene("first")]).unwrap();
        assert!(
            db::list_revisions(&conn, id).unwrap().is_empty(),
            "nothing to snapshot yet"
        );

        apply_scenes(&conn, id, &[scene("second")]).unwrap();

        let revisions = db::list_revisions(&conn, id).unwrap();
        assert_eq!(revisions.len(), 1);
        assert!(revisions[0].payload.contains("first"));
    }

    #[test]
    fn restoring_scenes_brings_them_back_and_is_itself_undoable() {
        let (mut conn, id) = setup();
        apply_scenes(&conn, id, &[scene("first")]).unwrap();
        apply_scenes(&conn, id, &[scene("second")]).unwrap();
        let old = db::list_revisions(&conn, id).unwrap()[0].id;

        restore_revision(&mut conn, old).unwrap();

        let texts: Vec<_> = db::list_scenes(&conn, id)
            .unwrap()
            .into_iter()
            .map(|s| s.text)
            .collect();
        assert_eq!(texts, ["first"]);
        assert!(
            db::list_revisions(&conn, id).unwrap()[0]
                .payload
                .contains("second")
        );
    }

    #[test]
    fn a_story_text_revision_of_an_older_build_is_refused() {
        let (mut conn, id) = setup();
        let old = db::add_revision(&conn, id, "story_text", "earlier").unwrap();

        assert!(restore_revision(&mut conn, old).is_err());

        assert_eq!(db::get_story(&conn, id).unwrap().text, "original");
        assert!(db::list_notes(&conn, id).unwrap().is_empty());
    }

    use crate::media::{KIND_AUDIO, KIND_IMAGE};

    /// A story with one scene per name (an empty name gives an empty scene), and the scene ids.
    fn story_with(names: &[&str]) -> (Connection, i64, Vec<i64>) {
        let (mut conn, story) = setup();
        let scenes: Vec<NewScene> = names
            .iter()
            .map(|name| NewScene {
                text: (*name).into(),
                image_prompt: (*name).into(),
            })
            .collect();
        db::replace_scenes(&mut conn, story, &scenes).unwrap();
        let ids = ids(&conn, story);
        (conn, story, ids)
    }

    fn ids(conn: &Connection, story: i64) -> Vec<i64> {
        db::list_scenes(conn, story)
            .unwrap()
            .iter()
            .map(|s| s.id)
            .collect()
    }

    fn texts(conn: &Connection, story: i64) -> Vec<String> {
        db::list_scenes(conn, story)
            .unwrap()
            .into_iter()
            .map(|s| s.text)
            .collect()
    }

    /// Gives the scene at `position` a finished picture with this name and a reference of the same name.
    fn picture(conn: &Connection, story: i64, position: i64, name: &str) {
        conn.execute(
            "INSERT INTO scene_assets (story_id, position, kind, status, file_path, source, model_id)
             VALUES (?1, ?2, 'image', 'ready', ?3, 's', 'm')",
            rusqlite::params![story, position, name],
        )
        .unwrap();
        media::set_reference(conn, story, position, name).unwrap();
    }

    /// (position, picture) of the listed pictures; the references must agree.
    fn pictures(conn: &Connection, story: i64) -> Vec<(i64, String)> {
        let pictures: Vec<(i64, String)> = media::list_assets(conn, story)
            .unwrap()
            .into_iter()
            .filter(|a| a.kind == KIND_IMAGE)
            .map(|a| (a.position, a.file_path.unwrap_or_default()))
            .collect();
        let references: Vec<(i64, String)> = media::list_references(conn, story)
            .unwrap()
            .into_iter()
            .map(|r| (r.position, r.file_path))
            .collect();
        assert_eq!(pictures, references);
        pictures
    }

    fn at(list: &[(i64, &str)]) -> Vec<(i64, String)> {
        list.iter().map(|(p, n)| (*p, (*n).to_owned())).collect()
    }

    #[test]
    fn inserting_keeps_ids_and_moves_media_even_between_equal_scenes() {
        let (mut conn, story, old) = story_with(&["x", "x"]);
        picture(&conn, story, 0, "first");
        picture(&conn, story, 1, "second");

        let new = insert_scene(&mut conn, story, old[0]).unwrap();

        assert_eq!(ids(&conn, story), [old[0], new, old[1]]);
        assert_eq!(texts(&conn, story), ["x", "", "x"]);
        assert_eq!(pictures(&conn, story), at(&[(0, "first"), (2, "second")]));
    }

    #[test]
    fn moving_takes_media_along_and_keeps_ids() {
        let (mut conn, story, old) = story_with(&["", "", ""]);
        for (position, name) in ["a", "b", "c"].iter().enumerate() {
            picture(&conn, story, position as i64, name);
        }

        move_scene(&mut conn, story, old[0], 2).unwrap();

        assert_eq!(ids(&conn, story), [old[1], old[2], old[0]]);
        assert_eq!(pictures(&conn, story), at(&[(0, "b"), (1, "c"), (2, "a")]));
    }

    #[test]
    fn undoing_a_delete_restores_the_scene_its_id_and_its_media_among_duplicates() {
        for names in [["x", "x", "x"], ["", "", ""]] {
            for deleted in 0..3 {
                let (mut conn, story, old) = story_with(&names);
                for (position, name) in ["a", "b", "c"].iter().enumerate() {
                    picture(&conn, story, position as i64, name);
                }

                let revision = delete_scene(&mut conn, story, old[deleted]).unwrap();
                assert_eq!(pictures(&conn, story).len(), 2);
                restore_revision(&mut conn, revision).unwrap();

                assert_eq!(ids(&conn, story), old);
                assert_eq!(texts(&conn, story), names);
                assert_eq!(pictures(&conn, story), at(&[(0, "a"), (1, "b"), (2, "c")]));
            }
        }
    }

    #[test]
    fn undoing_a_delete_never_hands_a_bare_scene_the_media_of_another() {
        let (mut conn, story, old) = story_with(&["a", ""]);
        let revision = delete_scene(&mut conn, story, old[1]).unwrap();
        insert_scene(&mut conn, story, old[0]).unwrap();
        picture(&conn, story, 1, "newer");

        restore_revision(&mut conn, revision).unwrap();

        assert_eq!(ids(&conn, story), old);
        assert!(pictures(&conn, story).is_empty());
        let newer = db::list_revisions(&conn, story).unwrap()[0].id;
        restore_revision(&mut conn, newer).unwrap();
        assert_eq!(pictures(&conn, story), at(&[(1, "newer")]));
    }

    #[test]
    fn deleting_the_only_scene_can_be_undone() {
        let (mut conn, story, old) = story_with(&["a"]);
        picture(&conn, story, 0, "a");

        let revision = delete_scene(&mut conn, story, old[0]).unwrap();
        assert!(texts(&conn, story).is_empty());
        restore_revision(&mut conn, revision).unwrap();

        assert_eq!(ids(&conn, story), old);
        assert_eq!(pictures(&conn, story), at(&[(0, "a")]));
    }

    #[test]
    fn a_paid_generation_survives_deleting_and_undoing() {
        let (mut conn, story, old) = story_with(&["a", "a"]);
        media::request_asset(&conn, story, 1, KIND_AUDIO).unwrap();
        conn.execute(
            "UPDATE scene_assets SET started_at = CURRENT_TIMESTAMP, session_id = 's', flow_id = 'f'",
            [],
        )
        .unwrap();
        update_scene(&mut conn, story, old[1], String::new(), String::new()).unwrap();

        let revision = delete_scene(&mut conn, story, old[1]).unwrap();
        restore_revision(&mut conn, revision).unwrap();

        let pending = crate::collect::pending_items(&conn, story, KIND_AUDIO).unwrap();
        assert_eq!(pending.len(), 1);
        assert_eq!(
            (pending[0].position, pending[0].session_id.as_str()),
            (1, "s")
        );
    }

    #[test]
    fn emptying_a_scene_takes_its_queued_requests_back() {
        let (mut conn, story, old) = story_with(&["a"]);
        media::request_asset(&conn, story, 0, KIND_AUDIO).unwrap();
        media::request_asset(&conn, story, 0, KIND_IMAGE).unwrap();

        update_scene(&mut conn, story, old[0], " ".into(), "a".into()).unwrap();

        let kinds: Vec<String> = media::list_assets(&conn, story)
            .unwrap()
            .into_iter()
            .map(|a| a.kind)
            .collect();
        assert_eq!(kinds, [KIND_IMAGE]);
    }

    #[test]
    fn editing_a_scene_takes_back_only_the_unstarted_requests_that_no_longer_match() {
        let (mut conn, story, old) = story_with(&["a", "b"]);
        media::request_asset(&conn, story, 0, KIND_AUDIO).unwrap();
        media::request_asset(&conn, story, 0, KIND_IMAGE).unwrap();
        media::request_asset(&conn, story, 1, KIND_AUDIO).unwrap();
        conn.execute(
            "UPDATE scene_assets SET started_at = CURRENT_TIMESTAMP WHERE position = 1",
            [],
        )
        .unwrap();

        update_scene(&mut conn, story, old[0], "edited".into(), "a".into()).unwrap();
        update_scene(&mut conn, story, old[1], "edited".into(), "b".into()).unwrap();

        let left: Vec<(i64, String)> = media::list_assets(&conn, story)
            .unwrap()
            .into_iter()
            .map(|a| (a.position, a.kind))
            .collect();
        assert_eq!(
            left,
            [(0, KIND_IMAGE.to_owned()), (1, KIND_AUDIO.to_owned())]
        );
    }

    #[test]
    fn an_empty_scene_is_never_queued() {
        let (mut conn, story, old) = story_with(&["a"]);
        insert_scene(&mut conn, story, old[0]).unwrap();

        assert!(media::request_asset(&conn, story, 1, KIND_AUDIO).is_err());
        assert!(media::request_asset(&conn, story, 1, KIND_IMAGE).is_err());
        assert_eq!(media::request_missing(&conn, story).unwrap(), 2);
    }

    #[test]
    fn manual_changes_leave_one_current_note_beside_the_others() {
        let (mut conn, story, old) = story_with(&["a", "b"]);
        db::add_note(&conn, story, "other").unwrap();
        update_scene(&mut conn, story, old[0], "first".into(), "p".into()).unwrap();
        let read_by_a_running_turn = db::list_notes(&conn, story).unwrap()[1].id;

        update_scene(&mut conn, story, old[0], "second".into(), "p".into()).unwrap();
        move_scene(&mut conn, story, old[0], 1).unwrap();
        db::delete_notes(&conn, &[read_by_a_running_turn]).unwrap();

        let notes = db::list_notes(&conn, story).unwrap();
        assert_eq!(notes.len(), 2);
        assert_eq!(notes[0].text, "other");
        assert!(notes[1].text.contains("second") && !notes[1].text.contains("first"));
        assert!(!notes[1].text.contains("\"id\""));

        apply_scenes(&conn, story, &[scene("from claude")]).unwrap();
        assert_eq!(db::list_notes(&conn, story).unwrap().len(), 1);
    }

    #[test]
    fn a_change_that_changes_nothing_leaves_no_trace() {
        let (mut conn, story, old) = story_with(&["a", "b"]);

        move_scene(&mut conn, story, old[1], 1).unwrap();
        update_scene(&mut conn, story, old[0], "a".into(), "a".into()).unwrap();

        assert!(db::list_revisions(&conn, story).unwrap().is_empty());
        assert!(db::list_notes(&conn, story).unwrap().is_empty());
    }

    #[test]
    fn unknown_scenes_and_positions_are_refused_without_a_trace() {
        let (mut conn, story, old) = story_with(&["a"]);
        let (_, _, foreign) = story_with(&["z", "z"]);

        assert!(insert_scene(&mut conn, story, foreign[1]).is_err());
        assert!(delete_scene(&mut conn, story, foreign[1]).is_err());
        assert!(move_scene(&mut conn, story, old[0], 1).is_err());
        assert!(move_scene(&mut conn, story, old[0], -1).is_err());
        assert!(update_scene(&mut conn, 999, old[0], "t".into(), "p".into()).is_err());
        assert!(db::list_revisions(&conn, story).unwrap().is_empty());
    }

    #[test]
    fn revisions_of_older_builds_without_ids_still_restore() {
        let (mut conn, story, _) = story_with(&["new"]);
        let old = db::add_revision(
            &conn,
            story,
            REVISION_KIND_SCENES,
            r#"[{"text":"","image_prompt":""},{"text":"","image_prompt":""}]"#,
        )
        .unwrap();

        restore_revision(&mut conn, old).unwrap();

        assert_eq!(texts(&conn, story), ["", ""]);
    }

    fn pair_of(text: &str, image_prompt: &str) -> NewScene {
        NewScene {
            text: text.into(),
            image_prompt: image_prompt.into(),
        }
    }

    /// (text, prompt) of the saved versions of a scene, newest first.
    fn versions(conn: &Connection, story: i64, scene: i64) -> Vec<(String, String)> {
        db::list_scene_versions(conn, story, scene)
            .unwrap()
            .into_iter()
            .map(|v| (v.text, v.image_prompt))
            .collect()
    }

    fn pairs(list: &[(&str, &str)]) -> Vec<(String, String)> {
        list.iter()
            .map(|(t, p)| ((*t).to_owned(), (*p).to_owned()))
            .collect()
    }

    #[test]
    fn every_way_of_changing_a_scene_saves_the_previous_pair() {
        let (mut conn, story, old) = story_with(&["a", "b"]);

        update_scene(&mut conn, story, old[0], "hand".into(), "a".into()).unwrap();
        apply_scenes(&conn, story, &[pair_of("claude", "a"), pair_of("b", "b")]).unwrap();
        let revision = db::list_revisions(&conn, story).unwrap()[0].id;
        restore_revision(&mut conn, revision).unwrap();

        assert_eq!(ids(&conn, story), old);
        assert_eq!(
            versions(&conn, story, old[0]),
            pairs(&[("claude", "a"), ("hand", "a"), ("a", "a")])
        );
        assert!(versions(&conn, story, old[1]).is_empty());
    }

    #[test]
    fn moving_and_filling_an_empty_scene_save_nothing() {
        let (mut conn, story, old) = story_with(&["a"]);
        let new = insert_scene(&mut conn, story, old[0]).unwrap();

        update_scene(&mut conn, story, new, "filled".into(), "".into()).unwrap();
        move_scene(&mut conn, story, new, 0).unwrap();

        assert!(versions(&conn, story, new).is_empty());
        assert!(versions(&conn, story, old[0]).is_empty());
    }

    #[test]
    fn restoring_a_version_has_the_effects_of_a_hand_edit() {
        let (mut conn, story, old) = story_with(&["a"]);
        update_scene(
            &mut conn,
            story,
            old[0],
            "new".into(),
            "newer prompt".into(),
        )
        .unwrap();
        media::request_asset(&conn, story, 0, KIND_AUDIO).unwrap();
        db::delete_scenes_note(&conn, story).unwrap();
        let version = db::list_scene_versions(&conn, story, old[0]).unwrap()[0].id;
        let revisions = db::list_revisions(&conn, story).unwrap().len();

        restore_scene_version(&mut conn, story, version).unwrap();

        assert_eq!(texts(&conn, story), ["a"]);
        assert_eq!(db::list_scenes(&conn, story).unwrap()[0].image_prompt, "a");
        assert_eq!(
            versions(&conn, story, old[0]),
            pairs(&[("new", "newer prompt"), ("a", "a")])
        );
        assert_eq!(
            db::list_revisions(&conn, story).unwrap().len(),
            revisions + 1
        );
        assert!(media::list_assets(&conn, story).unwrap().is_empty());
        assert_eq!(db::list_notes(&conn, story).unwrap().len(), 1);
    }

    #[test]
    fn versions_of_another_story_or_of_a_removed_scene_are_refused() {
        let (mut conn, story, old) = story_with(&["a", "b"]);
        update_scene(&mut conn, story, old[0], "new".into(), "a".into()).unwrap();
        let version = db::list_scene_versions(&conn, story, old[0]).unwrap()[0].id;
        let other = db::create_story(&conn, "other", "t").unwrap().id;

        assert!(restore_scene_version(&mut conn, other, version).is_err());
        let revision = delete_scene(&mut conn, story, old[0]).unwrap();
        assert!(restore_scene_version(&mut conn, story, version).is_err());
        assert_eq!(texts(&conn, story), ["b"]);

        restore_revision(&mut conn, revision).unwrap();
        assert_eq!(versions(&conn, story, old[0]), pairs(&[("a", "a")]));
        restore_scene_version(&mut conn, story, version).unwrap();
        assert_eq!(texts(&conn, story), ["a", "b"]);
    }

    #[test]
    fn deleting_a_story_removes_its_scene_versions() {
        let (mut conn, story, old) = story_with(&["a"]);
        update_scene(&mut conn, story, old[0], "new".into(), "a".into()).unwrap();

        db::delete_story(&conn, story).unwrap();

        assert!(versions(&conn, story, old[0]).is_empty());
    }

    #[test]
    fn claudes_list_keeps_the_ids_of_the_scenes_it_continues() {
        let (conn, story, old) = story_with(&["a", "b", "c"]);

        // Moved, rewritten and new.
        apply_scenes(
            &conn,
            story,
            &[
                scene_named("c"),
                scene_named("rewritten"),
                scene_named("a"),
                scene_named("d"),
            ],
        )
        .unwrap();

        let now = ids(&conn, story);
        assert_eq!((now[0], now[2]), (old[2], old[0]));
        // "b" is not between "c" and "a" in the old list, so sharing its place proves nothing.
        assert!(!old.contains(&now[1]) && !old.contains(&now[3]));
    }

    #[test]
    fn a_scene_rewritten_between_the_same_neighbours_or_at_an_end_keeps_its_id() {
        for rewritten in 0..3 {
            let (conn, story, old) = story_with(&["a", "b", "c"]);
            let mut list = ["a", "b", "c"].map(scene_named);
            list[rewritten] = scene_named("new");

            apply_scenes(&conn, story, &list).unwrap();

            assert_eq!(ids(&conn, story), old);
            assert_eq!(versions(&conn, story, old[rewritten]).len(), 1);
        }
    }

    #[test]
    fn a_rewrite_next_to_a_removed_scene_never_takes_the_removed_scenes_id() {
        let (conn, story, old) = story_with(&["a", "b", "c"]);

        apply_scenes(&conn, story, &["B", "c"].map(scene_named)).unwrap();

        // Two old scenes for one new one: which was rewritten is unknown, so it starts a history of its own.
        let now = ids(&conn, story);
        assert!(!old.contains(&now[0]));
        assert_eq!(now[1], old[2]);
        assert!(versions(&conn, story, old[0]).is_empty());
    }

    #[test]
    fn a_match_by_place_alone_gives_way_to_the_pairing_between_neighbours() {
        let (conn, story, old) = story_with(&["a", "b", "c", "d"]);

        // "B" sits where "c" was.
        let list = ["x", "a", "B", "C", "d"].map(scene_named);
        apply_scenes(&conn, story, &list).unwrap();

        let now = ids(&conn, story);
        assert_eq!(now[1..], old[..]);
        assert!(!old.contains(&now[0]));
    }

    #[test]
    fn the_id_goes_with_media_that_follows_the_place() {
        let (conn, story, old) = story_with(&["a", "b", "c"]);
        picture(&conn, story, 0, "of a");

        apply_scenes(&conn, story, &["B", "c"].map(scene_named)).unwrap();

        assert_eq!(ids(&conn, story), [old[0], old[2]]);
        assert_eq!(pictures(&conn, story), at(&[(0, "of a")]));
    }

    #[test]
    fn leftover_scenes_between_matched_neighbours_are_paired_in_order() {
        let (conn, story, old) = story_with(&["u", "v", "a", "b", "c", "d"]);

        // The rewritten scenes land on places other scenes already hold, so nothing matches them for media.
        let list = ["a", "B", "C", "d", "u", "v"].map(scene_named);
        apply_scenes(&conn, story, &list).unwrap();

        assert_eq!(
            ids(&conn, story),
            [old[2], old[3], old[4], old[5], old[0], old[1]]
        );
        assert_eq!(versions(&conn, story, old[3]), pairs(&[("b", "b")]));
        assert_eq!(versions(&conn, story, old[4]), pairs(&[("c", "c")]));
    }

    #[test]
    fn unequal_leftovers_are_not_paired() {
        let (conn, story, old) = story_with(&["a", "b", "c"]);

        let list = ["x", "a", "B1", "B2", "c"].map(scene_named);
        apply_scenes(&conn, story, &list).unwrap();

        assert!(!ids(&conn, story).contains(&old[1]));
    }

    #[test]
    fn a_leftover_scene_with_media_is_not_paired_so_undo_still_brings_the_media_back() {
        let (mut conn, story, old) = story_with(&["a", "b", "c"]);
        picture(&conn, story, 1, "of b");

        let list = ["x", "a", "B", "c"].map(scene_named);
        apply_scenes(&conn, story, &list).unwrap();
        assert!(!ids(&conn, story).contains(&old[1]));
        assert!(pictures(&conn, story).is_empty());

        let revision = db::list_revisions(&conn, story).unwrap()[0].id;
        restore_revision(&mut conn, revision).unwrap();
        assert_eq!(ids(&conn, story), old);
        assert_eq!(pictures(&conn, story), at(&[(1, "of b")]));
    }

    #[test]
    fn a_removed_scene_claude_brings_back_has_its_id_and_history() {
        let (mut conn, story, old) = story_with(&["a", "b"]);
        update_scene(&mut conn, story, old[1], "b2".into(), "b".into()).unwrap();
        picture(&conn, story, 1, "of b");
        apply_scenes(&conn, story, &[scene_named("a")]).unwrap();

        apply_scenes(&conn, story, &[scene_named("a"), pair_of("b2", "b")]).unwrap();

        assert_eq!(ids(&conn, story), old);
        assert_eq!(versions(&conn, story, old[1]), pairs(&[("b", "b")]));
        assert_eq!(pictures(&conn, story), at(&[(1, "of b")]));
    }

    fn scene_named(name: &str) -> NewScene {
        pair_of(name, name)
    }

    /// Runs a turn whose reply is this raw text, as if Claude had been shown the current scenes.
    fn turn(conn: &mut Connection, story: i64, raw: &str) {
        let shown = db::list_scenes(conn, story).unwrap();
        turn_about(conn, story, &shown, raw);
    }

    fn turn_about(conn: &mut Connection, story: i64, shown: &[Scene], raw: &str) {
        let sent: Vec<i64> = db::list_notes(conn, story)
            .unwrap()
            .iter()
            .map(|n| n.id)
            .collect();
        let parsed = chat::parse_envelope(raw);
        finish_turn(conn, story, shown, &sent, &parsed.reply, &parsed.update).unwrap();
    }

    fn changing(changes: &str) -> String {
        format!(r#"{{"reply":"done","scenes":null,"changes":[{changes}]}}"#)
    }

    fn last_message(conn: &Connection, story: i64) -> db::Message {
        db::list_messages(conn, story).unwrap().pop().unwrap()
    }

    fn undo_id(conn: &Connection, story: i64, message: usize) -> Option<i64> {
        db::list_messages(conn, story).unwrap()[message]
            .changes
            .as_ref()
            .unwrap()
            .undo_revision_id
    }

    fn notes(conn: &Connection, story: i64) -> Vec<String> {
        db::list_notes(conn, story)
            .unwrap()
            .into_iter()
            .map(|n| n.text)
            .collect()
    }

    #[test]
    fn the_first_split_lists_every_scene_as_added_without_an_undo() {
        let (mut conn, story) = setup();

        turn(
            &mut conn,
            story,
            r#"{"reply":"split","scenes":[{"text":"a","image_prompt":"a"},{"text":"b","image_prompt":"b"}]}"#,
        );

        let message = last_message(&conn, story);
        assert!(message.scenes_changed && !message.rejected);
        assert_eq!(
            message.changes,
            Some(SceneChanges {
                added: ids(&conn, story),
                ..SceneChanges::default()
            })
        );
        assert_eq!(texts(&conn, story), ["a", "b"]);
        assert!(notes(&conn, story).is_empty());
    }

    #[test]
    fn changes_are_applied_by_id_and_media_and_history_follow() {
        let (mut conn, story, old) = story_with(&["a", "b", "c", "d"]);
        for (position, name) in (0..).zip(["a", "b", "c", "d"]) {
            picture(&conn, story, position, name);
        }

        turn(
            &mut conn,
            story,
            &changing(
                r#"{"op":"edit","scene":3,"text":"C"},
                   {"op":"move","scene":4,"after":0},
                   {"op":"delete","scene":2},
                   {"op":"insert","after":3,"text":"x","image_prompt":"x"}"#,
            ),
        );

        let now = ids(&conn, story);
        assert_eq!(texts(&conn, story), ["d", "a", "C", "x"]);
        assert_eq!(now[..3], [old[3], old[0], old[2]]);
        assert!(!old.contains(&now[3]));
        assert_eq!(pictures(&conn, story), at(&[(0, "d"), (1, "a"), (2, "c")]));
        assert_eq!(versions(&conn, story, old[2]), pairs(&[("c", "c")]));
        assert!(versions(&conn, story, old[0]).is_empty());

        let revision = db::list_revisions(&conn, story).unwrap()[0].id;
        assert_eq!(
            last_message(&conn, story).changes,
            Some(SceneChanges {
                edited: vec![old[2]],
                added: vec![now[3]],
                moved: vec![old[3]],
                removed: vec![2],
                undo_revision_id: Some(revision),
            })
        );
        let note = notes(&conn, story);
        assert_eq!(note.len(), 1);
        assert!(note[0].contains(r#"{"number":1,"text":"d""#));
        assert!(note[0].contains(r#"{"number":4,"text":"x""#));

        restore_revision(&mut conn, revision).unwrap();
        assert_eq!(ids(&conn, story), old);
        assert_eq!(texts(&conn, story), ["a", "b", "c", "d"]);
        assert_eq!(
            pictures(&conn, story),
            at(&[(0, "a"), (1, "b"), (2, "c"), (3, "d")])
        );
    }

    #[test]
    fn an_edit_alone_leaves_no_note_and_takes_back_outdated_requests() {
        let (mut conn, story, _) = story_with(&["a", "b"]);
        media::request_asset(&conn, story, 0, KIND_AUDIO).unwrap();
        media::request_asset(&conn, story, 1, KIND_AUDIO).unwrap();
        let second = ids(&conn, story)[1];
        update_scene(&mut conn, story, second, "b".into(), "p".into()).unwrap();

        turn(
            &mut conn,
            story,
            &changing(r#"{"op":"edit","scene":1,"text":"A"}"#),
        );

        assert!(notes(&conn, story).is_empty());
        let left: Vec<i64> = media::list_assets(&conn, story)
            .unwrap()
            .into_iter()
            .map(|a| a.position)
            .collect();
        assert_eq!(left, [1]);
    }

    #[test]
    fn a_reply_that_changes_nothing_has_no_changes() {
        let (mut conn, story, _) = story_with(&["a"]);

        turn(
            &mut conn,
            story,
            &changing(r#"{"op":"edit","scene":1,"text":"a"}"#),
        );

        let message = last_message(&conn, story);
        assert_eq!(message.content, "done");
        assert!(!message.scenes_changed && !message.rejected);
        assert_eq!(message.changes, None);
        assert!(db::list_revisions(&conn, story).unwrap().is_empty());
    }

    #[test]
    fn a_rejected_reply_changes_nothing_and_claude_is_told_why() {
        let full_list = r#"{"reply":"secret","scenes":[{"text":"z","image_prompt":"z"}]}"#;
        let valid_then_missing =
            changing(r#"{"op":"edit","scene":1,"text":"A"},{"op":"delete","scene":9}"#);
        let unknown = changing(r#"{"op":"swap","scene":1}"#);
        let cases = [
            (valid_then_missing.as_str(), "сцены 9 нет", "no scene 9"),
            (unknown.as_str(), "неверном формате", "swap"),
            (full_list, "весь список сцен", "already has scenes"),
        ];
        for (raw, shown, told) in cases {
            let (mut conn, story, old) = story_with(&["a", "b"]);
            media::request_asset(&conn, story, 0, KIND_AUDIO).unwrap();
            db::add_note(&conn, story, "already sent").unwrap();

            turn(&mut conn, story, raw);

            let message = last_message(&conn, story);
            assert!(message.rejected && !message.scenes_changed, "{raw}");
            assert_eq!(message.changes, None);
            assert!(message.content.starts_with("Ответ не применён: "));
            assert!(message.content.contains(shown), "{}", message.content);
            assert_eq!(ids(&conn, story), old);
            assert_eq!(texts(&conn, story), ["a", "b"]);
            assert!(db::list_revisions(&conn, story).unwrap().is_empty());
            assert_eq!(media::list_assets(&conn, story).unwrap().len(), 1);
            let note = notes(&conn, story);
            assert_eq!(note.len(), 1, "{note:?}");
            assert!(note[0].contains("NOT applied") && note[0].contains(told));
        }
    }

    #[test]
    fn changes_to_scenes_edited_while_claude_answered_are_rejected() {
        let (mut conn, story, old) = story_with(&["a", "b"]);
        let shown = db::list_scenes(&conn, story).unwrap();
        move_scene(&mut conn, story, old[1], 0).unwrap();

        // The manual note was written after the turn read the notes, so it is not among the sent ones.
        let parsed = chat::parse_envelope(&changing(r#"{"op":"delete","scene":1}"#));
        finish_turn(&mut conn, story, &shown, &[], &parsed.reply, &parsed.update).unwrap();

        assert!(last_message(&conn, story).rejected);
        assert_eq!(texts(&conn, story), ["b", "a"]);
        assert_eq!(notes(&conn, story).len(), 2);

        turn_about(&mut conn, story, &shown, r#"{"reply":"just talk"}"#);
        assert_eq!(last_message(&conn, story).content, "just talk");
        assert!(!last_message(&conn, story).rejected);
    }

    #[test]
    fn undo_is_offered_only_while_the_scenes_are_what_the_reply_left() {
        let (mut conn, story, old) = story_with(&["a", "b"]);
        turn(
            &mut conn,
            story,
            &changing(r#"{"op":"edit","scene":1,"text":"A"}"#),
        );
        assert!(undo_id(&conn, story, 0).is_some());

        update_scene(&mut conn, story, old[1], "hand".into(), "b".into()).unwrap();
        assert_eq!(undo_id(&conn, story, 0), None);

        turn(&mut conn, story, &changing(r#"{"op":"delete","scene":2}"#));
        let undo = undo_id(&conn, story, 1).unwrap();
        assert_eq!(undo_id(&conn, story, 0), None);

        restore_revision(&mut conn, undo).unwrap();
        assert_eq!(texts(&conn, story), ["A", "hand"]);
        assert_eq!(undo_id(&conn, story, 1), None);
    }

    #[test]
    fn a_paid_generation_survives_a_chat_delete_and_its_undo() {
        // Launched without saved ids, and launched with them (only the result is missing).
        for (session, awaiting) in [(None, false), (Some("s"), true)] {
            let (mut conn, story, old) = story_with(&["a", "b"]);
            media::request_asset(&conn, story, 1, KIND_AUDIO).unwrap();
            conn.execute(
                "UPDATE scene_assets SET started_at = CURRENT_TIMESTAMP, session_id = ?1, flow_id = ?1",
                [session],
            )
            .unwrap();

            turn(&mut conn, story, &changing(r#"{"op":"delete","scene":2}"#));
            assert!(media::list_assets(&conn, story).unwrap().is_empty());
            let undo = undo_id(&conn, story, 0).unwrap();
            restore_revision(&mut conn, undo).unwrap();

            assert_eq!(ids(&conn, story), old);
            let assets = media::list_assets(&conn, story).unwrap();
            assert_eq!(assets.len(), 1);
            assert_eq!(
                (assets[0].position, assets[0].status.as_str()),
                (1, "requested")
            );
            assert_eq!(
                (assets[0].in_progress, assets[0].awaiting_result),
                (true, awaiting)
            );
        }
    }

    #[test]
    fn references_and_character_switches_follow_chat_changes_and_their_undo() {
        let (mut conn, story, _) = story_with(&["a", "b", "c"]);
        media::set_reference(&conn, story, 1, "of b").unwrap();
        conn.execute(
            "INSERT INTO story_characters (story_id, name, file_path) VALUES (?1, 'Owl', 'owl')",
            [story],
        )
        .unwrap();
        let owl = conn.last_insert_rowid();
        crate::characters::set_in_scene(&conn, story, 2, owl, false).unwrap();
        // (positions of the references, positions where the character is off)
        let places = |conn: &Connection| {
            let references: Vec<i64> = media::list_references(conn, story)
                .unwrap()
                .iter()
                .map(|r| r.position)
                .collect();
            let off: Vec<i64> = crate::characters::list_off(conn, story)
                .unwrap()
                .iter()
                .map(|o| o.position)
                .collect();
            (references, off)
        };

        turn(
            &mut conn,
            story,
            &changing(r#"{"op":"delete","scene":2},{"op":"move","scene":3,"after":0}"#),
        );
        assert_eq!(places(&conn), (vec![], vec![0]));

        let undo = undo_id(&conn, story, 0).unwrap();
        restore_revision(&mut conn, undo).unwrap();
        assert_eq!(places(&conn), (vec![1], vec![2]));
    }

    #[test]
    fn a_first_split_sent_as_changes_is_applied() {
        let (mut conn, story) = setup();

        turn(
            &mut conn,
            story,
            &changing(
                r#"{"op":"insert","after":0,"text":"a","image_prompt":"a"},
                   {"op":"insert","after":0,"text":"b","image_prompt":"b"}"#,
            ),
        );

        assert_eq!(texts(&conn, story), ["a", "b"]);
        assert_eq!(
            last_message(&conn, story).changes,
            Some(SceneChanges {
                added: ids(&conn, story),
                ..SceneChanges::default()
            })
        );
        assert!(db::list_revisions(&conn, story).unwrap().is_empty());
    }
}
