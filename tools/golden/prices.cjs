#!/usr/bin/env node
/**
 * Golden data of the price module (src/catalog/prices.rs): tests/golden/prices/*.json.
 * Run: mise exec node@22 -- node tools/golden/prices.cjs
 *
 * What the TypeScript's prices.ts answers, asked in bulk from a seed: size labels, sizes in
 * a text (with where each was found), offers pages put together from every layout a card
 * has, the links inside affiliate links, which offers are a perfume's own bottle, what each
 * size costs and the estimate (computed numbers as their 64 bits), exchange-rate files,
 * conversions, and whole answers as the JSON text they are sent as.
 *
 * What combines the clock, the store and requests is replayed step by step: readings stored
 * and failed over weeks, the old offers taken over once, exchange rates refreshed by hand
 * and on the timer. Each step's answer is kept, and the rows left in the tables at the end.
 * The Rust replays the same steps on its own clock and store (src/catalog/prices_test.rs).
 *
 * Bulky inputs (a page, a list of offers) are kept as one line of text inside the JSON, so
 * a case is a few lines, not hundreds. Nothing here reaches the network: the transport, the
 * clock, the timers, the log and the database (in memory) are stand-ins.
 */
const corpus = require('./text-corpus.cjs');

// The log writes files where it is loaded from: one that only remembers, in its place
const loggerPath = require.resolve(`${corpus.ORACLE}/dist/utils/logger.js`);
let warned = [];
const quiet = { warn: (message) => warned.push(String(message)), error: (message) => warned.push(`error: ${message}`), info() {}, debug() {} };
require.cache[loggerPath] = { id: loggerPath, filename: loggerPath, loaded: true, exports: { __esModule: true, default: quiet } };

const Database = corpus.pack('better-sqlite3');
const mem = new Database(':memory:');
corpus.load('database/database.js').default.db = mem;
corpus.load('catalog/catalog.js').initCatalog();
const { transport, WayError } = corpus.load('catalog/upstream.js');
const prices = corpus.load('catalog/prices.js');

transport.noGap = true;
transport.get = async () => { throw new Error('a golden case asked the network'); };

let nowMs = Date.UTC(2026, 11, 2, 10);
Date.now = () => nowMs;

const r = corpus.rng(20261206);
const { bits } = corpus;
const some = (least, most) => least + r.below(most - least + 1);
const times = (count, make) => Array.from({ length: count }, (_, i) => make(i));
const write = (name, cases) => corpus.write('prices', name, cases);
const HOUR = 3600, DAY = 24 * HOUR;

/** A price as shops print it: mostly with cents */
function money() {
  const kind = r.below(10);
  if (kind < 6) return (r.below(49900) + 100) / 100;
  if (kind < 8) return r.below(400) + 5;
  if (kind < 9) return (r.below(3000) + 1) / 100;
  return (r.below(900000) + 50000) / 100;
}

const SPACES = [' ', ' ', ' ', '  ', '\t', '\n', ' ', ' ', ' ', '　', '﻿', '\r\n', ' '];

// ---------- size labels ----------

function sizeLabels() {
  const labels = [
    ' 50 ml ', '50ml', '50 ml bottle', 'bottle 50 ml', '2000 ml', '2001 ml', '100 ml', '3.4 oz', '3.3 oz', '3.38 oz', '1.7 oz', '1 oz', '2.5 oz', '6.8 oz', '10 oz', '8.4 oz',
    '0.05 oz', '0.06 oz', '0.27 oz', '0.33 oz', '1 ml', '7.5 ml', '12,5 ml', '97 ml', '1.6 oz', '1.3 oz', '2.7 oz', '0.8 oz', '4.2 oz', '2 oz', '4 oz', '1.2 oz', '0.34 oz', '0.4 oz',
    '0.1 oz', '17 oz', '16.9 oz', '8 oz', '12 oz', '33.8 oz', '74 ml', '124 ml', '59 ml', '99 ml', '14 ml', '19 ml', '73 ml', '33 ml', '24.5 ml', '', '1 piece', 'Popular!', '0 ml',
    '5000 ml', 'ml', '16.56 oz', '12.ml', '.5 oz', '5. oz', '1,5,5 ml', '1.5.5 ml', '３０ ml', '30 ｍｌ', '30 мл', '30 Ml', '30 mL', '30 OZ', '30 ML ', '﻿30 ml', '30 ml',
    '30 ml.', '30 mls', '30 fl oz', '30 cl', '1e2 ml', '+30 ml', '-30 ml', '0030 ml', '0.0 oz', '00.5 oz', '67.6 oz', '67.7 oz', '68 oz', '1999.5 ml', '2000.4 ml', '2000.5 ml',
    '19.4 ml', '19.5 ml', '19.74 ml', '19.75 ml', '0.24 ml', '0.25 ml', '0.008 oz', '0.009 oz', '8.45 oz', '8.5 oz', '9 oz', '8.9 oz', '24 ml', '29 ml', '34 ml', '24.0 ml', '24.00 ml', '23.9 ml',
  ];
  // Every whole size, and every ounce figure with one and two decimals
  for (let n = 0; n <= 2100; n += n < 320 ? 1 : 7) labels.push(`${n} ml`);
  for (let n = 0; n <= 80; n++) labels.push(`${n} oz`);
  for (let n = 0; n < 700; n++) labels.push(`${(n / 10).toFixed(1)} oz`);
  for (let n = 0; n < 1300; n++) labels.push(`${(n / 100).toFixed(2)} oz`);
  for (let n = 0; n < 420; n++) labels.push(`${(n / 2).toFixed(1)} ml`);
  for (let n = 0; n < 300; n++) labels.push(`${(n / 1000).toFixed(3)} oz`);
  const units = ['ml', 'ml', 'ml', 'oz', 'oz', 'oz', 'ML', 'OZ', 'Ml', 'oZ', 'cl', 'fl oz', 'l', 'g', '', 'mls', 'ozs', 'm l', 'ml ', 'oz.', 'мл', 'ſz', 'mK', 'ML '];
  const gaps = ['', '', ' ', ' ', ' ', '  ', '\t', ' ', ' ', '\n', '   ', '-', '.'];
  while (labels.length < 6500) {
    const whole = r.chance(1, 12) ? '' : String(r.below(10 ** some(1, 5))).padStart(r.chance(1, 10) ? 3 : 1, '0');
    const part = r.chance(1, 2) ? '' : `${r.pick(['.', '.', ',', '·', ':'])}${r.chance(1, 14) ? '' : String(r.below(10 ** some(1, 4)))}`;
    const label = `${r.chance(1, 9) ? r.pick(SPACES) : ''}${r.chance(1, 25) ? r.pick(['-', '+', '~', 'x']) : ''}${whole}${part}${r.pick(gaps)}${r.pick(units)}${r.chance(1, 9) ? r.pick([...SPACES, ' e', '!', '+']) : ''}`;
    labels.push(label);
  }
  write('size_in_ml', labels.map((label) => ({ input: label, output: prices.sizeInMl(label) })));
}

// ---------- sizes in a text ----------

