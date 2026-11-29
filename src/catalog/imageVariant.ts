/**
 * Image delivery: one stored cut-out, served in the size, crop and format an app needs.
 *
 * The stored images keep the photo's framing (the bottle somewhere in a square, with
 * empty space around it), so that the plain photo shown first and the cut-out that
 * replaces it line up. That is right for a swap in place and wrong for everything else:
 * a list, a card or a share image wants the bottle to fill the frame. Instead of handing
 * every app the bottle's box to crop by, the image URL takes the wish:
 *
 *   /images/42.webp?fit=trim            the bottle alone, no empty space
 *   /images/42.webp?fit=trim&w=480      ...to fit 480 px (for srcset)
 *   /images/42.avif?fit=trim&w=480      ...as AVIF
 *   /images/42.jpg?fit=trim&pad=8&bg=f5f2ec   ...on a colour, with a margin (a share image)
 *
 * Everything is made by libvips (sharp) from the largest stored cut-out when first asked
 * for, kept in memory for a while, and cached by the CDN in front for as long as any image.
 * Widths snap to a fixed ladder, so the number of different images one perfume can be
 * asked for stays small.
 */
import sharp from 'sharp';
import type { ImageBounds } from './catalog';

/** The widths an image is made in; a requested width is rounded up to the next one. */
export const WIDTHS = [96, 160, 240, 320, 480, 640, 720, 960, 1200, 1440] as const;
export type Format = 'webp' | 'avif' | 'png' | 'jpg';
const FORMATS: Record<string, Format> = { webp: 'webp', avif: 'avif', png: 'png', jpg: 'jpg', jpeg: 'jpg' };
export const CONTENT_TYPES: Record<Format, string> = { webp: 'image/webp', avif: 'image/avif', png: 'image/png', jpg: 'image/jpeg' };
const SIZES: Record<string, number> = { small: 240, large: 720, xl: 1440 };
const MAX_PAD = 25;

export interface Variant {
  /** The image fits a square of this many pixels; it is never enlarged beyond its source */
  width: number;
  /** Cropped to the bottle */
  trim: boolean;
  /** Margin around a trimmed bottle, in percent of its longer side */
  pad: number;
  /** Background colour as six hex digits; null keeps the image transparent */
  bg: string | null;
  format: Format;
}

/** The next width of the ladder that is at least `width` (the largest for anything above it). */
export function snapWidth(width: number): number {
  return WIDTHS.find((w) => w >= width) ?? WIDTHS[WIDTHS.length - 1];
}

/**
 * What an image URL asks for. `variant` is null for the stored image as it is (the URLs
 * the API has always returned); `error` says what is wrong with a parameter.
 */
export function parseVariant(query: Record<string, unknown>, extension: string): { variant: Variant | null; error?: string } {
  const text = (name: string): string | undefined => {
    const value = query[name];
    return typeof value === 'string' && value !== '' ? value : undefined;
  };
  const format = FORMATS[extension.toLowerCase()];
  if (!format) return { variant: null, error: 'Unknown image format' };

  let width: number | null = null;
  const w = text('w');
  if (w !== undefined) {
    if (!/^\d{1,5}$/.test(w) || Number(w) < 1) return { variant: null, error: 'w must be a width in pixels' };
    width = snapWidth(Number(w));
  }
  const fit = text('fit') ?? (text('trim') === '1' ? 'trim' : 'square');
  if (fit !== 'trim' && fit !== 'square') return { variant: null, error: 'fit must be trim or square' };
  const trim = fit === 'trim';

  let pad = 0;
  const p = text('pad');
  if (p !== undefined) {
    if (!/^\d{1,2}(\.\d)?$/.test(p) || Number(p) > MAX_PAD) return { variant: null, error: `pad must be a percentage from 0 to ${MAX_PAD}` };
    pad = trim ? Number(p) : 0;
  }
  let bg: string | null = null;
  const colour = text('bg');
  if (colour !== undefined) {
    if (!/^([0-9a-f]{3}|[0-9a-f]{6})$/i.test(colour)) return { variant: null, error: 'bg must be a colour as 3 or 6 hex digits' };
    bg = (colour.length === 3 ? colour.replace(/./g, '$&$&') : colour).toLowerCase();
  }
  // JPEG has no transparency
  if (format === 'jpg' && !bg) bg = 'ffffff';

  if (format === 'webp' && width === null && !trim && !bg) return { variant: null };
  return { variant: { width: width ?? SIZES[text('size') ?? 'small'] ?? SIZES.small, trim, pad, bg, format } };
}

/** A short, stable name for a variant: part of cache keys and ETags. */
export function variantKey(v: Variant): string {
  return `${v.format}-${v.width}${v.trim ? '-trim' : ''}${v.pad ? `-p${v.pad}` : ''}${v.bg ? `-${v.bg}` : ''}`;
}

/**
 * Make the variant from a stored image. `box` is the bottle's box as fractions of that
 * image (for a trimmed variant); without one the image is left uncropped.
 */
