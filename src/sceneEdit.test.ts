import { describe, expect, test } from "vitest";
import type { MediaInfo, Scene } from "./api";
import {
  arrowIndex,
  draftOutdated,
  draftToSave,
  dropIndex,
  followScenes,
  orphanedDrafts,
  rebindDrafts,
  remapMedia,
  sceneListKey,
  sceneLockReason,
  startDraft,
  withDraft,
} from "./sceneEdit";

const list = (...items: readonly [id: number, text: string][]): Scene[] =>
  items.map(([id, text], position) => ({ id, position, text, image_prompt: "p" }));

const media = (...positions: readonly number[]): MediaInfo =>
  ({
    assets: positions.map((position) => ({ position, file_path: `/${position}.png` })),
    references: [],
    character_off: [],
  }) as unknown as MediaInfo;

const files = (info: MediaInfo) => info.assets.map((asset) => [asset.position, asset.file_path]);

describe("moving a card", () => {
  test("turns a drop beside a card into the final index", () => {
    expect(dropIndex(0, 2, true)).toBe(2);
    expect(dropIndex(0, 2, false)).toBe(1);
    expect(dropIndex(2, 0, false)).toBe(0);
    expect(dropIndex(1, 1, true)).toBe(1);
    expect(dropIndex(1, 0, true)).toBe(1);
  });

  test("moves by arrow keys inside the list only", () => {
    expect(arrowIndex("ArrowUp", 1, 3)).toBe(0);
    expect(arrowIndex("ArrowDown", 1, 3)).toBe(2);
    expect(arrowIndex("ArrowUp", 0, 3)).toBeNull();
    expect(arrowIndex("ArrowDown", 2, 3)).toBeNull();
    expect(arrowIndex("Enter", 1, 3)).toBeNull();
  });
});

describe("scene list changes", () => {
  test("notices order, ids and content", () => {
    const key = sceneListKey(list([1, "a"], [2, "b"]));
    expect(sceneListKey(list([1, "a"], [2, "b"]))).toBe(key);
    expect(sceneListKey(list([2, "b"], [1, "a"]))).not.toBe(key);
    expect(sceneListKey(list([1, "a"], [3, "b"]))).not.toBe(key);
    expect(sceneListKey(list([1, "a"], [2, "c"]))).not.toBe(key);
  });

  test("carries media along with a moved scene", () => {
    const before = list([1, "a"], [2, "b"]);
    const after = list([2, "b"], [1, "a"]);
    expect(files(remapMedia(media(0), before, after))).toEqual([[1, "/0.png"]]);
  });

  test("leaves out media of a deleted scene instead of showing it on the next one", () => {
    const before = list([1, "a"], [2, "b"]);
    expect(files(remapMedia(media(0, 1), before, list([2, "b"])))).toEqual([[0, "/1.png"]]);
  });

  test("finds media again when restored scenes get new ids", () => {
    const before = list([1, "a"], [2, "b"]);
    const after = list([7, "b"], [8, "a"]);
    expect(files(remapMedia(media(0), before, after))).toEqual([[1, "/0.png"]]);
  });
});

