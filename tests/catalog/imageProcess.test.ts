import sharp from 'sharp';
import { isPlaceholder, photoStats, refineMatte, secondPhotoIsBetter, whiteBorderRatio, withAlpha } from '../../src/catalog/imageProcess';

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
  const stats = async (size: number, outline: boolean) => (await photoStats(await bottle(size, outline)))!;
  it('measures the product size and how complete its silhouette is', async () => {
    const clear = await stats(800, true);
    const washed = await stats(800, false);
    expect(clear.product).toBeGreaterThan(600);
    expect(clear.solid).toBeGreaterThan(0.8);
    // Without an outline only the cap and label remain
    expect(washed.solid).toBeLessThan(0.6);
  });
  it('replaces a washed-out photo but keeps a fine one', async () => {
    const clear = await stats(800, true);
    const washed = await stats(800, false);
    expect(secondPhotoIsBetter(washed, clear, 1440)).toBe(true);
    expect(secondPhotoIsBetter(clear, washed, 1440)).toBe(false);
    expect(secondPhotoIsBetter(clear, clear, 1440)).toBe(false);
  });
  it('takes a much sharper copy of the same photo, up to what the largest size shows', async () => {
    const small = await stats(500, true);
    const large = await stats(1600, true);
    expect(secondPhotoIsBetter(small, large, 1440)).toBe(true);
    expect(secondPhotoIsBetter(large, small, 1440)).toBe(false);
    // Both already exceed the largest output: nothing to gain
    const big = { solid: 0.8, aspect: 0.5, plain: 1 };
    expect(secondPhotoIsBetter({ product: 2000, ...big }, { product: 6000, ...big }, 1440)).toBe(false);
  });

  /** The same bottle, smaller, in front of its box: a white box with a grey outline and lettering. */
  async function boxed(size: number): Promise<Buffer> {
    const s = size / 100;
    const svg = `<svg xmlns="http://www.w3.org/2000/svg" width="${size}" height="${size}"><rect width="100%" height="100%" fill="#ffffff"/>
      <rect x="${30 * s}" y="${8 * s}" width="${50 * s}" height="${80 * s}" fill="#fbfbfb" stroke="#8a8a8a" stroke-width="${0.8 * s}"/>
      <rect x="${48 * s}" y="${14 * s}" width="${24 * s}" height="${5 * s}" fill="#333"/>
      <rect x="${22 * s}" y="${38 * s}" width="${26 * s}" height="${52 * s}" fill="#ffffff" stroke="#9a9a9a" stroke-width="${1.2 * s}"/>
      <rect x="${30 * s}" y="${28 * s}" width="${10 * s}" height="${10 * s}" fill="#222"/>
      <rect x="${25 * s}" y="${55 * s}" width="${20 * s}" height="${14 * s}" fill="#444"/></svg>`;
    return sharp(Buffer.from(svg)).jpeg({ quality: 90 }).toBuffer();
  }
  it('measures the shape of the product and whether the photo is a studio shot', async () => {
    const lone = await stats(800, true);
    expect(lone.aspect).toBeGreaterThan(0.5);
    expect(lone.aspect).toBeLessThan(0.6);
    expect(lone.plain).toBe(1);
    const inBox = (await photoStats(await boxed(800)))!;
    expect(inBox.aspect).toBeGreaterThan(0.7);
    // On a table in front of a wall: much of the photo's edge is not one background colour
    const scene = Buffer.from(`<svg xmlns="http://www.w3.org/2000/svg" width="800" height="800"><rect width="100%" height="100%" fill="#f2f0ec"/>
      <rect y="520" width="800" height="280" fill="#7a6552"/><rect x="330" y="200" width="140" height="380" fill="#c9a650"/></svg>`);
    expect((await photoStats(await sharp(scene).jpeg().toBuffer()))!.plain).toBeLessThan(0.8);
  });
  it('keeps the first photo when the second shows the bottle in front of its box, however large', async () => {
    const first = await stats(500, true);
    const inBox = (await photoStats(await boxed(2400)))!;
    // Larger and more solid by the old measure: the box made the "product"
    expect(inBox.product).toBeGreaterThan(1.5 * first.product);
    expect(secondPhotoIsBetter(first, inBox, 1440)).toBe(false);
    // The same bottle alone, as large, still wins
    expect(secondPhotoIsBetter(first, await stats(2400, true), 1440)).toBe(true);
  });
  it('keeps the first photo when the second is not a studio shot', () => {
    const first = { product: 700, solid: 0.85, aspect: 0.45, plain: 0.88 };
    expect(secondPhotoIsBetter(first, { product: 2000, solid: 0.85, aspect: 0.45, plain: 0.6 }, 1440)).toBe(false);
    expect(secondPhotoIsBetter(first, { product: 2000, solid: 0.85, aspect: 0.45, plain: 0.95 }, 1440)).toBe(true);
    // Neither is a studio shot: the plainer of the two may still win
    expect(secondPhotoIsBetter({ ...first, plain: 0.5 }, { product: 2000, solid: 0.85, aspect: 0.45, plain: 0.6 }, 1440)).toBe(true);
  });
  it('lets a narrower second photo through: the first may be the one with the box', () => {
    const first = { product: 700, solid: 0.9, aspect: 0.8, plain: 0.9 };
    expect(secondPhotoIsBetter(first, { product: 2000, solid: 0.85, aspect: 0.45, plain: 1 }, 1440)).toBe(true);
  });
});

