'use strict';
// Golden data for src/scrapers/: what the TypeScript's reader of the first source's perfume
// pages answers.
//
//   mise exec node@22 -- node tools/golden/scrapers.cjs
//
// Reads every page of tests/golden/scrapers/pages/ (to add a case, add a page there and run
// this again) and writes, beside that folder:
//
//   pages.json                 for each page: every extract function of HtmlExtractor, the
//                              error check and the whole reading, each with what it logged
//   extract_year.json, clean_perfume_name.json, process_perfume_name.json,
//   parse_perfume_url.json     UrlProcessor
//   parse_rating.json, extract_image_url.json
//
// Reaches nothing but the oracle's dist/ and node_modules/. The oracle's logger and
// configuration are replaced (no log files, no .env): what is logged is kept and written
// with the answers.
//
// Two things are written otherwise than JavaScript had them, as the Rust code keeps them
// (see the report of the port): a count that is no number (NaN) is left out, and the time
// of reading is left out.

const fs = require('node:fs');
const path = require('node:path');

const ORACLE = require('../e2e/lib/common.cjs').oraclePath();
const GOLDEN = path.join(__dirname, '..', '..', 'tests', 'golden', 'scrapers');
const BASE_URL = 'https://www.parfumo.com';

// ---------- the oracle, with its logger and configuration replaced ----------

/** A value as it is written: without the numbers that are none */
function clean(value) {
  if (Array.isArray(value)) return value.map(clean);
  if (value instanceof Date) return undefined;
  if (value && typeof value === 'object') {
    const out = {};
    for (const [key, member] of Object.entries(value)) {
      if (typeof member === 'number' && Number.isNaN(member)) continue;
      const kept = clean(member);
      if (kept !== undefined) out[key] = kept;
    }
    return out;
  }
  return value;
}

const logged = [];
const said = (arg) => (typeof arg === 'string' ? arg : JSON.stringify(clean(arg)));
const logger = Object.fromEntries(['error', 'warn', 'info', 'debug'].map((level) => [level, (...args) => logged.push([level, args.map(said).join(' ')])]));

function replace(file, exports) {
  const id = require.resolve(file);
  require.cache[id] = { id, filename: id, loaded: true, exports, children: [], paths: [] };
}
replace(`${ORACLE}/dist/utils/logger.js`, { __esModule: true, default: logger });
replace(`${ORACLE}/dist/config/config.js`, { __esModule: true, default: { scraper: { baseUrl: BASE_URL } } });

const cheerio = require(`${ORACLE}/node_modules/cheerio`);
const { HtmlExtractor } = require(`${ORACLE}/dist/scrapers/HtmlExtractor.js`);
const { UrlProcessor } = require(`${ORACLE}/dist/scrapers/UrlProcessor.js`);
const { detectErrorPage } = require(`${ORACLE}/dist/scrapers/errorDetection.js`);
const scraper = require(`${ORACLE}/dist/scrapers/parfumoScraper.js`).default;

const extractor = new HtmlExtractor();
const urls = new UrlProcessor();

/** What a call answers (or how it fails) and what it logs */
function call(fn) {
  logged.length = 0;
  const result = {};
  try {
    const out = fn();
    result.out = out === undefined ? null : clean(out);
  } catch (err) {
    result.error = { name: err.name, message: err.message, ...(err.statusCode ? { status: err.statusCode } : {}) };
  }
  if (logged.length) result.logs = logged.splice(0);
  return result;
}

function write(name, value) {
  fs.writeFileSync(path.join(GOLDEN, `${name}.json`), `${JSON.stringify(value, null, 1)}\n`);
}

// ---------- the pages ----------

