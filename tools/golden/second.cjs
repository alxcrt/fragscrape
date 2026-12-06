'use strict';
// Golden data for src/catalog/second.rs: what the TypeScript's second.ts answers.
//
//   mise exec node@22 -- node tools/golden/second.cjs
//
// Writes tests/golden/second/:
//
//   brand_page.json         parseBrandPage over pages composed here (links in every form the
//                           reader tells apart, by hand and drawn from a seed)
//   brand_page_large.json   parseBrandPage over a listing of more perfumes than one is read for
//   detail_page.json        parseDetailPage over composed pages
//   brand_url.json          the address a brand's listing is asked at (null: none is asked)
//   ways.json               the source's pace: budget, pauses, gap
//   scenarios.json          what the functions that combine requests and the store do: the same
//                           steps are run against the TypeScript here and against Rust in the
//                           test, and the answers, the requests made, the warnings logged and
//                           the rows left in second_brand, second_link and second_detail compared
//
// A scenario is { name, pages, steps, output }. Its steps are told in `run` below; `output` is
// { steps: [what each step answered], asked, warned, rows }. Times in rows are whole hours
// before now, so a run on another day writes the same file.
//
// Reaches nothing but the oracle's dist/ and node_modules/: the transport, the log, the
// configuration and the database (in memory) are stand-ins. No page is downloaded: every page
// is composed here from what the Jest tests and the parser show of the source's pages.

const fs = require('node:fs');
const path = require('node:path');

const ORACLE = require('../e2e/lib/common.cjs').oraclePath();
const GOLDEN = path.join(__dirname, '..', '..', 'tests', 'golden', 'second');
const HOST = 'https://www.fragrantica.com';

function replace(file, exports) {
  const id = require.resolve(file);
  require.cache[id] = { id, filename: id, loaded: true, exports, children: [], paths: [] };
}
const quiet = () => {};
let warned = [];
replace(`${ORACLE}/dist/utils/logger.js`, { __esModule: true, default: { error: quiet, warn: (message) => warned.push(String(message)), info: quiet, debug: quiet } });
replace(`${ORACLE}/dist/config/config.js`, { __esModule: true, default: { scraper: { baseUrl: 'https://www.parfumo.com' }, offers: { homeMarket: 'us', proxies: {} } } });

const Database = require(`${ORACLE}/node_modules/better-sqlite3`);
const mem = new Database(':memory:');
require(`${ORACLE}/dist/database/database.js`).default.db = mem;
const catalog = require(`${ORACLE}/dist/catalog/catalog.js`);
catalog.initCatalog();
const { transport, SourceBusyError } = require(`${ORACLE}/dist/catalog/upstream.js`);
const second = require(`${ORACLE}/dist/catalog/second.js`);

const { rng } = require('./text-corpus.cjs');

function write(name, cases) {
  fs.mkdirSync(GOLDEN, { recursive: true });
  fs.writeFileSync(path.join(GOLDEN, `${name}.json`), `${JSON.stringify(cases, null, 1)}\n`);
  console.log(`second/${name}\t${cases.length}`);
}

// ---------- brand listings ----------

const a = (href, title, text = 'x') => `<a href="${href}"${title === undefined ? '' : ` title="${title}"`}>${text}</a>`;

/** Addresses: [how it is written, why it is here] */
const ADDRESSES = [
  '/perfume/Le-Labo/Another-13-10131.html',
  '/perfume/Le-Labo/Santal-33-12201.html',
  '/perfume/Le-Labo/Lys-41-Perfume-Oil-17277.html',
  '/perfume/Herm%C3%A8s/Terre-d-Herm%C3%A8s-17.html',
  '/perfume/Dr.-Vranjes/Oud_Nobile~2-4521.html',
  '/perfume/le-labo/lower-house-31.html',
  '/perfume/LE-LABO/UPPER-HOUSE-32.html',
  '/perfume/Le-Labo/Another.html',
  '/perfume/Le-Labo/Ten-Digits-1234567890.html',
  '/perfume/Le-Labo/Nine-Digits-123456789.html',
  '/perfume/Le-Labo/Zeros-007.html',
  '/perfume/Le-Labo/Seven-7.html',
  '/perfume/Le-Labo/Nought-0.html',
  '/perfume/Le-Labo/-5.html',
  '/perfume/Le-Labo/5.html',
  '/perfume/Le-Labo/13-55.html',
  '/perfume/Le-Labo/x/Deeper-61.html',
  '/perfume/Le-Labo/../../evil-1.html',
  '/perfume/Le-Labo/Query-62.html?x=1',
  '/perfume/Le-Labo/Fragment-63.html#top',
  '/perfume/Le-Labo/Upper-64.HTML',
  '/Perfume/Le-Labo/Capital-65.html',
  'perfume/Le-Labo/Relative-66.html',
  'https://www.fragrantica.com/perfume/Le-Labo/Whole-67.html',
  '/perfume/Le Labo/Space-68.html',
  '/perfume/Hermès/Accent-69.html',
  '/perfume/Le-Labo/A&amp;B-70.html',
  '/perfume/Le-Labo/Entity&#45;71.html',
  '/perfume/Le-Labo/Trailing-72.html ',
  '/perfume/Le-Labo/Line-73.html\n',
  '/perfume//No-House-74.html',
  '/perfume/H/a.html-75.html',
  '/perfume/Le-Labo/Dots...-76.html',
  '/perfume/Le-Labo/Minus--77.html',
  '/perfume/Le-Labo/Sign-+78.html',
  '/perfume/Le-Labo/Wide-７９.html',
  '/perfume/Le-Labo/',
  '/perfume/',
  '/perfume/Le-Labo',
  '',
];

/** Titles, written as the page has them (entities and all) */
const TITLES = [
  'Le Labo Another 13 unisex 2010',
  'Le Labo Lys 41 female 2013',
  'Le Labo Santal 33 male 1999',
  'Le Labo Rose 31 male',
  'Le Labo Lys 41 Perfume Oil unisex &nbsp;',
  'Le Labo The Noir 29 unisex 2015',
  'Le Labo Bergamote 22 male2010',
  'Le Labo Neroli 36 female  2006',
  'Le Labo Iris 39 female\n2006',
  'Le Labo\nPatchouli 24 unisex 2006',
  'Le Labo Vetiver 46\nunisex 2006',
  'Le Labo Oud 27 unisex 1899',
  'Le Labo Jasmin 17 unisex 2100',
  'Le Labo Labdanum 18 unisex 20100',
  'Le Labo Ylang 49 Unisex 2013',
  'Le Labo Ambrette 9',
  '',
  'unisex 2010',
  ' unisex 2010',
  'x unisex 2010',
  'Le Labo unisex 2010',
  'Le  Labo \t Tonka 25 unisex 2018',
  'Le﻿Labo Baie 19 unisex 2019',
  '  Le Labo Thé Matcha 26 unisex 2021  ',
  'Le Labo Fleur d&#039;Oranger 27 unisex 2006',
  'Le Labo Fleur d&#x27;Oranger 27 unisex 2006',
  'Le Labo &quot;Quoted&quot; unisex 2006',
  'Le Labo Caf&eacute; unisex 2006',
  'Le Labo A &amp B unisex 2006',
  'Le Labo male female 2001',
  'Le Labo female male',
  'Le Labo unisexfemale 2001',
  'Le Labo Xfemale 2001',
  'Le Labo 2001 unisex',
  'Le Labo Year 1999 male 2001',
  'Le Labo 2010',
  'Dolce&amp;Gabbana Light Blue female 2001',
  'Dolce &amp; Gabbana The One male 2008',
  'D.S. &amp; Durga Radio Bombay unisex 2016',
  'By Kilian Angels\' Share unisex 2020',
  'Hermès Terre d\'Hermès male 2006',
  'Viktor and Rolf Flowerbomb female 2005',
  'Totally Other Name unisex 2010',
  'LE LABO Shouted unisex 2010',
  'le labo whispered unisex 2010',
  'Lé Labö Accented unisex 2010',
  `Le Labo ${'Very Long Name '.repeat(20)}unisex 2010`,
  `Le Labo ${'é'.repeat(250)} unisex 2010`,
  'Le Labo 香水 unisex 2010',
  'Le Labo Bottle 🧴 unisex 2010',
  'The Dua Brand Scent 12 unisex 2024',
];

