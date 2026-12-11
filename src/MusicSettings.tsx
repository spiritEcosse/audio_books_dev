import { convertFileSrc } from "@tauri-apps/api/core";
import { useEffect, useRef, useState } from "react";
import { api, type MusicSettings as Music, type MusicTrack } from "./api";
import { audibleTrack, formatLength, trackSizeError, VOLUME_OPTIONS } from "./musicRules";
import { readBytes } from "./SceneMedia";

interface Props {
  /** The view stays mounted when left, so playback has to be stopped. */
  visible: boolean;
}

/** The background music of the exported videos: the tracks, the one in use and its volume. */
export function MusicSettings({ visible }: Props) {
  const [music, setMusic] = useState<Music | null>(null);
  const [busy, setBusy] = useState(false);
  const [adding, setAdding] = useState(false);
  const [playingId, setPlayingId] = useState<string | null>(null);
  /** The track whose removal waits for a confirmation. */
  const [askedId, setAskedId] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  /** True until the list asked for on this opening has arrived. */
  const [loading, setLoading] = useState(true);
  const fileInput = useRef<HTMLInputElement>(null);
  /** Changes started and finished, to tell whether a loaded list may be older than one of them. */
  const changes = useRef({ started: 0, finished: 0 });

  useEffect(() => {
    if (!visible) return;
    let closed = false;
    const { started, finished } = changes.current;
    // A change under way or made meanwhile brings a newer list than this answer.
    const outdated = () => closed || started !== finished || started !== changes.current.started;
    api
      .listMusic()
      .then(
        (loaded) => {
          if (outdated()) return;
          setMusic(loaded);
          setError(null);
        },
        (err: unknown) => {
          if (!outdated()) setError(String(err));
        },
      )
      .finally(() => {
        if (!closed) setLoading(false);
      });
    // Closing the dialog: nothing resumes when it is opened again.
    return () => {
      closed = true;
      setLoading(true);
      setPlayingId(null);
      setAskedId(null);
    };
  }, [visible]);

  const perform = async (action: () => Promise<Music>) => {
    changes.current.started += 1;
    setBusy(true);
    setError(null);
    try {
      setMusic(await action());
    } catch (err) {
      setError(String(err));
    } finally {
      changes.current.finished += 1;
      setBusy(false);
    }
  };

  const add = async (file: File) => {
    const refusal = trackSizeError(file.size);
    if (refusal !== null) {
      setError(refusal);
      return;
    }
    setAdding(true);
    await perform(async () => api.addMusicTrack(file.name, await readBytes(file)));
    setAdding(false);
  };

  const remove = (track: MusicTrack) => {
    setAskedId(null);
    if (playingId === track.id) setPlayingId(null);
    void perform(() => api.removeMusicTrack(track.id));
  };

  const locked = busy || loading;
  const playing = audibleTrack(music?.tracks ?? [], playingId, visible);

  return (
    <section className="app-settings" hidden={!visible}>
      <h2>Фоновая музыка</h2>
      <p className="muted small">
        Звучит тихо под озвучкой во всех собранных видео. Права на музыку в монетизируемых видео проверяете вы.
      </p>
      {music && (
        <>
          <fieldset className="music-tracks" aria-label="Трек">
            <div className="track">
              <label>
                <input
                  type="radio"
                  name="music-track"
                  disabled={locked}
                  checked={music.selected === null}
                  onChange={() => void perform(() => api.selectMusicTrack(null))}
                />
                Без музыки
              </label>
            </div>
            {music.tracks.map((track) => (
              <div className="track" key={track.id}>
                <label>
                  <input
                    type="radio"
                    name="music-track"
                    disabled={locked}
                    checked={music.selected === track.id}
                    onChange={() => void perform(() => api.selectMusicTrack(track.id))}
                  />
                  {track.name}
                </label>
                <span className="muted small">{formatLength(track.seconds)}</span>
                <button
                  type="button"
                  className="secondary"
                  disabled={locked && playing !== track}
                  aria-label={`${playing === track ? "Остановить" : "Прослушать"} «${track.name}»`}
                  onClick={() => {
                    setError(null);
                    setPlayingId(playing === track ? null : track.id);
                  }}
                >
                  {playing === track ? "■" : "▶"}
                </button>
                <button
                  type="button"
                  className="ghost"
                  disabled={locked}
                  title="Удалить трек"
                  aria-label={`Удалить «${track.name}»`}
                  onClick={() => setAskedId(track.id)}
                >
                  ×
                </button>
                {askedId === track.id && (
                  <div className="confirm danger-box" role="status">
                    <span>Удалить трек?</span>
                    <button type="button" className="destructive" disabled={locked} onClick={() => remove(track)}>
                      Удалить
                    </button>
                    <button type="button" className="secondary" onClick={() => setAskedId(null)}>
                      Отмена
                    </button>
                  </div>
                )}
              </div>
            ))}
          </fieldset>
          <input
            ref={fileInput}
            type="file"
            accept="audio/*"
            hidden
            onChange={(e) => {
              const file = e.target.files?.[0];
              e.target.value = "";
              if (file) void add(file);
            }}
          />
          <button type="button" disabled={locked} aria-busy={adding} onClick={() => fileInput.current?.click()}>
            {adding ? "Добавляю…" : "+ Добавить файл"}
          </button>
          <fieldset className="youtube-question" disabled={locked}>
            <legend>Громкость</legend>
            {VOLUME_OPTIONS.map(([value, label]) => (
              <label key={value}>
                <input
                  type="radio"
                  name="music-volume"
                  checked={music.volume === value}
                  onChange={() => void perform(() => api.setMusicVolume(value))}
                />
                {label}
              </label>
            ))}
          </fieldset>
        </>
      )}
      {/* Removing the element stops the sound. */}
      {playing && (
        <audio
          key={playing.id}
          autoPlay
          src={convertFileSrc(playing.path)}
          onEnded={() => setPlayingId(null)}
          onError={() => {
            setPlayingId(null);
            setError("Не удалось проиграть файл.");
          }}
        />
      )}
      {error && <p className="error">{error}</p>}
    </section>
  );
}
