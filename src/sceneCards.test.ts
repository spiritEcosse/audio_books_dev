import { describe, expect, it } from "vitest";
import type { MediaInfo, SceneAsset } from "./api";
import { NONE_OPEN, assetMark, cardProgress, groupProblems, isOpen, sceneReadiness, toggleCard } from "./sceneCards";

const asset = (extra: Partial<SceneAsset>): SceneAsset => ({
  position: 0,
  kind: "image",
  status: "ready",
  file_path: "/a.png",
  stale: false,
  model_id: "m",
  voice_id: null,
  credits: null,
  estimate_credits: null,
  in_progress: false,
  awaiting_result: false,
  error: null,
  upscaled: "/a-4k.png",
  ...extra,
});
const media = (assets: SceneAsset[]) => ({ assets }) as MediaInfo;

describe("scene cards", () => {
  it("starts closed and keeps one card open at a time", () => {
    expect(isOpen(NONE_OPEN, 1)).toBe(false);
    const second = toggleCard(toggleCard(NONE_OPEN, 1), 2);
    expect([isOpen(second, 1), isOpen(second, 2)]).toEqual([false, true]);
    expect(isOpen(toggleCard(second, 2), 2)).toBe(false);
  });

  it("closes cards one by one after everything was expanded", () => {
    const closed = toggleCard({ all: true, ids: new Set() }, 1);
    expect([isOpen(closed, 1), isOpen(closed, 2)]).toEqual([false, true]);
    expect(isOpen(toggleCard(closed, 1), 1)).toBe(true);
  });

  it("names the state of an asset", () => {
    expect(assetMark(undefined, false).tone).toBe("none");
    expect(assetMark(asset({ stale: true }), false).tone).toBe("stale");
    expect(assetMark(asset({ status: "requested", awaiting_result: true }), false).mark).toBe("оплачена");
    expect(assetMark(asset({}), true).tone).toBe("wait");
  });

  it("counts each existing file as half of the scene", () => {
    expect(cardProgress(media([asset({})]), 0, [])).toMatchObject({ percent: 50, running: false });
    const both = media([asset({}), asset({ kind: "audio" })]);
    expect(cardProgress(both, 0, [])).toMatchObject({ percent: 100, tone: "ready" });
    expect(cardProgress(both, 0, [{ key: "audio:0", label: "" }]).running).toBe(true);
  });

  it("blocks the video on missing files and only warns about the rest", () => {
    expect(sceneReadiness(media([]), 0)).toEqual({ problems: ["нет картинки", "нет озвучки"], blocked: true });
    const small = media([asset({ upscaled: null }), asset({ kind: "audio", stale: true })]);
    expect(sceneReadiness(small, 0)).toEqual({
      problems: ["озвучка устарела", "картинка не в 4K"],
      blocked: false,
    });
  });

  it("groups problems by scene number", () => {
    const scenes = [0, 1].map((position) => ({ id: position, position, text: "", image_prompt: "" }));
    expect(groupProblems(media([]), scenes)).toBe("нет картинки — 1, 2; нет озвучки — 1, 2");
  });
});
