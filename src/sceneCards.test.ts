import { describe, expect, it } from "vitest";
import type { MediaInfo, SceneAsset } from "./api";
import {
  NONE_OPEN,
  NO_CARDS,
  assetMark,
  cardProgress,
  dismissCurrent,
  focusScene,
  groupProblems,
  isOpen,
  keptCards,
  openAdded,
  sceneReadiness,
  toggleAll,
  toggleCard,
  toggleScene,
} from "./sceneCards";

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

  it("blocks both videos on missing files", () => {
    const missing = ["нет картинки", "нет озвучки"];
    expect(sceneReadiness(media([]), 0)).toEqual({ draft: missing, final: missing });
  });

  it("lets a draft take outdated files and small pictures, but not the 4K video", () => {
    const rough = media([asset({ upscaled: null, stale: true }), asset({ kind: "audio", stale: true })]);
    expect(sceneReadiness(rough, 0)).toEqual({
      draft: [],
      final: ["озвучка устарела", "картинка устарела", "картинка не в 4K"],
    });
    const done = media([asset({}), asset({ kind: "audio", upscaled: null })]);
    expect(sceneReadiness(done, 0)).toEqual({ draft: [], final: [] });
  });

  it("groups problems by scene number", () => {
    const scenes = [0, 1].map((position) => ({ id: position, position, text: "", image_prompt: "" }));
    expect(groupProblems(media([]), scenes, "draft")).toBe("нет картинки — 1, 2; нет озвучки — 1, 2");
    const small = media([asset({ upscaled: null }), asset({ kind: "audio" })]);
    expect(groupProblems(small, scenes.slice(0, 1), "draft")).toBe("");
    expect(groupProblems(small, scenes.slice(0, 1), "final")).toBe("картинка не в 4K — 1");
  });
});

describe("open scene", () => {
  it("is the card opened last and goes when that card is closed", () => {
    const second = toggleScene(toggleScene(NO_CARDS, 1), 2);
    expect(second.current).toBe(2);
    expect(toggleScene(second, 2).current).toBeNull();
  });

  it("is dropped by expanding or collapsing everything", () => {
    const expanded = toggleAll(toggleScene(NO_CARDS, 1));
    expect(expanded.current).toBeNull();
    expect(toggleAll(toggleScene(toggleScene(expanded, 1), 1)).current).toBeNull();
  });

  it("with everything expanded follows only cards that are opened again", () => {
    const closed = toggleScene(toggleScene(toggleAll(NO_CARDS), 1), 2);
    expect(closed.current).toBeNull();
    const reopened = toggleScene(closed, 1);
    expect(reopened.current).toBe(1);
    // Closing another card leaves it.
    expect(toggleScene(reopened, 3).current).toBe(1);
  });

  it("stays away after being dismissed until a card is opened", () => {
    const dismissed = dismissCurrent(toggleScene(NO_CARDS, 1));
    expect(isOpen(dismissed.opened, 1)).toBe(true);
    expect(toggleScene(dismissed, 1).current).toBeNull();
    expect(toggleScene(dismissed, 2).current).toBe(2);
  });

  it("is set by opening a scene from outside or inserting one", () => {
    expect(focusScene(3).current).toBe(3);
    expect(openAdded(NO_CARDS, 4)).toEqual(focusScene(4));
    const expanded = toggleAll(NO_CARDS);
    expect(openAdded(expanded, 4)).toEqual({ opened: expanded.opened, current: 4 });
  });

  it("is dropped with a deleted scene", () => {
    const cards = focusScene(1);
    expect(keptCards(cards, [{ id: 1, position: 0, text: "", image_prompt: "" }])).toBe(cards);
    expect(keptCards(cards, []).current).toBeNull();
  });
});
