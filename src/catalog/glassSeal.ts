/**
 * Clear-glass repair for the AI cut-out mask.
 *
 * On white studio photos, clear glass is as white as the background behind it, so the
 * model sometimes leaves part of a bottle out and the page background shows through.
 * Pixel colour alone cannot tell missing glass from a real see-through gap (the inside of
 * a ring cap, a heart-shaped stopper, a stiletto arch): both can be pure white in the
 * photo. Four kinds of gap are repaired, each on its own evidence.
 *
 * 1. Slivers: a "bite" between a faint outer glass outline and the bottle body. A hole is
 *    filled when it is
 *    - completely surrounded by the product (after sealing hairline cracks in the outline);
 *    - showing the photo's white background (dark or coloured details are left alone);
 *    - a sliver: not tiny (mesh, filigree) and not wide (the space between two parts);
 *    - framed by light, colourless pixels, i.e. clear glass. Real gaps are framed by
 *      metal, gold, ribbon or tinted glass.
 *
 * 2. Pieces: thick clear glass (a heavy base) is not white in the photo but slightly grey,
 *    and the model can leave a whole piece of it out, up to the bottle's outline or the
 *    edge of the photo. Such a piece is open on one side and far wider than a sliver, but
 *    on a clean studio background the photo itself says it is not background: no pixel in
 *    it has the background's colour. It is put back when it also sits inside the product,
 *    is clear glass framed by clear glass, and ends at an outline. A shadow, the other
 *    thing that is "not background", fades out instead, or is one even grey. In the base,
 *    between the product's walls, the piece may also be darker than clear glass: a thick
 *    base bends the light into dark lines.
 *
 * 3. Base interiors: the inside of a heavy base can be as white as the background, and
 *    the model then leaves a wide hole in it. Nothing in its pixels says glass, but where
 *    it sits does: a white region framed by clear glass at the very bottom of the product,
 *    closed in by the product or by the outline the photo shows below it, is the inside of
 *    the base. Real gaps framed by clear glass (hollow stoppers, rings, handles) sit
 *    higher up.
 *
 * 4. Plain surfaces: anywhere on the product, the model can give up in the middle of a
 *    surface as white as the background (pale liquid, a clear cap, a white lining), and
 *    leave a bite that reaches the bottle's outline or lies inside it. Its pixels say
 *    nothing, and neither does its place: a hollow stopper is white, framed by clear
 *    glass and high up too. But where a real gap meets the product, the photo shows an
 *    edge; where the model gave up, its mask ends for no reason the photo gives: the same
 *    colour on both sides and no line between them. A region with such a seam along a
 *    good part of its edge, closed towards the background by the product or its outline,
 *    is put back. (Of every region judged in the catalog, those restored have a seam
 *    along 38 to 90 percent of their edge; every real gap has one along 8 percent or
 *    less.)
 *
 * After a repair, the half-transparent haze the model left around the gap is made opaque
 * too, so the restored glass does not sit in a halo.
 *
 * Thresholds scale with the product's size. Every cut-out of the catalog was run against
 * its photo, each change looked at: 68 of 4,416 changed for kinds 2 and 3, and 6 of 4,816
 * for kind 4. Known to stay as the model drew them: a clear outer block missing along a
 * whole side, missing glass framed by coloured glass, and glass that ends in a soft edge
 * without an outline.
 */

