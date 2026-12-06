'use strict';
// Golden data for src/catalog/source.rs: what the TypeScript's source.ts answers.
//
//   mise exec node@22 -- node tools/golden/source.cjs
//
// Writes tests/golden/source/:
//
//   media_key_from_src.json, image_path_from_src.json, path_from_href.json, image_url.json,
//   perfume_url.json            the address helpers
//   listing.json                parseListing over pages composed here (cards in every form the
//                               reader tells apart, drawn from a seed)
//   similar.json                parseSimilar over composed strips
//   barcode.json                parseBarcode over composed pieces of pages
//   extras.json                 parseDetailExtras over composed pages
//   corpus.json                 all four readers over every page of tests/golden/scrapers/pages/
//   requests.json               the address searchSource, rankingSource and brandSource ask
//   fetch_html.json             what fetchHtml makes of an answer
//   ways.json                   the ways to the source: their names, proxies and paces
//
// A page's answer is { "items": [...] } or { "error": message }. Numbers are written as
// JavaScript had them: a year or a count with a fraction ("8.900" votes) is one here, and the
// Rust test says what it keeps of it.
//
// Reaches nothing but the oracle's dist/ and node_modules/: the transport, the clock, the
// timers, the log, the configuration and the database (in memory) are stand-ins.

const fs = require('node:fs');
const path = require('node:path');

const ORACLE = require('../e2e/lib/common.cjs').oraclePath();
const GOLDEN = path.join(__dirname, '..', '..', 'tests', 'golden', 'source');
const CORPUS = path.join(__dirname, '..', '..', 'tests', 'golden', 'scrapers', 'pages');
const BASE_URL = 'https://www.parfumo.com';
const PROXY = 'http://100.64.0.9:13128';

function replace(file, exports) {
  const id = require.resolve(file);
  require.cache[id] = { id, filename: id, loaded: true, exports, children: [], paths: [] };
}
const quiet = () => {};
replace(`${ORACLE}/dist/utils/logger.js`, { __esModule: true, default: { error: quiet, warn: quiet, info: quiet, debug: quiet } });
// The home market is the US; the EU's shops are asked through a proxy
replace(`${ORACLE}/dist/config/config.js`, { __esModule: true, default: { scraper: { baseUrl: BASE_URL }, offers: { homeMarket: 'us', proxies: { eu: PROXY } } } });

const Database = require(`${ORACLE}/node_modules/better-sqlite3`);
const mem = new Database(':memory:');
require(`${ORACLE}/dist/database/database.js`).default.db = mem;
require(`${ORACLE}/dist/catalog/catalog.js`).initCatalog();
const { transport, SourceBusyError } = require(`${ORACLE}/dist/catalog/upstream.js`);
const source = require(`${ORACLE}/dist/catalog/source.js`);

const { rng } = require('./text-corpus.cjs');

function write(name, cases) {
  fs.mkdirSync(GOLDEN, { recursive: true });
  fs.writeFileSync(path.join(GOLDEN, `${name}.json`), `${JSON.stringify(cases, null, 1)}\n`);
  console.log(`source/${name}\t${cases.length}`);
}
const forget = () => { mem.prepare('DELETE FROM upstream_requests').run(); mem.prepare('DELETE FROM upstream_state').run(); };

// ---------- the address helpers ----------

const MEDIA = 'https://media.parfumo.com/';
const SRCS = [
  null, '',
  `${MEDIA}perfumes/66/66dd48_aventus-creed_1200.jpg?width=240&aspect_ratio=1:1`,
  `${MEDIA}perfumes/66/66dd48_aventus-creed_1200.jpg`,
  `${MEDIA}perfumes/50/50639a-baccarat_1200.jpg?w=1`,
  `${MEDIA}perfumes/f7/f7f71f-club-de-nuit-intense-man-eau-de-toilette-armaf_1200.jpg?width=120`,
  `${MEDIA}perfumes/AB/ABCDEF_upper_1200.jpg`,
  `${MEDIA}PERFUMES/aB/Ab12eF-mixed_1200.jpg`,
  `${MEDIA}Perfumes/0a/0A1B2C_x.jpg`,
  `${MEDIA}perfumes/66/66dd4_five.jpg`,
  `${MEDIA}perfumes/66/66dd481_seven.jpg`,
  `${MEDIA}perfumes/66/66dd48.jpg`,
  `${MEDIA}perfumes/66/66dd48`,
  `${MEDIA}perfumes/6/66dd48_one.jpg`,
  `${MEDIA}perfumes/666/66dd48_three.jpg`,
  `${MEDIA}perfumes/gg/66dd48_no-hex.jpg`,
  `${MEDIA}perfumes/66/66ddzz_no-hex.jpg`,
  `${MEDIA}perfumes/12/abcdef_other-folder.jpg`,
  `${MEDIA}perfumes/66/66dd4g_x.jpg/perfumes/77/77aa11-second.jpg`,
  `${MEDIA}perfumes/66/66dd48_first.jpg?next=/perfumes/77/77aa11_second.jpg`,
  `${MEDIA}perfumeſ/66/66dd48_long-s.jpg`,
  `${MEDIA}perfumes/６６/66dd48_fullwidth.jpg`,
  `${MEDIA}perfumes/66/\n66dd48_line.jpg`,
  `${MEDIA}perfumes/66/66dd48 _space.jpg`,
  `${MEDIA}perfumes/66/66dd48__two.jpg`,
  `${MEDIA}perfumes/66/66dd48-_both.jpg`,
  `${MEDIA}`,
  `${MEDIA}?width=240`,
  `${MEDIA}a?b?c`,
  `${MEDIA}perfumes/66/66dd48_x.jpg#frag?not-a-query`,
  `${MEDIA}perfumes/66/66dd48_é ü 香水 🧴.jpg?x=é`,
  `${MEDIA.toUpperCase()}perfumes/66/66dd48_x.jpg`,
  'http://media.parfumo.com/perfumes/66/66dd48_x.jpg',
  'https://media.parfumo.com',
  'https://media.parfumo.com.evil.example/perfumes/66/66dd48_x.jpg',
  ` ${MEDIA}perfumes/66/66dd48_x.jpg`,
  'https://evil.example/perfumes/50/50639a-x.jpg',
  '//media.parfumo.com/perfumes/50/50639a-x.jpg',
  '/perfumes/50/50639a-x.jpg',
  'perfumes/50/50639a-x.jpg',
  'https://media.parfumo.com/user_images/12/abcdef_me.jpg',
  'data:image/gif;base64,R0lGODlhAQABAAAAACw=',
  'https://fimgs.net/mdimg/perfume/o.10131.jpg',
  '🧴',
];
write('media_key_from_src', SRCS.map((input) => ({ input, output: source.mediaKeyFromSrc(input) })));
write('image_path_from_src', SRCS.map((input) => ({ input, output: source.imagePathFromSrc(input) })));

