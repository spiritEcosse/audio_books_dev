import { convertFileSrc } from "@tauri-apps/api/core";
import { useState } from "react";
import { api, type ExportQuality, type MediaInfo, type Scene } from "./api";
import { BusyButton } from "./BusyButton";
import { ExportProgress } from "./ExportProgress";
import { findAsset, type MediaBusy, type MediaChange } from "./mediaCost";
import { groupProblems, sceneReadiness } from "./sceneCards";
import { markRebuilt, shownVideo } from "./videoFiles";
import { videoSrc } from "./videoSrc";

interface Props {
  media: MediaInfo;
  scenes: readonly Scene[];
  disabled: boolean;
  busy: readonly MediaBusy[];
  onChange: MediaChange;
  onOpenScene: (id: number) => void;
}

const EXPORTS = {
  draft: {
    tag: "panel:export-draft",
    label: "Собираю черновик…",
    ready: "✓ Для черновика всё есть",
    blockedTitle: "Нужны картинка и озвучка в каждой сцене",
  },
  final: {
    tag: "panel:export-final",
    label: "Собираю видео 4K…",
    ready: "✓ Для 4K всё есть",
    blockedTitle: "Нужны картинка в 4K и актуальная озвучка в каждой сцене",
  },
} as const;

/** The video tab: the exported video, the scenes on a timeline and what each of the two exports still needs. */
export function VideoPanel({ media, scenes, disabled, busy, onChange, onOpenScene }: Props) {
  const [pickedId, setPickedId] = useState<number | null>(null);
  const locked = disabled || busy.length > 0;
  const picked = scenes.find((scene) => scene.id === pickedId) ?? scenes[0];
  const toUpscale = media.assets.filter(
    (a) => a.kind === "image" && a.status === "ready" && a.file_path !== null && a.upscaled === null,
  ).length;
  const thumb = (position: number) => findAsset(media, position, "image")?.file_path;
  const pickedProblems = picked ? sceneReadiness(media, picked.position).final : [];
  const shown = shownVideo(media);
  const src = shown && videoSrc(shown.path);
  // The panel's operations carry the story id: another story's run must not show here, though it still locks.
  const opKey = (tag: string) => `${tag}:${media.story_id}`;
  const upscaleKey = opKey("panel:upscale");
  const upscaling = busy.some((op) => op.key === upscaleKey);

  const exportVideo = (quality: ExportQuality) =>
    onChange(async () => {
      const info = await api.exportVideo(media.story_id, quality);
      // Also after a cancelled export, which leaves the old file: reloading that one does no harm.
      const path = quality === "draft" ? info.draft : info.video;
      if (path !== null) markRebuilt(path);
      return info;
    }, { key: opKey(EXPORTS[quality].tag), label: EXPORTS[quality].label, startedAt: Date.now() });

  /** The readiness line, the progress and the button of one of the two exports. */
  const exportControls = (quality: ExportQuality, exists: boolean, text: string, className?: string) => {
    const { tag, ready, blockedTitle } = EXPORTS[quality];
    const key = opKey(tag);
    const missing = groupProblems(media, scenes, quality);
    const blocked = scenes.length === 0 || missing !== "";
    return {
      status: (
        <span className={`small ${blocked ? "warning" : "success"}`} role="status">
          {scenes.length === 0 ? "Сцен пока нет." : missing ? `Не хватает (сцены): ${missing}` : ready}
        </span>
      ),
      action: (
        <>
          <ExportProgress storyId={media.story_id} quality={quality} startedAt={busy.find((op) => op.key === key)?.startedAt} />
          <BusyButton
            className={exists ? className : undefined}
            busy={busy}
            tag={key}
            disabled={locked || blocked}
            title={blocked ? blockedTitle : undefined}
            onClick={() => exportVideo(quality)}
          >
            {text}
          </BusyButton>
        </>
      ),
    };
  };
  const draft = exportControls(
    "draft",
    media.draft !== null,
    media.draft ? "Пересобрать черновик" : "Собрать черновик",
    "outline",
  );
  const final = exportControls("final", media.video !== null, media.video ? "Пересобрать 4K" : "Собрать видео 4K");

  return (
    <div className="columns">
      <section className="column wide" aria-label="Просмотр">
        {shown && src ? (
          <div className="player">
            <video key={src} className="screen" controls preload="metadata" src={src} />
            <span className="screen-badge">{shown.badge}</span>
          </div>
        ) : (
          <div className="screen empty">Видео пока нет.</div>
        )}
        <div className="timeline" role="group" aria-label="Сцены на шкале времени">
          {scenes.map((scene) => {
            const state = sceneReadiness(media, scene.position);
            const path = thumb(scene.position);
            const hint = `Сцена ${scene.position + 1}${state.final.length > 0 ? `: ${state.final.join(", ")}` : ""}`;
            return (
              <button
                key={scene.id}
                type="button"
                className={`${state.draft.length > 0 ? "blocked" : ""}${scene.id === picked?.id ? " picked" : ""}`}
                style={path ? { backgroundImage: `url("${convertFileSrc(path)}")` } : undefined}
                title={hint}
                aria-label={hint}
                aria-pressed={scene.id === picked?.id}
                onClick={() => setPickedId(scene.id)}
              >
                {scene.position + 1}
              </button>
            );
          })}
        </div>
        {picked && (
          <div className="row">
            <span className="muted small grow">
              Сцена {picked.position + 1} · {pickedProblems.length > 0 ? pickedProblems.join(", ") : "готова"}
            </span>
            <button type="button" className="secondary" onClick={() => onOpenScene(picked.id)}>
              Открыть сцену
            </button>
          </div>
        )}
      </section>
      <div className="column">
        <section className="panel" aria-label="Черновик">
          <div className="row">
            <strong>1 · Черновик</strong>
            <span className="muted small">640×360, низкое качество</span>
          </div>
          <span className="small">
            Быстро проверить порядок сцен, озвучку и переходы. Нужны картинка (как есть) и озвучка в каждой сцене. На
            YouTube не загружается.
          </span>
          {draft.status}
          {draft.action}
        </section>
        <section className="panel" aria-label="Финальное видео">
          <div className="row">
            <strong>2 · Финал 4K</strong>
            <span className="muted small">3840×2160, для YouTube</span>
          </div>
          <span className="small">
            Долго, но бесплатно. Нужны картинка в 4K и актуальная озвучка в каждой сцене. Соберёт видео и субтитры.
          </span>
          {final.status}
          {(toUpscale > 0 || upscaling) && (
            <BusyButton
              className="outline"
              busy={busy}
              tag={upscaleKey}
              disabled={locked}
              title="Upscayl + ffmpeg: бесплатно, локально, около 25 секунд на картинку. Файлы лежат рядом с оригиналами"
              onClick={() =>
                onChange(() => api.upscaleImages(media.story_id), {
                  key: upscaleKey,
                  label: "Улучшаю до 4K… около 25 секунд на картинку",
                })
              }
            >
              Увеличить картинки до 4K ({toUpscale})
            </BusyButton>
          )}
          {final.action}
        </section>
      </div>
    </div>
  );
}
