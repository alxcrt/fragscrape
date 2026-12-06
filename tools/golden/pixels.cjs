/**
 * Golden data for src/pixels, from sharp (the oracle's): what the kit must decode, resize
 * and encode as sharp does.
 *
 *   files/            pictures in every form the service is sent (made here, by sharp)
 *   expected/         sharp's pixels where the kit's can only be close, as lossless WebP
 *   decode.json       each file's metadata and pixels (their SHA-256 where they must be the same)
 *   resize.json       sharp's resizes, to be matched closely (PSNR and SSIM, see the tests)
 *   fit_inside.json   the sizes of sharp's `fit: 'inside'`
 *   ops.json          flatten, greyscale, extract, extend, threshold, trim, composite, blur on noise
 *   encode.json       sharp's files at the service's settings: bytes and closeness to the source
 *
 * Pictures are drawn (photos.cjs) or noise from a seed; nothing is downloaded.
 *
 *   mise exec node@22 -- node tools/golden/pixels.cjs
 */
const fs = require('fs');
const path = require('path');
const crypto = require('crypto');
const photos = require('./photos.cjs');
const { mulberry32 } = require('./scenes.cjs');

const { sharp } = photos;
const dir = path.join(__dirname, '../../tests/golden/pixels');
const PHOTOS = '../image_process/photos';
const write = (name, value) => fs.writeFileSync(path.join(dir, name), `${JSON.stringify(value, null, 1)}\n`);
const sha256 = (buffer) => crypto.createHash('sha256').update(buffer).digest('hex');
let stored = 0;
const store = (name, body) => { fs.mkdirSync(path.dirname(path.join(dir, name)), { recursive: true }); fs.writeFileSync(path.join(dir, name), body); stored += body.length; return name; };
/** sharp's pixels, kept losslessly. */
const keep = async (name, data, info) => store(`expected/${name}.webp`, await sharp(data, { raw: { width: info.width, height: info.height, channels: info.channels } }).webp({ lossless: true, effort: 6 }).toBuffer());

/** Bytes from a seed, as the Rust tests draw them. */
function noise(seed, length) {
  const next = mulberry32(seed), out = Buffer.alloc(length);
  for (let i = 0; i < length; i++) out[i] = next() & 255;
  return out;
}

function psnr(a, b) {
  let squares = 0;
  for (let i = 0; i < a.length; i++) squares += (a[i] - b[i]) ** 2;
  return squares ? 10 * Math.log10(65025 / (squares / a.length)) : null;
}

