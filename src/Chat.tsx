import { useEffect, useRef, useState, type KeyboardEvent } from "react";
import type { Message, Scene } from "./api";
import { changeLine } from "./sceneChanges";

interface Props {
  messages: readonly Message[];
  pendingText: string | null;
  busy: boolean;
  onSend: (text: string) => Promise<void>;
  scenes: readonly Scene[];
  /** The scene sent along with the next message; null: the message is about the whole story. */
  openSceneId: number | null;
  onCloseScene: () => void;
  onOpenScene: (sceneId: number) => void;
  /** Why undoing is off right now; null when it is on. */
  lockReason: string | null;
  onUndo: (revisionId: number) => void;
}

type ChangeProps = Pick<Props, "scenes" | "onOpenScene" | "lockReason" | "onUndo"> & { message: Message };

/** What a reply did to the scenes, with the way to see and to undo it. */
function Changes({ message, scenes, onOpenScene, lockReason, onUndo }: ChangeProps) {
  const { changes } = message;
  if (!changes) return message.scenes_changed ? <span className="badge">сцены обновлены</span> : null;
  const line = changeLine(changes, scenes);
  const undoId = changes.undo_revision_id;
  if (line.length === 0 && !message.scenes_changed) return null;
  return (
    <p className="changes">
      {line.length === 0
        ? "сцены обновлены"
        : line.map((part, index) =>
            typeof part === "string" ? (
              part
            ) : (
              <button
                key={index}
                type="button"
                className="scene-link"
                aria-label={`Открыть сцену ${part.number}`}
                onClick={() => onOpenScene(part.id)}
              >
                {part.number}
              </button>
            ),
          )}
      {undoId !== null && (
        <>
          {" · "}
          <button
            type="button"
            className="linklike"
            disabled={lockReason !== null}
            title={lockReason ?? undefined}
            onClick={() => onUndo(undoId)}
          >
            Отменить
          </button>
        </>
      )}
    </p>
  );
}

export function Chat(props: Props) {
  const { messages, pendingText, busy, onSend } = props;
  const openScene = props.scenes.find((scene) => scene.id === props.openSceneId);
  const [draft, setDraft] = useState("");
  const endRef = useRef<HTMLDivElement>(null);

  useEffect(() => {
    endRef.current?.scrollIntoView({ block: "end" });
  }, [messages.length, pendingText, busy]);

  async function submit() {
    const text = draft.trim();
    if (!text || busy) return;
    setDraft("");
    await onSend(text);
  }

  function onKeyDown(event: KeyboardEvent<HTMLTextAreaElement>) {
    if (event.key === "Enter" && !event.shiftKey && !event.nativeEvent.isComposing) {
      event.preventDefault();
      void submit();
    }
  }

  return (
    <section className="chat" aria-label="Чат с Claude">
      <h2>Чат с Claude</h2>
      <div className="chat-log">
        {messages.length === 0 && !busy && (
          <p className="muted">
            Напишите Claude, например: «Разбей историю на сцены» или «Сделай третью сцену короче».
          </p>
        )}
        {messages.map((m) =>
          m.rejected ? (
            <p key={m.id} className="bubble rejected">
              {m.content}
            </p>
          ) : (
            <div key={m.id} className={`bubble ${m.role}`}>
              <p>{m.content}</p>
              <Changes
                message={m}
                scenes={props.scenes}
                onOpenScene={props.onOpenScene}
                lockReason={props.lockReason}
                onUndo={props.onUndo}
              />
            </div>
          ),
        )}
        {pendingText && (
          <div className="bubble user">
            <p>{pendingText}</p>
          </div>
        )}
        {busy && <div className="bubble assistant typing">Claude думает…</div>}
        <div ref={endRef} />
      </div>
      <div className="chat-input">
        {openScene && (
          <div className="open-scene">
            <span>Открыта сцена {openScene.position + 1}</span>
            <button
              type="button"
              aria-label="Убрать открытую сцену из сообщения"
              title="Убрать открытую сцену из сообщения"
              onClick={props.onCloseScene}
            >
              ×
            </button>
          </div>
        )}
        <textarea
          rows={3}
          aria-label="Сообщение Claude"
          placeholder="Сообщение Claude (Enter — отправить, Shift+Enter — новая строка)"
          value={draft}
          disabled={busy}
          onChange={(e) => setDraft(e.target.value)}
          onKeyDown={onKeyDown}
        />
        <button disabled={busy || !draft.trim()} onClick={() => void submit()}>
          Отправить
        </button>
      </div>
    </section>
  );
}
