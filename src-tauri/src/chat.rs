use std::path::Path;

use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value};

use crate::claude;
use crate::db::{Message, NewScene, Scene, Story, StorySettings};
use crate::error::AppError;
use crate::profiles::Profile;
use crate::scene_changes::{Change, Rejection};

const BASE_SYSTEM_PROMPT: &str = "You are the editing assistant inside an audiobook video app. \
The user chats with you about one story. A story is split into scenes for an illustrated, \
narrated video: each scene's \"text\" is a consecutive passage read aloud (about 20-60 seconds); \
\"image_prompt\" is a vivid English description of one still image for the scene. \
While a story has no scenes, <story> holds its source text: the first split creates the scenes from it, \
in its original order and wording unless the user asks to change it. \
Once there are scenes, current_scenes IS the story text (the scene texts in order, each with its \"number\") \
and the source is no longer shown; when the user asks to rewrite or edit the story, change those scenes and \
leave the others alone. \
Reply language: match the user's language. \
ALWAYS reply with ONLY one JSON object, no code fences, no text around it, with these keys: \
\"reply\" (your message to the user), \"scenes\" and \"changes\". \
\"scenes\" is only for the first split, while the story has no scenes: the COMPLETE list \
[{\"text\": \"...\", \"image_prompt\": \"...\"}, ...]. Otherwise it is null; the app rejects a list of scenes \
once the story has them. \
\"changes\" is null when the scenes stay as they are, otherwise a list of operations of these shapes: \
{\"op\": \"edit\", \"scene\": N, \"text\": \"...\", \"image_prompt\": \"...\"} (give only what changes, at least one of the two), \
{\"op\": \"insert\", \"after\": N, \"text\": \"...\", \"image_prompt\": \"...\"} (after 0 = at the start), \
{\"op\": \"delete\", \"scene\": N}, \
{\"op\": \"move\", \"scene\": N, \"after\": M} (M may be 0). \
Every number refers to the list as it was BEFORE this reply, never as your earlier operations leave it. \
\"after\": M is the place right behind where scene M stood, even if this reply moves or deletes scene M. \
Inserts and moves with the same \"after\" end up there in the order you list them, so give scenes that must stay \
together the same \"after\". One scene may be edited and moved in the same reply, but not edited twice or \
moved twice, and a deleted scene takes no other operation. At least one scene must remain. \
If any operation is invalid, the app rejects the whole reply and changes nothing. \
You cannot touch files; the app applies \"scenes\" and \"changes\" for you. \
The app may prepend <app_notes> to a user message to tell you what happened outside your replies \
(the user restored an older version or edited the scenes by hand, a reply was rejected, the scene numbers \
changed); treat them as facts. The newest numbered list you were given or made is the one numbers refer to. \
<open_scene number=\"N\"/> before a message means the user has scene N open: the message is about that scene, \
unless it names another one (a scene named in the message wins). Without this tag the message is about the \
whole story; the tag applies only to the message it comes with. \
A scene with empty fields is one the user added to fill in later: keep it unless they ask otherwise.";

const AUDIENCE_GUIDE: &str = include_str!("../prompts/audience.md");

/// Base chat protocol, audience rules and the story's writing profile: the system prompt of every turn.
fn system_prompt(profile: &Profile) -> String {
    format!(
        "{BASE_SYSTEM_PROMPT}\n\n{AUDIENCE_GUIDE}\n\n{}",
        profile.body
    )
}

/// Everything one chat turn needs.
pub struct TurnInput<'a> {
    pub cwd: &'a Path,
    pub story: &'a Story,
    pub scenes: &'a [Scene],
    pub settings: &'a StorySettings,
    pub profile: &'a Profile,
    pub history: &'a [Message],
    pub session_id: Option<&'a str>,
    pub model: &'a str,
    pub user_text: &'a str,
    /// Number of the scene the user has open.
    pub open_scene: Option<usize>,
}

pub struct Turn {
    pub reply: String,
    pub update: Update,
    pub session_id: Option<String>,
}

