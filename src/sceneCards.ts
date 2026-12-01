import type { AssetKind, MediaInfo, Scene, SceneAsset } from "./api";
import { findAsset, type MediaBusy } from "./mediaCost";

export const withoutAudioTags = (text: string) => text.replace(/\s*\[[^\]]*\]\s*/g, " ").trim();

/** Which scene cards are open. With `all`, `ids` lists the cards closed again; otherwise the open one. */
export interface Opened {
  readonly all: boolean;
  readonly ids: ReadonlySet<number>;
}

export const NONE_OPEN: Opened = { all: false, ids: new Set() };

export function isOpen(opened: Opened, id: number): boolean {
  return opened.all !== opened.ids.has(id);
}

/** One card at a time, unless everything was expanded: then each closes and opens by itself. */
export function toggleCard(opened: Opened, id: number): Opened {
  if (!opened.all) return { all: false, ids: opened.ids.has(id) ? new Set() : new Set([id]) };
  const ids = new Set(opened.ids);
  if (!ids.delete(id)) ids.add(id);
  return { all: true, ids };
}

export type Tone = "ready" | "stale" | "wait" | "failed" | "none";

export interface AssetMark {
  readonly tone: Tone;
  readonly mark: string;
}

export function assetMark(asset: SceneAsset | undefined, running: boolean): AssetMark {
  if (running || asset?.in_progress) return { tone: "wait", mark: "идёт…" };
  if (!asset) return { tone: "none", mark: "—" };
  if (asset.status === "failed") return { tone: "failed", mark: "ошибка" };
  if (asset.status === "requested") {
    return { tone: "wait", mark: asset.awaiting_result ? "оплачена" : "в очереди" };
  }
  return asset.stale ? { tone: "stale", mark: "устарела" } : { tone: "ready", mark: "✓" };
}

export interface CardProgress {
  /** How much of the scene's media exists: a file of each kind is half. */
  readonly percent: 0 | 50 | 100;
  readonly tone: Tone;
  readonly running: boolean;
}

const KINDS: readonly AssetKind[] = ["image", "audio"];

export function cardProgress(media: MediaInfo, position: number, busy: readonly MediaBusy[]): CardProgress {
  const assets = KINDS.map((kind) => findAsset(media, position, kind));
  const running =
    assets.some((asset) => asset?.in_progress) ||
    busy.some((op) => KINDS.some((kind) => op.key === `${kind}:${position}`));
  const have = assets.filter((asset) => asset?.file_path).length;
  const percent = have === 2 ? 100 : have === 1 ? 50 : 0;
  const tone = running
    ? "wait"
    : assets.some((asset) => asset?.status === "failed")
      ? "failed"
      : assets.some((asset) => asset?.stale)
        ? "stale"
        : percent === 100
          ? "ready"
          : "none";
  return { percent, tone, running };
}

export interface SceneReadiness {
  /** Empty when nothing stands in the way and nothing is worth a warning. */
  readonly problems: readonly string[];
  /** The video cannot be made while a scene is blocked. */
  readonly blocked: boolean;
}

/** What the 4K video needs from a scene. Outdated files and small images only warn: the export accepts them. */
export function sceneReadiness(media: MediaInfo, position: number): SceneReadiness {
  const image = findAsset(media, position, "image");
  const audio = findAsset(media, position, "audio");
  const missing = [
    image?.status === "ready" ? null : "нет картинки",
    audio?.status === "ready" ? null : "нет озвучки",
  ].filter((problem) => problem !== null);
  const warnings = [
    image?.status === "ready" && image.stale ? "картинка устарела" : null,
    audio?.status === "ready" && audio.stale ? "озвучка устарела" : null,
    image?.status === "ready" && image.upscaled === null ? "картинка не в 4K" : null,
  ].filter((problem) => problem !== null);
  return { problems: [...missing, ...warnings], blocked: missing.length > 0 };
}

/** "нет картинки — 2, 3; озвучка устарела — 4" with scene numbers counted from one. */
export function groupProblems(media: MediaInfo, scenes: readonly Scene[]): string {
  const groups = new Map<string, number[]>();
  for (const scene of scenes) {
    for (const problem of sceneReadiness(media, scene.position).problems) {
      groups.set(problem, [...(groups.get(problem) ?? []), scene.position + 1]);
    }
  }
  return [...groups].map(([problem, numbers]) => `${problem} — ${numbers.join(", ")}`).join("; ");
}
