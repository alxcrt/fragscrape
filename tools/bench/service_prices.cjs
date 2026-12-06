#!/usr/bin/env node
/**
 * Timings of what a perfume costs as the TypeScript's service answers it, on the store
 * benches/service_prices.rs times the Rust on.
 * Run: mise exec node@22 -- node tools/bench/service_prices.cjs
 * Prints one line per case: name<TAB>ns per call.
 *
 * tools/bench/prices.cjs times the price book alone. Here the whole answer is timed, as a
 * route asks for it, with everything it needs in the store and nothing to read.
 *
 * The store is the same in both files, made by the same sums: 100 perfumes, a server in the
 * US with a way to the EU's shops, 40 offers of each perfume in each market read just now,
 * except that the EU's shops list none of perfumes 51 to 100. A call is a shelf of 50
 * perfumes answered from the market asked first, a shelf of 50 answered from the other
 * market (the first lists none), and one perfume's prices for a size no shop lists.
 *
 * Nothing here reaches the network or reads a settings file: the settings, the log, the
 * transport and the database (in memory) are stand-ins.
 */
const path = require('node:path');

const ORACLE = require('../e2e/lib/common.cjs').oraclePath();
const load = name => require(path.join(ORACLE, 'dist', name));
function stand(file, exports) {
  const id = require.resolve(path.join(ORACLE, 'dist', file));
  require.cache[id] = { id, filename: id, loaded: true, exports, children: [], paths: [] };
}
stand('utils/logger.js', { __esModule: true, default: { warn() {}, error() {}, info() {}, debug() {} } });
// A server in the US with a way to the EU's shops. The settings are an object here: the module that reads them from the
// environment (and a settings file) is never loaded
stand('config/config.js', {
  __esModule: true,
  default: {
    scraper: { baseUrl: 'https://www.parfumo.com' },
    offers: { homeMarket: 'us', proxies: { eu: 'http://127.0.0.1:9' } },
    priceSearch: { key: undefined, model: 'perplexity/sonar' },
    api: { nodeEnv: 'test', apiKeys: [], publicUrl: '' },
    database: { path: ':memory:' },
    logging: { level: 'error', fileMaxFiles: 1, fileMaxSizeMB: 1 },
  },
});
stand('catalog/imageWorkerClient.js', { __esModule: true, matteInWorker: async () => null, sealInWorker: async () => null, stopImageWorker: () => undefined });
const mem = new (require(path.join(ORACLE, 'node_modules', 'better-sqlite3')))(':memory:');
load('database/database.js').default.db = mem;
const catalog = load('catalog/catalog.js');
catalog.initCatalog();
// Nothing is asked of either market (a request would be an error)
load('catalog/upstream.js').transport.get = async (url) => { throw new Error(`the timing asked for ${url}`); };
const prices = load('catalog/prices.js');
const service = load('catalog/service.js');

// --- the store (the same in benches/service_prices.rs) ---
const PERFUMES = 100, SHELF = 50, OFFERS = 40;
const SHOPS = {
  eu: ['notino.de', 'flaconi.de', 'douglas.de', 'parfumdreams.de', 'easycosmetic.de', 'brasty.de', 'beautycos.de', 'essenza-nobile.de'],
  us: ['jomashop.com', 'fragrancenet.com', 'fragrancex.com', 'sephora.com', 'macys.com', 'maxaroma.com', 'breuninger.com', 'ulta.com'],
};
const SIZES = [2, 8, 10, 30, 50, 60, 75, 100, 125, 150, 200];
/** What each size costs about, in cents */
const ABOUT = [900, 2400, 2800, 6500, 9000, 10000, 11500, 13500, 15500, 17500, 21000];
/** A perfume's offers in a market: 40 of them, over every size, at prices about what the size costs (a tenth more in dollars) */
function offersOf(id, market) {
  const offers = [];
  for (let k = 0; k < OFFERS; k++) {
    const at = (id + k * 3) % SIZES.length;
    const cents = Math.floor(Math.floor((ABOUT[at] * (900 + (id * 31 + k * 17) % 201)) / 1000) * (market === 'us' ? 11 : 10) / 10);
    const shop = SHOPS[market][(id * 7 + k) % 8];
    offers.push({ shop, ml: SIZES[at], price: cents / 100, currency: market === 'us' ? 'USD' : 'EUR', link: `https://www.${shop}/p${id}-${k}.html` });
  }
  return offers;
}
for (let id = 1; id <= PERFUMES; id++) {
  const listed = { path: `House_${id % 10}/Perfume_${id}`, mediaKey: null, image: null, name: `Perfume ${id}`, brand: `House ${id % 10}`, variant: null, year: 2015, gender: 'male', rating: 8, votes: 100 };
  if (catalog.upsertItem(listed) !== id) throw new Error('the perfumes are not numbered as they are listed');
  prices.store(id, id <= SHELF ? offersOf(id, 'eu') : [], 'eu');
  prices.store(id, offersOf(id, 'us'), 'us');
}
mem.prepare("INSERT INTO exchange_rates (base, day, rates, fetched_at) VALUES ('EUR', '2026-12-01', ?, ?)")
  .run('{"EUR":1,"USD":1.16,"RON":5.09,"GBP":0.875}', Math.floor(Date.now() / 1000));

/** What an answer says, as one number */
const told = answered => Math.round((answered.estimate?.price ?? 0) * 100) + answered.sizes.length + answered.offers.length;
/** A shelf of 50 perfumes, from `first` on */
const shelfFrom = first => Array.from({ length: SHELF }, (_, i) => ({ id: first + i }));
/** The shelf's prices in euros, the EU's shops asked first, as one number; a perfume still to be read would show in it */
async function answerShelf(items) {
  let sum = 0;
  for (const item of (await service.shelf(items, 'EUR', 'eu')).prices) sum += told(item) + (item.pending ? 1e9 : 0);
  return sum;
}
/** One perfume's price in lei for a size no shop lists, as one number */
async function answerOne(id) {
  const answered = await service.prices(id, { ml: 45, currency: 'RON' });
  return told(answered.prices) + (answered.complete ? 0 : 1e9);
}

let sink = 0;
/** Time `call(i)` for about `seconds`, after a warm-up of a fifth of that: ns per call. */
async function time(name, call, seconds = 4) {
  const run = async (ns) => {
    let calls = 0;
    const start = process.hrtime.bigint();
    let now = start;
    while (now - start < ns) {
      for (let k = 0; k < 16; k++) sink += await call(calls++);
      now = process.hrtime.bigint();
    }
    return Number(now - start) / calls;
  };
  await run(BigInt(Math.round(seconds * 2e8)));
  console.log(`${name}\t${Math.round(await run(BigInt(Math.round(seconds * 1e9))))}`);
}

async function main() {
  const [near, far] = [shelfFrom(1), shelfFrom(SHELF + 1)];
  // --- both files time the same work: what the calls answer on this store, as one number ---
  const ANSWERS = 3507055;
  let answers = await answerShelf(near) + await answerShelf(far);
  for (let id = 1; id <= SHELF; id++) answers += await answerOne(id);
  if (answers !== ANSWERS) throw new Error(`The answers are not the ones benches/service_prices.rs has: their sum is ${answers}, not ${ANSWERS}`);

  await time('shelf_50', () => answerShelf(near));
  await time('shelf_50_other_market', () => answerShelf(far));
  await time('prices_one', i => answerOne(1 + (i + 1) % SHELF));
  if (!Number.isFinite(sink)) throw new Error('The calls answered nothing');
}

main().then(() => process.exit(0), (err) => { console.error(err); process.exit(1); });
