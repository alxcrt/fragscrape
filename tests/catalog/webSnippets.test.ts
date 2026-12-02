import { snippetOffers, SnippetPage } from '../../src/catalog/webSnippets';
import type { SearchEvidence } from '../../src/catalog/webDiscovery';
import { bySize } from '../../src/catalog/prices';
import { JudgeAsk } from '../../src/catalog/webProducts';
import { storefront } from '../../src/catalog/webOffers';

const ask: JudgeAsk = {
  sold: { house: 'Dior', name: 'Sauvage', version: 'Eau de Parfum' }, market: 'eu', at: 0,
  names: text => /Dior Sauvage/.test(text) && !/Elixir|Other/.test(text), knowsHouse: () => false,
};
const result = (host: string, snippet = '100 ml 90 EUR', title = 'Sauvage Eau de Parfum'): [string, SearchEvidence[]] => [
  `https://${host}/sauvage`, [{ title, snippet }],
];
const a = result('shop-a.com'), b = result('shop-b.co.uk', '100 ml 100 EUR');
const pages = (results: Array<[string, SearchEvidence[]]>): SnippetPage[] => results.map(([url]) => ({ url, status: 'unread' }));
const kept = (results: Array<[string, SearchEvidence[]]>, read = pages(results), query = ask) => snippetOffers(new Map(results), read, query);

