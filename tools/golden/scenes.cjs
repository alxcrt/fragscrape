/**
 * Synthetic studio photos and model masks for the golden data of the image code
 * (glass_seal.cjs, image_process.cjs).
 *
 * A scene is a size and a list of drawing steps, in whole numbers only, so that the Rust
 * tests (src/catalog/synthetic_test.rs) draw exactly the same pixels from the same JSON:
 *
 *   ['fill', r, g, b]                               the whole photo
 *   ['rect', x0, y0, x1, y1, paint, alpha]          x1 and y1 exclusive; paint null leaves the photo,
 *   ['ellipse', cx, cy, rx, ry, paint, alpha]       alpha -1 leaves the mask
 *   ['noise', seed, amp, mode]                      grey noise of +-amp on the photo: 0 everywhere,
 *                                                   1 where the mask is 0, 2 a value per channel
 *   ['matteNoise', seed, amp]                       noise of +-amp on the mask where it is neither 0 nor 255
 *   ['blurMatte', r] / ['blurPhoto', r]             box blur, radius r, whole-number means
 *
 *   paint: ['flat', r, g, b] | ['vgrad', r0, g0, b0, r1, g1, b1] | ['hgrad', ...]
 *        | ['glassy', base, period, num, den]       grey of base - floor((x % period) * num / den)
 *        | ['stripes', period, on, paintA, paintB]  paintA where x % period < on, else paintB
 */

function mulberry32(seed) {
  let a = seed | 0;
  return () => {
    a = (a + 0x6d2b79f5) | 0;
    let t = Math.imul(a ^ (a >>> 15), 1 | a);
    t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
    return (t ^ (t >>> 14)) >>> 0;
  };
}

const clamp = (v) => (v < 0 ? 0 : v > 255 ? 255 : v);

function colourAt(paint, x, y, box) {
  switch (paint[0]) {
    case 'flat': return [paint[1], paint[2], paint[3]];
    case 'vgrad':
    case 'hgrad': {
      const t = paint[0] === 'vgrad' ? y - box.y0 : x - box.x0;
      const len = Math.max(1, (paint[0] === 'vgrad' ? box.y1 - box.y0 : box.x1 - box.x0) - 1);
      return [0, 1, 2].map((c) => clamp(paint[1 + c] + Math.floor(((paint[4 + c] - paint[1 + c]) * t) / len)));
    }
    case 'glassy': {
      const v = clamp(paint[1] - Math.floor(((x % paint[2]) * paint[3]) / paint[4]));
      return [v, v, v];
    }
    case 'stripes': return colourAt(x % paint[1] < paint[2] ? paint[3] : paint[4], x, y, box);
    default: throw new Error(`paint ${paint[0]}`);
  }
}

function boxBlur(data, width, height, channels, stride, r) {
  const pass = (src, horizontal) => {
    const out = Uint8Array.from(src);
    for (let y = 0; y < height; y++) {
      for (let x = 0; x < width; x++) {
        for (let c = 0; c < channels; c++) {
          let sum = 0, count = 0;
          for (let d = -r; d <= r; d++) {
            const xx = horizontal ? x + d : x, yy = horizontal ? y : y + d;
            if (xx < 0 || yy < 0 || xx >= width || yy >= height) continue;
            sum += src[(yy * width + xx) * stride + c];
            count++;
          }
          out[(y * width + x) * stride + c] = Math.floor(sum / count);
        }
      }
    }
    return out;
  };
  return pass(pass(data, true), false);
}