const HOUSES = ['Le-Labo', 'Le-Labo', 'Le-Labo', 'le-labo', 'Dolce-Gabbana', 'DS-Durga', 'By-Kilian', 'Herm%C3%A8s', 'Viktor-Rolf', 'The-Dua-Brand', 'Other-House', 'A', '-', '4711'];
const NAMES = ['Another-13', 'Santal-33', 'Lys-41', 'Light-Blue', 'The-One', 'Radio-Bombay', 'Angels-Share', 'Terre-d-Herm%C3%A8s', 'Flowerbomb', 'Scent-12', 'X', '1', 'Eau_de.Parfum~'];
const SLUGS = [null, null, 'Le-Labo', 'le-labo', 'LE-LABO', 'Dolce-Gabbana', 'Herm%C3%A8s', 'herm%c3%a8s', 'Hermès', '', 'Nobody', 'K', 'K'];
const BETWEEN = [
  '\n', ' ', '<div class="tw-gridlist-card-base"><source type="image/avif" srcset="https://fimgs.net/mdimg/perfume-thumbs/dark-270x270.1.avif 1x"></div>',
  '<!-- <a href="/perfume/Le-Labo/In-A-Comment-9001.html" title="Le Labo In A Comment unisex 2010">x</a> -->',
  '<script>var s = \'<a href="/perfume/Le-Labo/In-A-Script-9002.html" title="Le Labo In A Script unisex 2010">x</a>\';</script>',
  '<style>a[href="/perfume/Le-Labo/In-A-Style-9003.html"] { color: red }</style>',
  '<textarea><a href="/perfume/Le-Labo/In-A-Textarea-9004.html" title="Le Labo In A Textarea unisex 2010">x</a></textarea>',
  '<title><a href="/perfume/Le-Labo/In-A-Title-9005.html" title="Le Labo In A Title unisex 2010">x</a></title>',
  '<a href="/designers/Le-Labo.html" title="Le Labo">x</a>',
  '<link href="/perfume/Le-Labo/A-Link-9006.html" title="Le Labo A Link unisex 2010">',
  '<area href="/perfume/Le-Labo/An-Area-9007.html" title="Le Labo An Area unisex 2010">',
  '<A HREF="/perfume/Le-Labo/Shouted-Tag-9008.html" TITLE="Le Labo Shouted Tag unisex 2010">x</A>',
  '<a title="Le Labo Title First unisex 2010" class="x" href="/perfume/Le-Labo/Title-First-9009.html">x</a>',
  '<a href=\'/perfume/Le-Labo/Single-Quotes-9010.html\' title=\'Le Labo Single Quotes unisex 2010\'>x</a>',
  '<a href=/perfume/Le-Labo/No-Quotes-9011.html title=LeLabo>x</a>',
  '<a href="/perfume/Le-Labo/No-Value-9012.html" title>x</a>',
  '<a href="/perfume/Le-Labo/Twice-9013.html" title="Le Labo First Title unisex 2010" title="Le Labo Second Title male 1999">x</a>',
  '<a href="/perfume/Le-Labo/Two-Addresses-9014.html" href="/perfume/Le-Labo/Second-Address-9015.html" title="Le Labo Two Addresses unisex 2010">x</a>',
  '<a href="/perfume/Le-Labo/Closed-9016.html" title="Le Labo Closed unisex 2010"/>',
  '<a href="/perfume/Le-Labo/No-Title-9017.html">x</a>',
  '<a title="Le Labo No Address unisex 2010">x</a>',
  '<a href="/perfume/Le-Labo/Cut-9018.html" title="Le Labo Cut unisex 2010"',
  '<p>text with < and > and &amp; in it</p>',
  '<a\nhref="/perfume/Le-Labo/Lines-9019.html"\n\ttitle="Le Labo Lines unisex 2010"\n>x</a>',
];

function brandPages() {
  const cases = [];
  const add = (name, html, slug = null) => cases.push({ name, input: { html, slug }, output: second.parseBrandPage(html, slug === null ? undefined : slug) });
  // The pages of the Jest tests
  add('jest: reads name, year and gender from each perfume link', `
      <a href="/perfume/Le-Labo/Another-13-10131.html" title="Le Labo Another 13 unisex 2010">x</a>
      <a href="/perfume/Le-Labo/Another-13-10131.html" title="Le Labo Another 13 unisex 2010">again</a>
      <a href="/perfume/Le-Labo/Lys-41-18923.html" title="Le Labo Lys 41 female 2013">x</a>
      <a href="/perfume/Le-Labo/Fleur-d-Oranger-27-6340.html" title="Le Labo Fleur d&#039;Oranger 27 unisex 2006">x</a>
      <a href="/perfume/Le-Labo/Lys-41-Perfume-Oil-17277.html" title="Le Labo Lys 41 Perfume Oil unisex &nbsp;">x</a>
      <a href="/perfume/Le-Labo/../../evil-1.html" title="Le Labo Evil unisex 2000">x</a>
      <a href="/designers/Le-Labo.html" title="Le Labo">x</a>`);
  const twoHouses = '<a href="/perfume/Le-Labo/Santal-33-12201.html" title="Le Labo Santal 33 unisex 2011">x</a>'
    + '<a href="/perfume/Other-House/Santal-33-5.html" title="Other House Santal 33 unisex 2011">popular</a>';
  add('jest: leaves out links to other brands', twoHouses, 'Le-Labo');
  add('jest: all brands without the page brand', twoHouses);
  add('jest: strips a brand written differently', '<a href="/perfume/Dolce-Gabbana/Light-Blue-485.html" title="Dolce&amp;Gabbana Light Blue female 2001">x</a>');
  add('nothing', '');
  add('no links', '<html><body><p>No perfumes.</p></body></html>');
  // Every address under one title, every title under one address
  ADDRESSES.forEach((href, i) => add(`address ${i}: ${JSON.stringify(href)}`, a(href, 'Le Labo Some Name unisex 2010')));
  TITLES.forEach((title, i) => add(`title ${i}: ${JSON.stringify(title.slice(0, 60))}`, a('/perfume/Le-Labo/In-The-Address-501.html', title)));
  add('all addresses on one page', ADDRESSES.map((href, i) => a(href, `Le Labo Name ${i} unisex 2010`)).join('\n'));
  add('all titles on one page', TITLES.map((title, i) => a(`/perfume/Le-Labo/Name-${i}-${600 + i}.html`, title)).join('\n'));
  BETWEEN.forEach((piece, i) => add(`piece ${i}`, `${a('/perfume/Le-Labo/Before-1.html', 'Le Labo Before unisex 2010')}${piece}${a('/perfume/Le-Labo/After-2.html', 'Le Labo After male 2011')}`));
  // The title's brand against the address's house, for every house
  for (const house of HOUSES) {
    add(`house ${house}`, TITLES.slice(36, 46).map((title, i) => a(`/perfume/${house}/Name-${i}-${700 + i}.html`, title)).join(''));
  }
  // The page's brand, given in every way
  const mixed = HOUSES.map((house, i) => a(`/perfume/${house}/Name-${i}-${800 + i}.html`, `${house.replace(/-/g, ' ')} Name ${i} unisex 2010`)).join('')
    + a('/perfume/k/Kelvin-899.html', 'K Kelvin unisex 2010');
  for (const slug of SLUGS) add(`slug ${JSON.stringify(slug)}`, mixed, slug);
  // One page number twice, under other names and houses: the first counts
  add('one number twice', a('/perfume/Le-Labo/First-5.html', 'Le Labo First unisex 2010') + a('/perfume/Other-House/Second-5.html', 'Other House Second male 2011')
    + a('/perfume/Le-Labo/Third-005.html', 'Le Labo Third male 2012') + a('/perfume/Le-Labo/Fourth-6.html', 'Le Labo Fourth male 2012'));
  add('one number twice, the first of another house', a('/perfume/Other-House/Second-5.html', 'Other House Second male 2011') + a('/perfume/Le-Labo/First-5.html', 'Le Labo First unisex 2010'), 'Le-Labo');
  // The house's name at the front of the title: found again for the next link, and when it changes
  add('houses in turn', ['Le-Labo', 'By-Kilian', 'Le-Labo', 'Le-Labo', 'By-Kilian'].map((house, i) => a(`/perfume/${house}/N-${i}-${900 + i}.html`, `${house.replace(/-/g, ' ')} Name ${i} unisex 2010`)).join(''));
  add('one house, its name written in turn in two ways', ['Le Labo', 'LeLabo', 'Le Labo', 'Le-Labo', 'Le', 'Le Labo Le Labo', 'Le Labo'].map((brand, i) => a(`/perfume/Le-Labo/N-${i}-${920 + i}.html`, `${brand} Name ${i} unisex 2010`)).join(''));
  add('a title of the name alone after one with it', a('/perfume/Le-Labo/A-941.html', 'Le Labo A unisex 2010') + a('/perfume/Le-Labo/B-942.html', 'Le Labo unisex 2010') + a('/perfume/Le-Labo/C-943.html', 'Le unisex 2010'));
  add('a house of "and" alone', a('/perfume/and/A-951.html', 'and A unisex 2010') + a('/perfume/-/B-952.html', '&amp; B unisex 2010') + a('/perfume/and/C-953.html', 'The and C unisex 2010'));
  // Drawn from a seed
  const r = rng(20261206);
  for (let page = 0; page < 60; page++) {
    const links = [];
    const count = 3 + r.below(30);
    for (let i = 0; i < count; i++) {
      const house = r.pick(HOUSES);
      const href = r.chance(1, 6) ? r.pick(ADDRESSES) : `/perfume/${house}/${r.pick(NAMES)}-${1 + r.below(25)}.html`;
      const title = r.chance(1, 3) ? r.pick(TITLES) : `${house.replace(/-/g, ' ')} ${r.pick(NAMES).replace(/-/g, ' ')} ${r.pick(['unisex', 'female', 'male', 'Unisex', ''])} ${r.pick(['2010', '1987', '2024', '', '1899'])}`;
      links.push(r.chance(1, 12) ? r.pick(BETWEEN) : a(href, title));
      if (r.chance(1, 4)) links.push(r.pick(BETWEEN));
    }
    add(`drawn ${page}`, links.join(r.pick(['', '\n', ' '])), r.pick(SLUGS));
  }
  return cases;
}

/** A listing of more perfumes than one is read for: told by its rule, not written out. */
function largeBrandPage() {
  const input = { count: 5200, card: '<a href="/perfume/Big-House/Scent-{n}-{n}.html" title="Big House Scent {n} unisex 2024">Scent {n}</a>\n' };
  const html = Array.from({ length: input.count }, (_, i) => input.card.replaceAll('{n}', String(i + 1))).join('');
  const entries = second.parseBrandPage(html, 'Big-House');
  return [{ input, output: { count: entries.length, first: entries[0], last: entries[entries.length - 1] } }];
}

// ---------- detail pages ----------