/** The address a page is read under, where the usual one would not do */
const DEFAULT_URL = `${BASE_URL}/Perfumes/Dior/Sauvage_Eau_de_Parfum_2018`;
const URLS = {
  'full-men-pyramid': [`${BASE_URL}/Perfumes/Dior/Sauvage_Eau_de_Parfum`, `${BASE_URL}/Perfumes/Dior/Sauvage_Eau_de_Parfum_2018?ref=search#notes`],
  'full-unisex-no-pyramid': [`${BASE_URL}/Perfumes/Lalique/Encre_Noire_%C3%A0_l%27Extr%C3%AAme`],
  'full-women-variants': [`${BASE_URL}/Perfumes/Maison_d%27%C3%89t%C3%A9/%D0%A6%D0%B2%D0%B5%D1%82%D0%BE%D0%BA_1998_Eau_de_Toilette`],
  'full-old-layout': [`${BASE_URL}/Perfumes/House/Old_Layout_1999`],
  // No name and no house in the page: the address gives them
  'name-no-heading': [DEFAULT_URL, `${BASE_URL}/Perfumes/Jean_Paul_Gaultier/Le_M%C3%A2le_Le_Parfum`, `${BASE_URL}/Perfumes/Chanel`, `${BASE_URL}/Perfumes/Chanel/`, `${BASE_URL}/Perfumes//`, ''],
  'name-nowhere': [`${BASE_URL}/Perfumes/L%27Artisan_Parfumeur/Th%C3%A9_pour_un_%C3%89t%C3%A9_1995`, 'Perfumes/Dior/Sauvage'],
  'name-no-mark': [`${BASE_URL}/Perfumes/Dior/100%_Love`, `${BASE_URL}/Perfumes/Dior%/Love`, `${BASE_URL}/Perfumes/%E6%97%A5%E6%9C%AC/%E9%A6%99%E6%B0%B4_2001`],
  // An error page is told before the address is read
  'error-no-marks': [`${BASE_URL}/Perfumes/Dior/100%_Love`],
  'error-title-not-found': [`${BASE_URL}/Perfumes/Dior/Gone`],
};

/** The selectors extractText is asked with: those of the page reader, and some more */
const TEXTS = [
  '.concentration, .perfume-concentration, .type',
  '.description, .perfume-description, .main-description, p.desc',
  'p, .description, .perfume-description, .main-description, p.desc',
  '.gender, .perfume-gender',
  '.perfumer, [itemprop="creator"]',
  'title',
  'h1',
  'h1 span',
  '.nothing-of-this-class',
];

const names = fs
  .readdirSync(path.join(GOLDEN, 'pages'))
  .filter((file) => file.endsWith('.html'))
  .map((file) => file.slice(0, -5))
  .sort();

const pages = names.map((name) => {
  const html = fs.readFileSync(path.join(GOLDEN, 'pages', `${name}.html`), 'utf8');
  const $ = cheerio.load(html);
  const addresses = URLS[name] ?? [DEFAULT_URL];
  return {
    page: name,
    text: TEXTS.map((selector) => ({ selector, out: extractor.extractText($, selector) })),
    name: call(() => extractor.extractName($)),
    brand: call(() => extractor.extractBrand($)),
    gender: call(() => extractor.extractGender($)),
    notes: call(() => extractor.extractNotes($)),
    accords: call(() => extractor.extractAccords($)),
    ratings: call(() => extractor.extractAllRatings($)),
    communityStats: call(() => extractor.extractCommunityStats($)),
    ranking: call(() => extractor.extractRanking($)),
    perfumer: call(() => extractor.extractPerfumer($)),
    productionStatus: call(() => extractor.extractProductionStatus($)),
    mainImage: call(() => extractor.extractMainImage($, BASE_URL)),
    similar: call(() => extractor.extractSimilarFragrances($)),
    similarOfThree: call(() => extractor.extractSimilarFragrances($, 3)),
    errorPage: call(() => detectErrorPage($, addresses[0])),
    details: addresses.map((url) => ({ url, ...call(() => scraper.parseDetailsHtml(html, url)) })),
  };
});
write('pages', pages);

// ---------- UrlProcessor ----------

const cases = (inputs, fn) =>
  [...new Set(inputs)].map((input) => {
    try {
      const output = fn(input);
      return { input, output: output === undefined ? null : JSON.parse(JSON.stringify(output, (_, value) => (value === undefined ? null : value))) };
    } catch (err) {
      return { input, error: err.message };
    }
  });

