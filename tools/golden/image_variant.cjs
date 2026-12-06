/**
 * Golden data for src/catalog/image_variant.rs, from the TypeScript's imageVariant:
 *
 *   parse.json      parseVariant of query strings (read into an object as Express reads
 *                   them, with qs) and extensions, and variantKey of what comes out
 *   snap.json       snapWidth
 *   render.json     renderVariant: what sharp makes of stored pictures for a list of
 *                   wishes. Each result is kept in rendered/, and the Rust one is held to
 *                   its size, format and transparency, and to how close its pixels are
 *                   (another resampler; AVIF by its bytes alone, nothing in the Rust reads it)
 *   photo_box.json  photoBox of the drawn photos of tests/golden and of the two the Jest
 *                   test draws (files/)
 *
 *   mise exec node@22 -- node tools/golden/image_variant.cjs
 */
const fs = require('fs');
const path = require('path');
const { sharp, ORACLE } = require('./photos.cjs');
const { mulberry32 } = require('./scenes.cjs');

const qs = require(`${ORACLE}/node_modules/qs`);
const { parseVariant, variantKey, snapWidth, renderVariant, photoBox } = require(`${ORACLE}/dist/catalog/imageVariant.js`);
const { opaqueBounds } = require(`${ORACLE}/dist/catalog/cutout.js`);

const golden = path.join(__dirname, '../../tests/golden');
const dir = path.join(golden, 'image_variant');
const write = (name, value) => fs.writeFileSync(path.join(dir, name), `${JSON.stringify(value, null, 1)}\n`);

const next = mulberry32(31);
const pick = (list) => list[next() % list.length];

/** req.query of a query string, as Express 4 makes it. */
const parsed = (query) => qs.parse(query, { allowPrototypes: true });
const asked = (query, extension) => {
  const { variant, error } = parseVariant(parsed(query), extension);
  return { input: { query, extension }, output: error !== undefined ? { error } : { variant, key: variant ? variantKey(variant) : null } };
};

function parses() {
  // What may stand for each parameter: nothing, something right, something wrong
  const values = {
    w: [['1', '96', '97', '240', '250', '500', '720', '721', '1440', '1441', '5000', '99999', '007'], ['', '0', '00000', '100000', '-5', '5.5', 'big', '%205', '5%20', '%2B5', '1e3', '0x10', '%D9%A3', '%EF%BC%95', '5%0A']],
    fit: [['trim', 'trim', 'square'], ['', 'cover', 'TRIM', 'trim+', 'contain']],
    trim: [['1', '1', '0', 'true', '', '01'], []],
    pad: [['0', '5', '7.5', '10', '25', '25.0', '05', '0.0', '00', '0.5', '9.9', '12.5'], ['', '25.1', '26', '40', '99.9', '100', '5.', '.5', '5.55', '-1', '1e1', 'abc', '8%0A']],
    bg: [['fff', 'FFF', 'F5F2EC', 'f5f2ec', 'abc', 'AbC', '000000', '00ff00'], ['', 'red', 'ffff', '%23fff', 'ggg', '12345', '1234567', '%C3%80%C3%80%C3%80', 'fff%0A']],
    size: [['small', 'large', 'xl', '', 'XL', 'huge', 'medium'], []],
  };
  const extensions = [['webp', 'webp', 'webp', 'avif', 'png', 'jpg', 'jpeg', 'JPG', 'WebP', 'AVIF', 'Jpeg'], ['gif', '', 'webp ', 'svg', 'web', 'jp']];
  const chosen = ([right, wrong], wrongOneIn) => (wrong.length && next() % wrongOneIn === 0 ? pick(wrong) : pick(right));
  const cases = [];
  // tests/catalog/imageVariant.test.ts
  for (const [query, extension = 'webp'] of [
    [''], ['size=large&v=7&t=1795830000&pending=1'], ['fit=square&pad=10'], ['fit=trim'], ['trim=1&size=xl'], ['fit=trim&w=500&pad=7.5&bg=F5F2EC', 'avif'],
    ['bg=abc', 'png'], ['', 'jpg'], ['w=720'], ['w=big'], ['w=0'], ['fit=cover'], ['fit=trim&pad=40'], ['bg=red'], ['', 'gif'],
    ['fit=trim&w=480'], ['fit=trim&pad=5'], ['fit=trim&bg=fff'], ['fit=trim', 'avif'], ['w=240'],
    // A parameter given twice, or with brackets, is no text: it is not there
    ['w=96&w=160'], ['w[]=96'], ['w[0]=96'], ['bg[a]=fff'], ['fit=trim&fit=trim'], ['fit[]=trim'], ['pad=5&pad=6&fit=trim'], ['size=xl&size=large&fit=trim'], ['trim=1&trim=1'],
    // Only the first thousand parameters are read
    [`${'x=1&'.repeat(1000)}fit=trim`], [`${'x=1&'.repeat(999)}fit=trim`],
    ['fit=trim&w=96&pad=25&bg=000&size=xl', 'jpeg'], ['FIT=trim'], ['fit=trim&W=96'], ['%66it=trim'], ['fit=%74rim'], ['fit=trim&pad=7.5&w=1'], ['w=96&fit=square&pad=10&bg=fff', 'png'],
  ]) cases.push(asked(query, extension));
  for (let i = 0; i < 1500; i++) {
    const parts = [];
    // Each parameter is there half the time, and then wrong one time in eight
    for (const [name, lists] of Object.entries(values)) {
      if (next() % 2 === 0) parts.push(`${name}=${chosen(lists, 8)}`);
    }
    // In any order
    for (let j = parts.length - 1; j > 0; j--) { const k = next() % (j + 1); [parts[j], parts[k]] = [parts[k], parts[j]]; }
    cases.push(asked(parts.join('&'), chosen(extensions, 12)));
  }
  write('parse.json', cases);
  const errors = cases.filter((c) => c.output.error).length, stored = cases.filter((c) => c.output.variant === null).length;
  return `${cases.length} wishes (${errors} wrong, ${stored} for the stored image)`;
}

