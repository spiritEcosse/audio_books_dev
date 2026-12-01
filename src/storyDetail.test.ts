import { describe, expect, it } from "vitest";
import type { Message, StoryDetail } from "./api";
import { detailToShow, unsavedText, withStoryEntry } from "./storyDetail";

const detail = (id: number): StoryDetail => ({
  story: { id, title: "t", text: "x" },
  scenes: [],
  messages: [],
  settings: { target_minutes: 5, age_group: "adult", profile: "novel" },
  stats: { words: 1, characters: 1, estimated_minutes: 1, from_scenes: false },
});

const message = (id: number, role: Message["role"]): Message => ({
  id,
  role,
  content: "привет",
  scenes_changed: false,
  changes: null,
  rejected: false,
});

describe("detailToShow", () => {
  it("shows the answer for the selected story, also while it is still loading", () => {
    const incoming = detail(1);
    expect(detailToShow(detail(1), incoming, 1)).toBe(incoming);
    expect(detailToShow(null, incoming, 1)).toBe(incoming);
  });

  it("keeps what is shown when the answer is for another story", () => {
    const current = detail(2);
    expect(detailToShow(current, detail(1), 2)).toBe(current);
    expect(detailToShow(null, detail(1), 2)).toBeNull();
    expect(detailToShow(null, detail(1), null)).toBeNull();
  });
});

describe("unsavedText", () => {
  const pending = { text: "привет", afterId: 2 };

  it("shows the text until a reload brings the saved message", () => {
    expect(unsavedText(pending, [message(1, "user"), message(2, "assistant")])).toBe("привет");
    expect(unsavedText(pending, [message(2, "assistant"), message(3, "user")])).toBeNull();
  });

  it("shows nothing when nothing is pending", () => {
    expect(unsavedText(undefined, [])).toBeNull();
  });
});

describe("withStoryEntry", () => {
  it("sets and removes one story's value without touching the others", () => {
    const errors = withStoryEntry(new Map([[1, "a"]]), 2, "b");
    expect([...errors]).toEqual([[1, "a"], [2, "b"]]);
    expect([...withStoryEntry(errors, 2, null)]).toEqual([[1, "a"]]);
    expect(errors.size).toBe(2);
  });
});
