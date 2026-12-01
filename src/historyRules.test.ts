import { describe, expect, test } from "vitest";
import type { Scene, SceneVersion } from "./api";
import { restoresHiddenPrompt, showsPrompt } from "./historyRules";

const scene: Scene = { id: 1, position: 0, text: "now", image_prompt: "new" };
const version = (text: string): SceneVersion => ({ id: 1, text, image_prompt: "old", created_at: "" });

describe("prompt of a history entry", () => {
  test("is always shown with the switch on", () => {
    expect(showsPrompt(version("before"), scene, true)).toBe(true);
    expect(showsPrompt(version("now"), scene, true)).toBe(true);
  });

  test("is shown with the switch off only when the text does not differ", () => {
    expect(showsPrompt(version("before"), scene, false)).toBe(false);
    expect(showsPrompt(version("now"), scene, false)).toBe(true);
  });
});

describe("note about a hidden prompt coming back", () => {
  test("appears with the switch off when the prompt differs and is not shown", () => {
    expect(restoresHiddenPrompt(version("before"), scene, false)).toBe(true);
  });

  test("is not needed when the prompt is the current one", () => {
    expect(restoresHiddenPrompt({ ...version("before"), image_prompt: "new" }, scene, false)).toBe(false);
  });

  test("is not needed when the entry shows its prompt", () => {
    expect(restoresHiddenPrompt(version("now"), scene, false)).toBe(false);
    expect(restoresHiddenPrompt(version("before"), scene, true)).toBe(false);
  });
});
