import type { SceneAsset } from "./api";

/** What the one button of an image / narration row does right now. */
export type RowAction =
  | { readonly kind: "running" }
  | { readonly kind: "collect" }
  | {
      readonly kind: "generate";
      /** A file exists already, current or outdated. */
      readonly again: boolean;
      /** The asset has to be (re)queued before generation can start. */
      readonly requestFirst: boolean;
      readonly credits: number;
      /** The price is ElevenLabs' own estimate rather than the app's. */
      readonly exact: boolean;
    };

/**
 * A queued request is kept only while it carries an exact price for the current text; otherwise it is requested
 * again, so that the generation uses the model and voice selected now.
 */
export function rowAction(asset: SceneAsset | undefined, approximateCredits: number): RowAction {
  if (asset?.awaiting_result) return { kind: "collect" };
  if (asset?.in_progress) return { kind: "running" };
  const price = asset?.status === "requested" && !asset.stale ? asset.estimate_credits : null;
  return {
    kind: "generate",
    again: Boolean(asset?.file_path),
    requestFirst: price === null,
    credits: price ?? approximateCredits,
    exact: price !== null,
  };
}

/** What a generation would be made from and with. */
export interface GenerationBasis {
  /** The image prompt or the narration text. */
  readonly source: string;
  /** The image model id or the voice id. */
  readonly choice: string;
}

/**
 * What a generation confirmation would be about right now; null when none can be open. A confirmation asked
 * about something else is withdrawn, so that it cannot come back later and be paid by one click.
 *
 * @param locked A media operation is running on the row.
 */
export function generateOffer(action: RowAction, locked: boolean, basis: GenerationBasis): string | null {
  if (locked || basis.source.trim() === "" || action.kind !== "generate") return null;
  return JSON.stringify([action.again, action.requestFirst, action.credits, action.exact, basis.source, basis.choice]);
}

/** The same for giving up a paid result. */
export function abandonOffer(action: RowAction, locked: boolean): string | null {
  return !locked && action.kind === "collect" ? "abandon" : null;
}
