import { describe, expect, it } from "vitest";
import type { SceneAsset } from "./api";
import { rowAction } from "./rowAction";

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
