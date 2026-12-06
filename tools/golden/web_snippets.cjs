#!/usr/bin/env node
/**
 * Golden data of the prices search results quote (src/catalog/web_snippets.rs): tests/golden/web_snippets/*.json.
 * Run: mise exec node@22 -- node tools/golden/web_snippets.cjs
 *
 * What the TypeScript answers, from a seed:
 *  - signs.json, codes.json, regions.json: the tables the Rust carries instead of asking ICU: every
 *    sign of a currency with the currencies it may stand for (`Intl.NumberFormat` of the
 *    TypeScript's Node 22), and the region every two letters at the end of a host stand
 *    for (`Intl.Locale`: "uk" is GB).
 *  - plain.json, unavailable.json, not_the_price.json: a text as it is compared, whether it
 *    says the bottle cannot be had, and whether the words before a figure say it is not
 *    the price.
 *  - amounts.json: a snippet in one line without its prices per measure and its doubled
 *    display prices, and every amount of money in it with where it stands.
 *  - currency_of.json, quotes.json: the currency a sign means at an address, and the sizes
 *    with their prices a snippet quotes.
 *  - gtin.json, product_ids.json, retailers.json: which shops' addresses share a product.
 *  - snippet_offers.json: whole searches, from the results and the pages not read to the
 *    offers kept, written as they are stored.
 *
 * Only `snippetOffers` is given out by the compiled module, so it is read here with its
 * inner functions given out too, and with a way to look at `quotes` between its steps
 * (the text is changed in memory only; nothing is written beside the TypeScript).
 * Nothing here reaches the network.
 */
const fs = require('node:fs');
const path = require('node:path');
const Module = require('node:module');
const corpus = require('./text-corpus.cjs');

function opened() {
  const file = path.join(corpus.ORACLE, 'dist', 'catalog', 'webSnippets.js');
  const lines = fs.readFileSync(file, 'utf8').split('\n');
  const change = (start, to) => {
    const at = lines.flatMap((line, i) => (line.startsWith(start) ? [i] : []));
    if (at.length !== 1) throw new Error(`"${start}" stands ${at.length} times in ${file}`);
    lines[at[0]] = to(lines[at[0]]);
  };
  // While its steps are looked at, a snippet is read to the end whatever it says
  change('    if (UNAVAILABLE.test(snippet)', line => `    if (!exports.looking && (${line.slice('    if ('.length, -1)}))`);
  change('    const tokens = [];', line => `${line} if (exports.looking) exports.looking(flat, amounts);`);
  lines.push('exports.inner = { UNAVAILABLE, NOT_THE_PRICE, plain, currencies, codes, signs, currencyOf, gtin, productIds, retailers, quotes };');
  const made = new Module(file, module);
  made.filename = file;
  made.paths = Module._nodeModulePaths(path.dirname(file));
  made._compile(lines.join('\n'), file);
  return made.exports;
}

const web = opened();
const { inner } = web;
const { normalizeText } = corpus.load('catalog/normalize.js');
const r = corpus.rng(20261210);
const some = (least, most) => least + r.below(most - least + 1);
const times = (count, make) => Array.from({ length: count }, (_, i) => make(i));
const write = (name, cases) => corpus.write('web_snippets', name, cases);
const LETTERS = 'abcdefghijklmnopqrstuvwxyz';

// ---------- the tables ICU gave ----------

write('signs', [...inner.currencies].map(([sign, codes]) => ({ input: sign, output: [...codes] })));
if (inner.codes !== Intl.supportedValuesOf('currency').join('|').toLowerCase()) throw new Error('the codes are not the currencies of this Node');
write('codes', [{ input: 'codes', output: inner.codes.split('|') }]);
const regions = [];
for (const a of LETTERS) for (const b of LETTERS) regions.push({ input: a + b, output: new Intl.Locale(`und-${(a + b).toUpperCase()}`).region });
write('regions', regions);

// ---------- the pieces snippets are made of ----------

