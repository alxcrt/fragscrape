'use strict';
// Golden data for the search and details of the service (src/catalog/service/{search, pages,
// details, batch, lists}.rs): what the TypeScript's service.ts asks, answers and stores.
//
//   LC_ALL=en_US.UTF-8 mise exec node@22 -- node tools/golden/service_search.cjs
//
// Writes tests/golden/service_search/scenarios.json: { pages, scenarios }. The same steps
// are played against the TypeScript here and against Rust in
// src/catalog/service/replay_test.rs, and the answers, every request made (address, headers,
// body), what was logged and the rows left in the store are compared.
//
// It plays on the stage of tools/golden/index-stage.cjs (the name search's): the transport,
// the log, the configuration, the clock (it stands at T0 and moves only with a `wait`) and
// the database (in memory) are stand-ins, and nothing reaches the network. The first
// source's perfume pages are the composed ones of tests/golden/scrapers/pages/ and the
// Jest tests' own; the second source's is benches/sources/detail.html.
//
// A scenario is { name, steps, output }; `output` is { steps: [what each step answered],
// asked, logged, rows }. One marked `anyOrder` has several calls with requests of their own
// under way at once: its requests and its log are compared whatever their order. Steps ({ op, ... }), beside the stage's `serve`, `sql`, `spend`,
// `forget`, `wait`, `settle`, `switch` (before each of which, and before every other step
// that asks the service nothing, what is under way goes as far as it can):
//   serve { routes }        as the stage's, and a route marked `once` answers one request (the next one of that
//                           address takes the route after it)
//   item { key, item }      a perfume as a listing gives it, called `key` from here on
//   suggest { q, limit, brand }, autocomplete { .. }, match { text, limit }
//   detail { row | id }, batch { rows, withNotes }, brand { name, page },
//   rankings { category, page, production, edition, urgency }
//                           one call, waited for. A perfume is named by its key (`row`) or its number (`id`)
//   together { calls }      several begun in a row ({ fn, ... }), then all waited for
//   idle                    every reading of a perfume page under way comes to its end
//   forgetFakePages, forgetReadAhead
//   dump                    the rows

const fs = require('node:fs');
const path = require('node:path');

const stage = require('./index-stage.cjs');

const { ORACLE, ROOT, FIRST, SEARCH_PAGE, T0, DAY, mem, catalog, state, tick, pass, serve, sql, index, keyFor, searchPage } = stage;
const { SourceBusyError } = require(`${ORACLE}/dist/catalog/upstream.js`);
const database = require(`${ORACLE}/dist/database/database.js`).default;
database.createTables();
const service = require(`${ORACLE}/dist/catalog/service.js`);

const { transport } = require(`${ORACLE}/dist/catalog/upstream.js`);

const GOLDEN = path.join(ROOT, 'tests', 'golden', 'service_search');
const BASE = 'https://h';
const SECOND = 'https://www.fragrantica.com';

// ---------- the stage, as far as the service adds to it ----------

/** The route a request takes: a page by its address, a question to the index by what it asks. A route marked `once` answers one request. */
function routeFor(url, request) {
  let query;
  if (url.startsWith(`${stage.INDEX}/`)) {
    try { query = JSON.parse(request.body).requests[0].query; } catch { /* not a question */ }
  }
  const at = state.routes.findIndex((route) => (url.startsWith(`${stage.INDEX}/`) ? route.index && (route.query === undefined || route.query === query) : route.url === url));
  if (at < 0) return undefined;
  const route = state.routes[at];
  if (route.once) state.routes.splice(at, 1);
  return route;
}

transport.get = async (url, request) => {
  state.asked.push(stage.sent(url, request));
  const route = routeFor(url, request);
  if (route?.delayMs) await pass(route.delayMs);
  if (route?.fail) throw new Error(route.fail);
  const body = route?.body ?? (route?.page !== undefined ? state.pages[route.page] : route?.hits !== undefined ? stage.answer(route.hits) : '');
  return { status: route?.status ?? 404, body, redirect: route?.redirect ?? '' };
};

const TABLES = ['perfumes', 'live_queries', 'list_cache', 'first_missing', 'second_brand', 'second_link', 'second_detail'];
function reset() {
  stage.reset();
  for (const table of TABLES) mem.prepare(`DELETE FROM ${table}`).run();
  mem.prepare("DELETE FROM sqlite_sequence WHERE name = 'perfumes'").run();
  service.forgetFakePages();
  service.forgetReadAhead();
}

