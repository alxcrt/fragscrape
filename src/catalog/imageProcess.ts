/**
 * Helpers for cutting products out of white studio photos. The cut-out mask
 * itself comes from the AI model (imageAi.ts).
 */
import sharp from 'sharp';

const HARD = 18; // whiteness distance treated as background white

/** Distance from white for an RGB pixel, ignoring slight tints from JPEG noise. */
function distance(r: number, g: number, b: number): number {
  return 255 - Math.min(r, g, b);
}

/** Share of border pixels that are near-white: only those images get their background removed. */
export function whiteBorderRatio(rgba: Buffer, width: number, height: number): number {
  let white = 0, total = 0;
  const check = (x: number, y: number) => {
    const i = (y * width + x) * 4;
    total++;
    if (distance(rgba[i], rgba[i + 1], rgba[i + 2]) <= HARD && rgba[i + 3] > 0) white++;
  };
  for (let x = 0; x < width; x++) { check(x, 0); check(x, height - 1); }
  for (let y = 1; y < height - 1; y++) { check(0, y); check(width - 1, y); }
  return total ? white / total : 0;
}

const smoothstep = (x: number, lo: number, hi: number): number => {
  const t = Math.min(1, Math.max(0, (x - lo) / (hi - lo)));
  return t * t * (3 - 2 * t);
};

/**
 * Turn the model's soft mask into a clean cut-out mask (one byte per pixel):
 * 1. Contrast curve: faint shadows and haze become transparent, the product solid.
 *    Clearly dark pixels are kept solid (the model can hesitate on glossy black).
 * 2. Fill holes: everything inside the bottle's outline is solid, so clear glass the
 *    model left half-transparent does not let the page background show through.
 *    "Outside" grows only from border pixels that are clearly background (transparent
 *    to the model and white in the photo), so a product cut off at the image edge
 *    (e.g. a cap touching the top) keeps its highlights.
 * 3. Soft 1 px trim of the outer edge, which removes the white fringe from the photo.
 * No colour un-mixing: dividing by small alpha values amplified JPEG noise into speckles.
 * Photos on pure white use the photo's own outline instead (studioMatte).
 */
export function refineMatte(matte: Buffer, width: number, height: number, rgba?: Buffer): Buffer {
  if (rgba && pureWhiteBorderRatio(rgba, width, height) >= 0.5) return studioMatte(matte, width, height, rgba);
  return modelMatte(matte, width, height, rgba);
}

const PURE = 4; // photos cut out on pure white: the background is within this of 255
const SEAL = 3; // px: breaks in faint outlines narrower than ~2x this are sealed

/** Box dilation of a binary mask with the given radius, in O(n). */
function dilate(mask: Uint8Array, width: number, height: number, r: number): Uint8Array {
  const tmp = new Uint8Array(mask.length);
  const out = new Uint8Array(mask.length);
  for (let y = 0; y < height; y++) {
    const row = y * width;
    let count = 0;
    for (let x = 0; x < Math.min(r, width); x++) count += mask[row + x];
    for (let x = 0; x < width; x++) {
      if (x + r < width) count += mask[row + x + r];
      if (x - r - 1 >= 0) count -= mask[row + x - r - 1];
      tmp[row + x] = count > 0 ? 1 : 0;
    }
  }
  for (let x = 0; x < width; x++) {
    let count = 0;
    for (let y = 0; y < Math.min(r, height); y++) count += tmp[y * width + x];
    for (let y = 0; y < height; y++) {
      if (y + r < height) count += tmp[(y + r) * width + x];
      if (y - r - 1 >= 0) count -= tmp[(y - r - 1) * width + x];
      out[y * width + x] = count > 0 ? 1 : 0;
    }
  }
  return out;
}

function pureWhiteBorderRatio(rgba: Buffer, width: number, height: number): number {
  let white = 0, total = 0;
  const check = (p: number) => { total++; if (distance(rgba[p * 4], rgba[p * 4 + 1], rgba[p * 4 + 2]) <= PURE) white++; };
  for (let x = 0; x < width; x++) { check(x); check((height - 1) * width + x); }
  for (let y = 1; y < height - 1; y++) { check(y * width); check(y * width + width - 1); }
  return total ? white / total : 0;
}

/**
 * Studio photos on pure white: the photo itself outlines the product more precisely
 * than the model, especially clear glass (slightly grey, never pure white).
 * - outside = pure white connected to the border
 * - product = everything else that is connected to what the model sees as product
 *   (drops stray JPEG specks in the background)
 * - enclosed pure-white areas the model is sure are background stay transparent (ring caps)
 * - anti-aliased outline from the pixel's distance to white
 */
