#!/usr/bin/env node
/**
 * Golden data of the web price search as a whole (src/catalog/web_prices.rs):
 * tests/golden/web_prices/searches.json.
 * Run: mise exec node@22 -- node tools/golden/web_prices.cjs
 *
 * Whole searches replayed under a clock that stands still (tools/golden/web-clock.cjs),
 * from the question to the offers stored: what the search answers is scripted (pages
 * nominated, what the search results say of them, or a failure of any kind), and so is
 * what each shop answers (its robots.txt, pages with product records of the perfume or of
 * another, pages that are gone, refuse, redirect, never answer or fail). Each perfume is
 * searched for several times, moments, minutes, hours or days apart, so that the budget
 * runs out, searches rest after failures, hosts rest after refusals, and robots files are
 * remembered and forgotten. After each search the offers are stored as the service stores
 * them (prices.ts: `store`, `storeUnread`).
 *
 * Recorded of each search: what it came to (the reading with its offers as the JSON they
 * are stored as, or the failure), every request of a shop in order with its time and the
 * seconds allowed, how often the search was asked, the warnings logged, and the rows left
 * in upstream_state, upstream_requests, web_offers and price_history.
 *
 * The key is made up. Nothing here reaches the network: the search, the shop client, the
 * clock, the timers, the log and the database (in memory) are stand-ins.
 */
const corpus = require('./text-corpus.cjs');

process.env.AI_GATEWAY_API_KEY = 'recording-key-0123456789abcdefghij';
process.env.NODE_ENV = 'test';
const loggerPath = require.resolve(`${corpus.ORACLE}/dist/utils/logger.js`);
let logged = [];
const kept = { warn: (m) => logged.push(['warn', String(m)]), error: (m) => logged.push(['error', String(m)]), info() {}, debug() {} };
require.cache[loggerPath] = { id: loggerPath, filename: loggerPath, loaded: true, exports: { __esModule: true, default: kept } };

const Database = corpus.pack('better-sqlite3');
const mem = new Database(':memory:');
corpus.load('database/database.js').default.db = mem;
const catalog = corpus.load('catalog/catalog.js');
catalog.initCatalog();
const { normalizeText } = corpus.load('catalog/normalize.js');
const { SourceBusyError, transport } = corpus.load('catalog/upstream.js');
const priceBook = corpus.load('catalog/prices.js');
const discovery = corpus.load('catalog/webDiscovery.js');
const pages = corpus.load('catalog/webPages.js');
const web = corpus.load('catalog/webPrices.js');
const clock = require('./web-clock.cjs');

const r = corpus.rng(20261209);
const some = (least, most) => least + r.below(most - least + 1);
const times = (count, make) => Array.from({ length: count }, (_, i) => make(i));
const MINUTE = 60000;
const DAY = 86400000;
/** The perfume's row in the catalog, for what is stored */
const ID = 7;

const PERFUMES = [
  { house: 'Dior', name: 'Sauvage', version: 'Eau de Toilette' }, { house: 'Zara', name: 'Elegantly Tokyo' }, { house: 'Maison Alhambra', name: 'Gray Ash' },
  { house: 'Armaf', name: 'Club de Nuit Intense Man', version: 'Parfum' }, { house: 'Louis Vuitton', name: 'Pacific Chill' }, { house: 'Lattafa', name: 'Khamrah', version: 'Eau de Parfum' },
];
const OTHERS = [{ house: 'Dior', name: 'Sauvage Elixir' }, { house: 'Chanel', name: 'Bleu de Chanel', version: 'Eau de Parfum' }, { house: 'Notino', name: 'Gift Set' }];
const TABLES = [null, null, { day: '2026-12-01', perEuro: { EUR: 1, USD: 1.25, GBP: 0.8 } }, { day: '2026-12-01', perEuro: { EUR: 1, USD: 1.25, GBP: 0.8, RON: 5 } }];
const ROBOTS = ['', '', '', 'User-agent: *\nDisallow:', 'User-agent: *\nDisallow: /private/', 'User-agent: PriceCheck\nDisallow: /\n\nUser-agent: *\nAllow: /', 'User-agent: *\nCrawl-delay: 3', 'User-agent: *\nCrawl-delay: 20', 'User-agent: *\nDisallow: /*.html$', 'User-agent: *\nDisallow: /'];
const WALL = '<html><meta http-equiv="refresh" content="5; URL=?bm-verify=challenge"><iframe src="/interstitial/ic.html"></iframe><script>xhr.open("POST", "/_sec/verify?provider=interstitial", false)</script></html>';
const LATENCIES = [3, 17, 41, 97, 233, 487, 911, 1499, 2203, 3301, 4703];
const latency = () => (r.chance(1, 30) ? some(9000, 16000) : r.pick(LATENCIES) + r.below(40));

