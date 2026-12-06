#!/usr/bin/env node
/**
 * Golden data of shops' product records (src/catalog/web_products.rs): tests/golden/web_products/*.json.
 * Run: mise exec node@22 -- node tools/golden/web_products.cjs
 *
 * What the TypeScript answers, from a seed:
 *  - read_products.json: pages with JSON-LD blocks and microdata (products, groups and
 *    their variants, offers alone, in lists and behind references, prices and sizes in every
 *    form a record states them, blocks that are no JSON, records nested too deep or too
 *    many) and the products read from each;
 *  - judge_products.json: such products, an address and a perfume asked for, and what they
 *    come to: the offers, why the other records are none, whether some are unresolved;
 *  - identity.json: names and brands and whether they are the perfume's.
 * What the catalog knows is stood in for by rules written into each case (the words a text
 * must and must not have to name the perfume; the houses it knows), which the Rust test
 * applies the same way. Nothing here reaches the network.
 */
const corpus = require('./text-corpus.cjs');

const web = corpus.load('catalog/webProducts.js');
const { normalizeText } = corpus.load('catalog/normalize.js');
const r = corpus.rng(20261209);
const some = (least, most) => least + r.below(most - least + 1);
const times = (count, make) => Array.from({ length: count }, (_, i) => make(i));
const write = (name, cases) => corpus.write('web_products', name, cases);
const maybe = (n, of, make) => (r.chance(n, of) ? make() : undefined);

const PERFUMES = [
  { house: 'Dior', name: 'Sauvage', version: 'Eau de Toilette' }, { house: 'Dior', name: 'Sauvage', version: 'Eau de Parfum' }, { house: 'Zara', name: 'Elegantly Tokyo' },
  { house: 'Maison Francis Kurkdjian', name: 'Baccarat Rouge 540', version: 'Extrait de Parfum' }, { house: 'Chanel', name: 'N°5 Eau Première' }, { house: 'Lush', name: 'Chelsea Morning' },
  { house: 'Armaf', name: 'Club de Nuit Intense Man', version: 'Parfum' }, { house: 'Jean Paul Gaultier', name: 'Le Mâle Elixir' }, { house: 'Louis Vuitton', name: 'Pacific Chill' },
  ...corpus.CASES.slice(0, 40).map(c => ({ house: c.brand, name: c.name, ...(c.variant ? { version: c.variant } : {}) })),
];
const OTHER_HOUSES = ['Chanel', 'Dior', 'Guerlain', 'Tom Ford', 'My shop', 'Parfümerie Becker', 'Notino'];
const SIZES = ['100 ml', '50ml', '3.4 fl oz', '1.7 FL.OZ', '30 ML', '10 cl', '7.5 ml', '5 ml', '200ml', '100 ml / 3.4 oz', '3 x 20 ml', '2×50ml', '2 X 50 ml', '50_00_ml', '100_ml', '1,7 oz', '0.5 l', '', 'one size', '75 mls', '100 ml 50 ml', '3.4 US fl. oz', '2 x 1.7 fl. oz', '14 ml', '15 ml', '1000 ml', '2500 ml'];
const PRICES = [89.9, '89.90', '89,90', 120, 120, '1.029,90', '1,029.90', '0', 0, -5, '12.345', '1.234', 'EUR 89', '89 €', 99999.99, 100000, '100000', 1e21, '1e3', ' 79.5 ', null, true, [80], { value: 80 }, '80.', '.5', '5,', '1,234,567.89', '1.234.567,8', '12,34,56.7', '0089', '89.900', '1.029,9', '1029,90', ' 89,90 ', '89.9\n', '٨٩', '9'.repeat(400), '1,029.9', '1.029.90', '1,02.90', '12.34,5'];
const CURRENCIES = ['EUR', 'EUR', 'EUR', 'eur', 'USD', 'GBP', 'RON', 'Euro', '€', 'EU', 'ßd', { name: 'EUR' }, 978, null, ' eur ', 'ﬁs', 'E U R', { '@value': 'usd' }];
const STOCK = ['https://schema.org/InStock', 'https://schema.org/InStock', 'http://schema.org/InStock', 'InStock', 'https://schema.org/OutOfStock', 'OutOfStock', 'SoldOut', 'PreOrder', 'https://schema.org/LimitedAvailability', 'Maybe', 'in stock', 'https://schemaXorg/InStock', 'https://schema\norg/InStock', 'https://schema😀org/InStock', 'https://schema.org/instock', { name: 'InStock' }, { '@id': 'https://schema.org/InStock' }, null, '', 'https://schema.org/BackOrder', 'Discontinued', 'InStoreOnly', 'OnlineOnly', 'PreSale', 'Reserved', 'MadeToOrder', 'httpss://schema.org/InStock', 'http://schema.org/', ' https://schema.org/InStock '];
const CONDITIONS = ['https://schema.org/NewCondition', 'NewCondition', 'https://schema.org/UsedCondition', 'RefurbishedCondition', { name: 'NewCondition' }, ['NewCondition', 'DamagedCondition'], 'new', null];
const DATES = ['2026-12-01', '2026-12-02', '2026-12-03', '2027-02-31', '2024-02-29', '2023-02-29', '2100-02-29', '2000-02-29', '0000-02-29', '2026-12-02T11:59:59Z', '2026-12-02T12:00:00Z', '2026-12-02T12:00:01Z', '2026-12-02T12:00:00+01:00', '2026-12-02T13:00:00.5+01:00', '2026-12-02T12:00Z', '2026-12-02 12:00:00Z', '20261202', '2026-12-02T12:00:00', '2026-12-02T12:00:00z', '2026-12-02t12:00:00Z', '2026-12-02T24:00:00Z', '2026-12-02T23:60:00Z', '2026-13-01', '2026-00-10', '2026-04-31', '2026-06-30', '2026-12-02T12:00:00.123456789Z', '2026-12-02T12:00:00.Z', '2026-12-02T12:00:00+2400', '2026-12-02T12:00:00+0100', '2026-12-02T23:59:59-23:59', '2026-12-02T00:00:00+23:59', '2026-12-02T12:00:00+24:00', ' 2026-12-02', '2026-12-02\n', '٢٠٢٦-١٢-٠٢', '2026-12-02T12:00:00+01:00Z', '2020-01-01', '2020-01-01T00:00:00Z', '2027-01-01', '2027-01-01T00:00:00Z', '9999-12-31', '2026-12-2', '', 'tomorrow', '2026-12-02T12:00:00.999999+00:00', '2026-12-02T12:00:00-00:00'];
const AT = Date.parse('2026-12-02T12:00:00Z');

