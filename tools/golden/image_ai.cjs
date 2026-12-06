/**
 * Golden data for src/catalog/image_ai.rs, from the TypeScript's `matte`.
 *
 *   numbers.json   what `matte` does around the model, with the model's place taken by a
 *                  stand-in for onnxruntime-node that keeps what it is given and answers
 *                  what it is told: for each model of the table (and a name that is none),
 *                  the SHA-256 of the tensor made of a picture, and of the mask made of an
 *                  answer. Pictures are 1024 x 1024 and masks are asked for at that size
 *                  where the SHA-256 is to be met: nothing is resized then. A mask asked
 *                  for at another size is kept in masks/ (another resampler in the Rust),
 *                  as a lossless WebP: grey, so its three channels are the same.
 *   isnet.json     the masks of ISNet itself (onnxruntime-node) for drawn photos, each at
 *                  the photo's size, kept in isnet/. Written only when the model file is
 *                  there (~/.cache/fragscrape/models/isnet-general-use.onnx, or
 *                  FRAGSCRAPE_MODELS); without it what was written before stays.
 *   files/         the 1024 x 1024 pictures
 *
 *   mise exec node@22 -- node tools/golden/image_ai.cjs
 */
const fs = require('fs');
const os = require('os');
const path = require('path');
const crypto = require('crypto');
const { sharp, ORACLE, bottleSvg } = require('./photos.cjs');
const { mulberry32 } = require('./scenes.cjs');

const golden = path.join(__dirname, '../../tests/golden');
const dir = path.join(golden, 'image_ai');
const sha256 = (buffer) => crypto.createHash('sha256').update(buffer).digest('hex');
const write = (name, value) => fs.writeFileSync(path.join(dir, name), `${JSON.stringify(value, null, 1)}\n`);
const S = 1024;
const MODEL_FILES = { bria: 'bria-rmbg-2.0.onnx', isnet: 'isnet-general-use.onnx', birefnet: 'BiRefNet-general-bb_swin_v1_tiny-epoch_232.onnx' };

Object.assign(process.env, { NODE_ENV: 'test', LOG_LEVEL: process.env.LOG_LEVEL || 'error' });

/** The TypeScript's module as a process with these settings loads it: its model is chosen when it is loaded. */
function imageAi(env) {
  for (const name of ['BG_MODEL', 'BG_MODEL_DIR', 'BG_MODEL_THREADS']) delete process.env[name];
  Object.assign(process.env, env);
  const file = require.resolve(`${ORACLE}/dist/catalog/imageAi.js`);
  delete require.cache[file];
  return require(file);
}

/** Bytes from a seed, as the Rust tests draw them. */
function noise(seed, length) {
  const next = mulberry32(seed), out = Buffer.alloc(length);
  for (let i = 0; i < length; i++) out[i] = next() & 255;
  return out;
}

/** What a model might answer, by name: the Rust test makes the same numbers. */
function answer(kind) {
  const n = S * S;
  const [name, seed] = kind.split(':');
  const bytes = seed ? noise(Number(seed), name === 'long' ? 2 * n : n) : null;
  const pred = new Float32Array(name === 'long' ? 2 * n : n);
  for (let i = 0; i < pred.length; i++) {
    const x = i % S, y = Math.floor(i / S) % S;
    if (name === 'flat') pred[i] = 0.25;
    else if (name === 'ramp') pred[i] = i / n;
    // A soft shape, as a mask is
    else if (name === 'blob') {
      const dx = (x - 500) / 300, dy = (y - 560) / 420;
      pred[i] = Math.max(-1, Math.min(1, 6 - 12 * Math.sqrt(dx * dx + dy * dy)));
    }
    else pred[i] = (bytes[i] - 128) / 16;
    if (name === 'nan' && i % 7 === 3) pred[i] = NaN;
    if (name === 'inf' && i === 5) pred[i] = Infinity;
    if (name === 'inf' && i === 9) pred[i] = -Infinity;
  }
  return pred;
}