const RATINGS = [
  '<span itemprop="ratingValue">4.01</span>', '<span itemprop="ratingValue">4,01</span>', '<span itemprop="ratingValue">5</span>',
  '<span itemprop="ratingValue">5.0001</span>', '<span itemprop="ratingValue">0</span>', '<span itemprop="ratingValue">-1</span>',
  '<span itemprop="ratingValue">abc</span>', '<span itemprop="ratingValue"> 3.5 stars</span>', '<span itemprop="ratingValue">.5</span>',
  '<span itemprop="ratingValue">1e0</span>', '<span itemprop="ratingValue">Infinity</span>', '<span itemprop="ratingValue"><b>4</b>.2</span>',
  '<span itemprop="ratingValue">3.3</span><span itemprop="ratingValue">4.4</span>', '<meta itemprop="ratingValue" content="4.5">',
  '<span itemprop="ratingvalue">4.1</span>', '<span ITEMPROP="ratingValue">4.6</span>', '<span itemprop="ratingValue">\n 2.75\n</span>', '',
];
const COUNTS = [
  '<span itemprop="ratingCount" content="9925">9,925</span>', '<span itemprop="ratingCount" content="9,925">9,925</span>',
  '<span itemprop="ratingCount" content="0">0</span>', '<span itemprop="ratingCount" content="-5">5</span>', '<span itemprop="ratingCount" content="">7</span>',
  '<span itemprop="ratingCount">7</span>', '<span itemprop="ratingCount" content="12abc">x</span>', '<span itemprop="ratingCount" content=" 42">x</span>',
  '<span itemprop="ratingCount" content="4.9e3">x</span>', '<span itemprop="ratingCount" content="9007199254740992">x</span>',
  '<meta itemprop="ratingCount" content="1000">', '<span itemprop="ratingCount" content="1">x</span><span itemprop="ratingCount" content="2">x</span>',
  '<span itemprop="ratingCount" content="+15">x</span>', '',
];
const link = (query) => `<a href="/accords-search/?${query}">Search by accords</a>`;
const ACCORDS = [
  link('musky=100&amp;amber=74&amp;woody=51&amp;white+floral=20&amp;f_from_perfume_id=10131'),
  link('WOODY=10&amp;fresh%20spicy=30&amp;sweet-ish=5&amp;a=5&amp;ab=6'),
  link(`${'a'.repeat(31)}=1&amp;${'b'.repeat(32)}=2&amp;1woody=5&amp;wo0dy=5&amp;caf%C3%A9=5`),
  link('white++floral=7&amp;+leading=5&amp;trailing+=6&amp;f_x=5&amp;F_x=5&amp;fx=4'),
  link('musky=100&amp;musky=50&amp;amber=50&amp;woody=50&amp;citrus=50'),
  link('empty=&amp;word=abc&amp;point=74.9&amp;minus=-1&amp;over=101&amp;full=100&amp;none=0&amp;negative-nought=-0'),
  link('plus=+5&amp;coded-plus=%2B5&amp;exponent=1e2&amp;hex=0x10&amp;alone&amp;spaced=%2042'),
  link(Array.from({ length: 26 }, (_, i) => `accord ${String.fromCharCode(97 + i)}=${[50, 80, 50, 20][i % 4]}`).join('&amp;').replace(/ /g, '+')),
  '<a href="https://www.fragrantica.com/accords-search/?rose=90&amp;oud=80">x</a>',
  '<a href="/accords-search/?woody=50?amber=40&amp;musky=30">x</a>',
  '<a href="/x?y=1/accords-search/?woody=50">x</a>',
  '<a href="/accords-search/?woody=50#top">x</a>',
  `${link('first=1')}${link('second=2')}`,
  '<a href="/accords-search/">x</a>' + link('after+a+link+without=3'),
  '<area href="/accords-search/?area=1">',
  link('wood%ZZy=5&amp;br%E9=6&amp;fine=7'),
  link('a=1;bb=2&amp;cc=3;dd=4'),
  link('&amp;&amp;sweet=9&amp;=5&amp;==&amp;sour==8'),
  link('powdery=7&amp;aromatic=7&amp;green=7&amp;fresh=9&amp;soft-spicy=8&amp;warm--spicy=8&amp;x-=3&amp;-x=3'),
  link(''),
  link('tab%09name=4&amp;new%0Aline=5&amp;nb%C2%A0sp=6'),
  '<a HREF="/accords-search/?shouted=5">x</a>',
  '',
];
const label = (text) => `<span class="pyramid-note-label">${text}</span>`;
const level = (which, labels) => `<pyramid-level-new notes="${which}">${labels.map(label).join('')}</pyramid-level-new>`;
const NOTES = [
  level('top', [' Pear ', 'Citruses']) + level('middle', ['Ambrette (Musk Mallow)']) + level('base', ['Iso E Super', 'Iso E Super']),
  level('top', ['Bergamot']),
  level('middle', ['Rose', 'Jasmine']),
  level('base', ['Musk']) + level('base', ['Amber', 'Musk']),
  level('Top', ['Capital Level']) + label('Loose'),
  level('heart', ['Unknown Level']),
  level('top', []) + level('middle', []) + level('base', []),
  level('top', ['']) + label('Only Loose'),
  level('top', ['Pear']) + label('Loose Beside A Pyramid'),
  label('Vetiver') + label('Cedar'),
  label('Vetiver') + label(' Vetiver ') + label('vetiver') + label(''),
  level('top', Array.from({ length: 45 }, (_, i) => `Note ${i}`)),
  Array.from({ length: 45 }, (_, i) => label(`Flat ${i % 43}`)).join(''),
  level('top', ['x'.repeat(100), `${'y'.repeat(80)}1`, `${'y'.repeat(80)}2`, `${'é'.repeat(79)}ab`]),
  level('top', ['<b>Bold</b> <i>Note</i>', 'Two\n   Lines', 'Caf&eacute; &amp; Cr&egrave;me', ' Spaced ']),
  `<pyramid-level-new notes="top"><div><div>${label('Deep')}</div></div></pyramid-level-new>`,
  `<pyramid-level-new notes="top"><span class="note pyramid-note-label big">Two Classes</span><span class="pyramid-note-labels">Other Class</span></pyramid-level-new>`,
  `<pyramid-level-new notes="top">${label(`Outer ${label('Inner')}`)}</pyramid-level-new>`,
  `<pyramid-level-new NOTES="base">${label('Shouted Attribute')}</pyramid-level-new>`,
  `<div notes="top">${label('Not A Pyramid')}</div>`,
  '',
];
const nose = (href) => `<a href="${href}">x</a>`;
const NOSES = [
  '<a href="/noses/">Perfumers</a><a href="/noses/Nathalie_Lorson.html">x</a>',
  nose('/noses/Jean-Claude_Ellena.html') + nose('/noses/Fran%C3%A7ois_Demachy.html'),
  nose('/noses/Bad%ZZ_Name.html') + nose('/noses/Bad%E9.html'),
  nose('/noses/A__B.html') + nose('/noses/_Edge_.html') + nose('/noses/A_B.html'),
  nose('/noses/.html') + nose('/noses/_.html') + nose('/noses/%20.html'),
  nose('/noses/Twice.html') + nose('/noses/Twice.html') + nose('/noses/Once.html'),
  Array.from({ length: 8 }, (_, i) => nose(`/noses/Nose_${i}.html`)).join(''),
  nose('/Noses/Capital.html') + nose('https://www.fragrantica.com/noses/Whole.html') + nose('/noses/Query.html?y') + nose('/noses/Deep/Er.html'),
  nose(`/noses/${'Long_'.repeat(30)}.html`),
  nose('/noses/Dot.html.html') + nose('/noses//noses/Twice_Prefixed.html'),
  nose('/noses/Jos%C3%A9&amp;Co.html') + nose('/noses/Mar&iacute;a.html'),
  '<area href="/noses/An_Area.html">' + nose('/noses/After_It.html'),
  '',
];
const WHO = [
  '<h1>Another 13 Le Labo <span>for women and men</span></h1>', '<h1>X <span>for women</span></h1>', '<h1>X <span>for men</span></h1>',
  '<h1>X <span>FOR WOMEN AND MEN</span></h1>', '<h1>X <span>for</span> <span>women</span></h1>', '<h1>X <span>for wo<b>men</b></span></h1>',
  '<h1>X for men</h1>', '<h1>X</h1><span>for men</span>', '<h1>X <span>for women</span></h1><h1>Y <span>for men</span></h1>',
  '<h1>X <span>for women  and men</span></h1>', '<h1>X <span>for children</span></h1>', '<h1>X <span>for men and women</span></h1>',
  '<h1>X <span>for <span>men</span></span></h1>', '<h1>X <span>for women</span> <span>and men</span></h1>', '<h1>X <span>for women</span><span> and men</span></h1>',
  '<h1><span></span></h1>', '<h2>X <span>for men</span></h2>', '<h1>X <span>Men</span></h1>', '<h1>X <span>for WoMen And mEn</span></h1>', '',
];