async function decode() {
  const svg = (o) => sharp(photos.bottleSvg(o));
  const base = await svg({ width: 160, height: 120, style: 0 }).flatten({ background: '#ffffff' }).png().toBuffer();
  const odd = await svg({ width: 157, height: 113, style: 3 }).flatten({ background: '#f4f1ec' }).png().toBuffer();
  const cut = await svg({ width: 128, height: 128, style: 2, transparent: true }).png().toBuffer();
  const arrow = await sharp(Buffer.from('<svg xmlns="http://www.w3.org/2000/svg" width="12" height="8"><rect width="12" height="8" fill="#204060"/><path d="M1 1 L8 1 L8 4 L1 4 Z" fill="#f0c020"/><rect x="9" y="5" width="2" height="2" fill="#e03020"/></svg>')).flatten({ background: '#000000' }).png().toBuffer();
  const files = {
    // JPEG: the decoders differ in rounding, so sharp's pixels are matched closely
    'baseline.jpg': [await sharp(base).jpeg({ quality: 85 }).toBuffer(), 'close'],
    'progressive.jpg': [await sharp(base).jpeg({ quality: 85, progressive: true }).toBuffer(), 'close'],
    '444.jpg': [await sharp(base).jpeg({ quality: 90, chromaSubsampling: '4:4:4' }).toBuffer(), 'close'],
    'mozjpeg.jpg': [await sharp(base).jpeg({ quality: 86, mozjpeg: true }).toBuffer(), 'close'],
    'odd-157x113.jpg': [await sharp(odd).jpeg({ quality: 80 }).toBuffer(), 'close'],
    'grey.jpg': [await sharp(base).greyscale().jpeg({ quality: 85 }).toBuffer(), 'close'],
    'cmyk.jpg': [await sharp(base).toColourspace('cmyk').jpeg({ quality: 90 }).toBuffer(), 'close'],
    'p3.jpg': [await sharp(base).withIccProfile('p3').jpeg({ quality: 90 }).toBuffer(), 'close'],
    'orientation-6.jpg': [await sharp(base).withMetadata({ orientation: 6 }).jpeg({ quality: 85 }).toBuffer(), 'close'],
    // Lossless, or decoded by the same library as sharp's: the same pixels
    'rgb.png': [base, 'same'],
    'rgba.png': [cut, 'same'],
    'palette.png': [await sharp(base).png({ palette: true, colours: 64 }).toBuffer(), 'same'],
    'palette-alpha.png': [await sharp(cut).png({ palette: true, colours: 64 }).toBuffer(), 'same'],
    'grey.png': [await sharp(base).greyscale().png().toBuffer(), 'same'],
    'grey-alpha.png': [await sharp(cut).greyscale().png().toBuffer(), 'same'],
    'rgb16.png': [await sharp(base).toColourspace('rgb16').png().toBuffer(), 'same'],
    'rgba16.png': [await sharp(cut).toColourspace('rgb16').png().toBuffer(), 'same'],
    'interlaced.png': [await sharp(cut).png({ progressive: true }).toBuffer(), 'same'],
    'p3.png': [await sharp(base).withIccProfile('p3').png().toBuffer(), 'close'],
    'lossy.webp': [await sharp(base).webp({ quality: 80 }).toBuffer(), 'same'],
    'lossy-alpha.webp': [await sharp(cut).webp({ quality: 80, alphaQuality: 90 }).toBuffer(), 'same'],
    'lossless.webp': [await sharp(base).webp({ lossless: true }).toBuffer(), 'same'],
    'lossless-alpha.webp': [await sharp(cut).webp({ lossless: true }).toBuffer(), 'same'],
    'p3.webp': [await sharp(base).withIccProfile('p3').webp({ quality: 90 }).toBuffer(), 'close'],
    'opaque.gif': [await sharp(base).gif().toBuffer(), 'same'],
    'alpha.gif': [await sharp(cut).gif().toBuffer(), 'same'],
    // Decoded by the same libaom; the conversion from YUV is libavif's here, libheif's in sharp
    'opaque.avif': [await sharp(odd).avif({ quality: 50 }).toBuffer(), 'close'],
    'alpha.avif': [await sharp(cut).avif({ quality: 50 }).toBuffer(), 'close'],
  };
  // Every EXIF orientation, on a picture with no symmetry: sharp's `.rotate()` is the answer
  for (let orientation = 1; orientation <= 8; orientation++) {
    files[`orientation-${orientation}.webp`] = [await sharp(arrow).withMetadata({ orientation }).webp({ lossless: true }).toBuffer(), 'same'];
  }
  const cases = [];
  for (const [name, [body, how]] of Object.entries(files)) {
    store(`files/${name}`, body);
    const meta = await sharp(body).metadata();
    const output = { width: meta.width, height: meta.height, format: meta.format === 'heif' ? 'avif' : meta.format, hasAlpha: meta.hasAlpha, orientation: meta.orientation ?? 1 };
    if (how !== 'head') {
      const { data, info } = await sharp(body).raw().toBuffer({ resolveWithObject: true });
      output.channels = info.channels;
      if (how === 'same') output.sha256 = sha256(data);
      else output.expected = await keep(name, data, info);
      const turned = await sharp(body).rotate().raw().toBuffer({ resolveWithObject: true });
      if (output.orientation !== 1) Object.assign(output, { turnedWidth: turned.info.width, turnedHeight: turned.info.height }, how === 'same' ? { turnedSha256: sha256(turned.data) } : { turnedExpected: await keep(`${name}.turned`, turned.data, turned.info) });
    }
    cases.push({ input: name, output });
  }
  write('decode.json', cases);
  return cases.length;
}