const SIGNS = [...inner.currencies.keys()];
const CODES = inner.codes.split('|');
const USUAL_SIGNS = ['€', '€', '€', 'EUR', 'EUR', 'eur', '$', '$', 'USD', 'usd', '£', 'GBP', 'kr', 'CHF', 'zł', 'Kč', 'R$', 'US$', 'CA$', 'lei', 'r', 'k', 'p', 'l', 'q', 'f cfa', 'F CFA', 'cg.', 'fcfa', '¥', 'JP¥', 'A$', 'SEK', 'NOK', 'CAD', 'RON', 'rs', 'ar', 'km', 'ft', 'kn', 'XYZ', 'E£', 'GH₵', 'NT$', '₺', '₽'];
const cased = text => r.pick([text, text, text, text.toUpperCase(), text.toLowerCase()]);
const digits = count => times(count, () => r.pick('0123456789')).join('');
const gap = () => r.pick(['', '', ' ', ' ', ' ', '  ', ' ', ' ', '\t']);
const signOf = () => (r.chance(4, 5) ? r.pick(USUAL_SIGNS) : cased(r.pick(SIGNS)));
const codeOf = () => cased(r.chance(3, 4) ? r.pick(['eur', 'usd', 'gbp', 'cad', 'sek', 'chf', 'ron', 'xyz', 'nok', 'dkk']) : r.pick(CODES));
function figure() {
  const whole = r.pick([
    () => String(some(1, 400)), () => String(some(1, 400)), () => String(some(1, 400)), () => digits(some(1, 7)),
    () => `${some(1, 99)}${r.pick(['.', ',', ' ', ' ', ' '])}${digits(3)}`, () => `${some(1, 9)}${r.pick('., ')}${digits(3)}${r.pick('., ')}${digits(some(2, 4))}`, () => '0', () => `${digits(some(1, 5))}${r.pick('., ')}${digits(some(1, 4))}`,
  ])();
  const end = r.pick([() => '', () => '', () => `${r.pick('.,')}${digits(2)}`, () => `${r.pick('.,')}${digits(2)}`, () => `${r.pick('.,')}${digits(some(1, 3))}`, () => `${r.pick('.,')}${r.pick(['', ' '])}${r.pick('-–—')}`, () => r.pick(['.', ',', '.-', ',–', ', —', '.00.', ',5,'])])();
  return `${r.pick(['', '', '', '', '', '', '-', '−', '.', ','])}${whole}${end}`;
}
function amount() {
  return r.pick([
    () => `${signOf()}${gap()}${figure()}`, () => `${figure()}${gap()}${signOf()}`, () => `${figure()}${gap()}${signOf()}`,
    () => `${codeOf()}${gap()}${signOf()}${gap()}${figure()}`, () => `${signOf()}${gap()}${figure()}${gap()}${codeOf()}`, () => `${figure()}${gap()}${signOf()}${gap()}${codeOf()}`,
    () => `${some(20, 300)} EUR`, () => `${some(20, 300)},${digits(2)} €`, () => `€${some(20, 300)}`, () => figure(),
  ])();
}
const UNITS = ['ml', 'ml', 'ml', 'ML', 'mL', 'mls', 'cl', 'oz', 'fl oz', 'fl. oz', 'FL.OZ', 'fl.oz.', 'US fl oz', 'u.s. fl. oz', 'floz'];
const size = () => r.pick([
  () => `${r.pick([100, 100, 100, 50, 50, 30, 75, 200, 125, 14, 15, 10, 7.5, 5, 74, 0, 2500, 1000])}${gap()}${r.pick(UNITS)}`,
  () => `${r.pick(['3.4', '1.7', '1,7', '3.3', '6.8', '1.01', '.5', '0.068', '2', '17', '1.6', '1.3', '0.5'])}${gap()}${r.pick(['oz', 'fl oz', 'FL.OZ', 'fl. oz', 'US fl oz'])}`,
  () => `${r.pick([10, 5, 7.5, '1,5', 20])}${gap()}cl`, () => `${figure()}${gap()}${r.pick(UNITS)}`, () => `${some(1, 200)}ml`,
])();
const MEASURES = ['ml', 'cl', 'l', 'liter', 'litre', 'litro', 'oz', 'fl oz', 'fl. oz', 'fl.oz', 'floz', 'kg', 'g', 'ML', 'L', 'Liter', 'lt', 'gr', 'mg', 'lb', 'litros', 'gà'];
const PER = ['/', '/', '/', 'pro', 'per', 'je', 'par', 'al', 'por', 'PRO', 'Per', 'für', '//', 'à'];
const perMeasure = () => `${r.pick([amount, amount, () => String(some(1, 99)), () => `${some(1, 99)},${digits(2)}`])()}${gap()}${r.pick(PER)}${gap()}${r.pick(['', '', '100', '1', '1.000', '100,0', '.5', '1.', ',', '10 0'])}${gap()}${r.pick(MEASURES)}${r.pick(['', '', '', ')', '.', 's', 'é', '1'])}`;
function doubled() {
  const shown = r.pick([() => `${signOf()}${gap()}${some(1, 99999)}${r.pick('.,')}${digits(2)}`, () => `${some(1, 99999)}${r.pick('.,')}${digits(2)}${gap()}${signOf()}`, () => `€${some(10, 99)}.00`, () => `${some(10, 99)},00 €`])();
  const again = r.pick([shown, shown, shown, shown, shown.replace(/\d/, d => String((Number(d) + 1) % 10)), shown.slice(0, -1), cased(shown)]);
  return `${r.pick(['', '', 'Select size', '1', 'aus'])}${shown}${again}${r.pick(['30ml', '30ml', '30 ml', '100 ML', '3.4 oz', '1,7 fl oz', '30', '30mlx', '30 g', '', ' 30ml', '5.5cl', '5.cl'])}`;
}
const NOT_THE_PRICE = ['UVP', 'RRP', 'recommended retail price', 'recommended price', 'list price', 'original price', 'prix de vente conseillé', 'prix conseillé', 'statt', 'anstatt', 'instead of', 'was', 'war', 'vorher', 'ancien prix', 'au lieu de', 'gratisversand', 'Versand', 'versandkosten', 'free shipping', 'shipping', 'delivery', 'livraison offerte', 'livraison', 'spedizione', 'envío', 'envio', 'porto', 'ab', 'from', 'starting at', 'over', 'über', 'dès', 'à partir de', 'a partir de', 'desde', 'a partire da', 'vanaf', 'od'];
const NOT_QUITE = ['versandkostenfrei ab', 'kostenlos ab', 'gratisversand ab', 'free shipping over', 'swas', 'laboratory od', 'trab', 'éab', 'àfrom', 'ÿwar', 'recommended  price', 'recommended wholesale price', 'UVP.', 'statt:', 'jetzt', 'now', 'nur', 'only', 'price', 'ab jetzt', 'from us', 'wars', 'abc'];
const AFTER_WORDS = ['', '', ' ', ' ', ' ', ': ', ' : ', ' - ', ' … ', '  ', ' (', ' :: ', ' :  ', ' é ', ' 😀', '_', ' x ', '\n', ' **', ' ~ ', '.', ' = ', 'é', '-'];
const GONE = ['out of stock', 'sold out', 'currently unavailable', 'not available', 'no longer available', 'discontinued', 'nicht lieferbar', 'nicht mehr lieferbar', 'nicht verfügbar', 'nicht mehr verfügbar', 'nicht vorrätig', 'nicht mehr vorrätig', 'nicht auf lager', 'nicht mehr auf lager', 'ausverkauft', 'derzeit nicht', 'vergriffen', 'épuisé', 'rupture de stock', 'indisponible', 'victime de son succès', 'esaurito', 'non disponibile', 'agotado', 'no disponible', 'uitverkocht', 'niet op voorraad', 'niet leverbaar'];
const NOT_GONE = ['in stock', 'available', 'auf Lager', 'lieferbar', 'nicht  lieferbar', 'nicht mehr', 'sold', 'out of', 'disponible', 'ausverkauf', 'épuise', 'epuisé', 'nicht mehr mehr lieferbar', 'not  available', 'ſold out', 'ſold out'.toUpperCase(), 'diKontinued', 'dıscontinued', 'DİSCONTINUED', 'indısponible', 'nicht verfügbar', 'épuisé'];
const BESIDE = ['', '', '', ' ', ' ', '.', ',', '!', '(', ')', '-', 'a', 'z', 'A', 'Z', 'é', 'É', 'à', 'ÿ', 'Ÿ', '÷', '×', 'ß', 'ẞ', 'þ', 'Þ', 'ø', 'Ø', 'ı', 'İ', 'ſ', 'K', 'Å', 'ā', 'я', '1', '_', '😀', '\n', ' '];
const OTHER_PRODUCTS = ['Tester', 'tester ohne Deckel', 'refill', 'Refill', 'Sample', 'samples', 'Decant', 'decants', 'gift set', 'Set', 'deodorant', 'Duschgel', 'body lotion', 'Probe', 'Abfüllung', 'sampler', 'décant', 'Nachfüllung', 'coffret', 'miniature', 'travel spray', 'hair mist', 'Elixir', 'intense'];
const FILLER = ['Eau de Parfum', 'Sauvage', 'jetzt', 'now', 'nur', 'Flakon', 'Spray', 'für Herren', 'Größe', 'Taille', 'voir', 'résultats', 'reviews', '(45 reviews)', 'Disponible', 'in stock', 'auf Lager', 'kostenlos', 'bogusUSD', 'par', 'al', 'per', 'pro', 'je', 'por', 'kr', 'r', 'k', 'l', 'p', 'q', 'ar', 'rs', 'Rule #6', 'N°5', 'Ref. 105230', '2024', '1.', '5 Sterne', '4,8', '(12)', 'à', 'été', 'über', 'ÜBER', 'Česká', '😀', '香水', 'Zerstäuber', 'Personnalisable et rechargeable', 'More details', 'the very essence of femininity', 'İstanbul', 'ΟΔΟΣ', 'STRASSE', 'ǅ'];
const MARKS = ['#', '##', '###', '# ', '## ', '### ', ' # ', ' ## ', '**', '*', '`', '|', ' | ', '~~', '~', '~~~', '§', ' § ', '\n', '\n\n', '\t', ' ', ' ', ' ', '﻿', ' ', ' - ', ' · ', ', ', ': ', ' ... ', ' … ', '(', ')', '/', '.'];
const between = () => r.pick([' ', ' ', ' ', ' ', ' ', ' · ', ' - ', ', ', '', '\n', ' ... ', ': ', '  ', ' | ', ' ## ', ' # ', ' ', ' ~~', '~~ ']);
const struck = () => `~~${r.pick([amount(), `${amount()} ${size()}`, 'UVP', '', '~', ' '])}~~`;
const gone = () => `${r.pick(BESIDE)}${cased(r.chance(3, 4) ? r.pick(GONE) : r.pick(NOT_GONE))}${r.pick(BESIDE)}`;
const marked = () => `${cased(r.chance(3, 4) ? r.pick(NOT_THE_PRICE) : r.pick(NOT_QUITE))}${r.pick(AFTER_WORDS)}${amount()}`;
const ODD = '0123456789.,  --–—−€$£krusdeml cozfgpaj/#~*§àé😀 |`';
const odd = () => times(some(3, 40), () => r.pick([...ODD])).join('');
const piece = () => r.pick([amount, amount, amount, size, size, size, perMeasure, doubled, marked, marked, struck, () => r.pick(FILLER), () => r.pick(FILLER), () => r.pick(FILLER), () => r.pick(MARKS), () => r.pick(MARKS), gone, () => r.pick(OTHER_PRODUCTS), odd])();