const NAMES = [
  'CREED AVENTUS eau de parfum', 'Dior Sauvage EDT', 'Baccarat Rouge 540 Extrait de Parfum', 'Paco Rabanne 1 Million', '212 VIP Men', 'Santal 33', 'BR540', 'Chanel N°5', 'CK One',
  'Clive Christian 1872 Clementine', 'Coco Mlle', '4711 Original', 'Angel', 'Naxos', 'Eau de Cologne', 'travel spray', 'sample', 'gift set', 'Le Mâle', 'Khamrah', 'Oud Wood', 'vial', 'mini',
  'L\'Aventure', 'Y Eau de Parfum Intense', 'Molecule 01', 'Côte d\'Azur', 'Ωmega', '香水', '🧴 Tester', 'No.', 'vol.', 'approx.', 'ca.', 'PARFUM', 'e', 'net wt', 'refill', '2 x', '3x', 'x2', 'set of 3:',
];
const NUMBERS = [
  '100', '50', '75', '30', '10', '5', '2', '1', '0', '7.5', '7,5', '1.5', '12,5', '3.4', '3,4', '3.3', '1.7', '1.6', '2.5', '4.2', '6.8', '8.4', '0.5', '0,5', '.5', '.25', '.068', '0.068', '0,27',
  '0.33', '0.34', '0.1', '1,000', '1.000', '1.014', '12345', '0.0345', '1000', '2000', '2001', '5000', '9999', '00.5', '0.5.5', '100.', '100,', '1.25', '10.55', '100.5', '100.55', '100.555',
  '1234.5', '1234.56', '12345.6', '0.123', '0.1234', '.1234', '.', '..5', '5..', '1 000', '17', '16.9', '33.8', '16.56', '74', '124', '24', '29', '99', '24.5', '3.38', '2.4', '0.4', '0.8', '１００', '٣',
];
const UNITS = [
  'ml', 'ml', 'ml', 'ML', 'mL', 'Ml', 'mls', 'MLS', 'mlS', 'cl', 'CL', 'Cl', 'oz', 'oz', 'OZ', 'Oz', 'fl oz', 'fl. oz', 'fl.oz', 'FL.OZ', 'FL. OZ', 'FL OZ', 'floz', 'fl  oz', 'fl oz', 'fl.\noz',
  'us fl oz', 'US FL OZ', 'U.S. FL OZ', 'u.s.fl.oz', 'US FL. OZ', 'u.s fl oz', 'us. fl oz', 'usfloz', 'us  fl  oz', 'u s fl oz', 'us oz', 'u.s. oz', 'uk fl oz', 'fl', 'fl.', 'ounces', 'ounce', 'g', 'l',
  'lbs', 'ml²', 'mk', 'ſl', 'ｍｌ', 'mı', 'oƶ', 'fl..oz', 'fl,oz', 'u..s. fl oz', 'ufl oz', 'ML/3.4 FL.OZ', 'ml/1.7oz', 'ml e', 'cl.',
];
const TAILS = ['', '', '', '', ' ', '.', ',', ')', '!', '+', '/', '-', ' e', 'e', 's', 'x', 'é', 'Z', '2', '_', ' bottle', ' vaporisateur', ' spray', '℮', 'ſ', 'ı', 'K', ' ', '\n'];
const HEADS = ['', '', '', '', ' ', ' ', '(', '/', '+', '-', 'x', 'X', 'a', 'é', '_', '.', ',', ':', '5', '5.', '5,', 'a.', '_.', 'é.', '..', '$', '№', '~', '\n', ' ', '0', '1.'];

function sizeTexts() {
  const texts = [
    '2.5 fl oz', '50 ml 3.4 fl oz', 'Sauvage 24 ml', 'Le Beau 74 ml', '29 ml', 'Layton 124ml', '24 ml + 25 ml', 'EAU DE PARFUM 1.6 FL.OZ.', 'CREED AVENTUS eau de parfum 100ml vaporisateur',
    'Dior Sauvage EDT 60 ML', 'Baccarat Rouge 540 Extrait de Parfum 70 mL e', 'Sauvage,100ml', 'EAU DE PARFUM.50ML', 'Naxos 100 mls', 'Eau de Cologne 10 cl', 'travel spray 7,5 ml', 'sample 1.5ml',
    'Aventus 3.3 FL.OZ.', 'Layton 4.2 fl oz', 'Sauvage 3.4 oz', 'Oud Wood 1.7 US FL. OZ.', 'Khamrah 3.4 U.S. FL OZ', 'Grand Soir 2.4floz', 'mini .25 FL OZ', 'vial 0.068 fl. oz.', 'N°5 3,4 OZ',
    'Aventus 100 ml 3.3 fl oz', '1.7 FL.OZ / 50 ML', 'e 75ml 2.5 fl.oz', '90 ml 3.4 oz', 'Paco Rabanne 1 Million 100ml', '212 VIP Men 80 ml', 'Santal 33 50ml', 'BR540 70ml', 'Chanel N°5', 'CK One',
    'Clive Christian 1872 Clementine', 'Coco 50 Mlle', '5 ozone', '4711 Original', 'Angel 25 g', 'gift set 100 ml + 10 ml', 'Sauvage 3.4 oz and 2 oz', '0 ml', '5000 ml', '',
    '100ML EAU DE PARFUM 100 ml', '1,000 ml', '1.000 ml', '1.014 fl oz', '12345 ml', '0.0345 oz', '2 x 50 ml', '2x50ml', '3 x 10 ml', 'set: 100 ml + 2 x 10 ml', '30-50 ml', '30/50/100 ml',
    '100ml/3.4oz', '50 ml e 1.7 FL.OZ.', '100 mlsx', '100 mls.', '100 mlS 50 ML', '５０ ml', '50 ml 50 ML 1.7oz 1.6 oz', '.5 oz', 'a.5 oz', '5.5 oz', ' .5oz', '0.5oz.5oz', '1 ml1 ml', '1 ml 1ml',
    '10cl10ml', '1 oz1 oz', '100 ml100', '1.7 oz.5 oz', '3.4 oz,5 ml', '1,5 ml,5 ml', '1.5 ml.5 ml', 'x.50ml', 'é.50ml', '_.50ml', '(.50 ml)', '100 ml', '100 ml', '100\nml', '100​ml',
  ];
  while (texts.length < 4200) {
    const parts = [];
    const count = r.chance(1, 6) ? some(3, 7) : some(1, 3);
    for (let i = 0; i < count; i++) {
      const kind = r.below(10);
      if (kind < 2) parts.push(r.pick(NAMES));
      else {
        const gap = r.chance(2, 3) ? r.pick(['', ' ']) : r.pick([...SPACES, '', '-', '.', '​']);
        parts.push(`${r.chance(1, 3) ? `${r.pick(NAMES)} ` : ''}${r.pick(HEADS)}${r.pick(NUMBERS)}${gap}${r.pick(UNITS)}${r.pick(TAILS)}`);
      }
    }
    texts.push(parts.join(r.pick([' ', ' ', ' ', '', ' + ', ' / ', ', ', '\n', ' - '])));
  }
  write('sizes_in_text', texts.map((text, i) => {
    const shopLabel = i % 3 === 2;
    const { metric, ounces } = prices.sizesInText(text, shopLabel);
    // Where each size was found, counted in bytes of UTF-8 as the Rust counts
    const found = [...text.matchAll(prices.SIZE_IN_TEXT)].map((m) => [Buffer.byteLength(text.slice(0, m.index)), m[0], m[1], m[2]]);
    return { input: [text, shopLabel], output: JSON.stringify({ metric: [...metric], ounces: [...ounces], one: prices.sizeInText(text), found }) };
  }));
}

// ---------- offers pages ----------

