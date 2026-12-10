import type { MediaInfo } from "./api";

export interface ShownVideo {
  readonly path: string;
  readonly badge: "ЧЕРНОВИК" | "4K";
}

/** What the video tab plays: a newer draft is not hidden by an older 4K video. */
export function shownVideo(media: MediaInfo): ShownVideo | null {
  if (media.draft !== null && (media.draft_newer || media.video === null)) {
    return { path: media.draft, badge: "ЧЕРНОВИК" };
  }
  return media.video === null ? null : { path: media.video, badge: "4K" };
}

/** How many times each file was exported since the app started. */
const builds = new Map<string, number>();

export function markRebuilt(path: string): void {
  builds.set(path, (builds.get(path) ?? 0) + 1);
}

/**
 * An export rewrites a file under the same name, and a player keeps what it loaded until its URL changes.
 * The asset protocol ignores the query.
 */
export function versionedUrl(path: string, url: string): string {
  const build = builds.get(path);
  return build === undefined ? url : `${url}?v=${build}`;
}