/** The same queries are in the Rust test (src/catalog/service/replay_test.rs). */
const DUMP = {
  catalog: 'SELECT id, path, media_key, image, name, brand, variant, year, gender, rating, votes, similar, notes_estimated, barcode, search_text FROM catalog ORDER BY id',
  missing: 'SELECT id FROM first_missing ORDER BY id',
  perfumes: `SELECT url, brand, name, year, image_url, concentration, gender, description, notes_top, notes_heart, notes_base, accords, rating, total_ratings,
    longevity, sillage, bottle, price_value, rank, rank_category, perfumer, production_status, similar_fragrances FROM perfumes ORDER BY url`,
  queries: 'SELECT query, result_count FROM live_queries ORDER BY query',
  lists: 'SELECT key, ids FROM list_cache ORDER BY key',
  links: 'SELECT id, sid, path FROM second_link ORDER BY id',
  details: 'SELECT id, data FROM second_detail ORDER BY id',
  brands: 'SELECT key, entries, failed FROM second_brand ORDER BY key',
  searches: 'SELECT query, hits FROM name_search ORDER BY query',
  requests: 'SELECT source, COUNT(*) AS n FROM upstream_requests GROUP BY source ORDER BY source',
  state: 'SELECT key, value FROM upstream_state ORDER BY key',
};
const dump = () => Object.fromEntries(Object.entries(DUMP).map(([name, query]) => [name, mem.prepare(query).all()]));

const settled = (promise) => promise.then(
  (value) => ({ value: value === undefined ? null : value }),
  (err) => (err instanceof SourceBusyError ? { busy: true } : { error: err.message, status: err.statusCode ?? null }),
);
const ranked = (list) => list.map(({ row, score, houseOnly }) => ({ id: row.id, name: row.name, score, houseOnly }));
const listed = (rows) => rows.map((row) => ({ id: row.id, name: row.name }));
const idOf = (call, ids) => (call.row === undefined ? call.id : ids[call.row]);

/** Begin one of the service's functions: at once, as its caller would. A promise of what it answers. */
function begin(call, ids) {
  try {
    switch (call.fn) {
      case 'suggest': return settled(service.suggest(call.q, call.limit, call.brand).then((found) => ({ ranked: ranked(found.ranked), complete: found.complete })));
      case 'autocomplete': return settled(service.autocomplete(call.q, call.limit, call.brand).then(ranked));
      case 'match': return settled(service.match(call.text, call.limit).then(ranked));
      case 'detail': return settled(service.detail(idOf(call, ids), BASE));
      case 'brand': return settled(service.brand(call.name, call.page).then(listed));
      case 'rankings': return settled(service.rankings(call.category, call.page, call.production, call.edition, call.urgency).then(listed));
      default: throw new Error(`no function ${call.fn}`);
    }
  } catch (err) {
    return Promise.resolve({ error: err.message, status: err.statusCode ?? null });
  }
}

const CALLS = ['suggest', 'autocomplete', 'match', 'detail', 'brand', 'rankings'];

/** The steps that ask the service something. Every other step changes the stage or looks at the store. */
const ASKS = ['suggest', 'autocomplete', 'match', 'detail', 'brand', 'rankings', 'batch', 'together'];

async function run(step, ids) {
  // What is under way goes as far as it can before the stage changes or the store is looked at: a request that
  // was begun has been counted and answered, as it has between two calls of people. (How far it got at the very
  // moment a call answered is the order of microtasks here and of polls in Rust, and no behaviour of either.)
  if (!ASKS.includes(step.op)) await tick();
  switch (step.op) {
    case 'serve': state.routes = step.routes.map((route) => ({ ...route })); return null;
    case 'sql': mem.prepare(step.sql).run(...(step.params ?? []).map((param) => (param !== null && typeof param === 'object' ? ids[param.id] : param))); return null;
    case 'spend': {
      const made = mem.prepare('INSERT INTO upstream_requests (source, at) VALUES (?, ?)');
      for (let i = 0; i < step.count; i++) made.run(step.source, stage.now() - (step.ago ?? 0));
      return null;
    }
    case 'forget': mem.prepare('DELETE FROM upstream_requests').run(); return null;
    case 'wait': await pass(step.ms); await tick(); return null;
    case 'settle': await tick(); return null;
    case 'switch':
      for (const name of ['SECOND_SOURCE', 'NAME_SEARCH']) {
        if (step.off.includes(name)) process.env[name] = 'false';
        else delete process.env[name];
      }
      return null;
    case 'item': ids[step.key] = catalog.upsertItem(step.item); return ids[step.key];
    case 'batch': {
      try {
        return { value: service.batch(step.rows.map((row) => (typeof row === 'number' ? row : ids[row])), BASE, step.withNotes) };
      } catch (err) {
        return { error: err.message, status: err.statusCode ?? null };
      }
    }
    case 'together': return Promise.all(step.calls.map((call) => begin(call, ids)));
    case 'idle': await tick(); await service.detailsIdle(); await tick(); return null;
    case 'forgetFakePages': service.forgetFakePages(); return null;
    case 'forgetReadAhead': service.forgetReadAhead(); return null;
    case 'dump': return dump();
    default:
      if (CALLS.includes(step.op)) return begin({ ...step, fn: step.op }, ids);
      throw new Error(`no step ${step.op}`);
  }
}

