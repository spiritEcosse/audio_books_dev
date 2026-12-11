import type { MusicTrack, MusicVolume } from "./api";

/** Mirrors `music::MAX_TRACK_BYTES` in the backend. */
export const MAX_TRACK_BYTES = 50 * 1024 * 1024;

/** Why a picked file cannot be added, judged before it is read into memory; null when it can. */
export function trackSizeError(bytes: number): string | null {
  if (bytes === 0) return "Файл пустой.";
  return bytes > MAX_TRACK_BYTES ? "Файл больше 50 МБ." : null;
}

export const VOLUME_OPTIONS: ReadonlyArray<readonly [MusicVolume, string]> = [
  ["quiet", "Тихо"],
  ["medium", "Средне"],
  ["loud", "Громче"],
];

/** A track length as m:ss; a dash when it is unknown. */
export function formatLength(seconds: number | null): string {
  if (seconds === null) return "—";
  const total = Math.round(seconds);
  return `${Math.floor(total / 60)}:${String(total % 60).padStart(2, "0")}`;
}

/** The track to play: none once the dialog is closed or the track is gone. */
export function audibleTrack(
  tracks: readonly MusicTrack[],
  playingId: string | null,
  visible: boolean,
): MusicTrack | undefined {
  return visible ? tracks.find((track) => track.id === playingId) : undefined;
}
