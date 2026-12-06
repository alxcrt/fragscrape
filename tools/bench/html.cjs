'use strict';
// Timings of the TypeScript (the oracle's dist/, with cheerio and htmlparser2) on the inputs
// of benches/html.rs.
//
//   mise exec node@22 -- node tools/bench/html.cjs
//
// Prints one line per case: name<TAB>ns per call. Before them, on stderr, the size of each
// input and what was read from it: `cargo bench --bench html` prints the same lines, which
// is how the two are known to do the same work on the same bytes.
//
// The inputs are built here and there by the same rule from the same files: the corpus's
// full perfume page with 180 reviews before its </main>, a house's listing of 1500 cards,
// a page of the second source with 5000 perfumes (benches/html/*.html, "{n}" replaced by
// the number of the copy).

const fs = require('node:fs');
const path = require('node:path');

const ORACLE = require('../e2e/lib/common.cjs').oraclePath();
const ROOT = path.join(__dirname, '..', '..');

// The oracle's logger and configuration are replaced: nothing is written, no .env is read
function replace(file, exports) {
  const id = require.resolve(file);
  require.cache[id] = { id, filename: id, loaded: true, exports, children: [], paths: [] };
}
const quiet = () => {};
replace(`${ORACLE}/dist/utils/logger.js`, { __esModule: true, default: { error: quiet, warn: quiet, info: quiet, debug: quiet } });
replace(`${ORACLE}/dist/config/config.js`, { __esModule: true, default: { scraper: { baseUrl: 'https://www.parfumo.com' } } });

const cheerio = require(`${ORACLE}/node_modules/cheerio`);
const { Parser } = require(`${ORACLE}/node_modules/htmlparser2`);
const { HtmlExtractor } = require(`${ORACLE}/dist/scrapers/HtmlExtractor.js`);
const scraper = require(`${ORACLE}/dist/scrapers/parfumoScraper.js`).default;

// ---------- the inputs ----------

const copies = (name, count) => {
  const block = fs.readFileSync(path.join(ROOT, 'benches', 'html', `${name}.html`), 'utf8');
  return Array.from({ length: count }, (_, n) => block.replaceAll('{n}', String(n))).join('');
};
const PERFUME_URL = 'https://www.parfumo.com/Perfumes/Dior/Sauvage_Eau_de_Parfum_2018';
const perfumePage = fs
  .readFileSync(path.join(ROOT, 'tests', 'golden', 'scrapers', 'pages', 'full-men-pyramid.html'), 'utf8')
  .replace('</main>', `<section class="reviews">${copies('review', 180)}</section>\n</main>`);
const listing = `<!DOCTYPE html><html><head><title>Maison Lagune » Fragrances, Reviews and Information</title></head><body><div class="pgrid">${copies('card', 1500)}</div></body></html>`;
const designer = `<!DOCTYPE html><html><head><title>Dior perfumes and colognes</title></head><body><div class="grid-x">${copies('designer', 5000)}</div></body></html>`;

// ---------- what is timed ----------

/** The cards of a listing, read with the calls src/catalog/source.ts makes */
function readListing($) {
  let cards = 0;
  let units = 0;
  $('.pgrid .col, .pgrid-small .col').each((_, el) => {
    const $el = $(el);
    const $link = $el.find('.name > a[href*="/Perfumes/"]').first();
    const href = $link.attr('href');
    if (!href) return;
    const variant = $link.find('.label_a').text().trim();
    const $name = $link.clone();
    $name.find('span').remove();
    const name = $name.text().trim();
    const brand = $el.find('.brand a[href*="/Perfumes/"]').first().text().trim();
    const src = $el.find('.image img').attr('src') ?? '';
    const icons = $el.find('.name i.fa').map((_, i) => $(i).attr('class') ?? '').get().join(' ');
    const $score = $el.find('.av_scent').first().clone();
    const votes = $score.find('.tv').text();
    $score.find('.tv').remove();
    const rating = $score.text();
    const year = $el.find('.release_year').text();
    cards++;
    units += href.length + variant.length + name.length + brand.length + src.length + icons.length + votes.length + rating.length + year.length;
  });
  return [cards, units];
}

/** The links to perfumes of a page of the second source, read as src/catalog/second.ts reads them */
function readDesigner(html) {
  let links = 0;
  let units = 0;
  const parser = new Parser({
    onopentag(tag, attrs) {
      if (tag === 'a' && attrs.title !== undefined && attrs.href?.startsWith('/perfume/')) {
        links++;
        units += attrs.title.length + attrs.href.length;
      }
    },
  });
  parser.end(html);
  return [links, units];
}

const extractor = new HtmlExtractor();
const $perfume = cheerio.load(perfumePage);
const $listing = cheerio.load(listing);

// ---------- the same work on the same bytes? ----------

const perfume = scraper.parseDetailsHtml(perfumePage, PERFUME_URL);
console.error(`perfume page: ${Buffer.byteLength(perfumePage)} bytes; ${perfume.name} by ${perfume.brand}, rated ${perfume.rating} by ${perfume.totalRatings}, ${perfume.similarFragrances.length} similar`);
console.error(`listing: ${Buffer.byteLength(listing)} bytes; ${readListing($listing).join(' cards, ')} code units`);
console.error(`designer page: ${Buffer.byteLength(designer)} bytes; ${readDesigner(designer).join(' links, ')} code units`);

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

time('perfume page: parse and read', () => scraper.parseDetailsHtml(perfumePage, PERFUME_URL));
time('perfume page: parse', () => cheerio.load(perfumePage));
time('perfume page: read ratings', () => extractor.extractAllRatings($perfume));
time('listing: parse', () => cheerio.load(listing));
time('listing: select and text', () => readListing($listing));
time('designer page: start tags', () => readDesigner(designer));
if (sink < 0) console.error(sink);