export async function renderVariant(source: Buffer, v: Variant, box: ImageBounds | null): Promise<Buffer> {
  let image = sharp(source);
  if (v.trim && box) {
    const { width, height } = await image.metadata();
    if (width && height) {
      const left = Math.min(width - 1, Math.max(0, Math.floor(box.x * width)));
      const top = Math.min(height - 1, Math.max(0, Math.floor(box.y * height)));
      const w = Math.max(1, Math.min(width - left, Math.ceil(box.w * width)));
      const h = Math.max(1, Math.min(height - top, Math.ceil(box.h * height)));
      image = image.extract({ left, top, width: w, height: h });
      if (v.pad > 0) {
        const margin = Math.round(Math.max(w, h) * v.pad / 100);
        // Through a buffer: libvips cannot reorder "extend, then resize" inside one pipeline
        image = sharp(await image.extend({ top: margin, bottom: margin, left: margin, right: margin, background: { r: 0, g: 0, b: 0, alpha: 0 } }).png({ compressionLevel: 1 }).toBuffer());
      }
    }
  }
  image = image.resize(v.width, v.width, { fit: 'inside', withoutEnlargement: true });
  if (v.bg) image = image.flatten({ background: `#${v.bg}` });
  switch (v.format) {
    case 'avif': return image.avif({ quality: 62, effort: 3 }).toBuffer();
    case 'png': return image.png({ compressionLevel: 8 }).toBuffer();
    case 'jpg': return image.jpeg({ quality: 86, mozjpeg: true }).toBuffer();
    default: return image.webp({ quality: 85, alphaQuality: 95, effort: 4 }).toBuffer();
  }
}

const BOX_SIZE = 256;
const BOX_TOLERANCE = 10;

/**
 * The product's box in a plain studio photo, as fractions of the photo: what the
 * background (the colour of the photo's edge) cannot reach from the edge. Used while a
 * cut-out is not ready, so a trimmed image shows the same crop before and after.
 * Null when the photo has no plain background to tell the product from.
 */
export async function photoBox(photo: Buffer): Promise<ImageBounds | null> {
  const { data, info } = await sharp(photo).flatten({ background: '#ffffff' }).removeAlpha()
    .resize(BOX_SIZE, BOX_SIZE, { fit: 'inside' }).raw().toBuffer({ resolveWithObject: true });
  const { width: w, height: h } = info, n = w * h;
  const edge: number[][] = [[], [], []];
  const add = (p: number) => { for (let c = 0; c < 3; c++) edge[c].push(data[p * 3 + c]); };
  for (let x = 0; x < w; x++) { add(x); add((h - 1) * w + x); }
  for (let y = 1; y < h - 1; y++) { add(y * w); add(y * w + w - 1); }
  const bg = edge.map((values) => values.sort((a, b) => a - b)[values.length >> 1]);
  const isBackground = (p: number) => Math.max(
    Math.abs(data[p * 3] - bg[0]), Math.abs(data[p * 3 + 1] - bg[1]), Math.abs(data[p * 3 + 2] - bg[2]),
  ) <= BOX_TOLERANCE;
  const reached = new Uint8Array(n);
  const queue = new Int32Array(n);
  let head = 0, tail = 0;
  const push = (p: number) => { if (!reached[p] && isBackground(p)) { reached[p] = 1; queue[tail++] = p; } };
  for (let x = 0; x < w; x++) { push(x); push((h - 1) * w + x); }
  for (let y = 0; y < h; y++) { push(y * w); push(y * w + w - 1); }
  while (head < tail) {
    const p = queue[head++], x = p % w;
    if (x > 0) push(p - 1);
    if (x < w - 1) push(p + 1);
    if (p >= w) push(p - w);
    if (p < n - w) push(p + w);
  }
  let minX = w, minY = h, maxX = -1, maxY = -1;
  for (let p = 0; p < n; p++) {
    if (reached[p]) continue;
    const x = p % w, y = (p / w) | 0;
    if (x < minX) minX = x;
    if (x > maxX) maxX = x;
    if (y < minY) minY = y;
    if (y > maxY) maxY = y;
  }
  // Nothing found, or the whole photo: no background to crop away
  if (maxX < 0 || (minX === 0 && minY === 0 && maxX === w - 1 && maxY === h - 1)) return null;
  return { x: minX / w, y: minY / h, w: (maxX - minX + 1) / w, h: (maxY - minY + 1) / h };
}

/** Made images, most recently used last; the oldest go when the total passes the limit. */
const MEMORY_BYTES = 96 * 1024 * 1024;
const memory = new Map<string, Buffer>();
let held = 0;

export function remembered(key: string): Buffer | null {
  const body = memory.get(key);
  if (!body) return null;
  memory.delete(key);
  memory.set(key, body);
  return body;
}

export function remember(key: string, body: Buffer): void {
  const before = memory.get(key);
  if (before) held -= before.length;
  memory.delete(key);
  memory.set(key, body);
  held += body.length;
  for (const [oldest, value] of memory) {
    if (held <= MEMORY_BYTES) break;
    memory.delete(oldest);
    held -= value.length;
  }
}