// 1. Slivers
const BG_TOLERANCE = 8; // max channel difference from the photo's background colour
const LIGHT = 200; // luminance of "light" product pixels (clear glass, white labels)
const NEUTRAL = 20; // max channel spread of colourless pixels
const WHITE_SHARE = 0.25; // share of background-coloured pixels for a hole to be see-through
const LIGHT_SHARE = 0.35; // share of light pixels around a region for it to count as glass
const MIN_THICK = 0.0085; // share of the product's size: thinner holes (mesh, filigree, corners) stay as the model drew them
const MAX_THICK = 0.026; // share of the product's size: wider white regions are real gaps between parts
const SEAL = 0.006; // share of the product's size: outline breaks up to ~2x this are sealed
// 2. and 3. Pieces and base interiors
const TINT = 4; // min channel difference from the background colour of a pixel that is surely not background
const CLEAN = 1; // a studio background is clean when nearly all of it is within this of its colour...
const NOISE_SHARE = 0.1; // ...and at most this share of it is not
const MIN_AREA = 80; // px: smaller regions are too small to judge
const GLASS_SHARE = 0.9; // share of light, colourless pixels for a region to be clear glass all through
const CONTACT_SHARE = 0.3; // share of a region's edge that must be the product
const FRAME_MIN = 0.2; // share of light pixels in the product next to a region, whatever its outline adds
const TINTED_SHARE = 0.5; // share of pixels that are surely not background for a region to be judged by them
const BASE = 0.88; // share of the product's height: a region reaching below this is in its base
const OUTLINE = 12; // channel difference from the background colour of a glass outline
const FADING_SHARE = 0.3; // share of a region's edge away from the product that may fade into the background
const CUT_SHARE = 0.1; // share of a region's edge that may end without an outline inside what the photo closes off...
const CUT_OPEN_SHARE = 0.3; // ...and of the part of its edge that is not the product
const EVEN_SHARE = 0.9; // share of pixels that are surely not background for a region to be tested for a shadow's even grey...
const EVEN = 1.2; // ...where the darkest tenth is at most this much darker than the middle
// 4. Plain surfaces
const SEAM = 8; // max change of the photo's colour across an edge of the mask for the photo to show nothing there
const SEAM_SHARE = 0.25; // share of a region's edge towards the product that must be such a seam
// Haze
const HAZE = 250; // the model's mask below this is not fully opaque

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

function invert(mask: Uint8Array): Uint8Array {
  const out = new Uint8Array(mask.length);
  for (let i = 0; i < mask.length; i++) out[i] = mask[i] ? 0 : 1;
  return out;
}

/** Median colour of the image border. */
function borderColour(rgba: Buffer, width: number, height: number): [number, number, number] {
  const ch: number[][] = [[], [], []];
  const add = (p: number) => { for (let c = 0; c < 3; c++) ch[c].push(rgba[p * 4 + c]); };
  for (let x = 0; x < width; x++) { add(x); add((height - 1) * width + x); }
  for (let y = 1; y < height - 1; y++) { add(y * width); add(y * width + width - 1); }
  return ch.map((v) => v.sort((a, b) => a - b)[v.length >> 1]) as [number, number, number];
}

/** Flood from the image border over pixels accepted by `open`. */
function floodFromBorder(width: number, height: number, open: (p: number) => boolean, queue: Int32Array): Uint8Array {
  const n = width * height;
  const seen = new Uint8Array(n);
  let head = 0, tail = 0;
  const push = (p: number) => { if (!seen[p] && open(p)) { seen[p] = 1; queue[tail++] = p; } };
  for (let x = 0; x < width; x++) { push(x); push((height - 1) * width + x); }
  for (let y = 0; y < height; y++) { push(y * width); push(y * width + width - 1); }
  while (head < tail) {
    const p = queue[head++], x = p % width;
    if (x > 0) push(p - 1);
    if (x < width - 1) push(p + 1);
    if (p >= width) push(p - width);
    if (p < n - width) push(p + width);
  }
  return seen;
}

/** 4-connected regions of `mask`, each as a list of pixel indices. */
function regions(mask: Uint8Array, width: number, queue: Int32Array): number[][] {
  const n = mask.length;
  const seen = new Uint8Array(n);
  const out: number[][] = [];
  for (let s = 0; s < n; s++) {
    if (!mask[s] || seen[s]) continue;
    const comp: number[] = [];
    let head = 0, tail = 0;
    queue[tail++] = s;
    seen[s] = 1;
    while (head < tail) {
      const p = queue[head++], x = p % width;
      comp.push(p);
      const visit = (q: number) => { if (mask[q] && !seen[q]) { seen[q] = 1; queue[tail++] = q; } };
      if (x > 0) visit(p - 1);
      if (x < width - 1) visit(p + 1);
      if (p >= width) visit(p - width);
      if (p < n - width) visit(p + width);
    }
    out.push(comp);
  }
  return out;
}

