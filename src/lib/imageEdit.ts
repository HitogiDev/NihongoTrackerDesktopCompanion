/**
 * The screenshot editor: crop, blur and text on a canvas, and the export
 * under a size limit. Every rectangle uses pixels of the source image.
 */

export interface Rect {
  x: number;
  y: number;
  w: number;
  h: number;
}

export type Edit =
  | { kind: 'blur'; rect: Rect }
  | { kind: 'text'; x: number; y: number; text: string; size: number; color: string };

export type ExportFormat = 'png' | 'jpeg' | 'webp';

/** The rectangle between two points, kept inside a `width` by `height` image. */
export function rectBetween(
  a: { x: number; y: number },
  b: { x: number; y: number },
  width: number,
  height: number,
): Rect {
  const clamp = (value: number, max: number) => Math.min(Math.max(Math.round(value), 0), max);
  const x1 = clamp(Math.min(a.x, b.x), width);
  const y1 = clamp(Math.min(a.y, b.y), height);
  const x2 = clamp(Math.max(a.x, b.x), width);
  const y2 = clamp(Math.max(a.y, b.y), height);
  return { x: x1, y: y1, w: x2 - x1, h: y2 - y1 };
}

/** A drag shorter than this is a click, not a rectangle. */
export function isRect(rect: Rect | null): rect is Rect {
  return rect !== null && rect.w >= 4 && rect.h >= 4;
}

/** The blur radius for an image: strong enough to hide text at any size. */
export function blurRadius(width: number, height: number): number {
  return Math.max(8, Math.round(Math.max(width, height) / 80));
}

/** Draws the image with its edits. `crop` moves the origin to the crop corner. */
export function renderEdits(
  ctx: CanvasRenderingContext2D,
  image: CanvasImageSource & { width: number; height: number },
  edits: Edit[],
  crop: Rect | null,
) {
  const dx = crop ? -crop.x : 0;
  const dy = crop ? -crop.y : 0;
  ctx.drawImage(image, dx, dy);
  const radius = blurRadius(image.width, image.height);
  for (const edit of edits) {
    if (edit.kind === 'blur') {
      const { x, y, w, h } = edit.rect;
      ctx.save();
      ctx.beginPath();
      ctx.rect(x + dx, y + dy, w, h);
      ctx.clip();
      ctx.filter = `blur(${radius}px)`;
      // Drawn twice, so the edge of the blur does not show the sharp image.
      ctx.drawImage(image, dx, dy);
      ctx.drawImage(image, dx, dy);
      ctx.restore();
    } else {
      ctx.save();
      ctx.font = `bold ${edit.size}px "Noto Sans JP", "Yu Gothic UI", sans-serif`;
      ctx.textBaseline = 'top';
      ctx.lineJoin = 'round';
      ctx.lineWidth = Math.max(2, edit.size / 8);
      ctx.strokeStyle = edit.color.toLowerCase() === '#000000' ? '#ffffff' : '#000000';
      ctx.strokeText(edit.text, edit.x + dx, edit.y + dy);
      ctx.fillStyle = edit.color;
      ctx.fillText(edit.text, edit.x + dx, edit.y + dy);
      ctx.restore();
    }
  }
}

/** Lossy quality steps tried, best first. */
export const QUALITY_STEPS = [0.92, 0.85, 0.75, 0.65, 0.55, 0.45];

/** The scale steps tried when the quality alone does not reach the limit. */
export const SCALE_STEPS = [1, 0.85, 0.7, 0.55, 0.4];

/**
 * The first encoding under `limit` bytes, trying the quality first and then
 * smaller sizes. `encode` is the canvas encoder. Without a limit, or when
 * nothing fits, it returns the best try (the smallest one when nothing fits).
 */
export async function encodeUnder(
  encode: (scale: number, quality: number | undefined) => Promise<Blob>,
  format: ExportFormat,
  limit: number | null,
): Promise<{ blob: Blob; scale: number; fits: boolean }> {
  const qualities = format === 'png' ? [undefined] : QUALITY_STEPS;
  let smallest: { blob: Blob; scale: number } | null = null;
  for (const scale of limit ? SCALE_STEPS : [1]) {
    for (const quality of limit ? qualities : [qualities[0]]) {
      const blob = await encode(scale, quality);
      if (!limit || blob.size <= limit) return { blob, scale, fits: true };
      if (!smallest || blob.size < smallest.blob.size) smallest = { blob, scale };
    }
  }
  // `limit` is set here, so the loop ran at least once.
  return { ...(smallest as { blob: Blob; scale: number }), fits: false };
}

/** A blob as base64 without the data URL prefix, for `export_image`. */
export async function blobToBase64(blob: Blob): Promise<string> {
  const bytes = new Uint8Array(await blob.arrayBuffer());
  let binary = '';
  for (let i = 0; i < bytes.length; i += 0x8000) {
    binary += String.fromCharCode(...bytes.subarray(i, i + 0x8000));
  }
  return btoa(binary);
}