/** The photo (RGBA, opaque) and the mask a scene describes. */
function draw(scene) {
  const { width, height } = scene, n = width * height;
  let rgba = new Uint8Array(n * 4).fill(255);
  let matte = new Uint8Array(n);
  const put = (x, y, paint, alpha, box) => {
    if (x < 0 || y < 0 || x >= width || y >= height) return;
    const p = y * width + x;
    if (paint) {
      const c = colourAt(paint, x, y, box);
      rgba[p * 4] = c[0]; rgba[p * 4 + 1] = c[1]; rgba[p * 4 + 2] = c[2];
    }
    if (alpha >= 0) matte[p] = alpha;
  };
  for (const op of scene.ops) {
    switch (op[0]) {
      case 'fill':
        for (let p = 0; p < n; p++) { rgba[p * 4] = op[1]; rgba[p * 4 + 1] = op[2]; rgba[p * 4 + 2] = op[3]; }
        break;
      case 'rect': {
        const [, x0, y0, x1, y1, paint, alpha] = op;
        const box = { x0, y0, x1, y1 };
        for (let y = y0; y < y1; y++) for (let x = x0; x < x1; x++) put(x, y, paint, alpha, box);
        break;
      }
      case 'ellipse': {
        const [, cx, cy, rx, ry, paint, alpha] = op;
        const box = { x0: cx - rx, y0: cy - ry, x1: cx + rx + 1, y1: cy + ry + 1 };
        for (let y = box.y0; y < box.y1; y++) {
          for (let x = box.x0; x < box.x1; x++) {
            if ((x - cx) * (x - cx) * ry * ry + (y - cy) * (y - cy) * rx * rx <= rx * rx * ry * ry) put(x, y, paint, alpha, box);
          }
        }
        break;
      }
      case 'noise': {
        const [, seed, amp, mode] = op;
        const next = mulberry32(seed);
        for (let p = 0; p < n; p++) {
          const v = [0, 0, 0].map(() => (next() % (2 * amp + 1)) - amp);
          if (mode === 1 && matte[p] !== 0) continue;
          for (let c = 0; c < 3; c++) rgba[p * 4 + c] = clamp(rgba[p * 4 + c] + (mode === 2 ? v[c] : v[0]));
        }
        break;
      }
      case 'matteNoise': {
        const [, seed, amp] = op;
        const next = mulberry32(seed);
        for (let p = 0; p < n; p++) {
          const v = (next() % (2 * amp + 1)) - amp;
          if (matte[p] > 0 && matte[p] < 255) matte[p] = clamp(matte[p] + v);
        }
        break;
      }
      case 'blurMatte': matte = boxBlur(matte, width, height, 1, 1, op[1]); break;
      case 'blurPhoto': rgba = boxBlur(rgba, width, height, 3, 4, op[1]); break;
      default: throw new Error(`step ${op[0]}`);
    }
  }
  return { rgba: Buffer.from(rgba), matte: Buffer.from(matte) };
}

const flat = (r, g, b) => ['flat', r, g, b];
const grey = (v) => flat(v, v, v);

/**
 * The scenes of the Jest tests of sealGlass, at any size (`s` px per 240) and with their
 * measures moved about by `j`: what each kind of repair was written for.
 */