/** The snippets of the Jest tests (tests/catalog/webSnippets.test.ts) */
const JEST = [
  '100 ml 90 EUR', '100 ml 100 EUR', '50 ml 90 EUR', '100 ml 115 EUR', '100 ml 115.01 EUR', '100 ml 135 EUR', '100 ml 200 EUR', '100 ml 98 EUR',
  '100 ml. Eau de Parfum.', '100 ml (45 reviews)', '100 ml $90 USD', '100 ml -90 EUR', '100 ml −90 EUR', '100 ml 0 EUR', '100 ml 100000 EUR', '100 ml UVP 90 EUR', '100 ml shipping 90 EUR',
  '100 ml ~~90 EUR~~', '14 ml 90 EUR', '100 ml 90 EUR ausverkauft', '100 ml 90 EUR out of stock', 'Tester ohne Deckel 100 ml 90 EUR', '100 ml 90 EUR refill', 'Sample 100 ml 90 EUR', 'Decant 100 ml 90 EUR',
  '100 ml 90 EUR / 100 ml', '90 EUR per 100 ml', '100 ml (90 EUR / l)', '100 ml €90 €100',
  ...['90,00 €', 'EUR 90.00', '90 €', 'EUR 90.-', '90,– €', '90,5 EUR', '1.090,50 €', '€1,090.50', '1 090,50 EUR', '1 090,50 €', '1100 EUR', 'USD $90', '$90 USD', '90 $ USD', 'US$90', '$90', '95 USD', '$95 CAD', '900 kr', '950 SEK', '950 kr', '80 GBP', '132 USD', '138.01 USD', '120 USD', 'USD $90 CAD', 'bogusUSD $90', 'bogusUSD $95', '89.99 EUR', '103.49 EUR'].map(price => `100 ml ${price}`),
  '100 ml UVP 129,00 € jetzt 89,00 € Versand 5 EUR', '50 ml 65,00 € · 100 ml 95,00 €', '50 ml 66,90 € · 100 ml 98,00 €', '100 ml 129,00 €', '100 ml Flakon 125,95 €', '€90 3.4 fl oz', '100 ml 95 EUR',
  ...['recommended retail price', 'list price', 'original price', 'prix de vente conseillé', 'gratisversand ab', 'free shipping over', 'versandkostenfrei ab', 'versand innerhalb deutschlands ab', 'kostenlos ab', 'eau de parfum desde', 'à partir de', 'starting at'].map(marker => `100 ml ${marker} 129 EUR now 90 EUR`),
  '100 ml 29.95 EUR', '100 ml 35.95 EUR', 'Suche dir eine Größe aus28,00 €28,00 €30ml', 'Select size€25.00€25.0030ml', '100 ml 120 EUR', '30 ml £25', '30 ml 25 GBP', '30 ml 25 XYZ',
  '€25.00€25.0030ml', '28,00 €28,00 €30ml', '£25.00£25.0030ml', '€25.00€28.0030ml', '€25.00€25.0',
  '100 ml - versand: 4,99 € · kostenlos ab 49 €', 'Parfümerie Becker - versandkostenfrei ab 39,00 € ... 100 ml Spray verfügbar', '100 ml ... kostenloser Versand innerhalb Deutschlands ab 80 €', '100 ml ... completa tu rutina: eau de parfum desde 83,00 €',
  'voir 19 résultats ... 100 ml 90 EUR',
  '**LP0461** Personnalisable et rechargeable # Parfum Pacific Chill 440,00 € ## Taille - 100ml - 200ml - 100ml - 200ml ... Disponible exclusivement sur louisvuitton.com',
  '**LP0461** Personalisier- und nachfüllbar # Pacific Chill Duft 440,00 € ## Größe - 100ML Zerstäuber - 3.4 FL.OZ - 200ML Zerstäuber - 6.8 FL.OZ ... Exklusiv erhältlich auf louisvuitton.de',
  'contenancetaille150ml - 50ml 121,00 € ... - 150ml 215,00 €', '# N°5 EAU PREMIÈRE SPRAY More details Ref. 105230 91 € ... 35 ml - 35 ml 91 € - 50 ml 131 € ... N°5, the very essence of femininity.',
  '**LP0461** Personnalisable et rechargeable # Parfum Pacific Chill 440,00 € ## Taille - 100ml ... Disponible exclusivement sur louisvuitton.com', '**LP0461** Personalisier- und nachfüllbar # Pacific Chill Duft 440,00 € ## Größe - 100ML Zerstäuber - 3.4 FL.OZ ...',
  '# ELEGANTLY TOKYO ## EAU DE PARFUM 53.17 EUR/100ml ## Description ... 15.95 EUR 1. / ELEGANTLY TOKYO EDP 30ML (1.01 FL.OZ).', '## Sauvage 100 ml\n90 EUR', '## Sauvage 100 ml\n95 EUR', '90 EUR Rule #6 Daring 100 ml', '95 EUR Rule #6 Daring 100 ml',
];

