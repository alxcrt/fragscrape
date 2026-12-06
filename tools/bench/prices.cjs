#!/usr/bin/env node
/**
 * Timings of the TypeScript's prices, on the inputs benches/prices.rs times the Rust on.
 * Run: mise exec node@22 -- node tools/bench/prices.cjs
 * Prints one line per case: name<TAB>ns per call.
 *
 * The inputs are made from a seed, the same way in both files (`CHECK` is a sum over all
 * of them, and the same number there): 512 texts as a label or a shop writes a perfume
 * with its size, 4 offers pages of 120 offers each, 64 perfumes with 40 offers each, and
 * a shelf of 50 perfumes whose offers are in the store. A call is one text's sizes, one
 * page read, one list of offers told apart, priced or answered, one list stored, and the
 * whole shelf answered from the store.
 */
const path = require('node:path');

const ORACLE = require('../e2e/lib/common.cjs').oraclePath();
const load = name => require(path.join(ORACLE, 'dist', name));
Object.assign(process.env, { NODE_ENV: 'test', LOG_LEVEL: 'error' });
const prices = load('catalog/prices.js');
const catalog = load('catalog/catalog.js');

// --- the inputs (the same in benches/prices.rs) ---
const SEED = 20261206, TEXTS = 512, PAGES = 4, CARDS = 120, LISTS = 64, OFFERS = 40, SHELF = 50, CHECK = 3939966943;
const HOUSES = ['Dior', 'Chanel', 'Creed', 'Mancera', 'Armaf', 'Jean Paul Gaultier', 'Yves Saint Laurent', 'Parfums de Marly', 'Tom Ford', 'Lattafa'];
const NAMES = ['Sauvage', 'Aventus', 'Cedrat Boise', 'Club de Nuit Intense Man', 'Le Male', 'Y', 'Layton', 'Oud Wood', 'Khamrah', 'Bleu de Chanel'];
const VERSIONS = ['Eau de Parfum', 'Eau de Toilette', 'Parfum', 'Extrait de Parfum', 'Elixir'];
const SHOPS = ['notino.de', 'flaconi.de', 'douglas.de', 'parfumdreams.de', 'easycosmetic.de', 'brasty.de', 'beautycos.de', 'essenza-nobile.de',
  'jomashop.com', 'fragrancenet.com', 'fragrancex.com', 'sephora.com', 'macys.com', 'maxaroma.com', 'breuninger.com', 'ulta.com'];
const SIZES = [2, 8, 10, 30, 50, 60, 75, 100, 125, 150, 200];
/** What each size costs about, in cents */
const ABOUT = [900, 2400, 2800, 6500, 9000, 10000, 11500, 13500, 15500, 17500, 21000];
/** mulberry32 */
function rng(seed) {
  let a = seed >>> 0;
  const next = () => {
    a = (a + 0x6d2b79f5) >>> 0;
    let t = a;
    t = Math.imul(t ^ (t >>> 15), t | 1);
    t ^= t + Math.imul(t ^ (t >>> 7), t | 61);
    return (t ^ (t >>> 14)) >>> 0;
  };
  const below = n => next() % n;
  return { below, pick: list => list[below(list.length)] };
}
const r = rng(SEED);
const slug = text => text.toLowerCase().split(' ').join('-');
/** A size in ounces as a label prints it: one decimal */
const ounces = ml => { const tenths = Math.round((ml * 10) / 29.5735); return `${Math.floor(tenths / 10)}.${tenths % 10}`; };
/** A price about what the size costs, in cents */
const cents = at => Math.floor((ABOUT[at] * (850 + r.below(301))) / 1000);

const texts = [];
for (let i = 0; i < TEXTS; i++) {
  const ml = r.pick(SIZES);
  const kind = r.below(5);
  const size = kind === 0 ? `${ml} ml` : kind === 1 ? `${ml}ML / ${ounces(ml)} FL.OZ.` : kind === 2 ? `${ounces(ml)} fl oz` : kind === 3 ? `${ml} ml e ${ounces(ml)} US FL. OZ.` : `${ml} ml + ${r.pick(SIZES)} ml`;
  const house = r.pick(HOUSES);
  const name = r.pick(NAMES);
  texts.push(`${house} ${name} ${r.pick(VERSIONS)} ${size} Natural Spray Vaporisateur`);
}

