import { useEffect, useState } from "react";
import { api, type Scene, type SceneVersion } from "./api";
import { formatTime, restoresHiddenPrompt, showsPrompt } from "./historyRules";
import { NarrationText } from "./sceneText";

interface Props {
  storyId: number;
  scene: Scene;
  /** The card is open: the history is read only then. */
  open: boolean;
  withMedia: boolean;
  restoreLocked: boolean;
  onRestore: (versionId: number) => void;
}

/** What was last read, and for which scene. */
interface Loaded {
  readonly owner: string;
  readonly versions: readonly SceneVersion[];
  readonly error: string | null;
}

/** Earlier texts of one scene; nothing while there are none. */
export function SceneHistory({ storyId, scene, open, withMedia, restoreLocked, onRestore }: Props) {
  const [loaded, setLoaded] = useState<Loaded | null>(null);
  const owner = `${storyId}:${scene.id}`;

  useEffect(() => {
    if (!open) return;
    let cancelled = false;
    api
      .listSceneVersions(storyId, scene.id)
      .then((versions) => !cancelled && setLoaded({ owner, versions, error: null }))
      .catch((err) => !cancelled && setLoaded({ owner, versions: [], error: String(err) }));
    return () => {
      cancelled = true;
    };
    // The text and the prompt are not read here, but every change of them adds an entry.
  }, [open, owner, storyId, scene.id, scene.text, scene.image_prompt]);

  // Kept while the same scene is read again, so that the block does not close under the reader.
  if (loaded?.owner !== owner) return null;
  if (loaded.error !== null) return <p className="warning small">История сцены не загрузилась: {loaded.error}</p>;
  if (loaded.versions.length === 0) return null;
  return (
    <details className="scene-history box">
      <summary>История сцены ({loaded.versions.length})</summary>
      <p className="muted small">«Вернуть» сохраняет нынешний текст в эту же историю.</p>
      <ul>
        {loaded.versions.map((version) => (
          <li key={version.id}>
            <div className="scene-history-head">
              <span className="muted small">{formatTime(version.created_at)}</span>
              <button
                type="button"
                className="secondary"
                disabled={restoreLocked}
                onClick={() => onRestore(version.id)}
              >
                Вернуть
              </button>
            </div>
            {version.text ? (
              // Always with the audio tags: two versions may differ in nothing else.
              <NarrationText text={version.text} showTags />
            ) : (
              <p className="muted">Текста не было.</p>
            )}
            {restoresHiddenPrompt(version, scene, withMedia) && (
              <p className="warning small">Вернётся и прежний промпт картинки.</p>
            )}
            {showsPrompt(version, scene, withMedia) && (
              <>
                <span className="label">Промпт картинки</span>
                {version.image_prompt ? (
                  <p className="prompt" lang="en">{version.image_prompt}</p>
                ) : (
                  <p className="muted">Промпта не было.</p>
                )}
              </>
            )}
          </li>
        ))}
      </ul>
    </details>
  );
}