async function numbers() {
  fs.mkdirSync(path.join(dir, 'files'), { recursive: true });
  fs.rmSync(path.join(dir, 'masks'), { recursive: true, force: true });
  fs.mkdirSync(path.join(dir, 'masks'), { recursive: true });
  const photo = await sharp(bottleSvg({ width: S, style: 1, background: '#f3f1ed' })).flatten({ background: '#f3f1ed' }).png({ palette: true, colours: 128, compressionLevel: 9 }).toBuffer();
  const pictures = {
    'photo-1024.png': photo,
    // Transparency is dropped, the colours under it stay
    'cutout-1024.png': await sharp(bottleSvg({ width: S, style: 2, transparent: true })).png({ palette: true, colours: 128, compressionLevel: 9 }).toBuffer(),
    'photo-1024.jpg': await sharp(photo).jpeg({ quality: 82 }).toBuffer(),
  };
  for (const [name, body] of Object.entries(pictures)) fs.writeFileSync(path.join(dir, 'files', name), body);

  // Empty files where the models would be: the stand-in never opens them
  const models = fs.mkdtempSync(path.join(os.tmpdir(), 'fragscrape-models-'));
  for (const file of Object.values(MODEL_FILES)) fs.writeFileSync(path.join(models, file), '');

  // onnxruntime-node's place is taken before the TypeScript asks for it (it asks with
  // `import()`, which only a hook of the module loader can answer otherwise)
  let given = null, told = null, options = null;
  class Tensor {
    constructor(type, data, dims) { Object.assign(this, { type, data, dims }); }
  }
  const session = { inputNames: ['picture', 'unused'], outputNames: ['mask', 'unused'], run: async (feeds) => { given = feeds.picture; return { mask: { data: told } }; } };
  globalThis.fragscrapeStandIn = { Tensor, InferenceSession: { create: async (file, opts) => { options = { file: path.basename(file), ...opts }; return session; } } };
  const standIn = path.join(models, 'onnxruntime-stand-in.cjs');
  // Named one by one: what `import()` finds in a CommonJS file is read off its text
  fs.writeFileSync(standIn, 'exports.Tensor = globalThis.fragscrapeStandIn.Tensor;\nexports.InferenceSession = globalThis.fragscrapeStandIn.InferenceSession;\n');
  require('node:module').registerHooks({
    resolve: (specifier, context, next) => (specifier === 'onnxruntime-node' ? { url: require('node:url').pathToFileURL(standIn).href, format: 'commonjs', shortCircuit: true } : next(specifier, context)),
  });

  const cases = [];
  let kept = 0;
  for (const model of ['bria', 'isnet', 'birefnet', 'no-such-model', '']) {
    const { matte, modelId, maskNeedsRefine } = imageAi({ ...(model ? { BG_MODEL: model } : {}), BG_MODEL_DIR: models, BG_MODEL_THREADS: '3' });
    told = answer('flat');
    const tensors = {};
    for (const [name, body] of Object.entries(pictures)) {
      await matte(body, 8, 8);
      if (!given) throw new Error('the stand-in for onnxruntime-node was not asked');
      if (given.type !== 'float32' || given.dims.join() !== `1,3,${S},${S}`) throw new Error(`a tensor of ${given.type} ${given.dims}`);
      const bytes = Buffer.from(given.data.buffer, given.data.byteOffset, given.data.byteLength);
      tensors[name] = { sha256: sha256(bytes), samples: [0, 1, S * S - 1, S * S, 2 * S * S + 517 * S + 300, 3 * S * S - 1].map((at) => [at, given.data[at]]) };
      given = null;
    }
    const masks = {};
    for (const kind of ['flat', 'ramp', 'blob', 'noise:7', 'noise:8', 'nan:9', 'inf:10', 'long:11']) {
      told = answer(kind);
      const mask = await matte(pictures['photo-1024.png'], S, S);
      masks[kind] = { sha256: sha256(mask), levels: [...new Set(mask)].length };
    }
    // At other sizes: kept, for a comparison of pixels
    const resized = [];
    for (const [kind, width, height] of [['blob', 600, 900], ['blob', 157, 113], ['ramp', 240, 240], ['blob', 1440, 1440]]) {
      if (model !== 'bria') continue;
      told = answer(kind);
      const mask = await matte(pictures['photo-1024.png'], width, height);
      const file = `masks/${kind}-${width}x${height}.webp`;
      const body = await sharp(mask, { raw: { width, height, channels: 1 } }).webp({ lossless: true, effort: 6 }).toBuffer();
      fs.writeFileSync(path.join(dir, file), body);
      kept += body.length;
      resized.push({ kind, width, height, file });
    }
    cases.push({ input: model, output: { modelId: modelId(), maskNeedsRefine: maskNeedsRefine(), session: options, tensors, masks, resized } });
  }
  fs.rmSync(models, { recursive: true, force: true });
  write('numbers.json', cases);
  return `${cases.length} model names (${kept} bytes of masks)`;
}

