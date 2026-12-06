'use strict';
// Timings of the TypeScript's name search and statistics (the oracle's dist/) on the inputs
// of benches/search_stats.rs.
//
//   mise exec node@22 -- node tools/bench/search_stats.cjs            the timings
//   mise exec node@22 -- node tools/bench/search_stats.cjs --inputs   write the inputs again
//
// Prints one line per case: name<TAB>ns per call. Before them, on stderr, the size of each
// input and what was read from it: `cargo bench --bench search_stats` prints the same
// lines, which is how the two are known to do the same work on the same bytes.
//
// The inputs are composed here (no page is downloaded) and kept in
// benches/search_stats/inputs.json, which both sides read:
//   answer   the index's answer to a name search: 8 perfumes, each with the fields the
//            reader takes and a few it passes over
//   counts   the index's answer to the statistics' question: perfumes per year (130),
//            wearer and country (120), and the 100 most frequent notes and perfumers
//   years    the first source's page of release years: 130 boxes in the page's own markup
//   first    the first source's counts as they are stored (what `years` and a front page give)
//   hits     a name search's answer as it is stored
//
// Reaches nothing but the oracle's dist/ and node_modules/: the log, the configuration and
// the database (in memory) are stand-ins, and nothing is asked of any source.

const fs = require('node:fs');
const path = require('node:path');

const ORACLE = require('../e2e/lib/common.cjs').oraclePath();
const INPUTS = path.join(__dirname, '..', '..', 'benches', 'search_stats', 'inputs.json');

function replace(file, exports) {
  const id = require.resolve(file);
  require.cache[id] = { id, filename: id, loaded: true, exports, children: [], paths: [] };
}
const quiet = () => {};
replace(`${ORACLE}/dist/utils/logger.js`, { __esModule: true, default: { error: quiet, warn: quiet, info: quiet, debug: quiet } });
replace(`${ORACLE}/dist/config/config.js`, { __esModule: true, default: { scraper: { baseUrl: 'https://www.parfumo.com' }, offers: { homeMarket: 'us', proxies: {} } } });

const Database = require(`${ORACLE}/node_modules/better-sqlite3`);
const mem = new Database(':memory:');
require(`${ORACLE}/dist/database/database.js`).default.db = mem;
require(`${ORACLE}/dist/catalog/catalog.js`).initCatalog();
const { parseHits, search } = require(`${ORACLE}/dist/catalog/nameSearch.js`);
const { parseIndexCounts, parseYears, summary } = require(`${ORACLE}/dist/catalog/stats.js`);

// ---------- the inputs ----------

function compose() {
  const houses = ['Al Ambra', 'Maison Lagune', 'Atelier des Brumes', 'Casa Verano', 'Nordlys', 'Kōdō Tokyo', 'Façonnable', 'Санкт-Петербург'];
  const names = ['Loren', 'Lorena Nuit', 'Eau de Loren', 'Lorenzo Absolu', 'Loren Intense', 'L\'Orénoque', 'Loren pour Homme', 'Lorène 1924'];
  const answer = JSON.stringify({
    results: [{
      hits: names.map((naslov, i) => ({
        naslov, dizajner: houses[i], godina: 2017 + i, id: 91360 + i * 137, slug: `${houses[i].replace(/ /g, '-')}/${naslov.replace(/ /g, '-')}`,
        spol: ['unisex', 'female', 'male'][i % 3], objectID: String(91360 + i * 137), rating: 3.5 + i / 10, rating_rounded: 4,
        thumbnail: `https://fimgs.net/mdimg/perfume-thumbs/375x500.${91360 + i * 137}.jpg`,
        ingredients: { EN: ['Vanilla', 'Musk', 'Bergamot', 'Sandalwood', 'Amber', 'Jasmine'].slice(0, 3 + (i % 4)) }, nosevi: ['Alberto Morillas'],
      })),
      nbHits: 8, page: 0, nbPages: 1, hitsPerPage: 8, exhaustiveNbHits: true, query: 'loren', params: 'query=loren&hitsPerPage=8', processingTimeMS: 1,
    }],
  });

  const perYear = { 0: 26695 };
  for (let year = 1898; year <= 2027; year++) perYear[year] = 3 + ((year * 7919) % 13000);
  const numbered = (word, count, from) => Object.fromEntries(Array.from({ length: count }, (_, i) => [`${word} ${i + 1}`, from - i * 37 - ((i * 13) % 7)]));
  const counts = JSON.stringify({
    results: [
      { hits: [], nbHits: 146318, page: 0, nbPages: 0, hitsPerPage: 0, exhaustiveNbHits: true, facets: { godina: perYear, spol: { unisex: 61002, female: 52311, male: 33005 }, 'designer_meta.country': numbered('Country', 120, 41000) } },
      { hits: [], nbHits: 146318, page: 0, nbPages: 0, hitsPerPage: 0, exhaustiveNbHits: true, facets: { 'ingredients.EN': numbered('Note', 100, 73159), nosevi: numbered('Perfumer', 100, 5620) } },
    ],
  });

  const box = (year, perfumes) => `<a href="https://www.parfumo.com/Release_Years/${year}" class="year_toggle rounded">
	<span class="text-lg mt-0-5 block">${year}</span>
	<span class="block text-2xs leading-6 lightgrey upper">
		${perfumes} ${perfumes === 1 ? 'Perfume' : 'Perfumes'} <i class="fa fa-angle-right" aria-hidden="true"></i>
	</span>
</a>`;
  const boxes = [];
  for (let year = 2026; year >= 1897; year--) boxes.push(box(year, 1 + ((year * 104729) % 13240)));
  const years = `<!DOCTYPE html><html><head><title>Years of Release - Perfumes</title></head><body><nav class="years-boxes mt-1 mb-1">
${boxes.join('\n')}
</nav><div class="lightgrey upper pb-1">Popular from this era</div>
<span class="release_year"><a href="https://www.parfumo.com/Release_Years/1999">(1999)</a></span></body></html>`;

  const first = JSON.stringify({ perfumes: 240056, brands: 15071, years: parseYears(years) });
  const hits = JSON.stringify(parseHits(answer));
  return { answer, counts, years, first, hits };
}