describe('isPlaceholder', () => {
  /**
   * A drawing of the second source's "image coming soon" graphic (1024 x 1536): a grey bottle
   * on light grey with a white disc in its middle and a line of white capitals below.
   */
  function comingSoon(): Buffer {
    const grey = '#b3b3b3';
    return Buffer.from(`<svg xmlns="http://www.w3.org/2000/svg" width="1024" height="1536"><rect width="100%" height="100%" fill="#eeeeee"/>
      <rect x="409" y="183" width="207" height="170" rx="10" fill="${grey}"/><circle cx="512" cy="256" r="22" fill="none" stroke="#ffffff" stroke-width="14"/>
      <rect x="374" y="367" width="277" height="84" rx="8" fill="${grey}"/>
      <path d="M384 474 L640 474 L830 570 Q843 580 843 600 L834 1290 Q830 1340 770 1340 L254 1340 Q194 1340 190 1290 L181 600 Q181 580 194 570 Z" fill="${grey}"/>
      <circle cx="512" cy="806" r="166" fill="#ffffff"/>
      <text x="512" y="1150" font-family="Arial, Helvetica, sans-serif" font-weight="bold" font-size="56" fill="#ffffff" text-anchor="middle">IMAGE COMING SOON</text></svg>`);
  }
  it('recognises the graphic, also shrunk and recompressed', async () => {
    const png = await sharp(comingSoon()).png().toBuffer();
    expect(await isPlaceholder(png)).toBe(true);
    expect(await isPlaceholder(await sharp(png).resize(300).jpeg({ quality: 60 }).toBuffer())).toBe(true);
  });
  it('takes a bottle photo, or a plain grey picture, for what it is', async () => {
    const bottle = Buffer.from(`<svg xmlns="http://www.w3.org/2000/svg" width="600" height="900"><rect width="100%" height="100%" fill="#ffffff"/>
      <rect x="250" y="120" width="100" height="120" fill="#222"/><rect x="150" y="240" width="300" height="560" rx="30" fill="#c9a650"/></svg>`);
    expect(await isPlaceholder(await sharp(bottle).jpeg().toBuffer())).toBe(false);
    expect(await isPlaceholder(await sharp({ create: { width: 400, height: 600, channels: 3, background: '#eeeeee' } }).png().toBuffer())).toBe(false);
  });
});
