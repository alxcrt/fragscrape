/**
 * Timings of the TypeScript's pixel work (sharp and the typed-array code of imageProcess
 * and glassSeal, from the oracle's dist/), on the pictures benches/pixels.rs times the Rust
 * on: tools/bench/pixels/ (written by tools/bench/pixels-inputs.cjs). The names are the
 * same in both.
 *
 *   mise exec node@22 -- node tools/bench/pixels.cjs             every case: name<TAB>ns per call
 *   mise exec node@22 -- node tools/bench/pixels.cjs encode      the cases whose name starts so
 *   python3 tools/bench/peak-memory.py mise exec node@22 -- node tools/bench/pixels.cjs --once cutout_refine_matte
 *                                                                one call and no more, for peak memory
 *   mise exec node@22 -- node tools/bench/pixels.cjs --worker    the image worker as the service runs it
 *                                                                (a forked Node process that holds the model):
 *                                                                three masks, then the memory the worker holds
 *
 * sharp runs as the service runs it (its own thread pool, nothing set); one call at a time.
 *
 * `matte_isnet` and `--worker` run the model itself (ISNet, two threads), when its file is
 * there: ~/.cache/fragscrape/models/isnet-general-use.onnx, or the folder FRAGSCRAPE_MODELS names.
 */
const fs = require('fs');
const os = require('os');
const path = require('path');

const ORACLE = require('../e2e/lib/common.cjs').oraclePath();
const MODELS = process.env.FRAGSCRAPE_MODELS || path.join(os.homedir(), '.cache/fragscrape/models');
const HAS_MODEL = fs.existsSync(path.join(MODELS, 'isnet-general-use.onnx'));
// The TypeScript reads its settings when it is loaded; the worker it forks inherits them
Object.assign(process.env, { NODE_ENV: 'test', LOG_LEVEL: process.env.LOG_LEVEL || 'error', BG_MODEL: 'isnet', BG_MODEL_DIR: MODELS, BG_MODEL_THREADS: '2' });

const sharp = require(`${ORACLE}/node_modules/sharp`);
const { whiteBorderRatio, refineMatte, withAlpha, photoStats, isPlaceholder } = require(`${ORACLE}/dist/catalog/imageProcess.js`);
const { sealGlass } = require(`${ORACLE}/dist/catalog/glassSeal.js`);
const { encode, opaqueBounds } = require(`${ORACLE}/dist/catalog/cutout.js`);
const { renderVariant } = require(`${ORACLE}/dist/catalog/imageVariant.js`);
const { matte } = require(`${ORACLE}/dist/catalog/imageAi.js`);

const input = (name) => fs.readFileSync(path.join(__dirname, 'pixels', name));
const raw = (width, height, channels) => ({ raw: { width, height, channels } });

/** service.ts's renderImage from the photo and the model's mask on, without the model. */
async function cutout(photo, mask, seal) {
  const { data, info } = await sharp(photo).resize(1440, 1440, { fit: 'inside', withoutEnlargement: true }).ensureAlpha().raw().toBuffer({ resolveWithObject: true });
  whiteBorderRatio(data, info.width, info.height);
  // imageAi.ts: the mask comes out of the model at 1024x1024 and is brought to the photo's size
  const alpha = await sharp(mask, raw(1024, 1024, 1)).resize(info.width, info.height, { fit: 'fill' }).extractChannel(0).raw().toBuffer();
  const refined = seal ? sealGlass(alpha, info.width, info.height, data) : refineMatte(alpha, info.width, info.height, data);
  return encode(withAlpha(data, refined), info.width, info.height);
}