const SCENARIOS = [];
const scenario = (name, steps, more = {}) => SCENARIOS.push({ name, steps: steps.flat(), ...more });

async function play(pages) {
  const out = [];
  for (const { name, steps, anyOrder } of SCENARIOS) {
    reset();
    state.pages = pages;
    const ids = {};
    const answers = [];
    for (const step of steps) {
      let answered;
      try {
        answered = await run(step, ids);
      } catch (err) {
        answered = { error: err.message, status: err.statusCode ?? null };
      }
      answers.push(answered === undefined ? null : answered);
    }
    // Whatever was left running comes to its end
    await tick();
    await service.detailsIdle();
    await pass(150);
    await tick();
    out.push({ name, ...(anyOrder ? { anyOrder } : {}), steps, output: { steps: JSON.parse(JSON.stringify(answers)), asked: state.asked, logged: stage.logged().slice(), rows: dump() } });
  }
  reset();
  return out;
}

// ---------- what scenarios are made of ----------

const slugOf = (text) => text.normalize('NFKD').replace(/[^A-Za-z0-9]+/g, '-').replace(/^-|-$/g, '');
const photo = (name, brand, media) => `https://media.parfumo.com/perfumes/${media.slice(0, 2)}/${media}_${slugOf(`${name} ${brand}`).toLowerCase()}_1200.jpg`;
/** A result card of the first source, with the photo named as that source names photos (the Jest tests'). */
const card = (pathOf, name, brand, media, year = 2022, variant = '') => `<div class="pgrid"><div class="col">
    <div class="image"><a href="${FIRST}/Perfumes/${pathOf}"><img src="${photo(name, brand, media)}" alt=""></a></div>
    <div class="name"><a href="${FIRST}/Perfumes/${pathOf}">${name}${variant ? ` <span class="label_a">${variant}</span>` : ''}</a>
      <span class="brand"> - <a href="${FIRST}/Perfumes/${pathOf.split('/')[0]}">${brand}</a> <span class="release_year"><a>(${year})</a></span></span></div>
    <div class="av av_scent"> 7.8<span class="tv"><i class="fa fa-user"></i> 48</span></div></div></div>`;
/** A perfume's page at the first source with nothing but its name, house and photo (the Jest tests'). */
const plainPage = (name, brand, media, more = '') => `<html><head><title>${name} by ${brand}</title></head><body><div itemscope itemtype="https://schema.org/Product">
    <h1 class="p_name_h1" itemprop="name">${name} <span itemprop="brand"><span itemprop="name">${brand}</span></span></h1>
    <a class="p_img"><img class="p-main-img" itemprop="image" src="${photo(name, brand, media)}?width=720&aspect_ratio=1:1"></a>
    ${more}</div></body></html>`;
/** An answer of the name search, as the index gives it. */
const hit = (id, naslov, dizajner, godina, spol = 'unisex') => ({ naslov, dizajner, ...(godina ? { godina } : {}), id, slug: `${slugOf(dizajner)}/${slugOf(naslov)}`, spol });
/** A listing of a house at the second source: [name, number, year?, wearer?] each. */
const secondListing = (house, perfumes) => perfumes
  .map(([name, sid, year = 2020, wearer = 'unisex']) => `<a href="/perfume/${house}/${name.replace(/[^A-Za-z0-9]+/g, '-')}-${sid}.html" title="${house.replace(/-/g, ' ')} ${name} ${wearer} ${year}">x</a>`)
  .join('\n');

const PAGES = {
  search: searchPage(keyFor(T0 / 1000 + 20 * DAY, 'k')),
  sauvage: fs.readFileSync(path.join(ROOT, 'tests/golden/scrapers/pages/full-men-pyramid.html'), 'utf8'),
  encre: fs.readFileSync(path.join(ROOT, 'tests/golden/scrapers/pages/full-unisex-no-pyramid.html'), 'utf8'),
  brume: fs.readFileSync(path.join(ROOT, 'benches/sources/detail.html'), 'utf8'),
  empty: '<html></html>',
};
/** A page kept under `name`, composed here. */
const kept = (name, html) => { PAGES[name] = html; return name; };

