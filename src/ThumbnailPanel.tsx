import { convertFileSrc } from "@tauri-apps/api/core";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { api, type ThumbnailSettings, type ThumbnailState, type ThumbnailStyle } from "./api";
import { formatCredits } from "./mediaCost";
import { drawThumbnail } from "./thumbnailDraw";
import { generatedAction, jpegUnderLimit, resolveSettings, sourcePath } from "./thumbnailRules";
import type { Autosave } from "./thumbnailSave";

const STYLES: readonly (readonly [ThumbnailStyle, string])[] = [
  ["bottom", "Снизу"],
  ["left", "Слева"],
  ["none", "Без текста"],
];
const GENERATED = "generated";
/** How often to look at a picture that is being generated. */
const POLL_MS = 3000;
/** The backend's refusal to wait twice for one generation. */
const ALREADY_RUNNING = "already being";

type Work = "price" | "generate" | "collect" | "abandon";

interface Props {
  storyId: number;
  /** The video title, which the text follows until it is edited. */
  title: string;
  /** Changes when the pictures to choose from change. */
  imagesKey: string;
  /** Flushed by the upload, so that the file on disk is what the preview shows. */
  autosave: Autosave;
  /** An upload is running. */
  locked: boolean;
}

async function loadImage(url: Promise<string>): Promise<HTMLImageElement> {
  const image = new Image();
  image.src = await url;
  await image.decode();
  return image;
}