const HREFS = [
  null, '',
  'https://www.parfumo.com/Perfumes/Creed/aventus?x=1',
  'https://www.parfumo.com/Perfumes/Creed/aventus',
  'https://www.parfumo.com/Perfumes/Creed/aventus#reviews',
  'https://www.parfumo.com/Perfumes/Creed/aventus/photos',
  'https://www.parfumo.com/Perfumes/Creed/',
  'https://www.parfumo.com/Perfumes/Creed',
  'https://www.parfumo.com/Perfumes/',
  'https://www.parfumo.com/Perfumes//aventus',
  'https://www.parfumo.com/Perfumes/Creed//aventus',
  'https://www.parfumo.com/Perfumes/Creed/?/Perfumes/Other/one',
  'https://www.parfumo.com/Perfumes/Creed?x=/Perfumes/Other/two',
  'https://www.parfumo.com/perfumes/Creed/aventus',
  'https://www.parfumo.com/PERFUMES/Creed/aventus',
  'https://www.parfumo.com/Perfumers/Olivier_Creed',
  'https://www.parfumo.com/Perfumes/Tom_Ford/Oud_Wood_Eau_de_Parfum',
  'https://www.parfumo.com/Perfumes/maison-tahite/sel-vanille',
  'https://www.parfumo.com/Perfumes/L%27Artisan_Parfumeur/Th%C3%A9_pour_un_%C3%89t%C3%A9',
  'https://www.parfumo.com/Perfumes/Hermès/Terre d’Hermès',
  'https://www.parfumo.com/Perfumes/日本/香水 🧴',
  'https://www.parfumo.com/Perfumes/A\nB/c\td',
  '/Perfumes/Creed/aventus',
  'Perfumes/Creed/aventus',
  '//www.parfumo.com/Perfumes/Creed/aventus',
  '/x/Perfumes/Creed/aventus',
  '/Perfumes/Perfumes/Creed/aventus',
  '/Perfumes/100%/Love',
  '/Perfumes/./..',
  ' /Perfumes/ / ',
  'javascript:void(0)',
  '#',
];
write('path_from_href', HREFS.map((input) => ({ input, output: source.pathFromHref(input ?? undefined) })));

const IMAGE_PATHS = ['perfumes/66/66dd48_aventus-creed_1200.jpg', '', 'a b/c?d', 'perfumes/é/香水 🧴.jpg', '/leading/slash.jpg'];
const WIDTHS = [0, 1, 120, 240, 480, 1200, 4294967295];
write('image_url', IMAGE_PATHS.flatMap((p) => WIDTHS.map((width) => ({ input: [p, width], output: source.imageUrl(p, width) }))));
write('perfume_url', ['Creed/aventus', '', 'Tom_Ford/Oud_Wood_Eau_de_Parfum', 'L%27Artisan_Parfumeur/Th%C3%A9', 'Hermès/Terre d’Hermès 🧴', 'a/b/c?d#e']
  .map((input) => ({ input, output: source.perfumeUrl(input) })));

// ---------- pages ----------

/** What a reader answers for a page, or how it fails */
function read(fn, html) {
  try {
    return { items: fn(html) };
  } catch (err) {
    return { error: err.message };
  }
}

// --- listings ---