function studioMatte(matte: Buffer, width: number, height: number, rgba: Buffer): Buffer {
  const n = width * height;
  const dist = new Uint8Array(n);
  for (let p = 0; p < n; p++) dist[p] = distance(rgba[p * 4], rgba[p * 4 + 1], rgba[p * 4 + 2]);

  // Morphological closing: thicken the product's outline before the flood so small breaks
  // in faint glass outlines are sealed, then give the margin back to the white background
  const nonWhite = new Uint8Array(n);
  // The model's view helps where the photo has no outline at all (very clear glass walls)
  for (let p = 0; p < n; p++) nonWhite[p] = dist[p] > PURE || matte[p] > 80 ? 1 : 0;
  const barrier = dilate(nonWhite, width, height, SEAL);

  const outside = new Uint8Array(n);
  const queue = new Int32Array(n);
  let head = 0, tail = 0;
  const push = (p: number) => { if (!outside[p] && !barrier[p]) { outside[p] = 1; queue[tail++] = p; } };
  for (let x = 0; x < width; x++) { push(x); push((height - 1) * width + x); }
  for (let y = 0; y < height; y++) { push(y * width); push(y * width + width - 1); }
  const flood = (step: (p: number) => void) => {
    while (head < tail) {
      const p = queue[head++], x = p % width;
      if (x > 0) step(p - 1);
      if (x < width - 1) step(p + 1);
      if (p >= width) step(p - width);
      if (p < n - width) step(p + width);
    }
  };
  flood(push);
  // Grow back over the sealing margin, through background white only
  let frontier: number[] = [];
  for (let p = 0; p < n; p++) if (outside[p]) frontier.push(p);
  for (let r = 0; r < SEAL + 1; r++) {
    const next: number[] = [];
    for (const p of frontier) {
      const x = p % width;
      for (const q of [x > 0 ? p - 1 : -1, x < width - 1 ? p + 1 : -1, p >= width ? p - width : -1, p < n - width ? p + width : -1]) {
        if (q >= 0 && !outside[q] && dist[q] <= PURE) { outside[q] = 1; next.push(q); }
      }
    }
    frontier = next;
  }

  // Keep only regions connected to the model's product (strong matte), drop specks
  const keep = new Uint8Array(n);
  head = 0; tail = 0;
  for (let p = 0; p < n; p++) if (!outside[p] && matte[p] > 128) { keep[p] = 1; queue[tail++] = p; }
  while (head < tail) {
    const p = queue[head++], x = p % width;
    const visit = (q: number) => { if (!keep[q] && !outside[q]) { keep[q] = 1; queue[tail++] = q; } };
    if (x > 0) visit(p - 1);
    if (x < width - 1) visit(p + 1);
    if (p >= width) visit(p - width);
    if (p < n - width) visit(p + width);
  }

  const out = Buffer.alloc(n);
  for (let p = 0; p < n; p++) {
    if (!keep[p]) continue;
    if (dist[p] <= PURE && matte[p] < 20) continue; // real see-through gap
    const x = p % width;
    const edge = (x > 0 && !keep[p - 1]) || (x < width - 1 && !keep[p + 1])
      || (p >= width && !keep[p - width]) || (p < n - width && !keep[p + width]);
    out[p] = edge ? Math.round(255 * Math.max(smoothstep(dist[p], PURE, PURE + 24), matte[p] / 255)) : 255;
  }
  return out;
}

function modelMatte(matte: Buffer, width: number, height: number, rgba?: Buffer): Buffer {
  const n = width * height;
  const a = new Float32Array(n);
  for (let p = 0; p < n; p++) {
    a[p] = smoothstep(matte[p] / 255, 0.25, 0.75);
    // On a white studio background, clearly dark pixels are product even where the model
    // hesitates (glossy black caps); light shadows stay below this range
    if (rgba) a[p] = Math.max(a[p], smoothstep(distance(rgba[p * 4], rgba[p * 4 + 1], rgba[p * 4 + 2]), 70, 120));
  }

  const outside = new Uint8Array(n);
  const queue = new Int32Array(n);
  let head = 0, tail = 0;
  const push = (p: number) => {
    if (!outside[p] && a[p] < 0.5) { outside[p] = 1; queue[tail++] = p; }
  };
  const seed = (p: number) => {
    if (a[p] > 0.02) return;
    if (rgba && distance(rgba[p * 4], rgba[p * 4 + 1], rgba[p * 4 + 2]) > HARD) return;
    push(p);
  };
  for (let x = 0; x < width; x++) { seed(x); seed((height - 1) * width + x); }
  for (let y = 0; y < height; y++) { seed(y * width); seed(y * width + width - 1); }
  while (head < tail) {
    const p = queue[head++], x = p % width;
    if (x > 0) push(p - 1);
    if (x < width - 1) push(p + 1);
    if (p >= width) push(p - width);
    if (p < n - width) push(p + width);
  }
  for (let p = 0; p < n; p++) {
    if (outside[p]) continue;
    const x = p % width;
    const edge = (x > 0 && outside[p - 1]) || (x < width - 1 && outside[p + 1])
      || (p >= width && outside[p - width]) || (p < n - width && outside[p + width]);
    // Real see-through gaps (ring caps, a stiletto arch) are white and the model is sure
    // they are background: leave those transparent
    const realGap = matte[p] < 20 && (!rgba || distance(rgba[p * 4], rgba[p * 4 + 1], rgba[p * 4 + 2]) <= HARD);
    if (!edge && !realGap) a[p] = 1;
  }

  const out = Buffer.alloc(n);
  for (let y = 0; y < height; y++) {
    for (let x = 0; x < width; x++) {
      let min = 1;
      for (let dy = -1; dy <= 1; dy++) {
        for (let dx = -1; dx <= 1; dx++) {
          const xx = x + dx, yy = y + dy;
          if (xx >= 0 && yy >= 0 && xx < width && yy < height) min = Math.min(min, a[yy * width + xx]);
        }
      }
      out[y * width + x] = Math.round(255 * (0.5 * a[y * width + x] + 0.5 * min));
    }
  }
  return out;
}

