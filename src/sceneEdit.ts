import type { MediaInfo, Scene } from "./api";

/** Changes with any change of the scene list: ids, order, text or prompt. */
export function sceneListKey(scenes: readonly Scene[]): string {
  return JSON.stringify(scenes.map((scene) => [scene.id, scene.position, scene.text, scene.image_prompt]));
}

/** The final index of the card at `from` when it is dropped before or after the card at `over`. */
export function dropIndex(from: number, over: number, after: boolean): number {
  const slot = after ? over + 1 : over;
  return slot > from ? slot - 1 : slot;
}

/** Where an arrow key on the drag handle moves the card, or null when it does not move it. */
export function arrowIndex(key: string, from: number, count: number): number | null {
  const to = key === "ArrowUp" ? from - 1 : key === "ArrowDown" ? from + 1 : from;
  return to !== from && to >= 0 && to < count ? to : null;
}

export interface Content {
  readonly text: string;
  readonly image_prompt: string;
}

export const sameContent = (a: Content, b: Content) => a.text === b.text && a.image_prompt === b.image_prompt;

/**
 * Finds the scene a recreated one continues: restoring a version gives every scene a new id, so only ids
 * absent from `before` qualify, with the same content, the nearest first.
 */
function recreated(
  content: Content,
  position: number,
  before: readonly Scene[],
  after: readonly Scene[],
  taken: ReadonlySet<number>,
): Scene | undefined {
  const old = new Set(before.map((scene) => scene.id));
  return after
    .filter((scene) => !old.has(scene.id) && !taken.has(scene.id) && sameContent(scene, content))
    .sort((a, b) => Math.abs(a.position - position) - Math.abs(b.position - position))[0];
}

/**
 * Media is keyed by scene position. Re-keys what was read for the scene list `before` to the list `after`, so
 * that nothing shows on a neighbouring card until it is read again. What has no scene any more is left out.
 */
export function remapMedia(media: MediaInfo, before: readonly Scene[], after: readonly Scene[]): MediaInfo {
  const samePlaces =
    before.length === after.length &&
    before.every((scene, i) => scene.id === after[i]?.id && scene.position === after[i]?.position);
  if (samePlaces) return media;

  const moved = new Map<number, number>();
  const taken = new Set<number>();
  for (const scene of before) {
    const next = after.find((s) => s.id === scene.id) ?? recreated(scene, scene.position, before, after, taken);
    if (!next) continue;
    taken.add(next.id);
    moved.set(scene.position, next.position);
  }
  const rekey = <T extends { position: number }>(rows: readonly T[]): T[] =>
    rows.flatMap((row) => {
      const position = moved.get(row.position);
      return position === undefined ? [] : [{ ...row, position }];
    });
  return {
    ...media,
    assets: rekey(media.assets),
    references: rekey(media.references),
    character_off: rekey(media.character_off),
  };
}

/** Unsaved typing in one scene. */
export interface Draft {
  readonly text: string;
  readonly imagePrompt: string;
  /** The scene as it was when editing began. */
  readonly base: Content;
  /** The scene as it was last seen, to find it again after its id changes. */
  readonly seen: Content & { readonly position: number };
}

/** Drafts by scene id. */
export type Drafts = ReadonlyMap<number, Draft>;

const seenAs = ({ text, image_prompt, position }: Scene) => ({ text, image_prompt, position });

export function startDraft(scene: Scene): Draft {
  return {
    text: scene.text,
    imagePrompt: scene.image_prompt,
    base: { text: scene.text, image_prompt: scene.image_prompt },
    seen: seenAs(scene),
  };
}

/** The image prompt was typed in and is not saved. */
export function promptEdited(draft: Draft): boolean {
  return draft.imagePrompt !== draft.base.image_prompt;
}

/** What saving writes. A prompt neither shown nor typed in stays as the scene has it now. */
export function draftToSave(draft: Draft, scene: Scene, promptShown: boolean): Content {
  const keepsOwn = promptShown || promptEdited(draft);
  return { text: draft.text, image_prompt: keepsOwn ? draft.imagePrompt : scene.image_prompt };
}

/** The saved scene no longer is what the user began to edit, in a part that saving would replace. */
export function draftOutdated(draft: Draft, scene: Scene, promptShown: boolean): boolean {
  if (draft.base.text !== scene.text) return true;
  return (promptShown || promptEdited(draft)) && draft.base.image_prompt !== scene.image_prompt;
}