function snippet() {
  return r.pick([
    // One size and one price, either first
    () => `${r.chance(1, 4) ? `${r.pick(FILLER)} ` : ''}${r.chance(1, 2) ? `${size()}${between()}${amount()}` : `${amount()}${between()}${size()}`}${r.chance(1, 4) ? ` ${r.pick(FILLER)}` : ''}`,
    () => `100 ml ${r.chance(1, 3) ? marked() : amount()}${r.chance(1, 4) ? ` ${r.pick(['jetzt', 'now', 'nur'])} ${amount()}` : ''}`,
    // Sizes each with its price
    () => times(some(2, 3), () => (r.chance(1, 8) ? size() : r.chance(1, 8) ? amount() : `${size()}${gap()}${amount()}`)).join(between()),
    () => times(some(2, 3), () => `${amount()}${gap()}${size()}`).join(between()),
    // A price before a list of sizes, as a page with a selector shows them
    () => `${r.pick(FILLER)} ${amount()}${r.pick([' ## Taille', ' ## Größe', ' Größe', ' #Size', ' § ', '', ' #', ' ##'])}${times(some(1, 4), () => ` - ${size()}`).join('')}${r.chance(1, 3) ? ` ${amount()}` : ''}`,
    () => times(some(2, 9), piece).join(between()), () => times(some(2, 9), piece).join(between()), () => times(some(2, 9), piece).join(between()),
    odd, () => `${odd()} ${size()} ${amount()}`, () => r.pick(JEST),
    () => `${r.pick(JEST)}${between()}${piece()}`, () => `${piece()}${between()}${r.pick(JEST)}`,
  ])();
}