function detailPages() {
  const cases = [];
  const add = (name, html) => cases.push({ name, input: html, output: second.parseDetailPage(html) });
  add('jest: reads rating, accords, notes, perfumer and gender', `
    <h1>Another 13 Le Labo <span>for women and men</span></h1>
    <p itemprop="aggregateRating"><span itemprop="ratingValue">4.01</span> out of <span itemprop="bestRating">5</span>
      with <span itemprop="ratingCount" content="9925">9,925</span> votes</p>
    <a href="/accords-search/?musky=100&amp;amber=74&amp;woody=51&amp;white+floral=20&amp;f_from_perfume_id=10131">Search by accords</a>
    <pyramid-level-new notes="top"><span class="pyramid-note-label"> Pear </span><span class="pyramid-note-label">Citruses</span></pyramid-level-new>
    <pyramid-level-new notes="middle"><span class="pyramid-note-label">Ambrette (Musk Mallow)</span></pyramid-level-new>
    <pyramid-level-new notes="base"><span class="pyramid-note-label">Iso E Super</span><span class="pyramid-note-label">Iso E Super</span></pyramid-level-new>
    <a href="/noses/">Perfumers</a><a href="/noses/Nathalie_Lorson.html">x</a>`);
  add('jest: keeps notes without a pyramid as a flat list', '<h1>X <span>for men</span></h1><span class="pyramid-note-label">Vetiver</span><span class="pyramid-note-label">Cedar</span>');
  add('nothing', '');
  add('no page of a perfume', '<html><head><title>Fragrantica</title></head><body><h1>Perfumes</h1><p>Welcome.</p></body></html>');
  const count = COUNTS[0];
  RATINGS.forEach((rating, i) => add(`rating ${i}`, `<p>${rating} with ${count}</p>`));
  COUNTS.forEach((votes, i) => add(`count ${i}`, `<p>${RATINGS[0]} with ${votes}</p>`));
  ACCORDS.forEach((accords, i) => add(`accords ${i}`, `<div>${accords}</div>`));
  NOTES.forEach((notes, i) => add(`notes ${i}`, `<div>${notes}</div>`));
  NOSES.forEach((noses, i) => add(`noses ${i}`, `<div>${noses}</div>`));
  WHO.forEach((who, i) => add(`who ${i}`, who));
  const r = rng(20261207);
  for (let page = 0; page < 120; page++) {
    const pieces = [r.pick(WHO), `<p itemprop="aggregateRating">${r.pick(RATINGS)} out of 5 with ${r.pick(COUNTS)} votes</p>`, r.pick(ACCORDS), r.pick(NOTES), r.pick(NOSES)];
    if (r.chance(1, 3)) pieces.push(r.pick(NOTES));
    if (r.chance(1, 4)) pieces.push(r.pick(NOSES));
    if (r.chance(1, 5)) pieces.push(r.pick(ACCORDS));
    // In the page's order, or shuffled
    if (r.chance(1, 2)) for (let i = pieces.length - 1; i > 0; i--) { const j = r.below(i + 1); [pieces[i], pieces[j]] = [pieces[j], pieces[i]]; }
    add(`drawn ${page}`, `<html><body>\n${pieces.join('\n')}\n</body></html>`);
  }
  return cases;
}

// ---------- requests and the store ----------

const state = { asked: [], routes: [], pages: {} };
transport.noGap = true;
transport.get = async (url, request) => {
  state.asked.push({ url, maxBytes: request?.maxBytes ?? null });
  const at = new URL(url);
  const route = state.routes.find((route) => route.path === at.pathname + at.search);
  if (route?.delayMs) await new Promise((resolve) => setTimeout(resolve, route.delayMs));
  if (route?.fail) throw new Error(route.fail);
  return { status: route?.status ?? 404, body: route?.page ? state.pages[route.page] : '', redirect: route?.redirect ?? '' };
};

const TABLES = ['catalog', 'second_brand', 'second_link', 'second_detail', 'image_meta', 'upstream_requests', 'upstream_state'];
function reset() {
  for (const table of TABLES) mem.prepare(`DELETE FROM ${table}`).run();
  mem.prepare("DELETE FROM sqlite_sequence WHERE name = 'catalog'").run();
  state.asked = [];
  state.routes = [];
  warned = [];
}

const hours = (column) => `CASE WHEN ${column} IS NULL THEN NULL ELSE CAST(ROUND((julianday('now') - julianday(${column})) * 24) AS INTEGER) END`;
/** The same queries are in the Rust test (second_test.rs). */
const DUMP = {
  brands: `SELECT key, entries, failed, ${hours('fetched_at')} AS fetched FROM second_brand ORDER BY key`,
  links: `SELECT id, sid, path, photo, photo_by_hand, ${hours('photo_tried_at')} AS tried, ${hours('photo_none_at')} AS none, ${hours('checked_at')} AS checked FROM second_link ORDER BY id`,
  details: `SELECT id, data, ${hours('fetched_at')} AS fetched FROM second_detail ORDER BY id`,
};
function dump() {
  return {
    brands: mem.prepare(DUMP.brands).all(),
    links: mem.prepare(DUMP.links).all(),
    details: mem.prepare(DUMP.details).all(),
    requests: mem.prepare("SELECT COUNT(*) AS n FROM upstream_requests WHERE source = 'second'").get().n,
    paused: second.upstream.paused(),
  };
}

const settled = (promise) => promise.then(
  (value) => ({ value: value === undefined ? null : value }),
  (err) => (err instanceof SourceBusyError ? { busy: true } : { error: err.message }),
);
const tick = async (rounds = 40) => { for (let i = 0; i < rounds; i++) await new Promise((resolve) => setImmediate(resolve)); };

/** What a chooser of photos does with the perfume it is given, besides noting it. */
function chooser(what, looked) {
  return async (row) => {
    looked.push(row.id);
    if (what === 'second') second.setPhotoChoice(row.id, true);
    else if (what === 'first') second.setPhotoChoice(row.id, false);
    else if (what === 'none yet') second.setNoPhoto(row.id, true);
    else if (what === 'a photo') second.setNoPhoto(row.id, false);
    else if (what === 'fail') throw new Error('a photo did not download');
  };
}

/** Begin one of the functions that ask the source: at once, as its caller would. A promise of what it answers. */
function begin(call, ids) {
  const row = call.row === undefined ? undefined : catalog.getById(ids[call.row]);
  try {
    switch (call.fn) {
      case 'link': return settled(second.link(row, call.urgency));
      case 'fetchDetail': return settled(second.fetchDetail(row, call.urgency));
      case 'detailFor': return settled(second.detailFor(row, call.waitMs));
      case 'enrichStep': {
        const looked = [];
        return settled(second.enrichStep(chooser(call.choose, looked)).then((step) => ({ step, looked })));
      }
      default: throw new Error(`no function ${call.fn}`);
    }
  } catch (err) {
    return Promise.resolve({ error: err.message });
  }
}

async function run(step, ids, begun) {
  const id = step.row === undefined ? undefined : ids[step.row];
  const use = (choice) => (choice === 'second' ? true : choice === 'first' ? false : null);
  switch (step.op) {
    // A perfume of the catalog, called `key` from here on: as a listing gives it, or known from a search alone
    case 'item': ids[step.key] = catalog.upsertItem(step.item); return ids[step.key];
    case 'found': ids[step.key] = catalog.insertFromSearch(step.item); return ids[step.key];
    // What the source answers from here on: `routes` by path; anything else is "not found"
    case 'serve': state.routes = step.routes; return null;
    // A statement on the database; a parameter { id: key } is that perfume's id
    case 'sql': mem.prepare(step.sql).run(...(step.params ?? []).map((p) => (p !== null && typeof p === 'object' ? ids[p.id] : p))); return null;
    // `count` requests to the source, made `ago` seconds ago
    case 'spend': for (let i = 0; i < step.count; i++) mem.prepare("INSERT INTO upstream_requests (source, at) VALUES ('second', ?)").run(Math.floor(Date.now() / 1000) - step.ago); return null;
    case 'forget': mem.prepare('DELETE FROM upstream_requests').run(); return null;
    case 'wait': await new Promise((resolve) => setTimeout(resolve, step.ms)); await tick(); return null;
    case 'settle': await tick(); return null;
    // One function that asks the source, waited for; several begun in a row and then all waited for;
    // one begun and left (`as` names it) until `await`
    case 'call': return begin(step, ids);
    case 'together': return Promise.all(step.calls.map((call) => begin(call, ids)));
    case 'start': begun[step.as] = begin(step, ids); return null;
    case 'await': return begun[step.of];
    case 'linked': { const known = second.linked(id); return known === undefined ? 'unknown' : known; }
    case 'linkNeedsRequest': return second.linkNeedsRequest(catalog.getById(id));
    case 'storedDetail': return second.storedDetail(id);
    case 'knownDetail': return second.knownDetail(id);
    case 'bySid': return second.bySid(step.sid) ?? null;
    case 'setLink': second.setLink(id, step.sid, step.path); return null;
    case 'setPhotoChoice': second.setPhotoChoice(id, use(step.use)); return null;
    case 'choosePhotoByHand': return second.choosePhotoByHand(id, use(step.use));
    case 'reopen': return second.reopenSecondPhotoChoices();
    case 'setNoPhoto': second.setNoPhoto(id, step.none); return null;
    case 'budgetLeft': return second.upstream.budgetLeft(step.urgency);
    case 'dump': return dump();
    default: throw new Error(`no step ${step.op}`);
  }
}

// What scenarios are made of

/** A listing of a house: [name, number, year?, wearer?] each. */
const listing = (house, perfumes, more = '') => perfumes
  .map(([name, sid, year = 2020, wearer = 'unisex']) => a(`/perfume/${house}/${name.replace(/[^A-Za-z0-9]+/g, '-')}-${sid}.html`, `${house.replace(/-/g, ' ')} ${name} ${wearer} ${year}`))
  .join('\n') + more;
