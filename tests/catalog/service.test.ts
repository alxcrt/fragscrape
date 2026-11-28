import Database from 'better-sqlite3';

const mem = new Database(':memory:');
jest.mock('../../src/database/database', () => ({ __esModule: true, default: { getDb: () => mem } }));
// No model in tests: the worker gives no mask
jest.mock('../../src/catalog/imageWorkerClient', () => ({ matteInWorker: async () => null, stopImageWorker: () => undefined }));

import * as catalog from '../../src/catalog/catalog';
import { cleanName, opaqueBounds, toItem, IMAGE_VERSION } from '../../src/catalog/service';
import { errorCode } from '../../src/utils/apiResponse';

beforeAll(() => catalog.initCatalog());

describe('cleanName', () => {
  it('moves a trailing year into year', () => {
    expect(cleanName('Dior Homme Intense (2011)', null)).toEqual({ name: 'Dior Homme Intense', year: 2011 });
  });
  it('keeps an existing year and other names untouched', () => {
    expect(cleanName('Ombré Leather (2018)', 2018)).toEqual({ name: 'Ombré Leather', year: 2018 });
    expect(cleanName('Baccarat Rouge 540', 2015)).toEqual({ name: 'Baccarat Rouge 540', year: 2015 });
    expect(cleanName('Pornstar (Noyau Doux)', null)).toEqual({ name: 'Pornstar (Noyau Doux)', year: null });
  });
});

describe('opaqueBounds', () => {
  it('returns the opaque box as fractions', () => {
    const w = 10, h = 20, rgba = Buffer.alloc(w * h * 4, 0);
    for (let y = 5; y < 15; y++) for (let x = 2; x < 8; x++) rgba[(y * w + x) * 4 + 3] = 255;
    expect(opaqueBounds(rgba, w, h)).toEqual({ x: 0.2, y: 0.25, w: 0.6, h: 0.5 });
  });
  it('is null for a fully transparent image', () => {
    expect(opaqueBounds(Buffer.alloc(16, 0), 2, 2)).toBeNull();
  });
});

describe('toItem image state', () => {
  const base = { path: null, mediaKey: null, name: 'Aventus', brand: 'Creed', variant: null, year: 2010, gender: null, rating: null, votes: null };
  it('reports pending, ready and none', () => {
    const withImage = catalog.upsertItem({ ...base, path: 'Creed/aventus', image: 'perfumes/66/66dd48_x.jpg' });
    const noImage = catalog.upsertItem({ ...base, path: 'Creed/none', name: 'Ghost', image: null });
    expect(toItem(catalog.getById(withImage)!, 'https://h')).toMatchObject({ imageStatus: 'pending', imageVersion: IMAGE_VERSION, image: expect.stringContaining('&pending=1') });
    expect(toItem(catalog.getById(noImage)!, 'https://h')).toMatchObject({ imageStatus: 'none' });
    expect(toItem(catalog.getById(noImage)!, 'https://h').image).toBeUndefined();
    catalog.setImage(withImage, 240, 'image/webp', Buffer.from('x'));
    catalog.setImageMeta(withImage, { x: 0.1, y: 0.05, w: 0.8, h: 0.9 });
    const ready = toItem(catalog.getById(withImage)!, 'https://h');
    expect(ready).toMatchObject({ imageStatus: 'ready', imageBounds: { x: 0.1, y: 0.05, w: 0.8, h: 0.9 } });
    expect(ready.image).not.toContain('pending');
    expect(ready.image).toMatch(/&t=\d+$/);
    expect(ready.imageUpdatedAt).toMatch(/^\d{4}-\d{2}-\d{2}T/);
  });

  it('returns records for several ids in order, skipping unknown ones', () => {
    const a = catalog.upsertItem({ ...base, path: 'A/a', name: 'A', image: null });
    const b = catalog.upsertItem({ ...base, path: 'B/b', name: 'B', image: null });
    expect(catalog.getByIds([b, 999999, a]).map((r) => r.id)).toEqual([b, a]);
  });
});

describe('errorCode', () => {
  it('maps statuses to stable codes', () => {
    expect([400, 401, 404, 429, 502, 500].map(errorCode)).toEqual(['invalid_request', 'unauthorized', 'not_found', 'rate_limited', 'upstream_error', 'internal_error']);
  });
});

describe('pacing of live lookups', () => {
  const { transport } = require('../../src/catalog/upstream');
  const { match, autocomplete } = require('../../src/catalog/service');
  const original = transport.get;
  let calls: string[];
  beforeAll(() => { transport.noGap = true; });
  beforeEach(() => {
    calls = [];
    mem.prepare('DELETE FROM upstream_requests').run();
    mem.prepare('DELETE FROM upstream_state').run();
    mem.prepare('DELETE FROM live_queries').run();
  });
  afterAll(() => { transport.get = original; transport.noGap = false; });

  it('keeps a scanned shelf inside the per-minute budget (it used to send over 60 lookups at once)', async () => {
    transport.get = async (url: string) => { calls.push(url); return { status: 200, body: '<html></html>', redirect: '' }; };
    const texts = Array.from({ length: 20 }, (_, i) => `Maison Inconnue Flacon Mystere${i} Extrait Rare${i} eau de parfum 100ml`);
    const results = await Promise.all(texts.map((text) => match(text, 5)));
    expect(results).toHaveLength(20);
    expect(calls.length).toBeGreaterThan(0);
    expect(calls.length).toBeLessThanOrEqual(20);
  });

  it('answers from the catalog at once while the source refuses, without asking again', async () => {
    transport.get = async (url: string) => { calls.push(url); return { status: 403, body: 'bot check', redirect: '' }; };
    const started = Date.now();
    expect(await match('Completely Unknown Thing eau de toilette', 5)).toEqual([]);
    expect(await autocomplete('unknownthing', 8)).toEqual([]);
    expect(await match('Another Unknown Bottle', 5)).toEqual([]);
    expect(calls).toHaveLength(1);
    expect(Date.now() - started).toBeLessThan(1000);
  });
});

