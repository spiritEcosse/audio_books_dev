use serde::Serialize;

use crate::db::{Scene, Story, StorySettings};
use crate::profiles::BEDTIME_PROFILE;

#[derive(Debug, Serialize, PartialEq)]
pub struct StoryStats {
    pub words: usize,
    pub characters: usize,
    pub estimated_minutes: f64,
    /// True when measured on the scenes, false when there are none and the story text is used.
    pub from_scenes: bool,
}

/// Measured on the sleep voices with the bedtime delivery tags; the bedtime guide states the same number.
const BEDTIME_WORDS_PER_MINUTE: f64 = 130.0;

/// Slower narration for younger listeners.
pub fn words_per_minute(age_group: &str) -> f64 {
    match age_group {
        "up_to_5" => 100.0,
        "up_to_10" => 120.0,
        "up_to_15" => 140.0,
        _ => 150.0,
    }
}

/// Removes narration audio tags like `[softly]` or `[long pause]`: they steer the voice and are never spoken.
pub fn strip_audio_tags(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut in_tag = false;
    for c in text.chars() {
        match c {
            '[' => in_tag = true,
            ']' if in_tag => in_tag = false,
            _ if !in_tag => out.push(c),
            _ => {}
        }
    }
    out
}

fn round_tenth(value: f64) -> f64 {
    (value * 10.0).round() / 10.0
}

pub fn estimate(story: &Story, scenes: &[Scene], settings: &StorySettings) -> StoryStats {
    let from_scenes = !scenes.is_empty();
    let text = if from_scenes {
        scenes
            .iter()
            .map(|s| s.text.as_str())
            .collect::<Vec<_>>()
            .join(" ")
    } else {
        story.text.clone()
    };
    let text = strip_audio_tags(&text);
    let words = text.split_whitespace().count();
    let pace = if settings.profile == BEDTIME_PROFILE {
        BEDTIME_WORDS_PER_MINUTE
    } else {
        words_per_minute(&settings.age_group)
    };
    let minutes = words as f64 / pace;
    StoryStats {
        words,
        characters: text.chars().filter(|c| !c.is_whitespace()).count(),
        estimated_minutes: round_tenth(minutes),
        from_scenes,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn story(text: &str) -> Story {
        Story {
            id: 1,
            title: "t".into(),
            text: text.into(),
        }
    }

    fn settings(age: &str) -> StorySettings {
        StorySettings {
            target_minutes: 10,
            age_group: age.into(),
            profile: "fairy_tale".into(),
        }
    }

    fn scene(text: &str) -> Scene {
        Scene {
            id: 1,
            position: 0,
            text: text.into(),
            image_prompt: "p".into(),
        }
    }

    #[test]
    fn measures_story_text_when_there_are_no_scenes() {
        let stats = estimate(&story(&"слово ".repeat(120)), &[], &settings("up_to_10"));
        assert_eq!(
            (stats.words, stats.estimated_minutes, stats.from_scenes),
            (120, 1.0, false)
        );
    }

    #[test]
    fn prefers_scenes_over_story_text() {
        let stats = estimate(
            &story("a b c d e f"),
            &[scene("one two")],
            &settings("up_to_10"),
        );
        assert_eq!((stats.words, stats.from_scenes), (2, true));
    }

    #[test]
    fn younger_audiences_narrate_slower() {
        let text = "слово ".repeat(100);
        let young = estimate(&story(&text), &[], &settings("up_to_5")).estimated_minutes;
        let adult = estimate(&story(&text), &[], &settings("adult")).estimated_minutes;
        assert!(young > adult);
    }

    #[test]
    fn bedtime_narration_is_counted_at_the_measured_pace_for_any_audience() {
        let text = "слово ".repeat(1300);
        for age in ["up_to_5", "adult"] {
            let bedtime = StorySettings {
                profile: "bedtime".into(),
                ..settings(age)
            };
            assert_eq!(
                estimate(&story(&text), &[], &bedtime).estimated_minutes,
                10.0
            );
        }
    }

    #[test]
    fn audio_tags_are_not_counted_as_words() {
        let stats = estimate(
            &story(""),
            &[scene("[softly] one [long pause] two")],
            &settings("adult"),
        );
        assert_eq!(stats.words, 2);
    }

    #[test]
    fn unclosed_bracket_keeps_text_before_it() {
        assert_eq!(strip_audio_tags("a [b"), "a ");
        assert_eq!(strip_audio_tags("a ] b"), "a ] b");
    }

    #[test]
    fn counts_characters_without_whitespace() {
        let stats = estimate(&story("ab cd"), &[], &settings("adult"));
        assert_eq!(stats.characters, 4);
    }
}
