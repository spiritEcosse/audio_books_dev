import { useState } from "react";
import type { Voice } from "./api";

/** Listening to any voice without making it the story's narrator. Sits in a wrapping bar. */
export function VoiceSamples({ voices }: { voices: readonly Voice[] }) {
  const [open, setOpen] = useState(false);
  const [heardId, setHeardId] = useState<string | null>(null);
  const heard = voices.find((voice) => voice.id === heardId);
  return (
    <>
      <button
        type="button"
        className="secondary"
        aria-expanded={open}
        onClick={() => {
          setOpen((shown) => !shown);
          setHeardId(null);
        }}
      >
        {open ? "▾" : "▸"} Прослушать голоса
      </button>
      {open && (
        <div className="voice-samples" role="group" aria-label="Образцы голосов">
          <p className="muted small">Прослушивание не меняет голос истории и ничего не тратит.</p>
          <div className="voice-list">
            {voices.map((voice) => (
              <button
                key={voice.id}
                type="button"
                className="secondary"
                aria-pressed={voice.id === heardId}
                title={voice.description}
                onClick={() => setHeardId(voice.id)}
              >
                ▶ {voice.label}
              </button>
            ))}
          </div>
          {heard && (
            <div className="row">
              {/* Keyed, so that another voice starts from the beginning. */}
              <audio key={heard.id} className="voice-preview" controls autoPlay src={heard.preview_url} />
              <span className="small grow">
                {heard.label}: {heard.description}
              </span>
            </div>
          )}
        </div>
      )}
    </>
  );
}
