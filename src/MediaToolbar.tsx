import { useState } from "react";
import { api, type MediaInfo, type Scene } from "./api";
import { BusyButton } from "./BusyButton";
import { Characters } from "./Characters";
import { findAsset, type MediaBusy, type MediaChange, formatCredits, summarize } from "./mediaCost";
import { VoiceSamples } from "./VoiceSamples";

interface Props {
  media: MediaInfo;
  scenes: readonly Scene[];
  disabled: boolean;
  busy: readonly MediaBusy[];
  showTags: boolean;
  /** The key of the run over several scenes, which this toolbar starts. */
  runTag: string;
  onShowTags: (show: boolean) => void;
  onRunAll: () => void;
  onChange: MediaChange;
}

/** The story-wide media controls above the scene cards: run everything, voice, image model and characters. */
export function MediaToolbar(props: Props) {
  const { media, scenes, busy, onChange } = props;
  const [libraryOpen, setLibraryOpen] = useState(false);
  const [menuOpen, setMenuOpen] = useState(false);
  const locked = props.disabled || busy.length > 0;
  const { missing, queued, queuedExact } = summarize(media, scenes);
  const unpriced = media.assets.filter(
    (a) => a.status === "requested" && !a.in_progress && a.estimate_credits == null,
  );
  const estimateAll = () =>
    api.estimateAudioQueue(media.story_id).then(() => api.estimateImageQueue(media.story_id));
  const count = (kind: "image" | "audio") =>
    scenes.filter((scene) => findAsset(media, scene.position, kind)?.status === "ready").length;
  const voice = media.voices.find((v) => v.id === media.voice_id);

  const menuItem = (key: string, label: string, hint: string, off: boolean, action: () => Promise<MediaInfo>, running: string) => (
    <button
      type="button"
      role="menuitem"
      disabled={locked || off}
      onClick={() => {
        setMenuOpen(false);
        onChange(action, { key, label: running });
      }}
    >
      <strong>{label}</strong>
      <span>{hint}</span>
    </button>
  );

  return (
    <>
      <div className="bar">
        <button
          type="button"
          className="secondary"
          aria-expanded={libraryOpen}
          onClick={() => setLibraryOpen((open) => !open)}
        >
          {libraryOpen ? "▾" : "▸"} Персонажи · {media.characters.length}
        </button>
        <span className="muted small">
          Сцен: {scenes.length} · картинки {count("image")}/{scenes.length} · озвучка {count("audio")}/{scenes.length}
        </span>
        <span className="muted small">
          Не создано: {missing.items} (≈{formatCredits(missing.credits)} кр.) · в очереди: {queued.items} (
          {queuedExact || queued.items === 0 ? "" : "≈"}
          {formatCredits(queued.credits)} кр.)
        </span>
        <span className="spacer" />
        <label className="check">
          <input type="checkbox" checked={props.showTags} onChange={(e) => props.onShowTags(e.target.checked)} />
          Теги
        </label>
        <span className="run-split">
          <BusyButton
            busy={busy}
            tag={props.runTag}
            disabled={locked}
            title="Ставит в очередь недостающие картинки и озвучку всех сцен и показывает общую цену. Кредиты тратятся только после «Сгенерировать»"
            onClick={props.onRunAll}
          >
            Сделать всё
          </BusyButton>
          <button
            type="button"
            className="run-split-toggle"
            aria-label="Другие действия"
            aria-expanded={menuOpen}
            onClick={() => setMenuOpen((open) => !open)}
          >
            ▾
          </button>
          {menuOpen && (
            <div className="run-menu" role="menu">
              {menuItem(
                "panel:request",
                "Поставить в очередь всё недостающее",
                "Ничего не тратит",
                missing.items === 0,
                () => api.requestMissingAssets(media.story_id),
                "Ставлю в очередь…",
              )}
              {menuItem(
                "panel:estimate",
                `Измерить точные цены${unpriced.length > 0 ? ` (${unpriced.length})` : ""}`,
                "Для того, что в очереди. Бесплатно",
                unpriced.length === 0,
                estimateAll,
                "Измеряю цены…",
              )}
              {menuItem(
                "panel:cancel",
                "Очистить очередь",
                "Оплаченные генерации остаются",
                queued.items === 0,
                () => api.cancelQueue(media.story_id),
                "Очищаю очередь…",
              )}
              {menuItem(
                "panel:refresh",
                "Обновить",
                "Перечитать состояние файлов",
                false,
                () => api.getMedia(media.story_id),
                "Обновляю…",
              )}
            </div>
          )}
        </span>
      </div>
      <div className="bar">
        <label className="inline">
          Голос
          <select
            value={media.voice_id}
            disabled={locked}
            onChange={(e) => onChange(() => api.setVoice(media.story_id, e.target.value))}
          >
            {media.voices.map((option) => (
              <option key={option.id} value={option.id}>
                {option.label}
              </option>
            ))}
          </select>
        </label>
        <span className="small voice-about">{voice?.description}</span>
        {voice && <audio className="voice-preview" controls preload="none" src={voice.preview_url} />}
        <VoiceSamples voices={media.voices} />
        <label className="inline">
          Картинки
          <select
            value={media.image_model}
            disabled={locked}
            onChange={(e) => onChange(() => api.setImageModel(media.story_id, e.target.value))}
          >
            {media.image_models.map((model) => (
              <option key={model.id} value={model.id}>
                {model.label} · ≈{formatCredits(model.credits)} кр.
              </option>
            ))}
          </select>
        </label>
      </div>
      <div className={`collapse library${libraryOpen ? " open" : ""}`}>
        <div>
          <div className="library-body">
            <Characters media={media} disabled={locked} onChange={onChange} />
            <p className="muted small">
              Образец стиля — картинка первой сцены, у которой есть картинка или промпт (пока нет персонажей); остальные
              сцены берут её и свой референс. Цены — оценка на{" "}
              {media.prices_measured_on}, озвучка ≈{media.speech_credits_per_char} кр. за символ. Файлы:{" "}
              {media.media_dir}
            </p>
          </div>
        </div>
      </div>
    </>
  );
}
