//! The operations Claude sends to change a story's scenes, and what they make of the list. Nothing here is stored.
//!
//! Every number refers to the list as it was before the reply. `after: M` names the place right behind where scene M
//! stood (0 = the start), whether or not M itself is moved or deleted; whatever is inserted or moved to one place
//! stays in the order of the reply.

use serde::Deserialize;

use crate::db::{NewScene, SceneEntry};

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(tag = "op", rename_all = "lowercase", deny_unknown_fields)]
pub enum Change {
    Edit {
        scene: i64,
        #[serde(default)]
        text: Option<String>,
        #[serde(default)]
        image_prompt: Option<String>,
    },
    Insert {
        after: i64,
        text: String,
        image_prompt: String,
    },
    Delete {
        scene: i64,
    },
    Move {
        scene: i64,
        after: i64,
    },
}

/// Why a reply was not applied.
#[derive(Debug, Clone, PartialEq)]
pub enum Rejection {
    /// The reply is not in the protocol's shape; the detail is for Claude.
    Malformed(String),
    FullList,
    NoSuchScene(i64),
    Conflict(i64),
    NoScenesLeft,
    ScenesChangedMeanwhile,
}

impl Rejection {
    /// What the user reads in the chat instead of Claude's reply.
    pub fn message(&self) -> String {
        let why = match self {
            Self::Malformed(_) => "изменения записаны в неверном формате".to_owned(),
            Self::FullList => "вместо изменений прислан весь список сцен".to_owned(),
            Self::NoSuchScene(number) => format!("сцены {number} нет"),
            Self::Conflict(number) => format!("изменения сцены {number} противоречат друг другу"),
            Self::NoScenesLeft => "не осталось бы ни одной сцены".to_owned(),
            Self::ScenesChangedMeanwhile => "пока Claude отвечал, сцены изменились".to_owned(),
        };
        format!("Ответ не применён: {why}. Ничего не изменилось.")
    }

    /// What Claude is told with the next message.
    pub fn note(&self) -> String {
        let why = match self {
            Self::Malformed(detail) => format!("it did not follow the reply format ({detail})"),
            Self::FullList => {
                "it returned \"scenes\" although the story already has scenes; use \"changes\""
                    .to_owned()
            }
            Self::NoSuchScene(number) => format!("there is no scene {number}"),
            Self::Conflict(number) => format!("it had conflicting operations on scene {number}"),
            Self::NoScenesLeft => "it would have left the story without scenes".to_owned(),
            Self::ScenesChangedMeanwhile => {
                "the user changed the scenes while you were answering".to_owned()
            }
        };
        format!(
            "Your previous reply was NOT applied: {why}. The user did not see its text and none of its changes were made."
        )
    }
}

/// What a list of operations makes of the scenes. Scenes without an id are the inserted ones.
#[derive(Debug, PartialEq)]
pub struct Plan {
    pub scenes: Vec<SceneEntry>,
    /// Ids of the scenes whose text or prompt differ, in the new order.
    pub edited: Vec<i64>,
    /// Ids of the moved scenes that ended up with other scenes before them, in the new order.
    pub moved: Vec<i64>,
    /// Numbers the deleted scenes had, ascending.
    pub removed: Vec<i64>,
}

/// One scene put at a place by the reply.
enum Placed {
    New(NewScene),
    /// Index of an old scene.
    Old(usize),
}

fn index_of(number: i64, len: usize) -> Result<usize, Rejection> {
    usize::try_from(number)
        .ok()
        .filter(|number| (1..=len).contains(number))
        .map(|number| number - 1)
        .ok_or(Rejection::NoSuchScene(number))
}

/// Index of the place behind scene `after`; 0 is the start.
fn place_of(after: i64, len: usize) -> Result<usize, Rejection> {
    usize::try_from(after)
        .ok()
        .filter(|after| *after <= len)
        .ok_or(Rejection::NoSuchScene(after))
}