const BASES = [
  'Sauvage', 'sauvage', 'SAUVAGE', 'Bleu de Chanel', "L'Heure Bleue", 'N°5', 'No. 5', '1 Million', '212 VIP', 'CK One', "Terre d'Hermès", 'élan vital', 'ÉLAN VITAL', 'Le Mâle',
  'Le Male Le', 'La', 'The', 'Il', 'El', 'Das', 'De', 'Eau De', 'Elle', 'Chanel', 'Bella', 'Soothe', 'Aprile', 'Hotel', 'Koala', 'Midas', 'Mode', 'le', 'LA', 'tHe',
  'мАЛЕНЬКИЙ принц', 'ΟΔΟΣ', 'ὈΔΥΣΣΕΎΣ', 'ΣΟΦΟΣ ΣΣ', '日本 語', '香水', 'عود ملكي', 'ǆungla', 'ǅ', 'ßtraße', 'ŉ', 'ﬁne ﬂeur', 'İstanbul', 'ıspanak', 'i̇', '𝒜stral plane', '𐐨deseret 𐐀B',
  '😀 emoji 🌸', 'a', 'A', '', 'x-y', "o'clock", 'mcqueen', 'a.b', '_', '-', 'ǆ', 'ǈ', 'ǋ', 'ῼ', 'ᾳ', 'ա', 'ⓐ', 'ａ', 'straße ẞ', 'ŉ ŉ', 'ὒ', 'ﬃ', 'και ΤΕΛΟΣ',
];
const ENDS = [
  '', ' Eau de Parfum', ' eau de parfum', ' EAU DE TOILETTE', ' Extrait de Parfum', '  Eau de Parfum', '\tEau de Toilette', ' Eau de Parfum', '\nExtrait de Parfum', 'Eau de Parfum',
  ' Eau de Cologne', ' Eau  de Parfum', ' Eau de Parfum ', ' Eau de Parfum Intense', ' Parfum', ' parfum', ' PARFUM', ' Cologne', ' Extrait', 'Parfum', '  Parfum', '\tParfum', ' Cologne',
  '\nExtrait', ' Parfum ', ' Parfums', ' Le Parfum', ' La Cologne', ' The Extrait', ' de Parfum', ' Eau de Parfum Parfum', ' Parfum Eau de Parfum', ' Extrait de Parfum Extrait', ' Elixir',
  ' Parfuḿ', ' ℙarfum', ' Eau de Toiletteſ', ' eau de Karfum',
];
const YEARS = ['', ' 2015', ' 1999', '_2015', ' (2015)', ' 2015 ', '  2015\t', ' 1899', ' 2100', ' 2099', ' 1900', ' 20155', '2015', ' 12015', ' 2015 2016', ' 2016 1234', ' 1234', ' 201', ' ２０１５', ' 2015 ', ' 2015\u0085', ' 2015 Edition', ' 2015.', '-2015', ' 2015-2016', ' 19 99'];
const rawNames = [];
for (const base of BASES) for (const end of ENDS) rawNames.push(`${base}${end}`);
for (const base of BASES.slice(0, 8)) for (const year of YEARS) for (const end of ['', ' Eau de Parfum', ' Parfum']) rawNames.push(`${base}${year}${end}`, `${base}${end}${year}`);
rawNames.push('2015', ' 2015 ', '2015 2016', '1999 Name', 'Name 1999 2000 2001', '19999', '2015a', 'a2015', 'a_2015', '_2015_', 'Name\n2015', '20\n15', '  ', ' ', 'a  b   c', ' leading', 'trailing ', '\ttab\tseparated\t', 'new\nline', 'no-break space', 'Parfum 2015', 'Le Parfum 2015', '2015 Parfum', 'Cologne Cologne', 'Le  Parfum', 'Le\tParfum', 'Le Parfum', 'Le\nParfum', 'Le\u0085Parfum', 'LeParfum', 'Le-Parfum', 'Le.Parfum', 'Le​Parfum', 'Le﻿Parfum', 'Le　Parfum');
const underscored = rawNames.map((name) => name.replace(/ /g, '_'));

write('extract_year', cases(rawNames, (name) => urls.extractYear(name)));
write('clean_perfume_name', cases(rawNames, (name) => urls.cleanPerfumeName(name)));
write('process_perfume_name', cases([...underscored, ...rawNames.filter((_, at) => at % 3 === 0)], (name) => urls.processPerfumeName(name)));