const names = (rule) => (said) => { const t = ` ${normalizeText(said)} `; return rule.all.every((w) => t.includes(` ${w} `)) && !rule.none.some((w) => t.includes(` ${w} `)); };
const knows = (houses) => (brand) => houses.includes(normalizeText(brand));
const called = (perfume, size) => [perfume.house, perfume.name, perfume.version, size].filter(Boolean).join(' ');
const money = (currency) => ({ EUR: [89.9, 89.9, 95, 102.5, 120, 64.99], USD: [110, 110, 125.5, 99.99], GBP: [75, 82.5], RON: [450, 499.9] })[currency];

/** A shop's page of a perfume, with the records shops write */
function productPage(perfume, market) {
  const own = market === 'eu' ? 'EUR' : 'USD';
  const currency = r.pick([own, own, own, own, own, own, r.pick(['EUR', 'USD', 'GBP', 'RON'])]);
  const offer = (extra = {}) => ({ '@type': 'Offer', price: r.chance(1, 4) ? String(r.pick(money(currency))) : r.pick(money(currency)), priceCurrency: currency, availability: r.pick(['https://schema.org/InStock', 'https://schema.org/InStock', 'https://schema.org/InStock', 'InStock', 'https://schema.org/OutOfStock']), ...extra });
  const brand = r.pick([{ '@type': 'Brand', name: perfume.house }, { '@type': 'Brand', name: perfume.house }, perfume.house, undefined]);
  const kind = r.below(10);
  let record;
  if (kind < 5) record = { '@context': 'https://schema.org', '@type': 'Product', name: called(perfume, r.pick(['100 ml', '100 ml', '50 ml', '100ml', ''])), brand, offers: offer() };
  else if (kind < 7) record = { '@context': 'https://schema.org', '@type': 'ProductGroup', name: called(perfume), brand, hasVariant: ['50 ml', '100 ml'].map((size) => ({ '@type': 'Product', name: called(perfume, size), size, offers: offer() })) };
  else if (kind < 8) record = { '@context': 'https://schema.org', '@type': 'Product', name: called(perfume, '100 ml'), brand, offers: [offer(), offer()] };
  else if (kind < 9) record = { '@context': 'https://schema.org', '@type': 'Product', name: called(perfume, '100 ml'), brand };
  else record = { '@graph': [{ '@type': 'Product', name: called(perfume, '100 ml'), brand, offers: offer() }, { '@type': 'Product', name: called(r.pick(OTHERS), '100 ml'), offers: offer() }] };
  return `<html><head><title>${called(perfume)}</title><script type="application/ld+json">${JSON.stringify(record)}</script></head><body><h1>${called(perfume)}</h1></body></html>`;
}