async function resize() {
  // A model's mask: a soft blob, one byte a pixel
  const mask = Buffer.alloc(64 * 64);
  for (let y = 0; y < 64; y++) for (let x = 0; x < 64; x++) mask[y * 64 + x] = Math.max(0, Math.min(255, 400 - Math.round(Math.hypot(x - 30, (y - 34) * 0.7) * 22)));
  store('files/mask-64.png', await sharp(mask, { raw: { width: 64, height: 64, channels: 1 } }).png().toBuffer());
  const inputs = [
    { name: 'photo-inside-240', file: `${PHOTOS}/studio-amber-1200.jpg`, fit: 'inside', width: 240, height: 240 },
    { name: 'photo-inside-320', file: `${PHOTOS}/studio-clear-1000.jpg`, fit: 'inside', width: 320, height: 320 },
    { name: 'photo-inside-256-tall', file: `${PHOTOS}/studio-rose-900x1200.jpg`, fit: 'inside', width: 256, height: 256 },
    { name: 'photo-enlarged-320', file: `${PHOTOS}/studio-amber-160.jpg`, fit: 'inside', width: 320, height: 320 },
    { name: 'photo-not-enlarged', file: `${PHOTOS}/studio-amber-160.jpg`, fit: 'inside', width: 720, height: 720, withoutEnlargement: true },
    { name: 'webp-inside-256', file: `${PHOTOS}/studio-tall-700x1400.webp`, fit: 'inside', width: 256, height: 256 },
    { name: 'cutout-inside-240', file: `${PHOTOS}/cutout-rose-600.png`, fit: 'inside', width: 240, height: 240 },
    { name: 'cutout-fill-200x300', file: `${PHOTOS}/cutout-rose-600.png`, fit: 'fill', width: 200, height: 300 },
    { name: 'cutout-box-120x160', file: `${PHOTOS}/cutout-rose-600.png`, fit: 'fill', width: 120, height: 160, box: [150, 100, 300, 400] },
    ...['nearest', 'linear', 'cubic', 'mitchell', 'lanczos3'].map((kernel) => ({ name: `cutout-${kernel}-150`, file: `${PHOTOS}/cutout-rose-600.png`, fit: 'inside', width: 150, height: 150, kernel })),
    { name: 'mask-fill-200x150', file: 'files/mask-64.png', fit: 'fill', width: 200, height: 150, grey: true },
    { name: 'rgb-alpha-edge', file: 'files/rgba.png', fit: 'fill', width: 48, height: 48 },
  ];
  const cases = [];
  for (const input of inputs) {
    let image = sharp(path.join(dir, input.file));
    if (input.box) image = image.extract({ left: input.box[0], top: input.box[1], width: input.box[2], height: input.box[3] });
    image = image.resize(input.width, input.height, { fit: input.fit, withoutEnlargement: !!input.withoutEnlargement, ...(input.kernel ? { kernel: input.kernel } : {}) });
    if (input.grey) image = image.extractChannel(0);
    const { data, info } = await image.raw().toBuffer({ resolveWithObject: true });
    cases.push({ input, output: { width: info.width, height: info.height, channels: info.channels, expected: await keep(input.name, data, info) } });
  }
  write('resize.json', cases);
  return cases.length;
}

async function fitInside() {
  const next = mulberry32(2026);
  const pick = (list) => list[next() % list.length];
  const cases = [];
  for (let i = 0; i < 700; i++) {
    const side = () => pick([1, 2, 3, 5, 16, 100, 240, 255, 256, 257, 720, 1000, 1023, 1024, 1025, 1440, 1441, 1500, 1 + (next() % 2600), 1 + (next() % 2600), 1 + (next() % 400)]);
    const [width, height] = [side(), side()];
    const [maxWidth, maxHeight] = i % 3 === 0 ? [side(), side()] : Array(2).fill(pick([16, 24, 240, 256, 720, 1024, 1440, 2, 1]));
    const withoutEnlargement = i % 2 === 0;
    const { info } = await sharp({ create: { width, height, channels: 3, background: '#808080' } }).resize(maxWidth, maxHeight, { fit: 'inside', withoutEnlargement }).raw().toBuffer({ resolveWithObject: true });
    cases.push({ input: `${width} ${height} ${maxWidth} ${maxHeight} ${withoutEnlargement ? 1 : 0}`, output: `${info.width} ${info.height}` });
  }
  write('fit_inside.json', cases);
  return cases.length;
}

