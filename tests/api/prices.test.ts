import Database from 'better-sqlite3';
import http from 'http';
import type { AddressInfo } from 'net';
import express from 'express';

const mem = new Database(':memory:');
jest.mock('../../src/database/database', () => ({ __esModule: true, default: { getDb: () => mem } }));
jest.mock('../../src/catalog/imageWorkerClient', () => ({ matteInWorker: async () => null, sealInWorker: async () => null, stopImageWorker: () => undefined }));

import * as catalog from '../../src/catalog/catalog';
import * as priceBook from '../../src/catalog/prices';
import { transport } from '../../src/catalog/upstream';
import { errorHandler } from '../../src/api/middleware/errorHandler';
import router from '../../src/api/routes/simple';

let server: http.Server;
let base: string;
let asked: string[];
const realGet = transport.get;
const now = () => Math.floor(Date.now() / 1000);

const entry = (name: string) => catalog.upsertItem({ path: `Dior/${name}`, name, brand: 'Dior', mediaKey: null, image: null, variant: null, year: 2015, gender: null, rating: null, votes: null });
const offers = (...sized: Array<[number, number]>): priceBook.Offer[] => sized.map(([ml, price], i) => ({ shop: `shop${i}.com`, ml, price, currency: 'USD', link: null }));
const get = async (path: string) => { const res = await fetch(`${base}${path}`); return { status: res.status, body: await res.json() as Record<string, any> }; };
const post = async (body: unknown) => {
  const res = await fetch(`${base}/api/prices`, { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(body) });
  return { status: res.status, body: await res.json() as Record<string, any> };
};

beforeAll(async () => {
  catalog.initCatalog();
  server = express().use(express.json()).use('/api', router).use(errorHandler).listen(0);
  await new Promise((resolve) => server.once('listening', resolve));
  base = `http://127.0.0.1:${(server.address() as AddressInfo).port}`;
  transport.noGap = true;
});
afterAll(async () => {
  transport.get = realGet;
  transport.noGap = false;
  await new Promise((resolve) => server.close(resolve));
});
// No reading of one test lands in the next
afterEach(() => require('../../src/catalog/service').offersIdle());
beforeEach(() => {
  asked = [];
  for (const table of ['upstream_requests', 'upstream_state', 'market_offers', 'exchange_rates']) mem.prepare(`DELETE FROM ${table}`).run();
  // No source answers in these tests: what is stored is all there is
  transport.get = async (url: string) => { asked.push(url); return { status: 404, body: '', redirect: '' }; };
});

describe('GET /api/perfumes/{id}/prices', () => {
  it('answers from the stored offers, for the usual bottle or the size asked for', async () => {
    const id = entry('Stored');
    priceBook.store(id, offers([100, 140], [100, 120], [50, 90]), 'us');
    const usual = await get(`/api/perfumes/${id}/prices`);
    expect(usual.status).toBe(200);
    expect(usual.body).toMatchObject({ success: true, data: { id, currency: 'USD', estimate: { ml: 100, price: 130, basis: 'shops', shops: 2 }, sizes: [{ ml: 50 }, { ml: 100 }] } });
    expect(usual.body.incomplete).toBeUndefined();
    expect((await get(`/api/perfumes/${id}/prices?ml=50`)).body.data.estimate).toMatchObject({ ml: 50, price: 90 });
    expect((await get(`/api/perfumes/${id}/prices?ml=7.5`)).body.data.estimate).toMatchObject({ ml: 7.5, basis: 'scaled' });
    expect(asked).toEqual([]);
  });

  it('takes the currency in either case, and refuses one it cannot convert to', async () => {
    const id = entry('Converted');
    priceBook.store(id, offers([100, 116]), 'us');
    mem.prepare("INSERT INTO exchange_rates (base, day, rates, fetched_at) VALUES ('EUR', '2026-12-01', ?, ?)").run(JSON.stringify({ EUR: 1, USD: 1.16, RON: 5.09 }), now());
    expect((await get(`/api/perfumes/${id}/prices?currency=eur`)).body.data).toMatchObject({ currency: 'EUR', rateDay: '2026-12-01', estimate: { price: 100 } });
    const refused = await get(`/api/perfumes/${id}/prices?currency=XXX`);
    expect(refused.status).toBe(400);
    expect(refused.body).toMatchObject({ success: false, code: 'invalid_request', error: expect.stringContaining('EUR, RON, USD') });
  });

  it('takes the market in either case, says whose shops answered, and refuses one that is none', async () => {
    const id = entry('Market');
    priceBook.store(id, offers([100, 116]), 'us');
    expect((await get(`/api/perfumes/${id}/prices?market=US`)).body.data).toMatchObject({ market: 'us', listed: true, estimate: { price: 116 } });
    // No way to the EU's shops is set on this server: its own view answers, and says whose it is
    expect((await get(`/api/perfumes/${id}/prices?market=eu`)).body.data).toMatchObject({ market: 'us', estimate: { price: 116 } });
    const refused = await get(`/api/perfumes/${id}/prices?market=asia`);
    expect(refused.status).toBe(400);
    expect(refused.body).toMatchObject({ success: false, code: 'invalid_request', error: expect.stringContaining('market') });
    expect(asked).toEqual([]);
  });

  it('refuses a size or a currency that is not one', async () => {
    const id = entry('Checked');
    for (const query of ['ml=abc', 'ml=0', 'ml=5000', 'ml=-3', 'currency=EURO', 'currency=E1']) {
      expect((await get(`/api/perfumes/${id}/prices?${query}`)).status).toBe(400);
    }
    expect((await get('/api/perfumes/0/prices')).status).toBe(400);
    expect((await get('/api/perfumes/99999999/prices')).status).toBe(404);
  });

  it('says when the offers could not be read yet, so that "no price" is not taken for final', async () => {
    const id = entry('Waiting');
    const fill = mem.prepare('INSERT INTO upstream_requests (source, at) VALUES (?, ?)');
    for (let i = 0; i < 12; i++) fill.run('first', now());
    const res = await get(`/api/perfumes/${id}/prices`);
    expect(res.status).toBe(200);
    expect(res.body).toMatchObject({ success: true, data: { id, estimate: null }, incomplete: true, retryAfter: 30 });
  });
});

