import type { GeneratedPicture, MediaInfo, ThumbnailSettings, ThumbnailState } from "./api";

export const THUMBNAIL_WIDTH = 1280;
export const THUMBNAIL_HEIGHT = 720;
const MAX_BYTES = 2 * 1024 * 1024;
const JPEG_QUALITIES = [0.92, 0.85, 0.75, 0.65, 0.5, 0.35, 0.2] as const;
const SIZE_STEP = 4;

/** Changes when the pictures to choose from, or the model that draws a new one, change. */
export function imagesKey(media: Pick<MediaInfo, "assets" | "image_model">): string {
  const images = media.assets
    .filter((asset) => asset.kind === "image")
    .map((asset) => [asset.position, asset.status, asset.file_path]);
  return JSON.stringify([media.image_model, images]);
}

/**
 * What the panel shows and saves: the user's choices (or the saved ones) with the defaults filled in. A scene
 * that has no picture any more is replaced by the first one that has. Until the user chooses, a paid generation
 * that is still to be collected is what is shown, unless there is an earlier new picture, which opening the
 * panel must not save over the saved cover.
 */
export function resolveSettings(
  chosen: ThumbnailSettings | null,
  state: Pick<ThumbnailState, "settings" | "scenes" | "generated">,
  title: string,
): ThumbnailSettings {
  let base = chosen ?? state.settings;
  base ??= { source: "scene", scene_id: null, text: title, text_edited: false, style: "bottom" };
  const waiting = state.generated.status === "generating" && state.generated.path === null;
  if (!chosen && waiting) base = { ...base, source: "generated" };
  const scene = state.scenes.find((item) => item.scene_id === base.scene_id) ?? state.scenes[0];
  return {
    ...base,
    scene_id: scene?.scene_id ?? null,
    text: base.text_edited ? base.text : title,
  };
}

/**
 * The file of the chosen picture; null when there is nothing to draw yet. The last new picture stays usable while
 * another one is generating and after it failed.
 */
export function sourcePath(
  settings: ThumbnailSettings,
  state: Pick<ThumbnailState, "scenes" | "generated">,
): string | null {
  if (settings.source === "generated") return state.generated.path;
  return state.scenes.find((scene) => scene.scene_id === settings.scene_id)?.path ?? null;
}

/**
 * What the one button of a new picture does. A paid, uncollected generation is only ever collected.
 *
 * @param running A generation or collection started from this panel has not answered yet.
 */
export function generatedAction(generated: GeneratedPicture, running: boolean): "running" | "collect" | "generate" {
  if (running) return "running";
  return generated.status === "generating" ? "collect" : "generate";
}

/** The width of a line of text at a font size. */
export type Measure = (text: string, size: number) => number;

export interface TextBox {
  readonly width: number;
  readonly height: number;
  readonly maxSize: number;
  readonly minSize: number;
  /** In font sizes. */
  readonly lineHeight: number;
}

export interface FittedText {
  readonly size: number;
  readonly lines: readonly string[];
}

/** Words are kept whole while they fit a line; a longer one is cut into pieces. */
function wrapText(text: string, width: number, measure: (line: string) => number): string[] {
  const lines: string[] = [];
  let line = "";
  for (const word of text.split(/\s+/).filter(Boolean)) {
    const joined = line === "" ? word : `${line} ${word}`;
    if (measure(joined) <= width) {
      line = joined;
      continue;
    }
    if (line !== "") lines.push(line);
    line = "";
    for (const letter of word) {
      if (line !== "" && measure(line + letter) > width) {
        lines.push(line);
        line = "";
      }
      line += letter;
    }
  }
  if (line !== "") lines.push(line);
  return lines;
}

/** The largest size at which the text fits the box with no word cut; the smallest size if none does. */
export function fitText(text: string, box: TextBox, measure: Measure): FittedText {
  const words = text.split(/\s+/).filter(Boolean);
  for (let size = box.maxSize; size > box.minSize; size -= SIZE_STEP) {
    if (words.some((word) => measure(word, size) > box.width)) continue;
    const lines = wrapText(text, box.width, (line) => measure(line, size));
    if (lines.length * size * box.lineHeight <= box.height) return { size, lines };
  }
  return { size: box.minSize, lines: wrapText(text, box.width, (line) => measure(line, box.minSize)) };
}

function base64Bytes(base64: string): number {
  const padding = base64.endsWith("==") ? 2 : base64.endsWith("=") ? 1 : 0;
  return (base64.length / 4) * 3 - padding;
}

/**
 * The base64 JPEG of the best quality that YouTube's size limit allows.
 *
 * @param encode Returns a data: URL for a JPEG quality between 0 and 1.
 * @throws Error when even the lowest quality is too large.
 */
export function jpegUnderLimit(encode: (quality: number) => string): string {
  for (const quality of JPEG_QUALITIES) {
    const url = encode(quality);
    const base64 = url.slice(url.indexOf(",") + 1);
    if (base64Bytes(base64) <= MAX_BYTES) return base64;
  }
  throw new Error("Обложка не помещается в 2 МБ.");
}
