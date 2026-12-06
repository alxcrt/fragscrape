#!/usr/bin/env node
/**
 * Golden data of what a perfume costs as the service answers it (src/catalog/service/
 * price_answers.rs and offers.rs): tests/golden/service_prices/*.json.
 * Run: mise exec node@22 -- node tools/golden/service_prices.cjs
 *
 * `prices` and `shelf` combine the clock, the store, two queues and requests on two ways:
 * what they answer depends on what was asked before, and when. So they are replayed as
 * scenarios, each in a world of its own (a store in memory, the service's modules loaded
 * anew, settings that say where the server is and which ways it has): perfumes are asked
 * for one at a time and as shelves, by callers who wait and callers who do not, in every
 * currency and market; time passes by seconds and by weeks; pages change, fail, are refused
 * or are another perfume's; ways run out of budget; the bank is down. Each step's answer is
 * kept, with the requests it took, the requests left under way, what waits in the queues
 * and what was warned of; and at the end the rows left in the tables. The Rust replays the
 * same steps on its own clock and store (src/catalog/service/price_scenarios_test.rs).
 *
 * Requests are held when they are made and answered one at a time, the one with the
 * smallest address first, each once everything that could run has run: the order in which
 * two tasks get their turn then decides nothing, and both sides see the same.
 *
 * The web search for prices is set up in some worlds and rests in all of them: what a
 * search found is stored by the steps themselves. No search is ever made (in the Rust it
 * is not ported yet; here the gateway is a stand-in that says so if it is ever asked).
 *
 * One thing is left out on purpose: a perfume the first source is known not to have is on a
 * shelf once. Its reading ends without a request; JavaScript stores it between two perfumes
 * of the shelf (each is an `await`), the Rust after the shelf, so a repeat of it would be
 * answered as final here and as still to be read there. price_answers_test.rs pins what the
 * Rust does with it.
 *
 * A scenario is a few lines of text inside the JSON (the world with its steps as one, then
 * one for what each step answered and one for what was left), and the pages are in a file
 * of their own, named in the steps. Nothing here reaches the network or reads a settings
 * file: the transport, the clock, the timers, the log, the settings and the database (in
 * memory) are stand-ins.
 */
const corpus = require('./text-corpus.cjs');
const { ORACLE } = corpus;

const BASE = 'https://www.parfumo.com';
const OFFERS_QUERY = '/prices?provider=&order=prog_name&reset=1';
const PROXIES = { eu: 'http://100.64.0.9:8888', us: 'http://us-proxy.example:3128' };
const MARKETS = ['eu', 'us'];
const SIGN = { eu: '€', us: '$' };
const START = Date.UTC(2026, 11, 2, 10, 0, 0, 417);
const MINUTE = 60, HOUR = 3600, DAY = 24 * HOUR;

// ---------- the clock and the timers: they move only when a step says so ----------

let nowMs = START;
Date.now = () => nowMs;
const turn = setImmediate;
let timers = [];
let made = 0;
function timer(run, ms, every) {
  const wait = Math.max(0, Number(ms) || 0);
  const held = { made: made += 1, due: nowMs + wait, run, every: every ? Math.max(1, wait) : null, unref: () => held, ref: () => held, hasRef: () => false, refresh() { held.due = nowMs + wait; return held; } };
  timers.push(held);
  return held;
}
global.setTimeout = (run, ms, ...args) => timer(() => run(...args), ms, false);
global.setInterval = (run, ms, ...args) => timer(() => run(...args), ms, true);
global.clearTimeout = global.clearInterval = (held) => { const at = timers.indexOf(held); if (at >= 0) timers.splice(at, 1); };

/** Everything that can run without the clock moving has run */
async function quiet() {
  for (let i = 0; i < 4; i++) await new Promise((r) => turn(r));
}

/** Move the clock on, firing every timer that falls due on the way, each at its own time and in order */
async function advance(ms) {
  const end = nowMs + ms;
  for (;;) {
    await quiet();
    const [next] = timers.filter((held) => held.due <= end).sort((a, b) => a.due - b.due || a.made - b.made);
    if (!next) break;
    nowMs = Math.max(nowMs, next.due);
    if (next.every === null) timers.splice(timers.indexOf(next), 1); else next.due += next.every;
    next.run();
  }
  nowMs = end;
  await quiet();
}

