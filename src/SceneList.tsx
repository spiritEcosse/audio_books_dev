import { useEffect, useRef, useState, type ReactNode } from "react";
import { api, type AssetKind, type MediaInfo, type Scene } from "./api";
import { BusyButton } from "./BusyButton";
import { type MediaBusy, type MediaChange, formatCredits } from "./mediaCost";
import { type RangeMode, allCost, queueAll, queueRange, rangeBounds, rangeCost } from "./rangeRun";
import { MediaToolbar } from "./MediaToolbar";
import { SceneCard } from "./SceneCard";
import { NONE_OPEN, type Opened, isOpen, toggleCard } from "./sceneCards";

/** A request to open one scene, from outside the list. */
export interface SceneFocus {
  readonly id: number;
}

interface Props {
  /** With the "Сцены" switch on, the cards show images and narration. */
  withMedia: boolean;
  focus: SceneFocus | null;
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
}

const RANGE_KEY = "range";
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
  const { storyId, scenes, media, disabled, busy, onMediaChange, withMedia, focus } = props;
  const [showTags, setShowTags] = useState(true);
  const [plan, setPlan] = useState<RunPlan | null>(null);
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
  const [opened, setOpened] = useState<Opened>(NONE_OPEN);
  const [revealed, setRevealed] = useState<SceneFocus | null>(null);
  const listRef = useRef<HTMLOListElement>(null);
  useEffect(() => {
    if (!focus) return;
    setOpened({ all: false, ids: new Set([focus.id]) });
    setRevealed({ id: focus.id });
  }, [focus]);
  useEffect(() => {
    if (revealed && listRef.current) return reveal(listRef.current, revealed.id);
  }, [revealed]);
  const toggle = (id: number) => {
    const next = toggleCard(opened, id);
    setOpened(next);
    if (!next.all && next.ids.has(id)) setRevealed({ id });
  };
  if (scenes.length === 0) return props.empty;
  const shownMedia = withMedia ? media : null;
  return (
    <>
      {shownMedia && (
        <MediaToolbar
          media={shownMedia}
          scenes={scenes}
          disabled={disabled}
          busy={busy}
          showTags={showTags}
          runTag={RANGE_KEY}
          onShowTags={setShowTags}
          onRunAll={startAll}
          onChange={onMediaChange}
        />
      )}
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
        <button type="button" className="secondary" onClick={() => setOpened({ all: !opened.all, ids: new Set() })}>
          {opened.all ? "Свернуть всё" : "Развернуть всё"}
        </button>
      </div>
      <ol className="cards" ref={listRef}>
        {scenes.map((scene) => (
          <SceneCard
            key={scene.id}
            storyId={storyId}
            scene={scene}
            scenes={scenes}
            media={shownMedia}
            open={isOpen(opened, scene.id)}
            showTags={withMedia && showTags}
            disabled={disabled}
            busy={busy}
            onToggle={() => toggle(scene.id)}
            onMediaChange={onMediaChange}
            onRange={startRange}
          />
        ))}
        {!withMedia && <li className="list-footer">{props.footer}</li>}
        {/* Room below the last cards, so that any opened scene can reach the top. */}
        {!opened.all && opened.ids.size > 0 && <li className="spacer-card" aria-hidden="true" />}
      </ol>
    </>
  );
}