function designed(kind, size, rnd) {
  const s = size / 240;
  const j = (v, by = 2) => Math.round(v * s) + (rnd() % (2 * by + 1)) - by;
  const R = (x0, y0, x1, y1, paint, alpha = -1) => ['rect', Math.round(x0 * s), Math.round(y0 * s), Math.round(x1 * s), Math.round(y1 * s), paint, alpha];
  const GOLD = flat(190, 150, 100), LIQUID = flat(240, 225, 150), GLASS = grey(247), WHITE = grey(255);
  const glassy = ['glassy', 249, Math.max(2, Math.round(40 * s)), 24, Math.max(1, Math.round(40 * s))];
  const outline = (v = 215) => grey(v + (rnd() % 7) - 3);
  const ops = [];
  const glassBase = () => {
    ops.push(R(100, 10, 140, 40, GOLD, 255), R(80, 40, 160, 140, GOLD, 255));
    ops.push(R(80, 140, 160, 230, GLASS, 255), R(80, 230, 160, 240, ['vgrad', 243, 243, 243, 207, 207, 207], 255));
    ops.push(R(80, 140, 82, 240, outline(), 255), R(158, 140, 160, 240, outline(), 255));
  };
  const clearBody = () => ops.push(R(100, 10, 140, 40, GOLD, 255), R(60, 40, 180, 220, grey(240), 255));
  const gate = (v = 240) => ops.push(R(60, 40, 180, 50, grey(v), 255), R(60, 50, 70, 220, grey(v), 255), R(170, 50, 180, 220, grey(v), 255));
  const base = (wallsTo = 220) => ops.push(R(70, 60, 170, 180, LIQUID, 255), R(70, 180, 170, 220, WHITE, 0), R(70, 180, 76, wallsTo, grey(245), 255), R(164, 180, 170, wallsTo, grey(245), 255));
  const bitten = (line) => {
    ops.push(R(100, 10, 140, 40, GOLD, 255), R(60, 40, 180, 220, grey(253), 255));
    ops.push(R(60, 40, 64, 220, grey(200), 255), R(176, 40, 180, 220, grey(200), 255), R(60, 216, 180, 220, grey(200), 255));
    ops.push(R(60, 40, 180, 44, line, 255), R(140, 44, 174, 110, grey(253), 0), R(140, 40, 174, 44, line, 0));
  };
  const box = (x0, y0, x1, y1) => [j(x0), j(y0), j(x1), j(y1)].map((v) => Math.max(0, Math.min(size, v)));
  const M = (x0, y0, x1, y1, alpha, paint = null) => { const b = box(x0, y0, x1, y1); return ['rect', b[0], b[1], Math.max(b[2], b[0] + 1), Math.max(b[3], b[1] + 1), paint, alpha]; };
  switch (kind) {
    case 'base-piece': glassBase(); ops.push(M(105, 200, 135, 240, 0)); break;
    case 'base-piece-noisy': glassBase(); ops.push(M(105, 200, 135, 240, 0), ['noise', rnd(), 2, 1]); break;
    case 'window-glass': clearBody(); ops.push(M(100, 100, 140, 140, 0, glassy)); break;
    case 'window-shadow': clearBody(); ops.push(M(100, 100, 140, 140, 0, grey(232))); break;
    case 'speck': clearBody(); ops.push(M(100, 100, 106, 106, 0, ['stripes', 3, 1, grey(225), grey(245)])); break;
    case 'window-in-gold': ops.push(R(60, 40, 180, 220, GOLD, 255), M(100, 100, 140, 140, 0, glassy)); break;
    case 'free-glass': gate(); ops.push(M(100, 100, 140, 140, 0, grey(200)), M(102, 102, 138, 138, 0, glassy)); break;
    case 'fading-shadow': gate(); ops.push(R(70, 50, 170, 90, ['vgrad', 225, 225, 225, 250, 250, 250], 0)); break;
    case 'hollow-side':
      ops.push(R(60, 20, 180, 40, grey(240), 255), R(110, 40, 130, 70, grey(240), 255), R(60, 70, 180, 220, grey(240), 255));
      ops.push(R(80, 40, 110, 70, glassy, 0), R(80, 40, 82, 70, grey(200), 0), R(70, 220, 170, 232, glassy, 0), R(70, 230, 170, 232, grey(200), 0));
      break;
    case 'cut-glass':
      ops.push(R(60, 40, 180, 160, grey(240), 255), R(60, 160, 180, 220, ['glassy', 250, 6, 1, 1], 0), R(60, 160, 66, 190, null, 255), R(174, 160, 180, 190, null, 255));
      break;
    case 'dark-base': ops.push(R(70, 60, 170, 180, LIQUID, 255), R(70, 180, 170, 220, grey(245), 255), M(76, 180, 164, 216, 0, ['stripes', 6, 2, grey(150), glassy])); break;
    case 'dark-higher': clearBody(); ops.push(M(100, 60, 140, 100, 0, ['stripes', 6, 2, grey(150), glassy])); break;
    case 'base-floor': base(); ops.push(R(76, 214, 164, 218, grey(245), 0), R(76, 218, 164, 220, grey(160), 0)); break;
    case 'base-outline-below': base(214); ops.push(R(70, 214, 170, 216, grey(160), 0)); break;
    case 'base-kept-outline': base(); ops.push(R(76, 216, 164, 220, grey(200), 255), ['noise', rnd(), 2, 1]); break;
    case 'base-open': base(); break;
    case 'bitten': bitten(grey(200)); break;
    case 'bitten-edged':
      bitten(grey(200));
      ops.push(R(140, 44, 142, 110, grey(215), 255), R(172, 44, 174, 110, grey(215), 255), R(140, 108, 174, 110, grey(215), 255), R(142, 44, 172, 108, null, 0));
      break;
    case 'bitten-soft': bitten(['vgrad', 249, 249, 249, 215, 215, 215]); break;
    case 'bitten-open': bitten(WHITE); break;
    case 'pillars-piece': gate(215); ops.push(R(70, 50, 170, 100, glassy, 0), R(70, 96, 170, 100, outline(), 0)); break;
    case 'hollow-stopper': ops.push(R(100, 10, 140, 50, grey(245), 255), M(110, 20, 130, 40, 0, WHITE), R(60, 50, 180, 220, LIQUID, 255)); break;
    case 'frame': ops.push(R(60, 20, 180, 230, grey(245), 255), M(80, 40, 160, 215, 0, WHITE)); break;
    case 'sliver': ops.push(R(60, 40, 180, 220, grey(240), 255), M(64, 60, 70, 200, 0, WHITE)); break;
    case 'sliver-in-gold': ops.push(R(60, 40, 180, 220, GOLD, 255), M(64, 60, 70, 200, 0, WHITE)); break;
    case 'hazy': glassBase(); ops.push(R(80, 130, 160, 240, null, 200), M(105, 200, 135, 240, 0)); break;
    case 'hazy-unrestored': glassBase(); ops.push(R(80, 180, 160, 240, null, 200)); break;
    case 'not-studio': ops.push(['fill', 180, 180, 180], R(80, 40, 160, 220, GOLD, 255), M(100, 100, 140, 140, 0)); break;
    default: throw new Error(`scene ${kind}`);
  }
  return { name: `${kind}-${size}`, width: size, height: size, ops };
}