it('extracts agreeing offers from two unread shops and labels them unverified', () => {
  expect(kept([a, b])).toEqual([
    expect.objectContaining({ shop: 'shop-a.com', ml: 100, price: 90, verified: false, link: a[0] }),
    expect.objectContaining({ shop: 'shop-b.co.uk', ml: 100, price: 100, verified: false, link: b[0] }),
  ]);
});
it('lets a refusal override an unread result at the same address', () => {
  expect(kept([a, b], [...pages([a, b]), { url: a[0], status: 'refused' }])).toEqual([]);
});
it('requires an attempted unread page and two retailers', () => {
  expect(kept([a, b], pages([a]))).toEqual([]);
  expect(kept([a])).toEqual([]);
});
it.each([
  ['www.shop.co.uk', 'de.shop.co.uk'], ['notino.de', 'notino.fr'], ['notino.de', 'notino.at'],
])('counts %s and %s as one retailer', (one, two) => {
  expect(kept([result(one), result(two)])).toEqual([]);
});
it('requires agreement for each size', () => expect(kept([a, result('other.com', '50 ml 90 EUR')])).toEqual([]));
it('includes the fifteen-percent boundary and rejects prices beyond it', () => {
  expect(kept([result('low.com', '100 ml 100 EUR'), result('high.com', '100 ml 115 EUR')])).toHaveLength(2);
  expect(kept([result('low.com', '100 ml 100 EUR'), result('high.com', '100 ml 115.01 EUR')])).toEqual([]);
  expect(kept([result('low.com', '100 ml 100 EUR'), result('high.com', '100 ml 135 EUR')])).toEqual([]);
});
it('keeps the largest agreeing group and excludes its outlier', () => {
  expect(kept([a, b, result('expensive.com', '100 ml 200 EUR')])).toHaveLength(2);
});
it('does not multiply repeated pages or let them shift agreement', () => {
  const duplicates = Array.from({ length: 10 }, (_, n): [string, SearchEvidence[]] => [`${a[0]}/${n}`, a[1]]);
  expect(kept([...duplicates, b, result('expensive.com', '100 ml 200 EUR')])).toHaveLength(2);
});
it('excludes a retailer whose quotes conflict for that size', () => {
  expect(kept([a, [`${a[0]}/de`, result('shop-a.com', '100 ml 98 EUR')[1]], b])).toEqual([]);
});
it.each([
  '100 ml. Eau de Parfum.', '100 ml (45 reviews)', '100 ml $90 USD', '100 ml -90 EUR', '100 ml −90 EUR',
  '100 ml 0 EUR', '100 ml 100000 EUR', '100 ml UVP 90 EUR', '100 ml shipping 90 EUR',
  '100 ml ~~90 EUR~~', '14 ml 90 EUR', '100 ml 90 EUR ausverkauft', '100 ml 90 EUR out of stock',
  'Tester ohne Deckel 100 ml 90 EUR', '100 ml 90 EUR refill', 'Sample 100 ml 90 EUR', 'Decant 100 ml 90 EUR',
  '100 ml 90 EUR / 100 ml', '90 EUR per 100 ml', '100 ml (90 EUR / l)', '100 ml €90 €100',
])('rejects contrary, missing or ambiguous evidence in %s', snippet => {
  expect(kept([result('one.com', snippet), result('two.com', snippet)])).toEqual([]);
});
it.each(['90,00 €', 'EUR 90.00', '90 €', 'EUR 90.-', '90,– €', '90,5 EUR'])('reads the quoted amount in %s', price => {
  expect(kept([result('one.com', `100 ml ${price}`), b])).toHaveLength(2);
});
it.each(['1.090,50 €', '€1,090.50', '1 090,50 EUR', '1\u202f090,50 €'])('reads grouped amounts in %s', price => {
  expect(kept([result('one.com', `100 ml ${price}`), result('two.com', '100 ml 1100 EUR')]).map(o => o.price)).toEqual([1090.5, 1100]);
});
it('reads the sale price rather than UVP or shipping', () => {
  expect(kept([result('one.com', '100 ml UVP 129,00 € jetzt 89,00 € Versand 5 EUR'), result('two.com', '100 ml 90 EUR')]).map(o => o.price)).toEqual([89, 90]);
});
it('does not mistake sizes for prices or swap prices across sizes', () => {
  const offers = kept([result('one.com', '50 ml 65,00 € · 100 ml 95,00 €'), result('two.com', '50 ml 66,90 € · 100 ml 98,00 €')]);
  expect(offers.map(o => [o.ml, o.price])).toEqual([[50, 65], [100, 95], [50, 66.9], [100, 98]]);
  expect(kept([result('one.com', '100 ml 129,00 €'), result('two.com', '100 ml Flakon 125,95 €')]).map(o => o.price)).toEqual([129, 125.95]);
});
it('reads prices before sizes and rounded ounce labels', () => {
  expect(kept([result('one.com', '€90 3.4 fl oz'), result('two.com', '100 ml 95 EUR')]).map(o => o.ml)).toEqual([100, 100]);
});
it('uses the US currency markers for US offers', () => {
  expect(kept([result('one.us', '100 ml $90'), result('two.com', '100 ml 95 USD')], undefined, { ...ask, market: 'us' }).map(o => o.currency)).toEqual(['USD', 'USD']);
});
it.each(['Dior Other Eau de Parfum', 'Sauvage Elixir', 'Sauvage Eau de Toilette', 'Sauvage Eau de Parfum refill'])('rejects title %s by the record identity rules', title => {
  expect(kept([result('one.com', '100 ml 90 EUR', title), b])).toEqual([]);
});
it('does not combine a matching title with another result\'s snippet', () => {
  expect(kept([[a[0], [{ title: 'Sauvage Eau de Parfum', snippet: '100 ml' }, { title: 'Dior Other Eau de Parfum', snippet: '100 ml 90 EUR' }]], b])).toEqual([]);
});
it.each(['ebay.de', 'www.idealo.de', 'amazon.co.uk'])('rejects forbidden host %s', host => expect(kept([result(host), b])).toEqual([]));
it('merges domains with a shared shop product id', () => {
  const one: [string, SearchEvidence[]] = ['https://parfum-zentrum.de/sauvage_z903408/', a[1]];
  const two: [string, SearchEvidence[]] = ['https://parfumsetmoi.fr/sauvage_z903408/', b[1]];
  expect(kept([one, two])).toEqual([]);
  expect(kept([one, two, result('third.com', '100 ml 95 EUR')])).toEqual([]);
});
it.each(['96385074', '036000291452', '3348901419628', '03348901419628'])('keeps independent shops sharing GTIN %s', id => {
  expect(kept([[`${a[0]}-${id}`, a[1]], [`${b[0]}-${id}`, b[1]]])).toHaveLength(2);
});
it('still treats an invalid GTIN-like token as a shop id', () => {
  expect(kept([[`${a[0]}-3348901419629`, a[1]], [`${b[0]}-3348901419629`, b[1]]])).toEqual([]);
});

it.each(['recommended retail price', 'list price', 'original price', 'prix de vente conseillé', 'gratisversand ab', 'free shipping over', 'versandkostenfrei ab', 'versand innerhalb deutschlands ab', 'kostenlos ab', 'eau de parfum desde', 'à partir de', 'starting at'])('does not read %s as the bottle price', marker => {
  expect(kept([result('one.com', `100 ml ${marker} 129 EUR now 90 EUR`), b]).map(o => o.price)).toEqual([90, 100]);
});

it('does not round a fractional-cent agreement limit upward', () => {
  expect(kept([result('one.com', '100 ml 89.99 EUR'), result('two.com', '100 ml 103.49 EUR')])).toEqual([]);
});

