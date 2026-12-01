const AUDIO_TAG = /(\[[^\]]*\])/;

import { withoutAudioTags } from "./sceneCards";

/** Narration text with audio tags like [softly] rendered dimmed so the spoken words stay readable. */
export function NarrationText({ text, showTags }: { text: string; showTags: boolean }) {
  if (!showTags) return <p className="narration">{withoutAudioTags(text)}</p>;
  return (
    <p className="narration">
      {text.split(AUDIO_TAG).map((part, index) =>
        AUDIO_TAG.test(part) ? (
          <span key={index} className="audio-tag">{part}</span>
        ) : (
          part
        ),
      )}
    </p>
  );
}