const DESIGNED = [
  'base-piece', 'base-piece-noisy', 'window-glass', 'window-shadow', 'speck', 'window-in-gold', 'free-glass', 'fading-shadow', 'hollow-side',
  'cut-glass', 'dark-base', 'dark-higher', 'base-floor', 'base-outline-below', 'base-kept-outline', 'base-open', 'bitten', 'bitten-edged',
  'bitten-soft', 'bitten-open', 'pillars-piece', 'hollow-stopper', 'frame', 'sliver', 'sliver-in-gold', 'hazy', 'hazy-unrestored', 'not-studio',
];

/** A bottle nobody designed: parts, a background and the model's mistakes, all by chance. */
function random(seed, width, height) {
  const rnd = mulberry32(seed);
  const ri = (a, b) => (b <= a ? a : a + (rnd() % (b - a + 1)));
  const chance = (percent) => rnd() % 100 < percent;
  const pick = (list) => list[rnd() % list.length];
  const ops = [];
  const background = pick(['white', 'white', 'white', 'white', 'near', 'cream', 'grey', 'gradient']);
  if (background === 'near') ops.push(['fill', 252, 252, 252]);
  if (background === 'cream') ops.push(['fill', 246, 243, 236]);
  if (background === 'grey') { const v = ri(120, 225); ops.push(['fill', v, v, v]); }
  if (background === 'gradient') ops.push(['rect', 0, 0, width, height, ['vgrad', 255, 255, 255, ri(225, 250), ri(225, 250), ri(225, 250)], -1]);

  // The bottle's box, and its parts from the top
  const bw = Math.max(1, ri(Math.ceil(width * 0.2), Math.ceil(width * 0.8)));
  const bh = Math.max(1, ri(Math.ceil(height * 0.35), Math.ceil(height * (chance(25) ? 1.0 : 0.9))));
  const x0 = ri(0, width - bw), y0 = chance(15) ? 0 : ri(0, height - bh);
  const x1 = x0 + bw, y1 = chance(20) ? height : Math.min(height, y0 + bh);
  const capH = Math.floor(bh * ri(8, 22) / 100), neckH = Math.floor(bh * ri(0, 10) / 100);
  const capW = Math.max(1, Math.floor(bw * ri(25, 100) / 100)), capX = x0 + Math.floor((bw - capW) / 2);
  const capPaint = pick([flat(190, 150, 100), flat(20, 20, 22), ['hgrad', 150, 150, 155, 235, 235, 238], grey(245), flat(120, 30, 40)]);
  const bodyTop = y0 + capH + neckH;
  const glassGrey = ri(236, 250);
  const bodyPaint = pick([
    grey(glassGrey), ['glassy', 249, ri(8, 40), ri(1, 3), ri(2, 5)], flat(240, 225, 150), ['vgrad', 250, 240, 200, 225, 170, 90], grey(253),
    flat(250, 220, 225), flat(190, 150, 100), ['stripes', ri(4, 9), 2, grey(ri(150, 215)), grey(glassGrey)],
  ]);
  ops.push(['rect', capX, y0, capX + capW, y0 + capH, capPaint, 255]);
  if (neckH > 0) { const nw = Math.max(1, Math.floor(capW * ri(30, 80) / 100)), nx = x0 + Math.floor((bw - nw) / 2); ops.push(['rect', nx, y0 + capH, nx + nw, bodyTop, grey(ri(235, 248)), 255]); }
  if (chance(25)) ops.push(['ellipse', x0 + Math.floor(bw / 2), Math.floor((bodyTop + y1) / 2), Math.floor(bw / 2), Math.max(1, Math.floor((y1 - bodyTop) / 2)), bodyPaint, 255]);
  else ops.push(['rect', x0, bodyTop, x1, y1, bodyPaint, 255]);
  const line = Math.max(1, Math.round(Math.max(width, height) / ri(90, 240)));
  if (chance(70)) {
    const v = ri(150, 225);
    ops.push(['rect', x0, bodyTop, x0 + line, y1, grey(v), 255], ['rect', x1 - line, bodyTop, x1, y1, grey(v), 255]);
    if (chance(60)) ops.push(['rect', x0, y1 - line, x1, y1, grey(v), 255]);
    if (chance(40)) ops.push(['rect', x0, bodyTop, x1, bodyTop + line, grey(v), 255]);
  }
  // A heavy base of glass
  const baseH = Math.floor((y1 - bodyTop) * ri(8, 30) / 100);
  if (chance(55) && baseH > 1) ops.push(['rect', x0 + line, y1 - baseH, x1 - line, y1, pick([grey(ri(240, 250)), ['vgrad', 247, 247, 247, 210, 210, 210], ['glassy', 249, ri(6, 30), 1, 2], grey(255)]), 255]);
  // A label
  if (chance(50)) {
    const lw = Math.floor(bw * ri(40, 80) / 100), lh = Math.floor((y1 - bodyTop) * ri(15, 40) / 100), lx = x0 + Math.floor((bw - lw) / 2), ly = bodyTop + Math.floor((y1 - bodyTop - lh) * ri(20, 70) / 100);
    ops.push(['rect', lx, ly, lx + lw, ly + lh, pick([grey(255), flat(245, 240, 228), flat(30, 30, 30), flat(190, 150, 100)]), 255]);
    if (chance(60) && lh > 6) ops.push(['rect', lx + Math.floor(lw / 6), ly + Math.floor(lh / 3), lx + lw - Math.floor(lw / 6), ly + Math.floor(lh / 3) + Math.max(1, Math.floor(lh / 8)), ['stripes', ri(3, 7), ri(1, 3), grey(40), grey(250)], 255]);
  }
  // A ring in the cap: a real gap
  if (chance(20) && capW > 8 && capH > 8) ops.push(['ellipse', capX + Math.floor(capW / 2), y0 + Math.floor(capH / 2), Math.floor(capW / 4), Math.floor(capH / 4), grey(255), 0]);
  // A shadow on the floor or beside the bottle
  if (chance(35)) ops.push(['ellipse', x0 + Math.floor(bw / 2) + ri(-line * 4, line * 4), Math.min(height - 1, y1 + ri(0, line * 3)), Math.floor(bw * ri(40, 75) / 100), Math.max(1, Math.floor(bh / ri(14, 30))), grey(ri(215, 245)), pick([-1, -1, 0, 40, 90])]);

  // What the model gets wrong
  const inBody = (wPct, hPct) => {
    const w = Math.max(1, Math.floor(bw * wPct / 100)), h = Math.max(1, Math.floor((y1 - bodyTop) * hPct / 100));
    const x = ri(x0, Math.max(x0, x1 - w)), y = ri(bodyTop, Math.max(bodyTop, y1 - h));
    return [x, y, x + w, y + h];
  };
  const mistakes = ri(0, 4);
  for (let i = 0; i < mistakes; i++) {
    const kind = pick(['hole', 'hole', 'bite', 'sliver', 'haze', 'window', 'base', 'plain', 'speck', 'soft']);
    if (kind === 'hole') { const b = inBody(ri(5, 50), ri(5, 40)); ops.push(['rect', ...b, null, pick([0, 0, 10, 60, 100])]); }
    if (kind === 'window') { const b = inBody(ri(10, 40), ri(10, 40)); ops.push(['rect', ...b, pick([grey(255), ['glassy', 249, ri(6, 40), 3, 5], grey(ri(225, 245)), ['vgrad', 225, 225, 225, 252, 252, 252]]), 0]); }
    if (kind === 'bite') { const w = Math.max(1, Math.floor(bw * ri(15, 60) / 100)), h = Math.max(1, Math.floor((y1 - bodyTop) * ri(8, 40) / 100)), x = ri(x0, x1 - w); ops.push(['rect', x, y1 - h, x + w, y1, chance(40) ? grey(ri(240, 255)) : null, 0]); }
    if (kind === 'sliver') { const t = ri(1, Math.max(1, line * 3)), x = chance(50) ? x0 + line + ri(0, 2) : x1 - line - t - ri(0, 2); ops.push(['rect', x, bodyTop + ri(0, line * 4), x + t, y1 - ri(0, line * 4), grey(255), 0]); }
    if (kind === 'haze') { const b = inBody(ri(20, 100), ri(10, 60)); ops.push(['rect', ...b, null, ri(130, 249)]); }
    if (kind === 'base' && baseH > 2) ops.push(['rect', x0 + line * ri(1, 3), y1 - baseH + ri(0, line), x1 - line * ri(1, 3), y1 - ri(0, line * 2), chance(50) ? grey(255) : null, 0]);
    if (kind === 'plain') { const w = Math.max(1, Math.floor(bw * ri(15, 45) / 100)), h = Math.max(1, Math.floor((y1 - bodyTop) * ri(15, 45) / 100)), x = chance(50) ? x0 + line : x1 - line - w; ops.push(['rect', x, bodyTop + (chance(50) ? 0 : line), x + w, bodyTop + h, null, 0]); }
    if (kind === 'speck') { const b = inBody(3, 3); ops.push(['rect', ...b, grey(ri(200, 255)), 0]); }
    if (kind === 'soft') ops.push(['blurMatte', ri(1, 2)]);
  }
  if (chance(30)) ops.push(['blurPhoto', 1]);
  if (chance(35)) ops.push(['noise', rnd(), ri(1, 3), pick([0, 1, 2])]);
  if (chance(30)) ops.push(['blurMatte', ri(1, 3)]);
  if (chance(20)) ops.push(['matteNoise', rnd(), ri(1, 12)]);
  return { name: `random-${seed}-${width}x${height}`, width, height, ops };
}