/** Set the alpha channel of an RGBA image from a one-byte-per-pixel mask. */
export function withAlpha(rgba: Buffer, mask: Buffer): Buffer {
  const out = Buffer.from(rgba);
  for (let p = 0; p < mask.length; p++) out[p * 4 + 3] = mask[p];
  return out;
}

export interface PhotoStats {
  /** Longest side of the product, in pixels of the original photo */
  product: number;
  /** Share of the product's bounding box covered by its silhouette (outline and everything inside it) */
  solid: number;
  /** Width over height of the product's bounding box */
  aspect: number;
  /**
   * Share of the photo's edge that is its background colour: about 1 for a product on a
   * studio background, low for a scene or for a product that runs off the photo
   */
  plain: number;
}

const STATS_SIZE = 256;
const STATS_TOLERANCE = 10;

/**
 * How large and how readable the product is in a studio photo.
 * The silhouette is everything the background (the border colour) cannot reach from the
 * edge of the photo. Overexposed clear glass has no outline, so the background floods
 * into the bottle and its silhouette shrinks to the cap and label: a low `solid`.
 */
export async function photoStats(image: Buffer): Promise<PhotoStats | null> {
  const meta = await sharp(image).metadata();
  if (!meta.width || !meta.height) return null;
  const { data, info } = await sharp(image).flatten({ background: '#ffffff' }).removeAlpha()
    .resize(STATS_SIZE, STATS_SIZE, { fit: 'inside' }).raw().toBuffer({ resolveWithObject: true });
  const { width: w, height: h } = info, n = w * h;
  const border: number[][] = [[], [], []];
  const add = (p: number) => { for (let c = 0; c < 3; c++) border[c].push(data[p * 3 + c]); };
  for (let x = 0; x < w; x++) { add(x); add((h - 1) * w + x); }
  for (let y = 1; y < h - 1; y++) { add(y * w); add(y * w + w - 1); }
  const bg = border.map((v) => [...v].sort((a, b) => a - b)[v.length >> 1]);
  const close = (c: number) => Math.abs(border[0][c] - bg[0]) <= STATS_TOLERANCE
    && Math.abs(border[1][c] - bg[1]) <= STATS_TOLERANCE && Math.abs(border[2][c] - bg[2]) <= STATS_TOLERANCE;
  let plain = 0;
  for (let c = 0; c < border[0].length; c++) if (close(c)) plain++;
  const isBackground = (p: number) => Math.max(
    Math.abs(data[p * 3] - bg[0]), Math.abs(data[p * 3 + 1] - bg[1]), Math.abs(data[p * 3 + 2] - bg[2]),
  ) <= STATS_TOLERANCE;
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
  let minX = w, minY = h, maxX = -1, maxY = -1, area = 0;
  for (let p = 0; p < n; p++) {
    if (reached[p]) continue;
    area++;
    const x = p % w, y = (p / w) | 0;
    if (x < minX) minX = x;
    if (x > maxX) maxX = x;
    if (y < minY) minY = y;
    if (y > maxY) maxY = y;
  }
  if (maxX < 0) return null;
  const boxW = maxX - minX + 1, boxH = maxY - minY + 1;
  const scale = Math.max(meta.width, meta.height) / Math.max(w, h);
  return {
    product: Math.round(Math.max(boxW, boxH) * scale),
    solid: area / (boxW * boxH),
    aspect: boxW / boxH,
    plain: plain / border[0].length,
  };
}

