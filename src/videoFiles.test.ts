import { describe, expect, it } from "vitest";
import type { MediaInfo } from "./api";
import { markRebuilt, shownVideo, versionedUrl } from "./videoFiles";

const media = (video: string | null, draft: string | null, draft_newer: boolean) =>
  ({ video, draft, draft_newer }) as MediaInfo;

describe("video files", () => {
  it("plays the draft when it is newer than the 4K video", () => {
    expect(shownVideo(media("/4k.mp4", "/d.mp4", true))).toEqual({ path: "/d.mp4", badge: "ЧЕРНОВИК" });
    expect(shownVideo(media("/4k.mp4", "/d.mp4", false))).toEqual({ path: "/4k.mp4", badge: "4K" });
    expect(shownVideo(media("/4k.mp4", null, false))).toEqual({ path: "/4k.mp4", badge: "4K" });
    expect(shownVideo(media(null, "/d.mp4", true))?.badge).toBe("ЧЕРНОВИК");
    expect(shownVideo(media(null, null, true))).toBeNull();
  });

  it("changes the URL of a rebuilt file only", () => {
    expect(versionedUrl("/a.mp4", "asset://a")).toBe("asset://a");
    markRebuilt("/a.mp4");
    expect(versionedUrl("/a.mp4", "asset://a")).toBe("asset://a?v=1");
    markRebuilt("/a.mp4");
    expect(versionedUrl("/a.mp4", "asset://a")).toBe("asset://a?v=2");
    expect(versionedUrl("/b.mp4", "asset://b")).toBe("asset://b");
  });
});