const withRates = { ...ask, table: { day: '2026-12-01', perEuro: { EUR: 1, GBP: 0.8, USD: 1.2, CAD: 1.5, SEK: 10, NOK: 12 } } };
it('accepts the house alone, each country storefront at the price it asks', () => {
  const zara = { ...ask, sold: { house: 'Zara', name: 'Elegantly Tokyo' }, names: (name: string) => name.includes('Elegantly Tokyo') };
  const country = (code: string, price: number): [string, SearchEvidence[]] => [
    `https://www.zara.com/${code}/en/elegantly-tokyo`, [{ title: 'Elegantly Tokyo EDP 100 ml', snippet: `100 ml ${price} EUR` }],
  ];
  const offers = kept([country('es', 29.95), country('ie', 35.95)], undefined, zara);
  expect(offers.map(o => [o.shop, o.price])).toEqual([['zara.com/es', 29.95], ['zara.com/ie', 35.95]]);
  expect(bySize(offers)).toMatchObject([{ ml: 100, price: 32.95, low: 29.95, high: 35.95, shops: 2 }]);
  expect(offers.every(o => o.verified === false)).toBe(true);
  expect(kept([result('shop.example')])).toEqual([]);
});
it('never answers a house price that no storefront asks', () => {
  const lush = { ...ask, sold: { house: 'Lush', name: 'Chelsea Morning' }, names: (name: string) => name.includes('Chelsea Morning') };
  const page = (path: string, snippet: string): [string, SearchEvidence[]] => [`https://www.lush.com/${path}/p/chelsea-morning-perfume`, [{ title: 'Chelsea Morning | Perfume | LUSH', snippet }]];
  const offers = kept([page('de/de', 'Suche dir eine Größe aus28,00 €28,00 €30ml'), page('ie/en', 'Select size€25.00€25.0030ml')], undefined, lush);
  expect(offers.map(o => [o.shop, o.ml, o.price])).toEqual([['lush.com/de', 30, 28], ['lush.com/ie', 30, 25]]);
});
it.each(['dior.com', 'www.dior.fr'])('lets house shop %s count alone', host => {
  expect(kept([result(host)])).toHaveLength(1);
});
it('does not accept an unrelated domain containing the house name', () => {
  expect(kept([result('diorshop.example')])).toEqual([]);
});
it('recognizes a compacted house suffix of at least six letters', () => {
  const query = { ...ask, sold: { house: 'Maison Francis Kurkdjian', name: 'APOM Homme' }, names: () => true };
  expect(kept([result('franciskurkdjian.com', '100 ml 120 EUR', 'APOM Homme')], undefined, query)).toHaveLength(1);
  expect(kept([result('kurk.com', '100 ml 120 EUR', 'APOM Homme')], undefined, query)).toEqual([]);
});
it('keeps a GBP house snippet in its original currency when EUR is absent', () => {
  expect(kept([result('dior.co.uk', '30 ml £25')], undefined, withRates)).toMatchObject([{ ml: 30, price: 25, currency: 'GBP', verified: false }]);
});
it('compares retailer agreement and conflicts after conversion', () => {
  expect(kept([result('one.co.uk', '100 ml 80 GBP'), result('two.us', '100 ml 132 USD')], undefined, withRates)).toHaveLength(2);
  expect(kept([result('one.co.uk', '100 ml 80 GBP'), result('two.us', '100 ml 138.01 USD')], undefined, withRates)).toEqual([]);
  expect(kept([result('one.co.uk', '100 ml 80 GBP'), ['https://one.co.uk/sauvage/other', result('one.co.uk', '100 ml 120 USD')[1]], result('two.us', '100 ml 132 USD')], undefined, withRates)).toHaveLength(2);
});
it('prefers EUR quotes over GBP quotes for the same size', () => {
  expect(kept([result('dior.co.uk', '100 ml 80 GBP'), result('dior.fr', '100 ml 100 EUR')], undefined, withRates)).toMatchObject([{ currency: 'EUR', price: 100 }]);
});
it('does not infer an ambiguous dollar from the requested market', () => {
  expect(kept([result('one.com', '100 ml $90'), result('two.com', '100 ml $95')], undefined, { ...withRates, market: 'us' })).toEqual([]);
});
it('uses a country domain or adjacent code to disambiguate signs', () => {
  expect(kept([result('one.ca', '100 ml $90'), result('two.com', '100 ml $95 CAD')], undefined, withRates).map(o => o.currency)).toEqual(['CAD', 'CAD']);
  expect(kept([result('one.se', '100 ml 900 kr'), result('two.com', '100 ml 950 SEK')], undefined, withRates).map(o => o.currency)).toEqual(['SEK', 'SEK']);
  expect(kept([result('one.com', '100 ml 900 kr'), result('two.com', '100 ml 950 kr')], undefined, withRates)).toEqual([]);
});
it('requires rates for a foreign quote and refuses an unknown currency', () => {
  expect(kept([result('dior.co.uk', '30 ml 25 GBP')])).toEqual([]);
  expect(kept([result('dior.com', '30 ml 25 XYZ')], undefined, withRates)).toEqual([]);
});

