import { convertFileSrc } from "@tauri-apps/api/core";
import { versionedUrl } from "./videoFiles";

/** The player URL of an exported video. */
export const videoSrc = (path: string) => versionedUrl(path, convertFileSrc(path));