const detailPage = (rating, votes, more = '') => `<h1>X <span>for women and men</span></h1><span itemprop="ratingValue">${rating}</span><span itemprop="ratingCount" content="${votes}">${votes}</span>${more}`;
const item = (key, brand, over = {}) => ({
  op: 'item', key,
  item: { path: `${brand.replace(/[^A-Za-z0-9]+/g, '_')}/${key}`, mediaKey: null, image: null, name: key, brand, variant: null, year: 2020, gender: 'unisex', rating: 8, votes: 100, ...over },
});
const found = (key, brand, over = {}) => ({ op: 'found', key, item: { name: key, brand, year: 2020, gender: null, ...over } });
const serve = (...routes) => ({ op: 'serve', routes });
const ok = (path, page, more = {}) => ({ path, status: 200, page, ...more });
const moved = (path, redirect, status = 301) => ({ path, status, redirect });
const sql = (text, ...params) => ({ op: 'sql', sql: text, params });
const call = (fn, row, more = {}) => ({ op: 'call', fn, ...(row === null ? {} : { row }), ...more });
const linkOf = (row, urgency = 'background') => call('link', row, { urgency });
const detailOf = (row, urgency = 'background') => call('fetchDetail', row, { urgency });
const detailFor = (row, waitMs) => call('detailFor', row, { waitMs });
const step = (choose = 'nothing') => call('enrichStep', null, { choose });
const together = (...calls) => ({ op: 'together', calls: calls.map(({ op, ...rest }) => rest) });
const start = (as, one) => ({ ...one, op: 'start', as });
const brandRow = (key, entries, age, failed = 0) => sql(`INSERT OR REPLACE INTO second_brand (key, entries, failed, fetched_at) VALUES (?, ?, ?, datetime('now', '${age}'))`, key, JSON.stringify(entries), failed);
const entry = (house, name, sid, year = 2020, gender = 'unisex') => ({ sid, path: `/perfume/${house}/${name.replace(/[^A-Za-z0-9]+/g, '-')}-${sid}.html`, name, year, gender });
const linkRow = (row, sid, pathOf, more = '') => sql(`INSERT OR REPLACE INTO second_link (id, sid, path${more ? ', ' : ''}${more.split('=')[0]}) VALUES (?, ?, ?${more ? `, ${more.split('=')[1]}` : ''})`, { id: row }, sid, pathOf);
const detailRow = (row, detail, age) => sql(`INSERT OR REPLACE INTO second_detail (id, data, fetched_at) VALUES (?, ?, datetime('now', '${age}'))`, { id: row }, JSON.stringify(detail));
const meta = (row) => sql("INSERT INTO image_meta (id, bounds, model) VALUES (?, NULL, 'bria+glass2')", { id: row });
const op = (name, row, more = {}) => ({ op: name, ...(row === null ? {} : { row }), ...more });
/** `count` steps of the background, the requests made forgotten before each: the budget is not what is asked about. */
const calmly = (count) => Array.from({ length: count }, () => [{ op: 'forget' }, step()]).flat();
const good = { accords: [{ name: 'Woody', strength: 80 }], perfumers: ['Jane Doe'], rating: 4.5, votes: 10 };
const empty = { accords: [], perfumers: [], empty: true };

const SCENARIOS = [];
const scenario = (name, pages, steps) => SCENARIOS.push({ name, pages, steps });

// --- linking through a brand's listing ---

scenario('a perfume is linked through its brand\'s listing, asked for once', { labo: listing('Le-Labo', [['Another 13', 10131, 2010], ['Santal 33', 12201, 2011]]) }, [
  item('Another 13', 'Le Labo', { year: 2010 }), item('Santal 33', 'Le Labo', { year: 2011 }), item('Ghost', 'Le Labo'),
  serve(ok('/designers/Le-Labo.html', 'labo')),
  op('linked', 'Another 13'), op('linkNeedsRequest', 'Another 13'),
  linkOf('Another 13'), op('linked', 'Another 13'), op('linkNeedsRequest', 'Santal 33'),
  linkOf('Santal 33', 'waiting'), linkOf('Ghost'), op('linked', 'Ghost'), linkOf('Ghost'), linkOf('Another 13'),
  op('bySid', null, { sid: 10131 }), op('bySid', null, { sid: 5 }),
]);
scenario('a brand\'s other spelling is followed on the same host, and other houses\' links are left out',
  { kilian: listing('By-Kilian', [['Angels\' Share', 62615]], a('/perfume/Other-House/Angels-Share-999.html', 'Other House Angels\' Share unisex 2020')) }, [
    item('Angels\' Share', 'Kilian'),
    serve(moved('/designers/Kilian.html', 'https://www.fragrantica.com/designers/By-Kilian.html'), ok('/designers/By-Kilian.html', 'kilian')),
    linkOf('Angels\' Share', 'waiting'),
  ]);
scenario('a redirect by a path alone, to a spelling with an accent in it', { hermes: listing('Herm%C3%A8s', [['Terre', 17]]) }, [
  item('Terre', 'Hermes'),
  serve(moved('/designers/Hermes.html', '/designers/Herm%C3%A8s.html', 302), ok('/designers/Herm%C3%A8s.html', 'hermes')),
  linkOf('Terre'),
]);
scenario('the front page, another host and a lookalike are no listing', { montana: listing('Montana', [['Solo', 1]]) }, [
  item('One', 'Evil'), item('Two', 'Nobody'), item('Solo', 'Mona'), item('Three', 'Elsewhere'), item('Four', 'Twice Moved'),
  serve(
    moved('/designers/Evil.html', 'https://example.com/designers/Evil.html', 302), moved('/designers/Nobody.html', 'https://www.fragrantica.com/'),
    moved('/designers/Mona.html', '/designers/Montana.html'), ok('/designers/Montana.html', 'montana'),
    moved('/designers/Elsewhere.html', '/search/?query=Elsewhere'), ok('/search/?query=Elsewhere', 'montana'),
    moved('/designers/Twice-Moved.html', '/designers/Once-Moved.html'), moved('/designers/Once-Moved.html', '/designers/Montana.html'),
  ),
  linkOf('One', 'waiting'), linkOf('Two', 'waiting'), linkOf('Solo', 'waiting'), linkOf('Three', 'waiting'), linkOf('Four', 'waiting'),
  op('linked', 'One'), op('linked', 'Solo'),
]);
scenario('a listing that fails is remembered for a day, and its perfumes stay unlinked', { broken: listing('Broken', [['A', 21], ['B', 22]]) }, [
  item('A', 'Broken'), item('B', 'Broken'),
  serve({ path: '/designers/Broken.html', status: 500 }),
  linkOf('A'), linkOf('B'), op('linked', 'A'), op('linkNeedsRequest', 'B'), detailFor('B', 50), op('dump'),
  sql("UPDATE second_brand SET fetched_at = datetime('now', '-2 days') WHERE key = 'broken'"),
  op('linkNeedsRequest', 'B'),
  serve(ok('/designers/Broken.html', 'broken')),
  linkOf('A'), linkOf('B', 'waiting'),
]);
scenario('a request that does not get through is a failed listing too', {}, [
  item('A', 'Unreachable'),
  serve({ path: '/designers/Unreachable.html', fail: 'request failed: timed out after 25 s' }),
  linkOf('A', 'waiting'), linkOf('A', 'waiting'),
]);
scenario('a refusal pauses the source, and nothing is remembered of the brand', {}, [
  item('X', 'Paused'), item('Y', 'Other'),
  serve({ path: '/designers/Paused.html', status: 429 }),
  linkOf('X', 'waiting'), linkOf('X', 'waiting'), linkOf('Y', 'waiting'), detailFor('X', 10), op('linked', 'X'), op('budgetLeft', null, { urgency: 'waiting' }), step(),
]);
scenario('the share kept for someone waiting is not background work\'s', { share: listing('Share', [['One', 11]]) }, [
  item('One', 'Share'), item('Two', 'Share'),
  serve(ok('/designers/Share.html', 'share')),
  { op: 'spend', count: 4, ago: 0 },
  op('budgetLeft', null, { urgency: 'background' }), op('budgetLeft', null, { urgency: 'waiting' }),
  detailFor('One', 0), detailFor('One', 50), linkOf('One'), step(), op('linked', 'One'),
  linkOf('One', 'waiting'), op('linked', 'One'),
  { op: 'spend', count: 3, ago: 0 }, linkOf('Two', 'waiting'),
  { op: 'forget' }, { op: 'spend', count: 28, ago: 1000 }, op('budgetLeft', null, { urgency: 'background' }), op('budgetLeft', null, { urgency: 'waiting' }),
]);
scenario('an old listing stays in use when its refresh fails', {}, [
  brandRow('oldlist', [entry('Oldlist', 'First', 51), entry('Oldlist', 'Second', 52, 2021)], '-20 days'),
  item('First', 'Oldlist'), item('Second', 'Oldlist', { year: 2021 }), item('Third', 'Oldlist'),
  serve({ path: '/designers/Oldlist.html', status: 500 }),
  op('linkNeedsRequest', 'First'), linkOf('First'), op('linkNeedsRequest', 'Second'), linkOf('Second'), linkOf('Third'), op('dump'),
  sql("UPDATE second_brand SET fetched_at = datetime('now', '-25 hours') WHERE key = 'oldlist'"),
  item('Fourth', 'Oldlist'), op('linkNeedsRequest', 'Fourth'), linkOf('Fourth'),
]);
scenario('an old listing is replaced by a new one', { fresh: listing('Renewed', [['Late', 62]]) }, [
  brandRow('renewed', [entry('Renewed', 'Early', 61)], '-15 days'),
  item('Early', 'Renewed'), item('Late', 'Renewed'),
  serve(ok('/designers/Renewed.html', 'fresh')),
  linkOf('Late'), linkOf('Early'),
]);
scenario('a listing just short of old is used as it is', {}, [
  brandRow('young', [entry('Young', 'Thing', 63)], '-13 days'),
  item('Thing', 'Young'), op('linkNeedsRequest', 'Thing'), linkOf('Thing'),
]);
scenario('an old empty listing whose refresh fails helps nobody, and one that failed is asked again a day later', { again: listing('Failed-Before', [['Back', 64]]) }, [
  brandRow('emptied', [], '-20 days'), brandRow('failedbefore', [], '-2 days', 1), brandRow('failedtoday', [], '-2 hours', 1),
  item('Gone', 'Emptied'), item('Back', 'Failed Before'), item('Not Yet', 'Failed Today'),
  serve({ path: '/designers/Emptied.html', status: 503 }, ok('/designers/Failed-Before.html', 'again')),
  op('linkNeedsRequest', 'Gone'), op('linkNeedsRequest', 'Back'), op('linkNeedsRequest', 'Not Yet'),
  linkOf('Gone'), linkOf('Back'), linkOf('Not Yet'), linkOf('Not Yet', 'waiting'),
]);
scenario('a brand without a letter or a digit is asked nowhere', {}, [
  item('Nameless', '&'), item('Other', 'and'), item('Signs', '!!!'), item('Left', '...'),
  linkOf('Nameless'), op('linkNeedsRequest', 'Other'), linkOf('Other', 'waiting'), linkOf('Signs'), op('linked', 'Signs'), step(), op('linked', 'Left'), step(),
]);
scenario('perfumes of one brand asked at once share one request; of two brands, one each, in the order asked', {
  one: listing('Brand-One', [['A', 71], ['B', 72]]), two: listing('Brand-Two', [['C', 73]]),
}, [
  item('A', 'Brand One'), item('B', 'Brand One'), item('C', 'Brand Two'), item('D', 'Brand One'),
  serve(ok('/designers/Brand-One.html', 'one', { delayMs: 30 }), ok('/designers/Brand-Two.html', 'two')),
  together(linkOf('C', 'waiting'), linkOf('A'), linkOf('B', 'waiting'), linkOf('D'), linkOf('A', 'waiting')),
]);
scenario('what is stored of a link: the photo chosen, the "coming soon" graphic, an old "no counterpart"', {}, [
  found('Second Photo', 'Stored'), found('First Photo', 'Stored'), found('Undecided', 'Stored'), found('Soon', 'Stored'), found('Was Soon', 'Stored'),
  found('Nowhere', 'Stored'), found('Long Nowhere', 'Stored'), found('No Path', 'Stored'), found('No Number', 'Stored'), found('Never', 'Stored'),
  linkRow('Second Photo', 1, '/perfume/Stored/A-1.html', 'photo=1'), linkRow('First Photo', 2, '/perfume/Stored/B-2.html', 'photo=0'),
  linkRow('Undecided', 3, '/perfume/Stored/C-3.html'), linkRow('Soon', 4, '/perfume/Stored/D-4.html', "photo_none_at=datetime('now', '-6 days')"),
  linkRow('Was Soon', 5, '/perfume/Stored/E-5.html', "photo_none_at=datetime('now', '-8 days')"),
  linkRow('Nowhere', null, null, "checked_at=datetime('now', '-13 days')"), linkRow('Long Nowhere', null, null, "checked_at=datetime('now', '-15 days')"),
  linkRow('No Path', 6, '', "checked_at=datetime('now', '-1 days')"), linkRow('No Number', 0, '/perfume/Stored/F-0.html', "checked_at=datetime('now', '-20 days')"),
  ...['Second Photo', 'First Photo', 'Undecided', 'Soon', 'Was Soon', 'Nowhere', 'Long Nowhere', 'No Path', 'No Number', 'Never'].flatMap((row) => [op('linked', row), op('linkNeedsRequest', row)]),
  linkOf('Second Photo'), linkOf('Nowhere'), linkOf('Long Nowhere', 'waiting'), op('linked', 'Long Nowhere'),
]);
scenario('a link the source\'s search gave is stored, and replaces only "no counterpart"', {}, [
  found('New', 'Searched'), found('Linked', 'Searched'), found('Nowhere', 'Searched'), item('With A Page', 'Searched', { votes: 5 }), item('Better Known', 'Searched', { votes: 50 }),
  linkRow('Linked', 81, '/perfume/Searched/Linked-81.html', 'photo=1'), linkRow('Nowhere', null, null),
  op('setLink', 'New', { sid: 80, path: '/perfume/Searched/New-80.html' }), op('setLink', 'Linked', { sid: 82, path: '/perfume/Searched/Other-82.html' }),
  op('setLink', 'Nowhere', { sid: 83, path: '/perfume/Searched/Nowhere-83.html' }),
  op('setLink', 'With A Page', { sid: 80, path: '/perfume/Searched/New-80.html' }), op('setLink', 'Better Known', { sid: 80, path: '/perfume/Searched/New-80.html' }),
  op('bySid', null, { sid: 80 }), op('bySid', null, { sid: 81 }), op('bySid', null, { sid: 82 }), op('bySid', null, { sid: 83 }),
  op('linked', 'New'), op('linked', 'Linked'), op('linked', 'Nowhere'),
]);

