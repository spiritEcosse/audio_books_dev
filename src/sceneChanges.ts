import type { Message, Scene, SceneChanges } from "./api";
import { isOpen, type Opened } from "./sceneCards";

/** A scene number in the line under a reply that opens its scene. */
export interface SceneLink {
  readonly id: number;
  /** The scene's current number, counted from one. */
  readonly number: number;
}

export type LinePart = string | SceneLink;

/** More new scenes than this, with nothing else changed (the first split), are counted instead of listed. */
const MAX_LISTED_ADDED = 5;

interface Verb {
  readonly one: string;
  readonly many: string;
}

const EDITED: Verb = { one: "изменена", many: "изменены" };
const ADDED: Verb = { one: "добавлена", many: "добавлены" };
const MOVED: Verb = { one: "перемещена", many: "перемещены" };
const REMOVED: Verb = { one: "удалена", many: "удалены" };

/** "добавлена 21 сцена", "добавлено 3 сцены", "добавлено 12 сцен". */
function addedCount(count: number): string {
  const last = count % 10;
  const teen = count % 100 >= 11 && count % 100 <= 14;
  if (!teen && last === 1) return `добавлена ${count} сцена`;
  return `добавлено ${count} ${!teen && last >= 2 && last <= 4 ? "сцены" : "сцен"}`;
}

/** Scenes that no longer exist are left out; the rest are in their current order. */
function links(ids: readonly number[], scenes: readonly Scene[]): SceneLink[] {
  return scenes
    .filter((scene) => ids.includes(scene.id))
    .map((scene) => ({ id: scene.id, number: scene.position + 1 }))
    .sort((a, b) => a.number - b.number);
}

/**
 * "изменены сцены 2 и 4, добавлена 3, удалена бывшая 5" in parts, so that numbers of existing scenes can be
 * buttons. Empty when there is no scene left to name.
 */
export function changeLine(changes: SceneChanges, scenes: readonly Scene[]): LinePart[] {
  const added = links(changes.added, scenes);
  const groups: [Verb, LinePart[]][] = [
    [EDITED, links(changes.edited, scenes)],
    [ADDED, added],
    [MOVED, links(changes.moved, scenes)],
    // Deleted scenes have nothing to open, so their old numbers are plain text.
    [REMOVED, [...changes.removed].sort((a, b) => a - b).map(String)],
  ];
  const named = groups.filter(([, items]) => items.length > 0);
  if (named.length === 1 && added.length > MAX_LISTED_ADDED) return [addedCount(added.length)];

  const line: LinePart[] = [];
  for (const [verb, items] of named) {
    const first = line.length === 0;
    const one = items.length === 1;
    let noun = first ? (one ? " сцена" : " сцены") : "";
    // Removed numbers are the old ones: beside current numbers that has to be said.
    if (verb === REMOVED && !first) noun = one ? " бывшая" : " бывшие";
    line.push(`${first ? "" : ", "}${one ? verb.one : verb.many}${noun} `);
    items.forEach((item, index) => {
      if (index > 0) line.push(index === items.length - 1 ? " и " : ", ");
      line.push(item);
    });
  }
  return line;
}

/** Ids of the scenes changed by the replies that came after the message `afterId`. */
export function changedByReply(messages: readonly Message[], afterId: number): number[] {
  return messages
    .filter((message) => message.role === "assistant" && message.id > afterId)
    .flatMap(({ changes }) => (changes ? [...changes.edited, ...changes.added, ...changes.moved] : []));
}

/** A copy of the per-story marks with these scenes added. */
export function withMarks(
  marks: ReadonlyMap<number, ReadonlySet<number>>,
  storyId: number,
  sceneIds: readonly number[],
): ReadonlyMap<number, ReadonlySet<number>> {
  if (sceneIds.length === 0) return marks;
  return new Map(marks).set(storyId, new Set([...(marks.get(storyId) ?? []), ...sceneIds]));
}

/** The marks of cards that are not open. The same object when none is. */
export function unseenMarks(marks: ReadonlySet<number>, opened: Opened): ReadonlySet<number> {
  const unseen = [...marks].filter((id) => !isOpen(opened, id));
  return unseen.length === marks.size ? marks : new Set(unseen);
}