describe('a reading that failed', () => {
  it('is answered as not final, with the time until it is tried again', async () => {
    const id = entry('Failed Reading');
    priceBook.storeUnread(id, 'us');
    const res = await get(`/api/perfumes/${id}/prices`);
    expect(res.body).toMatchObject({ success: true, incomplete: true, data: { id, estimate: null } });
    expect(res.body.retryAfter).toBeGreaterThan(6 * 3600 - 10);
    expect(res.body.retryAfter).toBeLessThanOrEqual(6 * 3600);
    expect(asked).toEqual([]);
  });
});

describe('a source that rests', () => {
  it('is answered as not final, with the time until it can be asked again', async () => {
    const id = entry('Resting Source');
    // The source refused a moment ago: nothing is asked of it for half an hour
    transport.get = async (url: string) => { asked.push(url); return { status: 429, body: '', redirect: '' }; };
    expect((await get(`/api/perfumes/${id}/prices`)).body).toMatchObject({ incomplete: true, retryAfter: 30 * 60 });
    const again = await get(`/api/perfumes/${id}/prices`);
    expect(again.body.incomplete).toBe(true);
    expect(again.body.retryAfter).toBeGreaterThan(29 * 60);
    expect(asked.filter((url) => url.includes('/prices?'))).toHaveLength(1);
    // A shelf says the same: nothing of it can be there before the source is asked again
    const shelf = await post({ items: [{ id }] });
    expect(shelf.body).toMatchObject({ incomplete: true, data: [{ id, pending: true }] });
    expect(shelf.body.retryAfter).toBeGreaterThan(29 * 60);
    // ...unless something else on it is merely being read: then soon
    const other = entry('Resting Source Other');
    mem.prepare("UPDATE upstream_state SET value = '0' WHERE key = 'first:paused_until'").run();
    const fill = mem.prepare('INSERT INTO upstream_requests (source, at) VALUES (?, ?)');
    for (let i = 0; i < 12; i++) fill.run('first', now());
    expect((await post({ items: [{ id }, { id: other }] })).body).toMatchObject({ incomplete: true, retryAfter: 60 });
  });
});