/** What a search result says of a page */
function evidence(perfume, market) {
  const sign = market === 'eu' ? r.pick([' EUR', ' EUR', ' €', '€']) : r.pick([' USD', '$']);
  const price = r.pick(money(market === 'eu' ? 'EUR' : 'USD'));
  const amount = sign === '$' ? `$${price}` : `${market === 'eu' && r.chance(1, 2) ? String(price.toFixed(2)).replace('.', ',') : price}${sign}`;
  const title = r.chance(5, 6) ? called(perfume, r.pick(['100 ml', '100 ml', ''])) : called(r.pick(OTHERS), '100 ml');
  const snippet = r.pick([`${called(perfume)} 100 ml ${amount}`, `${called(perfume)} 100 ml ${amount} In stock. Free delivery.`, `100 ml: ${amount}. 50 ml: ${amount}`, 'A woody fragrance for him.', `${called(perfume)} 100 ml ${amount} ausverkauft`, `${amount}`]);
  return { title, snippet };
}

function make(n) {
  const perfume = r.pick(PERFUMES);
  const market = r.pick(['eu', 'eu', 'us']);
  const hosts = times(some(1, 4), (i) => `${r.chance(1, 5) ? 'www.' : ''}shop${n}${'abcd'[i]}.example`);
  const routes = {};
  const all = [];
  let moved = 0;
  const page = (url, depth) => {
    const kind = r.below(100);
    if (kind < 50) return { ms: latency(), status: 200, body: productPage(perfume, market) };
    if (kind < 58) return { ms: latency(), status: 200, body: productPage(r.pick(OTHERS), market) };
    if (kind < 63) return { ms: latency(), status: 200, body: '<html><body>hello</body></html>' };
    if (kind < 70) return { ms: latency(), status: r.pick([404, 410]) };
    if (kind < 75) return { ms: latency(), status: r.pick([403, 429]) };
    if (kind < 79) return { ms: latency(), status: r.pick([500, 503]), body: 'x' };
    if (kind < 90) {
      const host = r.chance(2, 3) ? new URL(url).hostname : r.pick(hosts);
      const to = r.chance(1, 8) ? r.pick(['http://shop.example/a', 'https://www.ebay.de/a', '']) : `https://${host}/moved/${moved++}`;
      const href = discovery.address(to);
      if (href && !routes[href]) routes[href] = depth < 4 ? [page(href, depth + 1)] : [{ ms: latency(), status: 200, body: productPage(perfume, market) }];
      return { ms: latency(), status: r.pick([301, 302, 307]), redirect: r.chance(1, 4) && to.startsWith(`https://${new URL(url).hostname}/`) ? new URL(to).pathname : to };
    }
    if (kind < 94) return { hangs: true };
    if (kind < 97) return { ms: latency(), error: r.pick(['request failed: connection reset', 'page too large']) };
    return { ms: latency(), status: 200, body: WALL };
  };
  const robots = () => {
    const kind = r.below(100);
    if (kind < 72) return { ms: latency(), status: 200, body: r.pick(ROBOTS) };
    if (kind < 86) return { ms: latency(), status: r.pick([404, 404, 410]) };
    if (kind < 91) return { ms: latency(), status: r.pick([401, 500, 503]), body: 'no' };
    if (kind < 95) return { ms: latency(), status: r.pick([403, 429]) };
    if (kind < 98) return { hangs: true };
    return { ms: latency(), error: 'request failed: connection reset' };
  };
  for (const host of hosts) {
    for (let i = some(1, 4); i > 0; i--) all.push(`https://${host}${r.pick(['/p/', '/p/', '/private/', '/', '/de/'])}${normalizeText(called(perfume)).replace(/ /g, '-')}-${i}${r.pick(['', '', '.html', '?size=100'])}`);
  }
  for (const host of hosts) routes[`https://${host}/robots.txt`] ??= times(some(1, 2), robots);
  for (const url of all) routes[url] ??= times(some(1, 3), () => page(url, 0));

  // What the search answers, one time: pages of these shops with what its results say of them, or a failure
  const leads = () => {
    const kind = r.below(100);
    if (kind < 86) {
      const addresses = [...new Set(times(r.pick([0, 1, 2, 3, 4, 5, 6]), () => r.pick(all)))];
      const found = [...new Set([...addresses.filter(() => r.chance(5, 6)), ...times(some(0, 3), () => r.pick([...all, `https://shop${n}z.example/p/elsewhere`, 'https://www.dior.com/de_de/sauvage']))])];
      return {
        ms: some(800, 30000),
        answer: { addresses, pages: found.map((url) => [url, times(r.pick([1, 1, 1, 2, 0]), () => evidence(perfume, market))]), ...(r.chance(9, 10) ? { searches: some(1, 4) } : {}), ...(r.chance(9, 10) ? { tokens: some(900, 40000) } : {}), ...(r.chance(1, 8) ? { truncated: r.chance(2, 3) } : {}) },
      };
    }
    const failure = r.pick([
      { name: 'SearchFailed', kind: 'invalid_input' }, { name: 'SearchFailed', kind: 'unreadable' }, { name: 'SearchFailed', kind: 'rate_limited', statusCode: 429 }, { name: 'SearchFailed', kind: 'provider_error', statusCode: 502 },
      { name: 'NoSearchMade', message: 'the model answered without searching' }, { name: 'GatewayRateLimitError', message: 'Rate limit exceeded', statusCode: 429 }, { name: 'GatewayAuthenticationError', message: 'Invalid key' },
      { name: 'GatewayInternalServerError', message: 'Oops', statusCode: 500 }, { name: 'TimeoutError', message: 'The operation was aborted due to timeout' }, { name: 'AI_NoObjectGeneratedError', message: 'No object generated: the model said something else' },
      { name: 'TypeError', message: 'fetch failed', inside: [{ name: 'Error', message: 'connect ECONNREFUSED 127.0.0.1:443', code: 'ECONNREFUSED' }] }, { name: 'AI_RetryError', message: 'Failed after 3 attempts', inside: [{ name: 'AI_APICallError', message: 'Service Unavailable', statusCode: 503 }] },
      { name: 'Error', message: 'something else' },
    ]);
    return { ms: some(200, 95000), failure };
  };
  const steps = [{ wait: 0, leads: leads() }];
  // Several in quick succession use the budget up (six in ten minutes)
  const quick = r.chance(1, 12);
  times(quick ? some(6, 9) : r.pick([0, 1, 1, 2, 2, 3, 4]), () => steps.push({ wait: quick ? r.pick([0, 500, 2000, 20000]) : r.pick([0, 2000, MINUTE, 9 * MINUTE, 10 * MINUTE, 11 * MINUTE, 61 * MINUTE, 6 * 60 * MINUTE, DAY - some(0, 30000), DAY, DAY + some(0, 30000), 3 * DAY]), leads: leads() }));
  const name = normalizeText(perfume.name).split(' ').filter(Boolean);
  return {
    sold: perfume, market, table: r.pick(TABLES), no_gap: r.chance(1, 6),
    names: r.pick([{ all: name, none: [] }, { all: name, none: [] }, { all: name, none: ['elixir'] }, { all: [...name, 'xyz'], none: [] }]),
    knows: r.pick([[normalizeText(perfume.house)], [normalizeText(perfume.house), 'chanel'], []]),
    routes, steps,
  };
}

