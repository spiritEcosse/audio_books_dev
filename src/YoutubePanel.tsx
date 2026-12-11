import { listen } from "@tauri-apps/api/event";
import { useCallback, useEffect, useRef, useState } from "react";
import {
  api,
  type YoutubeChannels,
  type YoutubeForm,
  type YoutubeInfo,
  type YoutubeProgress,
} from "./api";
import { ChannelBadge } from "./ChannelBadge";
import { ThumbnailPanel } from "./ThumbnailPanel";
import { Autosave } from "./thumbnailSave";
import { videoSrc } from "./videoSrc";
import { YoutubeFields } from "./YoutubeFields";
import { blockers, percentLabel, selectedChannel } from "./youtubeForm";
import { YoutubeUploads } from "./YoutubeUploads";

const EVENT = "youtube-progress";
const SAVE_DELAY_MS = 500;
/** How often to look at an upload that was started before the panel was opened. */
const POLL_MS = 3000;
/** How stale "now" may be when checking a scheduled time; the backend checks it again. */
const CLOCK_MS = 30_000;

type Work = "draft" | "upload" | "captions" | "thumbnail";

interface Props {
  storyId: number;
  /** Changes when the exported videos change, to look again. */
  videosKey: string;
  /** Changes when the pictures a thumbnail can be made from change. */
  imagesKey: string;
  /** Told when an upload starts or moves, so the tab can show it while another one is open. */
  onProgress: (label: string | null) => void;
  /** Changes when the settings were open, where channels come and go. */
  channelsKey: number;
  onOpenSettings: () => void;
}

