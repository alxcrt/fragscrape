'use strict';
// Timings of the TypeScript's web price search (the oracle's dist/, with cheerio, tldts and
// robots-parser) on the inputs of benches/web.rs.
//
//   mise exec node@22 -- node tools/bench/web.cjs
//
// Prints one line per case: name<TAB>ns per call. Before them, on stderr, the size of each
// input and what was made of it: `cargo bench --bench web` prints the same lines, which is
// how the two are known to do the same work on the same bytes.
//
// The inputs are built here and there by the same rule from the same files (benches/web/,
// "{n}" replaced by the number of the copy, from 1):
//  - a shop's page of a perfume, 450 KB: its sizes as the variants of one JSON-LD product
//    group, 80 other perfumes in a JSON-LD list, 90 more as microdata cards, a menu of 400
//    houses and the shop's own state in a script. A call reads its product records
//    (`readProducts`), or judges the records read (`judgeProducts`).
//  - 40 search results of 40 shops with the pages tried (benches/web/snippets.json, as it
//    stands): a call judges what they quote (`snippetOffers`).
//  - a robots.txt of 2400 rules for everyone and 60 groups of other readers, 59 KB: a call
//    reads it and decides one address (the package robots-parser, asked as webPages.ts
//    asks it of every page read).
//
// Reaches nothing but the oracle's dist/ and node_modules/: the log is a stand-in, there is
// no key of the price search, and nothing is asked of any shop.

const fs = require('node:fs');
const path = require('node:path');

const ORACLE = require('../e2e/lib/common.cjs').oraclePath();
const ROOT = path.join(__dirname, '..', '..');
Object.assign(process.env, { NODE_ENV: 'test', LOG_LEVEL: 'error' });
delete process.env.AI_GATEWAY_API_KEY;

function replace(file, exports) {
  const id = require.resolve(file);
  require.cache[id] = { id, filename: id, loaded: true, exports, children: [], paths: [] };
}
const quiet = () => {};
replace(`${ORACLE}/dist/utils/logger.js`, { __esModule: true, default: { error: quiet, warn: quiet, info: quiet, debug: quiet } });

const { readProducts, judgeProducts } = require(`${ORACLE}/dist/catalog/webProducts.js`);
const { snippetOffers } = require(`${ORACLE}/dist/catalog/webSnippets.js`);
const { normalizeText } = require(`${ORACLE}/dist/catalog/normalize.js`);
const robotsParser = require(`${ORACLE}/node_modules/robots-parser`);

// ---------- the inputs ----------

const file = (name) => fs.readFileSync(path.join(ROOT, 'benches', 'web', name), 'utf8');
const copies = (name, count) => {
  const block = file(name);
  return Array.from({ length: count }, (_, n) => block.replaceAll('{n}', String(n + 1))).join('');
};
const page = file('shop-page.html')
  .replace('<!-- related -->', () => copies('shop-related.json', 80))
  .replace('<!-- state -->', () => copies('shop-state.json', 500))
  .replace('<!-- menu -->', () => copies('shop-menu.html', 400))
  .replace('<!-- cards -->', () => copies('shop-card.html', 90));
const robots = `# robots.txt of www.parfumerie-lagune.de\nUser-agent: *\nCrawl-delay: 3\nAllow: /p/\n${copies('robots-rules.txt', 400)}Disallow: /warenkorb\nDisallow: /*?utm_\n\n${copies('robots-bot.txt', 60)}Sitemap: https://www.parfumerie-lagune.de/sitemap.xml\n`;
const snippets = JSON.parse(file('snippets.json'));
const results = new Map(snippets.results);
const tried = snippets.pages;

/** The shop's page, as its address is read */
const PAGE = 'https://www.parfumerie-lagune.de/p/dior/sauvage-eau-de-toilette';
/** When the records are judged: 6 December 2026, noon */
const AT = 1796558400000;
/** The addresses the robots.txt is asked of */
const ASKED = [
  'https://www.parfumerie-lagune.de/p/dior/sauvage-eau-de-toilette',
  'https://www.parfumerie-lagune.de/p/dior/sauvage-eau-de-toilette?sort=399',
  'https://www.parfumerie-lagune.de/p/dior/bewertungen-17',
  'https://www.parfumerie-lagune.de/suche/250/sauvage',
  'https://www.parfumerie-lagune.de/marken/dior/filter-123/',
  'https://www.parfumerie-lagune.de/konto/77',
  'https://www.parfumerie-lagune.de/',
  'https://www.parfumerie-lagune.de/p/dior/sauvage?utm_source=news',
];

// What is asked: Dior's Sauvage Eau de Toilette in the euro's market, by a catalog that
// knows the perfume from its other editions and four houses
const has = (text, word) => text.includes(` ${word} `);
const ask = {
  sold: { house: 'Dior', name: 'Sauvage', version: 'Eau de Toilette' },
  market: 'eu',
  names: (said) => { const text = ` ${normalizeText(said)} `; return has(text, 'sauvage') && !has(text, 'elixir') && !has(text, 'parfum'); },
  knowsHouse: (brand) => ['dior', 'chanel', 'creed', 'maison lagune'].includes(normalizeText(brand)),
  at: AT,
  table: { day: '2026-12-01', perEuro: { EUR: 1, USD: 1.16, GBP: 0.875 } },
};
/** What webPages.ts asks the package of a page: whether it may be read, and the rest asked for */
const robotsDecision = (text, url) => {
  const rules = robotsParser('https://www.parfumerie-lagune.de/robots.txt', text);
  const delay = rules.getCrawlDelay('PriceCheck');
  return [rules.isAllowed(url, 'PriceCheck') === true, delay];
};

// ---------- the same work on the same bytes? ----------

const products = readProducts(page);
const sum = (list, of) => list.reduce((total, one) => total + of(one), 0);
const paths = products.flatMap((product) => product.offers);
console.error(`shop page: ${Buffer.byteLength(page)} bytes; ${products.length} products, ${paths.length} offers, ${sum(paths, (p) => (p.price ? Math.round(p.price.amount * 100) : 0))} cents, ${sum(products, (product) => product.name.length)} code units`);
const judged = judgeProducts(products, PAGE, ask);
console.error(`shop page judged: ${JSON.stringify(judged.offers)}; ${judged.refused.length} refused, unresolved ${judged.unresolved}`);
console.error(`snippets: ${results.size} results, ${tried.length} pages; ${JSON.stringify(snippetOffers(results, tried, ask))}`);
console.error(`robots.txt: ${Buffer.byteLength(robots)} bytes; ${ASKED.map((url) => robotsDecision(robots, url)[0]).join(' ')}; a rest of ${robotsDecision(robots, ASKED[0])[1] ?? 'none'} s`);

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

time('shop page: read products', () => readProducts(page));
time('shop page: judge products', () => judgeProducts(products, PAGE, ask));
time('search results: judge 40 snippets', () => snippetOffers(results, tried, ask));
let calls = 0;
time('robots.txt: read and decide', () => robotsDecision(robots, ASKED[calls++ % ASKED.length]));
if (sink < 0) console.error(sink);