async function isnet() {
  const models = process.env.FRAGSCRAPE_MODELS || path.join(os.homedir(), '.cache/fragscrape/models');
  if (!fs.existsSync(path.join(models, MODEL_FILES.isnet))) return `no ${MODEL_FILES.isnet} in ${models}: isnet.json is left as it was`;
  // The real runtime again, in a process of its own (this one has the stand-in)
  if (process.argv[2] !== 'isnet') {
    const { spawnSync } = require('child_process');
    const child = spawnSync(process.execPath, [__filename, 'isnet'], { stdio: ['ignore', 'pipe', 'inherit'], env: { ...process.env, FRAGSCRAPE_MODELS: models } });
    if (child.status !== 0) throw new Error(`the ISNet run ended with ${child.status}`);
    return child.stdout.toString().trim();
  }
  fs.rmSync(path.join(dir, 'isnet'), { recursive: true, force: true });
  fs.mkdirSync(path.join(dir, 'isnet'), { recursive: true });
  const { matte } = imageAi({ BG_MODEL: 'isnet', BG_MODEL_DIR: models, BG_MODEL_THREADS: '2' });
  const cases = [];
  let kept = 0;
  const photos = 'image_process/photos';
  for (const [file, at] of [
    // 1024 x 1024 already, and asked for at that size: nothing is resampled
    ['image_ai/files/photo-1024.png', 'model'], ['image_ai/files/photo-1024.jpg', 'model'], ['image_ai/files/cutout-1024.png', 'model'],
    // Larger: made smaller for the model, the mask left at the model's size
    [`${photos}/studio-amber-1200.jpg`, 'model'], [`${photos}/bottle-1600-outline.jpg`, 'model'], [`${photos}/bottle-2400-outline.jpg`, 'model'], [`${photos}/boxed-2400.jpg`, 'model'],
    // As the service asks: the mask at the photo's own size (not above 1440)
    [`${photos}/studio-amber-1200.jpg`, 'photo'], [`${photos}/boxed-2400.jpg`, 'photo'], [`${photos}/studio-clear-1000.jpg`, 'photo'], [`${photos}/studio-rose-900x1200.jpg`, 'photo'],
    [`${photos}/studio-tall-700x1400.webp`, 'photo'], [`${photos}/studio-grey.jpg`, 'photo'], [`${photos}/studio-amber-160.jpg`, 'photo'], [`${photos}/plain-bottle.jpg`, 'photo'],
    [`${photos}/bottle-800-outline.jpg`, 'photo'], [`${photos}/boxed-800.jpg`, 'photo'], [`${photos}/scene-800.jpg`, 'photo'], [`${photos}/cutout-rose-600.png`, 'photo'],
  ]) {
    const body = fs.readFileSync(path.join(golden, file));
    const { width, height } = await sharp(body).metadata();
    const scale = Math.min(1, 1440 / Math.max(width, height));
    const [w, h] = at === 'model' ? [S, S] : [Math.round(width * scale), Math.round(height * scale)];
    const mask = await matte(body, w, h);
    if (!mask) throw new Error(`no mask for ${file}`);
    const kept_as = `isnet/${path.basename(file).replace(/\./, '-')}-${w}x${h}.webp`;
    const webp = await sharp(mask, { raw: { width: w, height: h, channels: 1 } }).webp({ lossless: true, effort: 6 }).toBuffer();
    fs.writeFileSync(path.join(dir, kept_as), webp);
    kept += webp.length;
    let solid = 0;
    for (const level of mask) if (level >= 128) solid++;
    cases.push({ input: { file, width: w, height: h, photoWidth: width, photoHeight: height }, output: { mask: kept_as, sha256: sha256(mask), solid: Math.round((solid / mask.length) * 10000) / 10000 } });
  }
  write('isnet.json', cases);
  return `${cases.length} masks of ISNet (${kept} bytes)`;
}

(async () => {
  fs.mkdirSync(dir, { recursive: true });
  if (process.argv[2] === 'isnet') {
    console.log(await isnet());
    return;
  }
  console.log(`${await numbers()}; ${await isnet()}`);
})();