const esc = (text) => text.replace(/&/g, '&amp;').replace(/"/g, '&quot;').replace(/</g, '&lt;');
const SHOPS = [
  'jomashop.com', 'FragranceX.com (US)', 'sephora.com', 'fragrancenet.com', 'macys.com', 'maxaroma.com (US)', 'ecosmetics.com', 'microperfumes.com', 'flaconi.de', 'douglas.de', 'notino.de',
  'Parfumdreams.de (DE)', 'easycosmetic.de', 'Essenza-Nobile.de', 'BRASTY.DE', 'beautycos.de (DK)', 'a.co.uk', 'shop.pl', 'İstanbul Parfüm', 'ÄÖÜ-Shop.de (AT)', 'ΣΟΦΟΣ ΣΟΦΟΣ', 'shop (us)',
  'shop (USA)', 'shop (U1)', 'shop(US)', 'shop (US) (DE)', '(US)', ' (US) ', 'shop (US) ', ' padded.com ', 'Shop & Co. <b>', 'a "quoted" shop',
  'a-very-long-shop-name-that-goes-on-and-on-well-beyond-sixty-characters-in-all.example.com (US)', 'ünïcödé-shop-name-that-is-also-rather-long-so-that-the-cut-falls-inside-it.example', '🧴 perfumes 🧴',
];
const SIZE_LABELS = [
  '100 ml', '50 ml', '30 ml', '3.4 oz', '1.7 oz', '1 oz', '2.5 oz', '6.8 oz', '0.27 oz', '74 ml', '124 ml', '16.56 oz', '7.5 ml', '12,5 ml', ' 50 ML ', '50ml', '1.6 oz', '200 ml', '4.2 oz', '10 oz',
  '0.05 oz', '2 ml', '1 piece', 'Popular!', '0 ml', '5000 ml', '', '50 ml bottle', '100 ml', '3.4 fl oz', '10 cl', '33.8 oz', '8 ml',
];
const TARGETS = [
  'https://www.jomashop.com/christian-dior-mens-sauvage-edt-spray-fragrances-3348901520195.html', 'https://www.fragrancenet.com/dior-sauvage-cologne/mens/419214', 'http://a.com/perfume',
  'ftp://b.com/perfume', 'https://www.flaconi.de/parfum/dior/sauvage/dior-sauvage-eau-de-toilette.html?variant=80003452-100', 'https://www.douglas.de/de/p/3001016002#top',
  'https://shop.example/a b/ç?q=1&r=é', 'HTTPS://Shop.Example/Path', 'https://münchen-parfüm.de/düfte/100ml', 'https://shop.example:443/x', 'http://shop.example:80/x', 'https://shop.example:8443/x',
  'https://user:pass@shop.example/x', 'https://shop.example', 'https://shop.example/a/../b/./c', 'https://shop.example/%7Etilde/%e4', 'javascript:alert(1)', 'mailto:shop@example.com',
  '//shop.example/x', '/relative/page', 'shop.example/x', '', ' https://shop.example/padded ', 'https://shop.example/x\ty', 'https://[::1]/x', 'https://192.168.1.1/x', 'https://0x7f.1/x',
  'https://shop.example/a\\b', 'https://shop.example/?url=https://inner.example/', 'data:text/html,hi', 'https:shop.example/x', 'https:///shop.example/x', 'http://shop.example/' + 'long/'.repeat(120),
  'https://shop.example/' + 'é'.repeat(100), 'https://exa mple.com/x', 'https://shop.example/x?y=1+2&z=%20', 'https://SHOP.example./x', 'https://shop.example/x#frag ment', 'file:///etc/passwd',
  'https://shop.example/ü?ü=ü#ü', 'https://shop.example/%', 'https://shop.example/%zz', 'https://xn--mnchen-3ya.de/', 'https://shop.example/a%2Fb', 'ws://shop.example/x', 'https://%73hop.example/x',
];

/** An affiliate link around the shop's own page */
function affiliate(target) {
  const kind = r.below(16);
  const enc = encodeURIComponent(target);
  if (kind < 5) return `https://www.dpbolvw.net/click-7518701-14472060?url=${enc}`;
  if (kind < 8) return `https://click.linksynergy.com/link?id=ycDWYSTEIFE&offerid=507761.21643&type=15&murl=${enc}`;
  if (kind === 8) return `https://affiliate.example/?murl=${encodeURIComponent('https://second.example/m')}&url=${enc}`;
  if (kind === 9) return `https://affiliate.example/?url=${enc}&url=${encodeURIComponent('https://second.example/u')}&murl=x`;
  if (kind === 10) return `https://affiliate.example/go?a=1&url=${target}`;
  if (kind === 11) return `https://affiliate.example/go?url=${enc.replace(/%20/g, '+')}#url=https://frag.example/`;
  if (kind === 12) return `https://affiliate.example/go?URL=${enc}&Murl=${enc}`;
  if (kind === 13) return `https://affiliate.example/go?url=&murl=${enc}`;
  if (kind === 14) return `https://affiliate.example/go?murl=${encodeURIComponent(enc)}`;
  return `/go?url=${enc}`;
}

/** One card of an offers page, as the first source builds it, or bent one way */
function card(bend = r.below(60)) {
  const shop = r.chance(1, 5) ? r.pick(SHOPS) : r.pick(SHOPS.slice(0, 18));
  const price = money();
  let [whole, part] = price.toFixed(2).split('.');
  if (price >= 1000 && r.chance(1, 2)) whole = Number(whole).toLocaleString('en-US');
  let sign = r.pick(['$', '$', '$', '€', '€', '£', '']);
  let size = r.chance(1, 4) ? r.pick(SIZE_LABELS) : r.pick(SIZE_LABELS.slice(0, 22));
  let href = r.chance(1, 8) ? 'https://track.flexlinkspro.com/p.ashx?foc=102&fopid=1133996.161771.1.9' : affiliate(r.chance(1, 3) ? r.pick(TARGETS) : r.pick(TARGETS.slice(0, 6)));
  let image = `<img src="20.png" class="prog_img" alt="${esc(shop)}">`;
  let open = 'a', cls = 'card', close = 'a';
  let int = `<span class="price-int">${whole}</span>`;
  let cur = `<span class="price-cur">${sign}</span>`;
  let sup = `<span class="price-sup">${part}${cur}</span>`;
  let label = size === null ? '' : ` <span class="label_a small ml-0-5">${esc(size)}</span>`;
  let priceClass = 'price pblue bold';
  let after = '';
  switch (bend) {
    case 0: image = ''; break;
    case 1: image = '<img src="x.png" class="prog_img">'; break;
    case 2: image = `<img src="x.png" class="prog_img"><img src="y.png" class="prog_img" alt="${esc(shop)}">`; break;
    case 3: image = `<img src="x.png" alt="other.com"><img class="big prog_img" alt='${shop.replace(/'/g, '')}'>`; break;
    case 4: image = `<img class="prog_img" alt="${esc(shop)}"><img class="prog_img" alt="second.com">`; break;
    case 5: image = `<span class="prog_img" alt="span.com"></span>${image}`; break;
    case 6: int = ''; break;
    case 7: int = '<span class="price-int"></span>'; break;
    case 8: int = `<span class="price-int"> ${whole.split('').join(' ')} </span>`; break;
    case 9: int = `<span class="price-int">${whole}</span><span class="price-int">9</span>`; break;
    case 10: int = `<span class="price-int"><b>${whole}</b><i>,</i></span>`; break;
    case 11: int = '<span class="price-int">free</span>'; break;
    case 12: sup = `<span class="price-sup"></span>${cur}`; break;
    case 13: sup = cur; break;
    case 14: sup = `<span class="price-sup">${part[0]}</span>${cur}`; break;
    case 15: sup = `<span class="price-sup">,${part}</span><span class="price-sup">11</span>${cur}`; break;
    case 16: sup = `<span class="price-sup">${part}<span class="price-cur">1${sign}</span></span>`; break;
    case 17: cur = ''; sup = `<span class="price-sup">${part}</span>`; break;
    case 18: sup = `<span class="price-sup">${part}<span class="price-cur"> ${sign}\n</span></span>`; break;
    case 19: sup = `<span class="price-sup">${part}<span class="price-cur">${r.pick(['zł', 'US$', 'EUR', 'USD', '&euro;', '&pound;', '&#36;', '&dollar;', '¥', 'kr', '$$', '€ ', '＄', '&nbsp;$', 'CHF'])}</span></span>`; break;
    case 20: sup = `<span class="price-sup">${part}<span class="price-cur"></span><span class="price-cur">€</span></span>`; break;
    case 21: label = ''; break;
    case 22: label = ` <span class="label_a">Popular!</span> <span class="label_a">${esc(size)}</span>`; break;
    case 23: label = ` <span class="label_a"><b>${esc(size)}</b></span>`; break;
    case 24: label = ''; after = `<span class="label_a">${esc(size)}</span>`; break;
    case 25: priceClass = 'pblue bold'; break;
    case 26: priceClass = 'prices'; break;
    case 27: open = 'div'; close = 'div'; break;
    case 28: cls = 'card big sponsored'; break;
    case 29: cls = 'cards'; break;
    case 30: cls = 'CARD'; break;
    case 31: href = null; break;
    case 32: href = ''; break;
    case 33: after = `<a class="card" href="${esc(affiliate('https://nested.example/x'))}"><img class="prog_img" alt="nested.com"><div class="price"><span class="price-int">5</span><span class="label_a">50 ml</span></div></a>`; break;
    case 34: int = `<span class="price-int">${'9'.repeat(some(5, 7))}</span>`; break;
    case 35: int = '<span class="price-int">0</span>'; sup = `<span class="price-sup">00${cur}</span>`; break;
    case 36: int = '<span class="price-int">99999</span>'; sup = `<span class="price-sup">99${cur}</span>`; break;
    case 37: int = `<span class="price-int">${whole}<!-- was 300 --></span>`; break;
    case 38: label = ` <span class="label_a">${esc(size)}</span><div class="price"><span class="label_a">9 ml</span></div>`; break;
    case 39: image = `<img class="prog_img" alt="${esc(shop)}"`; break;
    default: break;
  }
  const hrefPart = href === null ? '' : ` href="${esc(href)}"`;
  // The picture of the product and the price per ounce, as on the page, on some cards: no rule reads them
  const rest = r.chance(1, 4) ? '<div class="prod_img"><img src="p.jpg" loading="lazy"></div>' : '';
  const shipping = r.chance(1, 4) ? '<div class="shipping"><span class="nowrap">71.24 $ / oz,</span> <span class="nowrap">0.00 $ Shipping</span></div>' : '';
  return `<div class="col"><${open}${hrefPart} class="${cls}" target="_blank">${image}${rest}<div class="${priceClass}"><span class="price-split">${int}${sup}</span>${label}</div>${shipping}${after}</${close}></div>`;
}

function offersPage(cards) {
  const kind = r.below(24);
  const list = cards.join('\n');
  let grid = `<div class="prices-grid mt-0-5 mb-4">${list}</div>`;
  if (kind === 0) grid = `<div class="other-grid">${list}</div>`;
  else if (kind === 1) grid = `<div class="prices-grid">${cards.slice(0, 1).join('')}</div><div class="other-grid">${cards.slice(1).join('')}</div>`;
  else if (kind === 2) grid = `<div class="prices-grid"><div class="prices-grid">${list}</div></div>`;
  else if (kind === 3) grid = `<section class="x prices-grid y"><ul><li>${list}</li></ul></section>`;
  else if (kind === 4) grid = `<div class="prices-grid">${list}`;
  else if (kind === 5) grid = `<table class="prices-grid"><tr><td>${list}</td></tr></table>`;
  else if (kind === 6) grid = `<div class="prices-grid">${cards.slice(0, 1).join('')}</div><div class="prices-grid">${cards.slice(1).join('')}</div>`;
  else if (kind === 7) grid = `<a class="card prices-grid" href="${esc(affiliate('https://self.example/x'))}">${list}</a>`;
  else if (kind === 8) grid = `<p class="prices-grid">${list}</p>`;
  if (kind === 9) return `<div class="prices-header-actions"></div>${grid}`;
  return `<html><head><title>Sauvage by Dior (Eau de Toilette) Preise</title></head><body>
<div class="prices-header-actions flex items-center ml-1"></div>
<h3 class="text-xl mt-2 mb-0-5">Offers<span class="label_a dark ml-0-5">Sponsored</span></h3>
${grid}
<div class="ebay_wrapper"><div class="prices-grid products-grid-ebay mt-0-5 hide"></div></div>
<div class="sim_grid"><a href="https://www.parfumo.com/Perfumes/Dior/Sauvage_Eau_de_Parfum/prices?ref=b3RoZXI=" class="sim_item">Sauvage</a></div>
</body></html>`;
}

function offersPages() {
  const cases = [];
  const add = (html, market) => cases.push({ input: [html, market], output: JSON.stringify(prices.parseOffers(html, market)) });
  add('', 'us');
  add('<html><div class="prices-header-actions"></div>No offers found</html>', 'eu');
  // Every bend of a card by itself, among usual cards, in both markets
  for (let bend = 0; bend < 40; bend++) for (const market of ['us', 'eu']) add(offersPage([card(99), card(bend), card(99)]), market);
  while (cases.length < 450) add(offersPage(times(r.chance(1, 8) ? some(9, 18) : some(1, 6), () => card())), r.pick(['us', 'eu']));
  write('offers_pages', cases);

  // The shop's own page inside a link: one usual card around each link
  const links = [];
  const link = (href) => {
    const html = `<div class="prices-grid"><a${href === null ? '' : ` href="${esc(href)}"`} class="card"><img class="prog_img" alt="a.com"><div class="price"><span class="price-int">20</span><span class="label_a">50 ml</span></div></a></div>`;
    const read = prices.parseOffers(html, 'us');
    if (read.length !== 1) throw new Error(`a card with the link ${href} is no offer`);
    links.push({ input: href, output: read[0].link });
  };
  link(null);
  for (const target of TARGETS) for (const wrap of [(t) => `https://aff.example/?url=${encodeURIComponent(t)}`, (t) => `https://aff.example/?murl=${encodeURIComponent(t)}`, (t) => `https://aff.example/?x=1&url=${t}`, (t) => t]) link(wrap(target));
  const hosts = ['shop.example', 'www.Shop.Example', 'münchen.de', 'xn--mnchen-3ya.de', '127.0.0.1', '[2001:db8::1]', 'shop.example:8080', 'shop.example:443', 'a.b.c.co.uk', 'shop', '例え.jp', 'shop.example.', '1.2.3', '0x10.0x20', 'sh_op.example', 'shop-.example', 'a..b'];
  const paths = ['', '/', '/x', '/a b', '/dior-sauvage-eau-de-toilette-100ml.html', '/é/ü', '/%E0%A4%A', '/a%20b+c', '/a/../b', '/./a//b', '/x;p=1', '/x?y', '/x?y=1&z=2', '/x#f', '/x?y#f', '/\\x', '/x\\y', '/<x>', '/"x"', '/x y?z w#f g', '/' + 'p'.repeat(600), '/^`{|}', '/%41%zz', '/a\tb\nc', '/🧴'];
  const schemes = ['https://', 'https://', 'https://', 'http://', 'HTTP://', 'hTTps://', 'ftp://', 'https:/', 'https:', '//', '', 'shop://', 'https://user@', 'https://u:p@', ' https://', 'https:\\\\'];
  while (links.length < 1700) {
    const target = `${r.pick(schemes)}${r.pick(hosts)}${r.pick(paths)}`;
    const kind = r.below(12);
    const enc = kind === 0 ? target : kind === 1 ? encodeURIComponent(encodeURIComponent(target)) : kind === 2 ? encodeURIComponent(target).replace(/%20/g, '+') : kind === 3 ? encodeURI(target) : encodeURIComponent(target);
    const name = r.pick(['url', 'url', 'url', 'murl', 'murl', 'URL', 'u', 'url ', 'url[]', '%75rl', 'm%75rl', 'ur%6C']);
    const more = r.pick(['', '', '', '&x=1', '&murl=https%3A%2F%2Fother.example%2Fm', '&url=https%3A%2F%2Fother.example%2Fu', '#url=https%3A%2F%2Ffrag.example', '&&', '&url', '&=x', ';url=https%3A%2F%2Fsemi.example']);
    const before = r.pick(['', '', '', 'x=1&', 'murl=https%3A%2F%2Ffirst.example%2Fm&', 'url=&', '&', 'murl&', 'q=a+b&']);
    link(`${r.pick(['https://aff.example/go', 'https://aff.example/', 'http://aff.example/go/', 'https://aff.example', 'aff.example/go', '/go', 'HTTPS://AFF.EXAMPLE/GO', 'https://aff.example/go?', 'mailto:a@b.c', 'x:'])}?${before}${name}=${enc}${more}`);
  }
  write('shop_links', links);
}

// ---------- the perfume's own bottle ----------

const SOLD = [
  ['Dior', 'Sauvage', 'Eau de Toilette'], ['Dior', 'Sauvage', 'Parfum'], ['Dior', 'Sauvage', null], ['Dior', 'Dior Homme Intense', null], ['Dior', 'Dior Homme', 'Eau de Parfum'], ['Mancera', 'Cedrat Boise', undefined],
  ['Jean Paul Gaultier', 'Le Mâle Elixir', null], ['Jean Paul Gaultier', 'Le Mâle', 'Eau de Toilette'], ['Yves Saint Laurent', 'Y Eau de Parfum', null], ['Yves Saint Laurent', 'Y Eau de Parfum Intense', null],
  ['Armaf', 'Club de Nuit Intense Man', 'Parfum'], ['Armaf', 'Club de Nuit Intense Man', 'Eau de Toilette'], ['Alezz', 'Hersh 2', null], ['Giorgio Armani', 'Armani Code Profumo', undefined],
  ['Sol de Janeiro', 'Cheirosa \'71', null], ['Chanel', 'N°5', 'Parfum'], ['Acqua di Parma', 'Colonia', 'Cologne'], ['Afnan', 'Supremacy Gift Sets', null], ['Jo Malone', 'Discovery Set', null],
  ['Mugler', 'Angel', null], ['Maison', 'Sunset', null], ['Parfums de Marly', 'Delina', 'Eau de Parfum'], ['Anything', '', null], ['', '', ''], ['Al Haramain', 'L\'Aventure', 'Eau de Parfum'],
  ['Al Haramain', 'Amber Oud Rouge', 'Extrait de Parfum'], ['Creed', 'Aventus', 'Eau de Parfum'], ['Creed', 'Aventus Cologne', null], ['Tom Ford', 'Oud Wood Intense', 'Eau de Parfum'],
  ['Hermès', 'Terre d\'Hermès Eau Intense Vétiver', 'Eau de Parfum'], ['Maison Francis Kurkdjian', 'Baccarat Rouge 540', 'Extrait de Parfum'], ['Rabanne', '1 Million Elixir', 'Parfum Intense'],
  ['Lattafa', 'Khamrah Qahwa', undefined], ['Xerjoff', 'Erba Pura', 'Eau de Parfum'], ['Kayali', 'Vanilla | 28', 'Hair Mist'], ['Dior', 'Sauvage Elixir', 'Tester'], ['Guerlain', 'Shalimar', 'Eau de Cologne'],
  ['Guerlain', 'Shalimar', 'EdT'], ['Versace', 'Eros', 'eau de toilette'], ['Versace', 'Eros Flame', 'EDP'], ['Azzaro', 'The Most Wanted', 'Eau de Toilette Intense'],
];
const NOISE = [
  'tester', 'refill', 'refillable', 'set', 'gift', 'gift-set', 'giftset', 'coffret', 'intense', 'elixir', 'extreme', 'absolu', 'parfum', 'le-parfum', 'edp', 'edt', 'eau-de-parfum', 'eau-de-toilette',
  'eau-de-cologne', 'cologne', 'extrait', 'extrait-de-parfum', 'spray', '100ml', '100-ml', '3-4-oz', '3.4-oz', 'mens', 'unisex', 'fragrances', 'mist', 'hair-mist', 'body-lotion', 'deodorant',
  'deodorant-stick', 'shower-gel', 'gel', 'after-shave', 'travel', 'travel-spray', 'mini', 'sample', 'decant', 'limited-edition', 'edition', 'collector', 'homme', 'femme', 'sport', 'noir',
  'nachfüllung', 'nachfuellbar', 'rechargeable', 'recharges', 'recharge', 'vapo', 'p-12345', 'pid', '12345', '3348901520195', 'html', 'aspx', 'products', 'p', 'de', 'en_US', 'herren-parfum',
  'damen', 'für', 'und', 'testers', 'sets', 'refills', 'unboxed', 'ohne-verpackung', 'intensa', 'intensely', 'elixirs', 'eau', 'toilette', 'duo', 'kit', 'bundle', 'zestaw', 'probe', 'flakon',
  'TESTER', 'Intense', 'Eau-De-Toilette', '%C3%A9dition', '%E0%A4%A', 'tester%20bottle', 'gift+set', 'eau_de_toilette', 'eau.de.parfum', 'eau%2Dde%2Dtoilette',
];
const PAGE_SHOPS = ['a.com', 'b.com', 'c.de', 'jomashop.com', 'notino.de', 'flaconi.de'];

/** A word list as a shop's page address spells it */
function slug(sold) {
  const words = [];
  const own = `${sold[0]} ${sold[1]} ${sold[2] ?? ''}`.normalize('NFD').replace(/[̀-ͯ]/g, '').toLowerCase().split(/[^a-z0-9]+/).filter(Boolean);
  const kind = r.below(12);
  if (kind === 0) return r.pick(['de/p/3001016002', 'p-463219', '', '/', '12345.html', 'dior/p-463219', 'products']);
  for (const word of own) if (r.chance(4, 5) || kind < 6) words.push(word);
  for (let i = some(0, kind < 5 ? 1 : 3); i > 0; i--) words.splice(r.below(words.length + 1), 0, r.pick(NOISE));
  if (kind === 1) words.splice(0, words.length, ...sold[0].toLowerCase().split(' '), r.pick(NOISE));
  if (r.chance(1, 12)) words.reverse();
  let joined = words.join(r.pick(['-', '-', '-', '-', '/', '_', '+', '.', '%20', '--']));
  if (r.chance(1, 10)) joined = joined.toUpperCase();
  if (r.chance(1, 12)) joined += r.pick(['?ref=tester', '#refill', '?variant=intense-set', '/']);
  return joined;
}

function ownOffers() {
  const cases = [];
  while (cases.length < 2400) {
    const sold = r.pick(SOLD);
    const other = r.chance(1, 5) ? r.pick(SOLD) : sold;
    const offers = times(r.chance(1, 10) ? some(7, 12) : some(1, 6), () => {
      const shop = r.pick(PAGE_SHOPS);
      const from = r.chance(1, 6) ? other : sold;
      const kind = r.below(20);
      const link = kind === 0 ? null : kind === 1 ? 'not an address' : kind === 2 ? '' : kind === 3 ? `/${slug(from)}` : kind === 4 ? `mailto:${slug(from)}` : `https://www.${shop}/${slug(from)}`;
      const offer = { shop, ml: r.pick([100, 100, 100, 50, 75]), price: r.pick([100, 100, 80.74, 56.99, 120, 45]), currency: 'EUR', link };
      if (r.chance(1, 7)) offer.title = r.chance(1, 8) ? '' : `${from[0]} ${from[1]} ${r.chance(1, 2) ? from[2] ?? '' : ''} ${r.chance(1, 2) ? r.pick(NOISE).replace(/-/g, ' ') : ''} 100 ml`.replace(/ +/g, ' ');
      if (r.chance(1, 20)) offer.verified = false;
      return offer;
    });
    const asked = { house: sold[0], name: sold[1] };
    if (sold[2] !== undefined) asked.version = sold[2];
    const alone = r.chance(1, 4);
    const own = prices.ownOffers(offers, asked, alone);
    cases.push({ input: JSON.stringify({ offers, sold: asked, alone }), output: own.map((offer) => offers.indexOf(offer)).join(' ') });
  }
  write('own_offers', cases);
}

// ---------- what a size costs ----------

const SIZES = [1, 1.5, 2, 5, 7.5, 8, 10, 12.5, 14.5, 15, 20, 30, 35, 50, 60, 75, 90, 100, 105, 125, 150, 200, 250, 500];
const ESTIMATED = [1, 2, 5, 8, 10, 14.5, 15, 16, 30, 50, 75, 100, 125, 200, 1000];
const COUNTERS = ['a.com', 'A.com', 'b.com', 'B.com', 'ä.de', 'z.com', 'Z.com', 'a-b.com', 'a.b.com', 'a b', 'ab', 'aB', 'é.fr', 'e.fr', 'É.fr', '1.com', '10.com', '2.com', 'ß.de', 'ss.de', 'shop', 'Shop', 'SHOP', 'œ', 'oe', '', ' a'];
const size = (s) => [s.ml, bits(s.price), bits(s.low), bits(s.high), s.shops];

/** What shops ask for a perfume: a few sizes, each at some shops, around one price curve */
function listing(most = 40) {
  const sizes = times(some(1, 7), () => r.pick(SIZES));
  const base = money();
  const count = r.chance(1, 8) ? some(Math.min(20, most), most) : some(0, Math.min(12, most));
  return times(count, () => {
    const ml = r.pick(sizes);
    const kind = r.below(12);
    const fair = base * (ml / 100) ** 0.55;
    const price = kind === 0 ? money() : kind === 1 ? Math.round(fair) : kind === 2 ? Math.round(fair * 100) / 100 : Math.round(fair * (0.8 + r.below(41) / 100) * 100) / 100;
    return [r.chance(1, 6) ? r.pick(COUNTERS) : r.pick(COUNTERS.slice(0, 9)), ml, Math.max(price, 0.01)];
  });
}

function whatSizesCost() {
  const lists = [];
  while (lists.length < 2000) lists.push(listing());
  write('by_size', lists.map((offers) => {
    const sizes = prices.bySize(offers.map(([shop, ml, price]) => ({ shop, ml, price })));
    return {
      input: JSON.stringify(offers),
      output: JSON.stringify({ sizes: sizes.map(size), usual: prices.usualSize(sizes), estimates: [2, 8, 14.5, 15, 30, 50, 75, 100, 200].map((ml) => { const found = prices.estimate(sizes, ml); return found ? [found.basis, bits(found.price)] : null; }) }),
    };
  }));

  const estimates = [];
  while (estimates.length < 4000) {
    const sizes = times(r.chance(1, 12) ? 0 : some(1, 8), () => {
      const price = money();
      return { ml: r.pick(SIZES), price, low: Math.round(price * 90) / 100, high: Math.round(price * 110) / 100, shops: r.chance(1, 3) ? some(2, 18) : 1 };
    });
    const ml = r.chance(1, 5) ? (r.below(40000) + 1) / 20 : r.chance(1, 2) ? r.pick(ESTIMATED) : r.pick(SIZES);
    const found = prices.estimate(sizes, ml);
    estimates.push({
      input: JSON.stringify({ sizes: sizes.map((s) => [s.ml, s.price, s.low, s.high, s.shops]), ml }),
      output: found ? JSON.stringify({ basis: found.basis, price: bits(found.price), low: found.low ?? null, high: found.high ?? null, shops: found.shops ?? null }) : null,
    });
  }
  write('estimate', estimates);

  const usual = [];
  while (usual.length < 2500) {
    const sizes = times(r.chance(1, 15) ? 0 : some(1, 7), () => { const ml = r.pick(SIZES); return { ml, price: ml, low: ml, high: ml, shops: some(1, r.chance(1, 4) ? 18 : 6) }; });
    const counted = r.chance(1, 2) ? null : times(some(0, 6), () => [r.chance(4, 5) && sizes.length ? r.pick(sizes).ml : r.pick(SIZES), some(1, 12)]);
    usual.push({ input: JSON.stringify({ sizes: sizes.map((s) => [s.ml, s.shops]), listing: counted }), output: prices.usualSize(sizes, counted ? new Map(counted) : undefined) });
  }
  write('usual_size', usual);
}

// ---------- exchange rates ----------

const TABLES = [
  { day: '2026-12-01', perEuro: { EUR: 1, USD: 1.16, JPY: 180.55, BGN: 1.9558, CZK: 24.207, DKK: 7.4689, GBP: 0.875, HUF: 381.6, PLN: 4.2285, RON: 5.09, SEK: 10.943, CHF: 0.9336, ISK: 147.6, NOK: 11.7295, TRY: 49.2513, AUD: 1.7707, BRL: 6.1941, CAD: 1.6263, CNY: 8.2177, HKD: 9.0349, IDR: 19367.25, ILS: 3.7773, INR: 104.117, KRW: 1705.01, MXN: 21.2305, MYR: 4.7961, NZD: 2.0279, PHP: 68.105, SGD: 1.5052, THB: 37.091, ZAR: 19.8683 } },
  { day: '2026-11-28', perEuro: { EUR: 1, USD: 1.0837, GBP: 0.83205, RON: 4.9771, CHF: 0.93, JPY: 163.07 } },
  { day: '2026-12-02', perEuro: { EUR: 1, USD: 1.1601, RON: 5.0897, GBP: 0.8749, ZRO: 0, TNY: 0.000001, BIG: 1000000 } },
];
const CURRENCIES = ['EUR', 'USD', 'USD', 'GBP', 'RON', 'JPY', 'CHF', 'IDR', 'XYZ', 'ZRO', 'TNY', 'BIG', 'usd', ''];

/** The bank's file, or something like it */
function ratesFile(day, lines) {
  return `<?xml version="1.0" encoding="UTF-8"?>
<gesmes:Envelope xmlns:gesmes="http://www.gesmes.org/xml/2002-08-01" xmlns="http://www.ecb.int/vocabulary/2002-08-01/eurofxref">
\t<gesmes:subject>Reference rates</gesmes:subject>
\t<Cube>
\t\t<Cube time='${day}'>
${lines.join('\n')}
\t\t</Cube>
\t</Cube>
</gesmes:Envelope>`;
}
const USUAL = 'USD JPY BGN CZK DKK GBP HUF PLN RON SEK CHF ISK NOK TRY AUD BRL CAD CNY HKD IDR ILS INR KRW MXN MYR NZD PHP SGD THB ZAR'.split(' ');
const rate = () => r.pick(['1.1600', '5.0900', '0.8750', '180.55', '19367.25', '1.9558', '24.207', '1', '2.5', '0.0001', '1705.01', '7.4689']);
const dayOf = (at) => new Date(at * 1000).toISOString().slice(0, 10);
/** The bank's file of a day as the replayed scenarios serve it: the same in the Rust tests (good_file) */
const goodFile = (day) => ratesFile(day, USUAL.map((code, i) => `\t\t\t<Cube currency='${code}' rate='${i + 1}.${String(16 + i * 7).padStart(2, '0')}'/>`));

function exchangeRates() {
  const files = [goodFile('2026-12-01'), goodFile('2026-12-01').replace(/'/g, '"'), '<html>Just a moment</html>', '', ratesFile('today', []), ratesFile('2026-12-01', [])];
  while (files.length < 300) {
    const kind = r.below(22);
    const codes = kind === 0 ? USUAL.slice(0, some(15, 22)) : kind === 1 ? USUAL.filter((code) => code !== 'USD') : kind === 2 ? [...USUAL.slice(0, 18), ...USUAL.slice(0, some(1, 6))] : USUAL;
    const lines = codes.map((code) => {
      const bend = r.below(40);
      const value = bend === 0 ? r.pick(['0', '0.0', '.', '..5', '1.2.3', '9'.repeat(310), '1e5', '-1.5', '', '1,5', ' 1.5', '0000', '5.', '.5', '00.50', '1.5 ']) : rate();
      const name = bend === 1 ? r.pick([code.toLowerCase(), `${code}X`, code.slice(0, 2), 'EUR', 'ÄÖÜ', 'usd']) : code;
      const q = bend === 2 ? '"' : '\'';
      const gap = bend === 3 ? r.pick(['  ', '\n\t\t\t\t', ' ', '\t', '\r\n', '', ' ', '﻿ ']) : ' ';
      if (bend === 4) return `\t\t\t<Cube rate=${q}${value}${q} currency=${q}${name}${q}/>`;
      if (bend === 5) return `\t\t\t<cube currency=${q}${name}${q} rate=${q}${value}${q}/>`;
      if (bend === 6) return `\t\t\t<Cube currency=${q}${name}${q} multiplier="1" rate=${q}${value}${q}/>`;
      if (bend === 7) return `\t\t\t<Cube currency=${q}${name}' rate="${value}${q}/>`;
      return `\t\t\t<Cube${gap}currency=${q}${name}${q}${bend === 8 ? gap : ' '}rate=${q}${value}${q}/>`;
    });
    let file = ratesFile(r.pick(['2026-12-01', '2026-12-02', '2026-02-30', '0000-00-00', '2026-12-01', '2026-12-01', '2026-1-01', '26-12-01', '2026-12-01T00:00', ' 2026-12-01', '２０２６-12-01']), lines);
    if (kind === 3) file = file.replace("<Cube time='", r.pick(['<Cube  time="', '<Cube\ttime=\'', '<Cube\ntime=\'', '<Cube time=\'', '<Cubetime=\'', '<cube time=\'', '<Cube Time=\'', '<Cube date=\'']));
    if (kind === 4) file = file.replace('<Cube>', "<Cube time='2025-01-02'>");
    if (kind === 5) file = file.replace(/\n/g, '\r\n');
    if (kind === 6) file = file.replace(/\s+/g, ' ');
    if (kind === 7) file = `${file}\n${file.replace('2026', '2027')}`;
    if (kind === 8) file = file.slice(0, r.below(file.length));
    files.push(file);
  }
  write('parse_rates', files.map((file) => { const read = prices.parseRates(file); return { input: file, output: read ? JSON.stringify(read) : null }; }));

  write('tables', TABLES);
  const conversions = [];
  while (conversions.length < 3000) {
    const table = r.chance(1, 8) ? null : r.below(TABLES.length);
    const amount = r.chance(1, 12) ? r.pick([0, 0.01, 1e9, -5, 1e-7]) : money();
    const from = r.pick(CURRENCIES), to = r.chance(1, 6) ? from : r.pick(CURRENCIES);
    const converted = prices.convert(amount, from, to, table === null ? null : TABLES[table]);
    conversions.push({ input: [amount, from, to, table], output: converted === null ? null : bits(converted) });
  }
  write('convert', conversions);
}

// ---------- the answer ----------

/** An offer as it is stored: from a shop list, from a shop's own page, or quoted in a search result */
function offer(shop, ml, price, currency, kind = r.below(14)) {
  if (kind === 0) return { ml, price, currency, shop, link: `https://${shop}/x`, title: `X ${ml} ml`, verified: false };
  if (kind === 1) return { shop, ml, price, currency, link: `https://${shop}/x`, title: `X ${ml} ml` };
  return { shop, ml, price, currency, link: r.chance(1, 3) ? `https://www.${shop}/x` : null };
}

/** What is stored of a perfume in a market, as `held` gives it */
function heldOffers(most = 40) {
  const main = r.pick(['USD', 'USD', 'EUR', 'EUR', 'GBP', 'XYZ']);
  const offers = listing(most).map(([shop, ml, price]) => offer(shop, ml, price, r.chance(1, 9) ? r.pick(['USD', 'EUR', 'RON', 'XYZ', 'ZRO']) : main));
  const at = 1796000000 + r.below(40 * DAY);
  const kind = r.below(16);
  const seenAt = kind === 0 ? null : kind === 1 ? at - some(1, 60 * DAY) : kind === 2 ? at + 5 : kind === 3 ? 0 : at;
  return {
    offers: kind === 4 ? null : kind === 5 ? [] : offers, at: kind === 6 || kind === 4 ? null : kind === 7 ? 0 : at, seenAt: kind === 4 ? null : seenAt,
    fresh: r.chance(2, 3), due: r.chance(1, 3), failures: r.chance(1, 4) ? some(1, 5) : 0, retryIn: r.chance(1, 5) ? some(1, 6 * HOUR) : 0,
  };
}

function answers() {
  const cases = [];
  while (cases.length < 1200) {
    const stored = r.chance(1, 25) ? null : heldOffers(r.chance(1, 12) ? 40 : 10);
    const listed = stored?.offers ?? [];
    const ask = { id: some(1, 99999) };
    const sizeKind = r.below(8);
    if (sizeKind < 3 && listed.length) ask.ml = r.pick(listed).ml;
    else if (sizeKind < 5) ask.ml = r.pick([...ESTIMATED, 0, 33, 2.5]);
    if (r.chance(1, 2)) ask.currency = r.pick(['USD', 'EUR', 'EUR', 'RON', 'GBP', 'XYZ', 'ZRO', '']);
    const table = r.chance(1, 4) ? null : r.below(TABLES.length);
    if (r.chance(3, 5)) { ask.market = r.pick(['eu', 'us']); ask.via = r.pick(['list', 'list', 'search']); }
    const said = prices.answer(ask.id, stored, { ml: ask.ml, currency: ask.currency }, table === null ? null : TABLES[table], ask.market, ask.via);
    cases.push({
      input: JSON.stringify({ ...ask, stored, table }),
      output: {
        answer: JSON.stringify(said), main: prices.mainCurrency(listed), needs: prices.needsRates(stored, ask.currency), gives: prices.givesPrice(stored, ask.ml),
        settled: prices.settled(stored), listed: stored ? prices.listedNow(stored) : null,
      },
    });
  }
  write('answers', cases);
}

// ---------- stored offers, step by step ----------

const forget = (...tables) => { for (const table of tables) mem.prepare(`DELETE FROM ${table}`).run(); };
const offersRows = (table) => mem.prepare(`SELECT id, market, offers, seen_at, fetched_at, tried_at, failures,
  typeof(offers) || ' ' || typeof(seen_at) || ' ' || typeof(fetched_at) || ' ' || typeof(tried_at) || ' ' || typeof(failures) AS kinds FROM ${table} ORDER BY id, market`).raw().all().map((row) => JSON.stringify(row));
const historyRows = () => mem.prepare(`SELECT id, market, day, ml, price, low, high, shops, currency,
  typeof(ml) || ' ' || typeof(price) || ' ' || typeof(low) || ' ' || typeof(high) || ' ' || typeof(shops) AS kinds FROM price_history ORDER BY id, market, day, ml`).raw().all()
  .map(([id, market, day, ml, price, low, high, shops, currency, kinds]) => JSON.stringify([id, market, day, bits(ml), bits(price), bits(low), bits(high), shops, currency, kinds]));
const WAITS = [0, 0, 1, 59, HOUR, 6 * HOUR - 1, 6 * HOUR, 6 * HOUR + 1, DAY - 1, DAY, 2 * DAY, 4 * DAY, 7 * DAY - 1, 7 * DAY, 7 * DAY + 1, 8 * DAY, 16 * DAY, 30 * DAY - 1, 30 * DAY, 30 * DAY + 1, 32 * DAY];
const STARTS = [Date.UTC(2026, 11, 2, 10) / 1000, Date.UTC(2026, 11, 31, 23, 59, 58) / 1000, Date.UTC(2027, 1, 28, 23, 0, 0) / 1000, Date.UTC(2028, 1, 28, 23, 59, 59) / 1000, 1796163952];

function heldAs(id, market, via) {
  const stored = prices.held(id, market, via);
  if (!stored) return null;
  return { ...stored, offers: stored.offers === null ? null : JSON.stringify(stored.offers), settled: prices.settled(stored), listed: prices.listedNow(stored) };
}

function storedOffers() {
  const scenarios = [];
  while (scenarios.length < 140) {
    forget('market_offers', 'web_offers', 'price_history');
    let at = r.pick(STARTS);
    const steps = [];
    const ids = times(some(1, 3), (i) => i + 1);
    for (let n = some(12, 34); n > 0; n--) {
      at += r.pick(WAITS);
      nowMs = at * 1000 + r.below(1000);
      const id = r.pick(ids), market = r.pick(['eu', 'us']), via = r.chance(1, 3) ? 'search' : 'list';
      const kind = r.below(20);
      if (kind < 6) {
        const currency = market === 'eu' ? 'EUR' : 'USD';
        const offers = listing(5).map(([shop, ml, price]) => offer(shop, ml, price, r.chance(1, 8) ? r.pick(['USD', 'EUR', 'GBP']) : currency, via === 'search' ? r.below(3) : 5));
        prices.store(id, offers, market, via);
        steps.push({ at: nowMs, op: 'store', id, market, via, offers: JSON.stringify(offers) });
      } else if (kind < 9) {
        prices.store(id, [], market, via);
        steps.push({ at: nowMs, op: 'store', id, market, via, offers: '[]' });
      } else if (kind < 12) {
        prices.storeUnread(id, market, via);
        steps.push({ at: nowMs, op: 'unread', id, market, via });
      } else if (kind < 18) {
        steps.push({ at: nowMs, op: 'held', id, market, via, expect: heldAs(id, market, via) });
      } else {
        steps.push({ at: nowMs, op: 'history', id, market, expect: prices.history(id, market).map((p) => [p.day, bits(p.ml), bits(p.price), bits(p.low), bits(p.high), p.shops, p.currency]) });
      }
    }
    scenarios.push({ input: steps.map((step) => JSON.stringify(step)), output: { market_offers: offersRows('market_offers'), web_offers: offersRows('web_offers'), price_history: historyRows() } });
  }
  write('stored_offers', scenarios);
}

// ---------- the old offers, taken over once ----------

function takenOver() {
  const scenarios = [];
  while (scenarios.length < 120) {
    forget('market_offers', 'web_offers', 'price_history', 'price_offers');
    mem.prepare("DELETE FROM migrations WHERE name = 'offers-by-market'").run();
    nowMs = (r.pick(STARTS) + r.below(DAY)) * 1000;
    const market = r.pick(['us', 'us', 'eu']);
    const sold = {};
    const old = times(some(0, 7), (i) => {
      const id = 900 + i;
      const perfume = r.pick(SOLD);
      sold[id] = r.chance(1, 6) ? null : { house: perfume[0], name: perfume[1], version: perfume[2] ?? null };
      const kind = r.below(12);
      const offers = kind === 0 ? null : kind === 1 ? '[]' : kind === 2 ? '' : JSON.stringify(times(some(1, 6), () => ({
        shop: r.pick(PAGE_SHOPS), ml: r.pick([100, 100, 50, 74, 24, 99, 7.5, 12.5, 100.5, 0, 2500, 19, 124, 33.5]), price: money(), currency: 'USD',
        link: r.chance(1, 3) ? null : `https://www.${r.pick(PAGE_SHOPS)}/${slug(perfume)}`,
      })));
      const fetched = kind === 0 && r.chance(1, 2) ? null : 1790000000 + r.below(200 * DAY);
      return [id, offers, fetched, r.chance(1, 3) ? 1790000000 + r.below(200 * DAY) : 0];
    });
    for (const row of old) mem.prepare('INSERT INTO price_offers (id, offers, fetched_at, tried_at) VALUES (?, ?, ?, ?)').run(...row);
    // What is stored for a market already stays
    const there = [];
    for (const [id] of old) {
      if (!r.chance(1, 5)) continue;
      const stays = { id, market: r.pick(['us', 'eu']), offers: JSON.stringify(r.chance(1, 3) ? [] : [offer('newer.com', 50, 80, 'USD', 5)]) };
      prices.store(stays.id, JSON.parse(stays.offers), stays.market);
      there.push(stays);
    }
    const taken = prices.takeOver(market, (id) => sold[id]);
    const again = prices.takeOver(r.pick(['us', 'eu']), (id) => sold[id]);
    scenarios.push({ input: JSON.stringify({ at: nowMs, market, old, sold, there }), output: { taken, again, market_offers: offersRows('market_offers'), history: historyRows().length } });
  }
  write('take_over', scenarios);
}

// ---------- exchange rates, refreshed ----------

/** The rates of the usual file (goodFile), as they are stored: written "usual" in a row, not out again each time */
const USUAL_RATES = JSON.stringify(prices.parseRates(goodFile('2026-12-01')).perEuro);
const ratesRow = () => {
  const row = mem.prepare("SELECT day, rates, fetched_at, tried_at, typeof(fetched_at) || ' ' || typeof(tried_at) AS kinds FROM exchange_rates WHERE base = 'EUR'").raw().get();
  return row ? row.map((value) => (value === USUAL_RATES ? 'usual' : value)) : null;
};
const flush = () => new Promise((resolve) => setImmediate(resolve));
const REPLIES = [
  { status: 200, good: true }, { status: 200, good: true }, { status: 200, good: true }, { status: 200, body: '<html></html>' }, { status: 200, body: '<html><title>Just a moment...</title></html>' },
  { status: 500, body: 'error' }, { status: 404, body: '' }, { status: 403, body: '' }, { status: 429, body: 'slow down' }, { status: 301, body: '', redirect: 'https://www.ecb.europa.eu/elsewhere' },
  { fails: 'timed out after 20 s' }, { way: 'the proxy is down' }, { status: 200, short: true },
];

/** What the bank answers to a request made now */
function answerOf(reply) {
  if (reply.fails) throw new Error(reply.fails);
  if (reply.way) throw new WayError(reply.way);
  const body = reply.good ? goodFile(dayOf(nowMs / 1000)) : reply.short ? ratesFile(dayOf(nowMs / 1000), USUAL.slice(0, 12).map((code) => `\t\t\t<Cube currency='${code}' rate='2.5'/>`)) : reply.body;
  return { status: reply.status, body, redirect: reply.redirect ?? '' };
}

async function ratesRefreshed() {
  const waits = [0, 1, 59 * 60, HOUR - 1, HOUR, HOUR + 1, 2 * HOUR, 6 * HOUR - 1, 6 * HOUR, 6 * HOUR + 1, 12 * HOUR, DAY, DAY + 1, 2 * DAY];
  const scenarios = [];
  while (scenarios.length < 150) {
    forget('upstream_requests', 'upstream_state', 'exchange_rates');
    let at = r.pick(STARTS);
    const steps = [];
    const calm = r.chance(1, 2);
    let asked = 0;
    for (let n = some(6, 22); n > 0; n--) {
      at += r.pick(waits);
      nowMs = at * 1000 + r.below(1000);
      const reply = calm && r.chance(2, 3) ? REPLIES[0] : r.pick(REPLIES);
      let url = null;
      transport.get = async (asked_for) => { asked += 1; url = asked_for; return answerOf(reply); };
      warned = [];
      await prices.refreshRates();
      const table = prices.rates();
      steps.push(JSON.stringify({ at: nowMs, reply, expect: { asked, url, day: table ? table.day : null, row: ratesRow(), warned } }));
    }
    scenarios.push({ input: steps, output: asked });
  }
  write('rates_refreshed', scenarios);
}

/** Timers that move only when told to, with the clock */
function heldTimers() {
  const timers = [];
  const real = { setTimeout: global.setTimeout, setInterval: global.setInterval };
  let made = 0;
  const set = (every) => (run, ms = 0) => { const timer = { made: made += 1, due: nowMs + ms, run, every: every ? ms : null, unref() { return timer; } }; timers.push(timer); return timer; };
  global.setTimeout = set(false);
  global.setInterval = set(true);
  return {
    async advance(ms) {
      const end = nowMs + ms;
      for (;;) {
        await flush();
        const [next] = timers.filter((timer) => timer.due <= end).sort((a, b) => a.due - b.due || a.made - b.made);
        if (!next) break;
        nowMs = next.due;
        if (next.every === null) timers.splice(timers.indexOf(next), 1); else next.due += next.every;
        next.run();
      }
      nowMs = end;
      await flush();
    },
    restore() { Object.assign(global, real); },
  };
}

async function ratesOnTheTimer() {
  const scenarios = [];
  while (scenarios.length < 40) {
    forget('upstream_requests', 'upstream_state', 'exchange_rates');
    nowMs = r.pick(STARTS) * 1000 + r.below(1000);
    const start = nowMs;
    // What the bank answers to the first request, the second, ...: the last one from then on
    const replies = times(some(1, 9), () => (r.chance(1, 2) ? REPLIES[0] : r.pick(REPLIES)));
    if (scenarios.length % 5 === 0) replies.splice(0, replies.length, r.pick(REPLIES.slice(3)));
    const requests = [];
    transport.get = async () => { requests.push(nowMs - start); return answerOf(replies[Math.min(requests.length, replies.length) - 1]); };
    warned = [];
    const timers = heldTimers();
    prices.startRates();
    const steps = [];
    for (let n = some(4, 14); n > 0; n--) {
      const ms = r.pick([29999, 1, 30000, 60 * 1000, HOUR * 1000 - 30001, HOUR * 1000, HOUR * 1000 + 1, 3 * HOUR * 1000, 6 * HOUR * 1000, 7 * HOUR * 1000, DAY * 1000]);
      await timers.advance(ms);
      const table = prices.rates();
      steps.push(JSON.stringify({ advance: ms, expect: { requests: [...requests], day: table ? table.day : null, row: ratesRow() } }));
    }
    timers.restore();
    scenarios.push({ input: { start, replies: replies.map((reply) => JSON.stringify(reply)), steps }, output: warned });
  }
  write('rates_on_the_timer', scenarios);
}

(async () => {
  sizeLabels();
  sizeTexts();
  offersPages();
  ownOffers();
  whatSizesCost();
  exchangeRates();
  answers();
  storedOffers();
  takenOver();
  await ratesRefreshed();
  await ratesOnTheTimer();
})().catch((err) => { console.error(err); process.exit(1); });
