#!/usr/bin/env node
/**
 * Golden data of the shops of web offers (src/catalog/web_offers.rs): tests/golden/web_offers/*.json.
 * Run: mise exec node@22 -- node tools/golden/web_offers.cjs
 *
 * What the TypeScript answers, from a seed: whether a shop is the house's own, the
 * storefront an address is of, the offers that count in a market, one offer per shop,
 * size and price. And the two tables the Rust carries instead of asking ICU: the
 * two-letter codes that are regions and the two- and three-letter codes that are
 * languages, as `Intl.DisplayNames` of the TypeScript's Node knows them.
 * Nothing here reaches the network.
 */
const corpus = require('./text-corpus.cjs');

const offers = corpus.load('catalog/webOffers.js');
const r = corpus.rng(20261208);
const some = (least, most) => least + r.below(most - least + 1);
const times = (count, make) => Array.from({ length: count }, (_, i) => make(i));
const write = (name, cases) => corpus.write('web_offers', name, cases);
const LETTERS = 'abcdefghijklmnopqrstuvwxyz';

// ---------- the codes ICU knows ----------

const regionNames = new Intl.DisplayNames(['en'], { type: 'region', fallback: 'none' });
const languageNames = new Intl.DisplayNames(['en'], { type: 'language', fallback: 'none' });
const known = (names, code) => { try { return names.of(code) !== undefined; } catch { return false; } };
const regions = [], languages = [];
for (const a of LETTERS) for (const b of LETTERS) {
  if (known(regionNames, (a + b).toUpperCase())) regions.push(a + b);
  if (known(languageNames, a + b)) languages.push(a + b);
}
for (const a of LETTERS) for (const b of LETTERS) for (const c of LETTERS) if (known(languageNames, a + b + c)) languages.push(a + b + c);
write('codes', [{ input: 'regions', output: regions }, { input: 'languages', output: languages }]);

// ---------- the house's own shop ----------

const HOUSES = [...new Set([...corpus.CASES.map(c => c.brand), 'Dior', 'Zara', 'Lush', 'Maison Francis Kurkdjian', 'Chanel', 'Louis Vuitton', 'Hermès', 'L’Occitane en Provence', 'Yves Saint Laurent', '4711', 'Etat Libre d’Orange', 'D&G', 'Dolce & Gabbana', 'İstanbul Kolonya', 'Ｆｕｌｌ Ｗｉｄｔｈ', 'Åhléns', 'Björk & Berries', 'ＫＥＮＺＯ', 'Kenzo', 'Ⅻ', '', ' ', 'ß', 'Straße 12', 'N°5'])];
const SUFFIXES = ['com', 'de', 'fr', 'co.uk', 'com.au', 'example', 'shop', 'it', 'es', 'co.jp', 'blogspot.com', 'kawasaki.jp', 'github.io', 'us', 'eu', 'paris'];
const compact = house => house.normalize('NFKD').replace(/\p{M}/gu, '').toLowerCase().replace(/[^a-z0-9]/g, '');
function shopHost(of) {
  const house = compact(r.chance(1, 2) ? of : r.pick(HOUSES));
  const cut = house.length ? some(0, house.length - 1) : 0;
  const name = r.pick([house, house, house.slice(cut), house.slice(0, cut), `${house}shop`, `my${house}`, `${house}-paris`, house.replace(/[aeiou]/, ''), 'shop', 'parfum-zentrum', house.slice(-6), house.slice(-5), house.slice(-7)]);
  return `${r.pick(['', '', 'www.', 'shop.', 'de.', 'www.eu.'])}${name || 'x'}.${r.pick(SUFFIXES)}`;
}
const houseCases = times(4000, () => {
  const house = r.pick(HOUSES);
  const input = { url: `https://${shopHost(house)}/${r.pick(['', 'sauvage', 'de/de/p/x'])}`, house };
  return { input, output: offers.houseShop(input.url, input.house) };
});
for (const input of [
  { url: 'https://dior.com/sauvage', house: 'Dior' }, { url: 'https://www.dior.fr/sauvage', house: 'Dior' }, { url: 'https://diorshop.example/sauvage', house: 'Dior' },
  { url: 'https://franciskurkdjian.com/x', house: 'Maison Francis Kurkdjian' }, { url: 'https://kurk.com/x', house: 'Maison Francis Kurkdjian' }, { url: 'https://kurkdjian.com/x', house: 'Maison Francis Kurkdjian' },
  { url: 'https://93.184.216.34/x', house: '93' }, { url: 'https://[2001:db8::1]/x', house: '2001' }, { url: 'https://localhost/x', house: 'localhost' }, { url: 'https://co.uk/x', house: 'co' },
  { url: 'https://xn--herms-7ra.com/x', house: 'Hermès' }, { url: 'https://hermès.com/x', house: 'Hermès' }, { url: 'https://hermes.com/x', house: 'Hermès' }, { url: 'https://HERMES.COM/x', house: 'hermes' },
  { url: 'https://4711.com/x', house: '4711' }, { url: 'https://dolcegabbana.com/x', house: 'Dolce & Gabbana' }, { url: 'https://gabbana.com/x', house: 'Dolce & Gabbana' }, { url: 'https://abbana.com/x', house: 'Dolce & Gabbana' },
  { url: 'https://kenzo.com/x', house: 'ＫＥＮＺＯ' }, { url: 'https://istanbulkolonya.com/x', house: 'İstanbul Kolonya' }, { url: 'https://dior.com./x', house: 'Dior' }, { url: 'mailto:dior@dior.com', house: 'Dior' },
]) houseCases.push({ input, output: offers.houseShop(input.url, input.house) });
write('house_shop', houseCases);

// ---------- storefronts ----------