function snaps() {
  const cases = [-1, 0, 1, 2, 95, 96, 97, 159, 160, 161, 239, 240, 241, 250, 319, 320, 321, 479, 480, 481, 639, 640, 641, 719, 720, 721, 959, 960, 961, 1199, 1200, 1201, 1439, 1440, 1441, 5000, 99999, 4294967295]
    .filter((width) => width >= 0).map((input) => ({ input, output: snapWidth(input) }));
  write('snap.json', cases);
  return cases.length;
}

/** tests/catalog/imageVariant.test.ts: a 400 x 400 cut-out, a red bottle 100 wide and 320 tall, transparent around it. */
function jestCutout() {
  const rgba = Buffer.alloc(400 * 400 * 4);
  for (let y = 40; y < 360; y++) for (let x = 100; x < 200; x++) rgba.set([200, 30, 30, 255], (y * 400 + x) * 4);
  return sharp(rgba, { raw: { width: 400, height: 400, channels: 4 } }).webp({ lossless: true }).toBuffer();
}

/** The same file's photo: a block of one colour on a background, or the background alone. */
function jestPhoto(background, bottle) {
  const base = sharp({ create: { width: 300, height: 300, channels: 3, background } });
  return (bottle ? base.composite([{ input: { create: { width: 90, height: 210, channels: 3, background: '#203040' } }, left: 105, top: 60 }]) : base).jpeg({ quality: 95 }).toBuffer();
}