// ---------- the pages ----------

/** The perfumes a world's catalog is drawn from. Without `path`: found by the second source's search, its page not known yet. */
const CAST = [
  { name: 'Sauvage', brand: 'Dior', variant: null, path: 'Dior/Sauvage' },
  { name: 'Fahrenheit', brand: 'Dior', variant: 'Eau de Toilette', path: 'Dior/Fahrenheit' },
  { name: 'Eau Sauvage', brand: 'Dior', variant: 'Parfum', path: 'Dior/Eau_Sauvage_Parfum' },
  { name: 'Homme Intense', brand: 'Dior', variant: null, path: 'Dior/Dior_Homme_Intense' },
  // The first source's search lists it: its page is found when its offers are first read
  { name: 'Bois Perdu', brand: 'Maison Inconnue', variant: null, path: null, found: 'Maison_Inconnue/Bois_Perdu' },
  // ...and this one it never lists
  { name: 'Nuit Cachee', brand: 'Atelier Ombre', variant: null, path: null, found: 'Atelier_Ombre/Nuit_Cachee' },
];
const slug = (text) => text.toLowerCase().replace(/[^a-z0-9]+/g, '-').replace(/^-|-$/g, '');
const product = (cast) => slug(`${cast.brand} ${cast.name} ${cast.variant ?? 'Eau de Toilette'}`);