const code = n => times(n, () => r.pick(LETTERS)).join('');
function firstPart() {
  const lead = () => r.pick([r.pick(languages), r.pick(languages), r.pick(regions), code(2), code(3), code(some(1, 5)), String(some(0, 99)), '']);
  const country = () => r.pick([r.pick(regions), r.pick(regions), r.pick(languages), code(2), code(3), '', String(some(10, 99))]);
  const built = r.pick([lead, lead, () => `${lead()}${r.pick('-_')}${country()}`, () => `${lead()}${r.pick('-_')}${country()}`, () => `${lead()}${r.pick('-_')}${country()}${r.pick('-_')}${code(2)}`, () => r.pick(['men', 'pd', 'sauvage-100ml', 'p', 'products', 'en-gb', 'fr_fr', 'fra-fr', 'deu-de', 'zh-hans-cn', 'int', 'eu', 'uk', 'en_uk', 'us', 'collections', '%64%65', 'd%65', 'dé', 'de.html', 'de;x', 'de,en', '.', '..', 'de%2Dde'])])();
  return r.chance(1, 6) ? built.toUpperCase() : r.chance(1, 12) ? built[0]?.toUpperCase() + built.slice(1) : built;
}
const storefrontCases = times(3000, () => {
  const host = `${r.pick(['', 'www.', 'us.', 'th.', 'www.www.', 'wwww.'])}${r.pick(['lush.com', 'zara.com', 'dior.com', 'louisvuitton.com', 'shop.example', 'chanel.com', 'www.example', 'notino.co.uk'])}`;
  const rest = r.pick(['', '/', '/p/chelsea-morning-perfume', '/en/elegantly-tokyo', '?x=1', '#top', '/de/de', '//x']);
  const input = r.chance(1, 25) ? `https://${host}${r.pick(['', '/', '?q=de', '#de', '//de/x', '/./de/x', '/x/../de/y'])}` : `https://${host}/${firstPart()}${rest}`;
  return { input, output: offers.storefront(input) };
});
for (const input of [
  'https://www.lush.com/de/de/p/chelsea-morning-perfume', 'https://www.zara.com/es/en/elegantly-tokyo-edp-30ml-p20110782.html', 'https://www.dior.com/fr_fr/beauty/products/sauvage',
  'https://us.louisvuitton.com/fra-fr/produits/imagination', 'https://www.chanel.com/fr/parfums/p/107450/bleu-de-chanel/', 'https://shop.example/men/sauvage', 'https://shop.example/pd/12345',
  'https://shop.example/sauvage-100ml', 'https://th.lush.com/en/product/chelsea-morning-perfume', 'https://WWW.Shop.Example/DE/x', 'https://shop.example:8443/de/x', 'http://www.shop.example/fr',
  'https://user:word@www.shop.example/it/x', 'https://93.184.216.34/de/x', 'https://[2001:db8::1]/de/x', 'mailto:de@shop.example', 'data:text/plain,de', 'https://www.shop.example/de\\de/x', 'https://shop.example/de\t/x',
]) storefrontCases.push({ input, output: offers.storefront(input) });
write('storefront', storefrontCases);

// ---------- the offers that count in a market ----------

const CURRENCIES = ['EUR', 'USD', 'GBP', 'RON', 'CHF', 'SEK', 'XYZ', 'eur', ''];
const table = () => r.pick([null, null, { day: '2026-12-01', perEuro: { EUR: 1, USD: 1.25, GBP: 0.8 } }, { day: '2026-12-01', perEuro: { EUR: 1, USD: 1.25, GBP: 0.8, RON: 5, CHF: 0.95, SEK: 11.2 } }, { day: '2026-12-01', perEuro: { EUR: 1, USD: 0, GBP: 0.8 } }, { day: '2026-12-01', perEuro: { USD: 1.25, RON: 5 } }]);
write('market_offers', times(1500, () => {
  const pool = r.pick([CURRENCIES, ['EUR', 'USD'], ['GBP', 'RON', 'XYZ'], ['USD', 'GBP'], ['EUR']]);
  const input = { currencies: times(some(0, 8), () => r.pick(pool)), market: r.pick(['eu', 'us']), table: table() };
  // The places of the offers kept, in the order kept
  const kept = offers.marketOffers(input.currencies.map((currency, at) => ({ currency, at })), input.market, input.table);
  return { input, output: kept.map(o => o.at) };
}));

// ---------- one offer per shop, size and price ----------

function offer() {
  const shop = r.pick(['shop-a.com', 'shop-b.co.uk', 'zara.com/es', 'zara.com/ie', 'lush.com/de', 'Douglas', 'douglas.de']);
  const host = r.pick(['shop-a.com', 'www.shop-a.com', 'shop-b.co.uk', 'www.zara.com', 'zara.com', 'www.lush.com', 'www.www.lush.com', 'douglas.de']);
  const link = r.pick([null, null, undefined, '', `https://${host}/${r.pick(['es', 'ie', 'de/de', 'sauvage'])}/${r.pick(['p', 'x', ''])}`]);
  const made = { shop, ml: r.pick([30, 50, 100, 100, 7.5, 88.7205]), price: r.pick([25, 29.95, 35.95, 90, 90, 100, 1e21, 0.1 + 0.2]), currency: r.pick(['EUR', 'EUR', 'USD', 'GBP']), link };
  if (link === undefined) delete made.link;
  if (r.chance(1, 3)) made.title = r.pick(['Sauvage Eau de Parfum', 'Elegantly Tokyo EDP 100 ml']);
  if (r.chance(1, 3)) made.verified = false;
  return made;
}
write('distinct_offers', times(700, () => {
  const input = times(some(0, 9), offer);
  return { input, output: offers.distinctOffers(input) };
}));
