/**
 * The pixel kit's encoders beside sharp's at the same settings: bytes, and how close each
 * file is to the picture it was made from (PSNR in dB, SSIM), both files decoded by sharp.
 * The pictures are drawn here (tools/golden/photos.cjs), with a little grain so they
 * compress like photographs; nothing is downloaded.
 *
 *   cargo build --release --example pixels
 *   mise exec node@22 -- node tools/bench/pixels-quality.cjs
 */
const fs = require('fs');
const os = require('os');
const path = require('path');
const { execFileSync } = require('child_process');
const photos = require('../golden/photos.cjs');
const { mulberry32 } = require('../golden/scenes.cjs');

const { sharp } = photos;
const BIN = process.env.PIXELS_BIN || path.join(__dirname, '../../target/release/examples/pixels');
const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'pixels-quality-'));

function psnr(a, b) {
  let squares = 0;
  for (let i = 0; i < a.length; i++) squares += (a[i] - b[i]) ** 2;
  return squares ? 10 * Math.log10(65025 / (squares / a.length)) : Infinity;
}

/** As src/pixels/metrics.rs: the mean SSIM of 8x8 windows four pixels apart, over every channel. */
function ssim(a, b, width, height, channels) {
  const C1 = (0.01 * 255) ** 2, C2 = (0.03 * 255) ** 2, W = 8, STEP = 4;
  const winW = Math.min(W, width), winH = Math.min(W, height), count = winW * winH;
  let total = 0, windows = 0;
  for (let c = 0; c < channels; c++) {
    for (let top = 0; ; top = Math.min(top + STEP, height - winH)) {
      for (let left = 0; ; left = Math.min(left + STEP, width - winW)) {
        let sa = 0, sb = 0, saa = 0, sbb = 0, sab = 0;
        for (let y = top; y < top + winH; y++) {
          for (let x = left; x < left + winW; x++) {
            const i = (y * width + x) * channels + c, va = a[i], vb = b[i];
            sa += va; sb += vb; saa += va * va; sbb += vb * vb; sab += va * vb;
          }
        }
        const ma = sa / count, mb = sb / count;
        total += ((2 * ma * mb + C1) * (2 * (sab / count - ma * mb) + C2)) / ((ma * ma + mb * mb + C1) * (saa / count - ma * ma + sbb / count - mb * mb + C2));
        windows++;
        if (left + winW >= width) break;
      }
      if (top + winH >= height) break;
    }
  }
  return total / windows;
}

/** The picture a file shows, as the browser composes it: on white. */
const shown = async (body) => (await sharp(body).flatten({ background: '#ffffff' }).raw().toBuffer({ resolveWithObject: true }));

async function sources() {
  const grain = (raw, channels, seed) => {
    const next = mulberry32(seed);
    for (let i = 0; i < raw.length; i += channels) {
      if (channels === 4 && raw[i + 3] === 0) continue;
      const v = (next() % 7) - 3;
      for (let c = 0; c < 3; c++) raw[i + c] = Math.max(0, Math.min(255, raw[i + c] + v));
    }
    return raw;
  };
  const out = {};
  for (const [name, options, size] of [
    ['cut-out 720 (amber)', { style: 0, transparent: true }, 720],
    ['cut-out 720 (rose)', { style: 2, transparent: true }, 720],
    ['cut-out 240 (clear)', { style: 1, transparent: true }, 240],
    ['cut-out 1440 (tall)', { style: 3, transparent: true }, 1440],
    ['photo 720 (amber)', { style: 0 }, 720],
    ['photo 1440 (clear)', { style: 1 }, 1440],
  ]) {
    const image = sharp(photos.bottleSvg({ width: size, ...options }));
    const { data, info } = await (options.transparent ? image : image.flatten({ background: '#ffffff' })).raw().toBuffer({ resolveWithObject: true });
    out[name] = { width: info.width, height: info.height, channels: info.channels, raw: grain(data, info.channels, size) };
  }
  return out;
}

const FORMATS = [
  ['webp 85/95 effort 4', 'webp', 85, 4, (s) => s.webp({ quality: 85, alphaQuality: 95, effort: 4 })],
  ['webp 85/95 effort 5', 'webp', 85, 5, (s) => s.webp({ quality: 85, alphaQuality: 95, effort: 5 })],
  ['avif 62 effort 3', 'avif', 62, 3, (s) => s.avif({ quality: 62, effort: 3 })],
  ['png level 1', 'png', 1, 0, (s) => s.png({ compressionLevel: 1 })],
  ['png level 8', 'png', 8, 0, (s) => s.png({ compressionLevel: 8 })],
  ['jpeg 86 mozjpeg', 'jpeg', 86, 0, (s) => s.flatten({ background: '#ffffff' }).jpeg({ quality: 86, mozjpeg: true })],
];

(async () => {
  const only = process.argv[2];
  console.log(['picture', 'format', 'sharp bytes', 'kit bytes', 'kit/sharp', 'sharp PSNR', 'kit PSNR', 'sharp SSIM', 'kit SSIM', 'sharp ms', 'kit ms'].join('\t'));
  for (const [name, source] of Object.entries(await sources())) {
    const raw = { raw: { width: source.width, height: source.height, channels: source.channels } };
    const file = path.join(dir, 'source.png');
    fs.writeFileSync(file, await sharp(source.raw, raw).png({ compressionLevel: 1 }).toBuffer());
    const original = await shown(fs.readFileSync(file));
    for (const [label, format, quality, effort, encode] of FORMATS) {
      if (only && !label.startsWith(only)) continue;
      let start = process.hrtime.bigint();
      const theirs = await encode(sharp(source.raw, raw)).toBuffer();
      const theirTime = Number(process.hrtime.bigint() - start) / 1e6;
      const outFile = path.join(dir, `out.${format}`);
      // The kit's time includes starting the program and decoding the source: an upper bound
      start = process.hrtime.bigint();
      execFileSync(BIN, ['encode', file, format, String(quality), String(effort), outFile]);
      const ourTime = Number(process.hrtime.bigint() - start) / 1e6;
      const ours = fs.readFileSync(outFile);
      const [a, b] = [await shown(theirs), await shown(ours)];
      const measure = (decoded) => [psnr(decoded.data, original.data).toFixed(2), ssim(decoded.data, original.data, original.info.width, original.info.height, 3).toFixed(4)];
      const [theirPsnr, theirSsim] = measure(a), [ourPsnr, ourSsim] = measure(b);
      console.log([name, label, theirs.length, ours.length, (ours.length / theirs.length).toFixed(3), theirPsnr, ourPsnr, theirSsim, ourSsim, theirTime.toFixed(0), ourTime.toFixed(0)].join('\t') + (theirs.equals(ours) ? '\tsame bytes' : ''));
    }
  }
  fs.rmSync(dir, { recursive: true, force: true });
})();
