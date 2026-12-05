import Database from 'better-sqlite3';
import http from 'http';
import type { AddressInfo } from 'net';
import express from 'express';

const mem = new Database(':memory:');
/** First-source details stored for a perfume page, by its address: the only ones that count as read */
const stored = new Map<string, unknown>();
jest.mock('../../src/database/database', () => ({
  __esModule: true,
  default: {
    getDb: () => mem,
    getPerfumeByUrlAnyAge: (url: string) => (stored.has(url) ? { ageSeconds: 0, perfume: stored.get(url) } : null),
    savePerfume: () => undefined,
  },
}));
jest.mock('../../src/catalog/imageWorkerClient', () => ({ matteInWorker: async () => null, sealInWorker: async () => null, stopImageWorker: () => undefined }));

import * as catalog from '../../src/catalog/catalog';
import * as service from '../../src/catalog/service';
import * as secondSource from '../../src/catalog/second';
import { perfumeUrl } from '../../src/catalog/source';
import { transport } from '../../src/catalog/upstream';
import { errorHandler } from '../../src/api/middleware/errorHandler';
import router from '../../src/api/routes/simple';
import type { ApiResponse } from '../../src/types';

let server: http.Server;
let base: string;
/** Pages asked of the sources (none answers: a reading read ahead finds nothing) */
let asked: string[];
const realGet = transport.get;

type Batch = Omit<ApiResponse<unknown>, 'data'> & { data: service.BatchItem[] };
const get = async (path: string) => { const res = await fetch(`${base}${path}`); return { status: res.status, body: await res.json() as Batch }; };
const firstPages = () => asked.filter((url) => url.includes('/Perfumes/'));