/** Largest distance (in px, city-block) from a region pixel to the region's border. */
function thickness(comp: number[], width: number, height: number): number {
  let minX = width, minY = height, maxX = 0, maxY = 0;
  for (const p of comp) {
    const x = p % width, y = (p / width) | 0;
    if (x < minX) minX = x; if (x > maxX) maxX = x;
    if (y < minY) minY = y; if (y > maxY) maxY = y;
  }
  const w = maxX - minX + 3, h = maxY - minY + 3;
  const d = new Uint16Array(w * h);
  for (const p of comp) d[((p / width | 0) - minY + 1) * w + (p % width) - minX + 1] = 65535;
  for (let y = 1; y < h - 1; y++) for (let x = 1; x < w - 1; x++) {
    const i = y * w + x;
    if (d[i]) d[i] = Math.min(d[i], d[i - 1] + 1, d[i - w] + 1);
  }
  let max = 0;
  for (let y = h - 2; y > 0; y--) for (let x = w - 2; x > 0; x--) {
    const i = y * w + x;
    if (d[i]) { d[i] = Math.min(d[i], d[i + 1] + 1, d[i + w] + 1); if (d[i] > max) max = d[i]; }
  }
  return max;
}

const isGlass = (rgba: Buffer, p: number): boolean => {
  const r = rgba[p * 4], g = rgba[p * 4 + 1], b = rgba[p * 4 + 2];
  // clear glass is light and colourless; gold, ribbons and tinted glass are not
  return r * 0.299 + g * 0.587 + b * 0.114 >= LIGHT && Math.max(r, g, b) - Math.min(r, g, b) <= NEUTRAL;
};

/** The product pixels within `r` px of the region: how many, and how many of them are light. */
function frameAround(comp: number[], product: Uint8Array, rgba: Buffer, width: number, height: number, r: number): { all: number; light: number } {
  const counted = new Set<number>();
  let light = 0;
  for (const p of comp) {
    const x = p % width, y = (p / width) | 0;
    for (let dy = -r; dy <= r; dy++) {
      const yy = y + dy;
      if (yy < 0 || yy >= height) continue;
      for (let dx = -r; dx <= r; dx++) {
        const xx = x + dx;
        if (xx < 0 || xx >= width) continue;
        const k = yy * width + xx;
        if (!product[k] || counted.has(k)) continue;
        counted.add(k);
        if (isGlass(rgba, k)) light++;
      }
    }
  }
  return { all: counted.size, light };
}

/** Share of light pixels among the product pixels within `r` px of the region. */
function lightShareAround(comp: number[], product: Uint8Array, rgba: Buffer, width: number, height: number, r: number): number {
  const frame = frameAround(comp, product, rgba, width, height, r);
  return frame.all ? frame.light / frame.all : 0;
}

const STEPS: Array<[number, number]> = [[-1, 0], [1, 0], [0, -1], [0, 1]];

interface Edge {
  /** Pixel edges towards the product (or the photo's edge) */
  contact: number;
  /** ...towards anything else */
  open: number;
  /** Open edges where the region ends at an outline */
  outlined: number;
  /** Open edges without an outline, towards the photo's background */
  fading: number;
  /** Open edges without an outline, towards more of what the photo closes off: the region was cut there */
  cut: number;
}

/**
 * How a region ends where it does not touch the product. Glass ends at a line that is
 * clearly darker than the background; a shadow fades into it.
 */
function edgeOf(
  comp: number[], inComp: Uint8Array, product: Uint8Array, outside: Uint8Array, tint: Uint8Array,
  width: number, height: number, reach: number,
): Edge {
  const edge: Edge = { contact: 0, open: 0, outlined: 0, fading: 0, cut: 0 };
  for (const p of comp) {
    const x = p % width, y = (p / width) | 0;
    for (const [dx, dy] of STEPS) {
      const qx = x + dx, qy = y + dy;
      if (qx < 0 || qy < 0 || qx >= width || qy >= height) { edge.contact++; continue; }
      const q = qy * width + qx;
      if (inComp[q]) continue;
      if (product[q]) { edge.contact++; continue; }
      edge.open++;
      // An outline is the region's first few pixels, walking in from its edge...
      let darkest = 0;
      for (let i = 0, px = x, py = y; i < reach && px >= 0 && py >= 0 && px < width && py < height; i++, px -= dx, py -= dy) {
        const k = py * width + px;
        if (!inComp[k]) break;
        if (tint[k] > darkest) darkest = tint[k];
      }
      // ...or the last few pixels beyond it, where the product stops a little short of the
      // outline (the floor of a base runs on under the walls the model kept)
      let background = false;
      for (let i = 0, px = qx, py = qy; i < reach && px >= 0 && py >= 0 && px < width && py < height; i++, px += dx, py += dy) {
        const k = py * width + px;
        if (product[k] || inComp[k]) break;
        if (outside[k]) { background = true; break; }
        if (tint[k] > darkest) darkest = tint[k];
      }
      if (darkest >= OUTLINE) edge.outlined++;
      else if (background) edge.fading++;
      else edge.cut++;
    }
  }
  return edge;
}