const ok = (url, page) => ({ url, status: 200, page });
/** The route answers one request only. */
const once = (route) => ({ ...route, once: true });
const status = (url, code, body = '') => ({ url, status: code, body });
const searchKey = () => ok(SEARCH_PAGE, 'search');
/** What the first source's search lists for a phrase. */
const lists = (phrase, page) => ok(`${FIRST}/s_perfumes_x.php?in=1&order=&filter=${encodeURIComponent(phrase)}`, page);
const housePage = (slug, page, nth = 1) => ok(`${FIRST}/Perfumes/${slug}?page=${nth}`, page);
const perfumeAt = (pathOf, page) => ok(`${FIRST}/Perfumes/${pathOf}`, page);
const rankingAt = (params, page) => ok(`${FIRST}/s_perfumes_x.php?in=1&${params}&o=nr_desc`, page);
const designers = (house, page) => ok(`${SECOND}/designers/${house}.html`, page);
const secondPage = (pathOf, page) => ok(`${SECOND}${pathOf}`, page);
const answers = (query, hits) => index({ query, hits });

const item = (key, pathOf, name, brand, over = {}) => ({
  op: 'item', key,
  item: { path: pathOf, mediaKey: null, image: null, name, brand, variant: null, year: null, gender: null, rating: null, votes: 10, ...over },
});
/** A perfume as a listing shows it, with its photo. */
const shown = (key, pathOf, name, brand, media, over = {}) => item(key, pathOf, name, brand, {
  mediaKey: media, image: `perfumes/${media.slice(0, 2)}/${media}_${slugOf(`${name} ${brand}`).toLowerCase()}_1200.jpg`, year: 2018, gender: 'male', rating: 8.1, votes: 21543, ...over,
});
const suggest = (q, limit = 8, brand) => ({ op: 'suggest', q, limit, ...(brand === undefined ? {} : { brand }) });
const autocomplete = (q, limit = 8, brand) => ({ op: 'autocomplete', q, limit, ...(brand === undefined ? {} : { brand }) });
const match = (text, limit = 5) => ({ op: 'match', text, limit });
const detail = (row) => (typeof row === 'number' ? { op: 'detail', id: row } : { op: 'detail', row });
const batch = (rows, withNotes = true) => ({ op: 'batch', rows, withNotes });
const brand = (name, page = 1) => ({ op: 'brand', name, page });
const rankings = (category, page = 1, production = 'all', edition = 'all', urgency = 'waiting') => ({ op: 'rankings', category, page, production, edition, urgency });
const together = (...calls) => ({ op: 'together', calls: calls.map(({ op, ...rest }) => ({ fn: op, ...rest })) });
const spent = (source, count, ago = 0) => ({ op: 'spend', source, count, ago });
const op = (name, more = {}) => ({ op: name, ...more });
const idle = op('idle');
const DUMPED = op('dump');
const off = (...names) => op('switch', { off: names });

// ---------- while typing ----------

const VELOURS = [
  item('noir', 'maison-x/velours-noir', 'Velours Noir', 'Maison X', { votes: 900 }),
  item('blanc', 'maison-x/velours-blanc', 'Velours Blanc', 'Maison X', { votes: 300 }),
  item('rouge', 'maison-x/velours-rouge', 'Velours Rouge', 'Maison X', { votes: 100, variant: 'Extrait' }),
  item('autre', 'autre-maison/velours-noir', 'Velours Noir', 'Autre Maison', { votes: 50, year: 2015 }),
  item('santal', 'maison-x/santal-doux', 'Santal Doux', 'Maison X', { votes: 700, year: 2019, gender: 'female', rating: 8.2 }),
];

scenario('typing: the catalog answers by itself; a text too short to ask about; a house to keep to; no list at all', [
  VELOURS,
  serve(searchKey(), answers('velours', [hit(501, 'Velours Vert', 'Maison X', 2021)])),
  suggest('velours', 3), suggest('velours noir', 1), suggest('ve', 8), suggest('', 8), suggest('!!', 8),
  suggest('velours', 2, 'Maison X'), suggest('velours', 8, 'maison'), suggest('velours', 8, ''), suggest('santal', 8, 'Autre Maison'),
  autocomplete('velours noir maison x', 8), autocomplete('VELOURS  NOIR', 2),
  suggest('ve', 0),
  DUMPED,
]);

scenario('typing: what the name search answers is in the catalog a moment later, each perfume once', [
  VELOURS,
  item('another', 'quarzo/another', 'Another One', 'Quarzo'),
  serve(searchKey(),
    answers('nerium', [hit(701, 'Nerium', 'Quarzo Perfumes', 2020), hit(702, 'Nerium Oleander', 'Atelier Unique'), hit(703, 'Velours Noir', 'Maison X'), hit(704, 'Velours Noir Hair Mist', 'Maison X')]),
    answers('velours noi', [hit(703, 'Velours Noir', 'Maison X'), hit(705, 'Velours Noir', 'Autre Maison', 2015), hit(706, 'Velours Noir', 'Autre Maison', 1999), hit(707, 'Velours Noisette', 'Maison X', 2023, 'female')])),
  suggest('nerium'), DUMPED,
  // Asked again: the answer is stored, and every perfume it names has its entry
  suggest('nerium'), suggest('nerium', 2), suggest('nerium', 8, 'Quarzo'),
  suggest('velours noi'), suggest('velours noi', 3),
  DUMPED,
]);

