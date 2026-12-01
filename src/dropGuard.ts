/** The data type of a dragged scene card: our own, so that text fields do not accept the card as text. */
export const SCENE_DRAG_TYPE = "application/x-scene";

export type DropTarget = "file-field" | "text-field" | "other";

/**
 * Whether a drop has to be refused because the webview would otherwise open the dragged file, link or text in
 * place of the app.
 */
export function blocksDrop(types: readonly string[], target: DropTarget): boolean {
  if (types.includes(SCENE_DRAG_TYPE)) return false;
  if (types.includes("Files")) return target !== "file-field";
  if (types.includes("text/uri-list") || types.includes("text/plain")) return target !== "text-field";
  return false;
}

const TEXT_INPUTS: readonly string[] = ["text", "search", "url", "email", "tel", "password", "number"];

function dropTarget(target: EventTarget | null): DropTarget {
  if (target instanceof HTMLInputElement && target.type === "file") return "file-field";
  const typable =
    target instanceof HTMLTextAreaElement ||
    (target instanceof HTMLInputElement && TEXT_INPUTS.includes(target.type));
  return typable && !target.readOnly && !target.disabled ? "text-field" : "other";
}

export function guardDrops(): void {
  for (const type of ["dragover", "drop"] as const) {
    window.addEventListener(type, (event) => {
      const data = event.dataTransfer;
      if (!data || !blocksDrop(data.types, dropTarget(event.target))) return;
      event.preventDefault();
      data.dropEffect = "none";
    });
  }
}
