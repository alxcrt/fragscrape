/**
 * Golden data for src/catalog/image_process.rs, from the TypeScript's imageProcess:
 *
 *   matte.json         whiteBorderRatio, refineMatte (with and without the photo) and withAlpha
 *                      on synthetic photos and masks (scenes.cjs); whole masks by their SHA-256
 *   second_photo.json  secondPhotoIsBetter on pairs of measurements
 *   photos.json        photoStats and isPlaceholder of the pictures in photos/ (the drawings of
 *                      the Jest tests and bottles like studio photos, rendered by sharp). These go
 *                      through sharp's decoding and resizing, so the Rust tests hold their
 *                      answers to a tolerance, not to the bit
 *   placeholder.json   the thumbnail of the "image coming soon" graphic the TypeScript carries
 *
 *   mise exec node@22 -- node tools/golden/image_process.cjs
 */
const fs = require('fs');
const path = require('path');
const crypto = require('crypto');
const photos = require('./photos.cjs');
const scenes = require('./scenes.cjs');

const { sharp, ORACLE } = photos;
const { whiteBorderRatio, refineMatte, withAlpha, photoStats, secondPhotoIsBetter, isPlaceholder } = require(`${ORACLE}/dist/catalog/imageProcess.js`);

const dir = path.join(__dirname, '../../tests/golden/image_process');
const write = (name, value) => fs.writeFileSync(path.join(dir, name), `${JSON.stringify(value, null, 1)}\n`);
const sha256 = (buffer) => crypto.createHash('sha256').update(buffer).digest('hex');
const summed = (mask) => { let sum = 0, solid = 0; for (const v of mask) { sum += v; if (v === 255) solid++; } return { sum, solid, sha256: sha256(mask) }; };

function mattes() {
  // The largest scenes are left to the glass repair's golden data: these masks are small files' worth
  const cases = scenes.all().filter((scene) => scene.width * scene.height <= 1024 * 1024).map((scene) => {
    const { rgba, matte } = scenes.draw(scene);
    const { width, height } = scene;
    const cut = withAlpha(rgba, matte);
    return {
      input: scenes.written(scene),
      output: {
        // Numbers that must match to the last bit are written as JavaScript prints them
        whiteBorder: String(whiteBorderRatio(rgba, width, height)),
        whiteBorderCut: String(whiteBorderRatio(cut, width, height)),
        withAlpha: sha256(cut),
        refined: summed(refineMatte(matte, width, height, rgba)),
        refinedWithoutPhoto: summed(refineMatte(matte, width, height)),
      },
    };
  });
  write('matte.json', cases);
  return cases.length;
}

function secondPhotos() {
  const next = scenes.mulberry32(77);
  const unit = () => next() / 4294967296;
  const pick = (list) => list[next() % list.length];
  const stats = () => ({
    product: pick([0, 1, 300, 500, 700, 959, 960, 1200, 1440, 1441, 2000, 2160, 6000, Math.round(unit() * 3000)]),
    solid: pick([0, 0.3, 0.5, 0.6, 0.75, 0.8, 0.85, 1, unit()]),
    aspect: pick([0.3, 0.45, 0.5, 0.585, 0.65, 0.8, 1, 1.3, unit() * 2]),
    plain: pick([0, 0.5, 0.6, 0.79, 0.8, 0.81, 0.88, 0.95, 1, unit()]),
  });
  const cases = [];
  const line = (s) => [s.product, s.solid, s.aspect, s.plain].join(' ');
  for (let i = 0; i < 1200; i++) {
    const input = { first: stats(), second: stats(), maxOutput: pick([1440, 1440, 1440, 720, 240]) };
    // Every second pair is one the rule has to weigh: a studio shot of a bottle no wider than the first
    if (i % 2 === 0) Object.assign(input.second, { plain: pick([0.8, 0.81, 0.95, 1]), aspect: input.first.aspect * pick([0.7, 1, 1.2, 1.3]) });
    // Pairs at the edges of the rule: the same photo, one a multiple of the other
    if (i % 5 === 0) input.second = { ...input.first, product: Math.round(input.first.product * pick([0.85, 1, 1.49, 1.5, 1.51, 2])) };
    if (i % 7 === 0) input.second.aspect = input.first.aspect * pick([1.29, 1.3, 1.31]);
    if (i % 11 === 0) input.second.solid = input.first.solid * pick([0.79, 0.8, 1 / 0.75, 1.34]);
    // One line a pair: the first photo's product, solid, aspect and plain, the second's, the largest output
    cases.push({ input: `${line(input.first)} ${line(input.second)} ${input.maxOutput}`, output: secondPhotoIsBetter(input.first, input.second, input.maxOutput) });
  }
  write('second_photo.json', cases);
  return cases.length;
}