const encoded = (text) => encodeURIComponent(text.replace(/ /g, '_'));
const addresses = [
  DEFAULT_URL, `${BASE_URL}/Perfumes/Dior/Sauvage`, `${BASE_URL}/Perfumes/Dior`, `${BASE_URL}/Perfumes/Dior/`, `${BASE_URL}/Perfumes//Sauvage`, `${BASE_URL}/Perfumes//`, `${BASE_URL}/Perfumes`, BASE_URL, '',
  'x', '/', '/////', '//////', 'a/b/c/d/e/f', 'a/b/c/d/e/f/g/h', 'a/b/c/d/e', 'Perfumes/Dior/Sauvage', '/Perfumes/Dior/Sauvage', '///Perfumes/Dior/Sauvage', `${BASE_URL}/Perfumes/Dior/Sauvage/prices`,
  `${BASE_URL}/Perfumes/Dior/Sauvage?ref=x`, `${BASE_URL}/Perfumes/Dior/Sauvage_2015?ref=x`, `${BASE_URL}/Perfumes/Dior/Sauvage#top`, `${BASE_URL}/Perfumes/Dior_2015/Sauvage`, `http://localhost:8080/Perfumes/A_B/C_D_2001`,
  `${BASE_URL}/en/Perfumes/Dior/Sauvage`, `${BASE_URL}/Perfumes/Dior/Sauvage_Eau_de_Parfum`, `${BASE_URL}/Perfumes/Jean_Paul_Gaultier/Le_M%C3%A2le_Le_Parfum`, `${BASE_URL}/Perfumes/Tom_Ford/Oud_Wood_Eau_de_Parfum`,
  `${BASE_URL}/Perfumes/L%27Artisan_Parfumeur/Th%C3%A9_pour_un_%C3%89t%C3%A9_1995`, `${BASE_URL}/Perfumes/%E6%97%A5%E6%9C%AC/%E9%A6%99%E6%B0%B4_2001`, `${BASE_URL}/Perfumes/Dior/%F0%9F%8C%B8_2020`,
  `${BASE_URL}/Perfumes/Dior/a%5Fb%20c%2Fd`, `${BASE_URL}/Perfumes/Di%5For/x`, `${BASE_URL}/Perfumes/Dior/a+b`, `${BASE_URL}/Perfumes/Dior/%c3%a9t%C3%A9`, `${BASE_URL}/Perfumes/Dior/%00`, `${BASE_URL}/Perfumes/Dior/%7E%21%2A`,
  `${BASE_URL}/Perfumes/Dior/L’Heure_Bleue`, `${BASE_URL}/Perfumes/Guerlain/Été 2015`, `${BASE_URL}/Perfumes/Dior/%E2%80%A8`, `${BASE_URL}/Perfumes/Dior/%EF%BB%BFName%EF%BB%BF`, `${BASE_URL}/Perfumes/Dior/%20Name%20`,
  // What decodeURIComponent refuses
  `${BASE_URL}/Perfumes/Dior/100%_Love`, `${BASE_URL}/Perfumes/Dior%/Love`, `${BASE_URL}/Perfumes/Dior/%`, `${BASE_URL}/Perfumes/Dior/%E6`, `${BASE_URL}/Perfumes/Dior/%zz`, `${BASE_URL}/Perfumes/Dior/%C3%28`,
  `${BASE_URL}/Perfumes/Dior/%ED%A0%80`, `${BASE_URL}/Perfumes/Dior/%F4%90%80%80`, `${BASE_URL}/Perfumes/Dior/%C0%AF`, `${BASE_URL}/Perfumes/Dior/%E6%97`, `${BASE_URL}/Perfumes/Dior/%E6%97%`, `${BASE_URL}/Perfumes/Dior/%4`,
  `${BASE_URL}/Perfumes/Dior/%80`, `${BASE_URL}/Perfumes/Dior/%FF`, `${BASE_URL}/Perfumes/Dior/%F8%88%80%80%80`, `${BASE_URL}/Perfumes/%/%`, `${BASE_URL}/Perfumes/Dior/a%2`, `${BASE_URL}/Perfumes/Dior/%E0%80%80`,
  // ...and what it refuses only where it is read
  `${BASE_URL}/Perfumes/Dior/Sauvage/%`, `%/%/%/%/Dior/Sauvage`, `${BASE_URL}/Perfumes/Dior`.concat('%'),
  ...rawNames.filter((_, at) => at % 7 === 0).map((name) => `${BASE_URL}/Perfumes/${encoded(name.split(' ')[0] || 'House')}/${encoded(name)}`),
  ...rawNames.filter((_, at) => at % 31 === 0).map((name) => `${BASE_URL}/Perfumes/House/${name.replace(/ /g, '_')}`),
];
write('parse_perfume_url', cases(addresses, (url) => urls.parsePerfumeUrl(url)));

// ---------- the two small ones ----------

write(
  'parse_rating',
  cases(
    ['8.5', 'Rating: 7', '7.', '.5', 'abc', '', '12.34.56', '１２', '1e5', '007', '-3.2', ' 9.25 of 10', '10', '0', '0.0', '8,5', '٨.٥', 'a1b2', '3.', '3..5', '.', '1.50', '99999999999999999999', '0.000001', '1234567.125'],
    (text) => extractor.parseRating(text),
  ),
);
write(
  'extract_image_url',
  cases(
    [null, '', 'http://media.parfumo.com/a.jpg', 'https://media.parfumo.com/a.jpg', '//media.parfumo.com/a.jpg', '/images/a.jpg', 'images/a.jpg', 'httpx', 'HTTP://x', ' /a.jpg', '/', '//', '///a', 'data:image/png;base64,AAAA', '?a=1', '#a', 'h'],
    (url) => extractor.extractImageUrl(url === null ? undefined : url, BASE_URL),
  ),
);

console.log(`${pages.length} pages; ${rawNames.length} names; ${addresses.length} addresses`);