/**
 * A region's edges towards the product, and how many of them are seams: the photo has the
 * same colour on both sides, `reach` px each way, and no line between them. The mask ends
 * there for no reason the photo gives.
 */
function seamOf(
  comp: number[], inComp: Uint8Array, product: Uint8Array, rgba: Buffer, width: number, height: number, reach: number,
): { edges: number; seams: number } {
  let edges = 0, seams = 0;
  for (const p of comp) {
    const x = p % width, y = (p / width) | 0;
    for (const [dx, dy] of STEPS) {
      const qx = x + dx, qy = y + dy;
      if (qx < 0 || qy < 0 || qx >= width || qy >= height) continue;
      const q = qy * width + qx;
      if (inComp[q] || !product[q]) continue;
      edges++;
      let range = 0;
      const lo = [255, 255, 255], hi = [0, 0, 0];
      const take = (k: number) => {
        for (let c = 0; c < 3; c++) {
          const v = rgba[k * 4 + c];
          if (v < lo[c]) lo[c] = v;
          if (v > hi[c]) hi[c] = v;
          if (hi[c] - lo[c] > range) range = hi[c] - lo[c];
        }
      };
      for (let i = 0, px = x, py = y; i < reach && range <= SEAM && px >= 0 && py >= 0 && px < width && py < height; i++, px -= dx, py -= dy) {
        const k = py * width + px;
        if (!inComp[k]) break;
        take(k);
      }
      for (let i = 0, px = qx, py = qy; i < reach && range <= SEAM && px >= 0 && py >= 0 && px < width && py < height; i++, px += dx, py += dy) {
        const k = py * width + px;
        if (!product[k]) break;
        take(k);
      }
      if (range <= SEAM) seams++;
    }
  }
  return { edges, seams };
}

/** Sizes in pixels for one product: thresholds, and where it stands in the photo. */
interface Limits {
  minThick: number;
  maxThick: number;
  seal: number;
  /** How far around a region the product is looked at */
  around: number;
  /** The row its base starts at, its first row and its height */
  base: number;
  top: number;
  span: number;
}

/** What is measured of a region the photo closes off from its background. */
interface Region {
  size: number;
  /** Largest distance from a pixel of it to its edge */
  thick: number;
  /** Its first and last row */
  top: number;
  bottom: number;
  /** Pixels of it that are light and colourless in the photo */
  glass: number;
  /** Whether the product continues to the left and to the right of every pixel of it */
  between: boolean;
  edge: Edge;
  /** The same, looking twice as far for an outline: a small photo draws a soft line */
  edgeFar: Edge;
  /** Its edges towards the product, and how many of them the photo shows nothing at */
  seam: { edges: number; seams: number };
  /** The product pixels next to it */
  frame: { all: number; light: number };
  /** Pixels that are surely not background, and how far from the background's colour: the middle one, and the darkest tenth */
  tinted: number;
  tintMiddle: number;
  tintDark: number;
}