// --- photos ---

scenario('a photo choice made by hand is kept until it is handed back', {}, [
  found('Travel Spray', 'Hand'), found('Unlinked', 'Hand'), found('Nowhere', 'Hand'), found('Boxed', 'Hand'), found('First Chosen', 'Hand'), found('By Hand', 'Hand'),
  linkRow('Travel Spray', 801, '/perfume/Hand/Travel-Spray-801.html', 'photo=0'), linkRow('Nowhere', null, null),
  linkRow('Boxed', 802, '/perfume/Hand/Boxed-802.html', 'photo=1'), linkRow('First Chosen', 803, '/perfume/Hand/First-Chosen-803.html', 'photo=0'), linkRow('By Hand', 804, '/perfume/Hand/By-Hand-804.html'),
  op('choosePhotoByHand', 'Travel Spray', { use: 'second' }), op('linked', 'Travel Spray'),
  op('setPhotoChoice', 'Travel Spray', { use: 'first' }), op('setPhotoChoice', 'Travel Spray', { use: null }), op('linked', 'Travel Spray'), op('dump'),
  op('choosePhotoByHand', 'Travel Spray', { use: null }), op('linked', 'Travel Spray'), op('setPhotoChoice', 'Travel Spray', { use: 'first' }), op('linked', 'Travel Spray'),
  op('choosePhotoByHand', 'Unlinked', { use: 'second' }), op('choosePhotoByHand', 'Nowhere', { use: 'second' }), op('choosePhotoByHand', 'By Hand', { use: 'second' }),
  op('setPhotoChoice', 'Unlinked', { use: 'second' }), op('setPhotoChoice', 'Nowhere', { use: 'second' }), op('dump'),
  op('reopen', null), op('reopen', null), op('linked', 'Boxed'), op('linked', 'First Chosen'), op('linked', 'By Hand'),
  op('setNoPhoto', 'Boxed', { none: true }), op('setNoPhoto', 'First Chosen', { none: false }), op('setNoPhoto', 'Unlinked', { none: true }), op('linked', 'Boxed'), op('dump'),
  op('setNoPhoto', 'Boxed', { none: false }), op('linked', 'Boxed'),
]);
scenario('the photo of a perfume with a cut-out is chosen once, and left open for a day when it cannot be', { decide: detailPage('4.1', 20) }, [
  item('Decide', 'Le Labo', { image: 'perfumes/cc/cccccc_decide-le-labo_1200.jpg', mediaKey: 'cccccc', votes: 999 }),
  item('No Cutout', 'Le Labo', { image: 'perfumes/dd/dddddd_no-cutout-le-labo_1200.jpg', mediaKey: 'dddddd', votes: 5000 }),
  item('No Image', 'Le Labo', { votes: 4000 }), item('Decided', 'Le Labo', { image: 'perfumes/ee/eeeeee_decided-le-labo_1200.jpg', mediaKey: 'eeeeee', votes: 3000 }),
  item('Later', 'Le Labo', { image: 'perfumes/ff/ffffff_later-le-labo_1200.jpg', mediaKey: 'ffffff', votes: 10 }),
  linkRow('Decide', 7, '/perfume/Le-Labo/Decide-7.html'), linkRow('No Cutout', 8, '/perfume/Le-Labo/No-Cutout-8.html'), linkRow('No Image', 9, '/perfume/Le-Labo/No-Image-9.html'),
  linkRow('Decided', 10, '/perfume/Le-Labo/Decided-10.html', 'photo=0'), linkRow('Later', 11, '/perfume/Le-Labo/Later-11.html'),
  meta('Decide'), meta('No Image'), meta('Decided'), meta('Later'),
  serve(ok('/perfume/Le-Labo/Decide-7.html', 'decide')),
  step(), op('linked', 'Decide'), step('fail'), op('linked', 'Later'), op('dump'),
  ...calmly(6),
  sql("UPDATE second_link SET photo_tried_at = datetime('now', '-25 hours') WHERE id = ?", { id: 'Decide' }),
  step('second'), op('linked', 'Decide'),
  sql("UPDATE second_link SET photo_tried_at = datetime('now', '-2 days') WHERE id = ?", { id: 'Later' }),
  step('first'), op('linked', 'Later'), step(),
]);
scenario('the "coming soon" graphic means no photo for a week; then the perfume is looked at again, at most once a day', {}, [
  found('Soon', 'Coming'), op('setLink', 'Soon', { sid: 901, path: '/perfume/Coming/Soon-901.html' }), op('linked', 'Soon'),
  op('setNoPhoto', 'Soon', { none: true }), op('linked', 'Soon'), step(),
  sql("UPDATE second_link SET photo_none_at = datetime('now', '-8 days') WHERE id = ?", { id: 'Soon' }), op('linked', 'Soon'),
  step(), op('linked', 'Soon'), op('dump'), step(),
  item('Own', 'Coming', { image: 'perfumes/c5/c5c5c5_own-coming_1200.jpg', mediaKey: 'c5c5c5', votes: 99999 }),
  sql("INSERT INTO second_link (id, sid, path, photo, photo_none_at) VALUES (?, 902, '/perfume/Coming/Own-902.html', 0, datetime('now', '-30 days'))", { id: 'Own' }),
  step(), step(),
  found('Has One Now', 'Coming', { year: 2021 }), linkRow('Has One Now', 903, '/perfume/Coming/Has-One-Now-903.html', "photo_none_at=datetime('now', '-9 days')"),
  found('Fails', 'Coming', { year: 2022 }), linkRow('Fails', 904, '/perfume/Coming/Fails-904.html', "photo_none_at=datetime('now', '-10 days')"),
  sql('UPDATE catalog SET votes = 7 WHERE id = ?', { id: 'Has One Now' }), sql('UPDATE catalog SET votes = 3 WHERE id = ?', { id: 'Fails' }),
  step('a photo'), step('fail'), step('none yet'), op('setNoPhoto', 'Soon', { none: false }),
]);

// --- details ---

