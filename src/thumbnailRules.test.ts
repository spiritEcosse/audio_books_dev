import { describe, expect, it } from "vitest";
import type { GeneratedPicture, ThumbnailSettings } from "./api";
import { fitText, generatedAction, imagesKey, jpegUnderLimit, resolveSettings, sourcePath } from "./thumbnailRules";

const generated = (status: GeneratedPicture["status"]): GeneratedPicture => ({
  status,
  prompt: "",
  path: status === "ready" ? "/new.png" : null,
  error: null,
});
const state = {
  settings: null,
  scenes: [
    { scene_id: 7, number: 2, path: "/two.png" },
    { scene_id: 9, number: 3, path: "/three.png" },
  ],
  generated: generated("none"),
};
const saved: ThumbnailSettings = {
  source: "scene",
  scene_id: 9,
  text: "Mine",
  text_edited: true,
  style: "left",
};

describe("resolveSettings", () => {
  it("starts with the first picture, the title and the bottom bar", () => {
    expect(resolveSettings(null, state, "Fox")).toEqual({
      source: "scene",
      scene_id: 7,
      text: "Fox",
      text_edited: false,
      style: "bottom",
    });
  });
  it("keeps the text the user wrote, even an empty one", () => {
    expect(resolveSettings(saved, state, "Fox")).toEqual(saved);
    expect(resolveSettings({ ...saved, text: "" }, state, "Fox").text).toBe("");
  });
  it("follows the title until the text is edited", () => {
    expect(resolveSettings({ ...saved, text_edited: false }, state, "Fox").text).toBe("Fox");
  });
  it("replaces a scene that has no picture any more", () => {
    expect(resolveSettings({ ...saved, scene_id: 1 }, state, "").scene_id).toBe(7);
    expect(resolveSettings(saved, { ...state, scenes: [] }, "").scene_id).toBeNull();
  });
  it("starts from the saved settings", () => {
    expect(resolveSettings(null, { ...state, settings: saved }, "Fox")).toEqual(saved);
  });
  it("opens on a paid generation that is still to be collected, until the user chooses", () => {
    const paid = { ...state, settings: saved, generated: generated("generating") };
    expect(resolveSettings(null, paid, "").source).toBe("generated");
    expect(resolveSettings(saved, paid, "").source).toBe("scene");
    const earlier = { ...paid, generated: { ...paid.generated, path: "/old.png" } };
    expect(resolveSettings(null, earlier, "").source).toBe("scene");
  });
});

describe("sourcePath", () => {
  it("is the file of the chosen scene or of the finished new picture", () => {
    expect(sourcePath(saved, state)).toBe("/three.png");
    const own = { ...saved, source: "generated" as const };
    expect(sourcePath(own, state)).toBeNull();
    expect(sourcePath(own, { ...state, generated: generated("ready") })).toBe("/new.png");
  });
  it("keeps the previous new picture while another is generating and after it failed", () => {
    const own = { ...saved, source: "generated" as const };
    for (const status of ["generating", "failed"] as const) {
      const earlier = { ...generated(status), path: "/old.png" };
      expect(sourcePath(own, { ...state, generated: earlier })).toBe("/old.png");
    }
  });
});

describe("generatedAction", () => {
  it("never offers to pay again for an uncollected generation", () => {
    expect(generatedAction(generated("generating"), false)).toBe("collect");
    expect(generatedAction(generated("generating"), true)).toBe("running");
  });
  it("generates otherwise", () => {
    for (const status of ["none", "ready", "failed"] as const) {
      expect(generatedAction(generated(status), false)).toBe("generate");
    }
  });
});

describe("imagesKey", () => {
  it("changes with the model that draws", () => {
    expect(imagesKey({ assets: [], image_model: "a" })).not.toBe(imagesKey({ assets: [], image_model: "b" }));
  });
});

describe("fitText", () => {
  // Every letter is half a font size wide.
  const measure = (text: string, size: number) => (text.length * size) / 2;
  const box = { width: 200, height: 120, maxSize: 100, minSize: 20, lineHeight: 1 };

  it("keeps the largest size for a short text", () => {
    expect(fitText("fox", box, measure)).toEqual({ size: 100, lines: ["fox"] });
  });
  it("wraps and shrinks until the text fits", () => {
    expect(fitText("the little fox", box, measure)).toEqual({ size: 40, lines: ["the little", "fox"] });
  });
  it("shrinks instead of cutting a word", () => {
    expect(fitText("abcdefgh", box, measure)).toEqual({ size: 48, lines: ["abcdefgh"] });
  });
  it("cuts a word only at the smallest size", () => {
    const fitted = fitText("a".repeat(45), box, measure);
    expect(fitted.size).toBe(20);
    expect(fitted.lines.map((line) => line.length)).toEqual([20, 20, 5]);
  });
  it("has no lines for no text", () => {
    expect(fitText("  ", box, measure).lines).toEqual([]);
  });
});

describe("jpegUnderLimit", () => {
  const url = (bytes: number) => `data:image/jpeg;base64,${"A".repeat(Math.ceil(bytes / 3) * 4)}`;

  it("strips the data: prefix", () => {
    expect(jpegUnderLimit(() => url(3))).toBe("AAAA");
  });
  it("lowers the quality until the picture fits", () => {
    const tried: number[] = [];
    jpegUnderLimit((quality) => {
      tried.push(quality);
      return url(quality > 0.8 ? 3_000_000 : 1_000_000);
    });
    expect(tried).toEqual([0.92, 0.85, 0.75]);
  });
  it("fails when nothing fits", () => {
    expect(() => jpegUnderLimit(() => url(3_000_000))).toThrow("2 МБ");
  });
});
