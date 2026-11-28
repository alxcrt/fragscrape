import { whiteBorderRatio } from '../../src/catalog/imageProcess';

/** 20x20 white image with a red 10x10 square holding a white 4x4 centre (like a label). */
function bottle(): Buffer {
  const w = 20, buf = Buffer.alloc(w * w * 4, 255);
  for (let y = 5; y < 15; y++) for (let x = 5; x < 15; x++) {
    const i = (y * w + x) * 4;
    const label = x >= 8 && x < 12 && y >= 8 && y < 12;
    buf[i] = 255; buf[i + 1] = label ? 255 : 0; buf[i + 2] = label ? 255 : 0;
  }
  return buf;
}

describe('whiteBorderRatio', () => {
  it('detects white studio backgrounds', () => {
    expect(whiteBorderRatio(bottle(), 20, 20)).toBe(1);
  });

  it('rejects photos with coloured backgrounds', () => {
    expect(whiteBorderRatio(Buffer.alloc(20 * 20 * 4, 40), 20, 20)).toBe(0);
  });
});

describe('refineMatte', () => {
  const { refineMatte, withAlpha } = require('../../src/catalog/imageProcess');
  // 12x12 mask: outer ring background, solid bottle with a half-transparent "glass" hole in the middle
  const w = 12;
  const mask = Buffer.alloc(w * w, 0);
  for (let y = 2; y < 10; y++) for (let x = 2; x < 10; x++) mask[y * w + x] = 255;
  for (let y = 5; y < 7; y++) for (let x = 5; x < 7; x++) mask[y * w + x] = 90;
  mask[0] = 40; // faint shadow
  const out: Buffer = refineMatte(mask, w, w);

  it('removes faint shadows', () => {
    expect(out[0]).toBe(0);
  });

  it('fills half-transparent holes inside the product', () => {
    expect(out[5 * w + 5]).toBe(255);
  });

  it('keeps the product solid and softens only the outer edge', () => {
    expect(out[4 * w + 4]).toBe(255);
    expect(out[2 * w + 5]).toBeGreaterThan(0);
    expect(out[2 * w + 5]).toBeLessThan(255);
  });

  it('keeps highlights in a product cut off at the image edge', () => {
    // dark cap touching the top edge, with a light highlight stripe the model left half-transparent
    const cw = 10, img = Buffer.alloc(cw * cw * 4, 255), m = Buffer.alloc(cw * cw, 0);
    for (let y = 0; y < 6; y++) for (let x = 3; x < 7; x++) {
      const i = (y * cw + x) * 4;
      const stripe = x === 5 && y < 5; // highlight ends inside the cap
      img[i] = img[i + 1] = img[i + 2] = stripe ? 200 : 10;
      m[y * cw + x] = stripe ? 60 : 255;
    }
    const res: Buffer = refineMatte(m, cw, cw, img);
    expect(res[0 * cw + 5]).toBe(255);
    expect(res[3 * cw + 5]).toBe(255);
    expect(res[9 * cw + 0]).toBe(0);
  });

  it('keeps real see-through gaps inside the product transparent', () => {
    const cw = 10, img = Buffer.alloc(cw * cw * 4, 255), m = Buffer.alloc(cw * cw, 0);
    for (let y = 1; y < 9; y++) for (let x = 1; x < 9; x++) {
      const hole = x >= 4 && x < 6 && y >= 4 && y < 6;
      const i = (y * cw + x) * 4;
      if (!hole) { img[i] = img[i + 1] = img[i + 2] = 30; m[y * cw + x] = 255; }
    }
    expect(refineMatte(m, cw, cw, img)[4 * cw + 4]).toBe(0);
  });

  it('keeps dark product pixels the model hesitated on (photo not on pure white)', () => {
    const cw = 6, img = Buffer.alloc(cw * cw * 4, 240), m = Buffer.alloc(cw * cw, 0);
    const i = (2 * cw + 2) * 4;
    img[i] = img[i + 1] = img[i + 2] = 20;
    m[2 * cw + 2] = 90;
    expect(refineMatte(m, cw, cw, img)[2 * cw + 2]).toBeGreaterThan(100);
  });

  it('outlines products on pure white from the photo, including clear glass', () => {
    // 32x32 pure white photo: a bottle (dark liquid + clear glass wall the model misses) and a stray speck
    const cw = 32, img = Buffer.alloc(cw * cw * 4, 255), m = Buffer.alloc(cw * cw, 0);
    const set = (x: number, y: number, v: number, mv: number) => { const i = (y * cw + x) * 4; img[i] = img[i + 1] = img[i + 2] = v; m[y * cw + x] = mv; };
    for (let y = 10; y < 22; y++) for (let x = 10; x < 22; x++) set(x, y, 235, 0);    // clear glass, model sees nothing
    for (let y = 13; y < 19; y++) for (let x = 13; x < 19; x++) set(x, y, 120, 255);  // liquid, model sure
    set(28, 2, 200, 0);                                                                // JPEG speck in the background
    const out: Buffer = refineMatte(m, cw, cw, img);
    expect(out[11 * cw + 11]).toBe(255); // glass kept
    expect(out[0]).toBe(0);              // background removed
    expect(out[2 * cw + 28]).toBe(0);    // speck dropped
  });

  it('applies the mask as alpha without changing colours', () => {
    const rgba = Buffer.from([10, 20, 30, 255, 40, 50, 60, 255]);
    expect([...withAlpha(rgba, Buffer.from([0, 128]))]).toEqual([10, 20, 30, 0, 40, 50, 60, 128]);
  });
});