/// What a reply wants done with the scenes.
#[derive(Debug, PartialEq)]
pub enum Update {
    Keep,
    /// The complete list of a first split.
    Scenes(Vec<NewScene>),
    Changes(Vec<Change>),
    /// The reply meant to change something but cannot be read.
    Invalid(Rejection),
}

pub struct ParsedReply {
    pub reply: String,
    pub update: Update,
}

impl ParsedReply {
    fn plain(text: &str) -> Self {
        Self {
            reply: text.trim().to_owned(),
            update: Update::Keep,
        }
    }

    fn invalid(detail: impl Into<String>) -> Self {
        Self {
            reply: String::new(),
            update: Update::Invalid(Rejection::Malformed(detail.into())),
        }
    }
}

const ENVELOPE_KEYS: [&str; 3] = ["reply", "scenes", "changes"];

/// True when text that is not valid JSON was evidently meant as an envelope that changes the scenes: it has a
/// "scenes" or "changes" key whose value is not null. Without one, showing it as it is loses nothing.
fn is_broken_envelope(text: &str) -> bool {
    let Some(start) = text.find('{') else {
        return false;
    };
    let tail = &text[start..];
    let carries = |key: &str| {
        tail.split(&format!("\"{key}\""))
            .skip(1)
            .filter_map(|after| after.trim_start().strip_prefix(':'))
            .any(|value| !value.trim_start().starts_with("null"))
    };
    let is_json_only = text.trim_start().starts_with(['{', '`']);
    (tail.contains("\"reply\"") || is_json_only) && (carries("scenes") || carries("changes"))
}

/// A list of the envelope; an absent or null one is empty.
fn list<T: DeserializeOwned>(
    envelope: &mut Map<String, Value>,
    key: &str,
) -> Result<Vec<T>, String> {
    let value = envelope.remove(key).unwrap_or(Value::Null);
    serde_json::from_value::<Option<Vec<T>>>(value)
        .map(Option::unwrap_or_default)
        .map_err(|e| format!("\"{key}\": {e}"))
}

/// Parses the model's JSON envelope. Plain-text replies (the model ignored the format) are kept as a reply with no
/// scene changes, an empty list changes nothing, and an envelope that carries changes but cannot be read is invalid
/// as a whole.
pub fn parse_envelope(text: &str) -> ParsedReply {
    let candidate = match (text.find('{'), text.rfind('}')) {
        (Some(start), Some(end)) if start < end => Some(&text[start..=end]),
        _ => None,
    };
    let mut envelope = match candidate.map(serde_json::from_str::<Value>) {
        Some(Ok(Value::Object(map))) if ENVELOPE_KEYS.iter().any(|key| map.contains_key(*key)) => {
            map
        }
        Some(Ok(_)) => return ParsedReply::plain(text),
        _ if is_broken_envelope(text) => return ParsedReply::invalid("it is not valid JSON"),
        _ => return ParsedReply::plain(text),
    };
    let Some(Value::String(reply)) = envelope.remove("reply") else {
        return ParsedReply::invalid("\"reply\" is missing or not a string");
    };
    let lists = list::<NewScene>(&mut envelope, "scenes")
        .and_then(|scenes| Ok((scenes, list::<Change>(&mut envelope, "changes")?)));
    let update = match lists {
        Err(detail) => Update::Invalid(Rejection::Malformed(detail)),
        Ok((scenes, changes)) => match (scenes.is_empty(), changes.is_empty()) {
            (true, true) => Update::Keep,
            (false, true) => Update::Scenes(scenes),
            (true, false) => Update::Changes(changes),
            (false, false) => Update::Invalid(Rejection::Malformed(
                "both \"scenes\" and \"changes\" were given".into(),
            )),
        },
    };
    ParsedReply { reply, update }
}

#[derive(Serialize)]
struct NumberedScene<'a> {
    number: usize,
    text: &'a str,
    image_prompt: &'a str,
}