describe('the market named in a request', () => {
  // eslint-disable-next-line @typescript-eslint/no-require-imports
  const service = require('../../src/catalog/service');
  afterEach(() => jest.restoreAllMocks());

  it('reaches the single price and the shelf, in lower case; none named is none', async () => {
    const id = entry('Passed On');
    priceBook.store(id, offers([100, 116]), 'us');
    const one = jest.spyOn(service, 'prices');
    await get(`/api/perfumes/${id}/prices?market=EU&ml=50`);
    expect(one).toHaveBeenLastCalledWith(id, { ml: 50, currency: undefined, market: 'eu' });
    await get(`/api/perfumes/${id}/prices?currency=eur`);
    expect(one).toHaveBeenLastCalledWith(id, { ml: undefined, currency: 'EUR', market: undefined });
    const shelf = jest.spyOn(service, 'shelf');
    await post({ items: [{ id }], currency: 'EUR', market: 'Us' });
    expect(shelf).toHaveBeenLastCalledWith([{ id }], 'EUR', 'us');
    await post({ items: [{ id }] });
    expect(shelf).toHaveBeenLastCalledWith([{ id }], undefined, undefined);
  });
});

describe('the readings that wait', () => {
  it('are at most a thousand: a shelf beyond that is asked for again later', async () => {
    // eslint-disable-next-line @typescript-eslint/no-require-imports
    const service = require('../../src/catalog/service');
    // Nothing can be read: every reading asked for stays queued
    const fill = mem.prepare('INSERT INTO upstream_requests (source, at) VALUES (?, ?)');
    for (let i = 0; i < 12; i++) fill.run('first', now());
    const before = service.offersQueued();
    const ids = Array.from({ length: 1040 }, (_, i) => entry(`Queued ${i}`));
    for (let at = 0; at < ids.length; at += 50) await post({ items: ids.slice(at, at + 50).map((id) => ({ id })) });
    expect(before).toBeLessThan(1000);
    expect(service.offersQueued()).toBe(1000);
  });
});

describe('the markets that can be asked', () => {
  it('are only this server\'s own when no proxy to another is set', () => {
    // eslint-disable-next-line @typescript-eslint/no-require-imports
    expect(require('../../src/catalog/service').priceMarkets()).toEqual({ us: 'open' });
  });
});

describe('POST /api/prices', () => {
  it('answers a shelf in one call, in the order given', async () => {
    const a = entry('Shelf A'), b = entry('Shelf B');
    priceBook.store(a, offers([100, 140]), 'us');
    priceBook.store(b, offers([50, 80]), 'us');
    const res = await post({ items: [{ id: b, ml: 50 }, { id: a }, { id: 99999999 }] });
    expect(res.status).toBe(200);
    expect(res.body.data).toMatchObject([{ id: b, estimate: { ml: 50, price: 80 } }, { id: a, estimate: { ml: 100, price: 140 } }]);
    expect(res.body.incomplete).toBeUndefined();
    expect(asked).toEqual([]);
  });

  it('marks what is still to be read, and when to ask again', async () => {
    const stored = entry('Shelf C'), fresh = entry('Shelf D');
    priceBook.store(stored, offers([100, 140]), 'us');
    // The source cannot be asked: the new perfume stays to be read
    const fill = mem.prepare('INSERT INTO upstream_requests (source, at) VALUES (?, ?)');
    for (let i = 0; i < 12; i++) fill.run('first', now());
    const res = await post({ items: [{ id: stored }, { id: fresh }] });
    expect(res.body).toMatchObject({ incomplete: true, retryAfter: 60, data: [{ id: stored, estimate: { price: 140 } }, { id: fresh, estimate: null, pending: true }] });
    expect(res.body.data[0].pending).toBeUndefined();
  });

  it('refuses a list that is empty, too long or misshapen', async () => {
    expect((await post({})).status).toBe(400);
    expect((await post({ items: [] })).status).toBe(400);
    expect((await post({ items: Array.from({ length: 51 }, (_, i) => ({ id: i + 1 })) })).status).toBe(400);
    expect((await post({ items: [{ id: 'x' }] })).status).toBe(400);
    expect((await post({ items: [{ id: 1, ml: 0 }] })).status).toBe(400);
    expect((await post({ items: [{ id: 1 }], currency: 'euros' })).status).toBe(400);
    expect((await post({ items: [{ id: 1 }], market: 'moon' })).status).toBe(400);
  });

  it('takes the market for the whole shelf', async () => {
    const a = entry('Shelf Market');
    priceBook.store(a, offers([100, 140]), 'us');
    const res = await post({ items: [{ id: a }], market: 'US' });
    expect(res.status).toBe(200);
    expect(res.body.data).toMatchObject([{ id: a, market: 'us', estimate: { price: 140 } }]);
  });
});