/** Pictures with no product, nothing but product, and hardly any pixels. */
function degenerate() {
  const scenes = [];
  for (const [w, h] of [[1, 1], [2, 2], [1, 7], [7, 1], [3, 3], [5, 2], [16, 16], [40, 30]]) {
    scenes.push({ name: `empty-${w}x${h}`, width: w, height: h, ops: [] });
    scenes.push({ name: `full-${w}x${h}`, width: w, height: h, ops: [['rect', 0, 0, w, h, null, 255]] });
    scenes.push({ name: `full-grey-${w}x${h}`, width: w, height: h, ops: [['rect', 0, 0, w, h, grey(120), 255]] });
    scenes.push({ name: `soft-${w}x${h}`, width: w, height: h, ops: [['rect', 0, 0, w, h, null, 127], ['rect', 0, 0, Math.ceil(w / 2), h, grey(244), 128]] });
    scenes.push({ name: `dot-${w}x${h}`, width: w, height: h, ops: [['rect', w >> 1, h >> 1, (w >> 1) + 1, (h >> 1) + 1, grey(30), 255]] });
  }
  return scenes;
}

/** Every scene of the golden data, the same on every run. */
function all() {
  const scenes = degenerate();
  const rnd = mulberry32(20261206);
  // The scenes of the Jest tests as they are, then at other sizes with their measures moved about
  for (const kind of DESIGNED) scenes.push(designed(kind, 240, () => 2));
  for (const size of [240, 120, 167, 360, 96, 480]) for (const kind of DESIGNED) scenes.push(designed(kind, size, rnd));
  const sizes = [[24, 24], [32, 48], [48, 32], [64, 64], [20, 90], [90, 20], [100, 100], [128, 96], [150, 220], [200, 200], [240, 240], [256, 384], [320, 200], [400, 400]];
  for (let i = 0; i < 260; i++) { const [w, h] = sizes[i % sizes.length]; scenes.push(random(1000 + i, w, h)); }
  for (const [i, [w, h]] of [[720, 720], [1024, 1024], [960, 1440], [1440, 960]].entries()) {
    scenes.push(random(5000 + i, w, h), random(6000 + i, w, h));
    scenes.push(designed(DESIGNED[i * 5], Math.min(w, h), rnd), designed('bitten', Math.min(w, h), rnd), designed('base-floor', Math.min(w, h), rnd));
  }
  scenes.forEach((scene, i) => { scene.name = `${String(i).padStart(3, '0')}-${scene.name}`; });
  return scenes;
}

/** A scene as it is written into a golden file: a line per drawing step. */
const written = (scene) => ({ name: scene.name, width: scene.width, height: scene.height, ops: scene.ops.map((op) => JSON.stringify(op)) });

module.exports = { mulberry32, draw, designed, random, all, written, DESIGNED };
