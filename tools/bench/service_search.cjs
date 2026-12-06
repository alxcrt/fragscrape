'use strict';
// Timings of the TypeScript's suggestions and batch records answered from the store (the
// oracle's dist/), on the catalogue of benches/service_search.rs.
//
//   mise exec node@22 -- node tools/bench/service_search.cjs
//
// Prints one line per case: name<TAB>ns per call. Before them, on stderr, what each case
// answers: `cargo bench --bench service_search` prints the same lines, which is how the two
// are known to do the same work on the same catalogue.
//
// The catalogue is made up here and there in the same way: 6,000 perfumes of 40 houses,
// each with a photo, a year, a wearer, a rating and votes as a listing gives them, and the
// pages of the first 200 stored with their notes. Every case is answered by the store
// alone: a request to a source ends the run.
//
// Reaches nothing but the oracle's dist/ and node_modules/: the log, the configuration, the
// transport and the database (in memory) are stand-ins.

const ORACLE = require('../e2e/lib/common.cjs').oraclePath();
const FIRST = 'https://www.parfumo.com';
const BASE = 'https://h';

function replace(file, exports) {
  const id = require.resolve(file);
  require.cache[id] = { id, filename: id, loaded: true, exports, children: [], paths: [] };
}
const quiet = () => {};
replace(`${ORACLE}/dist/utils/logger.js`, { __esModule: true, default: { error: quiet, warn: quiet, info: quiet, debug: quiet } });
replace(`${ORACLE}/dist/config/config.js`, { __esModule: true, default: { scraper: { baseUrl: FIRST }, offers: { homeMarket: 'us', proxies: {} } } });

const Database = require(`${ORACLE}/node_modules/better-sqlite3`);
const mem = new Database(':memory:');
const database = require(`${ORACLE}/dist/database/database.js`).default;
database.db = mem;
database.createTables();
const catalog = require(`${ORACLE}/dist/catalog/catalog.js`);
catalog.initCatalog();
const { transport } = require(`${ORACLE}/dist/catalog/upstream.js`);
transport.get = async (url) => {
  console.error(`a source was asked (${url}): the case is not answered by the store`);
  process.exit(1);
};
const service = require(`${ORACLE}/dist/catalog/service.js`);

// ---------- the catalogue ----------

const ROWS = 6000;
const STORED = 200;
const HOUSE_FIRST = ['Maison', 'Atelier', 'Casa', 'Nordlys', 'Officine', 'Parfums', 'Studio', 'Villa'];
const HOUSE_SECOND = ['Lagune', 'Brumes', 'Verano', 'Kyoto', 'Santal'];
const FIRST_WORD = ['Ambre', 'Bois', 'Cuir', 'Datura', 'Encens', 'Figue', 'Gardenia', 'Herbe', 'Iris', 'Jasmin', 'Khol', 'Lavande', 'Musc', 'Neroli', 'Oud',
  'Patchouli', 'Quinquina', 'Rose', 'Safran', 'Tabac', 'Ume', 'Vetiver', 'Wasabi', 'Ylang', 'Zeste'];
const SECOND_WORD = ['Nocturne', 'Solaire', 'Sauvage', 'Imperial', 'Royal', 'Intense', 'Absolu', 'Noir', 'Blanc', 'Rouge', 'Secret', 'Eternel', 'Fatal', 'Precieux',
  'Sacre', 'Divin', 'Lunaire', 'Boreal', 'Marin', 'Fauve'];
const THIRD_WORD = ['', 'Extrait', 'Elixir', 'Legere', 'Sport', 'Collector', 'Privee', 'Vintage', 'Cologne', 'Fraiche', 'Nuit', 'Aube'];
const NOTES = ['Bergamot', 'Lemon', 'Pink Pepper', 'Cardamom', 'Lavender', 'Neroli', 'Jasmine', 'Rose', 'Iris', 'Violet', 'Geranium', 'Nutmeg', 'Cinnamon', 'Saffron',
  'Vetiver', 'Cedar', 'Sandalwood', 'Patchouli', 'Amber', 'Vanilla', 'Tonka Bean', 'Musk', 'Oud', 'Leather', 'Incense', 'Benzoin', 'Labdanum', 'Oakmoss', 'Tobacco', 'Myrrh'];