/// The scenes as Claude sees them: (text, image prompt) pairs in order, numbered from 1.
pub fn numbered_scenes<'a>(
    scenes: impl IntoIterator<Item = (&'a str, &'a str)>,
) -> Result<String, AppError> {
    let numbered: Vec<NumberedScene<'_>> = (1..)
        .zip(scenes)
        .map(|(number, (text, image_prompt))| NumberedScene {
            number,
            text,
            image_prompt,
        })
        .collect();
    serde_json::to_string(&numbered)
        .map_err(|e| AppError::new(format!("cannot describe the scenes: {e}")))
}

/// Prefixes a user message with facts about what the user did outside the chat.
pub fn with_notes(notes: &[String], text: &str) -> String {
    if notes.is_empty() {
        return text.to_owned();
    }
    let lines: Vec<String> = notes.iter().map(|n| format!("- {n}")).collect();
    format!("<app_notes>\n{}\n</app_notes>\n{text}", lines.join("\n"))
}

fn state_block(
    story: &Story,
    scenes: &[Scene],
    settings: &StorySettings,
    profile: &Profile,
) -> Result<String, AppError> {
    let scenes_json = numbered_scenes(
        scenes
            .iter()
            .map(|s| (s.text.as_str(), s.image_prompt.as_str())),
    )?;
    // The source is the story's text only until there are scenes.
    let story_block = if scenes.is_empty() {
        format!(
            "<story title=\"{}\">\n{}\n</story>",
            story.title, story.text
        )
    } else {
        format!("<story title=\"{}\"/>", story.title)
    };
    Ok(format!(
        "<story_settings audience=\"{}\" target_minutes=\"{}\" profile=\"{}\"/>\n{story_block}\n<current_scenes>\n{}\n</current_scenes>",
        settings.age_group, settings.target_minutes, profile.label, scenes_json
    ))
}