/** Whether a light, colourless region inside the product is glass the model left out. */
function isMissingGlass(r: Region, lim: Limits): boolean {
  // The model gave up in the middle of a plain surface: a good part of where its mask ends
  // has nothing in the photo to end at. A real gap meets the product at an edge the photo
  // shows. What closes such a region towards the background is looked for twice as far out
  const plain = r.seam.seams >= r.seam.edges * SEAM_SHARE;
  const edge = plain ? r.edgeFar : r.edge;
  const { frame } = r;
  // It is a part of the product: a good share of its edge is the product
  if (edge.contact < (edge.contact + edge.open) * CONTACT_SHARE) return false;
  // What surrounds it must be clear glass: the product next to it, and its own outline
  // where it faces the background (as wide a band as is looked at on the product's side)
  const framed = (frame.light + edge.outlined * lim.around) / Math.max(1, frame.all + edge.open * lim.around);
  if (framed < LIGHT_SHARE || frame.light < frame.all * FRAME_MIN) return false;
  // Mostly background-coloured: its pixels do not say glass. Either its place does: the
  // base's inside reaches down to the floor from the lower half, and a thin strip must be
  // the floor itself. Or its edge does: a plain surface. (Slivers higher up are filled
  // only when the product itself encloses them, see sealGlass.)
  const mostlyWhite = r.tinted < r.size * TINTED_SHARE;
  const inBase = r.bottom >= lim.base;
  const lowerHalf = r.top >= lim.top + 0.5 * lim.span;
  const wide = r.thick > lim.maxThick;
  if (mostlyWhite && !plain && !(inBase && (wide ? lowerHalf : r.top >= lim.base))) return false;
  // Clear glass is light and colourless. Darker glass (the lines a thick base bends the
  // light into) counts only in the base, between the product's walls: a dark region has
  // no outline to be judged by, so its place has to say it all
  if (r.glass < r.size * GLASS_SHARE && !(inBase && lowerHalf && r.between)) return false;
  // A fading edge is a shadow's (a few stray pixels do not make one). Only the floor
  // under the inside of a base may be that faint
  if (edge.fading > Math.max(lim.minThick, edge.open * FADING_SHARE) && !(mostlyWhite && inBase && wide)) return false;
  // Ending in the middle of what the photo closes off, with no outline: only a part of
  // something larger was found to be inside the product. Restoring a part of it would
  // leave a straight cut, so it stays as the model drew it
  if (edge.cut > lim.minThick && (edge.cut > (edge.open + edge.contact) * CUT_SHARE || edge.cut > edge.open * CUT_OPEN_SHARE)) return false;
  // One even grey all over is a drop shadow drawn into the photo; glass has light in it
  if (r.tinted >= r.size * EVEN_SHARE && r.tintDark <= r.tintMiddle * EVEN) return false;
  return true;
}

/**
 * Glass the model left out, found from the photo (2. and 3. at the top of this file): the
 * pixels to make opaque, or null when there are none.
 *
 * A region counts when the photo does not connect it to its background: it is not
 * background-coloured, or it is closed in by the product and by pixels that are not.
 * So a white base interior, its grey floor and the outline below them are one region,
 * judged together.
 */