// ---------- a text as it is compared ----------

const plainCases = [...JEST, '', ' ', '#', '# ', ' #', '#x', '## a ### b #c #', '~~~~', '~~~~~', '~~a~~~', '~~~a~~', '~~a~b~~', '~~a~~b~~c~~', '~~ ~~', '*`|#', 'ΟΔΟΣ ΟΔΟΣ. ΟΔΟΣ', 'İSTANBUL', 'ǅ ǈ', 'STRASSE ẞ', '﻿A B C　D᠎E​F']
  .concat(times(1500, () => (r.chance(1, 3) ? snippet() : times(some(1, 8), () => r.pick([() => r.pick(MARKS), () => r.pick(MARKS), () => r.pick(FILLER), () => cased(r.pick(FILLER)), struck, odd])()).join(r.pick(['', '', ' '])))));
write('plain', plainCases.map(input => ({ input, output: inner.plain(input) })));

// ---------- what a snippet says beside its prices ----------

write('unavailable', times(1500, () => {
  const input = r.chance(1, 6) ? snippet() : `${r.chance(1, 2) ? `${r.pick(FILLER)} ` : ''}${gone()}${r.chance(1, 2) ? ` ${r.pick(FILLER)}` : ''}${r.chance(1, 8) ? gone() : ''}`;
  return { input, output: inner.UNAVAILABLE.test(input) };
}));
write('not_the_price', times(2500, () => {
  const before = r.pick([() => '', () => `${r.pick(FILLER)} `, () => `${r.pick(FILLER)}`, () => r.pick(BESIDE), () => `${odd()}${r.pick(BESIDE)}`, () => `${'x'.repeat(some(40, 70))} `])();
  const input = inner.plain(`${before}${r.chance(3, 4) ? r.pick(NOT_THE_PRICE) : r.pick(NOT_QUITE)}`) + r.pick([...AFTER_WORDS, ...AFTER_WORDS, '   ', ' . .', '....', ' é:', ':é ', '😀', ' 😀', '😀 ', '😀😀', ' a', '1', ' 1 ', '__', ' _ ']);
  return { input, output: inner.NOT_THE_PRICE.test(input) };
}));

// ---------- a snippet in one line, and the amounts in it ----------

const MARKERS = ['before', 'after', 'codeBefore', 'codeAfter', 'suffixCode'];
function looked(text) {
  let seen;
  web.looking = (flat, amounts) => {
    seen = { flat, amounts: [...flat.matchAll(amounts)].map(found => ({ start: found.index, end: found.index + found[0].length, figure: found.groups.prefix ?? found.groups.suffix, markers: MARKERS.flatMap(key => (found.groups[key] ? [found.groups[key]] : [])) })) };
  };
  try { inner.quotes(text, 'https://shop.example/x', 'EUR', null); } finally { web.looking = undefined; }
  return seen;
}
const everySign = SIGNS.flatMap(sign => [`100 ml ${sign}90`, `100 ml 90 ${sign}`, `100 ml x${sign} 90,00${sign}x ${sign}é 5 é${sign}9`, `${sign}1.000,5${sign}25.00${sign}25.0030ml ${sign} 3 / l`]);
const everyCode = CODES.flatMap(code => [`${code} $90 100ml`, `€ 90 ${code} 50 ml`, `90 kr ${code}x 90 kr${code} é${code} €5`]);
write('amounts', [...JEST, ...everySign, ...everyCode, ...times(4500, snippet)].map(input => ({ input, output: looked(input) })));

// ---------- the currency a sign means ----------