const offer = (shop, price, size, name, sign) => `<div class="col">
  <a href="https://www.awin1.com/cread.php?awinmid=1&url=${encodeURIComponent(`https://www.${shop}/${name}.html`)}" class="card" target="_blank">
  <img src="https://img.parfumo.de/programs/20.png" class="prog_img" alt="${shop}">
  <div class="price pblue bold"><span class="price-split"><span class="price-int">${price.split('.')[0]}</span><span class="price-sup">${price.split('.')[1]}<span class="price-cur">${sign}</span></span></span> <span class="label_a small ml-0-5">${size}</span></div>
  </a></div>`;
const offersPage = (cast, offers, after = '') => `<html><head><title>${cast.name} by ${cast.brand} Preise</title></head><body><div class="prices-header-actions"></div>
  ${offers.length ? `<div class="prices-grid mt-0-5 mb-4">${offers.join('')}</div>` : 'No offers found'}${after}</body></html>`;
const cents = (amount) => amount.toFixed(2);

/** A market's offers pages of a perfume, by kind */
function pagesOf(cast, i, market) {
  const p = product(cast);
  const sign = SIGN[market];
  const shops = market === 'eu'
    ? (more) => [offer('douglas.de', cents(90 + 7 * i + more), '100 ml', p, sign), offer('flaconi.de', cents(99.99 + 7 * i + more), '100 ml', p, sign), offer('douglas.de', cents(62.99 + 5 * i + more), '60 ml', p, sign)]
    : (more) => [offer('sephora.com', cents(130 + 9 * i + more), '100 ml', p, sign), offer('jomashop.com', cents(118.5 + 9 * i + more), '3.4 oz', p, sign), offer('macys.com', cents(72 + 4 * i + more), '1 oz', p, sign)];
  const [one, sample] = market === 'eu' ? ['notino.de', 'parfumdreams.de'] : ['fragrancenet.com', 'scentsplit.com'];
  return {
    shops: offersPage(cast, shops(0)),
    dearer: offersPage(cast, shops(6.5)),
    one: offersPage(cast, [offer(one, cents(58.49 + 3 * i), '50 ml', p, sign)]),
    samples: offersPage(cast, [offer(sample, cents(4.9 + i), '2 ml', p, sign)]),
    none: offersPage(cast, []),
    // Another edition and a tester among its own
    mixed: offersPage(cast, [...shops(1).slice(0, 2), offer(one, cents(79.99 + i), '100 ml', `${p}-elixir`, sign), offer(sample, cents(55 + i), '100 ml', `${p}-tester`, sign)]),
    other: offersPage(cast, [offer(one, cents(79.99 + i), '100 ml', `${p}-elixir`, sign), offer(sample, cents(55 + i), '100 ml', `${p}-tester`, sign)]),
    // Its offers under another perfume's photo
    foreign: offersPage(cast, shops(0), '<img class="p-main-img" src="https://media.parfumo.com/perfumes/ab/abcdef-bleu-de-chanel_1200.jpg">'),
  };
}

/** A result card of the first source's search */
const card = (path, name, brand, media) => `<div class="pgrid"><div class="col">
    <div class="image"><a href="${BASE}/Perfumes/${path}"><img src="https://media.parfumo.com/perfumes/${media.slice(0, 2)}/${media}_${slug(`${name} ${brand}`)}_1200.jpg" alt=""></a></div>
    <div class="name"><a href="${BASE}/Perfumes/${path}">${name}</a>
      <span class="brand"> - <a href="${BASE}/Perfumes/${path.split('/')[0]}">${brand}</a> <span class="release_year"><a>(2019)</a></span></span></div>
    <div class="av av_scent"> 7.8<span class="tv"><i class="fa fa-user"></i> 48</span></div></div></div>`;

const PAGES = {
  rates: `<Cube><Cube time='2026-12-01'><Cube currency='USD' rate='1.2500'/><Cube currency='RON' rate='5.0000'/>${
    'JPY BGN CZK DKK GBP HUF PLN SEK CHF ISK NOK TRY AUD BRL CAD CNY HKD IDR'.split(' ').map((c) => `<Cube currency='${c}' rate='2'/>`).join('')}</Cube></Cube>`,
  // What the first source's search answers, whatever is searched: one of the cast, and a stranger
  listing: `<html><body>${card(CAST[4].found, CAST[4].name, CAST[4].brand, '4c81a7')}${card('Autre_Maison/Autre_Chose', 'Autre Chose', 'Autre Maison', '9b02d3')}</body></html>`,
  // Not an offers page at all
  moment: '<html><head><title>Just a moment...</title></head><body>Checking your browser</body></html>',
};
CAST.forEach((cast, i) => {
  for (const market of MARKETS) for (const [kind, page] of Object.entries(pagesOf(cast, i, market))) PAGES[`${i}.${market}.${kind}`] = page;
});

// ---------- a world ----------

const quietLog = { warned: [] };
const log = { warn: (message) => quietLog.warned.push(String(message)), error: (message) => quietLog.warned.push(`error: ${message}`), info() {}, debug() {} };

function stand(file, exports) {
  const id = require.resolve(`${ORACLE}/dist/${file}`);
  require.cache[id] = { id, filename: id, loaded: true, exports, children: [], paths: [] };
}

/** The service, loaded anew over an empty store, in a world's settings and at its time */
function open(world) {
  for (const id of Object.keys(require.cache)) if (id.startsWith(`${ORACLE}/dist/`)) delete require.cache[id];
  timers = [];
  nowMs = world.start;
  quietLog.warned = [];
  stand('utils/logger.js', { __esModule: true, default: log });
  // The settings are an object here: the module that reads them from the environment (and a settings file) is never loaded
  stand('config/config.js', {
    __esModule: true,
    default: {
      scraper: { baseUrl: BASE },
      offers: { homeMarket: world.home, proxies: Object.fromEntries(world.ways.map((market) => [market, PROXIES[market]])) },
      priceSearch: { key: world.search ? 'a-key-for-the-golden-cases' : undefined, model: 'perplexity/sonar' },
      api: { nodeEnv: 'test', apiKeys: [], publicUrl: '' },
      database: { path: ':memory:' },
      logging: { level: 'error', fileMaxFiles: 1, fileMaxSizeMB: 1 },
    },
  });
  stand('catalog/imageWorkerClient.js', { __esModule: true, matteInWorker: async () => null, sealInWorker: async () => null, stopImageWorker: () => undefined });
  const mem = new (corpus.pack('better-sqlite3'))(':memory:');
  corpus.load('database/database.js').default.db = mem;
  const catalog = corpus.load('catalog/catalog.js');
  catalog.initCatalog();
  const upstream = corpus.load('catalog/upstream.js');
  upstream.transport.noGap = true;
  const pending = [];
  upstream.transport.get = (url, request) => new Promise((resolve, reject) => pending.push({ key: `${request?.proxy ?? ''} ${url}`, url, proxy: request?.proxy, resolve, reject }));
  const discovery = corpus.load('catalog/webDiscovery.js');
  discovery.finder.leads = async () => { throw new Error('a golden case made a web search'); };
  const service = corpus.load('catalog/service.js');
  const book = corpus.load('catalog/prices.js');
  if (timers.length) throw new Error(`${timers.length} timers were set by loading the service`);
  const ids = world.entries.map(([name, brand, variant, path]) => {
    if (path !== null) return catalog.upsertItem({ path, mediaKey: null, image: null, name, brand, variant, year: 2015, gender: 'male', rating: 8, votes: 100 });
    // Found through the second source's search: an entry the first source's listing may come to describe
    const id = catalog.insertFromSearch({ name, brand, year: 2019, gender: 'unisex' });
    mem.prepare('INSERT INTO second_link (id, sid) VALUES (?, ?)').run(id, 9000 + id);
    return id;
  });
  const pages = new Map(world.pages.map(([market, path, answers]) => [`${market} ${path}`, [...answers]]));
  return { world, mem, catalog, upstream, service, book, pending, ids, pages, bank: world.bank };
}

/** The market a request asks: through a market's proxy that market's, without one the server's own */
function marketOf(at, proxy) {
  if (proxy === undefined) return at.world.home;
  const market = at.world.ways.find((way) => PROXIES[way] === proxy);
  if (!market) throw new Error(`unexpected proxy ${proxy}`);
  return market;
}

/** A request as the steps name it: whose shops it asks, and its address without what every address has */
const named = (at, request) => (request.url.includes('ecb.europa.eu') ? 'bank' : `${marketOf(at, request.proxy)} ${request.url.replace(BASE, '').replace(OFFERS_QUERY, '/prices')}`);

/** What a request is answered with, now */
function answer(at, request) {
  const { url } = request;
  if (url.includes('ecb.europa.eu')) return { status: at.bank, body: at.bank === 200 ? PAGES.rates : '' };
  if (url.includes('/s_perfumes_x.php?')) return { status: 200, body: PAGES.listing };
  const path = url.startsWith(`${BASE}/Perfumes/`) && url.endsWith(OFFERS_QUERY) ? url.slice(`${BASE}/Perfumes/`.length, -OFFERS_QUERY.length) : null;
  if (path === null) return { status: 404, body: '' };
  const kept = at.pages.get(`${marketOf(at, request.proxy)} ${path}`) ?? ['404'];
  // One after another; the last one stays
  const given = kept.length > 1 ? kept.shift() : kept[0];
  if (given === 'way') return { fails: new at.upstream.WayError('request failed: curl: (7) Failed to connect') };
  if (given === 'error') return { fails: new Error('request failed: curl: (28) Operation timed out after 25001 milliseconds') };
  if (/^\d+$/.test(given)) return { status: Number(given), body: '' };
  if (!(given in PAGES)) throw new Error(`no page ${given}`);
  return { status: 200, body: PAGES[given] };
}

/** Answer the request with the smallest address (of two alike the one made first), and say which it was */
function release(at) {
  let first = 0;
  for (let i = 1; i < at.pending.length; i++) if (at.pending[i].key < at.pending[first].key) first = i;
  const [request] = at.pending.splice(first, 1);
  const given = answer(at, request);
  if (given.fails) request.reject(given.fails); else request.resolve({ status: given.status, body: given.body, redirect: '' });
  return named(at, request);
}

/** Make a call, and answer requests until it has ended */
async function call(at, make) {
  let ended = null;
  make().then((value) => { ended = { value }; }, (error) => { ended = { error }; });
  const released = [];
  for (;;) {
    await quiet();
    if (ended) return { ended, released };
    if (!at.pending.length) throw new Error('a call waits, and no request is under way');
    released.push(release(at));
  }
}

/** Answer requests until none is under way */
async function settle(at) {
  const released = [];
  for (;;) {
    await quiet();
    if (!at.pending.length) return released;
    released.push(release(at));
    if (released.length > 400) throw new Error('requests without end');
  }
}

const SEARCH_PAUSE = 'price-search:paused_until';
/** From now on the web search rests for so many milliseconds */
const rests = (at, ms) => at.mem.prepare('INSERT OR REPLACE INTO upstream_state (key, value) VALUES (?, ?)').run(SEARCH_PAUSE, String(nowMs + ms));

/** One step, and what there is to say of it */
async function take(at, step) {
  const out = {};
  const failed = (error) => {
    if (!(error instanceof Error)) throw error;
    out.err = [error.statusCode ?? null, error.message];
  };
  switch (step.do) {
    case 'prices': {
      const options = { ...(step.ml === undefined ? {} : { ml: step.ml }), ...(step.currency === undefined ? {} : { currency: step.currency }), ...(step.market === undefined ? {} : { market: step.market }) };
      const { ended, released } = await call(at, () => at.service.prices(step.id, options, step.wait));
      if (ended.error) failed(ended.error); else out.ok = [JSON.stringify(ended.value.prices), ended.value.complete, ended.value.retryAfter ?? null];
      out.released = released;
      break;
    }
    case 'shelf': {
      const items = step.items.map(([id, ml]) => (ml === null ? { id } : { id, ml }));
      const { ended, released } = await call(at, () => at.service.shelf(items, step.currency, step.market));
      if (ended.error) failed(ended.error); else out.ok = [JSON.stringify(ended.value.prices), null, ended.value.retryAfter ?? null];
      out.released = released;
      break;
    }
    case 'rates': {
      const { ended, released } = await call(at, () => at.book.refreshRates());
      if (ended.error) failed(ended.error);
      out.released = released;
      break;
    }
    case 'settle':
      out.released = await settle(at);
      break;
    case 'advance':
      // The web search rests through the time that passes and beyond: none is ever made
      if (step.rests !== undefined) rests(at, step.ms + step.rests * 1000);
      await advance(step.ms);
      break;
    case 'rests':
      rests(at, step.seconds * 1000);
      break;
    case 'forget':
      at.service.forgetQueuedOffers();
      break;
    case 'page':
      at.pages.set(`${step.market} ${step.path}`, [...step.answers]);
      break;
    case 'spend': {
      const spend = at.mem.prepare('INSERT INTO upstream_requests (source, at) VALUES (?, ?)');
      for (let i = 0; i < step.times; i++) spend.run(step.source, Math.floor(nowMs / 1000));
      break;
    }
    case 'store':
      at.book.store(step.id, JSON.parse(step.offers), step.market, step.via);
      break;
    case 'unread':
      at.book.storeUnread(step.id, step.market, step.via);
      break;
    case 'bank':
      at.bank = step.status;
      break;
    default:
      throw new Error(`no such step: ${step.do}`);
  }
  await quiet();
  out.pending = at.pending.map((request) => named(at, request)).sort();
  out.queued = at.service.offersQueued();
  out.markets = Object.entries(at.service.priceMarkets()).map(([market, state]) => `${market}=${state}`).join(' ');
  const search = at.service.priceSearch();
  if (search !== undefined) out.search = search;
  out.warned = quietLog.warned.splice(0);
  for (const key of ['released', 'pending', 'warned']) if (out[key] && !out[key].length) delete out[key];
  if (!out.queued) delete out.queued;
  return out;
}

/** What is left in the store, times as seconds since the world began */
function left(at) {
  const { mem, world } = at;
  const since = (seconds) => (seconds === null || seconds === 0 ? seconds : seconds - Math.floor(world.start / 1000));
  const offers = [];
  for (const table of ['market_offers', 'web_offers']) {
    for (const row of mem.prepare(`SELECT id, market, offers, seen_at, fetched_at, tried_at, failures FROM ${table} ORDER BY id, market`).all()) {
      offers.push([table, row.id, row.market, row.offers, since(row.seen_at), since(row.fetched_at), since(row.tried_at), row.failures]);
    }
  }
  const history = mem.prepare('SELECT id, market, day, ml, price, low, high, shops, currency FROM price_history ORDER BY id, market, day, ml').all()
    .map((row) => [row.id, row.market, row.day, row.ml, row.price, row.low, row.high, row.shops, row.currency]);
  const requests = mem.prepare('SELECT source, COUNT(*) AS n FROM upstream_requests GROUP BY source ORDER BY source').all().map((row) => [row.source, row.n]);
  const state = mem.prepare('SELECT key, value FROM upstream_state ORDER BY key').all()
    .map((row) => [row.key, row.key.endsWith(':paused_until') ? Number(row.value) - world.start : Number(row.value)]);
  const rates = mem.prepare("SELECT day FROM exchange_rates WHERE base = 'EUR' AND rates IS NOT NULL").get()?.day ?? null;
  return { offers, history, requests, state, rates, paths: at.ids.map((id) => at.catalog.getById(id)?.path ?? null), known: at.catalog.count() };
}

/** A scenario replayed here: what every step answered, and what was left */
async function replay(world, steps) {
  const at = open(world);
  const out = [];
  for (const step of steps) out.push(JSON.stringify(await take(at, step)));
  out.push(JSON.stringify(left(at)));
  if (at.pending.length) throw new Error('a scenario ended with requests under way');
  return out;
}

// ---------- scenarios made from a seed ----------

/** One of `choices` ([weight, value]...), by weight */
function weighed(r, choices) {
  let at = r.below(choices.reduce((sum, [weight]) => sum + weight, 0));
  for (const [weight, value] of choices) {
    if (at < weight) return value;
    at -= weight;
  }
  throw new Error('no choice');
}

const CURRENCIES = [[40, undefined], [22, 'EUR'], [20, 'USD'], [10, 'RON'], [4, 'XXX'], [4, '']];
const SIZES = [[55, undefined], [12, 100], [8, 50], [6, 60], [6, 30], [5, 2], [4, 75], [4, 200]];
const SHORT_WAITS = [1000, 20 * 1000, 59 * 1000, 60 * 1000, 61 * 1000, 5 * MINUTE * 1000, 16 * MINUTE * 1000, HOUR * 1000];
const LONG_WAITS = [6 * HOUR * 1000, (6 * HOUR + 1) * 1000, DAY * 1000, 2 * DAY * 1000, 7 * DAY * 1000, (7 * DAY + HOUR) * 1000, 8 * DAY * 1000, 31 * DAY * 1000];
const SEARCH_RESTS = [1, 5, 30, 100, 500, 599, 600, 601, 900, DAY];

/** What a market's page of a perfume answers, one after another */
function answers(r, i, market, world) {
  const other = market === 'eu' ? 'us' : 'eu';
  const page = (kind) => `${i}.${market}.${kind}`;
  const one = () => weighed(r, [
    [44, page('shops')], [8, page('dearer')], [8, page('none')], [7, page('one')], [7, page('samples')], [4, page('mixed')], [3, page('other')],
    // Answered as if asked from the other market
    [4, `${i}.${other}.shops`], [3, page('foreign')], [2, 'moment'], [3, '404'], [3, '500'], [2, '403'], [2, '429'],
    // The way itself fails: only a way through another country has one that can
    [world.ways.includes(market) ? 4 : 0, 'way'], [3, 'error'],
  ]);
  return corpus.some(r, [0, 1, 2], 1 + r.below(r.chance(1, 3) ? 3 : 1)).map(one);
}

/** Offers as a reading stores them, or as a web search found them. `kind`: bottles, only a sample, or whichever (none too). */
function stored(r, i, market, via, kind) {
  const currency = market === 'eu' ? 'EUR' : 'USD';
  const p = product(CAST[i]);
  const shops = market === 'eu' ? ['douglas.de', 'flaconi.de', 'notino.de'] : ['sephora.com', 'jomashop.com', 'macys.com'];
  const count = kind === 'sample' ? 1 : weighed(r, [[kind === 'bottles' ? 0 : 2, 0], [3, 1], [5, 2], [2, 3]]);
  const sample = kind === 'sample' || (kind === undefined && count > 0 && r.chance(1, 8));
  return shops.slice(0, count).map((shop, n) => {
    const ml = sample ? 2 : [100, 100, 50][n];
    const price = sample ? 5.5 + n : 80 + 11 * i + 9.25 * n;
    const link = `https://www.${shop}/${p}.html`;
    if (via !== 'search') return { shop, ml, price, currency, link };
    // As the search writes them: read from the shop's own page, or (the quote first) only quoted in a search result
    const title = `${CAST[i].brand} ${CAST[i].name} ${ml} ml`;
    return r.chance(1, 5) ? { ml, price, currency, shop, link, title, verified: false } : { shop, ml, price, currency, link, title };
  });
}