function restorePieces(
  product: Uint8Array, width: number, height: number, rgba: Buffer, bg: [number, number, number],
  lim: Limits, queue: Int32Array,
): Uint8Array | null {
  const n = width * height;
  const tint = new Uint8Array(n);
  for (let p = 0; p < n; p++) {
    tint[p] = Math.max(Math.abs(rgba[p * 4] - bg[0]), Math.abs(rgba[p * 4 + 1] - bg[1]), Math.abs(rgba[p * 4 + 2] - bg[2]));
  }
  // Only a clean background tells glass from background by a few grey levels: with JPEG
  // noise or a gradient in it, nothing here is evidence. Measured on what is surely
  // background (reached from the photo's edge), so a piece at the edge does not count
  const background = floodFromBorder(width, height, (p) => !product[p] && tint[p] < TINT, queue);
  let reached = 0, noisy = 0;
  for (let p = 0; p < n; p++) if (background[p]) { reached++; if (tint[p] > CLEAN) noisy++; }
  if (reached < n * 0.05 || noisy > reached * NOISE_SHARE) return null;

  // What the photo closes off from its background, hairline breaks in an outline sealed
  const solid = new Uint8Array(n);
  for (let p = 0; p < n; p++) solid[p] = product[p] || tint[p] >= TINT ? 1 : 0;
  const sealed = invert(dilate(invert(dilate(solid, width, height, lim.seal)), width, height, lim.seal));
  const outside = floodFromBorder(width, height, (p) => !sealed[p], queue);

  // Inside the product: it continues to the left and to the right of the pixel, and above
  // or below it. A floor shadow or a reflection has the product above it and nowhere else;
  // a hollow in the product's side (next to a neck, under a cap) has it on one side only,
  // and what the model leaves out there is a shadow. In the base, three sides of any kind
  // are enough: a missing corner has the product above and beside it
  const rowMin = new Int32Array(height).fill(width), rowMax = new Int32Array(height).fill(-1);
  const colMin = new Int32Array(width).fill(height), colMax = new Int32Array(width).fill(-1);
  for (let p = 0; p < n; p++) {
    if (!product[p]) continue;
    const x = p % width, y = (p / width) | 0;
    if (x < rowMin[y]) rowMin[y] = x; if (x > rowMax[y]) rowMax[y] = x;
    if (y < colMin[x]) colMin[x] = y; if (y > colMax[x]) colMax[x] = y;
  }
  const candidates = new Uint8Array(n); // 1: between the product's sides, 2: only by the base's rule
  let any = false;
  for (let p = 0; p < n; p++) {
    if (product[p] || outside[p]) continue;
    const x = p % width, y = (p / width) | 0;
    const left = x > rowMin[y], right = x < rowMax[y], up = y > colMin[x], down = y < colMax[x];
    const sides = (left ? 1 : 0) + (right ? 1 : 0) + (up ? 1 : 0) + (down ? 1 : 0);
    if (sides < 3) continue;
    if (left && right) candidates[p] = 1;
    else if (y >= lim.base) candidates[p] = 2;
    else continue;
    any = true;
  }
  if (!any) return null;

  const pieces = new Uint8Array(n);
  const inComp = new Uint8Array(n);
  let found = false;
  for (const comp of regions(candidates, width, queue)) {
    // The model's soft edge leaves a thin band of such pixels around every product, and a
    // speck is too small to judge
    if (comp.length < Math.max(MIN_AREA, lim.minThick * lim.minThick)) continue;
    const thick = thickness(comp, width, height);
    if (thick < lim.minThick) continue;
    let glass = 0, lowest = 0, highest = height, between = true;
    const tints: number[] = [];
    for (const p of comp) {
      if (isGlass(rgba, p)) glass++;
      if (tint[p] >= TINT) tints.push(tint[p]);
      if (p > lowest) lowest = p;
      if (p < highest * width) highest = (p / width) | 0;
      if (candidates[p] === 2) between = false;
    }
    for (const p of comp) inComp[p] = 1;
    const edge = edgeOf(comp, inComp, product, outside, tint, width, height, lim.around);
    const edgeFar = edgeOf(comp, inComp, product, outside, tint, width, height, lim.around * 2);
    const seam = seamOf(comp, inComp, product, rgba, width, height, lim.around * 2);
    for (const p of comp) inComp[p] = 0;
    const frame = frameAround(comp, product, rgba, width, height, lim.around);
    tints.sort((a, b) => a - b);
    const region: Region = {
      size: comp.length, thick, top: highest, bottom: (lowest / width) | 0, glass, between, edge, edgeFar, seam, frame,
      tinted: tints.length, tintMiddle: tints[tints.length >> 1] ?? 0, tintDark: tints[Math.floor(tints.length * 0.9)] ?? 0,
    };
    if (!isMissingGlass(region, lim)) continue;
    for (const p of comp) pieces[p] = 1;
    found = true;
  }
  return found ? pieces : null;
}

/**
 * Returns a copy of the model's mask with missing clear glass made opaque.
 * `rgba` is the photo at the mask's size. Photos without a uniform light background
 * are returned unchanged.
 */