async function cases() {
  const photo = input('photo-1500.jpg');
  const mask = await sharp(input('matte-1024.png')).extractChannel(0).raw().toBuffer();
  const glass = await sharp(input('glass-1024.webp')).ensureAlpha().raw().toBuffer();
  const stored = input('cutout-720.webp');
  const cut = await sharp(stored).raw().toBuffer({ resolveWithObject: true });
  const bottle = opaqueBounds(cut.data, cut.info.width, cut.info.height);
  // An image made to order from the stored cut-out: trimmed to the bottle, 480 pixels
  const variant = (format) => () => renderVariant(stored, { width: 480, trim: true, pad: 0, bg: format === 'jpg' ? 'ffffff' : null, format }, bottle);
  const cutRaw = raw(cut.info.width, cut.info.height, cut.info.channels);
  const flat = await sharp(cut.data, cutRaw).flatten({ background: '#ffffff' }).raw().toBuffer();
  const flatRaw = raw(cut.info.width, cut.info.height, 3);
  const toWebp = (width) => () => sharp(photo).resize(width, width, { fit: 'inside', withoutEnlargement: true }).webp({ quality: 85, alphaQuality: 95, effort: 4 }).toBuffer();
  return {
    decode_jpeg_1500: () => sharp(photo).raw().toBuffer(),
    jpeg_1500_to_webp_240: toWebp(240),
    jpeg_1500_to_webp_720: toWebp(720),
    jpeg_1500_to_webp_1440: toWebp(1440),
    seal_glass_1024: () => sealGlass(mask, 1024, 1024, glass),
    refine_matte_1024: () => refineMatte(mask, 1024, 1024, glass),
    cutout_refine_matte: () => cutout(photo, mask, false),
    cutout_seal_glass: () => cutout(photo, mask, true),
    photo_stats: () => photoStats(photo),
    is_placeholder: () => isPlaceholder(photo),
    encode_webp_effort_4: () => sharp(cut.data, cutRaw).webp({ quality: 85, alphaQuality: 95, effort: 4 }).toBuffer(),
    encode_webp_effort_5: () => sharp(cut.data, cutRaw).webp({ quality: 85, alphaQuality: 95, effort: 5 }).toBuffer(),
    encode_avif: () => sharp(cut.data, cutRaw).avif({ quality: 62, effort: 3 }).toBuffer(),
    encode_png_level_1: () => sharp(cut.data, cutRaw).png({ compressionLevel: 1 }).toBuffer(),
    encode_png_level_8: () => sharp(cut.data, cutRaw).png({ compressionLevel: 8 }).toBuffer(),
    encode_jpeg: () => sharp(flat, flatRaw).jpeg({ quality: 86, mozjpeg: true }).toBuffer(),
    variant_webp: variant('webp'),
    variant_avif: variant('avif'),
    variant_png: variant('png'),
    variant_jpg: variant('jpg'),
    // The photo as the service sends it, the mask at the size the photo is cut out at
    ...(HAS_MODEL ? { matte_isnet: async () => { if (!await matte(photo, 1440, 1440)) throw new Error('no mask'); } } : {}),
  };
}

/** What a process holds in memory now and at its most, in MB (from /proc). */
function memory(pid) {
  const status = fs.readFileSync(`/proc/${pid}/status`, 'utf8');
  const mb = (name) => Math.round(Number(new RegExp(`${name}:\\s+(\\d+) kB`).exec(status)[1]) / 102.4) / 10;
  return { now: mb('VmRSS'), peak: mb('VmHWM') };
}

/** The processes this one has started. */
function children() {
  return fs.readdirSync('/proc').filter((name) => /^\d+$/.test(name)).filter((pid) => {
    try { return fs.readFileSync(`/proc/${pid}/stat`, 'utf8').split(') ')[1].split(' ')[1] === String(process.pid); } catch { return false; }
  });
}

/** The worker as the service runs it: masks through imageWorkerClient, then what the worker holds. */
async function worker() {
  if (!HAS_MODEL) throw new Error(`No isnet-general-use.onnx in ${MODELS}`);
  const { matteInWorker, stopImageWorker } = require(`${ORACLE}/dist/catalog/imageWorkerClient.js`);
  const photo = input('photo-1500.jpg');
  for (let i = 1; i <= 3; i++) {
    const start = process.hrtime.bigint();
    if (!await matteInWorker(photo, 1440, 1440)) throw new Error('no mask');
    console.log(`mask ${i}\t${Math.round(Number(process.hrtime.bigint() - start) / 1e6)} ms`);
  }
  for (const pid of children()) {
    const { now, peak } = memory(pid);
    console.log(`worker ${pid}\t${now} MB now, ${peak} MB at its most; it holds this for as long as the service runs`);
  }
  const own = memory(process.pid);
  console.log(`service\t${own.now} MB now, ${own.peak} MB at its most`);
  stopImageWorker();
}

/** Nanoseconds a call takes: the mean of at least ten calls and two seconds, after a warm-up. */
async function time(call) {
  for (let i = 0, start = process.hrtime.bigint(); i < 3 || process.hrtime.bigint() - start < 500_000_000n; i++) await call();
  let calls = 0;
  const start = process.hrtime.bigint();
  while (calls < 10 || process.hrtime.bigint() - start < 2_000_000_000n) { await call(); calls++; }
  return Number(process.hrtime.bigint() - start) / calls;
}

(async () => {
  const args = process.argv.slice(2);
  if (args[0] === '--worker') return worker();
  const all = await cases();
  if (args[0] === '--once') {
    if (!all[args[1]]) throw new Error(`No case ${args[1]}: ${Object.keys(all).join(', ')}`);
    await all[args[1]]();
    return;
  }
  for (const [name, call] of Object.entries(all)) {
    if (args[0] && !name.startsWith(args[0])) continue;
    console.log(`${name}\t${Math.round(await time(call))}`);
  }
})();
