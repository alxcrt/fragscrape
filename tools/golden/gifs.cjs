/**
 * Golden data for src/pixels: what sharp (the oracle's) says of GIFs that no tool of the
 * oracle writes, and that sharp reads by rules of its own (libvips, libnsgif):
 *
 *   - the picture has an alpha channel when any frame names a transparent colour, used or not;
 *   - it is as large as its head says, or larger where the first frame reaches beyond that;
 *   - what the first frame does not cover is clear (black, without an alpha channel), and so
 *     is a pixel in a colour its palette does not have;
 *   - the rows of an interlaced frame are put back in order.
 *
 * The files are made by the Rust tests themselves (src/pixels/mod_test.rs, `gif_corpus`):
 *
 *   cargo test --lib pixels::tests::decoding::write_the_gif_corpus -- --ignored
 *   mise exec node@22 -- node tools/golden/gifs.cjs
 *
 *   gifs/        the files
 *   gifs.json    sharp's metadata and raw pixels (hex) of each
 */
const fs = require('fs');
const path = require('path');
const { sharp } = require('./photos.cjs');

const dir = path.join(__dirname, '../../tests/golden/pixels');

(async () => {
  const cases = [];
  for (const name of fs.readdirSync(path.join(dir, 'gifs')).filter((name) => name.endsWith('.gif')).sort()) {
    const body = fs.readFileSync(path.join(dir, 'gifs', name));
    const meta = await sharp(body).metadata();
    const { data, info } = await sharp(body).raw().toBuffer({ resolveWithObject: true });
    if (meta.width !== info.width || meta.height !== info.height) throw new Error(`${name}: metadata and pixels are of two sizes`);
    cases.push({ file: name.replace(/\.gif$/, ''), width: info.width, height: info.height, hasAlpha: meta.hasAlpha, channels: info.channels, pixels: data.toString('hex') });
  }
  fs.writeFileSync(path.join(dir, 'gifs.json'), `${JSON.stringify(cases, null, 1)}\n`);
  console.log(`${cases.length} GIFs`);
})();