describe('photos that do not download', () => {
  const sharp = require('sharp');
  const service = require('../../src/catalog/service');
  const second = require('../../src/catalog/second');
  const realFetch = global.fetch;
  let requested: string[];
  afterEach(() => { global.fetch = realFetch; });
  beforeEach(() => {
    requested = [];
    mem.prepare('DELETE FROM image_jobs').run();
  });
  const photo = () => sharp({ create: { width: 64, height: 64, channels: 3, background: '#ffffff' } }).jpeg().toBuffer();
  const respond = (body: Buffer | null, url: string) => (body
    ? { ok: true, url, headers: new Headers({ 'content-type': 'image/jpeg' }), arrayBuffer: async () => body }
    : { ok: false, url, headers: new Headers() });

  it('end the queue run instead of spinning: the job gives up and is not queued again', async () => {
    global.fetch = (async (url: string) => { requested.push(String(url)); throw new Error('network down'); }) as unknown as typeof fetch;
    const id = catalog.upsertItem({ path: 'Gone/photo', mediaKey: 'dddddd', image: 'perfumes/dd/dddddd_x.jpg', name: 'No Photo', brand: 'Gone', variant: null, year: 2020, gender: null, rating: 9, votes: 5000000 });
    // With nothing requested, the idle pass picks the most popular perfumes without a cut-out: this one first
    await service.drainImages();
    expect(mem.prepare('SELECT attempts FROM image_jobs WHERE id = ?').get(id)).toEqual({ attempts: 3 });
    expect(requested.filter((u) => u.includes('dddddd'))).toHaveLength(1);
    // A later run has nothing to do for it, and the idle pass rests after the failures
    const before = requested.length;
    await service.drainImages();
    expect(requested.length).toBe(before);
    // Viewing it does not ask the photo host again either: "gone" is remembered for a while
    expect(await service.image(id, 'small')).toBeNull();
    expect(await service.image(id, 'large')).toBeNull();
    expect(requested.length).toBe(before);
  }, 20000);

  it('fall back to the other photo and reopen the choice, so the cut-out is not rendered over and over', async () => {
    const jpeg = await photo();
    global.fetch = (async (url: string) => { requested.push(String(url)); return respond(String(url).includes('/o.77.jpg') ? null : jpeg, String(url)); }) as unknown as typeof fetch;
    const id = catalog.upsertItem({ path: 'Le_Labo/fallback', mediaKey: 'eeeeee', image: 'perfumes/ee/eeeeee_x.jpg', name: 'Fallback', brand: 'Le Labo', variant: null, year: 2019, gender: null, rating: 8, votes: 10 });
    mem.prepare('INSERT INTO second_link (id, sid, path, photo) VALUES (?, 77, ?, 1)').run(id, '/perfume/Le-Labo/Fallback-77.html');
    const img = await service.image(id, 'small');
    expect(img).toMatchObject({ final: false, type: 'image/webp' });
    // The second photo was asked for once, did not download, and the first photo was used
    expect(requested.filter((u) => u.includes('/o.77.jpg'))).toHaveLength(1);
    expect(second.linked(id)).toMatchObject({ sid: 77, photo: null });
    // A cut-out made from the first photo is then current, not "outdated"
    mem.prepare("INSERT INTO image_cache_v4 (id, width, type, data) VALUES (?, 240, 'image/webp', x'00')").run(id);
    mem.prepare("INSERT INTO image_meta (id, bounds, model, source) VALUES (?, NULL, 'bria+glass', 'first')").run(id);
    expect(service.imageStored(id, 'small')).toBe(true);
  }, 20000);

  it('count as work for the limiter when the asked size is not stored, even if another size is', () => {
    const id = catalog.upsertItem({ path: 'Le_Labo/sizes', mediaKey: 'abab12', image: 'perfumes/ab/abab12_x.jpg', name: 'Sizes', brand: 'Le Labo', variant: null, year: 2019, gender: null, rating: 8, votes: 10 });
    expect(service.imageStored(id, 'small')).toBe(false);
    mem.prepare("INSERT INTO image_cache_v4 (id, width, type, data) VALUES (?, 240, 'image/webp', x'00')").run(id);
    mem.prepare("INSERT INTO image_meta (id, bounds, model, source) VALUES (?, NULL, 'bria+glass', 'first')").run(id);
    expect(service.imageStored(id, 'small')).toBe(true);
    // Rendered before the largest size existed: asking for it downloads the photo again
    expect(service.imageStored(id, 'xl')).toBe(false);
  });

  it('are refused when the photo host redirects to another host', async () => {
    const jpeg = await photo();
    global.fetch = (async (url: string) => { requested.push(String(url)); return respond(jpeg, 'https://elsewhere.example/x.jpg'); }) as unknown as typeof fetch;
    const id = catalog.upsertItem({ path: 'Le_Labo/redirected', mediaKey: 'ffffff', image: 'perfumes/ff/ffffff_x.jpg', name: 'Redirected', brand: 'Le Labo', variant: null, year: 2019, gender: null, rating: 8, votes: 10 });
    expect(await service.image(id, 'small')).toBeNull();
  }, 20000);
});
