import Database from 'better-sqlite3';
import http from 'http';
import type { AddressInfo } from 'net';
import express from 'express';

const mem = new Database(':memory:');
jest.mock('../../src/database/database', () => ({ __esModule: true, default: { getDb: () => mem } }));
jest.mock('../../src/catalog/imageWorkerClient', () => ({ matteInWorker: async () => null, sealInWorker: async () => null, stopImageWorker: () => undefined }));

import * as catalog from '../../src/catalog/catalog';
import router from '../../src/api/routes/simple';

let server: http.Server;
let base: string;

beforeAll(async () => {
  catalog.initCatalog();
  server = express().use('/api', router).listen(0);
  await new Promise((resolve) => server.once('listening', resolve));
  base = `http://127.0.0.1:${(server.address() as AddressInfo).port}`;
});
afterAll(() => new Promise((resolve) => server.close(resolve)));

describe('GET /api/stats', () => {
  it('answers before any count has been read, with what the catalog holds', async () => {
    catalog.upsertItem({ path: 'Creed/aventus', name: 'Aventus', brand: 'Creed', mediaKey: null, image: null, variant: null, year: 2010, gender: null, rating: null, votes: null });
    const res = await fetch(`${base}/api/stats`);
    expect(res.status).toBe(200);
    expect(res.headers.get('cache-control')).toBe('private, max-age=3600');
    expect(await res.json()).toMatchObject({ success: true, data: { world: null, catalog: { perfumes: 1, brands: 1, images: 0 } } });
  });

  it('answers from the stored counts, with no request to a source', async () => {
    const first = { perfumes: 240056, brands: 15071, years: { 2025: 13239, 2024: 11187 } };
    mem.prepare('INSERT INTO source_counts (source, data, fetched_at) VALUES (?, ?, ?)').run('first', JSON.stringify(first), Date.UTC(2026, 10, 29) / 1000);
    const { data } = await (await fetch(`${base}/api/stats`)).json() as { data: { world: Record<string, unknown> } };
    expect(data.world).toMatchObject({ asOf: '2026-11-29', perfumes: 240056, brands: 15071, gender: null, notes: [] });
    expect(mem.prepare('SELECT COUNT(*) AS n FROM upstream_requests').get()).toEqual({ n: 0 });
  });
});
