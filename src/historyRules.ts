import type { Scene, SceneVersion } from "./api";

/** SQLite's `YYYY-MM-DD HH:MM:SS` in UTC, shown as local date and time. */
export function formatTime(sqliteUtc: string): string {
  return new Date(`${sqliteUtc.replace(" ", "T")}Z`).toLocaleString();
}

/**
 * With the "Сцены" switch off, a prompt is shown only when the text is the current one: the entry would
 * otherwise look the same as the scene itself.
 */
export function showsPrompt(version: SceneVersion, scene: Scene, withMedia: boolean): boolean {
  return withMedia || version.text === scene.text;
}

/** Restoring brings back the prompt too: true when that changes a prompt the entry does not show. */
export function restoresHiddenPrompt(version: SceneVersion, scene: Scene, withMedia: boolean): boolean {
  return !showsPrompt(version, scene, withMedia) && version.image_prompt !== scene.image_prompt;
}