function scenario(r, kind) {
  const world = {
    home: kind === 'home_eu' ? 'eu' : 'us',
    ways: kind === 'home_eu' ? ['us'] : kind === 'alone' || (kind === 'search' && r.chance(1, 4)) ? [] : ['eu'],
    search: kind === 'search',
    start: START + r.below(DAY) * 1000 + r.below(1000),
    bank: r.chance(1, 7) ? 500 : 200,
  };
  // Mostly perfumes whose page is known; now and then one that has yet to be found, or is not there
  const known = corpus.some(r, [0, 1, 2, 3], 1 + r.below(3));
  const cast = [...known, ...(r.chance(1, 4) ? [4] : []), ...(r.chance(1, 6) ? [5] : [])];
  const path = (i) => CAST[i].path ?? CAST[i].found;
  world.entries = cast.map((i) => [CAST[i].name, CAST[i].brand, CAST[i].variant, CAST[i].path]);
  world.pages = cast.flatMap((i) => MARKETS.map((market) => [market, path(i), answers(r, i, market, world)]));
  const ids = cast.map((_, n) => n + 1);
  const anId = () => (r.chance(1, 12) ? ids.length + 4 : r.pick(ids));
  const entryOf = (id) => cast[id - 1];
  /** The id of the perfume the first source never lists, if it is in this world */
  const lost = cast.indexOf(5) + 1;
  const market = () => weighed(r, [[60, undefined], [22, 'eu'], [18, 'us']]);
  const sources = ['first', ...world.ways.map((way) => `first-${way}`)];
  const searchRests = () => r.pick(SEARCH_RESTS);

  const steps = [];
  if (world.search) steps.push({ do: 'rests', seconds: searchRests() });
  if (r.chance(1, 2)) steps.push({ do: 'rates' });
  // What earlier readings left, in most worlds: of each perfume in each market nothing, offers, only a sample, none, offers
  // that a later reading no longer found (kept as last seen), or readings that failed; old by now, or not
  if (r.chance(13, 20)) {
    const later = [];
    for (const id of ids) {
      for (const asked of MARKETS) {
        const store = (kind) => ({ do: 'store', id, market: asked, via: 'list', offers: JSON.stringify(kind === 'none' ? [] : stored(r, entryOf(id), asked, 'list', kind)) });
        const was = weighed(r, [[30, 'nothing'], [20, 'bottles'], [20, 'gone'], [10, 'sample'], [6, 'sample gone'], [7, 'none'], [7, 'unread']]);
        if (was === 'nothing') continue;
        if (was === 'unread') for (let k = 1 + r.below(3); k > 0; k--) steps.push({ do: 'unread', id, market: asked, via: 'list' });
        else steps.push(store(was === 'gone' ? 'bottles' : was === 'sample gone' ? 'sample' : was));
        if (was.endsWith('gone')) later.push(store('none'));
        // ...and what a web search left: offers, only a sample, none, or searches that failed
        if (!world.search || !r.chance(2, 5)) continue;
        const found = weighed(r, [[40, 'bottles'], [15, 'sample'], [20, 'none'], [25, 'unread']]);
        if (found === 'unread') for (let k = 1 + r.below(4); k > 0; k--) steps.push({ do: 'unread', id, market: asked, via: 'search' });
        else steps.push({ do: 'store', id, market: asked, via: 'search', offers: JSON.stringify(found === 'none' ? [] : stored(r, entryOf(id), asked, 'search', found)) });
      }
    }
    // (What a search found is looked for again after a month)
    const since = () => ({ do: 'advance', ms: r.pick([HOUR, 5 * HOUR, DAY, 3 * DAY, 6 * DAY, 8 * DAY, ...(world.search ? [31 * DAY, 33 * DAY] : [])]) * 1000, ...(world.search ? { rests: searchRests() } : {}) });
    if (later.length) steps.push(since(), ...later);
    if (r.chance(2, 3)) steps.push(since());
  }
  for (let n = 6 + r.below(11); n > 0; n--) {
    const what = weighed(r, [[34, 'prices'], [18, 'shelf'], [9, 'settle'], [20, 'advance'], [7, 'page'], [4, 'spend'], [3, 'store'], [2, 'unread'], [2, 'bank'],
      [world.search ? 8 : 0, 'rests'], [world.search ? 9 : 0, 'found']]);
    switch (what) {
      case 'prices':
        steps.push({ do: 'prices', id: anId(), ml: weighed(r, SIZES), currency: weighed(r, CURRENCIES), market: market(), wait: !r.chance(3, 10) });
        break;
      case 'shelf': {
        const items = [];
        for (let k = 1 + r.below(5); k > 0; k--) {
          const id = anId();
          // A reading that ends without a request (the perfume is known not to be at the first source) is stored between two
          // items of one shelf in JavaScript, and after the shelf in the Rust: such a perfume is on a shelf once
          // (src/catalog/service/price_answers_test.rs has a test of its own for the repeat)
          if (id === lost && items.some(([had]) => had === lost)) continue;
          items.push([id, r.chance(7, 10) ? null : weighed(r, SIZES.slice(1))]);
        }
        steps.push({ do: 'shelf', items, currency: weighed(r, [[45, undefined], [25, 'EUR'], [18, 'USD'], [9, 'RON'], [3, 'XXX']]), market: r.chance(7, 10) ? undefined : r.pick(MARKETS) });
        break;
      }
      case 'settle':
        steps.push({ do: 'settle' });
        break;
      case 'advance': {
        const long = r.chance(2, 5);
        // What stays queued is looked at every minute: over days that is thousands of looks, so mostly nothing is left queued for them
        if (long && r.chance(world.search ? 9 : 6, 10)) steps.push({ do: 'forget' });
        steps.push({ do: 'advance', ms: r.pick(long ? LONG_WAITS : SHORT_WAITS) + (r.chance(1, 5) ? r.below(1000) : 0), ...(world.search ? { rests: searchRests() } : {}) });
        break;
      }
      case 'page': {
        const id = r.pick(ids);
        const asked = r.pick(MARKETS);
        steps.push({ do: 'page', market: asked, path: path(entryOf(id)), answers: answers(r, entryOf(id), asked, world) });
        break;
      }
      case 'spend':
        if (world.search && r.chance(1, 3)) steps.push({ do: 'spend', source: 'price-search', times: r.pick([1, 5, 6, 20]) });
        else steps.push({ do: 'spend', source: r.pick(sources), times: r.pick([2, 3, 4, 12]) });
        break;
      case 'store': {
        const id = r.pick(ids);
        const asked = r.pick(MARKETS);
        steps.push({ do: 'store', id, market: asked, via: 'list', offers: JSON.stringify(stored(r, entryOf(id), asked, 'list')) });
        break;
      }
      case 'found': {
        const id = r.pick(ids);
        const asked = r.pick(MARKETS);
        if (r.chance(1, 4)) steps.push({ do: 'unread', id, market: asked, via: 'search' });
        else steps.push({ do: 'store', id, market: asked, via: 'search', offers: JSON.stringify(stored(r, entryOf(id), asked, 'search')) });
        break;
      }
      case 'unread':
        steps.push({ do: 'unread', id: r.pick(ids), market: r.pick(MARKETS), via: 'list' });
        break;
      case 'bank':
        steps.push({ do: 'bank', status: r.pick([200, 200, 500]) });
        break;
      case 'rests':
        steps.push({ do: 'rests', seconds: searchRests() });
        break;
      default:
        throw new Error(what);
    }
  }
  steps.push({ do: 'settle' });
  return { world, steps };
}

async function main() {
  corpus.write('service_prices', 'pages', Object.entries(PAGES).map(([name, page]) => ({ input: name, output: page })));
  // [file, the kind of world, scenarios, seed]
  for (const [name, kind, count, seed] of [['two_markets', 'two', 100, 61206], ['one_market', 'alone', 70, 61207], ['home_eu', 'home_eu', 80, 61208], ['web_search', 'search', 92, 61209]]) {
    const r = corpus.rng(seed);
    const cases = [];
    for (let i = 0; i < count; i++) {
      const { world, steps } = scenario(r, kind);
      cases.push({ input: JSON.stringify({ world, steps }), output: await replay(world, steps) });
    }
    corpus.write('service_prices', name, cases);
  }
}

main().then(() => process.exit(0), (err) => { console.error(err); process.exit(1); });
