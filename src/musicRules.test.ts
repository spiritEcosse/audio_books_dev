import { describe, expect, it } from "vitest";
import { audibleTrack, formatLength, MAX_TRACK_BYTES, trackSizeError } from "./musicRules";

describe("formatLength", () => {
  it("writes minutes and two-digit seconds", () => {
    expect(formatLength(5)).toBe("0:05");
    expect(formatLength(185.2)).toBe("3:05");
    expect(formatLength(3600)).toBe("60:00");
  });

  it("carries rounded seconds into the minutes", () => {
    expect(formatLength(59.7)).toBe("1:00");
  });

  it("shows a dash for an unknown length", () => {
    expect(formatLength(null)).toBe("—");
  });
});

describe("trackSizeError", () => {
  it("accepts a file up to the limit", () => {
    expect(trackSizeError(1)).toBeNull();
    expect(trackSizeError(MAX_TRACK_BYTES)).toBeNull();
  });

  it("refuses an empty or too large file", () => {
    expect(trackSizeError(0)).toBe("Файл пустой.");
    expect(trackSizeError(MAX_TRACK_BYTES + 1)).toBe("Файл больше 50 МБ.");
  });
});

describe("audibleTrack", () => {
  const tracks = [{ id: "a", name: "a.mp3", path: "/a.mp3", seconds: 1 }];

  it("plays the chosen track while the dialog is open", () => {
    expect(audibleTrack(tracks, "a", true)).toBe(tracks[0]);
  });

  it("is silent when the dialog is closed, nothing is chosen or the track is gone", () => {
    expect(audibleTrack(tracks, "a", false)).toBeUndefined();
    expect(audibleTrack(tracks, null, true)).toBeUndefined();
    expect(audibleTrack(tracks, "b", true)).toBeUndefined();
  });
});
