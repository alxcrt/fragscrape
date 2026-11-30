import Database from 'better-sqlite3';
import sharp from 'sharp';

const mem = new Database(':memory:');
jest.mock('../../src/database/database', () => ({ __esModule: true, default: { getDb: () => mem } }));
// No model in tests
jest.mock('../../src/catalog/imageWorkerClient', () => ({
  matteInWorker: async () => null,
  sealInWorker: async () => null,
  stopImageWorker: () => undefined,
}));

import * as catalog from '../../src/catalog/catalog';
import * as service from '../../src/catalog/service';
import { pinCutout, unpinCutout } from '../../src/catalog/pinned';

beforeAll(() => catalog.initCatalog());

const W = 200, H = 300;
/** A bottle-shaped block on nothing; `opaque` is the alpha its solid pixels carry. */
async function cutout(opaque = 254, format: 'png' | 'webp' = 'png'): Promise<Buffer> {
  const rgba = Buffer.alloc(W * H * 4);
  for (let y = 30; y < 270; y++) {
    for (let x = 50; x < 150; x++) rgba.set([200, 160, 40, opaque], (y * W + x) * 4);
  }
  const image = sharp(rgba, { raw: { width: W, height: H, channels: 4 } });
  return format === 'png' ? image.png().toBuffer() : image.webp({ lossless: true }).toBuffer();
}

let n = 0;
const perfume = (name: string) => {
  n++;
  return catalog.upsertItem({
    path: `Pinned/${name}`, mediaKey: `pin${String(n).padStart(3, '0')}`, image: `perfumes/pi/pin${String(n).padStart(3, '0')}_${name.toLowerCase()}-pinned_1200.jpg`,
    name, brand: 'Pinned', variant: null, year: 2020, gender: null, rating: 8, votes: 10,
  });
};
const model = (id: number) => (mem.prepare('SELECT model, pinned, source FROM image_meta WHERE id = ?').get(id) as { model: string; pinned: string | null; source: string | null });
const queued = (id: number) => !!mem.prepare('SELECT 1 FROM image_jobs WHERE id = ?').get(id);

describe('a cut-out put in by hand', () => {
  it('is stored in the three sizes like any other, fully opaque where the picture is solid', async () => {
    const id = perfume('Stored');
    catalog.enqueueImageJob(id, 1);
    const pinned = await pinCutout(id, await cutout(254), 'second-cutout', 'second');
    expect(pinned).toMatchObject({ width: W, height: H, bounds: { x: 0.25, y: 0.1, w: 0.5, h: 0.8 }, aspect: 0.417 });
    // Fitted into 240 px; never enlarged for the two larger sizes
    for (const [width, w, h] of [[240, 160, 240], [720, W, H], [1440, W, H]]) {
      const stored = catalog.getImage(id, width)!;
      expect(stored.type).toBe('image/webp');
      const { data, info } = await sharp(stored.data).raw().toBuffer({ resolveWithObject: true });
      expect([info.width, info.height]).toEqual([w, h]);
      // 254 in the picture is solid in the cut-out; outside the bottle nothing
      expect(data[((h >> 1) * w + (w >> 1)) * 4 + 3]).toBe(255);
      expect(data[((h >> 1) * w + (w >> 4)) * 4 + 3]).toBe(0);
    }
    expect(model(id)).toEqual({ model: 'pinned', pinned: 'second-cutout', source: 'second' });
    expect(queued(id)).toBe(false);
    expect(catalog.pinnedImages().map((row) => row.id)).toContain(id);
  });

  it('is refused when it is a photo, has its background, shows nothing, or names no perfume', async () => {
    const id = perfume('Refused');
    const photo = await sharp({ create: { width: 64, height: 64, channels: 3, background: '#ffffff' } }).jpeg().toBuffer();
    await expect(pinCutout(id, photo, 'file')).rejects.toThrow(/no transparency/);
    const opaque = await sharp({ create: { width: 64, height: 64, channels: 4, background: { r: 255, g: 255, b: 255, alpha: 1 } } }).png().toBuffer();
    await expect(pinCutout(id, opaque, 'file')).rejects.toThrow(/background was not removed/);
    const empty = await sharp({ create: { width: 64, height: 64, channels: 4, background: { r: 0, g: 0, b: 0, alpha: 0 } } }).png().toBuffer();
    await expect(pinCutout(id, empty, 'file')).rejects.toThrow(/no product/);
    await expect(pinCutout(987654, await cutout(), 'file')).rejects.toThrow(/No perfume/);
    await expect(pinCutout(id, await cutout(), ' ')).rejects.toThrow(/origin/);
    expect(catalog.getImage(id, 240)).toBeNull();
    expect(catalog.getImageMeta(id)).toBeNull();
  });

  it('is left alone by the pipeline: no other recipe and no photo choice renders it again', async () => {
    const id = perfume('Kept');
    await pinCutout(id, await cutout(255, 'webp'), 'file');
    // A cut-out of the pipeline's own with this record would be made again twice over: its
    // "model" is not the current recipe, and the other source's photo has been chosen since
    mem.prepare('INSERT INTO second_link (id, sid, path, photo) VALUES (?, 4242, ?, 1)').run(id, '/perfume/Pinned/Kept-4242.html');
    expect(service.imageStored(id, 'small')).toBe(true);
    const realFetch = global.fetch;
    const requested: string[] = [];
    global.fetch = (async (url: string) => { requested.push(String(url)); throw new Error('no network in this test'); }) as unknown as typeof fetch;
    try {
      const before = catalog.getImage(id, 1440)!.data;
      expect(await service.image(id, 'xl')).toMatchObject({ final: true, body: before });
      expect(queued(id)).toBe(false);
      // Even a job left over from before the pin is dropped without a download
      catalog.enqueueImageJob(id, 2);
      await service.drainImages();
      expect(queued(id)).toBe(false);
      expect(requested.filter((url) => url.includes('4242') || url.includes('kept'))).toHaveLength(0);
      expect(catalog.getImage(id, 1440)!.data.equals(before)).toBe(true);
    } finally {
      global.fetch = realFetch;
    }
  }, 20000);

  it('goes back to the pipeline when unpinned: served until its turn comes, then rendered again', async () => {
    const id = perfume('Unpinned');
    expect(unpinCutout(id)).toBe(false);
    await pinCutout(id, await cutout(), 'file');
    expect(unpinCutout(id)).toBe(true);
    expect(model(id)).toMatchObject({ model: 'stale', pinned: null });
    expect(queued(id)).toBe(true);
    expect(catalog.getImage(id, 240)).not.toBeNull();
    // Stored, but no longer an answer the limiter may wave through as final
    expect(service.imageStored(id, 'small')).toBe(false);
    expect(unpinCutout(id)).toBe(false);
  });
});
