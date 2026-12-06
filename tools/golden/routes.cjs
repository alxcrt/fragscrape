#!/usr/bin/env node
/**
 * What the TypeScript's routes (API 2.12) answer: tests/golden/routes/answers.json.
 * Run: mise exec node@22 -- node tools/golden/routes.cjs
 *
 * The router of src/api/routes/simple.ts is asked over HTTP, as its Jest tests ask it,
 * over a small catalogue written here: an in-memory database, no source that answers
 * (every page is a 404), no image worker, and a clock that stands still, so nothing in
 * the file depends on when it is run. The Rust test (src/api/routes_golden_test.rs) writes
 * the same catalogue, asks the same requests in the same order, and must be given the same
 * answers, apart from what API 3.0 adds.
 *
 * Each case is `{ request: { method, path, body? }, needs, status, body }`. `needs` names
 * the service function the answer comes from, or is null for a request the route refuses
 * by itself: those the Rust routes answer before the service is whole. A case that is
 * `{ step: { sql } }` is a statement run on the database between two requests.
 */
const corpus = require('./text-corpus.cjs');

Object.assign(process.env, { NODE_ENV: 'test', LOG_LEVEL: 'error' });

// The clock stands still, at the moment the Rust test sets its own to
const NOW = 1796500000000;
const RealDate = Date;
global.Date = class extends RealDate {
  constructor(...args) {
    if (args.length === 0) super(NOW);
    else super(...args);
  }
  static now() {
    return NOW;
  }
};

const Database = corpus.pack('better-sqlite3');
const express = corpus.pack('express');
const mem = new Database(':memory:');
/** First-source details stored for a perfume page, by its address */
const stored = new Map();
const database = corpus.load('database/database.js').default;
database.getDb = () => mem;
database.getPerfumeByUrlAnyAge = url => (stored.has(url) ? { ageSeconds: 0, perfume: stored.get(url) } : null);
database.savePerfume = () => undefined;
const worker = corpus.load('catalog/imageWorkerClient.js');
worker.matteInWorker = async () => null;
worker.sealInWorker = async () => null;

const catalog = corpus.load('catalog/catalog.js');
const priceBook = corpus.load('catalog/prices.js');
const service = corpus.load('catalog/service.js');
const { perfumeUrl } = corpus.load('catalog/source.js');
const { transport } = corpus.load('catalog/upstream.js');
const { errorHandler, notFoundHandler } = corpus.load('api/middleware/errorHandler.js');
const router = corpus.load('api/routes/simple.js').default;

catalog.initCatalog();
transport.noGap = true;
transport.get = async () => ({ status: 404, body: '', redirect: '' });

// ----- the catalogue (the Rust test writes the same, in the same order) -----
const listed = (path, name, brand, more) => catalog.upsertItem({ path, name, brand, mediaKey: null, image: null, variant: null, year: null, gender: null, rating: null, votes: null, ...more });
const aventus = listed('Creed/Aventus', 'Aventus', 'Creed', { year: 2010, gender: 'male', rating: 8.4, votes: 9000 });
const sauvage = listed('Dior/Sauvage-Eau-de-Parfum', 'Sauvage', 'Dior', { variant: 'Eau de Parfum', year: 2018, rating: 8, votes: 500 });
const homme = listed('Dior/Homme-Intense-2011', 'Homme Intense (2011)', 'Dior', {});
const fahrenheit = listed('Dior/Fahrenheit', 'Fahrenheit', 'Dior', { year: 1988 });
stored.set(perfumeUrl('Creed/Aventus'), {
  name: 'Aventus', brand: 'Creed', url: perfumeUrl('Creed/Aventus'), notes: { top: ['Pineapple', 'Bergamot'], heart: ['Birch'], base: ['Musk', 'Oakmoss'] },
});
catalog.setSimilar(aventus, []);
const offers = (...sized) => sized.map(([ml, price], i) => ({ shop: `shop${i}.com`, ml, price, currency: 'USD', link: null }));
priceBook.store(aventus, offers([100, 140], [100, 120], [50, 90]), 'us');
priceBook.store(sauvage, offers([60, 95]), 'us');
if (aventus !== 1 || sauvage !== 2 || homme !== 3 || fahrenheit !== 4) throw new Error('the catalogue is not numbered as the requests expect');

