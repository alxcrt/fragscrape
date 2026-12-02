import { snippetOffers, SnippetPage } from '../../src/catalog/webSnippets';
import type { SearchEvidence } from '../../src/catalog/webDiscovery';
import { JudgeAsk } from '../../src/catalog/webProducts';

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
  expect(kept([result('one.com', '100 ml $90'), result('two.com', '100 ml 95 USD')], undefined, { ...ask, market: 'us' }).map(o => o.currency)).toEqual(['USD', 'USD']);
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

it.each(['recommended retail price', 'list price', 'original price', 'prix de vente conseillé', 'gratisversand ab', 'free shipping over'])('does not read %s as the bottle price', marker => {
  expect(kept([result('one.com', `100 ml ${marker} 129 EUR now 90 EUR`), b]).map(o => o.price)).toEqual([90, 100]);
});

it('does not round a fractional-cent agreement limit upward', () => {
  expect(kept([result('one.com', '100 ml 89.99 EUR'), result('two.com', '100 ml 103.49 EUR')])).toEqual([]);
});