async function ops() {
  const raw = (width, height, channels) => ({ raw: { width, height, channels } });
  const cases = [];
  const add = async (input, image, exact = true) => {
    const { data, info } = await image.raw().toBuffer({ resolveWithObject: true });
    cases.push({ input: JSON.stringify(input), output: { width: info.width, height: info.height, channels: info.channels, ...(exact ? { sha256: sha256(data) } : { pixels: data.toString('hex') }) } });
  };
  const [w, h] = [40, 30];
  for (const seed of [1, 2, 3]) {
    const rgba = noise(seed, w * h * 4), rgb = noise(seed + 10, w * h * 3), grey = noise(seed + 20, w * h);
    // Every level of alpha against every level of colour, in the first picture
    if (seed === 1) for (let i = 0; i < w * h; i++) { rgba[i * 4 + 3] = i % 256; rgba[i * 4] = (i * 7) % 256; }
    for (const background of [[255, 255, 255], [30, 144, 255], [0, 0, 0]]) {
      await add({ op: 'flatten', seed, w, h, c: 4, background }, sharp(rgba, raw(w, h, 4)).flatten({ background: { r: background[0], g: background[1], b: background[2] } }));
    }
    await add({ op: 'greyscale', seed: seed + 10, w, h, c: 3 }, sharp(rgb, raw(w, h, 3)).greyscale(), false);
    await add({ op: 'ensureAlpha', seed: seed + 10, w, h, c: 3 }, sharp(rgb, raw(w, h, 3)).ensureAlpha());
    await add({ op: 'ensureAlpha', seed: seed + 20, w, h, c: 1 }, sharp(grey, raw(w, h, 1)).ensureAlpha());
    await add({ op: 'removeAlpha', seed, w, h, c: 4 }, sharp(rgba, raw(w, h, 4)).removeAlpha());
    for (const channel of [0, 3]) await add({ op: 'extractChannel', seed, w, h, c: 4, channel }, sharp(rgba, raw(w, h, 4)).extractChannel(channel));
    const box = [[5, 7, 20, 11], [0, 0, 40, 30], [39, 29, 1, 1]][seed - 1];
    await add({ op: 'extract', seed, w, h, c: 4, box }, sharp(rgba, raw(w, h, 4)).extract({ left: box[0], top: box[1], width: box[2], height: box[3] }));
    const margins = [[3, 5, 7, 2], [0, 0, 0, 9], [1, 1, 1, 1]][seed - 1];
    const [top, bottom, left, right] = margins;
    await add({ op: 'extend', seed, w, h, c: 4, margins, colour: [0, 0, 0, 0] }, sharp(rgba, raw(w, h, 4)).extend({ top, bottom, left, right, background: { r: 0, g: 0, b: 0, alpha: 0 } }));
    await add({ op: 'extend', seed: seed + 10, w, h, c: 3, margins, colour: [200, 30, 40, 255] }, sharp(rgb, raw(w, h, 3)).extend({ top, bottom, left, right, background: { r: 200, g: 30, b: 40 } }));
    await add({ op: 'threshold', seed: seed + 10, w, h, c: 3, level: 100 + seed * 20 }, sharp(rgb, raw(w, h, 3)).threshold(100 + seed * 20, { greyscale: false }));
    await add({ op: 'threshold', seed: seed + 20, w, h, c: 1, level: 128 }, sharp(grey, raw(w, h, 1)).threshold(128).extractChannel(0));
    // Laid over: sharp blends in floating point, so the kit may differ by a level
    const [ow, oh] = [16, 12], over = noise(seed + 30, ow * oh * 4), at = [[5, 3], [30, 25], [0, 0]][seed - 1];
    await add({ op: 'composite', seed: seed + 10, w, h, c: 3, over: seed + 30, ow, oh, at }, sharp(rgb, raw(w, h, 3)).composite([{ input: over, raw: { width: ow, height: oh, channels: 4 }, left: at[0], top: at[1] }]), false);
    await add({ op: 'composite', seed, w, h, c: 4, over: seed + 30, ow, oh, at }, sharp(rgba, raw(w, h, 4)).composite([{ input: over, raw: { width: ow, height: oh, channels: 4 }, left: at[0], top: at[1] }]), false);
  }
  // Blur of a picture with structure (noise blurs to grey everywhere)
  const [bw, bh] = [48, 36], blocks = Buffer.alloc(bw * bh * 3);
  for (let y = 0; y < bh; y++) for (let x = 0; x < bw; x++) for (let c = 0; c < 3; c++) blocks[(y * bw + x) * 3 + c] = ((x >> 3) + (y >> 3) + c) % 2 ? 230 - c * 40 : 20 + c * 30;
  store('files/blocks.png', await sharp(blocks, raw(bw, bh, 3)).png().toBuffer());
  for (const sigma of [1, 2.5]) await add({ op: 'blur', file: 'files/blocks.png', sigma }, sharp(blocks, raw(bw, bh, 3)).blur(sigma), false);
  // With transparency (colours weighted by alpha), and in grey
  await add({ op: 'blur', file: 'files/rgba.png', sigma: 1.5 }, sharp(path.join(dir, 'files/rgba.png')).blur(1.5), false);
  await add({ op: 'blur', seed: 21, w, h, c: 1, sigma: 4 }, sharp(noise(21, w * h), raw(w, h, 1)).blur(4).extractChannel(0), false);
  // Trim: a product on a plain ground, the ground by the picture's first pixel
  const next = mulberry32(99);
  for (let i = 0; i < 40; i++) {
    const [tw, th] = [20 + (next() % 40), 20 + (next() % 40)], c = i % 2 ? 4 : 3, ground = [next() & 255, next() & 255, next() & 255, 255];
    const picture = Buffer.alloc(tw * th * c);
    for (let p = 0; p < tw * th; p++) for (let k = 0; k < c; k++) picture[p * c + k] = ground[k];
    const [x0, y0] = [next() % (tw - 4), next() % (th - 4)], [x1, y1] = [x0 + 1 + (next() % (tw - x0 - 1)), y0 + 1 + (next() % (th - y0 - 1))];
    const strength = [3, 9, 10, 11, 12, 60][i % 6];
    for (let y = y0; y < y1; y++) for (let x = x0; x < x1; x++) picture[(y * tw + x) * c + (i % 3)] = Math.max(0, Math.min(255, ground[i % 3] + (ground[i % 3] > 128 ? -strength : strength)));
    const threshold = 10;
    let output;
    try {
      const { info } = await sharp(picture, raw(tw, th, c)).trim({ threshold, lineArt: true }).raw().toBuffer({ resolveWithObject: true });
      output = info.trimOffsetLeft === undefined ? null : [-info.trimOffsetLeft, -info.trimOffsetTop, info.width, info.height];
      // sharp hands a picture with nothing to trim back whole
      if (output && output[2] === tw && output[3] === th && strength <= threshold) output = null;
    } catch { output = null; }
    cases.push({ input: JSON.stringify({ op: 'trim', w: tw, h: th, c, ground: ground.slice(0, c), rect: [x0, y0, x1, y1], channel: i % 3, strength, threshold }), output: { box: output } });
  }
  write('ops.json', cases);
  return cases.length;
}

