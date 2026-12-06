/**
 * Golden data for src/catalog/pinned.rs, from the TypeScript's pinCutout against an
 * in-memory database (as its Jest tests use):
 *
 *   pin.json   pictures put in by hand, one perfume each: what pinCutout answers (or the
 *              words it refuses with), what the database then holds of the cut-out, and of
 *              each stored size its measures, bytes and SHA-256. A size that needed no
 *              resizing must come out of the Rust as the same file; one that did is kept in
 *              stored/ and the Rust one is held to how close its pixels are
 *   files/     the pictures of tests/catalog/pinned.test.ts, and a cut-out larger than the
 *              largest stored size
 *
 *   mise exec node@22 -- node tools/golden/pinned.cjs
 */
const fs = require('fs');
const path = require('path');
const crypto = require('crypto');
const corpus = require('./text-corpus.cjs');
const { sharp, bottleSvg } = require('./photos.cjs');

Object.assign(process.env, { NODE_ENV: 'test', LOG_LEVEL: 'error' });
const Database = corpus.pack('better-sqlite3');
const mem = new Database(':memory:');
corpus.load('database/database.js').default.getDb = () => mem;
const catalog = corpus.load('catalog/catalog.js');
catalog.initCatalog();
const { pinCutout } = corpus.load('catalog/pinned.js');
const { IMAGE_SIZES } = corpus.load('catalog/cutout.js');

const golden = path.join(__dirname, '../../tests/golden');
const dir = path.join(golden, 'pinned');
const sha256 = (buffer) => crypto.createHash('sha256').update(buffer).digest('hex');

const W = 200, H = 300;
/** tests/catalog/pinned.test.ts: a bottle-shaped block on nothing; `opaque` is the alpha its solid pixels carry. */
function jestCutout(opaque, format) {
  const rgba = Buffer.alloc(W * H * 4);
  for (let y = 30; y < 270; y++) {
    for (let x = 50; x < 150; x++) rgba.set([200, 160, 40, opaque], (y * W + x) * 4);
  }
  const image = sharp(rgba, { raw: { width: W, height: H, channels: 4 } });
  return format === 'png' ? image.png().toBuffer() : image.webp({ lossless: true }).toBuffer();
}

/** A block whose alpha is `alpha` on nothing, `share` of a 100 x 100 picture: at the limits of what is refused. */
function share(clearRows, solidRows, alpha = 255) {
  const rgba = Buffer.alloc(100 * 100 * 4);
  for (let y = 0; y < 100; y++) {
    const a = y < clearRows ? 0 : y < clearRows + solidRows ? alpha : 128;
    for (let x = 0; x < 100; x++) rgba.set([90, 60, 30, a], (y * 100 + x) * 4);
  }
  return sharp(rgba, { raw: { width: 100, height: 100, channels: 4 } }).png().toBuffer();
}

