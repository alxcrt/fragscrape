/**
 * A finished cut-out: the sizes it is stored in and what is measured of it. Shared by the
 * pipeline (service.ts) and by cut-outs put in by hand (pinned.ts), so both store the same.
 */
import sharp from 'sharp';
import type { ImageBounds } from './catalog';

export const IMAGE_SIZES = { small: 240, large: 720, xl: 1440 } as const;
export type ImageSize = keyof typeof IMAGE_SIZES;

/** Width / height of the bottle's box in pixels, for an image of the given size. */
export function aspectOf(bounds: ImageBounds | null, width: number, height: number): number | null {
  if (!bounds || bounds.w <= 0 || bounds.h <= 0) return null;
  return Math.round((bounds.w * width) / (bounds.h * height) * 1000) / 1000;
}

/** Bounding box of pixels with alpha >= 32, as fractions of the image. */
export function opaqueBounds(rgba: Buffer, width: number, height: number): ImageBounds | null {
  let minX = width, minY = height, maxX = -1, maxY = -1;
  for (let y = 0; y < height; y++) {
    for (let x = 0; x < width; x++) {
      if (rgba[(y * width + x) * 4 + 3] >= 32) {
        if (x < minX) minX = x;
        if (x > maxX) maxX = x;
        if (y < minY) minY = y;
        if (y > maxY) maxY = y;
      }
    }
  }
  if (maxX < 0) return null;
  const r = (v: number) => Math.round(v * 10000) / 10000;
  return { x: r(minX / width), y: r(minY / height), w: r((maxX - minX + 1) / width), h: r((maxY - minY + 1) / height) };
}

/** The stored sizes of a cut-out given as RGBA pixels, as WebP. None is enlarged. */
export async function encode(rgba: Buffer, width: number, height: number): Promise<Record<ImageSize, Buffer>> {
  const out = {} as Record<ImageSize, Buffer>;
  for (const [name, w] of Object.entries(IMAGE_SIZES) as Array<[ImageSize, number]>) {
    out[name] = await sharp(rgba, { raw: { width, height, channels: 4 } })
      .resize(w, w, { fit: 'inside', withoutEnlargement: true })
      .webp({ quality: 85, alphaQuality: 95, effort: 5 })
      .toBuffer();
  }
  return out;
}