it.each(['€25.00€25.0030ml', '28,00 €28,00 €30ml', '£25.00£25.0030ml'])('reads identical adjacent display prices in %s', snippet => {
  const offers = kept([result('dior.co.uk', snippet)], undefined, withRates);
  expect(offers).toMatchObject([{ ml: 30, price: snippet.startsWith('28') ? 28 : 25 }]);
});
it('does not normalize different or incomplete adjacent display prices', () => {
  expect(kept([result('dior.co.uk', '€25.00€28.0030ml')], undefined, withRates)).toEqual([]);
  expect(kept([result('dior.co.uk', '€25.00€25.0')], undefined, withRates)).toEqual([]);
});
it('does not treat conflicting snippets at the same house address as country prices', () => {
  expect(kept([[a[0].replace('shop-a.com', 'dior.com'), [{ title: 'Sauvage Eau de Parfum', snippet: '100 ml 90 EUR' }, { title: 'Sauvage Eau de Parfum', snippet: '100 ml 98 EUR' }]]])).toEqual([]);
});

it.each(['USD $90', '$90 USD', '90 $ USD', 'US$90'])('reads the adjacent currency code in %s', price => {
  expect(kept([result('one.com', `100 ml ${price}`), result('two.com', '100 ml 95 USD')], undefined, withRates).map(o => o.currency)).toEqual(['USD', 'USD']);
});
it('refuses contradictory currency codes beside a sign', () => {
  expect(kept([result('dior.com', '100 ml USD $90 CAD')], undefined, withRates)).toEqual([]);
});
it('uses a house as the second agreeing retailer for another shop', () => {
  expect(kept([result('dior.com'), b])).toHaveLength(2);
});

it('does not use letters inside a word as an adjacent currency code', () => {
  expect(kept([result('one.com', '100 ml bogusUSD $90'), result('two.com', '100 ml bogusUSD $95')], undefined, withRates)).toEqual([]);
});

it.each([
  ['https://www.lush.com/de/de/p/chelsea-morning-perfume', 'lush.com/de'],
  ['https://www.zara.com/es/en/elegantly-tokyo-edp-30ml-p20110782.html', 'zara.com/es'],
  ['https://www.dior.com/fr_fr/beauty/products/sauvage', 'dior.com/fr_fr'],
  ['https://us.louisvuitton.com/fra-fr/produits/imagination', 'us.louisvuitton.com/fra-fr'],
  ['https://www.chanel.com/fr/parfums/p/107450/bleu-de-chanel/', 'chanel.com/fr'],
  ['https://shop.example/men/sauvage', 'shop.example'],
  ['https://shop.example/pd/12345', 'shop.example'],
  ['https://shop.example/sauvage-100ml', 'shop.example'],
  ['https://th.lush.com/en/product/chelsea-morning-perfume', 'th.lush.com/en'],
])('names the storefront of %s', (url, shop) => {
  expect(storefront(url)).toBe(shop);
});

// Seen in real snippets: a free-delivery threshold and another bottle's "from" price, each paired with the page's size
it.each([
  ['100 ml - versand: 4,99 € · kostenlos ab 49 €'],
  ['Parfümerie Becker - versandkostenfrei ab 39,00 € ... 100 ml Spray verfügbar'],
  ['100 ml ... kostenloser Versand innerhalb Deutschlands ab 80 €'],
  ['100 ml ... completa tu rutina: eau de parfum desde 83,00 €'],
])('reads no price of a threshold or a from-price in %s', snippet => {
  expect(kept([result('one.com', snippet), result('two.com', snippet)])).toEqual([]);
});
it('reads no currency from a letter sign inside a word', () => {
  expect(kept([result('one.be', 'voir 19 résultats ... 100 ml 90 EUR'), b]).map(o => o.price)).toEqual([90, 100]);
});