scenario('typing: a typo the search reads, and its first answers offered on its word alone', [
  item('other', 'maison-lagune/other-one', 'Other One', 'Maison Lagune'),
  serve(searchKey(), answers('vantex', [hit(801, 'Vanextasy', 'Maison Lagune – Officine Profumi', 2021), hit(802, 'Vanille Extase', 'Atelier Unique'), hit(803, 'Vent d\'Est', 'Maison Lagune'), hit(804, 'Quite Another', 'House Four'), hit(805, 'Vantexa', 'House Five')])),
  suggest('vantex'), suggest('vantex', 2), suggest('vantex', 8, 'Maison Lagune'),
  DUMPED,
]);

scenario('typing: the search has no key, so the first source is searched for the phrase and then for its longest word', [
  serve(lists('sauvage', kept('sauvage cards', card('dior/sauvage', 'Sauvage', 'Dior', 'aa1101', 2015) + card('dior/sauvage-elixir', 'Sauvage Elixir', 'Dior', 'aa1102', 2021)))),
  suggest('ambre sauvage'),
  // Both phrases are remembered: nothing is asked for them again
  suggest('ambre sauvage'), suggest('sauvage ambre'),
  // A phrase of one word has no longer word to go on with; nor has one whose longest word is short
  suggest('inconnu'), suggest('eau zzz'),
  DUMPED,
]);

scenario('typing: neither search can be asked', [
  VELOURS,
  off('NAME_SEARCH'),
  spent('first', 6),
  suggest('velours gris'), suggest('zzzz yyyy'),
  { op: 'forget' },
  serve(lists('velours gris', kept('gris', card('maison-x/velours-gris', 'Velours Gris', 'Maison X', 'aa1201')))),
  suggest('velours gris'),
  off(),
  DUMPED,
]);

scenario('typing: the search answers nothing, the first source lists the perfume', [
  serve(searchKey(), answers('encre noire', []), lists('encre noire', kept('encre cards', card('Lalique/Encre-Noire', 'Encre Noire', 'Lalique', 'aa1301', 2006) + card('Lalique/Encre-Noire-Sport', 'Encre Noire Sport', 'Lalique', 'aa1302', 2013)))),
  suggest('encre noire'), suggest('encre noire'), suggest('encre noire sport', 1),
  DUMPED,
]);

// ---------- a label ----------

scenario('a label the catalog holds is answered at once, and its page is read ahead', [
  shown('sauvage', 'Dior/Sauvage-Eau-de-Parfum', 'Sauvage Eau de Parfum', 'Dior', '2c1d5c'),
  serve(perfumeAt('Dior/Sauvage-Eau-de-Parfum', 'sauvage')),
  match('Dior Sauvage Eau de Parfum'),
  idle, DUMPED,
  // Stored now, with its similar perfumes: nothing more is asked
  match('DIOR SAUVAGE EAU DE PARFUM 100 ml'), match('Sauvage Eau de Parfum Dior', 1),
  idle, detail('sauvage'), batch(['sauvage']),
  DUMPED,
]);

scenario('a label nobody knows is looked up by the text, its first pair of words and its longest word', [
  serve(searchKey()),
  match('Maison Inconnue Flacon Mystere Extrait Rare eau de parfum 100ml'),
  // Asked again: every phrase is remembered
  match('Maison Inconnue Flacon Mystere Extrait Rare eau de parfum 100ml'),
  match('Zorval Quentix Brimo Aldexa Fenwick Jorund Kestrelle Mivando Obrecht'),
  match('Zorval'), match('ab'), match(''), match('Zor Quentix'),
  DUMPED,
]);

scenario('a label found at the first source by its second phrase', [
  serve(searchKey(), lists('velours noir', kept('noir card', card('maison-x/velours-noir', 'Velours Noir', 'Maison X', 'aa1401'))), perfumeAt('maison-x/velours-noir', kept('noir page', plainPage('Velours Noir', 'Maison X', 'aa1401')))),
  match('Velours Noir Maison X eau de parfum intense 50 ml'),
  idle, DUMPED,
]);

scenario('a label read with noise: what the name search takes it for', [
  item('loren', 'al-ambra/other', 'Other', 'Al Ambra'),
  serve(searchKey(), answers('al anbar loren', [hit(901, 'Loren', 'Al Ambra', 2019), hit(902, 'Lorena', 'Casa Verano'), hit(903, 'Anbar', 'Al Ambra')])),
  match('Al Anbar Loren'),
  idle, DUMPED,
  match('Al Anbar Loren'), match('Loren Al Ambra'),
  idle, DUMPED,
]);

