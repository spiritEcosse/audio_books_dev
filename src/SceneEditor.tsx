import { useEffect, useRef } from "react";
import type { Scene } from "./api";
import { type Draft, draftOutdated } from "./sceneEdit";

/** Lets the card start opening: a field in a still hidden card cannot take the keyboard. */
const FOCUS_DELAY_MS = 60;

interface Props {
  scene: Scene;
  draft: Draft;
  saveLocked: boolean;
  /** Editing has just begun, so the text field takes the keyboard. */
  focusNow: boolean;
  onFocused: () => void;
  /** null drops the draft. */
  onChange: (draft: Draft | null) => void;
  onSave: () => void;
}

/** Typing a scene by hand: the narrated text and the image prompt. */
export function SceneEditor({ scene, draft, saveLocked, focusNow, onFocused, onChange, onSave }: Props) {
  const textRef = useRef<HTMLTextAreaElement>(null);
  useEffect(() => {
    if (!focusNow) return;
    const timer = setTimeout(() => {
      textRef.current?.focus({ preventScroll: true });
      onFocused();
    }, FOCUS_DELAY_MS);
    return () => clearTimeout(timer);
  }, [focusNow, onFocused]);

  return (
    <div className="scene-editor">
      <label className="field">
        Текст озвучки
        <textarea
          ref={textRef}
          rows={6}
          value={draft.text}
          onChange={(e) => onChange({ ...draft, text: e.target.value })}
        />
      </label>
      <label className="field">
        Промпт картинки (на английском)
        <textarea
          rows={4}
          lang="en"
          value={draft.imagePrompt}
          onChange={(e) => onChange({ ...draft, imagePrompt: e.target.value })}
        />
      </label>
      {draftOutdated(draft, scene) && (
        <p className="warning small" role="status">
          Сцена изменилась, пока вы редактировали: «Сохранить» заменит новую версию.
        </p>
      )}
      <div className="row">
        <button type="button" disabled={saveLocked} onClick={onSave}>
          Сохранить
        </button>
        <button type="button" className="secondary" onClick={() => onChange(null)}>
          Отмена
        </button>
      </div>
    </div>
  );
}

/** Typing whose scene was deleted or rewritten: shown so that it can be copied. */
export function OrphanedDrafts({ drafts, onDiscard }: {
  drafts: readonly (readonly [number, Draft])[];
  onDiscard: (sceneId: number) => void;
}) {
  if (drafts.length === 0) return null;
  return (
    <div className="orphans">
      {drafts.map(([id, draft]) => (
        <div key={id} className="confirm price-box orphan" role="status">
          <span>
            Несохранённый текст: сцены {draft.seen.position + 1} в прежнем виде больше нет. Скопируйте нужное.
          </span>
          {draft.text && (
            <label className="field">
              Текст озвучки
              <textarea rows={3} readOnly value={draft.text} />
            </label>
          )}
          {draft.imagePrompt && (
            <label className="field">
              Промпт картинки
              <textarea rows={2} readOnly lang="en" value={draft.imagePrompt} />
            </label>
          )}
          <button type="button" className="secondary" onClick={() => onDiscard(id)}>
            Выбросить
          </button>
        </div>
      ))}
    </div>
  );
}