const GET = (path, needs = null) => ({ method: 'GET', path, needs });
const POST = (path, body, needs = null) => ({ method: 'POST', path, body, needs });
const SQL = sql => ({ sql });
const requests = [
  // ----- refused by the route itself -----
  GET('/api/autocomplete'),
  GET('/api/autocomplete?q=%20'),
  GET('/api/autocomplete?q=cre&limit=51'),
  GET('/api/match'),
  GET('/api/match?text=aventus&limit=0'),
  POST('/api/match', {}),
  POST('/api/match', { text: 'Creed Aventus', limit: 1.5 }),
  POST('/api/match', { texts: Array(21).fill('Creed Aventus') }),
  POST('/api/match', { texts: [] }),
  GET('/api/perfumes'),
  GET('/api/perfumes?ids=1,,2'),
  GET('/api/perfumes?ids=1&include=notes,prices'),
  GET(`/api/perfumes?ids=${Array.from({ length: 51 }, (_, i) => i + 1).join(',')}`),
  GET('/api/perfumes/0'),
  GET('/api/perfumes/abc'),
  GET('/api/perfumes/1/prices?ml=abc'),
  GET('/api/perfumes/1/prices?ml=5000'),
  GET('/api/perfumes/1/prices?currency=EURO'),
  GET('/api/perfumes/1/prices?market=asia'),
  GET('/api/perfumes/0/prices'),
  GET('/api/perfumes/0/prices?ml=0'),
  POST('/api/prices', {}),
  POST('/api/prices', { items: [] }),
  POST('/api/prices', { items: [{ id: 'x' }] }),
  POST('/api/prices', { items: [{ id: 1, ml: 0 }] }),
  POST('/api/prices', { items: [{ id: 1 }], currency: 'euros' }),
  POST('/api/prices', { items: [{ id: 1 }], market: 'moon' }),
  GET('/api/brands/Dior?page=501'),
  GET('/api/rankings'),
  GET('/api/rankings?category=mens&limit=101'),
  GET('/api/rankings?category=mens&production=soon'),
  GET('/api/nothing?x=1'),
  // (A path that has a route for another method only is not asked: the TypeScript answers
  // 404, the Rust kit 405 with `Allow`, as src/http/mod.rs says.)
  // ----- answered by the service -----
  GET('/api/perfumes?ids=2,1,99999999,3', 'batch'),
  GET('/api/perfumes?ids=3,3,1', 'batch'),
  GET('/api/perfumes?ids=1,2&include=notes', 'batch'),
  GET('/api/perfumes?ids=99999999999999999999', 'batch'),
  GET('/api/perfumes/1', 'detail'),
  GET('/api/perfumes/99999999', 'detail'),
  GET('/api/perfumes/1/prices', 'prices'),
  GET('/api/perfumes/1/prices?ml=50', 'prices'),
  GET('/api/perfumes/1/prices?ml=7.5&market=US', 'prices'),
  GET('/api/perfumes/2/prices', 'prices'),
  GET('/api/perfumes/3/prices', 'prices'),
  GET('/api/perfumes/99999999/prices', 'prices'),
  POST('/api/prices', { items: [{ id: 2 }, { id: 99999999 }, { id: 1, ml: 50 }, { id: 99999998 }] }, 'shelf'),
  POST('/api/prices', { items: [{ id: 1 }, { id: 3 }] }, 'shelf'),
  POST('/api/prices', { items: [{ id: 1 }, { id: 1, ml: 50 }], market: 'us' }, 'shelf'),
  GET(`/api/match?text=${encodeURIComponent('CREED AVENTUS eau de parfum 100ml vaporisateur')}`, 'match'),
  GET(`/api/match?text=${encodeURIComponent('zzqqxxyy 50 ml')}`, 'match'),
  POST('/api/match', { text: 'Dior Sauvage EDP 60 ml', limit: 2 }, 'match'),
  POST('/api/match', { texts: ['Creed Aventus 100 ml', 'Dior Sauvage', 'Dior Homme Intense', 'zzqqxxyy'] }, 'match'),
  // ----- while the first source cannot be asked: its share of the minute is used up -----
  SQL(`INSERT INTO upstream_requests (source, at) VALUES ${Array(12).fill(`('first', ${NOW / 1000})`).join(', ')}`),
  GET('/api/perfumes/4/prices', 'prices'),
  POST('/api/prices', { items: [{ id: 1 }, { id: 4 }, { id: 99999999 }] }, 'shelf'),
  GET('/api/perfumes?ids=4,1&include=notes', 'batch'),
];

(async () => {
  const server = express().use(express.json()).use('/api', router).use(notFoundHandler).use(errorHandler).listen(0, '127.0.0.1');
  await new Promise(resolve => server.once('listening', resolve));
  // The Rust test's client names the same host: image links in the answers begin with it
  const base = `http://127.0.0.1:${server.address().port}`;
  const cases = [];
  for (const { sql, method, path, body, needs } of requests) {
    if (sql) {
      mem.exec(sql);
      cases.push({ step: { sql } });
      continue;
    }
    const res = await fetch(`${base}${path}`, method === 'POST' ? { method, headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(body) } : {});
    const text = (await res.text()).split(base).join('http://127.0.0.1:3000');
    cases.push({ request: body === undefined ? { method, path } : { method, path, body }, needs, status: res.status, body: JSON.parse(text) });
    // What an answer left to the background ends before the next request is made
    await service.detailsIdle();
    await service.offersIdle();
  }
  await new Promise(resolve => server.close(resolve));
  corpus.write('routes', 'answers', cases);
  process.exit(0);
})().catch(err => {
  console.error(err);
  process.exit(1);
});