scenario('a label while the first source cannot be asked, and one asked not long ago', [
  VELOURS,
  spent('first', 12),
  match('Velours Gris Maison X'),
  { op: 'forget' },
  sql("INSERT INTO live_queries (query, result_count, fetched_at) VALUES ('velours gris maison x', 0, datetime('now'))"),
  serve(lists('velours gris', kept('gris 2', card('maison-x/velours-gris', 'Velours Gris', 'Maison X', 'aa1501')))),
  match('Velours Gris Maison X'),
  idle, DUMPED,
]);

scenario('a scanned shelf: labels read at the same moment', [
  VELOURS,
  serve(searchKey(), lists('santal doux', 'empty')),
  together(match('Velours Noir Maison X'), match('Santal Doux Intense Maison X'), match('Velours Noir Maison X'), match('Parfum Inconnu Maison Y'), match('Parfum Inconnu Maison Y')),
  idle, DUMPED,
  // Which of the labels asks next, while several are looked up at once, is the order of microtasks here and of
  // polls in Rust: the same requests and the same lines of the log are expected, in whatever order
], { anyOrder: true });

// ---------- a perfume opened ----------

const DIOR = [
  shown('sauvage', 'Dior/Sauvage-Eau-de-Parfum', 'Sauvage Eau de Parfum', 'Dior', '2c1d5c'),
  shown('elixir', 'Dior/Sauvage-Elixir', 'Sauvage Elixir', 'Dior', '9a11c0', { year: 2021, votes: 9000 }),
];

scenario('opened: its page is read and stored, its similar perfumes come with it, and the second source adds its part', [
  DIOR,
  serve(
    perfumeAt('Dior/Sauvage-Eau-de-Parfum', 'sauvage'),
    designers('Dior', kept('dior listing', secondListing('Dior', [['Sauvage Eau de Parfum', 48100, 2018, 'male'], ['Sauvage Elixir', 68415, 2021, 'male']]))),
    secondPage('/perfume/Dior/Sauvage-Eau-de-Parfum-48100.html', 'brume'),
  ),
  detail('sauvage'),
  idle, DUMPED,
  // From the store from here on
  detail('sauvage'), batch(['sauvage', 'elixir', 999, 'sauvage']), batch(['elixir', 'sauvage'], false),
  idle, DUMPED,
]);

scenario('opened: notes the first source lists without levels, and the second source\'s levels', [
  shown('encre', 'Lalique/Encre-Noire-A-L-Extreme', 'Encre Noire à l\'Extrême', 'Lalique', '11aa22', { year: 2015, gender: 'male', rating: 8.0, votes: 4000 }),
  serve(perfumeAt('Lalique/Encre-Noire-A-L-Extreme', 'encre')),
  detail('encre'), DUMPED,
  sql('INSERT OR REPLACE INTO second_detail (id, data) VALUES (?, ?)', { id: 'encre' }, JSON.stringify({
    accords: [{ name: 'Woody', strength: 100 }, { name: 'Earthy', strength: 70 }], perfumers: ['Nathalie Lorson'], rating: 4.2, votes: 5000,
    notes: { top: ['Bergamot', 'Cypress'], heart: ['Vetiver', 'Iris'], base: ['Patchouli', 'Sandalwood', 'Benzoin'] }, gender: 'male',
  })),
  detail('encre'), batch(['encre']),
  sql('UPDATE catalog SET notes_estimated = 0 WHERE id = ?', { id: 'encre' }),
  detail('encre'),
  sql('INSERT OR REPLACE INTO second_detail (id, data) VALUES (?, ?)', { id: 'encre' }, JSON.stringify({ accords: [], perfumers: [], flatNotes: ['Vetiver', 'Incense', 'Iris'] })),
  detail('encre'), batch(['encre']),
  DUMPED,
]);

scenario('opened by two at once after a label warmed it: one request', [
  DIOR,
  serve(perfumeAt('Dior/Sauvage-Eau-de-Parfum', 'sauvage')),
  match('Dior Sauvage Eau de Parfum'),
  together(detail('sauvage'), detail('sauvage')),
  idle, DUMPED,
]);

