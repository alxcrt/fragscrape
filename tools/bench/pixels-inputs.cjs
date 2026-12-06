/**
 * The pictures the timings of the pixel kit run on: benches/pixels.rs and
 * tools/bench/pixels.cjs read the same files from tools/bench/pixels/. They are drawn by
 * sharp (tools/golden/photos.cjs) with a little grain, so that they decode, resize and
 * compress like photographs; nothing is downloaded.
 *
 *   photo-1500.jpg    a studio photo of a clear bottle, as a shop serves it
 *   matte-1024.png    the mask a model gives for it: 1024x1024, grey, soft at the edges and
 *                     weak where the glass is clear (what the glass repair mends)
 *   glass-1024.webp   the photo at the model's size, for the glass repair alone
 *   cutout-720.webp   a finished cut-out, for the encoders
 *
 * The WebP files are lossy and decode to the same pixels in both languages (the decoder is
 * the same libwebp), so what is timed after decoding them starts from the same bytes.
 *
 *   mise exec node@22 -- node tools/bench/pixels-inputs.cjs
 */
const fs = require('fs');
const path = require('path');
const photos = require('../golden/photos.cjs');
const { mulberry32 } = require('../golden/scenes.cjs');

const { sharp } = photos;
const dir = path.join(__dirname, 'pixels');

/** Grain as a camera's: the same step on the three colours of a pixel. */
function grain(raw, channels, seed) {
  const next = mulberry32(seed);
  for (let i = 0; i < raw.length; i += channels) {
    if (channels === 4 && raw[i + 3] === 0) continue;
    const v = (next() % 7) - 3;
    for (let c = 0; c < 3; c++) raw[i + c] = Math.max(0, Math.min(255, raw[i + c] + v));
  }
  return raw;
}

(async () => {
  fs.mkdirSync(dir, { recursive: true });
  const write = (name, body) => { fs.writeFileSync(path.join(dir, name), body); console.log(`${name}\t${body.length} bytes`); };

  const photo = await sharp(photos.bottleSvg({ width: 1500, style: 1 })).flatten({ background: '#ffffff' }).raw().toBuffer({ resolveWithObject: true });
  const shot = { raw: { width: 1500, height: 1500, channels: 3 } };
  grain(photo.data, 3, 1500);
  write('photo-1500.jpg', await sharp(photo.data, shot).jpeg({ quality: 85 }).toBuffer());

  // The bottle's own alpha, at the model's size: the clear glass lets 55% through
  const matte = await sharp(photos.bottleSvg({ width: 1500, style: 1, transparent: true })).resize(1024, 1024, { fit: 'fill' }).extractChannel(3).blur(1.2).raw().toBuffer();
  write('matte-1024.png', await sharp(matte, { raw: { width: 1024, height: 1024, channels: 1 } }).png({ compressionLevel: 9 }).toBuffer());

  write('glass-1024.webp', await sharp(photo.data, shot).resize(1024, 1024, { fit: 'fill' }).webp({ quality: 90 }).toBuffer());

  const cut = await sharp(photos.bottleSvg({ width: 720, style: 0, transparent: true })).raw().toBuffer({ resolveWithObject: true });
  write('cutout-720.webp', await sharp(grain(cut.data, 4, 720), { raw: { width: 720, height: 720, channels: 4 } }).webp({ quality: 90, alphaQuality: 100 }).toBuffer());
})();
