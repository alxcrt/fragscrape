/**
 * Golden data for src/catalog/cutout.rs, from the TypeScript's cutout:
 *
 *   aspect.json   aspectOf of boxes (and of none) in images of many sizes
 *   bounds.json   opaqueBounds of drawn alpha channels: rectangles of an alpha on nothing,
 *                 drawn in order; `short` leaves bytes off the end of the buffer
 *   encode.json   the three stored sizes of pictures of tests/golden: size, bytes and SHA-256
 *                 of each WebP file. A size that needed no resizing must come out of the Rust
 *                 as the same file; one that did is kept in encoded/ and the Rust one is held
 *                 to how close its pixels are (another resampler)
 *
 *   mise exec node@22 -- node tools/golden/cutout.cjs
 */
const fs = require('fs');
const path = require('path');
const crypto = require('crypto');
const { sharp, ORACLE } = require('./photos.cjs');
const { mulberry32 } = require('./scenes.cjs');

const { IMAGE_SIZES, aspectOf, opaqueBounds, encode } = require(`${ORACLE}/dist/catalog/cutout.js`);

const golden = path.join(__dirname, '../../tests/golden');
const dir = path.join(golden, 'cutout');
const write = (name, value) => fs.writeFileSync(path.join(dir, name), `${JSON.stringify(value, null, 1)}\n`);
const sha256 = (buffer) => crypto.createHash('sha256').update(buffer).digest('hex');

const next = mulberry32(2024);
const unit = () => next() / 4294967296;
const pick = (list) => list[next() % list.length];
const whole = (below) => next() % below;

function aspects() {
  const sizes = [1, 2, 3, 7, 100, 160, 240, 333, 600, 720, 900, 1000, 1440, 2400, 4096];
  const part = () => pick([0, 1, 0.5, 0.25, 0.3333, 0.0001, 0.9999, 1e-7, -0.2, Math.round(unit() * 10000) / 10000, unit(), unit() * 3]);
  const cases = [];
  for (const input of [
    [null, 100, 100], [{ x: 0, y: 0, w: 0, h: 1 }, 100, 100], [{ x: 0, y: 0, w: 1, h: 0 }, 100, 100], [{ x: 0, y: 0, w: -1, h: 1 }, 100, 100],
    [{ x: 0.25, y: 0.1, w: 0.5, h: 0.8 }, 200, 300], [{ x: 0, y: 0, w: 1, h: 1 }, 1440, 1440], [{ x: 0, y: 0, w: 1, h: 1 }, 1, 3], [{ x: 0, y: 0, w: 1, h: 1 }, 3, 1],
    // Halves, which Math.round takes up
    [{ x: 0, y: 0, w: 0.0005, h: 1 }, 1, 1], [{ x: 0, y: 0, w: 0.0015, h: 1 }, 1, 1], [{ x: 0, y: 0, w: 0.0025, h: 1 }, 1, 1], [{ x: 0, y: 0, w: 1.0005, h: 1 }, 1, 1],
  ]) cases.push({ input, output: aspectOf(...input) });
  for (let i = 0; i < 600; i++) {
    const input = [i % 40 === 0 ? null : { x: part(), y: part(), w: part(), h: part() }, pick(sizes), pick(sizes)];
    cases.push({ input, output: aspectOf(...input) });
  }
  write('aspect.json', cases);
  return cases.length;
}

function draw({ width, height, rects, short = 0 }) {
  const rgba = Buffer.alloc(Math.max(0, width * height * 4 - short));
  for (const [x0, y0, x1, y1, alpha] of rects) {
    for (let y = Math.max(0, y0); y < Math.min(height, y1); y++) {
      for (let x = Math.max(0, x0); x < Math.min(width, x1); x++) {
        const at = (y * width + x) * 4 + 3;
        if (at < rgba.length) rgba[at] = alpha;
      }
    }
  }
  return rgba;
}

function bounds() {
  const alphas = [0, 1, 31, 32, 33, 128, 254, 255];
  const inputs = [
    { width: 4, height: 4, rects: [] },
    { width: 1, height: 1, rects: [[0, 0, 1, 1, 32]] },
    { width: 1, height: 1, rects: [[0, 0, 1, 1, 31]] },
    { width: 3, height: 7, rects: [[0, 0, 3, 7, 255]] },
    { width: 3, height: 7, rects: [[1, 3, 2, 4, 200]] },
    // tests/catalog/pinned.test.ts
    { width: 200, height: 300, rects: [[50, 30, 150, 270, 255]] },
    // Fractions that do not end, rounded to four places
    { width: 7, height: 9, rects: [[1, 1, 3, 4, 255]] },
    { width: 1440, height: 1440, rects: [[481, 97, 960, 1399, 255], [0, 0, 1440, 1440, 20]] },
    { width: 30000, height: 3, rects: [[1, 1, 29999, 2, 77]] },
    // A buffer that ends before the picture does
    { width: 8, height: 8, rects: [[0, 0, 8, 8, 255]], short: 100 },
    { width: 8, height: 8, rects: [[0, 0, 8, 8, 255]], short: 254 },
    { width: 8, height: 8, rects: [[0, 0, 8, 8, 255]], short: 256 },
    { width: 0, height: 5, rects: [] },
    { width: 5, height: 0, rects: [] },
  ];
  for (let i = 0; i < 500; i++) {
    const width = 1 + whole(pick([4, 16, 64, 300])), height = 1 + whole(pick([4, 16, 64, 300]));
    const rects = Array.from({ length: whole(5) }, () => {
      const x0 = whole(width + 2) - 1, y0 = whole(height + 2) - 1;
      return [x0, y0, x0 + 1 + whole(width), y0 + 1 + whole(height), pick(alphas)];
    });
    inputs.push({ width, height, rects, ...(i % 25 === 0 ? { short: whole(width * height * 4 + 1) } : {}) });
  }
  const cases = inputs.map((input) => ({ input, output: opaqueBounds(draw(input), input.width, input.height) }));
  write('bounds.json', cases);
  return cases.length;
}

async function encodings() {
  fs.rmSync(path.join(dir, 'encoded'), { recursive: true, force: true });
  fs.mkdirSync(path.join(dir, 'encoded'), { recursive: true });
  const cases = [];
  let bytes = 0;
  for (const input of [
    'image_process/photos/cutout-rose-600.png',
    'image_process/photos/studio-tall-700x1400.webp',
    'image_process/photos/bottle-2400-outline.jpg',
    'image_process/photos/studio-amber-1200.jpg',
    'pixels/files/rgba.png',
  ]) {
    const { data, info } = await sharp(path.join(golden, input)).ensureAlpha().raw().toBuffer({ resolveWithObject: true });
    const sizes = await encode(data, info.width, info.height);
    const output = {};
    for (const name of Object.keys(IMAGE_SIZES)) {
      const meta = await sharp(sizes[name]).metadata();
      const resized = meta.width !== info.width;
      output[name] = { width: meta.width, height: meta.height, bytes: sizes[name].length, sha256: sha256(sizes[name]), resized };
      if (resized) {
        const file = `encoded/${path.basename(input).replace(/\.\w+$/, '')}.${name}.webp`;
        fs.writeFileSync(path.join(dir, file), sizes[name]);
        bytes += sizes[name].length;
        output[name].file = file;
      }
    }
    cases.push({ input, output });
  }
  write('encode.json', cases);
  return `${cases.length} pictures in three sizes (${bytes} bytes of files)`;
}

(async () => {
  fs.mkdirSync(dir, { recursive: true });
  console.log(`${aspects()} aspects, ${bounds()} boxes, ${await encodings()}`);
})();