scenario('opened: another perfume\'s page under its name, twice; then its own page at the second request', [
  shown('faked', 'Creed/Faked', 'Faked', 'Creed', 'bb2101', { year: 2010 }),
  shown('twice', 'Creed/Twice', 'Twice', 'Creed', 'bb2102', { year: 2010 }),
  serve(
    perfumeAt('Creed/Faked', kept('foreign', plainPage('Foreign', 'Creed', '112233'))),
    once(perfumeAt('Creed/Twice', 'foreign')), perfumeAt('Creed/Twice', kept('twice page', plainPage('Twice', 'Creed', 'bb2102'))),
  ),
  detail('faked'),
  // Perfume pages rest: nothing is asked for this one either, by whoever opens it or ahead of anyone
  detail('twice'), batch(['faked', 'twice']), match('Creed Twice'),
  op('forgetFakePages'),
  // Another perfume's page at first, its own at the second request
  detail('twice'),
  detail('faked'), detail('faked'),
  op('forgetFakePages'),
  idle, DUMPED,
]);

scenario('opened: a perfume the name search found is looked for at the first source', [
  item('another', 'quarzo/another', 'Another One', 'Quarzo'),
  item('lagune', 'maison-lagune/other-one', 'Other One', 'Maison Lagune'),
  item('relance', 'maison-relance/other', 'Other', 'Maison Relance'),
  serve(searchKey(),
    answers('nerium', [hit(701, 'Nerium', 'Quarzo Perfumes')]), answers('nuit de velours', [hit(711, 'Nuit de Velours', 'Paco Rabanne')]),
    answers('tonkextasy', [hit(721, 'Tonkextasy', 'Maison Lagune – Officine Profumi', 2021)]), answers('relancee', [hit(731, 'Relancee', 'Maison Relance', 2021)]),
    answers('solitaire bleu', [hit(741, 'Solitaire Bleu', 'Atelier Unique', 2023)])),
  autocomplete('nerium'), autocomplete('nuit de velours'), autocomplete('tonkextasy'), autocomplete('relancee'), autocomplete('solitaire bleu'),
  DUMPED,
  serve(
    lists('nerium quarzo', kept('nerium card', card('quarzo/nerium', 'Nerium', 'Quarzo', 'dd4444'))), perfumeAt('quarzo/nerium', kept('nerium page', plainPage('Nerium', 'Quarzo', 'dd4444'))),
    lists('nuit de velours', kept('velours card', card('rabanne/nuit-de-velours', 'Nuit de Velours', 'Rabanne', 'ab7777'))), perfumeAt('rabanne/nuit-de-velours', kept('velours page', plainPage('Nuit de Velours', 'Rabanne', 'ab7777'))),
    housePage('maison-lagune', kept('lagune house', card('maison-lagune/tonkexstasy', 'Tonkexstasy', 'Maison Lagune', 'ac7210', 2021))), perfumeAt('maison-lagune/tonkexstasy', kept('tonka page', plainPage('Tonkexstasy', 'Maison Lagune', 'ac7210'))),
    housePage('maison-relance', kept('relance house', card('maison-relance/relancee-1975', 'Relancée', 'Maison Relance', 'ac7310', 1975))),
    designers('Atelier-Unique', kept('unique listing', secondListing('Atelier-Unique', [['Solitaire Bleu', 741, 2023]]))),
    secondPage('/perfume/Atelier-Unique/Solitaire-Bleu-741.html', 'brume'),
  ),
  detail(4), { op: 'forget' }, detail(5), { op: 'forget' }, detail(6), { op: 'forget' }, detail(7), { op: 'forget' }, detail(8), { op: 'forget' },
  DUMPED,
  // Not at the first source: remembered, and not searched for again
  detail(7), detail(8), batch([4, 5, 6, 7, 8]),
  idle, { op: 'forget' },
  sql('INSERT OR REPLACE INTO second_link (id, sid, path) VALUES (7, NULL, NULL)'),
  detail(7), batch([7, 8]),
  idle, DUMPED,
]);

scenario('opened: no such perfume, no such page, an error page, and a source that cannot be asked', [
  shown('gone', 'Creed/Gone', 'Gone', 'Creed', 'bb2201'),
  shown('broken', 'Creed/Broken', 'Broken', 'Creed', 'bb2202'),
  shown('later', 'Creed/Later', 'Later', 'Creed', 'bb2203'),
  off('SECOND_SOURCE'),
  serve(status(`${FIRST}/Perfumes/Creed/Broken`, 500), perfumeAt('Creed/Later', kept('later page', plainPage('Later', 'Creed', 'bb2203')))),
  detail(4242), detail('gone'), detail('broken'),
  spent('first', 12),
  detail('later'),
  { op: 'forget' },
  detail('later'),
  off(),
  DUMPED,
]);

