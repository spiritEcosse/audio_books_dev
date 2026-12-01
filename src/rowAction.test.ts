import { describe, expect, it } from "vitest";
import type { SceneAsset } from "./api";
import { abandonOffer, generateOffer, rowAction } from "./rowAction";

const asset = (over: Partial<SceneAsset>): SceneAsset => ({
  position: 0,
  kind: "image",
  status: "ready",
  file_path: null,
  model_id: "m",
  credits: null,
  error: null,
  voice_id: null,
  estimate_credits: null,
  in_progress: false,
  awaiting_result: false,
  stale: false,
  upscaled: null,
  ...over,
});

describe("rowAction", () => {
  it("requests and generates an asset that does not exist yet", () => {
    expect(rowAction(undefined, 10)).toEqual({
      kind: "generate",
      again: false,
      requestFirst: true,
      credits: 10,
      exact: false,
    });
  });

  it("keeps a queued request that has an exact price", () => {
    const queued = asset({ status: "requested", estimate_credits: 7 });
    expect(rowAction(queued, 10)).toMatchObject({ requestFirst: false, credits: 7, exact: true });
  });

  it("requests again when the queued request is unpriced or outdated", () => {
    const unpriced = asset({ status: "requested" });
    const outdated = asset({ status: "requested", estimate_credits: 7, stale: true });
    for (const queued of [unpriced, outdated]) {
      expect(rowAction(queued, 10)).toMatchObject({ requestFirst: true, credits: 10, exact: false });
    }
  });

  it("offers to generate again when a file exists", () => {
    expect(rowAction(asset({ file_path: "/a.png" }), 10)).toMatchObject({ again: true, requestFirst: true });
  });

  it("collects a paid result instead of paying again", () => {
    const paid = asset({ status: "requested", in_progress: true, awaiting_result: true });
    expect(rowAction(paid, 10)).toEqual({ kind: "collect" });
  });

  it("does nothing while a generation is running", () => {
    expect(rowAction(asset({ status: "requested", in_progress: true }), 10)).toEqual({ kind: "running" });
  });
});

describe("confirmation offers", () => {
  const fresh = rowAction(undefined, 10);
  const paid = rowAction(asset({ status: "requested", awaiting_result: true }), 10);
  const basis = { source: "a fox", choice: "m" };

  it("changes with the shown price and its exactness", () => {
    const offer = generateOffer(fresh, false, basis);
    expect(offer).not.toBeNull();
    expect(generateOffer(rowAction(undefined, 12), false, basis)).not.toBe(offer);
    const priced = rowAction(asset({ status: "requested", estimate_credits: 10 }), 10);
    expect(generateOffer(priced, false, basis)).not.toBe(offer);
  });

  it("changes with the source and with the model or voice at the same price", () => {
    const offer = generateOffer(fresh, false, basis);
    expect(generateOffer(fresh, false, { ...basis, source: "a cat" })).not.toBe(offer);
    expect(generateOffer(fresh, false, { ...basis, choice: "other" })).not.toBe(offer);
  });

  it("offers no generation on a locked or empty row, or when the button does something else", () => {
    expect(generateOffer(fresh, true, basis)).toBeNull();
    expect(generateOffer(fresh, false, { ...basis, source: "  " })).toBeNull();
    expect(generateOffer(paid, false, basis)).toBeNull();
  });

  it("offers abandoning only a paid result on an unlocked row", () => {
    expect(abandonOffer(paid, false)).not.toBeNull();
    expect(abandonOffer(paid, true)).toBeNull();
    expect(abandonOffer(fresh, false)).toBeNull();
  });
});