(async () => {
  fs.rmSync(dir, { recursive: true, force: true });
  fs.mkdirSync(path.join(dir, 'files'), { recursive: true });
  fs.mkdirSync(path.join(dir, 'stored'), { recursive: true });
  const made = {
    'jest-cutout-254.png': await jestCutout(254, 'png'),
    'jest-cutout-255.webp': await jestCutout(255, 'webp'),
    'jest-photo.jpg': await sharp({ create: { width: 64, height: 64, channels: 3, background: '#ffffff' } }).jpeg().toBuffer(),
    'jest-opaque.png': await sharp({ create: { width: 64, height: 64, channels: 4, background: { r: 255, g: 255, b: 255, alpha: 1 } } }).png().toBuffer(),
    'jest-empty.png': await sharp({ create: { width: 64, height: 64, channels: 4, background: { r: 0, g: 0, b: 0, alpha: 0 } } }).png().toBuffer(),
    // Larger than the largest stored size, so every size of it is resized
    'cutout-amber-1500x2000.webp': await sharp(bottleSvg({ width: 1500, height: 2000, style: 0, transparent: true })).webp({ quality: 90, alphaQuality: 100 }).toBuffer(),
    'cutout-tall-1600.png': await sharp(bottleSvg({ width: 1600, style: 3, transparent: true })).png({ palette: true, compressionLevel: 9 }).toBuffer(),
    // At the limits: 3 rows of 100 clear (enough), 2 (not); 3 solid, 2; solid at 250 and at 249
    'clear-3-solid-3.png': await share(3, 3),
    'clear-2-solid-50.png': await share(2, 50),
    'clear-50-solid-2.png': await share(50, 2),
    'clear-50-alpha-250.png': await share(50, 30, 250),
    'clear-50-alpha-249.png': await share(50, 30, 249),
    'clear-50-alpha-31.png': await share(50, 0, 31),
  };
  for (const [name, bytes] of Object.entries(made)) fs.writeFileSync(path.join(dir, 'files', name), bytes);

  const inputs = [
    { file: 'pinned/files/jest-cutout-254.png', origin: 'second-cutout', source: 'second' },
    { file: 'pinned/files/jest-cutout-255.webp', origin: 'file' },
    { file: 'pinned/files/jest-photo.jpg', origin: 'file' },
    { file: 'pinned/files/jest-opaque.png', origin: 'file' },
    { file: 'pinned/files/jest-empty.png', origin: 'file' },
    { file: 'pinned/files/jest-cutout-254.png', origin: ' ' },
    { file: 'pinned/files/jest-cutout-254.png', origin: '  by hand \n', source: 'first' },
    { file: 'pinned/files/jest-cutout-254.png', origin: 'file', perfume: 987654 },
    { file: 'pinned/files/cutout-amber-1500x2000.webp', origin: 'file' },
    { file: 'pinned/files/cutout-tall-1600.png', origin: 'file', source: 'second' },
    { file: 'pinned/files/clear-3-solid-3.png', origin: 'file' },
    { file: 'pinned/files/clear-2-solid-50.png', origin: 'file' },
    { file: 'pinned/files/clear-50-solid-2.png', origin: 'file' },
    { file: 'pinned/files/clear-50-alpha-250.png', origin: 'file' },
    { file: 'pinned/files/clear-50-alpha-249.png', origin: 'file' },
    { file: 'pinned/files/clear-50-alpha-31.png', origin: 'file' },
    { file: 'image_process/photos/cutout-rose-600.png', origin: 'file' },
    { file: 'image_process/photos/studio-tall-700x1400.webp', origin: 'file' },
    { file: 'image_process/photos/studio-amber-1200.jpg', origin: 'file' },
    { file: 'pixels/files/rgba.png', origin: 'file' },
    { file: 'pixels/files/rgba16.png', origin: 'file' },
    { file: 'pixels/files/grey-alpha.png', origin: 'file' },
    { file: 'pixels/files/palette-alpha.png', origin: 'file' },
    { file: 'pixels/files/lossy-alpha.webp', origin: 'file' },
    { file: 'pixels/files/lossless-alpha.webp', origin: 'file' },
    { file: 'pixels/files/alpha.avif', origin: 'file' },
    { file: 'pixels/files/alpha.gif', origin: 'file' },
    { file: 'pixels/files/opaque.avif', origin: 'file' },
    { file: 'pixels/files/lossy.webp', origin: 'file' },
    { file: 'pixels/files/mask-64.png', origin: 'file' },
  ];
  const cases = [];
  let kept = 0, refused = 0;
  for (const [n, input] of inputs.entries()) {
    const name = `Golden ${n + 1}`;
    const id = catalog.upsertItem({ path: `Pinned/${name}`, mediaKey: null, image: null, name, brand: 'Pinned', variant: null, year: 2020, gender: null, rating: 8, votes: 10 });
    // A job from before, which pinning takes off the queue
    catalog.enqueueImageJob(id, 1);
    const output = {};
    try {
      output.pinned = await pinCutout(input.perfume ?? id, fs.readFileSync(path.join(golden, input.file)), input.origin, input.source ?? null);
      output.pinned.id = n + 1;
    } catch (err) {
      output.error = err.message;
      refused++;
    }
    const meta = catalog.getImageMeta(id);
    output.meta = meta ? { bounds: meta.bounds, model: meta.model, source: meta.source, aspect: meta.aspect, pinned: meta.pinned } : null;
    output.queued = catalog.imageJobQueued(id);
    output.stored = {};
    for (const [size, width] of Object.entries(IMAGE_SIZES)) {
      const stored = catalog.getImage(id, width);
      if (!stored) {
        output.stored[size] = null;
        continue;
      }
      const info = await sharp(stored.data).metadata();
      const resized = info.width !== output.pinned.width || info.height !== output.pinned.height || output.pinned.width > 1440 || output.pinned.height > 1440;
      output.stored[size] = { type: stored.type, width: info.width, height: info.height, bytes: stored.data.length, sha256: sha256(stored.data) };
      // The largest size of a picture that was made smaller is resized too
      const source = await sharp(path.join(golden, input.file)).metadata();
      if (resized || source.width !== info.width) {
        const file = `stored/${n + 1}-${size}.webp`;
        fs.writeFileSync(path.join(dir, file), stored.data);
        kept += stored.data.length;
        output.stored[size].file = file;
      }
    }
    cases.push({ input, output });
  }
  fs.writeFileSync(path.join(dir, 'pin.json'), `${JSON.stringify(cases, null, 1)}\n`);
  console.log(`${cases.length} pictures, ${refused} refused (${kept} bytes of stored files)`);
})();