// ---------- pages ----------

const cased = (text) => r.pick([text, text, text, text.toUpperCase(), text.toLowerCase()]);
function nameOf(perfume) {
  const base = r.pick([
    `${perfume.house} ${perfume.name}`, `${perfume.house} ${perfume.name} ${perfume.version ?? 'Eau de Parfum'}`, `${perfume.name} ${perfume.version ?? ''}`.trim(), perfume.name,
    `${perfume.house} ${perfume.name} Elixir`, `${perfume.house} ${perfume.name} tester`, `${perfume.house} ${perfume.name} Hydrating Shampoo`, `${perfume.house} ${perfume.name} gift set`,
    `${r.pick(OTHER_HOUSES)} ${perfume.name}`, `${perfume.house} Other Thing`, '', '100', `${perfume.house}`, `${perfume.house} ${perfume.name} Eau de Toilette`, `${perfume.house} ${perfume.name} refill`,
  ]);
  return r.chance(2, 3) ? `${cased(base)} ${r.pick(SIZES)}`.trim() : cased(base);
}
const brandOf = (perfume) => r.pick([perfume.house, perfume.house, { '@type': 'Brand', name: perfume.house }, { name: perfume.house }, r.pick(OTHER_HOUSES), [perfume.house, r.pick(OTHER_HOUSES)], { '@id': '#brand' }, perfume.house.toUpperCase(), 7, null, '', { '@value': perfume.house }, { value: perfume.house }, { name: { name: perfume.house } }]);
const quantity = () => r.pick([r.pick(SIZES), r.pick(SIZES), { '@type': 'QuantitativeValue', value: r.pick([100, '50', 3.4, '1,7', null]), unitCode: r.pick(['MLT', 'mlt', 'ML', 'CLT', 'OZA', 'FL OZ', 'floz', 'LTR', 'constructor', '__proto__', 'tostring', null, 7]) }, { value: r.pick([100, 50]), unitText: r.pick(['ml', 'oz', 'cl', 'Milliliter']) }, { name: r.pick(SIZES), value: r.pick(['', 'x', 30]), description: r.pick(SIZES) }, 100, null, [r.pick(SIZES), r.pick(SIZES)]]);
const property = () => ({ '@type': 'PropertyValue', ...r.pick([{ name: r.pick(['Size', 'Inhalt', 'Größe', 'GRÖSSE', 'Groesse', 'Füllmenge', 'FUELLMENGE', 'Tamaño', 'tamano', 'Colour', 'Volume', 'ſize', 'Taille', 'Material', 'Format', 'GRÖẞE']) }, { propertyID: r.pick(['size', 'color', 'contenance', 'Menge']) }, {}]), value: r.pick([...SIZES, 'red', 100, null, { value: '50 ml' }]) });
let serial = 0;
function specification() {
  return { '@type': 'UnitPriceSpecification', price: r.pick(PRICES), ...r.pick([{}, {}, { priceCurrency: r.pick(CURRENCIES) }]), ...r.pick([{}, {}, { priceType: r.pick(['https://schema.org/SalePrice', 'http://schema.org/SalePrice', 'SalePrice', 'https://schema.org/ListPrice', 'MemberPrice', { name: 'SalePrice' }, null]) }]), ...r.pick([{}, {}, {}, { referenceQuantity: { value: 100, unitCode: 'MLT' } }, { validForMemberTier: '#loyalty' }, { eligibleCustomerType: 'Member' }, { validThrough: r.pick(DATES) }, { validFrom: r.pick(DATES) }]) };
}
function offerOf(perfume, depth) {
  const o = { '@type': r.pick(['Offer', 'Offer', 'Offer', 'Offer', 'https://schema.org/Offer', 'http://schema.org/Offer', ['Offer', 'Thing'], 'AggregateOffer', 'Demand', 7]) };
  if (r.chance(1, 8)) o['@id'] = `#offer-${serial++}`;
  if (r.chance(7, 8)) o.price = r.chance(3, 4) ? r.pick([89.9, '89.90', 120, '79,50', 45]) : r.pick(PRICES);
  if (r.chance(7, 8)) o.priceCurrency = r.chance(3, 4) ? 'EUR' : r.pick(CURRENCIES);
  if (r.chance(7, 8)) o.availability = r.chance(2, 3) ? 'https://schema.org/InStock' : r.pick(STOCK);
  if (r.chance(1, 4)) o.itemCondition = r.pick(CONDITIONS);
  if (r.chance(1, 5)) o.priceValidUntil = r.pick(DATES);
  if (r.chance(1, 10)) o.validFrom = r.pick(DATES);
  if (r.chance(1, 12)) o.validThrough = r.pick(DATES);
  if (r.chance(1, 5)) o.priceSpecification = r.chance(1, 2) ? specification() : times(some(0, 3), specification);
  if (r.chance(1, 5)) o.name = nameOf(perfume);
  if (r.chance(1, 5)) o.size = quantity();
  if (r.chance(1, 12)) o[r.pick(['referenceQuantity', 'eligibleQuantity', 'validForMemberTier', 'eligibleCustomerType'])] = r.pick([{ value: 100, unitCode: 'MLT' }, '#loyalty', null, 0]);
  if (r.chance(1, 8) && depth < 3) o.itemOffered = r.pick([() => productOf(perfume, depth + 1, false), () => ({ '@id': '#p' }), () => 'the bottle', () => ({ name: nameOf(perfume), size: quantity() })])();
  if (o['@type'] === 'AggregateOffer') {
    Object.assign(o, { lowPrice: 80, highPrice: 120 });
    if (r.chance(1, 2) && depth < 3) o.offers = r.pick([() => times(some(0, 3), () => offerOf(perfume, depth + 1)), () => offerOf(perfume, depth + 1), () => '', () => 0, () => []])();
  }
  return o;
}
function productOf(perfume, depth, withOffers = true) {
  const p = { '@type': r.pick(['Product', 'Product', 'Product', 'https://schema.org/Product', 'ProductGroup', 'ProductModel', 'IndividualProduct', 'SomeProducts', ['Product', 'Thing'], ['Thing', 'http://schema.org/ProductGroup'], 'Thing']) };
  if (r.chance(1, 5)) p['@id'] = r.pick(['#p', '#p', `#product-${serial++}`, '#bottle']);
  if (r.chance(9, 10)) p.name = r.chance(1, 12) ? r.pick([42, { '@value': nameOf(perfume) }, { name: nameOf(perfume) }, ['a', 'b'], null, true]) : nameOf(perfume);
  if (r.chance(3, 4)) p[r.pick(['brand', 'brand', 'brand', 'manufacturer'])] = brandOf(perfume);
  if (r.chance(1, 4)) p.size = quantity();
  if (r.chance(1, 8)) p[r.pick(['netContent', 'hasMeasurement', 'weight'])] = quantity();
  if (r.chance(1, 6)) p.additionalProperty = r.chance(1, 2) ? property() : times(some(0, 3), property);
  if (r.chance(1, 8)) p.itemCondition = r.pick(CONDITIONS);
  if (withOffers && r.chance(9, 10)) p.offers = r.pick([() => offerOf(perfume, depth), () => offerOf(perfume, depth), () => times(some(0, 3), () => offerOf(perfume, depth)), () => ({ '@id': '#offer' }), () => null, () => 'ask us', () => [{ '@id': '#offer' }, offerOf(perfume, depth)]])();
  if (depth < 3 && (p['@type'] === 'ProductGroup' ? r.chance(4, 5) : r.chance(1, 10))) {
    p[r.pick(['hasVariant', 'hasVariant', 'model'])] = r.pick([() => times(some(1, 3), () => productOf(perfume, depth + 1)), () => productOf(perfume, depth + 1), () => ({ '@id': '#p' }), () => [{ '@id': '#bottle' }, productOf(perfume, depth + 1)], () => 'none'])();
  }
  return p;
}
function listOf(perfume) {
  return { '@type': r.pick(['ItemList', 'OfferCatalog', 'CollectionPage', 'SearchResultsPage', 'https://schema.org/ItemList']), itemListElement: times(some(1, 3), (i) => r.pick([() => ({ '@type': 'ListItem', position: i + 1, item: productOf(perfume, 2) }), () => ({ item: { '@id': '#p' } }), () => productOf(perfume, 2), () => ({ '@id': '#p' })])()) };
}
function rootOf(perfume) {
  return r.pick([
    () => productOf(perfume, 0), () => productOf(perfume, 0), () => productOf(perfume, 0),
    () => ({ '@context': 'https://schema.org', '@graph': [productOf(perfume, 0), { '@id': '#offer', ...offerOf(perfume, 1) }, { '@id': '#brand', name: perfume.house }, ...maybe(1, 3, () => [listOf(perfume)]) ?? [], ...maybe(1, 3, () => [{ '@id': '#p', ...productOf(perfume, 1) }]) ?? []] }),
    () => [productOf(perfume, 0), productOf(perfume, 0)],
    () => ({ '@type': 'WebPage', name: 'A page', mainEntity: r.pick([() => productOf(perfume, 0), () => ({ '@id': '#p' }), () => [{ '@id': '#p' }, { '@id': '#p' }]])(), breadcrumb: { '@type': 'BreadcrumbList', itemListElement: [{ '@type': 'ListItem', position: 1, name: 'Home' }] } }),
    () => listOf(perfume),
    () => ({ ...offerOf(perfume, 0), '@type': 'Offer', itemOffered: r.pick([() => productOf(perfume, 1, false), () => ({ name: nameOf(perfume), brand: brandOf(perfume) }), () => ({ '@id': '#p' }), () => [productOf(perfume, 1)], () => 'bottle', () => 0])() }),
    () => ({ '@type': 'Organization', name: perfume.house, makesOffer: offerOf(perfume, 0), owns: productOf(perfume, 1) }),
    () => r.pick(['text', 7, null, true, [], {}, [[productOf(perfume, 0)]], { 0: productOf(perfume, 1), 10: 'x', 2: productOf(perfume, 1), b: 1, a: { '@id': '#p' } }]),
    () => ({ '@type': 'Product', name: nameOf(perfume), __proto__: null, constructor: 'x', offers: offerOf(perfume, 0) }),
  ])();
}
/** Text that is no JSON to JavaScript, or is in an odd way */
const brokenJson = (perfume) => r.pick([
  '', ' ', '{', '{"@type":"Product",}', "{'@type':'Product'}", '[1,]', '{"a":1}{"b":2}', '﻿{"@type":"Product","name":"x"}', '{"@type":"Product","name":"a\tb"}', '{"@type":"Product","name":"a\\x41"}', 'NaN', 'undefined', '{"a":01}', '{"a":1.}', '{"a":.5}', '{"a":+1}', '{"a":1e}', '{"a":-}', '// x\n{}', '{"a":"\\ud83d"}', '{"a":"\\u12"}', 'nulll', 'tru', '{"a" 1}', '{"a":1,,"b":2}', '[1 2]', '{"a":"x"', '"', '{"@type":"Product"}]',
  `{"@type":"Product","name":${JSON.stringify(nameOf(perfume))},"__proto__":{"@type":"Product","name":"hidden"},"offers":{"@type":"Offer","price":1e999,"priceCurrency":"EUR"}}`,
  `{"@type":"Product","name":"\\ud83d\\ude00 ${perfume.house} \\u00e9\\n\\t\\"q\\"\\/\\\\\\b\\f\\r","name":${JSON.stringify(nameOf(perfume))},"offers":{"@type":"Offer","price":-0,"price":8.99e1,"priceCurrency":"EUR","availability":"InStock"}}`,
  ` \n\t\r{"@type" : "Product" , "name" : ${JSON.stringify(nameOf(perfume))} , "offers" : [ { "@type" : "Offer" , "price" : 1.5E+1 , "priceCurrency" : "EUR" } ] }\n `,
  `{"@type":"Product","name":"lone \\udc00 half \\ud800","offers":{"price":"5","priceCurrency":"EUR"}}`,
  `${'['.repeat(some(10, 16))}{"@type":"Product","name":${JSON.stringify(nameOf(perfume))}}${']'.repeat(some(10, 16))}`,
  `${'{"a":'.repeat(some(10, 15))}{"@type":"Product","name":"deep"}${'}'.repeat(some(10, 15))}`,
  `${'['.repeat(300)}${']'.repeat(300)}`,
]);
const text = (value) => String(value).replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/"/g, '&quot;');
/** A record as microdata */
function micro(node, prop, depth = 0) {
  const types = [].concat(node['@type'] ?? []).filter(t => typeof t === 'string').map(t => (t.startsWith('http') ? t : `${r.pick(['https', 'http'])}://schema.org/${t}`));
  const scope = `${prop === null ? '' : ` itemprop="${text(prop)}"`} itemscope${r.chance(1, 12) ? '' : ` itemtype="${r.chance(1, 10) ? ' ' : ''}${text(types.join(r.pick([' ', '  ', '\n'])))}${r.chance(1, 10) ? ' ' : ''}"`}`;
  const parts = [];
  for (const [key, held] of Object.entries(node)) {
    if (key === '@type' || key === '@id') continue;
    const name = r.chance(1, 20) ? r.pick([`${key} alternateName`, ` ${key}`, `${key}  ${key}`, 'constructor', '__proto__', '__proto__', 'toString', '0', '1', '2', '01', 'length', 'map', 'values', 'at', '', 'valueOf hasOwnProperty', '__proto__ constructor', 'constructor __proto__ 1 length']) : key;
    for (const value of [].concat(held)) {
      if (value === null || value === undefined) continue;
      if (typeof value === 'object') { if (depth < 14) parts.push(micro(value, r.chance(1, 15) ? null : name, depth + 1)); continue; }
      const v = text(value);
      parts.push(r.pick([
        () => `<meta itemprop="${text(name)}" content="${v}">`, () => `<span itemprop="${text(name)}">${v}</span>`, () => `<span itemprop="${text(name)}"> ${v}\n</span>`, () => `<link itemprop="${text(name)}" href="${v}">`,
        () => `<time itemprop="${text(name)}" datetime="${v}">soon</time>`, () => `<data itemprop="${text(name)}" value="${v}">x</data>`, () => `<img itemprop="${text(name)}" src="${v}">`, () => `<b itemprop="${text(name)}"><i>${v}</i></b>`,
        () => `<option itemprop="${text(name)}">${v}</option>`, () => `<input type="checkbox" itemprop="${text(name)}">`, () => `<a itemprop="${text(name)}" href="${v}" content="">x</a>`, () => `<div><p><span itemprop="${text(name)}">${v}</span></p></div>`,
      ])());
    }
  }
  if (r.chance(1, 25)) parts.push(`<template><span itemprop="name">inside a template</span></template>`);
  return `<div${scope}>${parts.join('')}</div>`;
}
function page() {
  const perfume = r.pick(PERFUMES);
  const blocks = times(r.pick([0, 1, 1, 1, 1, 2, 3]), () => {
    const type = r.pick(['application/ld+json', 'application/ld+json', 'application/ld+json', 'application/ld+json', 'APPLICATION/LD+JSON', 'application/json', 'application/ld+json; charset=utf-8']);
    const body = r.chance(1, 8) ? brokenJson(perfume) : JSON.stringify(rootOf(perfume), null, r.pick([0, 0, 1]));
    return `<script type="${type}">${r.chance(1, 30) ? `<!-- ${body} -->` : body}</script>`;
  });
  const items = times(r.pick([0, 0, 0, 1, 1, 2]), () => {
    const record = r.pick([() => productOf(perfume, 1), () => productOf(perfume, 1), () => listOf(perfume), () => ({ ...offerOf(perfume, 1), '@type': 'Offer', itemOffered: productOf(perfume, 2, false) })])();
    return micro(record, null);
  });
  return `<html><head><title>${text(nameOf(perfume))}</title>${blocks.filter((_, i) => i % 2 === 0).join('')}</head><body>${r.chance(1, 20) ? '<template>' : ''}${items.join('<p>prose 100 ml 9,99 €</p>')}${blocks.filter((_, i) => i % 2 === 1).join('')}</body></html>`;
}
const html = (value) => `<script type="application/ld+json">${JSON.stringify(value)}</script>`;
const jestOffer = (extra = {}) => ({ '@type': 'Offer', price: '89.90', priceCurrency: 'EUR', availability: 'https://schema.org/InStock', ...extra });
const jestProduct = (extra = {}) => ({ '@type': 'Product', name: 'Dior Sauvage Eau de Toilette 100 ml', brand: { name: 'Dior' }, offers: jestOffer(), ...extra });
const things = (count) => Array.from({ length: count }, () => ({ '@type': 'Thing' }));
/** Groups that name each other as variants: the first is nobody's variant, the last names the second (or nothing, `open`) */
const chain = (links, fan, open = false) => times(links, (i) => ({ '@id': `#v${i}`, '@type': 'ProductGroup', name: `Dior Sauvage ${i}`, ...(open && i === links - 1 ? {} : { hasVariant: times(fan, () => ({ '@id': `#v${i === links - 1 ? 1 : i + 1}` })) }), offers: jestOffer() }));
const PAGES = [
  html(jestProduct()),
  html(jestProduct({ '@type': 'ProductGroup', offers: undefined, hasVariant: [jestProduct({ size: '50_00_ml' }), jestProduct({ size: '100_00_ml', offers: jestOffer({ price: 120 }) })] })),
  html(jestProduct({ offers: [jestOffer(), jestOffer({ price: 120 })] })),
  html({ '@graph': [jestProduct({ offers: { '@id': '#offer' } }), { '@id': '#offer', ...jestOffer() }] }),
  '<div itemscope itemtype="https://schema.org/Product"><b itemprop="name">Dior Sauvage 100 ml</b><span itemprop="brand">Dior</span><div itemprop="offers" itemscope itemtype="https://schema.org/Offer"><meta itemprop="price" content="88"><meta itemprop="priceCurrency" content="EUR"><link itemprop="availability" href="https://schema.org/OutOfStock"></div></div>',
  html({ '@graph': [{ '@type': 'ItemList', itemListElement: [{ item: { '@id': '#p' } }] }, { '@id': '#p', ...jestProduct() }] }),
  html({ '@graph': [jestProduct(), ...things(2001)] }), html({ '@graph': [jestProduct(), ...things(1998)] }), html({ '@graph': [jestProduct(), ...things(1997)] }), html({ '@graph': [...things(1998), jestProduct()] }), html(things(2000)), html([...things(1999), { '@type': 'Thing', name: 'x' }]),
  // Records that point at each other: each read once as a product, its variants along their paths
  html({ '@graph': chain(2, 1) }), html({ '@graph': chain(3, 1) }), html({ '@graph': chain(3, 2, true) }), html({ '@graph': chain(4, 3, true) }), html({ '@graph': [{ '@type': 'ItemList', itemListElement: chain(3, 2) }] }),
  html({ '@graph': [{ '@type': 'WebPage', mainEntity: [{ '@id': '#p' }, { '@id': '#p' }] }, { '@id': '#p', ...jestProduct() }] }),
  html(jestProduct({ '@type': 'ProductGroup', '@id': '#bottle', offers: undefined, hasVariant: [jestProduct({ '@id': '#bottle', size: '100 ml', offers: jestOffer({ priceValidUntil: '2026-12-01' }) })] })),
  '<div itemscope itemtype="https://schema.org/ItemList"><div itemscope itemtype="https://schema.org/Product"><span itemprop="name">In a list</span></div></div><div itemscope><div itemscope itemtype="https://schema.org/Product"><span itemprop="name">Under an item without a kind</span></div></div>',
  `<div itemscope itemtype="https://schema.org/Product"><span itemprop="name">${'<div>'.repeat(3)}Dior Sauvage</span>${times(15, (i) => `<div itemprop="isVariantOf" itemscope itemtype="https://schema.org/ProductGroup"><span itemprop="name">Level ${i}</span>`).join('')}${'</div>'.repeat(15)}</div>`,
  `${times(120, (i) => `<script type="application/ld+json">${JSON.stringify(jestProduct({ name: `Dior Sauvage ${i}` }))}</script>`).join('')}`,
  `${times(120, (i) => `<div itemscope itemtype="https://schema.org/Product"><span itemprop="name">Item ${i}</span></div>`).join('')}`,
  '<script type="application/ld+json">{"@type":"Product","name":"cut </script><p>off"}</script>', '<script type="application/ld+json">\n<!--\n{"@type":"Product","name":"commented"}\n-->\n</script>', '<SCRIPT TYPE="application/ld+json">{"@type":"Product","name":"capitals"}</SCRIPT>',
  '<script type="application/ld+json">{"@type":"Product","name":"Dior &amp; Sauvage &#233;"}</script>', '<noscript><script type="application/ld+json">{"@type":"Product","name":"in noscript"}</script></noscript>', '<svg><script type="application/ld+json">{"@type":"Product","name":"in svg"}</script></svg>',
  '<template><script type="application/ld+json">{"@type":"Product","name":"in a template"}</script></template>', '<!-- <script type="application/ld+json">{"@type":"Product","name":"in a comment"}</script> -->', '', 'no records at all',
];