const HOSTS = ['shop.example', 'one.com', 'two.com', 'one.ca', 'one.se', 'one.us', 'shop.co.uk', 'shop.uk', 'shop.gb', 'one.com.au', 'one.nz', 'one.hk', 'one.mx', 'one.jp', 'one.cn', 'one.dk', 'one.no', 'one.is', 'one.in', 'one.pk', 'one.lk', 'one.np', 'one.mu', 'one.su', 'one.yu', 'one.zr', 'one.an', 'one.eu', 'one.de', 'one.fr', 'one.be', 'one.ch', 'one.sg', 'one.tw', 'one.kr', 'one.kp', 'one.sy', 'one.gi', 'one.fk', 'one.sh', 'one.ss', 'one.eg', 'one.lb', 'one.br', 'one.ar', 'one.cl', 'one.co', 'one.za', 'one.xn--p1ai', 'one.shop', 'one.io', 'one.tv', 'one.cs', 'one.dd', 'one.bu', 'one.tp'];
const address = () => `https://${r.chance(1, 4) ? 'www.' : ''}${r.pick(HOSTS)}/${r.pick(['', 'sauvage', 'de/de/p/x', 'ca/en'])}`;
const AMBIGUOUS = ['$', '$', '$', '£', '£', 'kr', 'kr', '¥', 'rs', '₩', '€', 'usd', 'r', 'l'];
write('currency_of', times(2000, () => {
  const first = r.chance(3, 4) ? r.pick(AMBIGUOUS) : r.pick(SIGNS);
  const others = times(r.pick([0, 0, 0, 1, 1, 2]), () => (r.chance(1, 2) ? r.pick([...inner.currencies.get(first)]).toLowerCase() : r.chance(1, 2) ? r.pick(CODES) : r.pick(['xyz', 'bogus', '', '€', '$'])));
  const input = { markers: [first, ...others], url: r.chance(1, 30) ? r.pick(['https://93.184.216.34/x', 'https://[2001:db8::1]/x', 'https://shop.example./x', 'https://localhost/x', 'https://SHOP.CA/x', 'https://shop.c1/x']) : address() };
  return { input, output: inner.currencyOf(input.markers, input.url) };
}));

// ---------- the sizes and prices a snippet quotes ----------

const TABLES = [null, null, { day: '2026-12-01', perEuro: { EUR: 1, GBP: 0.8, USD: 1.2, CAD: 1.5, SEK: 10, NOK: 12 } }, { day: '2026-12-01', perEuro: { EUR: 1, GBP: 0.8, USD: 1.2, CAD: 1.5, SEK: 10, NOK: 12, CHF: 0.95, RON: 5, PLN: 4.3, CZK: 25, DKK: 7.46, JPY: 160, ZAR: 20 } }, { day: '2026-12-01', perEuro: { EUR: 1, USD: 0 } }];
const quoteCases = [];
const quote = (snippetText, url = 'https://shop.example/sauvage', currency = 'EUR', table = null) => {
  const input = { snippet: snippetText, url, currency, table };
  quoteCases.push({ input, output: inner.quotes(snippetText, url, currency, table) });
};
for (const text of JEST) { quote(text); quote(text, 'https://one.us/sauvage', 'USD', TABLES[2]); quote(text, 'https://dior.co.uk/sauvage', 'EUR', TABLES[2]); }
for (let i = 0; i < 6000; i++) quote(snippet(), address(), r.pick(['EUR', 'EUR', 'USD']), r.pick(TABLES));
write('quotes', quoteCases);

// ---------- the shops that are one retailer ----------

const GTINS = ['96385074', '036000291452', '3348901419628', '03348901419628', '3348901419629', '12345670', '12345678', '000000000000', '0000000000000', '1234567890128', '00012345678905', '123456789012', '9999999999994'];
write('gtin', [...GTINS, '', '0', '1234567', '123456789', '12345678901', '123456789012345', '１２３４５６７０', '1234567a', ' 12345670', '12345670\n', ...times(600, () => { const word = digits(r.pick([8, 8, 12, 13, 14, 7, 9, 11, 15])); return r.chance(1, 2) ? word : `${word.slice(0, -1)}${(10 - [...word.slice(0, -1)].reverse().reduce((sum, d, i) => sum + Number(d) * (i % 2 ? 1 : 3), 0) % 10) % 10}`; })]
  .map(input => ({ input, output: inner.gtin(input) })));
const IDS = ['z903408', 'p20110782', 'nvprod7220018v', 'LP0461', '105230', '12345', '1234', 'abcde', 'a1b2c', '100ml', '0100ml', '10000ml', '12345oz', '1234cl', 'sauvage', 'sauvage100', 'édition2024', 'ÉDITION2024', '%C3%A92024x', 'sku-123456', 'SKU_98765', 'p1', '2024', '20241', ...GTINS];
const pagePath = () => `/${times(some(0, 4), () => r.pick([() => r.pick(IDS), () => r.pick(IDS), () => r.pick(['sauvage', 'de', 'p', 'products', 'eau-de-parfum', 'dior']), () => `${r.pick(['sauvage', 'dior-sauvage-edp'])}${r.pick('-_.~+')}${r.pick(IDS)}`, () => `${r.pick(IDS)}.html`, () => digits(some(4, 14)), () => `x^${r.pick(IDS)}`, () => `%5E${r.pick(IDS)}`, () => `a%2f${r.pick(IDS)}`])()).join('/')}${r.pick(['', '', '/', `?id=${r.pick(IDS)}`, `#${r.pick(IDS)}`, '?x=12345abc'])}`;
const pageUrl = () => `https://${r.pick(['shop-a.com', 'shop-b.co.uk', 'parfum-zentrum.de', 'parfumsetmoi.fr', 'third.com', 'WWW.Shop12345.COM', 'abc12.example'])}${pagePath()}`;
write('product_ids', times(900, pageUrl).concat(['https://shop-a.com', 'https://shop-a.com/', 'https://shop-a.com/SAUVAGE_Z903408/', 'https://shop-a.com/sauvage-3348901419628', 'https://shop-a.com/sauvage-3348901419629', 'https://shop-a.com/a/../b12345/./c', 'https://shop-a.com/%7Eabc12', 'https://shop-a.com/~abc12', 'https://shop-a.com/été2024', 'https://shop-a.com/a b12345', 'https://shop-a.com/x\\y12345', 'mailto:ab12345@shop.example', 'data:text/plain,ab12345'])
  .map(input => ({ input, output: inner.productIds(input) })));