/** One offer as the first source's offers page has it */
function card() {
  const shop = r.pick(SHOPS);
  const at = r.below(SIZES.length);
  const kind = r.below(10);
  const price = cents(at);
  const ml = SIZES[at];
  const label = kind === 0 ? '' : kind === 1 ? '1 piece' : kind < 5 ? `${ounces(ml)} oz` : `${ml} ml`;
  const sign = kind === 9 ? '' : shop.endsWith('.de') ? '€' : '$';
  const href = `https://www.dpbolvw.net/click-7518701-14472060?sid=${r.below(100000)}&url=${encodeURIComponent(`https://www.${shop}/christian-dior-mens-sauvage-edt-spray-${ml}-ml-3348901520195.html`)}`;
  return `<div class="col">
 <a href="${href.replace(/&/g, '&amp;')}" class="card" target="_blank">
 <img src="https://img.parfumo.de/programs/20.png" class="prog_img" alt="${kind === 8 ? `${shop} (US)` : shop}">
 <div class="prod_img"><img src="https://media.parfumo.com/products/b0/b0_34530a_200.jpg" loading="lazy"></div>
 <div class="price pblue bold">
 <span class="price-split"><span class="price-int">${Math.floor(price / 100)}</span><span class="price-sup">${String(price % 100).padStart(2, '0')}<span class="price-cur">${sign}</span></span></span>${label ? ` <span class="label_a small ml-0-5">${label}</span>` : ''}
 </div>
 <div class="shipping mt-0-5 mb-0-5"><span class="nowrap">${ounces(ml)} ${sign} / oz,</span> <span class="nowrap">0.00 ${sign} Shipping</span></div>
 </a>
 </div>`;
}
const pages = [];
for (let i = 0; i < PAGES; i++) {
  const cards = [];
  for (let n = 0; n < CARDS; n++) cards.push(card());
  const others = [];
  for (let n = 0; n < 60; n++) others.push(`<a href="https://www.parfumo.com/Perfumes/${slug(r.pick(HOUSES))}/${slug(r.pick(NAMES))}/prices?ref=b3RoZXI=" class="sim_item">${r.pick(NAMES)}</a>`);
  pages.push(`<html><head><title>Sauvage by Dior (Eau de Toilette) Preise</title></head><body>
 <div class="prices-header-actions flex items-center ml-1"></div>
 <h3 class="text-xl mt-2 mb-0-5">Offers<span class="label_a dark ml-0-5">Sponsored</span></h3>
 <div class="prices-grid mt-0-5 mb-4">${cards.join('\n')}</div>
 <div class="ebay_wrapper"><div class="prices-grid products-grid-ebay mt-0-5 hide"></div></div>
 <div class="sim_grid">${others.join('\n')}</div>
 </body></html>`);
}

/** A perfume, and `count` offers filed under it: some of another edition, some testers, some without a page */
const sold = () => { const house = r.pick(HOUSES); const name = r.pick(NAMES); return { house, name, version: r.pick(VERSIONS) }; };
function offersOf(perfume, count) {
  const offers = [];
  for (let i = 0; i < count; i++) {
    const shop = r.pick(SHOPS);
    const at = r.below(SIZES.length);
    const kind = r.below(12);
    const price = cents(at);
    const page = `${slug(perfume.house)}-${slug(perfume.name)}${kind === 0 ? '-intense' : ''}-${slug(perfume.version)}${kind === 1 ? '-tester' : ''}-${SIZES[at]}-ml`;
    offers.push({ shop, ml: SIZES[at], price: price / 100, currency: shop.endsWith('.de') ? 'EUR' : 'USD', link: kind === 2 ? null : `https://www.${shop}/${page}` });
  }
  return offers;
}
const lists = [];
for (let i = 0; i < LISTS; i++) { const perfume = sold(); lists.push({ sold: perfume, offers: offersOf(perfume, OFFERS) }); }
const shelf = [];
for (let i = 0; i < SHELF; i++) { const perfume = sold(); const count = 8 + r.below(33); shelf.push(offersOf(perfume, count)); }

let check = 2166136261;
const add = text => { for (const c of text) check = Math.imul(check ^ c.codePointAt(0), 16777619) >>> 0; };
const addOffers = offers => { for (const o of offers) { add(o.shop); add(String(o.ml)); add(String(Math.round(o.price * 100))); add(o.currency); add(o.link ?? '-'); } };
for (const text of [...texts, ...pages]) add(text);
for (const list of lists) { add(list.sold.house); add(list.sold.name); add(list.sold.version); addOffers(list.offers); }
for (const offers of shelf) addOffers(offers);
if (check !== CHECK) throw new Error(`The inputs are not the ones benches/prices.rs has: their sum is ${check}, not ${CHECK}`);

