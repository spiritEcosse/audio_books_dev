import { useEffect, useRef, useState, type ReactNode } from "react";
import { api, type AssetKind, type MediaInfo, type Scene, type StoryDetail } from "./api";
import { BusyButton } from "./BusyButton";
import { type MediaBusy, type MediaChange, formatCredits, rowLocked } from "./mediaCost";
import {
  type RangeMode,
  RANGE_KEY,
  allCost,
  keepsPlan,
  queueAll,
  queueRange,
  rangeBounds,
  rangeCost,
} from "./rangeRun";
import { MediaToolbar } from "./MediaToolbar";
import { SceneCard, type DropSide } from "./SceneCard";
import { type Draft, type Drafts, draftToSave, dropIndex, orphanedDrafts, sameContent, sceneListKey, startDraft } from "./sceneEdit";
import { OrphanedDrafts } from "./SceneEditor";
import { type Cards, focusScene, isOpen, openAdded, toggleAll, toggleScene } from "./sceneCards";

/** A request to open one scene, from outside the list. */
export interface SceneFocus {
  readonly id: number;
}

/** Runs a hand edit of the scenes and shows its result. null: it failed, or another one was still running. */
export type SceneChange = <R extends { readonly detail: StoryDetail }>(
  action: () => Promise<R>,
) => Promise<R | null>;

interface Props {
  /** With the "Сцены" switch on, the cards show images and narration. */
  withMedia: boolean;
  focus: SceneFocus | null;
  /** Which cards are open; kept by the owner, which also shows the open scene in the chat. */
  cards: Cards;
  onCards: (update: (cards: Cards) => Cards) => void;
  /** Scenes changed by Claude and not opened since. */
  marked: ReadonlySet<number> | undefined;
  onRestoreRevision: (revisionId: number) => void;
  /** Shown under the cards while the switch is off. */
  footer: ReactNode;
  /** Shown instead of the list while the story has no scenes. */
  empty: ReactNode;
  storyId: number;
  scenes: readonly Scene[];
  media: MediaInfo | null;
  disabled: boolean;
  busy: readonly MediaBusy[];
  onMediaChange: MediaChange;
  onSceneChange: SceneChange;
  /** Why the list cannot be changed right now; null when it can. */
  lockReason: string | null;
  /** Unsaved typing by scene id, kept by the owner so that it survives a switch of stories. */
  drafts: Drafts;
  /** null drops the draft. */
  onDraft: (sceneId: number, draft: Draft | null) => void;
}

/** The deletion that can still be undone. */
interface Undo {
  readonly revisionId: number;
  readonly number: number;
  /** The scene list right after the deletion: any later change withdraws the offer. */
  readonly listKey: string;
}

const KIND_NAME: Record<AssetKind, string> = { image: "Картинки", audio: "Озвучка" };

type RunKind = AssetKind | "all";
const planName = (kind: RunKind) => (kind === "all" ? "Картинки и озвучка" : KIND_NAME[kind]);

/** A run over several scenes that has been queued and priced, waiting for the go-ahead. */
interface RunPlan {
  readonly kind: RunKind;
  readonly from: number;
  readonly to: number;
}

/** Room for the card above to finish closing while the opened one is brought to the top. */
const REVEAL_MS = 650;
const REVEAL_GAP = 8;

/** Scrolls the list so that the card is at its top, re-aiming on every frame because cards are still moving. */
function reveal(list: HTMLElement, id: number): () => void {
  const started = performance.now();
  let frame = requestAnimationFrame(function follow(now) {
    const card = list.querySelector(`[data-scene="${id}"]`);
    if (!card) return;
    const gap = card.getBoundingClientRect().top - list.getBoundingClientRect().top - REVEAL_GAP;
    const done = now - started > REVEAL_MS;
    list.scrollTop += done ? gap : gap * 0.18;
    if (!done) frame = requestAnimationFrame(follow);
  });
  return () => cancelAnimationFrame(frame);
}

