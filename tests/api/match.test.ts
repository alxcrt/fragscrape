import Database from 'better-sqlite3';
import http from 'http';
import type { AddressInfo } from 'net';
import express from 'express';

const mem = new Database(':memory:');
jest.mock('../../src/database/database', () => ({
  __esModule: true,
  // Details count as stored and fresh: a match starts no background refresh in these tests
  default: { getDb: () => mem, getPerfumeByUrlAnyAge: () => ({ ageSeconds: 0, perfume: {} }), savePerfume: () => undefined },
}));
jest.mock('../../src/catalog/imageWorkerClient', () => ({ matteInWorker: async () => null, sealInWorker: async () => null, stopImageWorker: () => undefined }));

import * as catalog from '../../src/catalog/catalog';
import { transport } from '../../src/catalog/upstream';
import { errorHandler } from '../../src/api/middleware/errorHandler';
import router from '../../src/api/routes/simple';
import type { ApiResponse } from '../../src/types';

let server: http.Server;
let base: string;
const realGet = transport.get;

/** What these tests read of an answer; `text` comes with each answer of a shelf */
interface Answer { text?: string; match: { name: string; brand: string } | null; ml: number | null }

const get = async (text: string) => (await (await fetch(`${base}/api/match?text=${encodeURIComponent(text)}`)).json() as ApiResponse<Answer>).data!;
const post = async <T = Answer>(body: unknown) => (await (await fetch(`${base}/api/match`, {
  method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(body),
})).json() as ApiResponse<T>).data!;

beforeAll(async () => {
  catalog.initCatalog();
  catalog.upsertItem({ path: 'Creed/Aventus', name: 'Aventus', brand: 'Creed', mediaKey: null, image: null, variant: null, year: 2010, gender: null, rating: 8.4, votes: 9000 });
  server = express().use(express.json()).use('/api', router).use(errorHandler).listen(0);
  await new Promise((resolve) => server.once('listening', resolve));
  base = `http://127.0.0.1:${(server.address() as AddressInfo).port}`;
  transport.noGap = true;
  // No source answers in these tests: the catalog is all there is
  transport.get = async () => ({ status: 404, body: '', redirect: '' });
});
afterAll(async () => {
  transport.get = realGet;
  transport.noGap = false;
  await new Promise((resolve) => server.close(resolve));
});

describe('the bottle size in a matched text', () => {
  it('comes back in millilitres beside the match, so that its price can be asked for', async () => {
    const answer = await get('CREED AVENTUS eau de parfum 100ml vaporisateur');
    expect(answer.match).toMatchObject({ name: 'Aventus', brand: 'Creed' });
    expect(answer.ml).toBe(100);
    expect((await post({ text: 'Creed Aventus 1.7 FL.OZ.' })).ml).toBe(50);
  });

  it('is null when the text names none, and does not depend on a perfume being found', async () => {
    const plain = await get('Creed Aventus');
    expect(plain.match).toMatchObject({ name: 'Aventus' });
    expect(plain.ml).toBeNull();
    const unknown = await get('zzqqxxyy 50 ml');
    expect(unknown.match).toBeNull();
    expect(unknown.ml).toBe(50);
  });

  it('is not asked of a request that is refused, which says what is wrong with it', async () => {
    const refused = async (body: unknown) => await (await fetch(`${base}/api/match`, {
      method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(body),
    })).json() as ApiResponse<null>;
    // One text or several: the fault named is that of the form sent, not "the other form's field is missing"
    expect(await refused({ text: 'Creed Aventus', limit: 1.5 })).toMatchObject({ success: false, code: 'invalid_request', error: expect.stringMatching(/^limit: /) });
    expect(await refused({ texts: Array(21).fill('Creed Aventus') })).toMatchObject({ success: false, code: 'invalid_request', error: expect.stringMatching(/^texts: /) });
    expect(await refused({})).toMatchObject({ success: false, code: 'invalid_request' });
  });

  it('is read for each text of a shelf', async () => {
    const shelf = await post<Answer[]>({ texts: ['Creed Aventus 100 ml', 'Creed Aventus', 'Creed Aventus set 100 ml + 10 ml'] });
    expect(shelf.map((r) => [r.text, r.match?.name, r.ml])).toEqual([
      ['Creed Aventus 100 ml', 'Aventus', 100],
      ['Creed Aventus', 'Aventus', null],
      ['Creed Aventus set 100 ml + 10 ml', 'Aventus', null],
    ]);
  });
});