const HOUSES = [
  'Creed', 'Creed', 'Creed', 'Tom_Ford', 'Tom_Ford', 'maison-tahite', 'maison-tahite', 'Paco_Rabanne', 'Dolce_Gabbana', 'L%27Artisan_Parfumeur', 'Herm%C3%A8s',
  'Hermès', '4711', 'D.S._%26_Durga', '_', 'A-B_C', '100%25_Pure', 'Maison%20Tahit%C3%A9', 'tom-ford', 'TOM_FORD', 'Creed_', 'the-house-of-oud',
];
/** Houses whose address JavaScript refuses to read: the whole page fails */
const BROKEN_HOUSES = ['Bad%E0%A4%A', '100%', '%', '%C3', '%ZZ', 'Caf%E9'];
const PERFUMES = ['aventus', 'aventus', 'Oud_Wood_Eau_de_Parfum', 'sel-vanille', 'vanexstasy', '1-million', 'the-one', 'N%C2%B05', 'eau', 'x', 'Terre d’Hermès', '香水'];
const TITLES = [
  null, null, null,
  'Maison Tahité » Fragrances, Reviews and Information',
  ' \n Maison Tahité  » spaced',
  'Maison Tahité » a no-break space before',
  'Search results » Parfumo',
  'Creed » Fragrances',
  'CREED » upper case',
  'Tom Ford » Fragrances » and more',
  'tom ford » lower case',
  '» nothing before',
  '  » ',
  'No guillemet at all',
  'Hermès » Fragrances',
  'Hermes » without the accent',
  'Paco Rabanne\n » the line ends before the mark',
  'Line one\nTom Ford » the house is on the second line',
  'Creed » a line separator',
  'D.S. & Durga » Fragrances',
  'DOLCE & GABBANA » Fragrances',
  'Dolce&Gabbana » Fragrances',
  'A-B C » Fragrances',
  '100% Pure » Fragrances',
  '4711 » Fragrances',
  'The House of Oud » Fragrances',
  'House of Oud » shorter',
  "L'Artisan Parfumeur » Fragrances",
  'Rabanne » the shorter name',
  'Tom » half a name',
  'Creed»no space before the mark',
  'Creed &raquo; an entity',
];
const NAMES = [
  'Aventus', 'Aventus', 'Oud Wood', 'Sel_Vanille', 'VaneXstasy', '1 Million', 'The One',
  'Oud Wood<span class="ml-0-5"><i class="fa fa-venus-mars"></i></span> <span class="label_a small upper"> Eau de Parfum</span>',
  'Nerium <span class="label_a">Eau de Parfum</span>',
  'N&deg;5 &amp; Co',
  '<b>Bold</b> Name',
  '<span>all of it in a span</span>',
  '',
  '   ',
  'Name <b class="label_a">Extrait</b>',
  'Two <span class="label_a">Eau de</span><span class="label_a"> Toilette </span>',
  'Nested <span class="label_a">Outer <span class="label_a">Inner</span></span>',
  'Émoji 🧴 Name',
  'Line\nbreak\tname',
  '<span class="label_a">   </span>Blank variant',
  ' No-break spaces around ',
  'Deep <i><em><span class="x">gone</span> kept</em></i>',
  'Comment <!-- not text --> inside',
  'Before<span class="label_a">Parfum</span>after',
  '<span class="label_a"> Eau de Cologne﻿</span>Trimmed variant',
];
const ICONS = [
  '', '', '',
  '<span><i class="fa fa-mars"></i></span>',
  '<span><i class="fa fa-venus"></i></span>',
  '<span><i class="fa fa-venus-mars"></i></span>',
  '<span><i class="fa fa-transgender"></i></span>',
  '<i class="fa fa-mars"></i><i class="fa fa-venus"></i>',
  '<i class="fa fa-mars-stroke"></i>',
  '<i class="fa fa-marsh"></i>',
  '<i class="fa fa-venusian"></i>',
  '<i class="fa fa-MARS"></i>',
  '<i class="fas fa-mars"></i>',
  '<i class="fa"></i>',
  '<i class="fa-venus fa"></i>',
  '<i class="fa\tfa-venus"></i>',
  '<i class="fa fa-mars_x"></i>',
  '<i class="fa fa-marsé"></i>',
  '<i class="fa xfa-mars"></i>',
  '<i class="fa fa-transgender-alt"></i>',
  '<b class="fa fa-mars"></b>',
  '<i class="fa fa-user"></i>',
  '<i class="fa fa-venus"></i> <i class="fa fa-venus"></i>',
];
const BRAND_LINKS = [
  null, null, null,
  (house) => `<a href="${BASE_URL}/Perfumes/${house}">${house.replace(/_/g, ' ')}</a>`,
  (house) => `<a href="${BASE_URL}/Perfumes/${house}">  Named By Its Link\n</a>`,
  (house) => `<a href="/Perfumes/${house}"><b>Bold</b> House</a>`,
  () => `<a href="${BASE_URL}/Perfumes/x">   </a>`,
  () => `<a href="${BASE_URL}/Perfumes/x"></a>`,
  () => `<a href="${BASE_URL}/Brands/x">Not A Perfumes Link</a>`,
  () => `<a href="${BASE_URL}/perfumes/x">Lower Case Address</a>`,
  () => `<a>No Address</a>`,
  () => `<a href="${BASE_URL}/Brands/x">Skipped</a> <a href="${BASE_URL}/Perfumes/y">Second Link</a>`,
  () => `<a href="${BASE_URL}/Perfumes/x">First</a><a href="${BASE_URL}/Perfumes/y">Second</a>`,
  () => `<a href="${BASE_URL}/Perfumes/x">Hermès &amp; Fils 🧴</a>`,
  () => `<a href="${BASE_URL}/Perfumes/x"> </a>`,
];
const YEARS = [
  null, null, '(2010)', '(2010)', '(1999)', '2021', '2010 - 2015', 'ca. 2010', '', 'n/a', '(１９９９)', '’10', '1999/2000', '(2010.)', 'v2.5 of 2010', '(0)',
  '(2010)</a><a>(2011)', '<b>20</b>10', '..', '1e3',
];
const IMAGES = [
  (key) => `<div class="image"><a><img src="${MEDIA}perfumes/${key.slice(0, 2)}/${key}_a-perfume_1200.jpg?width=240&aspect_ratio=1:1" alt=""></a></div>`,
  (key) => `<div class="image"><a><img src="${MEDIA}perfumes/${key.slice(0, 2)}/${key}_a-perfume_1200.jpg?width=240&aspect_ratio=1:1" alt=""></a></div>`,
  (key) => `<div class="image"><img src="${MEDIA}perfumes/${key.slice(0, 2)}/${key}-no-query_1200.jpg"></div>`,
  (key) => `<div class="image"><picture><source srcset="x.avif"><img src="${MEDIA}perfumes/${key.slice(0, 2)}/${key.toUpperCase()}_UPPER_1200.jpg"></picture></div>`,
  () => '<div class="image"><img alt=""></div>',
  (key) => `<div class="image"><img data-src="${MEDIA}perfumes/${key.slice(0, 2)}/${key}_lazy.jpg" alt=""></div>`,
  (key) => `<div class="image"><img alt="first has no address"><img src="${MEDIA}perfumes/${key.slice(0, 2)}/${key}_second.jpg"></div>`,
  (key) => `<div class="image"><img src="https://evil.example/perfumes/${key.slice(0, 2)}/${key}-elsewhere.jpg"></div>`,
  (key) => `<div class="picture"><img src="${MEDIA}perfumes/${key.slice(0, 2)}/${key}_not-in-image.jpg"></div>`,
  (key) => `<img class="image" src="${MEDIA}perfumes/${key.slice(0, 2)}/${key}_is-the-image.jpg">`,
  () => `<div class="image"><img src="${MEDIA}nopic.png"></div>`,
  () => '<div class="image"><img src=""></div>',
  () => '',
  (key) => `<div class="image"><img src="${MEDIA}perfumes/${key.slice(0, 2)}/${key}_spaces in the name.jpg?a=1?b=2"></div>`,
];
const SCORES = [
  ' 8.4<span class="tv"><i class="fa fa-user"></i> 8900</span>',
  ' 8.4<span class="tv"><i class="fa fa-user"></i> 8900</span>',
  ' 7.8<span class="tv"><i class="fa fa-user"></i> 48</span>',
  '8.4',
  '<span class="tv">12</span>',
  '8,4<span class="tv">8,900</span>',
  'n/a<span class="tv">none</span>',
  '7.8 / 10<span class="tv">1 234</span>',
  '9<span class="tv">8.900</span>',
  '10<span class="tv">12</span><span class="tv">34</span>',
  '6.5<span class="tv">5<span class="tv">6</span></span>',
  '0<span class="tv">0</span>',
  '.5<span class="tv">.5</span>',
  '5.<span class="tv">5.</span>',
  '1.2.3<span class="tv">1.2.3</span>',
  `${'9'.repeat(400)}<span class="tv">${'9'.repeat(400)}</span>`,
  `8.4<span class="tv">${'9'.repeat(25)}</span>`,
  '',
  '<b>7</b>.<i>25</i><span class="tv"><b>1</b><i>0</i></span>',
  '８.４<span class="tv">８９００</span>',
  '-3.5<span class="tv">-12</span>',
  '1e1<span class="tv">1e3</span>',
  '<span class="tv">3</span>7.1<span class="tv">4</span>',
];
const KEYS = ['66dd48', '66dd48', 'ac7210', 'dd4444', 'ff6666', '50639a', 'f7f71f', '000000'];