async function pictures() {
  const svg = (options) => sharp(photos.bottleSvg(options));
  const comingSoon = await sharp(photos.comingSoonSvg()).png({ compressionLevel: 9 }).toBuffer();
  const files = {
    // tests/catalog/imageProcess.test.ts
    'bottle-800-outline.jpg': await photos.jestBottle(800, true),
    'bottle-800-washed.jpg': await photos.jestBottle(800, false),
    'bottle-500-outline.jpg': await photos.jestBottle(500, true),
    'bottle-1600-outline.jpg': await photos.jestBottle(1600, true),
    'bottle-2400-outline.jpg': await photos.jestBottle(2400, true),
    'boxed-800.jpg': await photos.jestBoxed(800),
    'boxed-2400.jpg': await photos.jestBoxed(2400),
    'scene-800.jpg': await photos.jestScene(),
    'coming-soon.png': comingSoon,
    'coming-soon-300.jpg': await sharp(comingSoon).resize(300).jpeg({ quality: 60 }).toBuffer(),
    'plain-bottle.jpg': await sharp(photos.jestPlainBottleSvg()).jpeg().toBuffer(),
    'grey-400x600.png': await sharp({ create: { width: 400, height: 600, channels: 3, background: '#eeeeee' } }).png().toBuffer(),
    // Bottles like studio photos, in the formats and shapes photos arrive in
    'studio-amber-1200.jpg': await svg({ width: 1200, style: 0 }).jpeg({ quality: 82 }).toBuffer(),
    'studio-clear-1000.jpg': await svg({ width: 1000, style: 1 }).jpeg({ quality: 85, progressive: true }).toBuffer(),
    'studio-rose-900x1200.jpg': await svg({ width: 900, height: 1200, style: 2, background: '#f4f1ec' }).jpeg({ quality: 80, chromaSubsampling: '4:4:4' }).toBuffer(),
    'studio-tall-700x1400.webp': await svg({ width: 700, height: 1400, style: 3 }).webp({ quality: 80 }).toBuffer(),
    'studio-amber-160.jpg': await svg({ width: 160, style: 0, shadow: false }).jpeg({ quality: 90 }).toBuffer(),
    'studio-grey.jpg': await svg({ width: 640, style: 1 }).greyscale().jpeg({ quality: 85 }).toBuffer(),
    'cutout-rose-600.png': await svg({ width: 600, style: 2, transparent: true }).png({ compressionLevel: 9 }).toBuffer(),
    'coming-soon-cropped.webp': await sharp(comingSoon).extract({ left: 20, top: 30, width: 984, height: 1476 }).resize(400).webp({ quality: 70 }).toBuffer(),
    'white-200.png': await sharp({ create: { width: 200, height: 200, channels: 3, background: '#ffffff' } }).png().toBuffer(),
  };
  const placeholder = Buffer.from(/const PLACEHOLDER = Buffer\.from\('([^']+)', 'base64'\)/.exec(fs.readFileSync(`${ORACLE}/dist/catalog/imageProcess.js`, 'utf8'))[1], 'base64');
  write('placeholder.json', [{ input: 'PLACEHOLDER', output: [...placeholder] }]);

  fs.rmSync(path.join(dir, 'photos'), { recursive: true, force: true });
  fs.mkdirSync(path.join(dir, 'photos'), { recursive: true });
  const cases = [];
  let bytes = 0;
  for (const [name, body] of Object.entries(files)) {
    fs.writeFileSync(path.join(dir, 'photos', name), body);
    bytes += body.length;
    // The thumbnail isPlaceholder compares, to say how far the Rust one may be from it
    const { data } = await sharp(body).flatten({ background: '#ffffff' }).greyscale().resize(16, 24, { fit: 'fill' }).raw().toBuffer({ resolveWithObject: true });
    let difference = 0;
    for (let i = 0; i < data.length; i++) difference += Math.abs(data[i] - placeholder[i]);
    const meta = await sharp(body).metadata();
    cases.push({
      input: name,
      output: { width: meta.width, height: meta.height, stats: await photoStats(body), placeholder: await isPlaceholder(body), difference: difference / data.length },
    });
  }
  write('photos.json', cases);
  return `${cases.length} pictures, ${bytes} bytes`;
}

(async () => {
  fs.mkdirSync(dir, { recursive: true });
  console.log(`${mattes()} scenes, ${secondPhotos()} pairs of photos, ${await pictures()}`);
})();