write('retailers', times(500, () => {
  const shops = r.pick([['shop-a', 'shop-b', 'third', 'parfum-zentrum', 'parfumsetmoi'], ['a', 'b', 'c', 'd', 'e', 'f', 'g'], ['a', 'b', ''], ['a']]);
  const ids = times(some(1, 6), () => r.pick(IDS));
  const input = times(some(0, 10), () => ({ shop: r.pick(shops), url: `https://x.example/${times(some(0, 2), () => r.pick(ids)).join('/')}` }));
  return { input, output: [...inner.retailers(input)] };
}));

// ---------- whole searches ----------

const names = rule => said => { const t = ` ${normalizeText(said)} `; return rule.all.every(w => t.includes(` ${w} `)) && !rule.none.some(w => t.includes(` ${w} `)); };
const knows = houses => brand => houses.includes(normalizeText(brand));
const PERFUMES = [
  { sold: { house: 'Dior', name: 'Sauvage', version: 'Eau de Parfum' }, rule: { all: ['dior', 'sauvage'], none: ['elixir', 'other'] }, own: ['dior.com', 'www.dior.fr', 'dior.co.uk', 'www.dior.com/fr_fr', 'www.dior.com/de_de'], titles: ['Sauvage Eau de Parfum', 'Sauvage Eau de Parfum', 'Dior Sauvage Eau de Parfum 100 ml', 'DIOR SAUVAGE EDP', 'Dior Other Eau de Parfum', 'Sauvage Elixir', 'Sauvage Eau de Toilette', 'Sauvage Eau de Parfum refill', 'Chanel Bleu de Chanel'] },
  { sold: { house: 'Zara', name: 'Elegantly Tokyo' }, rule: { all: ['elegantly', 'tokyo'], none: [] }, own: ['www.zara.com/es/en', 'www.zara.com/ie/en', 'www.zara.com/de/de', 'zara.com'], titles: ['Elegantly Tokyo EDP 100 ml', 'Elegantly Tokyo EDP 100 ml', 'ELEGANTLY TOKYO EDP 30ML (1.01 FL.OZ).', 'Zara Elegantly Tokyo', 'Zara Red Vanilla'] },
  { sold: { house: 'Lush', name: 'Chelsea Morning' }, rule: { all: ['chelsea', 'morning'], none: [] }, own: ['www.lush.com/de/de', 'www.lush.com/ie/en', 'th.lush.com/en'], titles: ['Chelsea Morning | Perfume | LUSH', 'Chelsea Morning | Perfume | LUSH', 'Chelsea Morning Body Spray', 'Lush Chelsea Morning'] },
  { sold: { house: 'Maison Francis Kurkdjian', name: 'APOM Homme' }, rule: { all: ['apom'], none: [] }, own: ['franciskurkdjian.com', 'www.franciskurkdjian.com/fr-fr', 'kurk.com'], titles: ['APOM Homme', 'APOM Homme', 'Maison Francis Kurkdjian APOM Homme Eau de Parfum', 'APOM Femme'] },
  { sold: { house: 'Chanel', name: 'N°5 Eau Première' }, rule: { all: ['eau', 'premiere'], none: [] }, own: ['www.chanel.com/lt', 'www.chanel.com/fr', 'www.chanel.com/us'], titles: ['N°5 EAU PREMIÈRE SPRAY - 35 ml - Fragrance - Chanel', 'N°5 EAU PREMIÈRE SPRAY - 35 ml - Fragrance - Chanel', 'Chanel N°5 Eau Première', 'N°5 L’EAU'] },
  { sold: { house: 'Louis Vuitton', name: 'Pacific Chill' }, rule: { all: ['pacific', 'chill'], none: [] }, own: ['fr.louisvuitton.com/fra-fr', 'de.louisvuitton.com/deu-de', 'us.louisvuitton.com/eng-us'], titles: ['Parfum Pacific Chill | LOUIS VUITTON', 'Parfum Pacific Chill | LOUIS VUITTON', 'Pacific Chill Duft', `Pacific Chill ${'Parfum '.repeat(40)}`] },
];
const SHOPS = ['shop-a.com', 'shop-b.co.uk', 'www.shop.co.uk', 'de.shop.co.uk', 'notino.de', 'notino.fr', 'notino.at', 'www.notino.co.uk', 'other.com', 'low.com', 'high.com', 'expensive.com', 'one.com', 'two.com', 'one.us', 'one.ca', 'one.se', 'one.co.uk', 'two.us', 'third.com', 'parfum-zentrum.de', 'parfumsetmoi.fr', 'diorshop.example', 'shop.example', 'store.myshopify.com', 'other.myshopify.com', 'shop.github.io', 'www.douglas.de', 'flaconi.de'];
const NOT_READ = ['ebay.de', 'www.idealo.de', 'amazon.co.uk', '93.184.216.34', 'localhost', 'SHOP-A.com', 'shop-a.com:8443', 'user@shop-a.com', 'co.uk', 'shop-a.com.'];
function search() {
  const perfume = r.pick(PERFUMES);
  // Half the searches are of shops that mostly agree, so that offers are kept and told apart
  const calm = r.chance(1, 2);
  const base = r.pick([90, 90, 100, 29.95, 440, 25, 1090.5]);
  const near = () => { const price = base * r.pick(calm ? [1, 1, 1, 1, 1.05, 1.1, 1.15, 1.1501, 0.9, 2] : [1, 1, 1, 1.05, 1.1, 1.15, 1.1501, 1.16, 1.35, 2, 0.9, 0.87, 0.5]); return r.chance(1, 2) ? String(Math.round(price)) : price.toFixed(2); };
  const money = (price, currency) => r.pick({ EUR: [`${price} EUR`, `${price} EUR`, `${price.replace('.', ',')} €`, `€${price}`, `EUR ${price}`], USD: [`$${price}`, `${price} USD`, `USD $${price}`, `US$${price}`], GBP: [`£${price}`, `${price} GBP`], SEK: [`${price} kr`, `${price} SEK`], CAD: [`$${price} CAD`, `CA$${price}`, `$${price}`] }[currency]);
  const quoted = () => {
    const currency = r.pick(calm ? ['EUR', 'EUR', 'EUR', 'EUR', 'EUR', 'EUR', 'EUR', 'EUR', 'EUR', 'GBP'] : ['EUR', 'EUR', 'EUR', 'EUR', 'EUR', 'EUR', 'USD', 'GBP', 'SEK', 'CAD']);
    const sizes = r.pick(calm ? [['100 ml'], ['100 ml'], ['100 ml'], ['100 ml', '50 ml'], ['3.4 fl oz'], ['50 ml']] : [['100 ml'], ['100 ml'], ['100 ml'], ['50 ml'], ['100 ml', '50 ml'], ['3.4 fl oz'], ['30ml'], ['14 ml']]);
    const text = sizes.map(sized => (r.chance(1, 6) ? `${money(near(), currency)} ${sized}` : `${sized} ${money(near(), currency)}`)).join(' · ');
    return r.chance(1, calm ? 30 : 12) ? `${text} ${r.pick(['ausverkauft', 'Tester', 'UVP 200 EUR', '/ 100 ml', '## Größe - 200ml'])}` : r.chance(1, calm ? 40 : 15) ? snippet() : text;
  };
  const tail = () => r.pick(['sauvage', 'sauvage', 'p/x', 'sauvage_z903408/', 'sauvage_z903408/', 'p20110782.html', 'sauvage-3348901419628', 'sauvage-3348901419629', 'x/12345', '', 'sauvage?size=100', 'sauvage#top', 'SAUVAGE', 'a b']);
  const urlOf = () => {
    const host = r.chance(1, 4) ? r.pick(perfume.own) : r.chance(1, calm ? 40 : 14) ? r.pick(NOT_READ) : r.chance(1, 12) ? r.pick(PERFUMES).own[0] : r.pick(SHOPS);
    return `${r.chance(1, 40) ? 'http' : 'https'}://${host}/${tail()}`;
  };
  const results = [];
  for (let i = some(calm ? 2 : 0, 7); i > 0; i--) {
    const url = r.chance(1, 8) && results.length ? `${r.pick(results)[0]}/${some(0, 3)}` : urlOf();
    results.push([url, times(r.pick([1, 1, 1, 1, 2, 3, 0]), () => ({ title: r.chance(calm ? 9 : 2, calm ? 10 : 3) ? perfume.titles[0] : r.pick(perfume.titles), snippet: quoted() }))]);
  }
  const pages = results.flatMap(([url]) => r.pick(calm && r.chance(4, 5) ? [[{ url, status: 'unread' }]] : [[{ url, status: 'unread' }], [{ url, status: 'unread' }], [{ url, status: 'unread' }], [{ url, status: 'unread' }], [{ url, status: 'unread' }], [], [{ url, status: 'refused' }], [{ url, status: 'unread' }, { url, status: 'refused' }], [{ url, status: 'refused' }, { url, status: 'unread' }], [{ url: `${url}x`, status: 'unread' }]]));
  const ask = { sold: perfume.sold, market: r.pick(['eu', 'eu', 'eu', 'us']), names: perfume.rule, knows: r.pick([[], [], ['chanel'], ['dior', 'chanel']]), table: r.pick([undefined, undefined, null, TABLES[2], TABLES[3]]) };
  const input = { results, pages, ask };
  const { table, ...rest } = ask;
  const offers = web.snippetOffers(new Map(results), pages, { ...rest, at: 0, ...(table === undefined ? {} : { table }), names: names(ask.names), knowsHouse: knows(ask.knows) });
  // As the offers are stored: the keys in their order
  return { input, output: JSON.stringify(offers) };
}
const searches = times(1800, search);
console.log(`searches that kept offers: ${searches.filter(c => c.output !== '[]').length}`);
write('snippet_offers', searches);