export function SceneList(props: Props) {
  const { storyId, scenes, media, disabled, busy, onMediaChange, withMedia, focus, drafts, lockReason } = props;
  const { onCards } = props;
  const setDraft = props.onDraft;
  const scenesLocked = lockReason !== null;
  const [showTags, setShowTags] = useState(true);
  const [plan, setPlan] = useState<RunPlan | null>(null);
  const [undo, setUndo] = useState<Undo | null>(null);
  const listKey = sceneListKey(scenes);
  const [shownListKey, setShownListKey] = useState(listKey);
  if (shownListKey !== listKey) {
    setShownListKey(listKey);
    // A priced run and an offered undo belong to the list they were made for.
    setPlan(null);
    setUndo((current) => (current?.listKey === listKey ? current : null));
  }
  /** The scene whose editor is to take the keyboard. */
  const [typingIn, setTypingIn] = useState<number | null>(null);
  /** The card whose handle keeps the keyboard after it has moved. */
  const [moved, setMoved] = useState<SceneFocus | null>(null);
  const [dragged, setDragged] = useState<number | null>(null);
  const [drop, setDrop] = useState<{ readonly id: number; readonly side: DropSide } | null>(null);
  const startRange = (kind: AssetKind, mode: RangeMode, position: number) => {
    if (!media) return;
    const { from, to } = rangeBounds(scenes, mode, position);
    setPlan({ kind, from, to });
    onMediaChange(() => queueRange(storyId, kind, scenes, media, from, to), {
      key: RANGE_KEY,
      label: "Ставлю в очередь…",
    });
  };
  const startAll = () => {
    if (!media) return;
    const { from, to } = rangeBounds(scenes, "from", Math.min(...scenes.map((scene) => scene.position)));
    setPlan({ kind: "all", from, to });
    onMediaChange(() => queueAll(storyId, scenes, media, from, to), { key: RANGE_KEY, label: "Ставлю в очередь…" });
  };
  const planCost =
    plan && media
      ? plan.kind === "all"
        ? allCost(media, scenes, plan.from, plan.to)
        : rangeCost(media, scenes, plan.kind, plan.from, plan.to)
      : null;
  if (planCost && !keepsPlan(planCost.count, busy)) setPlan(null);
  const runPlan = () => {
    if (!plan) return;
    const { kind, from, to } = plan;
    setPlan(null);
    const generate = async () => {
      if (kind === "all") {
        // Images first: a failure there stops the run before any narration is paid for.
        await api.generateImageQueue(storyId, from, to);
        return api.generateAudioQueue(storyId, from, to);
      }
      return (kind === "audio" ? api.generateAudioQueue : api.generateImageQueue)(storyId, from, to);
    };
    onMediaChange(generate, {
      key: RANGE_KEY,
      label: `Генерирую ${planCost?.count ?? 0} шт.… это может занять несколько минут`,
    });
  };
  const { opened } = props.cards;
  const [revealed, setRevealed] = useState<SceneFocus | null>(null);
  const listRef = useRef<HTMLOListElement>(null);
  const toolsRef = useRef<HTMLDivElement>(null);
  // Hidden players must not go on sounding.
  useEffect(() => {
    if (!withMedia) toolsRef.current?.querySelectorAll("audio").forEach((player) => player.pause());
  }, [withMedia]);
  useEffect(() => {
    if (!focus) return;
    onCards(() => focusScene(focus.id));
    setRevealed({ id: focus.id });
  }, [focus, onCards]);
  useEffect(() => {
    if (revealed && listRef.current) return reveal(listRef.current, revealed.id);
  }, [revealed]);
  const toggle = (id: number) => {
    const next = toggleScene(props.cards, id);
    onCards(() => next);
    if (!next.opened.all && next.opened.ids.has(id)) setRevealed({ id });
  };
  useEffect(() => {
    if (!moved) return;
    listRef.current?.querySelector<HTMLElement>(`[data-scene="${moved.id}"] .drag-handle`)?.focus();
  }, [moved]);

  const edit = (scene: Scene) => {
    setDraft(scene.id, startDraft(scene));
    setTypingIn(scene.id);
  };
  const save = async (scene: Scene) => {
    const draft = drafts.get(scene.id);
    if (!draft) return;
    const next = draftToSave(draft, scene, withMedia);
    if (!sameContent(next, scene)) {
      const saved = await props.onSceneChange(async () => ({
        detail: await api.updateScene(storyId, scene.id, next.text, next.image_prompt),
      }));
      if (!saved) return;
    }
    setDraft(scene.id, null);
  };
  const insertAfter = async (scene: Scene) => {
    const result = await props.onSceneChange(() => api.insertScene(storyId, scene.id));
    const added = result?.detail.scenes.find((s) => s.id === result.scene_id);
    if (!added) return;
    onCards((cards) => openAdded(cards, added.id));
    setRevealed({ id: added.id });
    edit(added);
  };
  const remove = async (scene: Scene) => {
    const result = await props.onSceneChange(() => api.deleteScene(storyId, scene.id));
    if (!result) return;
    setUndo({
      revisionId: result.revision_id,
      number: scene.position + 1,
      listKey: sceneListKey(result.detail.scenes),
    });
  };
  const move = async (id: number, to: number) => {
    const result = await props.onSceneChange(async () => ({ detail: await api.moveScene(storyId, id, to) }));
    if (result) setMoved({ id });
  };
  const endDrag = () => {
    setDragged(null);
    setDrop(null);
  };
  // Drops where the line is shown, which may be in the gap between two cards.
  const dropCard = () => {
    const from = scenes.findIndex((scene) => scene.id === dragged);
    const over = scenes.findIndex((scene) => scene.id === drop?.id);
    endDrag();
    if (dragged === null || from < 0 || over < 0 || scenesLocked) return;
    const to = dropIndex(from, over, drop?.side === "after");
    if (to !== from) void move(dragged, to);
  };

  const undoBar = undo && (
    <div className="bar notice" role="status">
      <span>Сцена {undo.number} удалена. Её картинка и озвучка сохранены.</span>
      <span className="spacer" />
      <button
        type="button"
        disabled={scenesLocked}
        title={lockReason ?? undefined}
        onClick={() => props.onRestoreRevision(undo.revisionId)}
      >
        Вернуть
      </button>
      <button type="button" className="secondary" onClick={() => setUndo(null)}>
        Скрыть
      </button>
    </div>
  );
  const orphans = (
    <OrphanedDrafts drafts={orphanedDrafts(drafts, scenes)} onDiscard={(id) => setDraft(id, null)} />
  );
  if (scenes.length === 0) {
    return (
      <>
        {undoBar}
        {orphans}
        {props.empty}
      </>
    );
  }
  const shownMedia = withMedia ? media : null;
  return (
    <>
      {/* Hidden, not removed, while the switch is off, so that a half-filled character survives. */}
      {media && (
        <div className="media-tools" ref={toolsRef} hidden={!withMedia}>
          <MediaToolbar
            media={media}
            scenes={scenes}
            disabled={disabled}
            busy={busy}
            showTags={showTags}
            runTag={RANGE_KEY}
            onShowTags={setShowTags}
            onRunAll={startAll}
            onChange={onMediaChange}
          />
        </div>
      )}
      {undoBar}
      {orphans}
      {withMedia && plan && planCost && planCost.count > 0 && (
        <div className="bar notice" role="status">
          <span>
            {planName(plan.kind)}, сцены {plan.from + 1}–{plan.to + 1}: {planCost.count} шт.,{" "}
            <strong>
              {planCost.exact ? "" : "≈"}
              {formatCredits(planCost.credits)} кр.
            </strong>
          </span>
          <span className="spacer" />
          <BusyButton busy={busy} tag={RANGE_KEY} disabled={disabled || busy.length > 0} onClick={runPlan}>
            Сгенерировать
          </BusyButton>
          <button type="button" className="secondary" onClick={() => setPlan(null)}>
            Отмена
          </button>
        </div>
      )}
      <div className="list-tools">
        <button type="button" className="secondary" onClick={() => onCards(toggleAll)}>
          {opened.all ? "Свернуть всё" : "Развернуть всё"}
        </button>
      </div>
      <ol
        className="cards"
        ref={listRef}
        onDragOver={(event) => {
          if (dragged !== null) event.preventDefault();
        }}
        onDrop={(event) => {
          if (dragged === null) return;
          event.preventDefault();
          dropCard();
        }}
      >
        {scenes.map((scene, index) => (
          <SceneCard
            key={scene.id}
            storyId={storyId}
            scene={scene}
            scenes={scenes}
            media={shownMedia}
            withMedia={withMedia}
            open={isOpen(opened, scene.id)}
            changed={props.marked?.has(scene.id) ?? false}
            showTags={withMedia && showTags}
            disabled={disabled}
            busy={busy}
            onToggle={() => toggle(scene.id)}
            onMediaChange={onMediaChange}
            onRange={startRange}
            index={index}
            count={scenes.length}
            lockReason={lockReason}
            // Saving moves nothing, so only work on this very scene or on all of them holds it back.
            saveLocked={
              disabled ||
              rowLocked(busy, `image:${scene.position}`) ||
              rowLocked(busy, `audio:${scene.position}`)
            }
            draft={drafts.get(scene.id)}
            typeNow={typingIn === scene.id}
            onTyping={() => setTypingIn(null)}
            onEdit={() => edit(scene)}
            onDraft={(draft) => setDraft(scene.id, draft)}
            onSave={() => void save(scene)}
            onRestoreVersion={(versionId) =>
              void props.onSceneChange(async () => ({
                detail: await api.restoreSceneVersion(storyId, versionId),
              }))
            }
            onInsert={() => void insertAfter(scene)}
            onDelete={() => void remove(scene)}
            onMove={(to) => void move(scene.id, to)}
            dragged={dragged === scene.id}
            dragging={dragged !== null}
            dropSide={drop?.id === scene.id ? drop.side : null}
            onDragStart={() => setDragged(scene.id)}
            onDragOverCard={(side) => setDrop({ id: scene.id, side })}
            onDragEnd={endDrag}
          />
        ))}
        {!withMedia && <li className="list-footer">{props.footer}</li>}
        {/* Room below the last cards, so that any opened scene can reach the top. */}
        {!opened.all && opened.ids.size > 0 && <li className="spacer-card" aria-hidden="true" />}
      </ol>
    </>
  );
}
