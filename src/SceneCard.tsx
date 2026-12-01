import { convertFileSrc } from "@tauri-apps/api/core";
import { type DragEvent, type KeyboardEvent, useState } from "react";
import type { AssetKind, MediaInfo, Scene } from "./api";
import { SCENE_DRAG_TYPE } from "./dropGuard";
import { findAsset, type MediaBusy, type MediaChange } from "./mediaCost";
import type { RangeMode } from "./rangeRun";
import { type Draft, arrowIndex } from "./sceneEdit";
import { SceneEditor } from "./SceneEditor";
import { SceneHistory } from "./SceneHistory";
import { assetMark, cardProgress, withoutAudioTags } from "./sceneCards";
import { AssetRow, CharacterRow, ReferenceRow } from "./SceneMedia";
import { NarrationText } from "./sceneText";

/** Which half of a card a dragged card is over. */
export type DropSide = "before" | "after";

function dropSideAt(event: DragEvent<HTMLElement>): DropSide {
  const box = event.currentTarget.getBoundingClientRect();
  return event.clientY < box.top + box.height / 2 ? "before" : "after";
}

interface Props {
  storyId: number;
  scene: Scene;
  scenes: readonly Scene[];
  /** null while the "Сцены" switch is off: the card then shows only the text. */
  media: MediaInfo | null;
  /** The "Сцены" switch; `media` may still be loading while it is on. */
  withMedia: boolean;
  open: boolean;
  /** Claude changed the scene and the card has not been opened since. */
  changed: boolean;
  showTags: boolean;
  disabled: boolean;
  busy: readonly MediaBusy[];
  onToggle: () => void;
  onMediaChange: MediaChange;
  onRange: (kind: AssetKind, mode: RangeMode, position: number) => void;
  /** Place in the list and its length, for moving by keyboard. */
  index: number;
  count: number;
  /** Why inserting, deleting and moving are off; null when they are on. */
  lockReason: string | null;
  saveLocked: boolean;
  draft: Draft | undefined;
  typeNow: boolean;
  onTyping: () => void;
  onEdit: () => void;
  /** null drops the draft. */
  onDraft: (draft: Draft | null) => void;
  onSave: () => void;
  onRestoreVersion: (versionId: number) => void;
  onInsert: () => void;
  onDelete: () => void;
  onMove: (to: number) => void;
  /** This card is the one being dragged. */
  dragged: boolean;
  /** Some card is being dragged. */
  dragging: boolean;
  dropSide: DropSide | null;
  onDragStart: () => void;
  onDragOverCard: (side: DropSide) => void;
  onDragEnd: () => void;
}

const KIND_CHIP: Record<AssetKind, string> = { image: "Картинка", audio: "Озвучка" };

function Chip({ media, position, kind, busy }: { media: MediaInfo; position: number; kind: AssetKind; busy: readonly MediaBusy[] }) {
  const running = busy.some((op) => op.key === `${kind}:${position}`);
  const { tone, mark } = assetMark(findAsset(media, position, kind), running);
  return (
    <span className={`chip ${tone}`}>
      {KIND_CHIP[kind]} {mark}
    </span>
  );
}