async function renders() {
  for (const sub of ['files', 'rendered']) {
    fs.rmSync(path.join(dir, sub), { recursive: true, force: true });
    fs.mkdirSync(path.join(dir, sub), { recursive: true });
  }
  fs.writeFileSync(path.join(dir, 'files/jest-cutout-400.webp'), await jestCutout());
  fs.writeFileSync(path.join(dir, 'files/jest-photo-bottle.jpg'), await jestPhoto('#ffffff', true));
  fs.writeFileSync(path.join(dir, 'files/jest-photo-empty.jpg'), await jestPhoto('#ffffff', false));
  const JEST_BOX = { x: 0.25, y: 0.1, w: 0.25, h: 0.8 };
  const measured = async (file) => {
    const { data, info } = await sharp(path.join(golden, file)).ensureAlpha().raw().toBuffer({ resolveWithObject: true });
    return opaqueBounds(data, info.width, info.height);
  };
  const sources = [
    ['image_variant/files/jest-cutout-400.webp', JEST_BOX, [
      // tests/catalog/imageVariant.test.ts
      ['fit=trim'], ['fit=trim&size=xl'], ['fit=trim&size=xl&pad=10'], ['w=96'], ['fit=trim&pad=10&size=xl&bg=00ff00', 'jpg'], ['fit=trim', 'png'], ['fit=trim', 'avif'],
      ['fit=trim&size=xl', 'webp', null],
      ['fit=trim&w=96&pad=25'], ['fit=trim&pad=0.5&size=large', 'png'], ['w=160&bg=f5f2ec'], ['size=large', 'jpg'], ['w=320', 'avif'], ['w=240', 'png'],
    ]],
    ['image_process/photos/cutout-rose-600.png', await measured('image_process/photos/cutout-rose-600.png'), [
      ['fit=trim'], ['fit=trim&w=480'], ['fit=trim&w=480', 'avif'], ['fit=trim&w=480', 'png'], ['fit=trim&w=480&bg=fff', 'jpg'], ['fit=trim&pad=8&bg=f5f2ec&w=320', 'jpg'],
      ['fit=trim&pad=12.5&w=320'], ['w=320'], ['w=96', 'avif'], ['size=xl', 'png'], ['fit=trim&size=xl&pad=25', 'avif'], ['w=160&bg=203040'],
    ]],
    ['pixels/files/encode-cutout.webp', await measured('pixels/files/encode-cutout.webp'), [
      ['fit=trim&w=160'], ['fit=trim&w=96&pad=5&bg=000', 'png'], ['w=96'], ['', 'jpg'], ['', 'avif'], ['', 'png'],
    ]],
    // A plain photo, shown while its cut-out is not ready: the box is the photo's own
    ['image_process/photos/studio-amber-1200.jpg', await photoBox(fs.readFileSync(path.join(golden, 'image_process/photos/studio-amber-1200.jpg'))), [
      ['fit=trim'], ['fit=trim&w=480', 'avif'], ['fit=trim&pad=10&w=320', 'jpg'], ['w=240'], ['w=480', 'jpg'], ['w=160', 'png'], ['size=large', 'avif'], ['w=1440', 'jpg'],
    ]],
  ];
  const cases = [];
  let bytes = 0;
  for (const [source, sourceBox, wishes] of sources) {
    const body = fs.readFileSync(path.join(golden, source));
    for (const [query, extension = 'webp', box = sourceBox] of wishes) {
      const { variant } = parseVariant(parsed(query), extension);
      const out = await renderVariant(body, variant, box);
      const meta = await sharp(out).metadata();
      const file = `rendered/${String(cases.length).padStart(2, '0')}-${path.basename(source).replace(/\.\w+$/, '')}-${variantKey(variant)}.${extension}`;
      fs.writeFileSync(path.join(dir, file), out);
      bytes += out.length;
      cases.push({ input: { source, query, extension, box }, output: { variant, width: meta.width, height: meta.height, format: meta.format, hasAlpha: meta.hasAlpha, bytes: out.length, file } });
    }
  }
  write('render.json', cases);
  return `${cases.length} made images (${bytes} bytes of files)`;
}

async function boxes() {
  const files = [
    'image_variant/files/jest-photo-bottle.jpg', 'image_variant/files/jest-photo-empty.jpg', 'image_variant/files/jest-cutout-400.webp',
    ...fs.readdirSync(path.join(golden, 'image_process/photos')).sort().map((name) => `image_process/photos/${name}`),
    ...['rgb.png', 'rgba.png', 'baseline.jpg', 'odd-157x113.jpg', 'grey.jpg', 'lossy.webp', 'opaque.gif', 'encode-flat.webp', 'encode-cutout.webp'].map((name) => `pixels/files/${name}`),
  ];
  const cases = [];
  for (const input of files) cases.push({ input, output: await photoBox(fs.readFileSync(path.join(golden, input))) });
  write('photo_box.json', cases);
  return `${cases.length} photos (${cases.filter((c) => c.output).length} with a box)`;
}

(async () => {
  fs.mkdirSync(dir, { recursive: true });
  console.log(`${parses()}, ${snaps()} widths, ${await renders()}, ${await boxes()}`);
})();
