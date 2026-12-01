import type { Message, StoryDetail } from "./api";

/** A backend answer can arrive after another story was opened: only the selected story's is shown. */
export function detailToShow(
  current: StoryDetail | null,
  incoming: StoryDetail,
  selectedId: number | null,
): StoryDetail | null {
  return incoming.story.id === selectedId ? incoming : current;
}

/** A chat message waiting for Claude's answer. */
export interface PendingMessage {
  readonly text: string;
  /** The newest message id when it was sent; 0 for an empty chat. */
  readonly afterId: number;
}

/**
 * The text still to be shown next to the stored messages. The backend saves it before asking Claude, so a chat
 * reloaded meanwhile has it already.
 */
export function unsavedText(pending: PendingMessage | undefined, messages: readonly Message[]): string | null {
  if (!pending) return null;
  const saved = messages.some((message) => message.role === "user" && message.id > pending.afterId);
  return saved ? null : pending.text;
}

/** A copy of a per-story map with one story's value set or, with null, removed. */
export function withStoryEntry<T>(
  entries: ReadonlyMap<number, T>,
  storyId: number,
  value: T | null,
): ReadonlyMap<number, T> {
  const next = new Map(entries);
  if (value === null) next.delete(storyId);
  else next.set(storyId, value);
  return next;
}