/// Applies the operations to a list. Any invalid one refuses them all.
pub fn plan(before: &[SceneEntry], changes: &[Change]) -> Result<Plan, Rejection> {
    let len = before.len();
    let mut content: Vec<NewScene> = before.iter().map(|entry| entry.scene.clone()).collect();
    let (mut edited, mut moved, mut deleted) =
        (vec![false; len], vec![false; len], vec![false; len]);
    let mut places: Vec<Vec<Placed>> = (0..=len).map(|_| Vec::new()).collect();
    for change in changes {
        match change {
            Change::Edit {
                scene,
                text,
                image_prompt,
            } => {
                let index = index_of(*scene, len)?;
                if text.is_none() && image_prompt.is_none() {
                    return Err(Rejection::Malformed(format!(
                        "the edit of scene {scene} changes nothing"
                    )));
                }
                if edited[index] || deleted[index] {
                    return Err(Rejection::Conflict(*scene));
                }
                edited[index] = true;
                if let Some(text) = text {
                    content[index].text.clone_from(text);
                }
                if let Some(image_prompt) = image_prompt {
                    content[index].image_prompt.clone_from(image_prompt);
                }
            }
            Change::Insert {
                after,
                text,
                image_prompt,
            } => places[place_of(*after, len)?].push(Placed::New(NewScene {
                text: text.clone(),
                image_prompt: image_prompt.clone(),
            })),
            Change::Delete { scene } => {
                let index = index_of(*scene, len)?;
                if edited[index] || moved[index] || deleted[index] {
                    return Err(Rejection::Conflict(*scene));
                }
                deleted[index] = true;
            }
            Change::Move { scene, after } => {
                let index = index_of(*scene, len)?;
                let place = place_of(*after, len)?;
                if moved[index] || deleted[index] {
                    return Err(Rejection::Conflict(*scene));
                }
                moved[index] = true;
                places[place].push(Placed::Old(index));
            }
        }
    }

    let old = |index: usize| SceneEntry {
        id: before[index].id,
        scene: content[index].clone(),
    };
    let mut scenes = Vec::new();
    // For every new scene, the old index it continues.
    let mut origins = Vec::new();
    for (place, placed) in places.into_iter().enumerate() {
        // The scene that stood right before this place, if it stays there.
        if let Some(index) = place.checked_sub(1)
            && !moved[index]
            && !deleted[index]
        {
            scenes.push(old(index));
            origins.push(Some(index));
        }
        for item in placed {
            match item {
                Placed::New(scene) => {
                    scenes.push(SceneEntry { id: None, scene });
                    origins.push(None);
                }
                Placed::Old(index) => {
                    scenes.push(old(index));
                    origins.push(Some(index));
                }
            }
        }
    }
    if scenes.is_empty() {
        return Err(Rejection::NoScenesLeft);
    }

    let mut changed_ids = Vec::new();
    let mut moved_ids = Vec::new();
    for (at, origin) in origins.iter().enumerate() {
        let Some(index) = *origin else { continue };
        let Some(id) = before[index].id else { continue };
        if edited[index] && content[index] != before[index].scene {
            changed_ids.push(id);
        }
        if moved[index] {
            let mut ahead: Vec<usize> = origins[..at].iter().flatten().copied().collect();
            ahead.sort_unstable();
            if !ahead.into_iter().eq((0..index).filter(|i| !deleted[*i])) {
                moved_ids.push(id);
            }
        }
    }
    Ok(Plan {
        scenes,
        edited: changed_ids,
        moved: moved_ids,
        removed: (1..)
            .zip(deleted)
            .filter_map(|(number, deleted)| deleted.then_some(number))
            .collect(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Scenes named a, b, c, ... with the ids 1, 2, 3, ...
    fn list(len: usize) -> Vec<SceneEntry> {
        (1..)
            .zip(["a", "b", "c", "d", "e"])
            .take(len)
            .map(|(id, name)| SceneEntry {
                id: Some(id),
                scene: NewScene {
                    text: name.into(),
                    image_prompt: name.into(),
                },
            })
            .collect()
    }

    fn insert(after: i64, name: &str) -> Change {
        Change::Insert {
            after,
            text: name.into(),
            image_prompt: name.into(),
        }
    }

    fn moving(scene: i64, after: i64) -> Change {
        Change::Move { scene, after }
    }

    fn delete(scene: i64) -> Change {
        Change::Delete { scene }
    }

    fn edit(scene: i64, text: Option<&str>) -> Change {
        Change::Edit {
            scene,
            text: text.map(str::to_owned),
            image_prompt: None,
        }
    }

    fn texts(len: usize, changes: &[Change]) -> Vec<String> {
        plan(&list(len), changes)
            .unwrap()
            .scenes
            .into_iter()
            .map(|entry| entry.scene.text)
            .collect()
    }

    #[test]
    fn numbers_refer_to_the_list_before_the_reply() {
        assert_eq!(
            texts(4, &[delete(1), edit(3, Some("C")), insert(4, "x")]),
            ["b", "C", "d", "x"]
        );
    }

    #[test]
    fn several_additions_to_one_place_keep_the_order_of_the_reply() {
        let changes = [insert(1, "x"), moving(3, 1), insert(1, "y"), insert(0, "z")];
        assert_eq!(texts(3, &changes), ["z", "a", "x", "c", "y", "b"]);
    }

    #[test]
    fn a_deleted_or_moved_anchor_still_names_its_old_place() {
        assert_eq!(texts(3, &[delete(2), insert(2, "x")]), ["a", "x", "c"]);
        assert_eq!(
            texts(3, &[moving(1, 3), insert(1, "x")]),
            ["x", "b", "c", "a"]
        );
        // Two scenes anchored on each other swap places.
        assert_eq!(texts(2, &[moving(1, 2), moving(2, 1)]), ["b", "a"]);
    }

    #[test]
    fn edited_moved_and_removed_are_reported() {
        let changes = [delete(4), edit(3, Some("C")), moving(3, 0), delete(2)];
        let plan = plan(&list(4), &changes).unwrap();

        assert_eq!(plan.edited, [3]);
        assert_eq!(plan.moved, [3]);
        assert_eq!(plan.removed, [2, 4]);
        let ids: Vec<_> = plan.scenes.iter().map(|entry| entry.id).collect();
        assert_eq!(ids, [Some(3), Some(1)]);
    }

    #[test]
    fn operations_that_leave_a_scene_as_it_was_are_not_reported() {
        let before = list(3);
        let changes = [moving(2, 1), moving(3, 3), edit(1, Some("a"))];
        let plan = plan(&before, &changes).unwrap();

        assert_eq!(plan.scenes, before);
        assert!(plan.edited.is_empty() && plan.moved.is_empty());
    }

    #[test]
    fn missing_scenes_conflicts_and_an_empty_result_are_refused() {
        let refused = |changes: &[Change]| plan(&list(3), changes).unwrap_err();

        assert_eq!(refused(&[delete(9)]), Rejection::NoSuchScene(9));
        assert_eq!(refused(&[delete(0)]), Rejection::NoSuchScene(0));
        assert_eq!(refused(&[insert(4, "x")]), Rejection::NoSuchScene(4));
        assert_eq!(refused(&[insert(-1, "x")]), Rejection::NoSuchScene(-1));
        assert_eq!(refused(&[moving(1, 9)]), Rejection::NoSuchScene(9));
        for pair in [
            [edit(2, Some("x")), delete(2)],
            [delete(2), edit(2, Some("x"))],
            [moving(2, 0), delete(2)],
            [delete(2), moving(2, 0)],
            [delete(2), delete(2)],
            [edit(2, Some("x")), edit(2, Some("y"))],
            [moving(2, 0), moving(2, 3)],
        ] {
            assert_eq!(refused(&pair), Rejection::Conflict(2), "{pair:?}");
        }
        assert!(matches!(refused(&[edit(1, None)]), Rejection::Malformed(_)));
        assert_eq!(
            refused(&[delete(1), delete(2), delete(3)]),
            Rejection::NoScenesLeft
        );
    }

    #[test]
    fn the_refusal_names_the_scene_in_russian() {
        assert_eq!(
            Rejection::NoSuchScene(9).message(),
            "Ответ не применён: сцены 9 нет. Ничего не изменилось."
        );
    }
}