scenario('opened: a stored page older than a month is given as it is and read again with nobody waiting', [
  DIOR,
  off('SECOND_SOURCE'),
  serve(perfumeAt('Dior/Sauvage-Eau-de-Parfum', 'sauvage')),
  detail('sauvage'), { op: 'forget' },
  sql("UPDATE perfumes SET scraped_at = datetime('now', '-31 days'), description = 'As it was stored'"),
  detail('sauvage'),
  idle, { op: 'forget' },
  detail('sauvage'),
  sql("UPDATE perfumes SET scraped_at = datetime('now', '-29 days')"),
  detail('sauvage'),
  // Its similar perfumes are not known: read now, for whoever opens it
  sql('UPDATE catalog SET similar = NULL WHERE id = ?', { id: 'sauvage' }),
  detail('sauvage'),
  off(),
  idle, DUMPED,
]);

// ---------- several at once ----------

const FIVE = ['Un', 'Deux', 'Trois', 'Quatre', 'Cinq'];
scenario('records for several perfumes: their notes once read, three read ahead at a time', [
  FIVE.map((name, i) => shown(name, `Creed/${name}`, name, 'Creed', `cc310${i}`, { year: 2000 + i })),
  off('SECOND_SOURCE'),
  serve(...FIVE.map((name, i) => perfumeAt(`Creed/${name}`, kept(`page ${name}`, plainPage(name, 'Creed', `cc310${i}`,
    i % 2 === 0 ? `<div class="notes_list"><div class="pyr_top"><span class="clickable_note_img" data-nt="t"><span class="nowrap pointer"><img alt="Bergamot ${i}">Bergamot ${i}</span></span></div></div>` : ''))))),
  batch(FIVE), batch(['Cinq', 'Un', 'Un']), batch(FIVE, false),
  idle, batch(FIVE),
  idle, batch(FIVE), batch([]), batch([999, 0, -1]),
  off(),
  DUMPED,
]);

scenario('records for several perfumes: a reading ahead that fails, and a source that cannot be asked', [
  FIVE.slice(0, 2).map((name, i) => shown(name, `Creed/${name}`, name, 'Creed', `cc320${i}`)),
  off('SECOND_SOURCE'),
  serve(status(`${FIRST}/Perfumes/Creed/Un`, 500), perfumeAt('Creed/Deux', kept('deux', plainPage('Deux', 'Creed', 'cc3201')))),
  batch(['Un']), idle,
  // Not read ahead again so soon; the other one is
  batch(['Un', 'Deux']), idle,
  op('forgetReadAhead'), spent('first', 6),
  batch(['Un', 'Deux']), idle,
  off(),
  DUMPED,
]);

// ---------- lists ----------

scenario('a house\'s perfumes and a ranking: asked once, kept, and read again in the background when old', [
  item('one', 'maison-slug/one', 'One', 'Maison Slüg'),
  serve(
    housePage('maison-slug', kept('slug house', card('maison-slug/two', 'Two', 'Maison Slüg', 'ab8101') + card('maison-slug/one', 'One', 'Maison Slüg', 'ab8100'))),
    housePage('maison-slug', kept('slug house 2', card('maison-slug/three', 'Three', 'Maison Slüg', 'ab8102')), 2),
    rankingAt('g_m=1', kept('mens', card('Dior/Sauvage', 'Sauvage', 'Dior', 'ab8201', 2015) + card('Creed/Aventus', 'Aventus', 'Creed', 'ab8202', 2010))),
    rankingAt('g_f=1&s_1=1&e_1=1', kept('womens', card('Chanel/No-5', 'N°5', 'Chanel', 'ab8203', 1921))),
  ),
  brand('Maison Slüg'), brand('maison slug'), brand('Maison Slüg', 2), brand('Never Seen'),
  rankings('mens'), rankings('mens'), rankings('womens', 1, 'discontinued', 'limited'), rankings('unisex', 3, 'in-production', 'collectors', 'background'),
  DUMPED,
  sql("UPDATE list_cache SET fetched_at = datetime('now', '-13 hours')"),
  serve(housePage('maison-slug', kept('slug house later', card('maison-slug/four', 'Four', 'Maison Slüg', 'ab8103') + card('maison-slug/two', 'Two', 'Maison Slüg', 'ab8101')))),
  brand('Maison Slüg'), brand('Maison Slüg'), rankings('mens'),
  op('settle'),
  brand('Maison Slüg'), rankings('mens'),
  DUMPED,
]);

(async () => {
  const scenarios = await play(PAGES);
  fs.mkdirSync(GOLDEN, { recursive: true });
  const file = path.join(GOLDEN, 'scenarios.json');
  fs.writeFileSync(file, `${JSON.stringify({ pages: PAGES, scenarios }, null, 1)}\n`);
  const steps = scenarios.reduce((sum, played) => sum + played.steps.length, 0);
  console.log(`service_search/scenarios\t${scenarios.length} scenarios, ${steps} steps, ${fs.statSync(file).size} bytes`);
  process.exit(0);
})().catch((err) => {
  console.error(err);
  process.exit(1);
});