// Louis Vuitton's pages, as the search tool gave them on 2 December: each page's price is its selected size's, which the text does not name
it.each([
  ['https://fr.louisvuitton.com/fra-fr/produits/parfum-pacific-chill-nvprod7220018v/LP0461', '**LP0461** Personnalisable et rechargeable # Parfum Pacific Chill 440,00 € ## Taille - 100ml - 200ml - 100ml - 200ml ... Disponible exclusivement sur louisvuitton.com'],
  ['https://de.louisvuitton.com/deu-de/produkte/pacific-chill-duft-nvprod7220018v/LP0461', '**LP0461** Personalisier- und nachfüllbar # Pacific Chill Duft 440,00 € ## Größe - 100ML Zerstäuber - 3.4 FL.OZ - 200ML Zerstäuber - 6.8 FL.OZ ... Exklusiv erhältlich auf louisvuitton.de'],
])('reads no size for a price followed by a list of sizes (%s)', (url, snippet) => {
  const lv = { ...ask, sold: { house: 'Louis Vuitton', name: 'Pacific Chill' }, names: (name: string) => name.includes('Pacific Chill') };
  expect(kept([[url, [{ title: 'Parfum Pacific Chill | LOUIS VUITTON', snippet }]]], undefined, lv)).toEqual([]);
});
it('pairs a price with the size right before it, after a list of the sizes', () => {
  const snippet = 'contenancetaille150ml - 50ml 121,00 € ... - 150ml 215,00 €';
  expect(kept([result('one.fr', snippet), result('two.fr', snippet)]).map(o => [o.ml, o.price])).toEqual([[50, 121], [150, 215], [50, 121], [150, 215]]);
});
it('reads each size of a house\'s list at its own price', () => {
  const chanel = { ...ask, sold: { house: 'Chanel', name: 'N°5 Eau Première' }, names: (name: string) => name.includes('EAU PREMIÈRE') };
  const url = 'https://www.chanel.com/lt/fragrance/p/105230/n5-eau-premiere-spray/';
  const snippet = '# N°5 EAU PREMIÈRE SPRAY More details Ref. 105230 91 € ... 35 ml - 35 ml 91 € - 50 ml 131 € ... N°5, the very essence of femininity.';
  expect(kept([[url, [{ title: 'N°5 EAU PREMIÈRE SPRAY - 35 ml - Fragrance - Chanel', snippet }]]], undefined, chanel).map(o => [o.shop, o.ml, o.price])).toEqual([['chanel.com/lt', 35, 91], ['chanel.com/lt', 50, 131]]);
});

// The same pages when the search tool cuts the list after its first size (seen live on 2 December, 13:31 UTC+2)
it.each([
  ['https://fr.louisvuitton.com/fra-fr/produits/parfum-pacific-chill-nvprod7220018v/LP0461', '**LP0461** Personnalisable et rechargeable # Parfum Pacific Chill 440,00 € ## Taille - 100ml ... Disponible exclusivement sur louisvuitton.com'],
  ['https://de.louisvuitton.com/deu-de/produkte/pacific-chill-duft-nvprod7220018v/LP0461', '**LP0461** Personalisier- und nachfüllbar # Pacific Chill Duft 440,00 € ## Größe - 100ML Zerstäuber - 3.4 FL.OZ ...'],
])('reads no size that opens a section after the price (%s)', (url, snippet) => {
  const lv = { ...ask, sold: { house: 'Louis Vuitton', name: 'Pacific Chill' }, names: (name: string) => name.includes('Pacific Chill') };
  expect(kept([[url, [{ title: 'Parfum Pacific Chill | LOUIS VUITTON', snippet }]]], undefined, lv)).toEqual([]);
});
it('still reads a price before its size within a section, and a heading\'s size before its price', () => {
  const zara = { ...ask, sold: { house: 'Zara', name: 'Elegantly Tokyo' }, names: (name: string) => name.includes('ELEGANTLY TOKYO') };
  const url = 'https://www.zara.com/es/en/elegantly-tokyo-edp-30ml--1-01-fl-oz---p20110782.html';
  const snippet = '# ELEGANTLY TOKYO ## EAU DE PARFUM 53.17 EUR/100ml ## Description ... 15.95 EUR 1. / ELEGANTLY TOKYO EDP 30ML (1.01 FL.OZ).';
  expect(kept([[url, [{ title: 'ELEGANTLY TOKYO EDP 30ML (1.01 FL.OZ).', snippet }]]], undefined, zara).map(o => [o.ml, o.price])).toEqual([[30, 15.95]]);
  expect(kept([result('one.com', '## Sauvage 100 ml\n90 EUR'), result('two.com', '## Sauvage 100 ml\n95 EUR')]).map(o => o.price)).toEqual([90, 95]);
});
it('does not read a perfume name\'s "#" as a heading', () => {
  expect(kept([result('one.com', '90 EUR Rule #6 Daring 100 ml'), result('two.com', '95 EUR Rule #6 Daring 100 ml')]).map(o => o.price)).toEqual([90, 95]);
});