// --- the store, holding the shelf: perfume 1 to 50, each market's offers read just now ---
const mem = new (require(path.join(ORACLE, 'node_modules', 'better-sqlite3')))(':memory:');
load('database/database.js').default.getDb = () => mem;
catalog.initCatalog();
shelf.forEach((offers, i) => prices.store(i + 1, offers, 'eu'));
const table = { day: '2026-12-01', perEuro: { EUR: 1, USD: 1.16, RON: 5.09, GBP: 0.875 } };
/** A list of offers as the store hands it out */
const stored = lists.map(list => ({ offers: list.offers, at: 1796126400, seenAt: 1796126400, fresh: true, due: false, failures: 0, retryIn: 0 }));
/** The whole shelf, each perfume's price in lei */
const answerShelf = () => {
  let sum = 0;
  for (let id = 1; id <= SHELF; id++) {
    const answered = prices.answer(id, prices.held(id, 'eu'), { currency: 'RON' }, table, 'eu');
    sum += Math.round((answered.estimate?.price ?? 0) * 100) + answered.sizes.length + answered.offers.length;
  }
  return sum;
};

// --- both files time the same work: what the calls answer on these inputs, as one number ---
const ANSWERS = 36559046;
let answers = 0;
for (const text of texts) {
  const found = prices.sizesInText(text);
  for (const ml of [...found.metric, ...found.ounces]) answers += ml * 10;
  answers += (prices.sizeInText(text) ?? 0) * 10;
}
for (const page of pages) {
  for (const market of ['us', 'eu']) {
    for (const o of prices.parseOffers(page, market)) answers += 1 + Math.round(o.price * 100) + o.ml * 10 + (o.link ?? '').length + o.shop.length + (o.currency === 'EUR' ? 1 : 0);
  }
}
const cent = price => Math.round((price ?? 0) * 100);
lists.forEach((list, i) => {
  answers += prices.ownOffers(list.offers, list.sold).length;
  const sizes = prices.bySize(list.offers);
  for (const size of sizes) answers += cent(size.price) + cent(size.low) + cent(size.high) + size.shops;
  answers += cent(prices.estimate(sizes, 75)?.price) + cent(prices.estimate(sizes, 45)?.price) + (prices.usualSize(sizes) ?? 0);
  const answered = prices.answer(i, stored[i], { ml: 45, currency: 'RON' }, table, 'eu');
  answers += cent(answered.estimate?.price) + answered.sizes.length + answered.offers.length;
});
answers += answerShelf();
if (answers !== ANSWERS) throw new Error(`The answers are not the ones benches/prices.rs has: their sum is ${answers}, not ${ANSWERS}`);

// --- timing ---
let sink = 0;
/** Time `call(i)` for about `seconds`, after a warm-up of a fifth of that: ns per call. */
function time(name, call, seconds = 2) {
  const run = until => {
    let calls = 0;
    const start = process.hrtime.bigint();
    let now = start;
    while (now < until(start)) {
      for (let k = 0; k < 16; k++) sink += call(calls++);
      now = process.hrtime.bigint();
    }
    return Number(now - start) / calls;
  };
  run(start => start + BigInt(Math.round(seconds * 2e8)));
  console.log(`${name}\t${Math.round(run(start => start + BigInt(Math.round(seconds * 1e9))))}`);
}

time('sizes_in_text', i => { const found = prices.sizesInText(texts[i % TEXTS]); return found.metric.size + found.ounces.size; });
time('size_in_text', i => prices.sizeInText(texts[i % TEXTS]) ?? 0);
time('parse_offers_120', i => prices.parseOffers(pages[i % PAGES], 'us').length, 4);
time('own_offers_40', i => { const list = lists[i % LISTS]; return prices.ownOffers(list.offers, list.sold).length; });
time('estimate_40', i => { const sizes = prices.bySize(lists[i % LISTS].offers); return (prices.estimate(sizes, 45)?.price ?? 0) + (prices.usualSize(sizes) ?? 0); });
time('answer_40', i => prices.answer(i, stored[i % LISTS], { ml: 45, currency: 'RON' }, table, 'eu').offers.length);
time('store_40', i => { prices.store(1000 + (i % LISTS), lists[i % LISTS].offers, 'eu'); return 1; }, 4);
time('shelf_50', () => answerShelf(), 4);
if (!Number.isFinite(sink)) throw new Error('The calls answered nothing');