describe('photoStats and secondPhotoIsBetter', () => {
  const sharp = require('sharp');
  const { photoStats, secondPhotoIsBetter } = require('../../src/catalog/imageProcess');
  /** White square photo with a bottle: dark cap and label; the glass has an outline or none. */
  async function bottle(size: number, outline: boolean): Promise<Buffer> {
    const s = size / 100;
    const body = outline
      ? `<rect x="${30 * s}" y="${25 * s}" width="${40 * s}" height="${65 * s}" fill="#ffffff" stroke="#9a9a9a" stroke-width="${1.5 * s}"/>`
      : '';
    const svg = `<svg xmlns="http://www.w3.org/2000/svg" width="${size}" height="${size}"><rect width="100%" height="100%" fill="#ffffff"/>
      ${body}<rect x="${42 * s}" y="${10 * s}" width="${16 * s}" height="${15 * s}" fill="#222"/>
      <rect x="${34 * s}" y="${50 * s}" width="${32 * s}" height="${20 * s}" fill="#444"/></svg>`;
    return sharp(Buffer.from(svg)).jpeg({ quality: 90 }).toBuffer();
  }
  it('measures the product size and how complete its silhouette is', async () => {
    const clear = await photoStats(await bottle(800, true));
    const washed = await photoStats(await bottle(800, false));
    expect(clear.product).toBeGreaterThan(600);
    expect(clear.solid).toBeGreaterThan(0.8);
    // Without an outline only the cap and label remain
    expect(washed.solid).toBeLessThan(0.6);
  });
  it('replaces a washed-out photo but keeps a fine one', async () => {
    const clear = await photoStats(await bottle(800, true));
    const washed = await photoStats(await bottle(800, false));
    expect(secondPhotoIsBetter(washed, clear, 1440)).toBe(true);
    expect(secondPhotoIsBetter(clear, washed, 1440)).toBe(false);
    expect(secondPhotoIsBetter(clear, clear, 1440)).toBe(false);
  });
  it('takes a much sharper copy of the same photo, up to what the largest size shows', async () => {
    const small = await photoStats(await bottle(500, true));
    const large = await photoStats(await bottle(1600, true));
    expect(secondPhotoIsBetter(small, large, 1440)).toBe(true);
    expect(secondPhotoIsBetter(large, small, 1440)).toBe(false);
    // Both already exceed the largest output: nothing to gain
    expect(secondPhotoIsBetter({ product: 2000, solid: 0.8 }, { product: 6000, solid: 0.8 }, 1440)).toBe(false);
  });
});