scenario('details are fetched after the link, stored, and given from the store from then on', {
  kilian: listing('By-Kilian', [['Angels\' Share', 62615]]),
  page: detailPage('4.3', 1000, link('woody=80&amp;sweet=95') + level('top', ['Cognac']) + level('base', ['Oak', 'Vanilla']) + nose('/noses/Benoist_Lapouza.html')),
}, [
  item('Angels\' Share', 'Kilian'),
  serve(moved('/designers/Kilian.html', '/designers/By-Kilian.html'), ok('/designers/By-Kilian.html', 'kilian'), ok('/perfume/By-Kilian/Angels-Share-62615.html', 'page')),
  op('storedDetail', 'Angels\' Share'), op('knownDetail', 'Angels\' Share'),
  detailOf('Angels\' Share', 'waiting'), op('linked', 'Angels\' Share'), op('storedDetail', 'Angels\' Share'), op('knownDetail', 'Angels\' Share'),
  detailFor('Angels\' Share', 10), detailFor('Angels\' Share', 0), detailOf('Angels\' Share'),
]);
scenario('a page that cannot be read is remembered, so it is not fetched again in a loop', { gone: listing('Gone', [['Gone', 5], ['Bare', 6], ['Moved', 7], ['Away', 8]]), bare: '<h1>Bare</h1><p>Nothing of a perfume here.</p>', notes: `<h1>Moved</h1>${label('Musk')}` }, [
  item('Gone', 'Gone', { votes: 9 }), item('Bare', 'Gone', { votes: 8 }), item('Moved', 'Gone', { votes: 7 }), item('Away', 'Gone', { votes: 6 }), item('Nowhere', 'Gone', { votes: 5 }),
  serve(ok('/designers/Gone.html', 'gone'), ok('/perfume/Gone/Bare-6.html', 'bare'), moved('/perfume/Gone/Moved-7.html', '/perfume/Gone/Moved-Here-70.html'), ok('/perfume/Gone/Moved-Here-70.html', 'notes'),
    moved('/perfume/Gone/Away-8.html', '/')),
  detailOf('Gone'), op('storedDetail', 'Gone'), op('knownDetail', 'Gone'), detailFor('Gone', 10),
  detailOf('Bare'), { op: 'forget' }, detailOf('Moved', 'waiting'), { op: 'forget' }, detailOf('Away'), detailOf('Nowhere'), op('storedDetail', 'Nowhere'), op('dump'),
  { op: 'forget' }, step(), step(), step(),
  sql("UPDATE second_detail SET fetched_at = datetime('now', '-4 days')"),
  op('storedDetail', 'Gone'), op('storedDetail', 'Moved'), { op: 'forget' }, step(), step(), step(), step(), step(),
]);
scenario('a page that fails: good details are kept and only their time renewed, an empty record is written again', {}, [
  item('Kept', 'Stale', { votes: 3 }), item('Empty', 'Stale', { votes: 2 }), item('New', 'Stale', { votes: 1 }), item('Refused', 'Stale'),
  brandRow('stale', [entry('Stale', 'Kept', 31), entry('Stale', 'Empty', 32), entry('Stale', 'New', 33), entry('Stale', 'Refused', 34)], '-1 days'),
  detailRow('Kept', good, '-40 days'), detailRow('Empty', empty, '-10 days'),
  serve({ path: '/perfume/Stale/Kept-31.html', status: 500 }, { path: '/perfume/Stale/Empty-32.html', fail: 'request failed: timed out after 25 s' }, { path: '/perfume/Stale/New-33.html', status: 502 },
    { path: '/perfume/Stale/Refused-34.html', status: 403 }),
  op('storedDetail', 'Kept'), op('storedDetail', 'Empty'),
  detailOf('Kept'), detailOf('Empty'), detailOf('New', 'waiting'), op('storedDetail', 'Kept'), op('storedDetail', 'Empty'), op('storedDetail', 'New'), op('dump'),
  detailOf('Refused', 'waiting'), op('storedDetail', 'Refused'), detailFor('Refused', 20), detailOf('Kept', 'waiting'),
]);
scenario('a page not found: good details are kept, and are not asked for again either', {}, [
  item('Kept', 'Stale'), brandRow('stale', [entry('Stale', 'Kept', 31)], '-1 days'), detailRow('Kept', good, '-40 days'),
  detailOf('Kept'), op('storedDetail', 'Kept'), detailFor('Kept', 10), step(),
]);
scenario('loads of one perfume\'s details are joined', { brand: listing('Joined', [['A', 41], ['B', 42]]), page: detailPage('3.9', 12) }, [
  item('A', 'Joined'), item('B', 'Joined'),
  serve(ok('/designers/Joined.html', 'brand'), ok('/perfume/Joined/A-41.html', 'page', { delayMs: 20 }), ok('/perfume/Joined/B-42.html', 'page')),
  together(detailOf('A'), detailOf('A'), detailOf('A', 'waiting'), detailOf('B', 'waiting'), detailOf('B')),
]);
scenario('someone waiting who joined a background load that the budget stopped asks for themselves', { page: detailPage('4.4', 44) }, [
  item('A', 'Shared'), item('B', 'Shared'), item('C', 'Shared'),
  linkRow('A', 91, '/perfume/Shared/A-91.html'), linkRow('B', 92, '/perfume/Shared/B-92.html'), linkRow('C', 93, '/perfume/Shared/C-93.html'),
  serve(ok('/perfume/Shared/A-91.html', 'page'), ok('/perfume/Shared/B-92.html', 'page'), { path: '/perfume/Shared/C-93.html', status: 500 }),
  { op: 'spend', count: 4, ago: 0 },
  together(detailOf('A'), detailOf('A', 'waiting'), detailOf('A', 'waiting'), detailOf('A'), detailOf('B'), detailOf('B')),
  op('dump'),
  { op: 'forget' },
  together(detailOf('C'), detailOf('C', 'waiting')),
]);
scenario('two perfumes at once, one linked and one not: the requests in the order they are made', { brand: listing('Unlinked', [['B', 52]]), page: detailPage('4.0', 5) }, [
  item('A', 'Linked'), item('B', 'Unlinked'), item('C', 'Linked'),
  linkRow('A', 51, '/perfume/Linked/A-51.html'), linkRow('C', 53, '/perfume/Linked/C-53.html'),
  serve(ok('/designers/Unlinked.html', 'brand'), ok('/perfume/Linked/A-51.html', 'page'), ok('/perfume/Unlinked/B-52.html', 'page'), ok('/perfume/Linked/C-53.html', 'page')),
  together(detailOf('A'), detailOf('B'), detailOf('C', 'waiting'), linkOf('B', 'waiting')),
]);
scenario('two perfumes at once, one of a house whose listing is stored and one linked: the linked one\'s page is asked for first', { page: detailPage('4.1', 6) }, [
  item('X', 'Stored'), item('Y', 'Linked'), item('Z', 'Stored'),
  brandRow('stored', [entry('Stored', 'X', 71), entry('Stored', 'Z', 73)], '-1 days'), linkRow('Y', 72, '/perfume/Linked/Y-72.html'),
  serve(ok('/perfume/Stored/X-71.html', 'page'), ok('/perfume/Linked/Y-72.html', 'page'), ok('/perfume/Stored/Z-73.html', 'page')),
  together(detailOf('X'), detailOf('Y'), detailOf('Z', 'waiting')),
]);
scenario('old details are given while they are fetched anew, and the fetch has looked at what is stored by then', { brand: listing('Anew', [['A', 81]]), page: detailPage('4.6', 9) }, [
  item('A', 'Anew'), detailRow('A', good, '-31 days'), brandRow('anew', [], '-12 hours', 1),
  serve(ok('/designers/Anew.html', 'brand'), ok('/perfume/Anew/A-81.html', 'page')),
  // The listing failed half a day ago: nothing is asked, though the listing is made due right after the answer
  detailFor('A', 0), sql("UPDATE second_brand SET fetched_at = datetime('now', '-2 days') WHERE key = 'anew'"), { op: 'settle' }, op('dump'),
  // Now it is due: the same call asks for the listing and then the page
  detailFor('A', 0), { op: 'settle' }, op('storedDetail', 'A'),
]);
scenario('a response has stored details at once, and waits only when one request is enough', { brand: listing('Waited', [['Unlinked', 61]]), page: detailPage('4.2', 77) }, [
  item('Fresh', 'Waited'), item('Fresh Empty', 'Waited'), item('Old', 'Waited'), item('Old Empty', 'Waited'), item('Linked', 'Waited'), item('Slow', 'Waited'), item('Unlinked', 'Waited'),
  item('Nowhere', 'Waited'), item('Fails', 'Waited'),
  detailRow('Fresh', good, '-29 days'), detailRow('Fresh Empty', empty, '-2 days'), detailRow('Old', good, '-31 days'), detailRow('Old Empty', empty, '-4 days'),
  linkRow('Fresh', 1, '/perfume/Waited/Fresh-1.html'), linkRow('Old', 2, '/perfume/Waited/Old-2.html'), linkRow('Old Empty', 3, '/perfume/Waited/Old-Empty-3.html'),
  linkRow('Linked', 4, '/perfume/Waited/Linked-4.html'), linkRow('Slow', 5, '/perfume/Waited/Slow-5.html'), linkRow('Nowhere', null, null), linkRow('Fails', 6, '/perfume/Waited/Fails-6.html'),
  serve(ok('/perfume/Waited/Old-2.html', 'page'), ok('/perfume/Waited/Old-Empty-3.html', 'page'), ok('/perfume/Waited/Linked-4.html', 'page'), ok('/perfume/Waited/Slow-5.html', 'page', { delayMs: 60 }),
    ok('/designers/Waited.html', 'brand'), ok('/perfume/Waited/Unlinked-61.html', 'page'), { path: '/perfume/Waited/Fails-6.html', status: 500 }),
  detailFor('Fresh', 50), detailFor('Fresh Empty', 50), detailFor('Old', 50), { op: 'settle' }, op('storedDetail', 'Old'),
  detailFor('Old Empty', 50), detailFor('Linked', 50), detailFor('Slow', 20), op('storedDetail', 'Slow'), { op: 'wait', ms: 120 }, op('storedDetail', 'Slow'),
  { op: 'forget' },
  detailFor('Unlinked', 50), { op: 'settle' }, op('storedDetail', 'Unlinked'), detailFor('Nowhere', 50), detailFor('Fails', 50), detailFor('Fails', 50),
  { op: 'forget' }, { op: 'spend', count: 8, ago: 0 }, item('Late', 'Waited'), linkRow('Late', 7, '/perfume/Waited/Late-7.html'), detailFor('Late', 50),
]);
scenario('a response that does not wait starts the load and leaves', { page: detailPage('4.8', 3) }, [
  item('A', 'Left'), linkRow('A', 1, '/perfume/Left/A-1.html'), item('B', 'Left'), linkRow('B', 2, '/perfume/Left/B-2.html'),
  serve(ok('/perfume/Left/A-1.html', 'page', { delayMs: 30 }), { path: '/perfume/Left/B-2.html', status: 500, delayMs: 30 }),
  detailFor('A', 0), op('storedDetail', 'A'), detailFor('B', 0), start('joined', detailOf('A', 'waiting')), { op: 'wait', ms: 150 }, op('storedDetail', 'A'), { op: 'await', of: 'joined' },
]);

