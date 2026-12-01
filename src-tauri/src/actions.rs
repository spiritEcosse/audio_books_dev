//! State-changing operations that keep a revision trail, so every replacement can be undone.

use rusqlite::Connection;

use crate::db::{self, NewScene, SceneEntry};
use crate::error::AppError;
use crate::{media, scene_moves};

pub const KIND_STORY_TEXT: &str = "story_text";
pub const KIND_SCENES: &str = "scenes";

fn scene_entries(conn: &Connection, story_id: i64) -> Result<Vec<SceneEntry>, AppError> {
    Ok(db::list_scenes(conn, story_id)?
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

fn to_json<T: serde::Serialize>(scenes: &[T]) -> Result<String, AppError> {
    serde_json::to_string(scenes).map_err(|e| AppError::new(format!("cannot snapshot scenes: {e}")))
}

/// Saves the scenes as a revision, ids included, so that restoring it gives each scene its own media back.
fn add_scenes_revision(
    conn: &Connection,
    story_id: i64,
    scenes: &[SceneEntry],
) -> Result<i64, AppError> {
    db::add_revision(conn, story_id, KIND_SCENES, &to_json(scenes)?)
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
    let scenes: Vec<&NewScene> = scenes.iter().map(|entry| &entry.scene).collect();
    db::set_scenes_note(
        conn,
        story_id,
        &format!("{what} The current scenes are now:\n{}", to_json(&scenes)?),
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

fn set_story_text(conn: &Connection, story_id: i64, text: &str) -> Result<(), AppError> {
    let current = db::get_story(conn, story_id)?;
    db::add_revision(conn, story_id, KIND_STORY_TEXT, &current.text)?;
    db::update_story_text(conn, story_id, text)
}

/// Replaces all scenes with Claude's list, saving the previous ones as a revision first. A pending note about
/// the scenes is dropped: it would describe a list that no longer exists.
pub fn apply_scenes(
    conn: &mut Connection,
    story_id: i64,
    scenes: &[NewScene],
) -> Result<(), AppError> {
    snapshot_scenes(conn, story_id)?;
    db::replace_scenes(conn, story_id, scenes)?;
    db::delete_scenes_note(conn, story_id)
}

/// Saves the proposed story text. Returns the story id.
pub fn accept_proposal(conn: &Connection, message_id: i64) -> Result<i64, AppError> {
    let (story_id, proposal) = db::get_proposal(conn, message_id)?;
    if proposal.state != "pending" {
        return Err(AppError::new("this proposal was already answered"));
    }
    set_story_text(conn, story_id, &proposal.text)?;
    db::set_proposal_state(conn, message_id, "accepted")?;
    db::add_note(
        conn,
        story_id,
        "The user ACCEPTED your proposed story text; it is now the story's saved text.",
    )?;
    Ok(story_id)
}

pub fn reject_proposal(conn: &Connection, message_id: i64) -> Result<i64, AppError> {
    let (story_id, proposal) = db::get_proposal(conn, message_id)?;
    if proposal.state != "pending" {
        return Err(AppError::new("this proposal was already answered"));
    }
    db::set_proposal_state(conn, message_id, "rejected")?;
    db::add_note(
        conn,
        story_id,
        "The user REJECTED your proposed story text; the saved story text is unchanged.",
    )?;
    Ok(story_id)
}

/// Restores an older version. The current state is snapshotted first, so a restore can be
/// undone too. Returns the story id.
pub fn restore_revision(conn: &mut Connection, revision_id: i64) -> Result<i64, AppError> {
    let revision = db::get_revision(conn, revision_id)?;
    let story_id = revision.story_id;
    match revision.kind.as_str() {
        KIND_STORY_TEXT => {
            set_story_text(conn, story_id, &revision.payload)?;
            db::add_note(
                conn,
                story_id,
                &format!(
                    "The user restored an earlier version of the story text. The saved story text is now:\n{}",
                    revision.payload
                ),
            )?;
        }
        KIND_SCENES => {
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
        }
        other => return Err(AppError::new(format!("unknown revision kind: {other}"))),
    }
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

    fn proposal_message(conn: &Connection, story_id: i64, text: &str) -> i64 {
        let msg = db::add_message(conn, story_id, "assistant", "here", false).unwrap();
        db::add_proposal(conn, msg.id, text).unwrap();
        msg.id
    }

    #[test]
    fn accepting_replaces_text_and_keeps_old_as_revision() {
        let (conn, id) = setup();
        let msg = proposal_message(&conn, id, "rewritten");

        accept_proposal(&conn, msg).unwrap();

        assert_eq!(db::get_story(&conn, id).unwrap().text, "rewritten");
        let revisions = db::list_revisions(&conn, id).unwrap();
        assert_eq!(
            (revisions[0].kind.as_str(), revisions[0].payload.as_str()),
            (KIND_STORY_TEXT, "original")
        );
        assert_eq!(db::list_notes(&conn, id).unwrap().len(), 1);
    }

    #[test]
    fn rejecting_leaves_text_untouched() {
        let (conn, id) = setup();
        let msg = proposal_message(&conn, id, "rewritten");

        reject_proposal(&conn, msg).unwrap();

        assert_eq!(db::get_story(&conn, id).unwrap().text, "original");
        assert!(db::list_revisions(&conn, id).unwrap().is_empty());
    }

    #[test]
    fn a_proposal_can_only_be_answered_once() {
        let (conn, id) = setup();
        let msg = proposal_message(&conn, id, "rewritten");
        accept_proposal(&conn, msg).unwrap();

        assert!(accept_proposal(&conn, msg).is_err());
        assert!(reject_proposal(&conn, msg).is_err());
    }

    #[test]
    fn applying_scenes_snapshots_the_previous_ones() {
        let (mut conn, id) = setup();
        apply_scenes(&mut conn, id, &[scene("first")]).unwrap();
        assert!(
            db::list_revisions(&conn, id).unwrap().is_empty(),
            "nothing to snapshot yet"
        );

        apply_scenes(&mut conn, id, &[scene("second")]).unwrap();

        let revisions = db::list_revisions(&conn, id).unwrap();
        assert_eq!(revisions.len(), 1);
        assert!(revisions[0].payload.contains("first"));
    }

    #[test]
    fn restoring_scenes_brings_them_back_and_is_itself_undoable() {
        let (mut conn, id) = setup();
        apply_scenes(&mut conn, id, &[scene("first")]).unwrap();
        apply_scenes(&mut conn, id, &[scene("second")]).unwrap();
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
    fn restoring_story_text_swaps_it_back() {
        let (mut conn, id) = setup();
        let msg = proposal_message(&conn, id, "rewritten");
        accept_proposal(&conn, msg).unwrap();
        let old = db::list_revisions(&conn, id).unwrap()[0].id;

        restore_revision(&mut conn, old).unwrap();

        assert_eq!(db::get_story(&conn, id).unwrap().text, "original");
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

        apply_scenes(&mut conn, story, &[scene("from claude")]).unwrap();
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
            KIND_SCENES,
            r#"[{"text":"","image_prompt":""},{"text":"","image_prompt":""}]"#,
        )
        .unwrap();

        restore_revision(&mut conn, old).unwrap();

        assert_eq!(texts(&conn, story), ["", ""]);
    }
}