/** A text with half a character in it is one no Rust text can hold: the half is read as U+FFFD there, and written so here */
const wellFormed = (value) => JSON.parse(JSON.stringify(value), (_, held) => (typeof held === 'string' ? held.toWellFormed() : held));
const readCases = [...PAGES, ...times(1400, page)].map((input) => ({ input, output: wellFormed(web.readProducts(input)) }));
write('read_products', readCases);

// ---------- judgements ----------

const knows = (houses) => (brand) => houses.includes(normalizeText(brand));
const names = (rule) => (said) => { const t = ` ${normalizeText(said)} `; return rule.all.every(w => t.includes(` ${w} `)) && !rule.none.some(w => t.includes(` ${w} `)); };
const ruleOf = (perfume) => ({ all: normalizeText(r.chance(1, 6) ? `${perfume.house} ${perfume.name}` : perfume.name).split(' ').filter(Boolean), none: r.pick([[], ['elixir'], ['elixir', 'other'], ['intense']]) });
const tableOf = () => r.pick([undefined, undefined, null, { day: '2026-12-01', perEuro: { EUR: 1, GBP: 0.8, USD: 1.2 } }, { day: '2026-12-01', perEuro: { EUR: 1, GBP: 0.8, USD: 1.2, RON: 5 } }]);
const linkOf = (perfume) => `https://${r.pick(['shop.example', 'www.shop.example', 'dior.com', 'www.zara.com', 'shop.example'])}/${r.pick(['', 'de/de/', 'fr_fr/', 'es/en/'])}${normalizeText(`${perfume.house} ${perfume.name}`).replace(/ /g, '-')}${r.pick(['', '-100ml', '-tester', '-eau-de-toilette', '.html'])}`;
function pathOf(perfume, good) {
  const right = () => `${perfume.house} ${perfume.name} ${perfume.version ?? ''} ${r.pick(['100 ml', '50 ml', ''])}`.replace(/ +/g, ' ').trim();
  return {
    names: good ? times(some(1, 2), right) : times(some(0, 3), () => nameOf(perfume)).filter(Boolean),
    brands: good ? times(some(0, 2), () => perfume.house) : times(some(0, 2), () => r.pick([perfume.house, perfume.house, r.pick(OTHER_HOUSES), 'Unknown maker'])),
    price: r.pick([null, { amount: r.pick([89.9, 89.9, 120, 45.5]), currency: r.pick(['EUR', 'EUR', 'EUR', 'USD', 'GBP', 'RON']) }, { amount: r.pick([89.9, 90, 0.1 + 0.2]), currency: 'EUR' }, { amount: 89.9, currency: 'EUR' }]),
    size: r.pick([null, 100, 100, 100, 50, 30, 14, 15, 7.5, 100.55]), availability: r.pick([null, 'InStock', 'InStock', 'InStock', 'InStock', 'OutOfStock', 'Maybe', 'PreOrder', '', 'SoldOut', 'BackOrder', 'instock']),
    conditions: r.pick([[], [], [], ['NewCondition'], ['NewCondition', 'NewCondition'], ['UsedCondition'], ['NewCondition', 'RefurbishedCondition'], ['']]),
    validUntil: r.pick([[], [], [], [r.pick(DATES)], [r.pick(DATES), r.pick(DATES)]]), validFrom: r.pick([[], [], [], [], [r.pick(DATES)], [r.pick(DATES), r.pick(DATES)]]),
  };
}
function judgeCase(products, perfume, good) {
  const ask = { sold: perfume, market: r.pick(['eu', 'eu', 'eu', 'us']), at: r.pick([AT, AT, AT, AT + 1, AT - 1, 0, AT + 86400000]), table: tableOf(), names: good ? { all: normalizeText(perfume.name).split(' ').filter(Boolean), none: [] } : ruleOf(perfume), knows: good ? ['chanel'] : r.pick([[], ['chanel'], OTHER_HOUSES.map(normalizeText), [normalizeText(perfume.house)]]) };
  const input = { products, link: good ? `https://${r.pick(['shop.example', 'www.zara.com/es/en', 'dior.com/fr_fr'])}/p/${serial++}` : linkOf(perfume), ask };
  const { table, ...rest } = ask;
  const judged = web.judgeProducts(products, input.link, { ...rest, ...(table === undefined ? {} : { table }), names: names(ask.names), knowsHouse: knows(ask.knows) });
  return { input, output: judged };
}
const judgeCases = [];
for (let i = 0; i < 1600; i++) {
  const perfume = r.pick(PERFUMES);
  const good = r.chance(1, 2);
  const products = r.chance(1, 2)
    ? times(some(good ? 1 : 0, 3), () => ({ name: nameOf(perfume), brand: r.pick([null, perfume.house]), offers: times(some(0, 4), () => pathOf(perfume, good)) }))
    : (() => {
      // A page about this perfume, as the reader reads it
      const good = { '@type': r.pick(['Product', 'Product', 'ProductGroup']), name: `${perfume.house} ${perfume.name} ${perfume.version ?? ''} ${r.pick(['100 ml', '50 ml', '', '5 ml'])}`.replace(/ +/g, ' ').trim(), brand: r.pick([perfume.house, { name: perfume.house }, 'My shop', undefined]) };
      const sizes = r.pick([[undefined], ['50 ml', '100 ml'], ['100 ml', '100 ml'], ['30ml', '50ml', '100ml']]);
      good.offers = sizes.map((size) => ({ '@type': 'Offer', price: r.pick([89.9, 89.9, 120, '65,00']), priceCurrency: r.pick(['EUR', 'EUR', 'EUR', 'GBP', 'USD']), availability: r.pick(['https://schema.org/InStock', 'https://schema.org/InStock', 'InStock', 'OutOfStock', undefined]), ...(size ? { size } : {}), ...maybe(1, 6, () => ({ priceValidUntil: r.pick(DATES) })) ?? {}, ...maybe(1, 8, () => ({ itemCondition: r.pick(CONDITIONS) })) ?? {} }));
      if (good.offers.length === 1 && r.chance(1, 2)) good.offers = good.offers[0];
      return web.readProducts(html(r.chance(1, 5) ? [good, productOf(perfume, 0)] : good));
    })();
  judgeCases.push(judgeCase(products, perfume, good));
}
write('judge_products', judgeCases);

// ---------- names and brands ----------

write('identity', times(1500, () => {
  const perfume = r.pick(PERFUMES);
  const ask = { sold: perfume, names: ruleOf(perfume), knows: r.pick([[], ['chanel'], OTHER_HOUSES.map(normalizeText)]) };
  const input = { names: times(some(0, 3), () => nameOf(perfume)), brands: times(some(0, 3), () => r.pick([perfume.house, perfume.house, cased(perfume.house), r.pick(OTHER_HOUSES), '', ' ', `${perfume.house} Parfums`, perfume.house.split(' ')[0]])), link: linkOf(perfume), ask };
  return { input, output: web.identity({ names: input.names, brands: input.brands }, input.link, { sold: perfume, market: 'eu', at: AT, names: names(ask.names), knowsHouse: knows(ask.knows) }) };
}));