async function encode() {
  // What the service encodes: a cut-out, and one on a background colour
  const cut = await sharp(photos.bottleSvg({ width: 480, style: 0, transparent: true })).png().toBuffer();
  store('files/encode-cutout.webp', await sharp(cut).webp({ lossless: true, effort: 6 }).toBuffer());
  store('files/encode-flat.webp', await sharp(cut).flatten({ background: '#f4f1ec' }).webp({ lossless: true, effort: 6 }).toBuffer());
  const settings = [
    ['webp', { quality: 85, alphaQuality: 95, effort: 4 }],
    ['webp', { quality: 85, alphaQuality: 95, effort: 5 }],
    ['avif', { quality: 62, effort: 3 }],
    ['png', { compressionLevel: 1 }],
    ['png', { compressionLevel: 8 }],
    ['jpeg', { quality: 86, mozjpeg: true }],
  ];
  const cases = [];
  for (const file of ['files/encode-cutout.webp', 'files/encode-flat.webp', 'files/rgba.png', 'files/rgb.png']) {
    const source = await sharp(path.join(dir, file)).raw().toBuffer({ resolveWithObject: true });
    const shown = async (body) => sharp(body).flatten({ background: '#ffffff' }).raw().toBuffer();
    const original = await shown(await sharp(source.data, { raw: source.info }).png().toBuffer());
    for (const [format, options] of settings) {
      if (format === 'jpeg' && source.info.channels === 4) continue;
      if (format === 'avif' && !file.includes('encode-cutout') && !file.includes('rgb.png')) continue;
      const body = await sharp(source.data, { raw: source.info })[format](options).toBuffer();
      cases.push({
        input: { file, format, ...options },
        output: { bytes: body.length, psnr: psnr(await shown(body), original), ...(format === 'webp' ? { sha256: sha256(body) } : {}) },
      });
    }
  }
  write('encode.json', cases);
  return cases.length;
}

(async () => {
  for (const sub of ['files', 'expected']) fs.rmSync(path.join(dir, sub), { recursive: true, force: true });
  fs.mkdirSync(dir, { recursive: true });
  console.log(`${await decode()} files to decode, ${await resize()} resizes, ${await fitInside()} sizes, ${await ops()} operations, ${await encode()} encodings; ${stored} bytes of pictures`);
})();