const slug = (text) => text.replace(/ /g, '-');
function perfume(i) {
  const house = (i * 7) % 40;
  const brand = `${HOUSE_FIRST[house % 8]} ${HOUSE_SECOND[Math.floor(house / 8)]}`;
  const third = THIRD_WORD[Math.floor(i / 500)];
  const name = `${FIRST_WORD[i % 25]} ${SECOND_WORD[Math.floor(i / 25) % 20]}${third ? ` ${third}` : ''}`;
  const mediaKey = i.toString(16).padStart(6, '0');
  return {
    path: `${slug(brand)}/${slug(name)}`, mediaKey, image: `perfumes/${mediaKey.slice(0, 2)}/${mediaKey}_${slug(name).toLowerCase()}_1200.jpg`,
    name, brand, variant: null, year: 1990 + (i % 35), gender: ['male', 'female', 'unisex'][i % 3], rating: 6 + (i % 30) / 10, votes: 10 + ((i * 37) % 5000),
  };
}
const notes = (i, from) => JSON.stringify([0, 1, 2].map((k) => NOTES[(i * 3 + from + k * 7) % 30]));

mem.exec('BEGIN');
const page = mem.prepare(`INSERT INTO perfumes (brand, name, year, url, gender, notes_top, notes_heart, notes_base, accords, rating, total_ratings, scraped_at)
  VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, datetime('now'))`);
for (let i = 0; i < ROWS; i++) {
  const item = perfume(i);
  catalog.upsertItem(item);
  if (i < STORED) page.run(item.brand, item.name, item.year, `${FIRST}/Perfumes/${item.path}`, item.gender, notes(i, 0), notes(i, 10), notes(i, 20), '["Woody","Spicy"]', item.rating, item.votes);
}
mem.exec('COMMIT');

/** Fifty of the perfumes whose pages are stored, as a list on a screen asks for them. */
const FIFTY = Array.from({ length: 50 }, (_, k) => 1 + k * 4);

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
  // ---------- the same work on the same catalogue? ----------
  const stored = mem.prepare('SELECT COUNT(*) AS n FROM perfumes').get().n;
  console.error(`catalogue: ${mem.prepare('SELECT COUNT(*) AS n FROM catalog').get().n} perfumes, ${stored} with their pages stored`);
  const suggested = async (label, q, brand) => {
    const list = await service.autocomplete(q, 8, brand);
    console.error(`${label}: ids ${JSON.stringify(list.map((found) => found.row.id))}, scores ${JSON.stringify(list.map((found) => found.score))}`);
  };
  await suggested('a word of many names', 'ambre');
  await suggested('a name and its house', 'ambre nocturne maison lagune');
  await suggested('a word within a house', 'ambre', 'Maison Lagune');
  const records = (label, withNotes) => {
    const { items, pending } = service.batch(FIFTY, BASE, withNotes);
    const units = items.reduce((sum, item) => sum + item.name.length + item.brand.length + (item.image ?? '').length + (item.imageTrimmed ?? '').length, 0);
    const listed = items.reduce((sum, item) => sum + (item.notes ? item.notes.top.length + item.notes.heart.length + item.notes.base.length : 0), 0);
    console.error(`${label}: ${items.length} records, ${units} code units, ${listed} notes, ${pending ? 'some pending' : 'none pending'}`);
  };
  records('fifty records', false);
  records('fifty records with their notes', true);

  // (The TypeScript answers a suggestion with a promise, which is waited for: that is what a caller does)
  await time('suggestions: a word of many names', () => service.autocomplete('ambre', 8), true);
  await time('suggestions: a name and its house', () => service.autocomplete('ambre nocturne maison lagune', 8), true);
  await time('suggestions: a word within a house', () => service.autocomplete('ambre', 8, 'Maison Lagune'), true);
  await time('fifty records', () => service.batch(FIFTY, BASE, false));
  await time('fifty records with their notes', () => service.batch(FIFTY, BASE, true));
  if (sink < 0) console.error(sink);
  process.exit(0);
})();
