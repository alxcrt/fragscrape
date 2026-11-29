import sharp from 'sharp';
import { parseVariant, renderVariant, photoBox, snapWidth, variantKey, remember, remembered } from '../../src/catalog/imageVariant';

/** A 400 x 400 cut-out: a red bottle 100 wide and 320 tall, transparent around it. */
async function cutout(): Promise<Buffer> {
  const rgba = Buffer.alloc(400 * 400 * 4);
  for (let y = 40; y < 360; y++) for (let x = 100; x < 200; x++) rgba.set([200, 30, 30, 255], (y * 400 + x) * 4);
  return sharp(rgba, { raw: { width: 400, height: 400, channels: 4 } }).webp({ lossless: true }).toBuffer();
}
const BOX = { x: 0.25, y: 0.1, w: 0.25, h: 0.8 };
const sizeOf = async (image: Buffer) => { const m = await sharp(image).metadata(); return { width: m.width, height: m.height, format: m.format, alpha: m.hasAlpha }; };
const ask = (query: Record<string, string>, ext = 'webp') => parseVariant(query, ext);

describe('what an image URL asks for', () => {
  it('is the stored image when nothing is asked', () => {
    expect(ask({})).toEqual({ variant: null });
    expect(ask({ size: 'large', v: '7', t: '1795830000', pending: '1' })).toEqual({ variant: null });
    // padding and a square fit change nothing by themselves
    expect(ask({ fit: 'square', pad: '10' })).toEqual({ variant: null });
  });

  it('reads the crop, the width, the margin, the background and the format', () => {
    expect(ask({ fit: 'trim' }).variant).toEqual({ width: 240, trim: true, pad: 0, bg: null, format: 'webp' });
    expect(ask({ trim: '1', size: 'xl' }).variant).toMatchObject({ width: 1440, trim: true });
    expect(ask({ fit: 'trim', w: '500', pad: '7.5', bg: 'F5F2EC' }, 'avif').variant).toEqual({ width: 640, trim: true, pad: 7.5, bg: 'f5f2ec', format: 'avif' });
    expect(ask({ bg: 'abc' }, 'png').variant).toMatchObject({ bg: 'aabbcc', format: 'png', trim: false });
    // a JPEG cannot be transparent
    expect(ask({}, 'jpg').variant).toMatchObject({ format: 'jpg', bg: 'ffffff', width: 240 });
    expect(ask({ w: '720' }).variant).toMatchObject({ width: 720, trim: false, format: 'webp' });
  });

  it('rounds a width up to the next of a fixed set, so one perfume has few different images', () => {
    expect([1, 96, 97, 250, 721, 1440, 5000].map(snapWidth)).toEqual([96, 96, 160, 320, 960, 1440, 1440]);
  });

  it('says what is wrong with a parameter', () => {
    expect(ask({ w: 'big' }).error).toMatch(/w must/);
    expect(ask({ w: '0' }).error).toMatch(/w must/);
    expect(ask({ fit: 'cover' }).error).toMatch(/fit must/);
    expect(ask({ fit: 'trim', pad: '40' }).error).toMatch(/pad must/);
    expect(ask({ bg: 'red' }).error).toMatch(/bg must/);
    expect(ask({}, 'gif').error).toMatch(/format/);
  });

  it('names each variant differently', () => {
    const keys = [ask({ fit: 'trim' }), ask({ fit: 'trim', w: '480' }), ask({ fit: 'trim', pad: '5' }), ask({ fit: 'trim', bg: 'fff' }), ask({ fit: 'trim' }, 'avif'), ask({ w: '240' })]
      .map((r) => variantKey(r.variant!));
    expect(new Set(keys).size).toBe(keys.length);
  });
});

describe('a made-to-order image', () => {
  it('is the bottle alone when trimmed, to fit the width asked for', async () => {
    const out = await renderVariant(await cutout(), ask({ fit: 'trim' }).variant!, BOX);
    expect(await sizeOf(out)).toMatchObject({ width: 75, height: 240, format: 'webp' });
  });

  it('is never enlarged beyond what is stored', async () => {
    const out = await renderVariant(await cutout(), ask({ fit: 'trim', size: 'xl' }).variant!, BOX);
    expect(await sizeOf(out)).toMatchObject({ width: 100, height: 320 });
  });

  it('gets a margin in percent of the bottle\'s longer side', async () => {
    const out = await renderVariant(await cutout(), ask({ fit: 'trim', size: 'xl', pad: '10' }).variant!, BOX);
    expect(await sizeOf(out)).toMatchObject({ width: 164, height: 384 });
    // the margin is transparent
    const { data } = await sharp(out).ensureAlpha().raw().toBuffer({ resolveWithObject: true });
    expect(data[3]).toBe(0);
  });

  it('keeps the photo\'s square framing when not trimmed', async () => {
    const out = await renderVariant(await cutout(), ask({ w: '96' }).variant!, null);
    expect(await sizeOf(out)).toMatchObject({ width: 96, height: 96 });
  });

  it('comes on a background colour, and as JPEG, PNG or AVIF', async () => {
    const jpg = await renderVariant(await cutout(), ask({ fit: 'trim', pad: '10', size: 'xl', bg: '00ff00' }, 'jpg').variant!, BOX);
    expect(await sizeOf(jpg)).toMatchObject({ format: 'jpeg', alpha: false, width: 164 });
    const corner = await sharp(jpg).raw().toBuffer();
    expect(corner[0]).toBeLessThan(40);
    expect(corner[1]).toBeGreaterThan(215);
    expect((await sizeOf(await renderVariant(await cutout(), ask({ fit: 'trim' }, 'png').variant!, BOX))).format).toBe('png');
    expect((await sizeOf(await renderVariant(await cutout(), ask({ fit: 'trim' }, 'avif').variant!, BOX))).format).toBe('heif');
  });

  it('is left uncropped when the bottle\'s box is not known', async () => {
    const out = await renderVariant(await cutout(), ask({ fit: 'trim', size: 'xl' }).variant!, null);
    expect(await sizeOf(out)).toMatchObject({ width: 400, height: 400 });
  });
});

describe('the bottle\'s box in a plain photo', () => {
  const photo = (background: string, bottle: boolean) => {
    const base = sharp({ create: { width: 300, height: 300, channels: 3, background } });
    return (bottle
      ? base.composite([{ input: { create: { width: 90, height: 210, channels: 3, background: '#203040' } }, left: 105, top: 60 }])
      : base).jpeg({ quality: 95 }).toBuffer();
  };

  it('is what the background does not reach from the edge', async () => {
    const box = (await photoBox(await photo('#ffffff', true)))!;
    expect(box.x).toBeCloseTo(0.35, 1);
    expect(box.y).toBeCloseTo(0.2, 1);
    expect(box.w).toBeCloseTo(0.3, 1);
    expect(box.h).toBeCloseTo(0.7, 1);
  });

  it('is not known when there is nothing but background', async () => {
    expect(await photoBox(await photo('#ffffff', false))).toBeNull();
  });
});

describe('made images kept in memory', () => {
  it('are found again, and the oldest go first when memory is full', () => {
    const big = () => Buffer.alloc(40 * 1024 * 1024);
    remember('a', big());
    remember('b', big());
    expect(remembered('a')).not.toBeNull();
    // a third does not fit beside two: the least recently used one goes
    remember('c', big());
    expect(remembered('b')).toBeNull();
    expect(remembered('a')).not.toBeNull();
    expect(remembered('c')).not.toBeNull();
    remember('a', Buffer.alloc(1)); remember('c', Buffer.alloc(1));
  });
});