fn transcript(history: &[Message]) -> String {
    history
        .iter()
        .map(|m| {
            format!(
                "{}: {}",
                if m.role == "user" {
                    "User"
                } else {
                    "Assistant"
                },
                m.content
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn open_scene_tag(open_scene: Option<usize>) -> String {
    open_scene.map_or_else(String::new, |number| {
        format!("<open_scene number=\"{number}\"/>\n")
    })
}

/// Prompt that continues a saved session: only what is new in this turn.
fn resumed_prompt(input: &TurnInput<'_>) -> String {
    format!("{}{}", open_scene_tag(input.open_scene), input.user_text)
}

/// Prompt for a brand-new Claude session: full state plus any earlier conversation.
fn fresh_session_prompt(input: &TurnInput<'_>) -> Result<String, AppError> {
    let mut prompt = state_block(input.story, input.scenes, input.settings, input.profile)?;
    if !input.history.is_empty() {
        prompt.push_str(&format!(
            "\n<conversation_so_far>\n{}\n</conversation_so_far>",
            transcript(input.history)
        ));
    }
    prompt.push_str(&format!(
        "\n{}<user_message>\n{}\n</user_message>",
        open_scene_tag(input.open_scene),
        input.user_text
    ));
    Ok(prompt)
}

/// Runs one chat turn. Continues the saved session when there is one; if that session no
/// longer exists, rebuilds the context from SQLite history in a new session.
/// `input.history` must not include the new user message. Blocking.
pub fn run_turn(input: &TurnInput<'_>) -> Result<Turn, AppError> {
    let system = system_prompt(input.profile);
    let fresh = |system: &str| {
        claude::run(
            input.cwd,
            input.model,
            system,
            &fresh_session_prompt(input)?,
            None,
        )
    };
    let reply = match input.session_id {
        Some(id) => match claude::run(
            input.cwd,
            input.model,
            &system,
            &resumed_prompt(input),
            Some(id),
        ) {
            Ok(reply) => reply,
            // Only a vanished session triggers the rebuild; other failures (network,
            // limits) are surfaced instead of silently paying for a full-context retry.
            Err(err) if claude::is_session_missing(&err) => fresh(&system)?,
            Err(err) => return Err(err),
        },
        None => fresh(&system)?,
    };
    let parsed = parse_envelope(&reply.text);
    Ok(Turn {
        reply: parsed.reply,
        update: parsed.update,
        session_id: reply.session_id,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn profile(body: &str) -> Profile {
        Profile {
            id: "p".into(),
            label: "Label".into(),
            builtin: true,
            body: body.into(),
        }
    }

    fn settings() -> StorySettings {
        StorySettings {
            target_minutes: 7,
            age_group: "up_to_5".into(),
            profile: "p".into(),
        }
    }

    #[test]
    fn system_prompt_contains_protocol_audience_rules_and_profile() {
        let prompt = system_prompt(&profile("PROFILE-BODY"));
        assert!(prompt.contains("\"scenes\"") && prompt.contains("\"changes\""));
        assert!(!prompt.contains("story_text") && !prompt.contains("proposal"));
        assert!(prompt.contains("BEFORE this reply") && prompt.contains("<open_scene"));
        assert!(prompt.contains("AUDIENCE AND LENGTH"));
        assert!(prompt.ends_with("PROFILE-BODY"));
    }

    fn update(text: &str) -> Update {
        parse_envelope(text).update
    }

    #[test]
    fn parses_reply_with_scenes() {
        let parsed =
            parse_envelope(r#"{"reply":"Готово","scenes":[{"text":"A","image_prompt":"b"}]}"#);
        assert_eq!(parsed.reply, "Готово");
        assert!(matches!(parsed.update, Update::Scenes(scenes) if scenes.len() == 1));
    }

    #[test]
    fn parses_every_operation() {
        let parsed = parse_envelope(
            r#"{"reply":"r","scenes":null,"changes":[
                {"op":"edit","scene":1,"text":"A"},
                {"op":"insert","after":0,"text":"t","image_prompt":"p"},
                {"op":"delete","scene":2},
                {"op":"move","scene":3,"after":0}]}"#,
        );
        assert_eq!(
            parsed.update,
            Update::Changes(vec![
                Change::Edit {
                    scene: 1,
                    text: Some("A".into()),
                    image_prompt: None
                },
                Change::Insert {
                    after: 0,
                    text: "t".into(),
                    image_prompt: "p".into()
                },
                Change::Delete { scene: 2 },
                Change::Move { scene: 3, after: 0 },
            ])
        );
    }

    #[test]
    fn nothing_to_change_keeps_the_scenes() {
        for text in [
            r#"{"reply":"Ок","scenes":null,"changes":null}"#,
            r#"{"reply":"Ок"}"#,
            r#"{"reply":"Ок","scenes":[],"changes":[]}"#,
            "```json\n{\"reply\":\"Ок\",\"changes\":null}\n```",
        ] {
            let parsed = parse_envelope(text);
            assert_eq!((parsed.reply.as_str(), parsed.update), ("Ок", Update::Keep));
        }
    }

    #[test]
    fn plain_text_becomes_reply_without_scene_changes() {
        for text in [
            "Просто текст",
            "Скобки {вот так} и всё",
            r#"Пример: {"a": 1}"#,
            "Поле \"reply\" {не JSON}",
            // Broken JSON that changes nothing.
            r#"{"reply":"Он сказал "да"","scenes":null,"changes":null}"#,
            r#"{"reply":"Ключ "changes" не нужен", "changes" : null}"#,
            r#"{"reply":"Он сказал "да""}"#,
            "```json\n{\"reply\":\"оборвано",
        ] {
            let parsed = parse_envelope(text);
            assert_eq!((parsed.reply.as_str(), parsed.update), (text, Update::Keep));
        }
    }

    #[test]
    fn an_unreadable_envelope_is_invalid_not_a_plain_reply() {
        for text in [
            r#"{"reply":"r","changes":[{"op":"swap","scene":1}]}"#,
            r#"{"reply":"r","changes":[{"scene":1}]}"#,
            r#"{"reply":"r","changes":[{"op":"delete"}]}"#,
            r#"{"reply":"r","changes":[{"op":"delete","scene":"1"}]}"#,
            r#"{"reply":"r","changes":[{"op":"edit","scene":1,"imagePrompt":"x"}]}"#,
            r#"{"reply":"r","changes":[{"op":"insert","after":1,"text":"t"}]}"#,
            r#"{"reply":"r","changes":{"op":"delete","scene":1}}"#,
            r#"{"reply":"r","scenes":[{"text":"only"}]}"#,
            r#"{"changes":[{"op":"delete","scene":1}]}"#,
            r#"{"reply":"r","changes":[{"op":"delete","scene":1},]}"#,
            r#"{"reply":"r","changes":[{"op":"delete","sce"#,
            r#"Вот: {"reply":"r","changes":[}"#,
            r#"{"reply":"Он сказал "да"","scenes":null,"changes":[{"op":"delete","scene":1}]}"#,
            r#"{"reply":"r","scenes": [{"text":"A""#,
            r#"{"reply":"r","scenes":[{"text":"A","image_prompt":"b"}],"changes":[{"op":"delete","scene":1}]}"#,
        ] {
            assert!(
                matches!(update(text), Update::Invalid(Rejection::Malformed(_))),
                "{text}"
            );
        }
    }

    #[test]
    fn a_story_text_key_from_an_old_habit_is_ignored() {
        let parsed = parse_envelope(
            r#"{"reply":"r","scenes":[{"text":"A","image_prompt":"b"}],"story_text":"New text"}"#,
        );
        assert_eq!(parsed.reply, "r");
        assert!(matches!(parsed.update, Update::Scenes(_)));
    }

    #[test]
    fn the_source_is_sent_only_while_there_are_no_scenes() {
        let story = Story {
            id: 1,
            title: "T".into(),
            text: "SOURCE".into(),
        };
        let scene = Scene {
            id: 1,
            position: 0,
            text: "LIVING".into(),
            image_prompt: "p".into(),
        };
        let (settings, profile) = (settings(), profile("x"));

        let before = state_block(&story, &[], &settings, &profile).unwrap();
        let after = state_block(&story, &[scene], &settings, &profile).unwrap();

        assert!(after.contains(r#"{"number":1,"text":"LIVING""#));
        assert!(before.contains("SOURCE"));
        assert!(after.contains("LIVING") && !after.contains("SOURCE"));
    }

    #[test]
    fn notes_are_prefixed_only_when_present() {
        assert_eq!(with_notes(&[], "hi"), "hi");
        let text = with_notes(&["did X".into()], "hi");
        assert!(
            text.starts_with("<app_notes>") && text.contains("- did X") && text.ends_with("hi")
        );
    }

    #[test]
    fn fresh_prompt_includes_settings_story_history_and_message() {
        let story = Story {
            id: 1,
            title: "T".into(),
            text: "body".into(),
        };
        let history = [Message {
            id: 1,
            role: "user".into(),
            content: "earlier".into(),
            scenes_changed: false,
            changes: None,
            rejected: false,
        }];
        let (settings, profile) = (settings(), profile("x"));
        let input = TurnInput {
            cwd: Path::new("."),
            story: &story,
            scenes: &[],
            settings: &settings,
            profile: &profile,
            history: &history,
            session_id: None,
            model: "m",
            user_text: "now",
            open_scene: None,
        };

        let prompt = fresh_session_prompt(&input).unwrap();
        assert!(!prompt.contains("open_scene"));
        assert_eq!(resumed_prompt(&input), "now");

        assert!(prompt.contains("audience=\"up_to_5\"") && prompt.contains("target_minutes=\"7\""));
        assert!(
            prompt.contains("body") && prompt.contains("User: earlier") && prompt.contains("now")
        );
    }

    #[test]
    fn the_open_scene_is_named_in_both_prompts() {
        let story = Story {
            id: 1,
            title: "T".into(),
            text: "body".into(),
        };
        let (settings, profile) = (settings(), profile("x"));
        let input = TurnInput {
            cwd: Path::new("."),
            story: &story,
            scenes: &[],
            settings: &settings,
            profile: &profile,
            history: &[],
            session_id: None,
            model: "m",
            user_text: "now",
            open_scene: Some(2),
        };

        let tag = "<open_scene number=\"2\"/>\n";
        assert_eq!(resumed_prompt(&input), format!("{tag}now"));
        assert!(
            fresh_session_prompt(&input)
                .unwrap()
                .contains(&format!("{tag}<user_message>\nnow"))
        );
    }
}