/** One card, each of its parts drawn from the lists above */
function card(r, broken) {
  const house = broken ? r.pick(BROKEN_HOUSES) : r.pick(HOUSES);
  const perfume = r.pick(PERFUMES);
  const key = r.pick(KEYS);
  const href = r.pick([
    `${BASE_URL}/Perfumes/${house}/${perfume}`, `${BASE_URL}/Perfumes/${house}/${perfume}`, `${BASE_URL}/Perfumes/${house}/${perfume}`, `${BASE_URL}/Perfumes/${house}/${perfume}`,
    `/Perfumes/${house}/${perfume}?ref=1#top`, `//www.parfumo.com/Perfumes/${house}/${perfume}/photos`, `${BASE_URL}/Perfumes/${house}`, `${BASE_URL}/perfumes/${house}/${perfume}`,
  ]);
  const name = r.pick(NAMES);
  const icons = r.pick(ICONS);
  const brandLink = r.pick(BRAND_LINKS);
  const year = r.pick(YEARS);
  const yearHtml = year === null ? '' : ` <span class="release_year"><a>${year}</a></span>`;
  const brand = brandLink ? `<span class="brand"> - ${brandLink(house)}${r.chance(2, 3) ? yearHtml : ''}</span>` : '';
  const yearOutside = brandLink && brand.includes('release_year') ? '' : yearHtml;
  const link = `<a href="${href}">${name}</a>`;
  const nameBox = r.pick([
    `<div class="name">${link}\n      ${icons}${brand}</div>`,
    `<div class="name">${link}\n      ${icons}${brand}</div>`,
    `<div class="name">${link}\n      ${icons}${brand}</div>`,
    `<div class="name"><a href="${BASE_URL}/Brands/first">not a perfume</a>${link}${icons}${brand}</div>`,
    `<div class="name"><span>${link}</span>${icons}${brand}</div>`,
    `<div class="name">${icons}</div><div class="name other">${link}${brand}</div>`,
    `<h3 class="name upper">${link}${icons}</h3>${brand}`,
    `<div class="name">${link}<a href="${BASE_URL}/Perfumes/Second/link">Second link</a>${icons}${brand}</div>`,
  ]);
  const score = r.pick(SCORES);
  const scoreBox = r.pick([
    `<div class="av av_scent">${score}</div>`, `<div class="av av_scent">${score}</div>`, `<div class="av av_scent">${score}</div>`,
    '', `<div class="av av_scent">${score}</div><div class="av av_scent">1.1<span class="tv">11</span></div>`, `<div class="av"><span class="av_scent">${score}</span></div>`,
  ]);
  return `<div class="col">\n    ${r.pick(IMAGES)(key)}\n    ${nameBox}${yearOutside}\n    ${scoreBox}</div>`;
}

/** Cards in what stands around them on a page */
function grid(r, cards) {
  return r.pick([
    (c) => `<div class="pgrid">${c}</div>`,
    (c) => `<div class="pgrid">${c}</div>`,
    (c) => `<div class="pgrid">${c}</div>`,
    (c) => `<div class="pgrid-small">${c}</div>`,
    (c) => `<div class="pgrid grid-x other"><div class="row">${c}</div></div>`,
    (c) => `<section>${c}</section>`,
    (c) => `<div class="pgrid"><div class="col outer">${c}</div></div>`,
    (c) => `<div class="pgrid">${c}</div><div class="pgrid-small">${c}</div>`,
    (c) => `<div class="pgrids">${c}</div>`,
    (c) => `<table class="pgrid"><tr><td class="col">in a table</td></tr></table><div class="pgrid">${c}</div>`,
  ])(cards);
}

function listingPage(r, broken) {
  const count = r.pick([1, 1, 2, 2, 3, 4, 6]);
  const cards = Array.from({ length: count }, (_, i) => card(r, broken && i === count - 1)).join('');
  const title = r.pick(TITLES);
  const body = grid(r, cards);
  if (title === null) return r.chance(1, 2) ? body : `<html><head></head><body>${body}</body></html>`;
  return r.pick([
    `<html><head><title>${title}</title></head><body>${body}</body></html>`,
    `<html><head><title>${title}</title></head><body>${body}</body></html>`,
    `<title>${title}</title>${body}`,
    `<html><head><title>${title}</title><title>Second » title</title></head><body>${body}</body></html>`,
    `<html><body><svg><title>${title}</title></svg>${body}</body></html>`,
  ]);
}

const plainCard = (pathOf, name, brandLink, extra = '') => `
  <div class="col">
    <div class="image"><a href="${BASE_URL}/Perfumes/${pathOf}"><img src="${MEDIA}perfumes/66/66dd48_aventus-creed_1200.jpg?width=240&aspect_ratio=1:1" alt=""></a></div>
    <div class="name"><a href="${BASE_URL}/Perfumes/${pathOf}">${name}</a>
      ${brandLink}
    </div>
    <div class="av av_scent"> 8.4<span class="tv"><i class="fa fa-user"></i> 8900</span></div>
    ${extra}
  </div>`;
const titled = (title, cards) => `<html><head><title>${title}</title></head><body><div class="pgrid">${cards}</div></body></html>`;

