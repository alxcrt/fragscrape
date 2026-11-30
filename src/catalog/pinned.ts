/**
 * Cut-outs put in by hand.
 *
 * On a few bottles the pipeline's cut-out is wrong in a way its rules do not repair (white
 * or clear glass on a white background), while a whole one exists: the second source's own
 * cut-out, or a picture made elsewhere. Such a picture is looked at, then pinned: stored in
 * the same sizes as any cut-out and marked with where it came from. The pipeline leaves a
 * pinned cut-out alone, whatever model, recipe or photo choice comes later, until it is
 * unpinned. Nothing is pinned automatically (see second.cutoutUrl for why).
 */
import sharp from 'sharp';
import * as catalog from './catalog';
import { IMAGE_SIZES, ImageSize, aspectOf, encode, opaqueBounds } from './cutout';

/** `image_meta.model` of a pinned cut-out: no model made it. */
export const PINNED_MODEL = 'pinned';
/** `image_meta.model` that makes the pipeline render a cut-out again when its turn comes. */
export const STALE_MODEL = 'stale';

/** Alpha from which a pixel counts as solid. The second source writes 254 for opaque. */
const SOLID = 250;
/** A cut-out shows a product on nothing: at least this share of it is clear, and this share solid. */
const MIN_CLEAR = 0.03;
const MIN_SOLID = 0.03;

export interface Pinned { id: number; width: number; height: number; bounds: catalog.ImageBounds; aspect: number | null; bytes: Record<ImageSize, number> }

/**
 * Store `image` (any format with transparency) as the perfume's cut-out and pin it.
 * `origin` says where the picture came from; `source` whose photo it shows, if either's.
 * Refused: a picture without transparency or with hardly any (a photo, its background still
 * there) and one with hardly anything solid in it. Whether the bottle is whole is not
 * judged here: that is what looking at the picture first is for.
 */
export async function pinCutout(id: number, image: Buffer, origin: string, source: 'first' | 'second' | null = null): Promise<Pinned> {
  if (!catalog.getById(id)) throw new Error(`No perfume ${id}`);
  if (!origin.trim()) throw new Error('A pinned cut-out needs an origin');
  const meta = await sharp(image).metadata();
  if (!meta.hasAlpha) throw new Error('The picture has no transparency: it is a photo, not a cut-out');
  const max = IMAGE_SIZES.xl;
  const { data, info } = await sharp(image)
    .resize(max, max, { fit: 'inside', withoutEnlargement: true })
    .ensureAlpha().raw().toBuffer({ resolveWithObject: true });
  const { width, height } = info, n = width * height;
  let clear = 0, solid = 0;
  for (let p = 0; p < n; p++) {
    const a = p * 4 + 3;
    if (data[a] >= SOLID) { data[a] = 255; solid++; } else if (data[a] === 0) clear++;
  }
  if (clear < MIN_CLEAR * n) throw new Error('Hardly any of the picture is transparent: its background was not removed');
  if (solid < MIN_SOLID * n) throw new Error('Hardly any of the picture is solid: there is no product in it');
  const bounds = opaqueBounds(data, width, height);
  if (!bounds) throw new Error('The picture is empty');
  const sizes = await encode(data, width, height);
  const aspect = aspectOf(bounds, width, height);
  catalog.rawDb().transaction(() => {
    for (const [name, w] of Object.entries(IMAGE_SIZES) as Array<[ImageSize, number]>) catalog.setImage(id, w, 'image/webp', sizes[name]);
    catalog.setImageMeta(id, bounds, PINNED_MODEL, source ?? undefined, aspect);
    catalog.setImagePinned(id, origin.trim());
    catalog.finishImageJob(id);
  })();
  const bytes = Object.fromEntries((Object.keys(IMAGE_SIZES) as ImageSize[]).map((name) => [name, sizes[name].length])) as Record<ImageSize, number>;
  return { id, width, height, bounds, aspect, bytes };
}

/**
 * Hand a pinned cut-out back to the pipeline: it keeps being served, and is rendered again
 * from the photo when its turn comes. False when the perfume's cut-out was not pinned.
 */
export function unpinCutout(id: number): boolean {
  if (!catalog.getImageMeta(id)?.pinned) return false;
  catalog.rawDb().transaction(() => {
    catalog.setImagePinned(id, null);
    catalog.rawDb().prepare('UPDATE image_meta SET model = ? WHERE id = ?').run(STALE_MODEL, id);
    catalog.enqueueImageJob(id, 0);
  })();
  return true;
}