export function sealGlass(matte: Buffer, width: number, height: number, rgba: Buffer): Buffer {
  const n = width * height;
  const bg = borderColour(rgba, width, height);
  if (Math.min(...bg) < 230) return matte; // not a white studio shot

  const scale = Math.max(width, height) / 720;
  const around = Math.max(2, Math.round(3 * scale));

  const product = new Uint8Array(n);
  let minX = width, minY = height, maxX = -1, maxY = -1;
  for (let p = 0; p < n; p++) {
    if (matte[p] < 128) continue;
    product[p] = 1;
    const x = p % width, y = (p / width) | 0;
    if (x < minX) minX = x; if (x > maxX) maxX = x;
    if (y < minY) minY = y; if (y > maxY) maxY = y;
  }
  if (maxX < 0) return matte;
  // Real gaps between parts scale with the product, not the photo
  const size = Math.max(maxX - minX, maxY - minY);
  const maxThick = Math.round(MAX_THICK * size);
  const minThick = Math.max(2, Math.round(MIN_THICK * size));
  const bgLike = (p: number) => Math.max(
    Math.abs(rgba[p * 4] - bg[0]), Math.abs(rgba[p * 4 + 1] - bg[1]), Math.abs(rgba[p * 4 + 2] - bg[2]),
  ) <= BG_TOLERANCE;

  const queue = new Int32Array(n);
  const filled = new Uint8Array(n);
  const seal = Math.max(1, Math.round(SEAL * size));
  const span = Math.max(1, maxY - minY);
  const base = minY + BASE * span;

  // What the photo shows to be glass first: a restored piece can be what closes a hole
  const pieces = restorePieces(product, width, height, rgba, bg, { minThick, maxThick, seal, around, base, top: minY, span }, queue);
  if (pieces) for (let p = 0; p < n; p++) if (pieces[p]) { filled[p] = 1; product[p] = 1; }

  // Holes: parts the model left out that are surrounded by the product. A small closing
  // first seals hairline breaks in faint glass outlines, so a bite that leaks out through
  // a crack still counts as enclosed.
  const sealed = invert(dilate(invert(dilate(product, width, height, seal)), width, height, seal));
  const outside = floodFromBorder(width, height, (p) => !sealed[p], queue);
  const holes = new Uint8Array(n);
  for (let p = 0; p < n; p++) if (!product[p] && !outside[p]) holes[p] = 1;

  for (const hole of regions(holes, width, queue)) {
    // A gap you can see through shows the photo's background colour; a hole without any
    // is just a dark or coloured detail the model was unsure about, and stays as it is
    let white = 0, first = n, last = 0;
    for (const p of hole) {
      if (bgLike(p)) white++;
      if (p < first) first = p;
      if (p > last) last = p;
    }
    if (white < hole.length * WHITE_SHARE) continue;
    const t = thickness(hole, width, height);
    if (t < minThick) continue;
    // A sliver anywhere; a wide hole only as the inside of a base (it reaches down into
    // the base from the product's lower half). A tall opening that happens to end low,
    // like the inside of a frame, is a real gap
    if (t > maxThick && !(((last / width) | 0) >= base && ((first / width) | 0) >= minY + 0.5 * span)) continue;
    if (lightShareAround(hole, product, rgba, width, height, around) >= LIGHT_SHARE) for (const p of hole) filled[p] = 1;
  }

  const out = Buffer.from(matte);
  // Also make the model's half-transparent rim around a filled part opaque, so no faint
  // ring or seam is left where it was
  const rim = dilate(filled, width, height, around);
  let head = 0, tail = 0;
  const seen = new Uint8Array(n);
  for (let p = 0; p < n; p++) {
    if (filled[p] || (rim[p] && (matte[p] >= 128 || !outside[p]))) { out[p] = 255; seen[p] = 1; queue[tail++] = p; }
  }
  if (tail === 0) return out;

  // ...and the haze around it: the model fades out over a wide band before it gives up on
  // glass, so a restored part would sit in a half-transparent halo. Followed from the
  // filled part through half-transparent product that is clear glass in the photo,
  // staying clear of anything still transparent (the product's own soft outer edge is
  // not haze)
  const clear = new Uint8Array(n);
  for (let p = 0; p < n; p++) clear[p] = out[p] < 128 ? 1 : 0;
  const nearClear = dilate(clear, width, height, around);
  const visit = (q: number) => {
    if (seen[q] || nearClear[q] || out[q] < 128 || out[q] >= HAZE || !isGlass(rgba, q)) return;
    seen[q] = 1;
    out[q] = 255;
    queue[tail++] = q;
  };
  while (head < tail) {
    const p = queue[head++], x = p % width;
    if (x > 0) visit(p - 1);
    if (x < width - 1) visit(p + 1);
    if (p >= width) visit(p - width);
    if (p < n - width) visit(p + width);
  }
  return out;
}
