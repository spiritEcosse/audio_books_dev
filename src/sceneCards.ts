import type { AssetKind, ExportQuality, MediaInfo, Scene, SceneAsset } from "./api";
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

/** The cards of the story on screen. */
export interface Cards {
  readonly opened: Opened;
  /** The open scene sent with a chat message: the card opened most recently, null when there is none. */
  readonly current: number | null;
}

export const NO_CARDS: Cards = { opened: NONE_OPEN, current: null };

/** A click on a card's header. */
export function toggleScene(cards: Cards, id: number): Cards {
  const opened = toggleCard(cards.opened, id);
  if (isOpen(opened, id)) return { opened, current: id };
  return { opened, current: cards.current === id ? null : cards.current };
}

/** «Развернуть всё» and «Свернуть всё». */
export function toggleAll(cards: Cards): Cards {
  return { opened: { all: !cards.opened.all, ids: new Set() }, current: null };
}

/** Opens one scene alone, as asked from outside the list. */
export function focusScene(id: number): Cards {
  return { opened: { all: false, ids: new Set([id]) }, current: id };
}

/** A scene inserted by hand. With everything expanded its card is open already. */
export function openAdded(cards: Cards, id: number): Cards {
  return cards.opened.all ? { opened: cards.opened, current: id } : focusScene(id);
}

export function dismissCurrent(cards: Cards): Cards {
  return { opened: cards.opened, current: null };
}

/** Drops the open scene once it is deleted. The same object when nothing changes. */
export function keptCards(cards: Cards, scenes: readonly Scene[]): Cards {
  if (cards.current === null || scenes.some((scene) => scene.id === cards.current)) return cards;
  return dismissCurrent(cards);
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

/** What stands between a scene and each of the two videos. The video cannot be made while its list has entries. */
export interface SceneReadiness {
  /** A picture of any size and narration; outdated ones will do. */
  readonly draft: readonly string[];
  /** Everything the draft needs, up to date, and the picture in 4K. */
  readonly final: readonly string[];
}

export function sceneReadiness(media: MediaInfo, position: number): SceneReadiness {
  const image = findAsset(media, position, "image");
  const audio = findAsset(media, position, "audio");
  const draft = [
    image?.status === "ready" ? null : "нет картинки",
    audio?.status === "ready" ? null : "нет озвучки",
  ].filter((problem) => problem !== null);
  const final = [
    audio?.status === "ready" && audio.stale ? "озвучка устарела" : null,
    image?.status === "ready" && image.stale ? "картинка устарела" : null,
    image?.status === "ready" && image.upscaled === null ? "картинка не в 4K" : null,
  ].filter((problem) => problem !== null);
  return { draft, final: [...draft, ...final] };
}

/** "нет картинки — 2, 3; озвучка устарела — 4" with scene numbers counted from one. */
export function groupProblems(media: MediaInfo, scenes: readonly Scene[], quality: ExportQuality): string {
  const groups = new Map<string, number[]>();
  for (const scene of scenes) {
    for (const problem of sceneReadiness(media, scene.position)[quality]) {
      groups.set(problem, [...(groups.get(problem) ?? []), scene.position + 1]);
    }
  }
  return [...groups].map(([problem, numbers]) => `${problem} — ${numbers.join(", ")}`).join("; ");
}
