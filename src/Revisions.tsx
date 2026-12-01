import { useEffect, useState } from "react";
import { api, type Revision } from "./api";
import { formatTime } from "./historyRules";

interface Props {
  storyId: number;
  /** Changes whenever the story's stored state changes, to re-read the list. */
  refreshKey: unknown;
  /** Why restoring is off right now; null when it is on. */
  lockReason: string | null;
  onRestore: (revisionId: number) => void;
}

export function Revisions({ storyId, refreshKey, lockReason, onRestore }: Props) {
  const [items, setItems] = useState<readonly Revision[]>([]);

  useEffect(() => {
    let cancelled = false;
    api
      .listRevisions(storyId)
      .then((list) => !cancelled && setItems(list))
      .catch(() => !cancelled && setItems([]));
    return () => {
      cancelled = true;
    };
  }, [storyId, refreshKey]);

  return (
    <details className="revisions">
      <summary>Версии списка сцен ({items.length})</summary>
      {items.length === 0 ? (
        <p className="muted">Пока нет. Версия сохраняется перед каждым изменением списка сцен.</p>
      ) : (
        <ul>
          {items.map((r) => (
            <li key={r.id}>
              <div>
                <span className="muted">{formatTime(r.created_at)}</span>
                <div className="rev-summary">{r.summary}</div>
              </div>
              <button
                className="secondary"
                disabled={lockReason !== null}
                title={lockReason ?? undefined}
                onClick={() => onRestore(r.id)}
              >
                Восстановить
              </button>
            </li>
          ))}
        </ul>
      )}
      <p className="muted small">Восстановление тоже сохраняет текущее состояние, его можно отменить.</p>
    </details>
  );
}