describe("drafts", () => {
  const before = list([1, "a"], [2, "b"]);
  const drafts = new Map([[2, { ...startDraft(before[1]!), text: "typed" }]]);

  test("keeps the draft of a deleted scene aside and returns it with the undo", () => {
    const deleted = list([1, "a"]);
    const kept = rebindDrafts(drafts, before, deleted);
    expect(orphanedDrafts(kept, deleted).map(([, draft]) => draft.text)).toEqual(["typed"]);

    const restored = list([8, "a"], [9, "b"]);
    const back = rebindDrafts(kept, deleted, restored);
    expect(back.get(9)?.text).toBe("typed");
    expect(back.has(2)).toBe(false);
  });

  test("moves to the rewritten scene in the same place, still knowing what was edited", () => {
    const next = rebindDrafts(drafts, before, list([8, "a"], [9, "rewritten"]));
    expect(next.get(9)).toMatchObject({ text: "typed", base: { text: "b" }, seen: { text: "rewritten" } });
  });

  test("is shown apart when no scene took the place of its own", () => {
    const after = list([8, "x"]);
    expect(orphanedDrafts(rebindDrafts(drafts, before, after), after)).toHaveLength(1);
  });

  test("does not move to an unchanged neighbour that shifted into the place", () => {
    const three = list([1, "a"], [2, "b"], [3, "c"]);
    const after = list([8, "a"], [9, "c"]);
    expect([...rebindDrafts(drafts, three, after).keys()]).toEqual([2]);
  });

  test("leaves an untouched draft behind instead of offering to overwrite a rewrite", () => {
    const untouched = new Map([[2, startDraft(before[1]!)]]);
    const after = list([8, "a"], [9, "rewritten"]);
    const next = rebindDrafts(untouched, before, after);
    expect([...next.keys()]).toEqual([2]);
    expect(orphanedDrafts(next, after)).toEqual([]);
  });

  test("does not hand a blank draft kept aside to a newly inserted scene", () => {
    const two = [
      { id: 1, position: 0, text: "a", image_prompt: "p" },
      { id: 2, position: 1, text: "", image_prompt: "" },
    ];
    const own = new Map([[2, { ...startDraft(two[1]!), text: "typed" }]]);
    const deleted = [two[0]!];
    const kept = rebindDrafts(own, two, deleted);
    const inserted = [two[0]!, { id: 3, position: 1, text: "", image_prompt: "" }];
    expect([...rebindDrafts(kept, deleted, inserted).keys()]).toEqual([2]);
  });

  test("are kept per story and follow its scenes after a switch away and back", () => {
    let store = withDraft(new Map(), 5, before, 2, drafts.get(2)!);
    expect(followScenes(store, 6, list([4, "z"]))).toBe(store);
    store = followScenes(store, 5, list([8, "a"], [9, "b"]));
    expect(store.get(5)?.drafts.get(9)?.text).toBe("typed");
    expect(withDraft(store, 5, before, 9, null).has(5)).toBe(false);
  });
});

describe("saving with the image prompt hidden", () => {
  const scene: Scene = { id: 1, position: 0, text: "a", image_prompt: "p" };
  const typed = { ...startDraft(scene), text: "typed" };
  const rewritten = { ...scene, image_prompt: "newer" };

  test("keeps the scene's current prompt when it was not typed in", () => {
    expect(draftToSave(typed, rewritten, false)).toEqual({ text: "typed", image_prompt: "newer" });
    expect(draftOutdated(typed, rewritten, false)).toBe(false);
  });

  test("saves what the shown field holds", () => {
    expect(draftToSave(typed, rewritten, true)).toEqual({ text: "typed", image_prompt: "p" });
    expect(draftOutdated(typed, rewritten, true)).toBe(true);
  });

  test("keeps a prompt typed in before the field was hidden", () => {
    const both = { ...typed, imagePrompt: "mine" };
    expect(draftToSave(both, rewritten, false)).toEqual({ text: "typed", image_prompt: "mine" });
    expect(draftOutdated(both, rewritten, false)).toBe(true);
  });

  test("still warns about a rewritten text", () => {
    expect(draftOutdated(typed, { ...scene, text: "b" }, false)).toBe(true);
  });
});

describe("scene list lock", () => {
  const idle = { chatRunning: false, editRunning: false, mediaOpRunning: false };
  const generating = (awaiting: boolean) =>
    ({ assets: [{ in_progress: true, awaiting_result: awaiting }] }) as unknown as MediaInfo;

  test("holds while a generation runs outside the app, not while a result only waits", () => {
    expect(sceneLockReason({ ...idle, media: generating(false) })).toContain("генерация");
    expect(sceneLockReason({ ...idle, media: generating(true) })).toBeNull();
    expect(sceneLockReason({ ...idle, media: null })).toBeNull();
  });
});
