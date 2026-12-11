import type { ThumbnailStyle } from "./api";
import { type FittedText, type TextBox, THUMBNAIL_HEIGHT, THUMBNAIL_WIDTH, fitText } from "./thumbnailRules";

const FONT = "system-ui, sans-serif";
const MARGIN = 64;

const BOTTOM: TextBox = {
  width: THUMBNAIL_WIDTH - 2 * MARGIN,
  height: 230,
  maxSize: 104,
  minSize: 32,
  lineHeight: 1.15,
};
const LEFT: TextBox = {
  width: THUMBNAIL_WIDTH * 0.55 - MARGIN,
  height: THUMBNAIL_HEIGHT - 2 * MARGIN,
  maxSize: 148,
  minSize: 32,
  lineHeight: 1.1,
};

const font = (size: number) => `900 ${size}px ${FONT}`;

function fit(context: CanvasRenderingContext2D, text: string, box: TextBox): FittedText {
  return fitText(text, box, (line, size) => {
    context.font = font(size);
    return context.measureText(line).width;
  });
}

/** Draws the lines downwards from `top`, anchored at `x` as the context's `textAlign` says. */
function write(context: CanvasRenderingContext2D, text: FittedText, box: TextBox, x: number, top: number) {
  context.font = font(text.size);
  context.textBaseline = "middle";
  const step = text.size * box.lineHeight;
  text.lines.forEach((line, index) => context.fillText(line, x, top + step * (index + 0.5)));
}

/** The picture fills the frame (cropped at the centre), with the title on top of it. */
export function drawThumbnail(canvas: HTMLCanvasElement, image: HTMLImageElement, text: string, style: ThumbnailStyle) {
  canvas.width = THUMBNAIL_WIDTH;
  canvas.height = THUMBNAIL_HEIGHT;
  const context = canvas.getContext("2d");
  if (!context) throw new Error("Canvas недоступен.");
  const scale = Math.max(THUMBNAIL_WIDTH / image.naturalWidth, THUMBNAIL_HEIGHT / image.naturalHeight);
  const width = image.naturalWidth * scale;
  const height = image.naturalHeight * scale;
  context.imageSmoothingQuality = "high";
  context.drawImage(image, (THUMBNAIL_WIDTH - width) / 2, (THUMBNAIL_HEIGHT - height) / 2, width, height);
  if (style === "none" || text.trim() === "") return;
  if (style === "bottom") {
    const fitted = fit(context, text, BOTTOM);
    const top = THUMBNAIL_HEIGHT - MARGIN / 2 - fitted.lines.length * fitted.size * BOTTOM.lineHeight;
    const start = top - 120;
    const gradient = context.createLinearGradient(0, start, 0, THUMBNAIL_HEIGHT);
    gradient.addColorStop(0, "rgba(0, 0, 0, 0)");
    gradient.addColorStop(120 / (THUMBNAIL_HEIGHT - start), "rgba(0, 0, 0, 0.7)");
    gradient.addColorStop(1, "rgba(0, 0, 0, 0.9)");
    context.fillStyle = gradient;
    context.fillRect(0, start, THUMBNAIL_WIDTH, THUMBNAIL_HEIGHT - start);
    context.fillStyle = "#ffffff";
    context.textAlign = "center";
    write(context, fitted, BOTTOM, THUMBNAIL_WIDTH / 2, top);
    return;
  }
  const fitted = fit(context, text, LEFT);
  context.fillStyle = "#ffe9a8";
  context.textAlign = "left";
  context.shadowColor = "rgba(0, 0, 0, 0.9)";
  context.shadowBlur = 18;
  context.shadowOffsetY = 6;
  write(context, fitted, LEFT, MARGIN, (THUMBNAIL_HEIGHT - fitted.lines.length * fitted.size * LEFT.lineHeight) / 2);
}