/** Pages written out by hand: the Jest tests', and what the drawn ones would meet only by luck */
const LISTINGS = [
  ['nothing', ''],
  ['no cards', '<html><body><div class="pgrid"></div><p>No results</p></body></html>'],
  ['not html', '{"error":"busy"}'],
  ['jest: search cards', `<div class="pgrid">${plainCard('Creed/aventus', 'Aventus', '<span class="brand"> - <a href="https://www.parfumo.com/Perfumes/Creed">Creed</a> <span class="release_year"><a>(2010)</a></span> <span><i class="fa fa-mars"></i></span></span>')}</div>`],
  ['jest: variant, no brand link', `<div class="pgrid">${plainCard('Tom_Ford/Oud_Wood_Eau_de_Parfum', 'Oud Wood<span class="ml-0-5"><i class="fa fa-venus-mars"></i></span> <span class="label_a small upper"> Eau de Parfum</span>', '')}</div>`],
  ['jest: the house as the page names it', titled('Maison Tahité » Fragrances, Reviews and Information', plainCard('maison-tahite/vanexstasy', 'VaneXstasy', '') + plainCard('maison-tahite/sel-vanille', 'Sel_Vanille', ''))],
  ['jest: a page titled otherwise', titled('Search results » Parfumo', plainCard('maison-tahite/vanexstasy', 'VaneXstasy', '') + plainCard('maison-tahite/sel-vanille', 'Sel_Vanille', ''))],
  ['jest: a card of another house', titled('Maison Tahité » Fragrances', plainCard('Paco_Rabanne/1-million', '1 Million', ''))],
  ['jest: no title', `<div class="pgrid">${plainCard('Dolce_Gabbana/the-one', 'The One', '')}</div>`],
  ['the same perfume twice', `<div class="pgrid">${plainCard('Creed/aventus', 'Aventus', '')}${plainCard('Creed/aventus', 'Aventus again', '')}${plainCard('Creed/aventus?x=1', 'And again', '')}</div>`],
  ['a nameless card hides its namesake', `<div class="pgrid">${plainCard('Creed/aventus', '<span>gone</span>', '')}${plainCard('Creed/aventus', 'Aventus', '')}${plainCard('Creed/viking', 'Viking', '')}</div>`],
  ['houses in turn', titled('Creed » Fragrances', ['Creed/a', 'Tom_Ford/b', 'Creed/c', 'creed/d', 'CREED/e', 'Creed_/f', 'Cr%65ed/g', 'Tom_Ford/h'].map((p) => plainCard(p, `Name ${p}`, '')).join(''))],
  ['a broken escape under a house that has a link', `<div class="pgrid">${plainCard('100%/love', 'Love', '<span class="brand"><a href="/Perfumes/100%">100%</a></span>')}</div>`],
  ['a broken escape after good cards', titled('Creed » Fragrances', plainCard('Creed/aventus', 'Aventus', '') + plainCard('Bad%E0%A4%A/x', 'X', ''))],
  ['a broken escape in a card without a name', `<div class="pgrid">${plainCard('%/x', '', '')}</div>`],
  ['a broken escape in a card seen before', `<div class="pgrid">${plainCard('Creed/aventus', 'Aventus', '')}${plainCard('Creed/aventus', 'Aventus', '')}</div><div class="pgrid">${plainCard('%zz/x', 'X', '')}</div>`],
  ['a broken escape in the perfume only', `<div class="pgrid">${plainCard('Creed/100%', 'A Hundred', '')}</div>`],
  ['an escape that is no UTF-8', `<div class="pgrid">${plainCard('Caf%E9/x', 'X', '')}</div>`],
  ['the house is only an underscore', `<div class="pgrid">${plainCard('_/x', 'X', '')}${plainCard('__/y', 'Y', '')}${plainCard('%20/z', 'Z', '')}</div>`],
  ['a card that is its own name box', `<div class="pgrid"><div class="col name"><a href="/Perfumes/Creed/aventus">Aventus</a><i class="fa fa-mars"></i></div></div>`],
  ['a card inside a card', `<div class="pgrid"><div class="col"><div class="name"><a href="/Perfumes/Outer/one">Outer</a></div><div class="col"><div class="name"><a href="/Perfumes/Inner/two">Inner</a><i class="fa fa-venus"></i></div><div class="av_scent">5<span class="tv">5</span></div></div></div></div>`],
  ['cards in both kinds of grid', `<div class="pgrid-small"><div class="col"><div class="name"><a href="/Perfumes/Small/one">Small</a></div></div></div><div class="pgrid"><div class="col"><div class="name"><a href="/Perfumes/Large/two">Large</a></div></div></div>`],
  ['a grid in a grid', `<div class="pgrid"><div class="pgrid-small"><div class="col"><div class="name"><a href="/Perfumes/Both/one">Both</a></div></div></div></div>`],
  ['the title in a drawing comes first', `<html><body><svg><title>Creed » drawn</title></svg><div class="pgrid">${plainCard('Creed/aventus', 'Aventus', '')}</div></body></html>`],
  ['a title in the body', `<div class="pgrid">${plainCard('Tom_Ford/oud', 'Oud', '')}</div><title>Tom Ford » late</title>`],
  ['many cards of one house', titled('The House of Oud » Fragrances', Array.from({ length: 40 }, (_, i) => plainCard(`the-house-of-oud/perfume-${i}`, `Perfume ${i}`, '')).join(''))],
  ['a year and votes with a fraction', `<div class="pgrid"><div class="col"><div class="name"><a href="/Perfumes/Creed/aventus">Aventus</a> <span class="release_year">ca. 2010</span></div><div class="av_scent">8.4<span class="tv">8.900</span></div></div></div>`],
  ['a year beyond every number', `<div class="pgrid"><div class="col"><div class="name"><a href="/Perfumes/Creed/aventus">Aventus</a> <span class="release_year">${'1'.repeat(30)}</span></div><div class="av_scent">8.4<span class="tv">${'7'.repeat(22)}</span></div></div></div>`],
];

function listings() {
  const r = rng(20261206);
  const cases = LISTINGS.map(([name, input]) => ({ name, input, output: read(source.parseListing, input) }));
  for (let i = 0; i < 260; i++) {
    const input = listingPage(r, i % 26 === 25);
    cases.push({ name: `drawn ${i}`, input, output: read(source.parseListing, input) });
  }
  return cases;
}

// --- similar strips ---

const ALTS = [
  'Club de Nuit Intense Man (Eau de Toilette) by Armaf', 'Aventus by Creed', 'Aventus by Creed', 'Stand by Me by Hermès', 'Aventus (2010) by Creed', 'A (x) (y) by B',
  'A (b (c)) by D', 'Open (bracket by E', 'Close) bracket by F', 'Spaces (Eau de Parfum)   by G', '(Only brackets) by H', 'Aventus by ', ' by Creed', 'Aventus by   ',
  'Aventus By Creed', 'Aventus by Creed', 'No house at all', '', 'by', ' by ', 'Émoji 🧴 (Extrait) by Maison Tahité', 'Line\n(break)\n by House', 'Tab\tby\tHouse',
  'Trailing (x)  by Nbsp', 'Many (a) words (b) after by I', 'Brackets (in the house) by J (K)', null,
];
const SIM_SRCS = [
  `${MEDIA}perfumes/f7/f7f71f-club-de-nuit-intense-man-eau-de-toilette-armaf_1200.jpg?width=120`, `${MEDIA}perfumes/66/66dd48_aventus-creed_1200.jpg`, null, '',
  'https://evil.example/perfumes/50/50639a-x.jpg', `${MEDIA}nopic.png`, `${MEDIA}perfumes/AB/ABCDEF_UPPER.jpg?x`,
];
const LABELS = [
  null, null,
  '<div class="text-xs grey mt-0-5">Club de Nuit Intense Man <span class="text-2xs">Eau de Toilette</span></div>',
  '<div class="text-xs">Aventus</div>',
  '<div class="text-xs"> Labelled Name <span>Eau de Parfum</span> </div>',
  '<div class="text-xs"><span>Only A Variant</span></div>',
  '<div class="text-xs"></div>',
  '<div class="text-xs">First <span>one</span></div><div class="text-xs">Second <span>two</span></div>',
  '<div class="text-xs">Two spans <span>Eau de</span><span> Parfum</span></div>',
  '<div class="text-xs">Nested <span>outer <span>inner</span></span></div>',
  '<div class="text-xs"><b>Bold</b> label <span>   </span></div>',
  '<div class="text-xss">Not the class <span>x</span></div>',
  '<p class="grey text-xs"> Nbsp label <span> Extrait </span></p>',
  '<div><span class="text-xs">The label is a span <span>inside</span></span></div>',
];
const FILLS = [
  '<span class="fill" data-percentage="81.1"></span>', '<span class="fill" data-percentage="81.5"></span>', '<span class="fill" data-percentage="100"></span>', '',
  '<span class="fill" data-percentage=""></span>', '<span class="fill" data-percentage="abc"></span>', '<span class="fill" data-percentage="0.5"></span>',
  '<span class="fill" data-percentage="0.49"></span>', '<span class="fill" data-percentage="-5"></span>', '<span class="fill" data-percentage="1e2"></span>',
  '<span class="fill" data-percentage="50 %"></span>', '<span class="fill" data-percentage="99.5"></span>', '<span class="fill" data-percentage="2.5"></span>',
  '<span class="fill" data-percentage="12,5"></span>', '<span class="fill" data-percentage></span>', '<span data-percentage="7"></span><span data-percentage="70"></span>',
  '<span class="fill" data-percent="81"></span>', '<span class="fill" data-percentage="1.2.3"></span>', `<span class="fill" data-percentage="${'9'.repeat(400)}"></span>`,
  '<span class="fill" data-percentage="0"></span>', '<span class="fill" data-percentage=".4"></span>', '<span class="fill" data-percentage="33.335"></span>',
];

