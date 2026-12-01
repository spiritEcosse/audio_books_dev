import { convertFileSrc } from "@tauri-apps/api/core";
import type { AssetKind, MediaInfo, Scene } from "./api";
import { findAsset, type MediaBusy, type MediaChange } from "./mediaCost";
import type { RangeMode } from "./rangeRun";
import { assetMark, cardProgress, withoutAudioTags } from "./sceneCards";
import { AssetRow, CharacterRow, ReferenceRow } from "./SceneMedia";
import { NarrationText } from "./sceneText";

interface Props {
  storyId: number;
  scene: Scene;
  scenes: readonly Scene[];
  /** null while the "Сцены" switch is off: the card then shows only the text. */
  media: MediaInfo | null;
  open: boolean;
  showTags: boolean;
  disabled: boolean;
  busy: readonly MediaBusy[];
  onToggle: () => void;
  onMediaChange: MediaChange;
  onRange: (kind: AssetKind, mode: RangeMode, position: number) => void;
}

const KIND_CHIP: Record<AssetKind, string> = { image: "Картинка", audio: "Озвучка" };

function Chip({ media, position, kind, busy }: { media: MediaInfo; position: number; kind: AssetKind; busy: readonly MediaBusy[] }) {
  const running = busy.some((op) => op.key === `${kind}:${position}`);
  const { tone, mark } = assetMark(findAsset(media, position, kind), running);
  return (
    <span className={`chip ${tone}`}>
      {KIND_CHIP[kind]} {mark}
    </span>
  );
}

export function SceneCard(props: Props) {
  const { scene, media, open, showTags, busy } = props;
  const progress = media ? cardProgress(media, scene.position, busy) : null;
  const image = media ? findAsset(media, scene.position, "image") : undefined;
  const mediaProps = media && {
    storyId: props.storyId,
    scene,
    media,
    scenes: props.scenes,
    disabled: props.disabled,
    busy,
    onChange: props.onMediaChange,
    onRange: props.onRange,
  };
  const barClass = progress ? `${progress.tone}${progress.running ? " running" : ""}` : "";
  return (
    <li className={`card${open ? " open" : ""}`} data-scene={scene.id}>
      {progress && (
        <>
          <div className={`card-fill ${barClass}`} style={{ width: `${progress.percent}%` }} aria-hidden="true" />
          <div className="card-strip" aria-hidden="true">
            <div className={barClass} style={{ width: `${progress.running ? 100 : progress.percent}%` }} />
          </div>
        </>
      )}
      <button type="button" className="card-head" aria-expanded={open} onClick={props.onToggle}>
        <span className="card-number">{scene.position + 1}</span>
        {media && (
          <span className="card-thumb">
            {image?.file_path ? <img src={convertFileSrc(image.file_path)} alt="" /> : "нет"}
          </span>
        )}
        <span className="card-title">
          <strong>Сцена {scene.position + 1}</strong>
          {!open && <span className="card-teaser">{withoutAudioTags(scene.text)}</span>}
        </span>
        {media && progress && (
          <>
            <span className="card-percent">{progress.percent}%</span>
            <Chip media={media} position={scene.position} kind="image" busy={busy} />
            <Chip media={media} position={scene.position} kind="audio" busy={busy} />
          </>
        )}
      </button>
      <div className="collapse">
        <div>
          <div className="card-body">
            <section className="card-column" aria-label="Текст сцены">
              <NarrationText text={scene.text} showTags={showTags} />
              {mediaProps && (
                <>
                  <span className="label">Промпт картинки</span>
                  <p className="prompt" lang="en">{scene.image_prompt}</p>
                  <div className="box">
                    <AssetRow {...mediaProps} kind="audio" />
                  </div>
                </>
              )}
            </section>
            {mediaProps && (
              <section className="card-column image-column" aria-label="Картинка сцены">
                <AssetRow {...mediaProps} kind="image" />
                <CharacterRow {...mediaProps} />
                <ReferenceRow {...mediaProps} />
              </section>
            )}
          </div>
        </div>
      </div>
    </li>
  );
}