/** A failure of the search as the error the TypeScript sees */
function thrown(failure) {
  if (failure.name === 'SearchFailed') return new discovery.SearchFailed(failure.kind, failure.statusCode ?? null);
  const err = new Error(failure.message ?? '');
  err.name = failure.name;
  if (failure.statusCode !== undefined) err.statusCode = failure.statusCode;
  if (failure.code !== undefined) err.code = failure.code;
  if (failure.inside?.length) err.cause = thrown(failure.inside[0]);
  return err;
}

const TABLES_KEPT = ['upstream_state', 'upstream_requests', 'web_offers', 'price_history', 'exchange_rates'];
const rows = (sql) => mem.prepare(sql).raw().all();

async function replay(input) {
  clock.set(clock.T0);
  for (const table of TABLES_KEPT) mem.prepare(`DELETE FROM ${table}`).run();
  if (input.table) mem.prepare("INSERT INTO exchange_rates (base, day, rates, fetched_at) VALUES ('EUR', ?, ?, ?)").run(input.table.day, JSON.stringify(input.table.perEuro), Math.floor(clock.T0 / 1000));
  transport.noGap = input.no_gap;
  const left = new Map(Object.entries(input.routes).map(([url, answers]) => [url, [...answers]]));
  let requests = [];
  let asked = 0;
  let script = null;
  pages.shopClient.get = (url, seconds) => new Promise((resolve, reject) => {
    requests.push([clock.now() - clock.T0, url, seconds]);
    const answers = left.get(url);
    const answer = !answers ? { ms: 11, status: 404 } : answers.length > 1 ? answers.shift() : answers[0];
    if (answer.hangs) setTimeout(() => reject(new Error(`timed out after ${seconds} s`)), seconds * 1000);
    else setTimeout(() => (answer.error ? reject(new Error(answer.error)) : resolve({ status: answer.status, body: answer.body ?? '', redirect: answer.redirect ?? '' })), answer.ms);
  });
  web.finder.leads = () => new Promise((resolve, reject) => {
    asked++;
    const { ms, answer, failure } = script;
    setTimeout(() => (failure ? reject(thrown(failure)) : resolve({ ...answer, pages: new Map(answer.pages) })), ms);
  });
  const output = [];
  for (const step of input.steps) {
    await clock.wait(step.wait);
    requests = []; asked = 0; logged = []; script = step.leads;
    const began = clock.now();
    // As the service does (service.ts, searchOffers)
    const ended = await clock.until(async () => {
      try {
        const reading = await web.search({ sold: input.sold, market: input.market, names: names(input.names), knowsHouse: knows(input.knows) });
        if (reading.status === 'unread') priceBook.storeUnread(ID, input.market, 'search');
        else priceBook.store(ID, reading.status === 'found' ? reading.offers : [], input.market, 'search');
        return { status: reading.status, offers: reading.status === 'found' ? JSON.stringify(reading.offers) : null, report: reading.report };
      } catch (err) {
        if (err instanceof SourceBusyError || catalog.databaseBusy(err)) return { busy: true };
        priceBook.storeUnread(ID, input.market, 'search');
        return { failed: web.said(err) };
      }
    });
    if (ended.error) throw ended.error;
    if (clock.pending()) throw new Error('timers are left when the search is over');
    output.push({
      outcome: ended.value, requests, asked, warnings: logged.map(([, text]) => text), took: clock.now() - began,
      state: rows('SELECT key, CAST(value AS TEXT) FROM upstream_state ORDER BY key'),
      spent: rows('SELECT source, at FROM upstream_requests ORDER BY rowid'),
      offers: rows('SELECT id, market, offers, seen_at, fetched_at, tried_at, failures FROM web_offers ORDER BY id, market'),
      history: rows('SELECT id, market, day, ml, price, low, high, shops, currency FROM price_history ORDER BY id, market, day, ml'),
    });
  }
  return output;
}

(async () => {
  const cases = [];
  for (let n = 0; n < 400; n++) {
    const input = make(n);
    cases.push({ input, output: await replay(input) });
  }
  corpus.write('web_prices', 'searches', cases);
  const searches = cases.flatMap((made) => made.output);
  const count = (list) => list.reduce((all, key) => { all[key] = (all[key] ?? 0) + 1; return all; }, {});
  console.log(count(searches.map((search) => search.outcome.status ?? (search.outcome.busy ? 'busy' : 'failed'))), 'with warnings:', searches.filter((search) => search.warnings.length).length, 'requests:', searches.reduce((sum, search) => sum + search.requests.length, 0),
    'offers kept:', count(searches.filter((search) => search.outcome.offers).map((search) => Math.min(JSON.parse(search.outcome.offers).length, 5))), 'history rows:', Math.max(...searches.map((search) => search.history.length)));
})().catch((err) => { console.error(err); process.exit(1); });