function simItem(r) {
  const alt = r.pick(ALTS);
  const src = r.pick(SIM_SRCS);
  const img = `<img${src === null ? '' : ` src="${src}"`}${alt === null ? '' : ` alt="${alt}"`}>`;
  const imgs = r.pick([img, img, img, `<a>${img}</a>`, `${img}<img src="${MEDIA}perfumes/00/000000_second.jpg" alt="Second by Image">`, '']);
  const label = r.pick(LABELS) ?? '';
  const fill = r.pick(FILLS);
  return r.pick([
    `<div class="sim_item">${imgs}\n      ${fill}\n      ${label}</div>`,
    `<div class="sim_item">${imgs}\n      ${fill}\n      ${label}</div>`,
    `<div class="sim_item">${imgs}\n      ${fill}\n      ${label}</div>`,
    `<div class="sim_item">${label}${fill}${imgs}</div>`,
    `<a class="sim_item small" href="#">${imgs}${fill}${label}</a>`,
    `<div class="sim_items">${imgs}${fill}${label}</div>`,
  ]);
}

const SIMILARS = [
  ['nothing', ''],
  ['jest: the strip of a detail page', `<div class="sim_item"><img src="${MEDIA}perfumes/f7/f7f71f-club-de-nuit-intense-man-eau-de-toilette-armaf_1200.jpg?width=120" alt="Club de Nuit Intense Man (Eau de Toilette) by Armaf">
      <span class="fill" data-percentage="81.1"></span>
      <div class="text-xs grey mt-0-5">Club de Nuit Intense Man <span class="text-2xs">Eau de Toilette</span></div></div>`],
  ['the share stands on the item itself', '<div class="sim_item" data-percentage="55"><img alt="Own Share by House"></div>'],
  ['an item inside an item', '<div class="sim_item"><img alt="Outer by House"><div class="sim_item"><img alt="Inner by House"><i data-percentage="12"></i></div></div>'],
  ['the same perfume twice', '<div class="sim_item"><img alt="Twin by House"></div><div class="sim_item"><img alt="Twin by House"></div>'],
  ['an entity in the name', '<div class="sim_item"><img alt="N&deg;5 &amp; Co (Eau de Parfum) by D&amp;G"><div class="text-xs">N&deg;5 &amp; Co <span>Eau de Parfum</span></div></div>'],
];

function similars() {
  const r = rng(1206);
  const cases = SIMILARS.map(([name, input]) => ({ name, input, output: read(source.parseSimilar, input) }));
  for (let i = 0; i < 240; i++) {
    const input = Array.from({ length: r.pick([1, 1, 2, 3]) }, () => simItem(r)).join('\n');
    cases.push({ name: `drawn ${i}`, input, output: read(source.parseSimilar, input) });
  }
  return cases;
}

// --- barcodes ---

/** The thirteenth digit of a barcode */
function checked(twelve) {
  const sum = [...twelve].reduce((total, digit, i) => total + Number(digit) * (i % 2 ? 3 : 1), 0);
  return `${twelve}${(10 - (sum % 10)) % 10}`;
}

function barcodes() {
  const r = rng(13);
  const meta = (code) => `<meta itemprop="gtin13" content="${code}">`;
  const inputs = [
    '', '<h1 class="p_name_h1">Sauvage</h1>',
    meta('3348901333030'), meta('3348901520195'), meta('3348901333031'), meta('334890133303'), meta('33489013330300'), meta('0000000000000'), meta('9999999999994'),
    meta('334890133303X'), meta(' 3348901333030'), meta('3348901333030 '), meta('３348901333030'), meta(''),
    '<meta itemprop="gtin13"content="3348901333030">',
    '<meta itemprop="gtin13"  content="3348901333030">',
    '<meta itemprop="gtin13"\n\t content="3348901333030">',
    '<meta itemprop="gtin13" content="3348901333030">',
    '<meta itemprop="gtin13"﻿content="3348901333030">',
    '<meta itemprop="gtin13"\u0085content="3348901333030">',
    '<meta itemprop="gtin13"​content="3348901333030">',
    "<meta itemprop='gtin13' content='3348901333030'>",
    '<meta content="3348901333030" itemprop="gtin13">',
    '<meta ITEMPROP="gtin13" content="3348901333030">',
    '<meta itemprop="GTIN13" content="3348901333030">',
    '<meta itemprop="gtin13" data-x="1" content="3348901333030">',
    '<meta itemprop="gtin12" content="334890133303">',
    `${meta('3348901333031')}${meta('3348901333030')}`,
    `${meta('3348901333030')}${meta('3348901333031')}`,
    `${meta('334890133303')}${meta('3348901520195')}`,
    `<!-- itemprop="gtin13" content="3348901520195" -->${meta('3348901333030')}`,
    `<script>var x = 'itemprop="gtin13" content="3348901520195"';</script>`,
    `<div itemscope itemtype="https://schema.org/Product"><meta itemprop="url" content="https://www.parfumo.com/Perfumes/Dior/Sauvage_Eau_de_Toilette">\n      ${meta('3348901333030')}</div>`,
  ];
  for (let i = 0; i < 160; i++) {
    const twelve = Array.from({ length: 12 }, () => r.below(10)).join('');
    const good = checked(twelve);
    // Mostly right; else one digit off, somewhere
    let code = good;
    if (r.chance(1, 3)) {
      const at = r.below(13);
      code = `${good.slice(0, at)}${(Number(good[at]) + 1 + r.below(9)) % 10}${good.slice(at + 1)}`;
    }
    inputs.push(r.chance(1, 4) ? `<html><body><h1>x</h1>${'<p>filler</p>'.repeat(r.below(40))}${meta(code)}</body></html>` : meta(code));
  }
  return inputs.map((input) => ({ input, output: source.parseBarcode(input) }));
}

// --- perfumers and the description ---