let n = 0;
/** A perfume with a first-source page; `notes` stores its details as read */
const perfume = (notes?: { top: string[]; heart: string[]; base: string[] }) => {
  n++;
  const path = `Batch/perfume-${n}`;
  const id = catalog.upsertItem({ path, name: `Perfume ${n}`, brand: 'Batch', mediaKey: null, image: null, variant: null, year: 2020, gender: null, rating: null, votes: null });
  if (notes) stored.set(perfumeUrl(path), { name: `Perfume ${n}`, brand: 'Batch', url: perfumeUrl(path), notes });
  return id;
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
beforeEach(() => {
  asked = [];
  service.forgetReadAhead();
  for (const table of ['upstream_requests', 'upstream_state']) mem.prepare(`DELETE FROM ${table}`).run();
  transport.get = async (url: string) => { asked.push(url); return { status: 404, body: '', redirect: '' }; };
});

describe('GET /api/perfumes?ids=', () => {
  it('answers as before without include: no notes, nothing pending, nothing read', async () => {
    const a = perfume({ top: ['Bergamot'], heart: ['Rose'], base: ['Musk'] });
    const b = perfume();
    const res = await get(`/api/perfumes?ids=${b},${a}`);
    expect(res.status).toBe(200);
    expect(res.body.data.map((item) => item.id)).toEqual([b, a]);
    for (const item of res.body.data) {
      expect(item).not.toHaveProperty('notes');
      expect(item).not.toHaveProperty('notesPending');
    }
    expect(res.body.incomplete).toBeUndefined();
    expect(asked).toEqual([]);
  });

  it('with include=notes gives each perfume the notes its own answer gives, from both sources\' stored details', async () => {
    const id = perfume({ top: ['Bergamot', 'Pink Pepper'], heart: ['Rose'], base: ['Musk'] });
    // The second source's details, read earlier: they confirm and add to the first's
    mem.prepare("INSERT INTO second_link (id, sid, path, photo, checked_at) VALUES (?, 5001, '/perfume/Batch/One-5001.html', 0, datetime('now'))").run(id);
    mem.prepare("INSERT INTO second_detail (id, data, fetched_at) VALUES (?, ?, datetime('now'))")
      .run(id, JSON.stringify({ accords: [], perfumers: [], notes: { top: ['Bergamot'], heart: ['Rose', 'Jasmine'], base: ['Musk', 'Amber'] } }));
    catalog.setSimilar(id, []);
    const res = await get(`/api/perfumes?ids=${id}&include=notes`);
    expect(res.status).toBe(200);
    const single = await fetch(`${base}/api/perfumes/${id}`).then((r) => r.json()) as { data: { notes?: unknown } };
    expect(single.data.notes).toBeDefined();
    expect(res.body.data[0].notes).toEqual(single.data.notes);
    expect(res.body.data[0].notes!.heart).toEqual(expect.arrayContaining(['Rose', 'Jasmine']));
    expect(res.body.data[0]).not.toHaveProperty('notesPending');
    expect(res.body.incomplete).toBeUndefined();
    expect(firstPages()).toEqual([]);
  });

  it('says which perfumes\' notes are still to be read, reads a few of them ahead, and the same one not again soon', async () => {
    const known = perfume({ top: ['Lemon'], heart: [], base: ['Vetiver'] });
    const unread = [perfume(), perfume(), perfume(), perfume(), perfume()];
    const ids = [known, ...unread].join(',');
    const first = await get(`/api/perfumes?ids=${ids}&include=notes`);
    expect(first.status).toBe(200);
    expect(first.body.incomplete).toBe(true);
    expect(first.body.retryAfter).toBe(60);
    expect(first.body.data[0]).toMatchObject({ id: known, notes: { top: ['Lemon'], base: ['Vetiver'] } });
    expect(first.body.data[0]).not.toHaveProperty('notesPending');
    for (const item of first.body.data.slice(1)) {
      expect(item).toMatchObject({ notesPending: true });
      expect(item).not.toHaveProperty('notes');
    }
    // The answer waited for nothing; three readings went to the background, in the order given
    await service.detailsIdle();
    const readFirst = firstPages();
    expect(readFirst).toHaveLength(3);
    expect(readFirst).toEqual(unread.slice(0, 3).map((id) => perfumeUrl(catalog.getById(id)!.path!)));
    // Asked again: the other two are read ahead; the first three not again within a quarter of an hour
    asked = [];
    await get(`/api/perfumes?ids=${ids}&include=notes`);
    await service.detailsIdle();
    expect(firstPages()).toEqual(unread.slice(3).map((id) => perfumeUrl(catalog.getById(id)!.path!)));
    asked = [];
    await get(`/api/perfumes?ids=${ids}&include=notes`);
    await service.detailsIdle();
    expect(firstPages()).toEqual([]);
  });

  it('reads ahead at most three perfumes at a time, however many calls overlap', async () => {
    let open!: () => void;
    const gate = new Promise<void>((resolve) => { open = resolve; });
    transport.get = async (url: string) => {
      asked.push(url);
      if (url.includes('/Perfumes/')) await gate;
      return { status: 404, body: '', redirect: '' };
    };
    const unread = Array.from({ length: 9 }, () => perfume());
    // Three calls while the first readings are still under way
    for (let i = 0; i < 9; i += 3) await get(`/api/perfumes?ids=${unread.slice(i, i + 3).join(',')}&include=notes`);
    open();
    await service.detailsIdle();
    expect(firstPages()).toEqual(unread.slice(0, 3).map((id) => perfumeUrl(catalog.getById(id)!.path!)));
  });

  it('reads a perfume the budget held back at the next call, not a quarter of an hour later', async () => {
    const id = perfume();
    // The first source's background share of the minute is used up
    const used = mem.prepare('INSERT INTO upstream_requests (source, at) VALUES (?, ?)');
    for (let i = 0; i < 6; i++) used.run('first', Math.floor(Date.now() / 1000) - 5);
    expect(await get(`/api/perfumes?ids=${id}&include=notes`)).toMatchObject({ body: { incomplete: true } });
    await service.detailsIdle();
    expect(firstPages()).toEqual([]);
    mem.prepare('DELETE FROM upstream_requests').run();
    await get(`/api/perfumes?ids=${id}&include=notes`);
    await service.detailsIdle();
    expect(firstPages()).toEqual([perfumeUrl(catalog.getById(id)!.path!)]);
  });

  it('reads only the source a perfume\'s notes wait for: not the second source\'s stored details again', async () => {
    const id = perfume();
    mem.prepare("INSERT INTO second_link (id, sid, path, photo, checked_at) VALUES (?, 5003, '/perfume/Batch/Three-5003.html', 0, datetime('now'))").run(id);
    // The second source's details are stored, old enough to be refreshed by a full answer
    mem.prepare("INSERT INTO second_detail (id, data, fetched_at) VALUES (?, ?, datetime('now', '-40 days'))")
      .run(id, JSON.stringify({ accords: [], perfumers: [], notes: { top: ['Lime'], heart: [], base: [] } }));
    await get(`/api/perfumes?ids=${id}&include=notes`);
    await service.detailsIdle();
    // A request to the second source would come within a few turns of the event loop: give it many
    let passes = 0;
    while (passes < 50 && !asked.some((url) => url.includes('/perfume/Batch/'))) { passes++; await new Promise((resolve) => setImmediate(resolve)); }
    expect(passes).toBe(50);
    expect(asked).toEqual([perfumeUrl(catalog.getById(id)!.path!)]);
  });

  /** A second-source page the details are read from */
  const secondPage = '<h1>Fig <span>for women and men</span></h1><span itemprop="ratingValue">4.1</span><span itemprop="ratingCount" content="900">900</span>'
    + '<pyramid-level-new notes="top"><span class="pyramid-note-label">Fig</span></pyramid-level-new>';
  /** Known from a search only, not at the first source, linked to its second-source page */
  const secondOnly = (sid: number) => {
    const id = catalog.insertFromSearch({ name: `Second ${sid}`, brand: 'Batch', year: 2024, gender: null });
    catalog.markMissingAtFirst(id);
    secondSource.setLink(id, sid, `/perfume/Batch/Second-${sid}.html`);
    return id;
  };
  const spent = (source: string, n: number) => {
    const used = mem.prepare('INSERT INTO upstream_requests (source, at) VALUES (?, ?)');
    for (let i = 0; i < n; i++) used.run(source, Math.floor(Date.now() / 1000) - 5);
  };

  it('gives no place to perfumes waiting for a source that cannot be asked now', async () => {
    transport.get = async (url: string) => { asked.push(url); return url.includes('/perfume/Batch/') ? { status: 200, body: secondPage, redirect: '' } : { status: 404, body: '', redirect: '' }; };
    // The first source's background share is used up; the second source can be asked
    spent('first', 6);
    const waitingOnFirst = [perfume(), perfume(), perfume()];
    const readable = secondOnly(5004);
    await get(`/api/perfumes?ids=${[...waitingOnFirst, readable].join(',')}&include=notes`);
    await service.detailsIdle();
    expect(asked).toEqual([expect.stringMatching(/\/perfume\/Batch\/Second-5004\.html$/)]);
    // ...and the next call has its notes
    const next = await get(`/api/perfumes?ids=${readable}&include=notes`);
    expect(next.body.data[0]).toMatchObject({ notes: { top: ['Fig'] } });
    expect(next.body.incomplete).toBeUndefined();
  });

  it('starts no reading ahead that a person\'s request for the same perfume would join and fail with', async () => {
    transport.get = async (url: string) => { asked.push(url); return url.includes('/perfume/Batch/') ? { status: 200, body: secondPage, redirect: '' } : { status: 404, body: '', redirect: '' }; };
    // The second source's background share is used up; what is kept for people waiting is not
    spent('second', 4);
    const id = secondOnly(5005);
    service.batch([id], base, true);
    const opened = await service.detail(id, base);
    expect(opened.notes).toEqual({ top: ['Fig'], heart: [], base: [] });
  });

  it('lets a person who joins a reading ahead the background share then stops read it for themselves', async () => {
    transport.get = async (url: string) => { asked.push(url); return url.includes('/perfume/Batch/') ? { status: 200, body: secondPage, redirect: '' } : { status: 404, body: '', redirect: '' }; };
    // One request of the second source's background share is left: two perfumes are read ahead, the first takes it
    spent('second', 3);
    const [a, b] = [secondOnly(5008), secondOnly(5009)];
    service.batch([a, b], base, true);
    // Someone opens the second meanwhile: its reading ahead is stopped by the share, and they read it themselves
    const opened = await service.detail(b, base);
    expect(opened.notes).toEqual({ top: ['Fig'], heart: [], base: [] });
    await service.detailsIdle();
    expect(asked.filter((url) => /Second-500[89]\.html$/.test(url))).toHaveLength(2);
  });

  it('settles a perfume the first source has no page for once the second source has been asked', async () => {
    // Known from a search only, not at the first source: no notes at all, and none to wait for
    const none = catalog.insertFromSearch({ name: 'Nowhere', brand: 'Batch', year: 2024, gender: null });
    catalog.markMissingAtFirst(none);
    mem.prepare("INSERT INTO second_link (id, sid, path, checked_at) VALUES (?, NULL, NULL, datetime('now'))").run(none);
    // ...or with the second source's notes as the whole answer
    const onlySecond = catalog.insertFromSearch({ name: 'Second Only', brand: 'Batch', year: 2024, gender: null });
    catalog.markMissingAtFirst(onlySecond);
    secondSource.setLink(onlySecond, 5002, '/perfume/Batch/Second-Only-5002.html');
    mem.prepare("INSERT INTO second_detail (id, data, fetched_at) VALUES (?, ?, datetime('now'))")
      .run(onlySecond, JSON.stringify({ accords: [], perfumers: [], flatNotes: ['Fig', 'Cedar'] }));
    const res = await get(`/api/perfumes?ids=${none},${onlySecond}&include=notes`);
    expect(res.body.incomplete).toBeUndefined();
    expect(res.body.data[0]).not.toHaveProperty('notes');
    expect(res.body.data[0]).not.toHaveProperty('notesPending');
    expect(res.body.data[1].notes).toEqual({ top: [], heart: [], base: [], other: ['Fig', 'Cedar'] });
  });

  it('refuses what it cannot include, naming the field', async () => {
    const res = await get(`/api/perfumes?ids=1&include=notes,prices`);
    expect(res.status).toBe(400);
    expect(JSON.stringify(res.body)).toContain('include');
  });
});