/** Something was typed that is not saved. */
export function draftEdited(draft: Draft): boolean {
  return draft.text !== draft.base.text || promptEdited(draft);
}

/** Typing whose scene is no longer in the list. */
export function orphanedDrafts(drafts: Drafts, scenes: readonly Scene[]): [number, Draft][] {
  return [...drafts].filter(([id, draft]) => draftEdited(draft) && !scenes.some((scene) => scene.id === id));
}

const isBlank = (content: Content) => content.text === "" && content.image_prompt === "";

/**
 * Keeps drafts with their scenes when the list changes. A recreated scene is found by its content. A rewritten
 * one is taken to be the new scene in the same place, so that the editor can warn about the change. Otherwise
 * the draft is kept aside, so that undoing a deletion brings it back.
 */
export function rebindDrafts(drafts: Drafts, before: readonly Scene[], after: readonly Scene[]): Drafts {
  const next = new Map<number, Draft>();
  const gone: [number, Draft][] = [];
  for (const [id, draft] of drafts) {
    const scene = after.find((s) => s.id === id);
    if (scene) next.set(id, { ...draft, seen: seenAs(scene) });
    else gone.push([id, draft]);
  }
  const taken = new Set(next.keys());
  const bind = (draft: Draft, scene: Scene) => {
    taken.add(scene.id);
    next.set(scene.id, { ...draft, seen: seenAs(scene) });
  };
  const wasListed = (id: number) => before.some((scene) => scene.id === id);

  const unmatched = gone.filter(([id, draft]) => {
    // A blank draft kept aside would match any new empty scene, such as one just inserted.
    if (!wasListed(id) && isBlank(draft.seen)) return true;
    const scene = recreated(draft.seen, draft.seen.position, before, after, taken);
    if (scene) bind(draft, scene);
    return !scene;
  });
  // Only after every content match, so that a rewritten place does not take another draft's own scene.
  for (const [id, draft] of unmatched) {
    const rewritten =
      wasListed(id) && draftEdited(draft)
        ? after.find(
            (scene) =>
              scene.position === draft.seen.position &&
              !taken.has(scene.id) &&
              !wasListed(scene.id) &&
              !before.some((old) => sameContent(old, scene)),
          )
        : undefined;
    if (rewritten) bind(draft, rewritten);
    else next.set(id, draft);
  }
  return next;
}

/** Drafts of every story, with the scene list they were last matched against. Kept above the scene list. */
export type DraftStore = ReadonlyMap<number, { readonly scenes: readonly Scene[]; readonly drafts: Drafts }>;

/** Matches a story's drafts with its current scenes. Returns the same store when there is nothing to do. */
export function followScenes(store: DraftStore, storyId: number, scenes: readonly Scene[]): DraftStore {
  const entry = store.get(storyId);
  if (!entry || entry.scenes === scenes) return store;
  return new Map(store).set(storyId, { scenes, drafts: rebindDrafts(entry.drafts, entry.scenes, scenes) });
}

/** Sets or, with null, drops one draft. `scenes` is the story's list, used for its first draft. */
export function withDraft(
  store: DraftStore,
  storyId: number,
  scenes: readonly Scene[],
  sceneId: number,
  draft: Draft | null,
): DraftStore {
  const entry = store.get(storyId);
  const drafts = new Map(entry?.drafts);
  if (draft) drafts.set(sceneId, draft);
  else drafts.delete(sceneId);
  const next = new Map(store);
  if (drafts.size === 0) next.delete(storyId);
  else next.set(storyId, { scenes: entry?.scenes ?? scenes, drafts });
  return next;
}

/** Why scenes cannot be inserted, deleted, moved or restored right now; null when they can. */
export function sceneLockReason(state: {
  readonly chatRunning: boolean;
  readonly editRunning: boolean;
  readonly mediaOpRunning: boolean;
  readonly media: MediaInfo | null;
}): string | null {
  if (state.chatRunning) return "Подождите ответа Claude";
  if (state.editRunning) return "Сохраняю изменения сцен…";
  if (state.mediaOpRunning) return "Подождите, пока закончится работа с картинками и озвучкой";
  // Generation started outside the app writes its results by scene position too.
  if (state.media?.assets.some((asset) => asset.in_progress && !asset.awaiting_result)) {
    return "Идёт генерация: менять список сцен можно после неё, иначе результат попадёт не в ту сцену";
  }
  return null;
}