const HEADINGS = [
  '<h2 class="text-lg bold"> Perfumer </h2>', '<h2>Perfumers</h2>', '<h2>perfumer</h2>', '<h2>PERFUMERS</h2>', '<h2>\n\tPerfumer </h2>', '<h2><span>Perfumer</span></h2>',
  '<h2>Perf<b>umer</b>s</h2>', '<h2>Perfumer:</h2>', '<h2>The Perfumer</h2>', '<h2>Perfumerss</h2>', '<h2>Perfumerſ</h2>', '<h2>Per fumer</h2>', '<h3>Perfumer</h3>',
  '<h2></h2>', '<h2>Perfumer<!-- a comment --></h2>', '<h2>Perfumer<script>x</script></h2>', '<h2>Ratings</h2>',
];
const AFTER = [
  '<div><a href="https://www.parfumo.com/Perfumers/A">A One</a> <a href="https://www.parfumo.com/Perfumers/B">B Two</a></div>',
  '<div><a href="/Perfumers/A">A One</a></div>',
  '<div><a href="/Perfumers/A">  Spaced   Out  </a><a href="/Perfumers/B"> Nbsp </a></div>',
  '<div><a href="/Perfumers/A">Twice</a>, <a href="/Perfumers/A2">Twice</a> and <a href="/Perfumers/B">Once</a></div>',
  '<div><a href="/Perfumers/A"></a><a href="/Perfumers/B">   </a><a href="/Perfumers/C">Only Named</a></div>',
  '<div><a href="/perfumers/A">Lower Case Address</a></div>',
  '<div><a href="/Brands/A">Not A Perfumer</a><a>No Address</a></div>',
  '<div><p><span><a href="/Perfumers/A"><b>Deep</b> Down</a></span></p></div>',
  '<a href="/Perfumers/A">The Link Itself Comes Next</a>',
  'text only',
  '',
  '<!-- a comment --><div><a href="/Perfumers/A">After A Comment</a></div>',
  ' loose text <div><a href="/Perfumers/A">After Text</a></div>',
  '<div></div><div><a href="/Perfumers/A">In The Second Box</a></div>',
  '<div><a href="/Perfumers/A">Émoji 🧴 &amp; Co</a><a href="/Perfumers/B">Case</a><a href="/Perfumers/C">case</a></div>',
];
const DESCRIPTIONS = [
  null, null,
  '<span itemprop="description">A popular perfume. <span class="btn">Play</span></span>',
  '<div itemprop="description">Aventus is a popular perfume by Creed for men and was released in 2010.</div>',
  '<p itemprop="description">  Spaces \n and\tlines and no-break spaces  </p>',
  '<div itemprop="description">Kept <span>gone</span> kept <script>gone()</script><style>.gone{}</style> <b>bold kept</b></div>',
  '<div itemprop="description"><span>All of it gone</span></div>',
  '<div itemprop="description"></div>',
  '<div itemprop="description">First</div><div itemprop="description">Second</div>',
  '<div itemprop="Description">An upper-case value</div>',
  '<div ITEMPROP="description">An upper-case name</div>',
  '<div itemprop="description name">Two values</div>',
  '<meta itemprop="description" content="Not text">',
  '<div itemprop="description">Deep <i><em><span>gone</span> kept</em></i> &amp; entities &lt;b&gt;</div>',
  '<div itemprop="description">Émoji 🧴 separators and﻿feff</div>',
  '<div itemprop="description">Next line\u0085is no space; a zero​width space is none either</div>',
];

function extrasPage(r) {
  const heading = r.pick(HEADINGS);
  const after = r.pick(AFTER);
  const description = r.pick(DESCRIPTIONS) ?? '';
  const perfumers = r.pick([
    `${heading}${after}`, `${heading}${after}`, `${heading}${after}`, `${heading}\n      ${after}`, `<div>${heading}</div>${after}`, `${after}${heading}`,
    `<h2>Ratings</h2><div><a href="/Perfumers/X">Under Another Heading</a></div>${heading}${after}`,
    `${heading}${after}<h2>Perfumer</h2><div><a href="/Perfumers/Z">Under A Second Heading</a></div>`, '',
  ]);
  return r.chance(1, 2) ? `${description}\n      ${perfumers}` : `<html><body><main>${perfumers}<section>${description}</section></main></body></html>`;
}

const EXTRAS = [
  ['nothing', ''],
  ['jest: perfumers and the description', `<span itemprop="description">A popular perfume. <span class="btn">Play</span></span>
      <h2 class="text-lg bold"> Perfumer </h2><div><a href="https://www.parfumo.com/Perfumers/A">A One</a> <a href="https://www.parfumo.com/Perfumers/B">B Two</a></div>`],
  ['the heading is the last of its box', '<div><h2>Perfumer</h2></div><div><a href="/Perfumers/A">Not Next To It</a></div>'],
  ['the first heading that fits has nothing after it', '<section><h2>Perfumer</h2></section><h2>Perfumers</h2><div><a href="/Perfumers/A">Under The Second</a></div>'],
  ['the description holds the perfumers', '<div itemprop="description">By <h2>Perfumer</h2><div><a href="/Perfumers/A">A One</a></div></div>'],
];

function extras() {
  const r = rng(61);
  const cases = EXTRAS.map(([name, input]) => ({ name, input, output: source.parseDetailExtras(input) }));
  for (let i = 0; i < 220; i++) {
    const input = extrasPage(r);
    cases.push({ name: `drawn ${i}`, input, output: source.parseDetailExtras(input) });
  }
  return cases;
}

// ---------- requests ----------

const answers = { status: 404, body: '', redirect: '' };
const asked = [];
transport.noGap = true;
transport.get = async (url, request) => {
  asked.push({ url, ...(request?.proxy ? { proxy: request.proxy } : {}) });
  return typeof answers.next === 'function' ? answers.next(url) : answers;
};

