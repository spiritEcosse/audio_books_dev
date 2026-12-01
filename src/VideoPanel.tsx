import { convertFileSrc } from "@tauri-apps/api/core";
import { useState } from "react";
import { api, type MediaInfo, type Scene } from "./api";
import { BusyButton } from "./BusyButton";
import { ExportProgress } from "./ExportProgress";
import { findAsset, type MediaBusy, type MediaChange } from "./mediaCost";
import { groupProblems, sceneReadiness } from "./sceneCards";

interface Props {
  media: MediaInfo;
  scenes: readonly Scene[];
  disabled: boolean;
  busy: readonly MediaBusy[];
  onChange: MediaChange;
  onOpenScene: (id: number) => void;
}

/** The video tab: the exported video, the scenes on a timeline and what the 4K export still needs. */
export function VideoPanel({ media, scenes, disabled, busy, onChange, onOpenScene }: Props) {
  const [pickedId, setPickedId] = useState<number | null>(null);
  const locked = disabled || busy.length > 0;
  const picked = scenes.find((scene) => scene.id === pickedId) ?? scenes[0];
  const toUpscale = media.assets.filter(
    (a) => a.kind === "image" && a.status === "ready" && a.file_path !== null && a.upscaled === null,
  ).length;
  const blocked = scenes.length === 0 || scenes.some((scene) => sceneReadiness(media, scene.position).blocked);
  const problems = groupProblems(media, scenes);
  const thumb = (position: number) => findAsset(media, position, "image")?.file_path;
  const pickedProblems = picked ? sceneReadiness(media, picked.position).problems : [];

  return (
    <div className="columns">
      <section className="column wide" aria-label="Просмотр">
        {media.video ? (
          <video className="screen" controls preload="metadata" src={convertFileSrc(media.video)} />
        ) : (
          <div className="screen empty">Видео пока нет.</div>
        )}
        <div className="timeline" role="group" aria-label="Сцены на шкале времени">
          {scenes.map((scene) => {
            const state = sceneReadiness(media, scene.position);
            const path = thumb(scene.position);
            const hint = `Сцена ${scene.position + 1}${state.problems.length > 0 ? `: ${state.problems.join(", ")}` : ""}`;
            return (
              <button
                key={scene.id}
                type="button"
                className={`${state.blocked ? "blocked" : ""}${scene.id === picked?.id ? " picked" : ""}`}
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
        <section className="panel" aria-label="Финальное видео">
          <div className="row">
            <strong>Финал 4K</strong>
            <span className="muted small">3840×2160, для YouTube</span>
          </div>
          <span className="small">
            Долго, но бесплатно: зум или панорама на каждой сцене, озвучка, плавные переходы. Соберёт видео и
            субтитры.
          </span>
          <span className={`small ${problems ? "warning" : "success"}`} role="status">
            {scenes.length === 0 ? "Сцен пока нет." : problems ? `Сцены: ${problems}` : "✓ Для 4K всё есть"}
          </span>
          <BusyButton
            className="outline"
            busy={busy}
            tag="panel:upscale"
            disabled={locked || toUpscale === 0}
            title="Upscayl + ffmpeg: бесплатно, локально, около 25 секунд на картинку. Файлы лежат рядом с оригиналами"
            onClick={() =>
              onChange(() => api.upscaleImages(media.story_id), {
                key: "panel:upscale",
                label: "Улучшаю до 4K… около 25 секунд на картинку",
              })
            }
          >
            Увеличить картинки до 4K ({toUpscale})
          </BusyButton>
          <ExportProgress storyId={media.story_id} active={busy.some((op) => op.key === "panel:export")} />
          <BusyButton
            busy={busy}
            tag="panel:export"
            disabled={locked || blocked}
            title={blocked ? "Нужны готовые картинки и озвучка для всех сцен" : undefined}
            onClick={() =>
              onChange(() => api.exportVideo(media.story_id), { key: "panel:export", label: "Собираю видео 4K…" })
            }
          >
            {media.video ? "Пересобрать 4K" : "Собрать видео 4K"}
          </BusyButton>
        </section>
      </div>
    </div>
  );
}
