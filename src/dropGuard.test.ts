import { describe, expect, test } from "vitest";
import { SCENE_DRAG_TYPE, blocksDrop } from "./dropGuard";

describe("drop guard", () => {
  test("lets files into file fields only", () => {
    expect(blocksDrop(["Files"], "file-field")).toBe(false);
    expect(blocksDrop(["Files"], "text-field")).toBe(true);
    expect(blocksDrop(["Files"], "other")).toBe(true);
  });

  test("lets links and text into text fields only", () => {
    expect(blocksDrop(["text/uri-list", "text/plain"], "other")).toBe(true);
    expect(blocksDrop(["text/plain"], "file-field")).toBe(true);
    expect(blocksDrop(["text/plain"], "text-field")).toBe(false);
  });

  test("leaves a dragged scene card alone", () => {
    expect(blocksDrop([SCENE_DRAG_TYPE], "other")).toBe(false);
  });
});