async function requests() {
  const cases = [];
  const ask = async (input, call) => {
    forget();
    asked.length = 0;
    await call();
    cases.push({ input, output: asked[0].url });
  };
  const queries = [
    'aventus', 'creed aventus', '', ' ', 'tom ford oud wood', 'chanel n°5', "l'artisan parfumeur", 'dolce & gabbana', 'a+b=c', '50% off?', 'x/y#z', 'é ü ñ ß', '香水', '🧴',
    "!'()*", '-_.~', ';,/?:@&=+$', 'tab\there', 'line\nbreak', '"quoted"', '<b>', ' ', 'İstanbul', 'a%20b',
  ];
  for (const query of queries) await ask({ fn: 'searchSource', query }, () => source.searchSource(query));
  for (const category of ['mens', 'womens', 'unisex', 'all', '']) {
    for (const production of ['all', 'in-production', 'discontinued', 'other']) {
      for (const edition of ['all', 'regular', 'limited', 'collectors', 'other']) {
        for (const page of [0, 1, 2, 17]) {
          await ask({ fn: 'rankingSource', category, page, production, edition }, () => source.rankingSource(category, page, production, edition));
        }
      }
    }
  }
  const brands = ['Creed', 'Tom Ford', '  Tom   Ford  ', 'Dolce & Gabbana', "L'Artisan Parfumeur", 'Hermès', 'Maison Tahité', 'D.S. & Durga', '4711', 'a/b?c#d', '', '日本 香水', 'Tab\tand\nline', '100%'];
  const slugs = [null, undefined, '', 'maison-tahite', 'Tom_Ford', 'L%27Artisan_Parfumeur', 'Hermès', 'with space', 'with/slash', 'with?query', 'with#hash', 'tab\there', 'nbsp here', '%', '-'];
  for (const brand of brands) {
    for (const slug of slugs) {
      for (const page of slug === 'maison-tahite' || slug === null ? [1, 2, 0] : [1]) {
        await ask({ fn: 'brandSource', brand, page, slug: slug ?? null, ...(slug === undefined ? { noSlug: true } : {}) }, () => source.brandSource(brand, page, 'waiting', slug));
      }
    }
  }
  return cases;
}

async function fetches() {
  const cases = [];
  const url = `${BASE_URL}/Perfumes/Creed/aventus`;
  const page = '<html><h1 class="p_name_h1">Aventus</h1> é 🧴</html>';
  const responses = [
    [{ status: 200, body: page, redirect: '' }],
    [{ status: 200, body: '', redirect: '' }],
    [{ status: 404, body: 'gone', redirect: '' }],
    [{ status: 500, body: 'broken', redirect: '' }],
    [{ status: 410, body: '', redirect: '' }],
    [{ status: 204, body: '', redirect: '' }],
    [{ status: 429, body: '', redirect: '' }],
    [{ status: 403, body: '', redirect: '' }],
    [{ status: 200, body: '<title>Just a moment...</title>', redirect: '' }],
    [{ status: 301, body: '', redirect: `${BASE_URL}/Perfumes/Creed/Aventus` }, { status: 200, body: page, redirect: '' }],
    [{ status: 302, body: '', redirect: '/Perfumes/Creed/Aventus' }, { status: 404, body: '', redirect: '' }],
    [{ status: 301, body: '', redirect: '/' }, { status: 200, body: 'the front page', redirect: '' }],
    [{ status: 301, body: '', redirect: 'https://example.com/elsewhere' }],
    [{ status: 301, body: '', redirect: '/a' }, { status: 302, body: '', redirect: '/b' }],
    [{ status: 301, body: '', redirect: '/a' }, { status: 503, body: '', redirect: '' }],
    [{ status: 301, body: '', redirect: '' }, { status: 200, body: 'the same address again', redirect: '' }],
  ];
  for (const needs of [null, '', 'p_name_h1', 'not there', 'é 🧴', 'P_NAME_H1']) {
    for (const response of responses) {
      for (const asker of ['waiting', 'background']) {
        forget();
        asked.length = 0;
        let turn = 0;
        answers.next = () => response[turn++] ?? { status: 599, body: 'asked too often', redirect: '' };
        let output;
        try {
          output = { html: await source.fetchHtml(url, needs ?? undefined, asker) };
        } catch (err) {
          output = { error: err.message, busy: err instanceof SourceBusyError };
        }
        output.asked = asked.map((one) => one.url);
        cases.push({ input: { url, needs, asker, response }, output });
      }
    }
  }
  delete answers.next;
  return cases;
}

// ---------- the ways and their paces ----------

async function ways() {
  const out = [];
  const realNow = Date.now;
  const realTimeout = global.setTimeout;
  for (const market of ['us', 'eu']) {
    const way = source.routeTo(market);
    forget();
    asked.length = 0;
    await source.fetchHtml(`${BASE_URL}/x`, undefined, 'waiting', way ?? undefined).catch(() => undefined);
    const sent = { ...asked[0] };
    // How many requests of an age fill a window, for each urgency: the first count at which no more is left
    const now = Math.floor(Date.now() / 1000);
    const budget = [];
    for (const age of [0, 61, 601, 3601, 86401]) {
      for (const urgency of ['waiting', 'background']) {
        forget();
        let full = null;
        for (let made = 0; made <= 420 && full === null; made++) {
          if (!way.budgetLeft(urgency)) full = made;
          else mem.prepare('INSERT INTO upstream_requests (source, at) VALUES (?, ?)').run(way.name, now - age);
        }
        budget.push({ age, urgency, full });
      }
    }
    // The pause after each of eight refusals in a row, in seconds
    forget();
    const pauses = [];
    answers.next = () => ({ status: 429, body: '', redirect: '' });
    for (let i = 0; i < 8; i++) {
      // The pause is ended, its count kept; the requests made so far are forgotten (the budget is not asked here)
      mem.prepare("UPDATE upstream_state SET value = '0' WHERE key = ?").run(`${way.name}:paused_until`);
      mem.prepare('DELETE FROM upstream_requests').run();
      await way.get(`${BASE_URL}/x`, 'waiting').catch(() => undefined);
      pauses.push(way.pausedFor());
    }
    delete answers.next;
    // The gap between two requests, on a clock that only timers move
    forget();
    let clock = realNow();
    Date.now = () => clock;
    global.setTimeout = (fn, ms, ...rest) => realTimeout(() => { clock += ms; fn(...rest); }, 0);
    transport.noGap = false;
    const at = [];
    const get = transport.get;
    transport.get = async (url, request) => { at.push(clock); return get(url, request); };
    await way.get(`${BASE_URL}/x`, 'waiting');
    await way.get(`${BASE_URL}/x`, 'waiting');
    transport.get = get;
    transport.noGap = true;
    global.setTimeout = realTimeout;
    Date.now = realNow;
    out.push({ input: market, output: { name: way.name, home: source.HOME_MARKET === market, ...sent, budget, pauses, gapMs: at[1] - at[0] } });
  }
  return out;
}

// ---------- the corpus ----------

function corpus() {
  return fs
    .readdirSync(CORPUS)
    .filter((file) => file.endsWith('.html'))
    .map((file) => file.slice(0, -5))
    .sort()
    .map((page) => {
      const html = fs.readFileSync(path.join(CORPUS, `${page}.html`), 'utf8');
      return {
        page,
        listing: read(source.parseListing, html),
        similar: source.parseSimilar(html),
        barcode: source.parseBarcode(html),
        extras: source.parseDetailExtras(html),
      };
    });
}

(async () => {
  write('listing', listings());
  write('similar', similars());
  write('barcode', barcodes());
  write('extras', extras());
  write('corpus', corpus());
  write('requests', await requests());
  write('fetch_html', await fetches());
  write('ways', await ways());
})().catch((err) => {
  console.error(err);
  process.exit(1);
});