/** The video's thumbnail: a scene picture or a new paid one, with a title drawn on it. Saved by itself. */
export function ThumbnailPanel({ storyId, title, imagesKey, autosave, locked }: Props) {
  const [state, setState] = useState<ThumbnailState | null>(null);
  /** Counts the answers of the backend: a picture may be replaced under the same file name. */
  const [revision, setRevision] = useState(0);
  const [chosen, setChosen] = useState<ThumbnailSettings | null>(null);
  const [typedPrompt, setTypedPrompt] = useState<string | null>(null);
  const [price, setPrice] = useState<{ credits: number; about: string } | null>(null);
  const [abandonAsked, setAbandonAsked] = useState(false);
  const [work, setWork] = useState<Work | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [saveError, setSaveError] = useState<string | null>(null);
  /** Makes the saved cover's URL new after each change, also after the panel was reopened. */
  const [fileVersion, setFileVersion] = useState(() => Date.now());
  const canvas = useRef<HTMLCanvasElement>(null);

  const show = useCallback((next: ThumbnailState) => {
    setState(next);
    setRevision((current) => current + 1);
    setFileVersion(Date.now());
  }, []);

  const reload = useCallback(async () => {
    try {
      show(await api.getThumbnail(storyId));
    } catch (err) {
      setError(String(err));
    }
  }, [storyId, show]);

  useEffect(() => {
    void reload();
  }, [reload, imagesKey]);

  // Leaving the story does not drop the last change.
  useEffect(
    () => () => {
      autosave.flush().catch(() => {
        // The panel that would show the error is gone; the saved file stays as it was.
      });
    },
    [autosave],
  );

  const settings = state && resolveSettings(chosen, state, title);
  const path = state && settings ? sourcePath(settings, state) : null;
  const source = settings?.source ?? "scene";
  const sceneId = settings?.scene_id ?? null;

  const picture = useMemo(
    () =>
      path === null
        ? null
        : {
            // A new answer of the backend or another file means the picture has to be fetched again.
            version: `${revision}:${path}`,
            image: loadImage(api.thumbnailSource(storyId, source, source === "scene" ? sceneId : null)),
          },
    [storyId, source, sceneId, path, revision],
  );

  const text = settings?.text ?? "";
  const textEdited = settings?.text_edited ?? false;
  const style = settings?.style ?? "bottom";

  const loaded = state !== null;
  useEffect(() => {
    if (!picture) {
      // Nothing to save, so an earlier failure must not stop the upload of the saved cover.
      if (loaded) autosave.forgetFailure();
      return;
    }
    let replaced = false;
    const rendered = picture.image.then((image) => {
      // Drawn aside, so that a save outlives the panel.
      const frame = document.createElement("canvas");
      drawThumbnail(frame, image, text, style);
      const shown = canvas.current;
      if (shown && !replaced) {
        shown.width = frame.width;
        shown.height = frame.height;
        shown.getContext("2d")?.drawImage(frame, 0, 0);
      }
      return jpegUnderLimit((quality) => frame.toDataURL("image/jpeg", quality));
    });
    rendered.catch(() => {
      // Reported by the save below.
    });
    const saved = { source, scene_id: sceneId, text, text_edited: textEdited, style };
    autosave.schedule(async () => {
      try {
        const file = await api.saveThumbnail(storyId, saved, await rendered);
        setState((current) => current && { ...current, file });
        setFileVersion(Date.now());
        setSaveError(null);
      } catch (err) {
        setSaveError(String(err));
        throw err;
      }
    });
    return () => {
      replaced = true;
    };
  }, [picture, loaded, text, textEdited, style, source, sceneId, storyId, autosave]);

  // A generation can end without this panel being told: it was started before the panel was opened.
  const generating = state?.generated.status === "generating";
  const seen = JSON.stringify(state?.generated);
  useEffect(() => {
    if (!generating) return;
    let stopped = false;
    const timer = setInterval(() => {
      api.getThumbnail(storyId).then(
        (next) => {
          if (stopped || JSON.stringify(next.generated) === seen) return;
          // What is on screen stays chosen when the status that opened it is over.
          if (source === "generated") {
            setChosen(
              (current) => current ?? { source, scene_id: sceneId, text, text_edited: textEdited, style },
            );
          }
          setError(null);
          show(next);
        },
        (err: unknown) => setError(String(err)),
      );
    }, POLL_MS);
    return () => {
      stopped = true;
      clearInterval(timer);
    };
  }, [generating, seen, storyId, show, source, sceneId, text, textEdited, style]);

  if (!state || !settings) return error ? <p className="error">{error}</p> : null;

  const change = (changes: Partial<ThumbnailSettings>) => setChosen({ ...settings, ...changes });
  const generated = state.generated;
  const prompt = typedPrompt ?? (generated.prompt || state.default_prompt);
  /** A price holds for the prompt and the image model it was asked about. */
  const about = JSON.stringify([prompt, imagesKey]);
  const confirming = price !== null && price.about === about;
  const action = generatedAction(generated, work === "generate" || work === "collect");

  const perform = async (kind: Work, run: () => Promise<void>) => {
    setWork(kind);
    setError(null);
    setPrice(null);
    setAbandonAsked(false);
    // Stays on the new picture while its status changes.
    change({ source: "generated" });
    try {
      await run();
    } catch (err) {
      const message = String(err);
      setError(
        message.includes(ALREADY_RUNNING) ? "Генерация уже идёт, результат появится сам." : message,
      );
      // The generation may have been paid and its ids saved before the failure.
      await reload();
    } finally {
      setWork(null);
    }
  };

  const hasPicture = path !== null;
  return (
    <section className="panel" aria-label="Обложка">
      <strong>Обложка</strong>
      <canvas ref={canvas} className="screen" role="img" aria-label="Предпросмотр обложки" hidden={!hasPicture} />
      {!hasPicture &&
        (state.file ? (
          <>
            <img className="screen" src={`${convertFileSrc(state.file)}?v=${fileVersion}`} alt="Сохранённая обложка" />
            <p className="muted small">Показана сохранённая обложка: у выбранной картинки пока нет файла.</p>
          </>
        ) : (
          <div className="screen empty">Картинки для обложки пока нет</div>
        ))}
      <p className="muted small">Загрузится вместе с видео · 1280×720, до 2 МБ</p>
      {!hasPicture && (
        <p className="small warning">Изменения текста и стиля не сохраняются, пока у выбранной картинки нет файла.</p>
      )}
      <fieldset className="youtube-fields" disabled={locked}>
        <label>
          Картинка
          <select
            value={settings.source === "generated" ? GENERATED : (settings.scene_id ?? "")}
            onChange={(e) =>
              change(
                e.target.value === GENERATED
                  ? { source: "generated" }
                  : { source: "scene", scene_id: Number(e.target.value) },
              )
            }
          >
            {state.scenes.length === 0 && (
              <option value="" disabled>
                у сцен пока нет картинок
              </option>
            )}
            {state.scenes.map((scene) => (
              <option key={scene.scene_id} value={scene.scene_id}>
                Сцена {scene.number}
              </option>
            ))}
            <option value={GENERATED}>Новая · платно</option>
          </select>
        </label>
        {settings.source === "generated" && (
          <>
            <label>
              Промпт картинки
              <textarea
                rows={4}
                value={prompt}
                disabled={action !== "generate"}
                onChange={(e) => setTypedPrompt(e.target.value)}
              />
            </label>
            {generated.error !== null && <p className="error">{generated.error}</p>}
            {generated.error === null && generated.status === "failed" && <p className="error">Генерация не удалась.</p>}
            {generated.error === null && action === "collect" && <p className="muted small">Картинка ещё не готова.</p>}
            <button
              type="button"
              className="outline"
              disabled={work !== null || (action === "generate" && prompt.trim() === "")}
              aria-busy={work !== null}
              onClick={() => {
                if (action === "collect") {
                  void perform("collect", async () => show(await api.collectThumbnail(storyId)));
                  return;
                }
                void perform("price", async () => {
                  setPrice({ credits: await api.estimateThumbnail(storyId, prompt), about });
                });
              }}
            >
              {work === "price" && "Измеряю точную цену…"}
              {work === "generate" && "Генерирую… обычно до пары минут"}
              {work === "collect" && "Забираю результат… до 10 минут, кредиты не тратятся"}
              {work === "abandon" && "Отказываюсь…"}
              {work === null && (action === "collect" ? "Забрать результат" : "Сгенерировать")}
            </button>
            {confirming && action === "generate" && (
              <div className="confirm price-box" role="status">
                <span>
                  Новая обложка: <strong>{formatCredits(price.credits)} кр.</strong>
                </span>
                <button
                  type="button"
                  disabled={work !== null}
                  onClick={() =>
                    void perform("generate", async () => show(await api.generateThumbnail(storyId, prompt)))
                  }
                >
                  Запустить
                </button>
                <button type="button" className="secondary" onClick={() => setPrice(null)}>
                  Отмена
                </button>
              </div>
            )}
            {action === "collect" && (
              <div className="muted small">
                Генерация уже оплачена. Если результат не приходит, можно{" "}
                <button type="button" className="linklike" disabled={work !== null} onClick={() => setAbandonAsked(true)}>
                  отказаться и сгенерировать заново
                </button>
              </div>
            )}
            {abandonAsked && action === "collect" && (
              <div className="confirm danger-box" role="status">
                <span>Оплаченный результат пропадёт, и следующая генерация будет оплачена заново.</span>
                <button
                  type="button"
                  className="destructive"
                  disabled={work !== null}
                  onClick={() => void perform("abandon", async () => show(await api.abandonThumbnail(storyId)))}
                >
                  Отказаться
                </button>
                <button type="button" className="secondary" onClick={() => setAbandonAsked(false)}>
                  Отмена
                </button>
              </div>
            )}
          </>
        )}
        <label>
          Текст
          <input
            value={settings.text}
            maxLength={100}
            onChange={(e) => change({ text: e.target.value, text_edited: true })}
          />
        </label>
        <fieldset className="youtube-question">
          <legend>Стиль</legend>
          {STYLES.map(([value, label]) => (
            <label key={value}>
              <input
                type="radio"
                name="thumbnail-style"
                checked={settings.style === value}
                onChange={() => change({ style: value })}
              />
              {label}
            </label>
          ))}
        </fieldset>
      </fieldset>
      {error && <p className="error">{error}</p>}
      {saveError && hasPicture && <p className="error">Обложка не сохранена. {saveError}</p>}
    </section>
  );
}