// --- the background ---

scenario('the background links what needs no request first, then asks for a listing, then for details, most popular first', {
  stored: listing('Stored', [['One', 101]]), asked: listing('Asked', [['Two', 102], ['Three', 103]]), page: detailPage('4.6', 60),
}, [
  item('Three', 'Asked', { votes: 500 }), item('Two', 'Asked', { votes: 900 }), item('One', 'Stored', { votes: 10 }), item('Zero', 'Stored', { votes: 20 }), found('Searched', 'Stored'),
  item('With Cutout', 'Later', { votes: 1 }), meta('With Cutout'),
  brandRow('stored', [entry('Stored', 'One', 101)], '-1 days'),
  serve(ok('/designers/Asked.html', 'asked'), ok('/perfume/Asked/Two-102.html', 'page'), ok('/perfume/Asked/Three-103.html', 'page'), { path: '/perfume/Stored/One-101.html', status: 500 }),
  together(step(), step(), step()), ...calmly(11),
]);
scenario('brands that cannot be asked now never hide the ones behind them', { up: listing('Upbrand', [['One', 41]]) }, [
  brandRow('downbrand', [], '-1 hours', 1),
  ...Array.from({ length: 30 }, (_, i) => item(`Perfume ${i}`, 'Downbrand', { votes: 9000000 - i })),
  item('One', 'Upbrand', { votes: 3 }),
  serve(ok('/designers/Upbrand.html', 'up')),
  step(), op('linked', 'One'), step(), step(),
]);
scenario('the background waits when the budget is used up or the source refuses, and says so', { page: detailPage('4.1', 9) }, [
  item('A', 'Budget', { votes: 300 }), item('B', 'Refusing', { votes: 200 }), item('C', 'Linked'), linkRow('C', 1, '/perfume/Linked/C-1.html'),
  brandRow('budget', [], '-1 days'),
  serve({ path: '/designers/Refusing.html', status: 403 }, ok('/perfume/Linked/C-1.html', 'page')),
  { op: 'spend', count: 4, ago: 0 }, step(), step(), { op: 'forget' }, step(), step(), op('dump'),
  sql('DELETE FROM upstream_state'), brandRow('refusing', [], '-1 days'), step(), step(), step(),
]);
scenario('details that fail in the background are told and passed over', {}, [
  item('A', 'Failing', { votes: 9 }), item('B', 'Failing', { votes: 8 }), linkRow('A', 1, '/perfume/Failing/A-1.html'), linkRow('B', 2, '/perfume/Failing/B-2.html'),
  serve({ path: '/perfume/Failing/A-1.html', status: 500 }, { path: '/perfume/Failing/B-2.html', fail: 'request failed: the page is larger than the request takes' }),
  step(), step(), step(),
]);
scenario('details due again: those never read first, then the oldest read by votes; a perfume known from a search alone only once it has some', { page: detailPage('3.5', 8) }, [
  item('Old', 'Due', { votes: 50 }), item('Old Empty', 'Due', { votes: 40 }), item('Fresh', 'Due', { votes: 900 }), item('Fresh Empty', 'Due', { votes: 800 }), item('Never', 'Due', { votes: 1 }),
  found('Searched', 'Due'), found('Searched Old', 'Due', { year: 2019 }),
  ...['Old', 'Old Empty', 'Fresh', 'Fresh Empty', 'Never', 'Searched', 'Searched Old'].map((row, i) => linkRow(row, 200 + i, `/perfume/Due/P-${200 + i}.html`)),
  detailRow('Old', good, '-31 days'), detailRow('Old Empty', empty, '-4 days'), detailRow('Fresh', good, '-29 days'), detailRow('Fresh Empty', empty, '-2 days'), detailRow('Searched Old', good, '-45 days'),
  serve(...[200, 201, 202, 203, 204, 205, 206].map((n) => ok(`/perfume/Due/P-${n}.html`, 'page'))),
  ...calmly(6),
]);

async function scenarios() {
  const out = [];
  for (const { name, pages, steps } of SCENARIOS) {
    reset();
    state.pages = pages;
    const ids = {};
    const begun = {};
    const answers = [];
    for (const step of steps) {
      let answer;
      try {
        answer = await run(step, ids, begun);
      } catch (err) {
        answer = { error: err.message };
      }
      answers.push(answer === undefined ? null : answer);
    }
    // Whatever was left running comes to its end
    await new Promise((resolve) => setTimeout(resolve, 150));
    await tick();
    out.push({ name, pages, steps, output: { steps: JSON.parse(JSON.stringify(answers)), asked: state.asked, warned, rows: dump() } });
  }
  return out;
}

// ---------- the address of a brand's listing ----------

const BRANDS = [
  'Le Labo', 'Kilian', 'By Kilian', 'Dolce & Gabbana', 'Dolce&Gabbana', 'D.S. & Durga', 'Hermès', 'Hermès', 'L\'Artisan Parfumeur', 'Comme des Garçons', '4711',
  'Maison Francis Kurkdjian', '  Spaced  Out  ', '-Dash-', '--Two--Dashes--', '&', 'and', 'And And', '', '!!!', 'Ünïcödé', 'ﬁne', '香水', '香水 House', 'Parfums de Marly',
  'A.P.C.', 'Jo Malone London', 'Æsop', 'Straße', '№5', '½ Half', 'Ⅻ Twelve', '① One', '🧴 Bottle', 'Zoologist', 'M·A·C', 'Yves Saint Laurent', 'Ex Nihilo', 'N°5 Chanel',
  'İstanbul', 'Łódź', 'Ørsted', 'Señor Ñ', 'Ǆungla', 'á̂b', 'x​y', 'Tab\tHouse', 'Line\nHouse', 'UPPER lower 123', 'The Dua Brand', 'Dua Brand',
];

async function brandUrls() {
  const cases = [];
  for (const [i, brand] of BRANDS.entries()) {
    reset();
    await second.link({ id: 900000 + i, brand, name: 'X', variant: null, year: null, gender: null }, 'waiting');
    cases.push({ input: brand, output: state.asked.length ? state.asked[0].url : null });
    if (state.asked.length > 1) throw new Error(`${brand}: asked more than once`);
  }
  return cases;
}

// ---------- the source's pace ----------

async function ways() {
  const way = second.upstream;
  reset();
  await way.get(`${HOST}/x`, 'waiting');
  const sent = state.asked[0];
  const now = Math.floor(Date.now() / 1000);
  const budget = [];
  for (const age of [0, 601, 3601, 86401]) {
    for (const urgency of ['waiting', 'background']) {
      reset();
      let full = null;
      for (let made = 0; made <= 420 && full === null; made++) {
        if (!way.budgetLeft(urgency)) full = made;
        else mem.prepare('INSERT INTO upstream_requests (source, at) VALUES (?, ?)').run(way.name, now - age);
      }
      budget.push({ age, urgency, full });
    }
  }
  // The pause after each of six refusals in a row, in seconds
  reset();
  const pauses = [];
  state.routes = [{ path: '/x', status: 429 }];
  for (let i = 0; i < 6; i++) {
    // The pause is ended, its count kept; the requests made so far are forgotten (the budget is not asked here)
    mem.prepare("UPDATE upstream_state SET value = '0' WHERE key = ?").run(`${way.name}:paused_until`);
    mem.prepare('DELETE FROM upstream_requests').run();
    await way.get(`${HOST}/x`, 'waiting').catch(() => undefined);
    pauses.push(way.pausedFor());
  }
  // The gap between two requests, on a clock that only timers move
  reset();
  const realNow = Date.now;
  const realTimeout = global.setTimeout;
  let clock = realNow();
  Date.now = () => clock;
  global.setTimeout = (fn, ms, ...rest) => realTimeout(() => { clock += ms; fn(...rest); }, 0);
  transport.noGap = false;
  const at = [];
  const get = transport.get;
  transport.get = async (url, request) => { at.push(clock); return get(url, request); };
  await way.get(`${HOST}/x`, 'waiting');
  await way.get(`${HOST}/x`, 'waiting');
  transport.get = get;
  transport.noGap = true;
  global.setTimeout = realTimeout;
  Date.now = realNow;
  // A request outside the source is refused
  const outside = await way.get('https://fimgs.net/mdimg/perfume/o.1.jpg', 'waiting').then(() => null, (err) => err.message);
  return [{ input: 'second', output: { name: way.name, url: sent.url, budget, pauses, gapMs: at[1] - at[0], outside } }];
}

(async () => {
  write('brand_page', brandPages());
  write('brand_page_large', largeBrandPage());
  write('detail_page', detailPages());
  write('brand_url', await brandUrls());
  write('ways', await ways());
  write('scenarios', await scenarios());
})().catch((err) => {
  console.error(err);
  process.exit(1);
});
