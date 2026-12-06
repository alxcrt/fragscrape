'use strict';
// Timings of the TypeScript's page readers of the two sources (the oracle's dist/, with
// cheerio and htmlparser2) on the inputs of benches/sources.rs.
//
//   mise exec node@22 -- node tools/bench/sources.cjs
//
// Prints one line per case: name<TAB>ns per call. Before them, on stderr, the size of each
// input and what was read from it: `cargo bench --bench sources` prints the same lines,
// which is how the two are known to do the same work on the same bytes.
//
// The inputs are built here and there by the same rule from the same files
// (benches/sources/*.html, "{n}" replaced by the number of the copy, from 1): a house's
// listing of 1500 perfumes at the first source, a house's listing of 480 perfumes at the
// second (3 MB: a card there is about 6 KB and names its perfume twice), and a perfume's
// page at the second with 260 reviews.
//
// Reaches nothing but the oracle's dist/ and node_modules/: the log, the configuration and
// the database (in memory) are stand-ins, and nothing is asked of any source.

const fs = require('node:fs');
const path = require('node:path');

const ORACLE = require('../e2e/lib/common.cjs').oraclePath();
const ROOT = path.join(__dirname, '..', '..');

function replace(file, exports) {
  const id = require.resolve(file);
  require.cache[id] = { id, filename: id, loaded: true, exports, children: [], paths: [] };
}
const quiet = () => {};
replace(`${ORACLE}/dist/utils/logger.js`, { __esModule: true, default: { error: quiet, warn: quiet, info: quiet, debug: quiet } });
replace(`${ORACLE}/dist/config/config.js`, { __esModule: true, default: { scraper: { baseUrl: 'https://www.parfumo.com' }, offers: { homeMarket: 'us', proxies: {} } } });

const Database = require(`${ORACLE}/node_modules/better-sqlite3`);
require(`${ORACLE}/dist/database/database.js`).default.db = new Database(':memory:');
require(`${ORACLE}/dist/catalog/catalog.js`).initCatalog();
const { parseListing } = require(`${ORACLE}/dist/catalog/source.js`);
const { parseBrandPage, parseDetailPage } = require(`${ORACLE}/dist/catalog/second.js`);

// ---------- the inputs ----------

const copies = (name, count) => {
  const block = fs.readFileSync(path.join(ROOT, 'benches', 'sources', `${name}.html`), 'utf8');
  return Array.from({ length: count }, (_, n) => block.replaceAll('{n}', String(n + 1))).join('');
};
const firstListing = `<!DOCTYPE html><html><head><title>Maison Lagune » Fragrances, Reviews and Information</title></head><body><div class="pgrid">${copies('listing-card', 1500)}</div></body></html>`;
const secondListing = `<!DOCTYPE html><html><head><title>Maison Lagune perfumes and colognes</title></head><body><div class="tw-gridlist">${copies('brand-card', 480)}</div></body></html>`;
const secondDetail = copies('detail', 1).replace('<!-- reviews -->', () => copies('detail-review', 260));

// ---------- the same work on the same bytes? ----------

const items = parseListing(firstListing);
const sum = (list, of) => list.reduce((total, one) => total + of(one), 0);
console.error(`first source listing: ${Buffer.byteLength(firstListing)} bytes; ${items.length} perfumes, ${sum(items, (item) => item.name.length + (item.path ?? '').length + (item.image ?? '').length)} code units, ${sum(items, (item) => item.votes ?? 0)} votes`);
const entries = parseBrandPage(secondListing, 'Maison-Lagune');
console.error(`second source listing: ${Buffer.byteLength(secondListing)} bytes; ${entries.length} perfumes, ${sum(entries, (entry) => entry.name.length + entry.path.length)} code units, ${sum(entries, (entry) => entry.sid)} in numbers`);
console.error(`second source page: ${Buffer.byteLength(secondDetail)} bytes; ${JSON.stringify(parseDetailPage(secondDetail))}`);

// ---------- timing ----------

let sink = 0;
function time(name, fn) {
  // Warm up for a second, then thirty batches of about a tenth of a second: the median batch
  let calls = 0;
  const start = performance.now();
  while (performance.now() - start < 1000 || calls < 5) {
    sink += fn() ? 1 : 0;
    calls++;
  }
  const batch = Math.max(1, Math.round(100 / ((performance.now() - start) / calls)));
  const samples = [];
  for (let i = 0; i < 30; i++) {
    const from = process.hrtime.bigint();
    for (let j = 0; j < batch; j++) sink += fn() ? 1 : 0;
    samples.push(Number(process.hrtime.bigint() - from) / batch);
  }
  samples.sort((a, b) => a - b);
  console.log(`${name}\t${Math.round(samples[samples.length >> 1])}`);
}

time('first source listing: read', () => parseListing(firstListing));
time('second source listing: read', () => parseBrandPage(secondListing, 'Maison-Lagune'));
time('second source page: read', () => parseDetailPage(secondDetail));
if (sink < 0) console.error(sink);
