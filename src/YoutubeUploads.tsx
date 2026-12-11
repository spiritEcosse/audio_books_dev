import { openUrl } from "@tauri-apps/plugin-opener";
import type { YoutubeChannel, YoutubeChannelUpload } from "./api";
import { needsVerification, visibilityText } from "./youtubeForm";

interface Props {
  uploads: readonly YoutubeChannelUpload[];
  channels: readonly YoutubeChannel[];
  busy: boolean;
  onRetryCaptions: (channelId: string) => void;
  onRetryThumbnail: (channelId: string) => void;
}

const VERIFY_URL = "https://www.youtube.com/verify";

function UploadResult(props: {
  upload: YoutubeChannelUpload;
  channel: YoutubeChannel | undefined;
  busy: boolean;
  onRetryCaptions: () => void;
  onRetryThumbnail: () => void;
}) {
  const { upload, channel } = props;
  const open = (url: string) => void openUrl(url);
  const name = channel ? `Канал «${channel.title}»` : "Отключённый канал";
  return (
    <div className="youtube-result">
      {upload.unfinished && (
        <p>{name}: загрузка не закончена, «Загрузить» на этот канал продолжит с того же места.</p>
      )}
      {upload.video_id && (
        <>
          <p>
            <strong>
              {name} ({upload.resolution}):
            </strong>{" "}
            {visibilityText(upload.privacy, upload.publish_at)}
          </p>
          <div className="media-actions">
            <button type="button" onClick={() => open(`https://youtu.be/${upload.video_id}`)}>
              Открыть видео
            </button>
            <button
              type="button"
              onClick={() => open(`https://studio.youtube.com/video/${upload.video_id}/edit`)}
            >
              Открыть в Studio
            </button>
          </div>
          {upload.subtitles === "uploaded" && <p>Субтитры загружены.</p>}
          {upload.subtitles === "pending" && (
            <p className="error">
              Субтитры не загружены. {upload.captions_error}{" "}
              <button type="button" disabled={props.busy || !channel?.connected} onClick={props.onRetryCaptions}>
                Повторить только субтитры
              </button>
            </p>
          )}
          {upload.thumbnail === "uploaded" && <p>Обложка загружена.</p>}
          {upload.thumbnail === "pending" && (
            <p className="error">
              Обложка не загружена. {upload.thumbnail_error}{" "}
              {needsVerification(upload.thumbnail_error) && (
                <button type="button" className="linklike" onClick={() => open(VERIFY_URL)}>
                  Подтвердить канал
                </button>
              )}{" "}
              <button type="button" disabled={props.busy || !channel?.connected} onClick={props.onRetryThumbnail}>
                Повторить только обложку
              </button>
            </p>
          )}
        </>
      )}
    </div>
  );
}

/** What has been uploaded from this story, channel by channel. */
export function YoutubeUploads({ uploads, channels, busy, onRetryCaptions, onRetryThumbnail }: Props) {
  return uploads.map((upload) => (
    <UploadResult
      key={upload.channel_id}
      upload={upload}
      channel={channels.find((channel) => channel.id === upload.channel_id)}
      busy={busy}
      onRetryCaptions={() => onRetryCaptions(upload.channel_id)}
      onRetryThumbnail={() => onRetryThumbnail(upload.channel_id)}
    />
  ));
}