if (process.argv.includes('--inputs')) {
  fs.mkdirSync(path.dirname(INPUTS), { recursive: true });
  fs.writeFileSync(INPUTS, `${JSON.stringify(compose(), null, 1)}\n`);
  console.error(`wrote ${INPUTS}`);
  process.exit(0);
}
const inputs = JSON.parse(fs.readFileSync(INPUTS, 'utf8'));

// What is stored: a search's answer, and both sources' counts
const now = Math.floor(Date.now() / 1000);
mem.prepare('INSERT INTO name_search (query, hits) VALUES (?, ?)').run('loren', inputs.hits);
mem.prepare('INSERT INTO source_counts (source, data, fetched_at) VALUES (?, ?, ?)').run('first', inputs.first, now);
mem.prepare('INSERT INTO source_counts (source, data, fetched_at) VALUES (?, ?, ?)').run('second', JSON.stringify(parseIndexCounts(inputs.counts)), now);

// ---------- timing ----------

let sink = 0;
/** Time `fn`, which answers at once or with a promise (`waited`). */
async function time(name, fn, waited = false) {
  // Warm up for a second, then thirty batches of about a tenth of a second: the median batch
  const call = waited ? async () => { sink += (await fn()) ? 1 : 0; } : () => { sink += fn() ? 1 : 0; };
  let calls = 0;
  const start = performance.now();
  while (performance.now() - start < 1000 || calls < 5) {
    if (waited) await call(); else call();
    calls++;
  }
  const batch = Math.max(1, Math.round(100 / ((performance.now() - start) / calls)));
  const samples = [];
  for (let i = 0; i < 30; i++) {
    const from = process.hrtime.bigint();
    if (waited) for (let j = 0; j < batch; j++) await call();
    else for (let j = 0; j < batch; j++) call();
    samples.push(Number(process.hrtime.bigint() - from) / batch);
  }
  samples.sort((a, b) => a - b);
  console.log(`${name}\t${Math.round(samples[samples.length >> 1])}`);
}

(async () => {
  // ---------- the same work on the same bytes? ----------
  const sum = (list, of) => list.reduce((total, one) => total + of(one), 0);
  const found = parseHits(inputs.answer);
  console.error(`index answer: ${Buffer.byteLength(inputs.answer)} bytes; ${found.length} perfumes, ${sum(found, (hit) => hit.brand.length + hit.name.length + (hit.slug ?? '').length)} code units, ${sum(found, (hit) => (hit.sid ?? 0) + (hit.year ?? 0))} in numbers`);
  const kept = await search('loren', 'waiting');
  console.error(`stored answer: ${Buffer.byteLength(inputs.hits)} bytes; ${JSON.stringify(kept) === inputs.hits ? 'read back as it was stored' : 'READ BACK DIFFERENTLY'}`);
  const counted = JSON.stringify(parseIndexCounts(inputs.counts));
  console.error(`index counts: ${Buffer.byteLength(inputs.counts)} bytes; ${counted.length} code units stored, ${sum(counted.match(/\d+/g), Number)} in numbers`);
  const perYear = parseYears(inputs.years);
  console.error(`page of years: ${Buffer.byteLength(inputs.years)} bytes; ${Object.keys(perYear).length} years, ${sum(Object.values(perYear), Number)} perfumes`);
  const whole = JSON.stringify(summary());
  console.error(`summary: ${whole.length} code units, ${sum(whole.replace(/"asOf":"[^"]*"/, '').match(/\d+/g), Number)} in numbers`);

  await time('index answer of 8 perfumes: read', () => parseHits(inputs.answer));
  // (The TypeScript answers with a promise, which is waited for: that is what a caller does)
  await time('stored search answer: found', () => search('loren', 'waiting'), true);
  await time('index counts: read', () => parseIndexCounts(inputs.counts));
  await time('page of release years: read', () => parseYears(inputs.years));
  await time('summary: made from the store', () => summary());
  if (sink < 0) console.error(sink);
})();