export function SceneCard(props: Props) {
  const { scene, media, open, showTags, busy, draft, lockReason } = props;
  const scenesLocked = lockReason !== null;
  const [deleteAsked, setDeleteAsked] = useState(false);
  const number = scene.position + 1;
  const teaser = withoutAudioTags(scene.text);
  const progress = media ? cardProgress(media, scene.position, busy) : null;
  const image = media ? findAsset(media, scene.position, "image") : undefined;
  const mediaProps = media && {
    storyId: props.storyId,
    scene,
    media,
    scenes: props.scenes,
    disabled: props.disabled,
    busy,
    onChange: props.onMediaChange,
    onRange: props.onRange,
  };
  const barClass = progress ? `${progress.tone}${progress.running ? " running" : ""}` : "";
  const onHandleKey = (event: KeyboardEvent) => {
    if (event.key !== "ArrowUp" && event.key !== "ArrowDown") return;
    event.preventDefault();
    const to = arrowIndex(event.key, props.index, props.count);
    if (to !== null && !scenesLocked) props.onMove(to);
  };
  const onDragStart = (event: DragEvent<HTMLElement>) => {
    event.dataTransfer.effectAllowed = "move";
    event.dataTransfer.setData(SCENE_DRAG_TYPE, String(scene.id));
    const card = event.currentTarget.closest("li");
    if (card) event.dataTransfer.setDragImage(card, 20, 20);
    props.onDragStart();
  };
  const cardClass = [
    "card",
    open && "open",
    props.changed && "changed",
    props.dragged && "dragged",
    props.dropSide && !props.dragged && `drop-${props.dropSide}`,
  ]
    .filter(Boolean)
    .join(" ");
  return (
    <li
      className={cardClass}
      data-scene={scene.id}
      onDragOver={(event) => {
        if (props.dragging) props.onDragOverCard(dropSideAt(event));
      }}
    >
      {progress && (
        <>
          <div className={`card-fill ${barClass}`} style={{ width: `${progress.percent}%` }} aria-hidden="true" />
          <div className="card-strip" aria-hidden="true">
            <div className={barClass} style={{ width: `${progress.running ? 100 : progress.percent}%` }} />
          </div>
        </>
      )}
      <div className="card-top">
        {/* Not a <button>: WebKit does not reliably start a drag from one. */}
        <div
          role="button"
          tabIndex={0}
          className="drag-handle"
          draggable={!scenesLocked}
          aria-disabled={scenesLocked}
          aria-label={`Переместить сцену ${number}: перетащите или нажмите стрелки вверх и вниз`}
          title={lockReason ?? "Перетащите или нажмите стрелки вверх и вниз"}
          onKeyDown={onHandleKey}
          onDragStart={onDragStart}
          onDragEnd={props.onDragEnd}
        >
          ⠿
        </div>
        <button type="button" className="card-head" aria-expanded={open} onClick={props.onToggle}>
          <span className="card-number">{number}</span>
          {media && (
            <span className="card-thumb">
              {image?.file_path ? <img src={convertFileSrc(image.file_path)} alt="" /> : "нет"}
            </span>
          )}
          <span className="card-title">
            <strong>
              Сцена {number}
              {draft && <span className="unsaved"> · не сохранено</span>}
            </strong>
            {!open && <span className="card-teaser">{teaser || "Пустая сцена"}</span>}
          </span>
          {media && progress && (
            <>
              <span className="card-percent">{progress.percent}%</span>
              <Chip media={media} position={scene.position} kind="image" busy={busy} />
              <Chip media={media} position={scene.position} kind="audio" busy={busy} />
            </>
          )}
          {props.changed && <span className="chip claude">изменено Claude</span>}
        </button>
        <div className="card-tools">
          <button
            type="button"
            className="ghost"
            disabled={scenesLocked}
            aria-label={`Вставить пустую сцену после сцены ${number}`}
            title={lockReason ?? "Вставить пустую сцену после этой"}
            onClick={props.onInsert}
          >
            +
          </button>
          <button
            type="button"
            className="ghost"
            disabled={scenesLocked}
            aria-label={`Удалить сцену ${number}`}
            aria-expanded={deleteAsked}
            title={lockReason ?? "Удалить сцену"}
            onClick={() => setDeleteAsked((asked) => !asked)}
          >
            ×
          </button>
        </div>
      </div>
      {deleteAsked && (
        <div className="confirm danger-box card-confirm" role="status">
          <span>
            Удалить сцену {number}? Оплаченные картинка и озвучка сохраняются и вернутся вместе со сценой, если
            отменить удаление.
          </span>
          <button
            type="button"
            className="destructive"
            disabled={scenesLocked}
            title={lockReason ?? undefined}
            onClick={() => {
              setDeleteAsked(false);
              props.onDelete();
            }}
          >
            Удалить
          </button>
          <button type="button" className="secondary" onClick={() => setDeleteAsked(false)}>
            Отмена
          </button>
        </div>
      )}
      <div className="collapse">
        <div>
          <div className="card-body">
            <section className="card-column" aria-label="Текст сцены">
              {draft ? (
                <SceneEditor
                  scene={scene}
                  draft={draft}
                  withMedia={props.withMedia}
                  saveLocked={props.saveLocked}
                  focusNow={props.typeNow}
                  onFocused={props.onTyping}
                  onChange={props.onDraft}
                  onSave={props.onSave}
                />
              ) : (
                <>
                  {scene.text ? (
                    <NarrationText text={scene.text} showTags={showTags} />
                  ) : (
                    <p className="muted">Текста пока нет.</p>
                  )}
                  {mediaProps && (
                    <>
                      <span className="label">Промпт картинки</span>
                      {scene.image_prompt ? (
                        <p className="prompt" lang="en">{scene.image_prompt}</p>
                      ) : (
                        <p className="muted">Промпта пока нет.</p>
                      )}
                    </>
                  )}
                  <div>
                    <button type="button" className="secondary" onClick={props.onEdit}>
                      Изменить
                    </button>
                  </div>
                </>
              )}
              <SceneHistory
                storyId={props.storyId}
                scene={scene}
                open={open}
                withMedia={props.withMedia}
                restoreLocked={props.saveLocked}
                onRestore={props.onRestoreVersion}
              />
              {mediaProps && (
                <div className="box">
                  <AssetRow {...mediaProps} kind="audio" />
                </div>
              )}
            </section>
            {mediaProps && (
              <section className="card-column image-column" aria-label="Картинка сцены">
                <AssetRow {...mediaProps} kind="image" />
                <CharacterRow {...mediaProps} />
                <ReferenceRow {...mediaProps} />
              </section>
            )}
          </div>
        </div>
      </div>
    </li>
  );
}