/** Choose a channel, fill in the form and upload an exported video. */
export function YoutubePanel({ storyId, videosKey, imagesKey, channelsKey, onOpenSettings, onProgress }: Props) {
  const [info, setInfo] = useState<YoutubeInfo | null>(null);
  const [list, setList] = useState<YoutubeChannels | null>(null);
  const [form, setForm] = useState<YoutubeForm | null>(null);
  const [work, setWork] = useState<Work | null>(null);
  const [percent, setPercent] = useState(0);
  /** The channel a second upload was confirmed for. */
  const [againFor, setAgainFor] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const edited = useRef(false);
  const [thumbnailSave] = useState(() => new Autosave(SAVE_DELAY_MS));
  const [now, setNow] = useState(() => Date.now() / 1000);

  useEffect(() => {
    const timer = setInterval(() => setNow(Date.now() / 1000), CLOCK_MS);
    return () => clearInterval(timer);
  }, []);

  const reload = useCallback(async () => {
    try {
      // First, because it carries an older single account over to its channel and that account's uploads with it.
      setList(await api.youtubeChannels());
      const next = await api.getYoutube(storyId);
      setInfo(next);
      // What the user is typing is not overwritten.
      setForm((current) => (edited.current && current ? current : next.form));
    } catch (err) {
      setError(String(err));
    }
  }, [storyId]);

  useEffect(() => {
    void reload();
  }, [reload, videosKey, channelsKey]);

  useEffect(() => {
    if (!form || !edited.current) return;
    const timer = setTimeout(() => {
      api.saveYoutubeForm(storyId, form).catch((err) => setError(String(err)));
    }, SAVE_DELAY_MS);
    return () => clearTimeout(timer);
  }, [form, storyId]);

  useEffect(() => {
    let stopped = false;
    let unlisten: (() => void) | undefined;
    listen<YoutubeProgress>(EVENT, ({ payload }) => {
      if (payload.story_id === storyId) setPercent(payload.percent);
    }).then((stop) => (stopped ? stop() : (unlisten = stop)));
    return () => {
      stopped = true;
      unlisten?.();
    };
  }, [storyId]);

  const progressLabel = work === "upload" || info?.uploading ? percentLabel(percent) : null;
  useEffect(() => onProgress(progressLabel), [progressLabel, onProgress]);

  const uploadingElsewhere = Boolean(info?.uploading) && work !== "upload";
  useEffect(() => {
    if (!uploadingElsewhere) return;
    const timer = setInterval(() => void reload(), POLL_MS);
    return () => clearInterval(timer);
  }, [uploadingElsewhere, reload]);

  const perform = async (kind: Work, action: () => Promise<unknown>) => {
    setWork(kind);
    setError(null);
    try {
      await action();
    } catch (err) {
      setError(String(err));
    } finally {
      setWork(null);
      await reload();
    }
  };

  if (!info || !form || !list) return error ? <p className="error">{error}</p> : null;

  const change = (changes: Partial<YoutubeForm>) => {
    edited.current = true;
    setForm((current) => current && { ...current, ...changes });
  };
  const hasVideo = info.video !== null;
  const uploading = work === "upload" || info.uploading;
  const channel = selectedChannel(list.channels, form.channel_id);
  const previous = info.uploads.find((upload) => upload.channel_id === channel?.id);
  const again = channel !== null && againFor === channel.id;
  const reasons = blockers(form, {
    channel,
    hasChannels: list.channels.length > 0,
    hasVideo,
    alreadyUploaded: previous?.already_uploaded ?? false,
    confirmedAgain: again,
    now,
  });

  const draft = () =>
    perform("draft", async () => change(await api.draftYoutube(storyId)));
  const upload = () =>
    perform("upload", async () => {
      if (!hasVideo || !channel) return;
      setPercent(0);
      const chosenForm = { ...form, channel_id: channel.id };
      change(chosenForm);
      // What the preview shows is what has to be on disk.
      await thumbnailSave.flush();
      await api.uploadYoutube(storyId, chosenForm, again);
      setAgainFor(null);
    });

  return (
    <div className="columns youtube">
      <section className="column wide panel" aria-label="Описание видео">
        <div className="row">
          <strong className="grow">Что увидят зрители</strong>
          <button
            type="button"
            className="outline"
            title="Заменит название, описание и теги"
            disabled={work !== null || uploading}
            onClick={() => void draft()}
          >
            {work === "draft" ? "Claude пишет…" : "✦ Черновик от Claude"}
          </button>
        </div>
        <YoutubeFields form={form} disabled={uploading || work === "draft"} onChange={change} />
      </section>
      <div className="column">
        <section className="panel" aria-label="Что загружается">
          {info.video ? (
            <video key={videoSrc(info.video)} className="screen" controls preload="metadata" src={videoSrc(info.video)} />
          ) : (
            <div className="screen empty">Видео 4K ещё не собрано</div>
          )}
          {list.warning && <p className="error">{list.warning}</p>}
          {list.channels.length === 0 ? (
            <div className="row">
              <span className="grow">Нет подключённых каналов.</span>
              <button type="button" className="secondary" onClick={onOpenSettings}>
                Открыть настройки
              </button>
            </div>
          ) : (
            <>
              <label className="inline">
                Канал
                <select
                  value={channel?.id ?? ""}
                  disabled={uploading}
                  onChange={(e) => change({ channel_id: e.target.value })}
                >
                  {!channel && <option value="">выберите канал</option>}
                  {list.channels.map((option) => (
                    <option key={option.id} value={option.id}>
                      {option.title}
                      {option.connected ? "" : " (вход истёк)"}
                    </option>
                  ))}
                </select>
              </label>
              <div className="row">
                <span className="grow">{channel && <ChannelBadge channel={channel} />}</span>
                <button type="button" className="secondary" onClick={onOpenSettings}>
                  Настройки каналов
                </button>
              </div>
            </>
          )}
        </section>
        <ThumbnailPanel
          storyId={storyId}
          title={form.title}
          imagesKey={imagesKey}
          autosave={thumbnailSave}
          locked={uploading}
        />
        <section className="panel" aria-label="Загрузка">
          {channel && previous?.already_uploaded && !uploading && (
            <label className="check">
              <input
                type="checkbox"
                checked={again}
                onChange={(e) => setAgainFor(e.target.checked ? channel.id : null)}
              />
              Эта история уже есть на канале «{channel.title}». Загрузить ещё одно видео.
            </label>
          )}
          {uploading ? (
            <div className="export-progress" role="status">
              <progress max={100} value={percent} />
              <span>Загрузка на YouTube · {percentLabel(percent)}</span>
              <button type="button" className="secondary" onClick={() => void api.cancelYoutubeUpload()}>
                Отменить загрузку
              </button>
            </div>
          ) : (
            <>
              {reasons.length > 0 && (
                <div className="small warning" role="status">
                  <span className="muted">Чтобы загрузить:</span>
                  <ul className="reasons">
                    {reasons.map((reason) => (
                      <li key={reason}>{reason}</li>
                    ))}
                  </ul>
                </div>
              )}
              <button type="button" disabled={work !== null || reasons.length > 0} onClick={() => void upload()}>
                Загрузить{hasVideo ? " 4K" : ""}
                {channel ? ` на канал «${channel.title}»` : " на YouTube"}
              </button>
            </>
          )}
          {error && <p className="error">{error}</p>}
          {!uploading && (
            <YoutubeUploads
              uploads={info.uploads}
              channels={list.channels}
              busy={work !== null}
              onRetryCaptions={(id) => void perform("captions", () => api.retryYoutubeCaptions(storyId, id))}
              onRetryThumbnail={(id) => void perform("thumbnail", () => api.retryYoutubeThumbnail(storyId, id))}
            />
          )}
        </section>
      </div>
    </div>
  );
}
