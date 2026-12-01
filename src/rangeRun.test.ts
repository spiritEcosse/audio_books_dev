import { describe, expect, test } from "vitest";
import type { MediaInfo, Scene, SceneAsset } from "./api";
import { RANGE_KEY, allCost, keepsPlan, rangeBounds, rangeCost } from "./rangeRun";

const scenes: Scene[] = [0, 1, 2].map((position) => ({
  id: position + 1,
  position,
  text: "abc",
  image_prompt: "p",
}));

const media = (assets: readonly Partial<SceneAsset>[]): MediaInfo =>
  ({
    assets,
    image_model: "m",
    image_models: [{ id: "m", credits: 10 }],
    speech_credits_per_char: 1,
  }) as unknown as MediaInfo;

describe("range runs", () => {
  test("covers from the scene to the end, or from the start to the scene", () => {
    expect(rangeBounds(scenes, "from", 1)).toEqual({ from: 1, to: 2 });
    expect(rangeBounds(scenes, "till", 1)).toEqual({ from: 0, to: 1 });
  });

  test("skips ready and in-progress assets", () => {
    const assets = [
      { position: 0, kind: "image", status: "ready", stale: false },
      { position: 1, kind: "image", status: "requested", in_progress: true },
    ] as const;

    expect(rangeCost(media(assets), scenes, "image", 0, 2)).toEqual({ count: 1, credits: 10, exact: false });
  });

  test("does not price a scene with nothing to generate from", () => {
    const empty = [{ id: 9, position: 0, text: " ", image_prompt: "" }];

    expect(allCost(media([]), empty, 0, 0).count).toBe(0);
  });
});

describe("a priced run waiting for the go-ahead", () => {
  const op = (key: string) => ({ key, label: "" });

  test("stays while there is something to run or while it is being queued", () => {
    expect(keepsPlan(2, [])).toBe(true);
    expect(keepsPlan(0, [op(RANGE_KEY)])).toBe(true);
  });

  test("is dropped when nothing is left to run", () => {
    expect(keepsPlan(0, [])).toBe(false);
    expect(keepsPlan(0, [op("panel:refresh")])).toBe(false);
  });

  test("is dropped when a single row is worked on", () => {
    expect(keepsPlan(2, [op("audio:1")])).toBe(false);
  });
});