/**
 * A second photo whose product is this much wider, for its height, than the first's shows
 * more than the bottle: its box beside or behind it, a second bottle, a stand. Measured on
 * the 863 pairs where the second photo had been chosen (2 December 2026): each of the ten
 * second photos with a box or a tin was at 1.43 or more; photos of the same bottle alone
 * with a soft shadow beside it reach 1.38, so a few of those keep the first photo too.
 */
const WIDER = 1.3;
/**
 * Below this share of a plain edge a photo is not a studio shot (a scene, a shelf, a
 * backdrop with a horizon, a product running off the photo). First-source photos, cropped
 * tight around the bottle, measure 0.74 or more in 99 cases of 100 (the lowest 0.65), so
 * the second photo need only be as plain as the first one is.
 */
const PLAIN = 0.8;

/**
 * Whether the second source's photo should replace the first one's.
 * Most pairs are the same manufacturer photo at different sizes, so the first photo
 * stays unless the second shows the same lone bottle on a studio background (its product
 * no wider for its height than the first's, by more than WIDER; its edge plain) and is
 * clearly better:
 * - much sharper (the product is at least 1.5x larger, counting only pixels the largest
 *   output size can show) and not washed out compared with the first; or
 * - the first is washed out (its silhouette is under 3/4 of the second's) and the second
 *   is not noticeably smaller.
 * Without these checks a photo of the bottle in front of its box won: the box made the
 * "product" larger and more solid.
 */
export function secondPhotoIsBetter(first: PhotoStats, second: PhotoStats, maxOutput: number): boolean {
  if (second.aspect > first.aspect * WIDER) return false;
  if (second.plain < Math.min(PLAIN, first.plain)) return false;
  const shown = (s: PhotoStats) => Math.min(s.product, maxOutput);
  const sharper = shown(second) / Math.max(1, shown(first));
  if (sharper >= 1.5 && second.solid >= 0.8 * first.solid) return true;
  return first.solid < 0.75 * second.solid && sharper >= 0.85;
}

/**
 * The second source's "image coming soon" graphic, which it serves as the photo of some
 * perfumes it has no photo of yet: a grey bottle outline on light grey. Kept as its grey
 * thumbnail (PLACEHOLDER_SIZE), taken from the graphic on 2 December 2026.
 */
const PLACEHOLDER = Buffer.from(
  '7u7u7u7u7u7u7u7u7u7u7u7u7u7u7u/x8e/u7u7u7u7u7u7u7u/p4uLp7+7u7u7u7u7u7u3xysHCyvHt7u7u7u7u7u7t8sm9vcny7e7u7u7u7u7u7uzLu7vL6+7u7u7u7u7u7fDnvb+/veXw7e7u7u7u7vHv2sbHx8bZ7/Hu7u7u7u7cwbOzsrKzs8Db7u7u7vDktLK2sre4sraytOTw7u7w47a2tNf29te0tbbj8O7u8OS3sc3+/v//zrG35PDu7vDlt6/g8M3d6+Gwt+Xw7u7w5rew1P/evObar7fm8O7u8Oa3tLfm/+3it7S35vDu7u/nt7W1tMHDtbS1t+fv7u7v6LeytLSxsLO0srfo7+7u7+i5xMTBxMbBxMS76O/u7u/puLm5uLq5ubm5uenv7u7v67ays7Ozs7Ozsrbr7+7u7u/OuLq6urq6urnO7+7u7u7u7+zs7Ozs7Ozs7+7u7u7u7u7v7+/v7+/v7+7u7u7u7u7u7u7u7u7u7u7u7u7u',
  'base64',
);
const PLACEHOLDER_SIZE = { width: 16, height: 24 };
/**
 * Mean grey difference to that thumbnail up to which a photo is the graphic. Copies of it
 * shrunk, recompressed or cropped by a few per cent measure 1.7 to 3.1; of 1,726 real
 * photos of both sources the nearest measured 17.
 */
const PLACEHOLDER_DIFFERENCE = 6;

/** Whether a photo is the second source's "image coming soon" graphic: no photo at all. */
export async function isPlaceholder(image: Buffer): Promise<boolean> {
  const { data } = await sharp(image).flatten({ background: '#ffffff' }).greyscale()
    .resize(PLACEHOLDER_SIZE.width, PLACEHOLDER_SIZE.height, { fit: 'fill' }).raw().toBuffer({ resolveWithObject: true });
  if (data.length !== PLACEHOLDER.length) return false;
  let difference = 0;
  for (let i = 0; i < data.length; i++) difference += Math.abs(data[i] - PLACEHOLDER[i]);
  return difference / data.length <= PLACEHOLDER_DIFFERENCE;
}
