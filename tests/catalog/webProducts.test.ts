import { readProducts } from '../../src/catalog/webProducts';

const html = (value: unknown) => `<script type="application/ld+json">${JSON.stringify(value)}</script>`;
const offer = (extra = {}) => ({ '@type': 'Offer', price: '89.90', priceCurrency: 'EUR', availability: 'https://schema.org/InStock', ...extra });
const product = (extra = {}) => ({ '@type': 'Product', name: 'Dior Sauvage Eau de Toilette 100 ml', brand: { name: 'Dior' }, offers: offer(), ...extra });

it('reads a name-sized bottle with its own price, currency and stock', () => {
  expect(readProducts(html(product()))[0].offers[0]).toMatchObject({ size: 100, price: { amount: 89.9, currency: 'EUR' }, availability: 'InStock' });
});
it('keeps variants on separate paths and reads underscore sizes', () => {
  const records = readProducts(html(product({ '@type': 'ProductGroup', offers: undefined, hasVariant: [product({ size: '50_00_ml' }), product({ size: '100_00_ml', offers: offer({ price: 120 }) })] })));
  expect(records[0].offers.map(o => [o.size, o.price?.amount])).toEqual([[50, 89.9], [100, 120]]);
});
it('does not project a group size or a name size across multiple offers', () => {
  expect(readProducts(html(product({ offers: [offer(), offer({ price: 120 })] })))[0].offers.map(o => o.size)).toEqual([null, null]);
});
it('resolves graph references without treating variants as extra products', () => {
  const p = product({ offers: { '@id': '#offer' } });
  expect(readProducts(html({ '@graph': [p, { '@id': '#offer', ...offer() }] }))[0].offers[0].price?.amount).toBe(89.9);
});
it('reads scoped microdata', () => {
  const page = '<div itemscope itemtype="https://schema.org/Product"><b itemprop="name">Dior Sauvage 100 ml</b><span itemprop="brand">Dior</span><div itemprop="offers" itemscope itemtype="https://schema.org/Offer"><meta itemprop="price" content="88"><meta itemprop="priceCurrency" content="EUR"><link itemprop="availability" href="https://schema.org/OutOfStock"></div></div>';
  expect(readProducts(page)[0].offers[0]).toMatchObject({ size: 100, price: { amount: 88 }, availability: 'OutOfStock' });
});
it.each([
  ['AggregateOffer', { '@type': 'AggregateOffer', price: 80, lowPrice: 80, highPrice: 80 }],
  ['unit price', { price: undefined, priceSpecification: { price: 800, referenceQuantity: { value: 1 } } }],
  ['unknown price type', { price: undefined, priceSpecification: { price: 80, priceType: 'MemberPrice' } }],
  ['two active specifications', { price: undefined, priceSpecification: [{ price: 80 }, { price: 90 }] }],
])('gives no single price for %s', (_name, extra) => {
  expect(readProducts(html(product({ offers: offer(extra) })))[0].offers[0].price).toBeNull();
});
it('uses a single sale specification beside a list price', () => {
  expect(readProducts(html(product({ offers: offer({ price: undefined, priceSpecification: [{ price: 100, priceType: 'https://schema.org/ListPrice' }, { price: '79.90', priceCurrency: 'EUR', priceType: 'https://schema.org/SalePrice' }] }) })))[0].offers[0].price?.amount).toBe(79.9);
});
it('keeps missing stock, other currency, condition and expiry as stated', () => {
  expect(readProducts(html(product({ offers: offer({ availability: undefined, priceCurrency: 'RON', itemCondition: 'https://schema.org/UsedCondition', priceValidUntil: '2026-12-01' }) })))[0].offers[0]).toMatchObject({ availability: null, conditions: ['UsedCondition'], validUntil: ['2026-12-01'], price: { currency: 'RON' } });
});
it('does not read listing items, including graph references', () => {
  const p = { '@id': '#p', ...product() };
  expect(readProducts(html({ '@graph': [{ '@type': 'ItemList', itemListElement: [{ item: { '@id': '#p' } }] }, p] }))).toEqual([]);
});
it('refuses pack sizes', () => {
  expect(readProducts(html(product({ name: 'Dior Sauvage 3 x 20 ml' })))[0].offers[0].size).toBeNull();
});

import { judgeProducts } from '../../src/catalog/webProducts';
const ask = { sold: { house: 'Dior', name: 'Sauvage', version: 'Eau de Toilette' }, market: 'eu' as const, names: (s: string) => s.includes('Sauvage') && !s.includes('Elixir'), knowsHouse: (s: string) => s === 'Chanel', at: Date.parse('2026-12-02T12:00:00Z') };
const judged = (extra = {}, p = {}) => judgeProducts(readProducts(html(product({ offers: offer(extra), ...p }))), 'https://shop.example/sauvage', ask);
it('keeps only a bottle of the named perfume', () => expect(judged().offers).toMatchObject([{ ml: 100, price: 89.9, shop: 'shop.example' }]));
it('refuses another known house even when the name claims this one', () => expect(judged({}, { brand: 'Chanel' }).offers).toEqual([]));
it('requires the house in the name when the brand is unknown or absent', () => {
  expect(judged({}, { brand: 'My shop' }).offers).toHaveLength(1);
  expect(judged({}, { brand: 'My shop', name: 'Sauvage 100 ml' }).offers).toEqual([]);
});
it('requires the catalog matcher to name this perfume first', () => expect(judged({}, { name: 'Dior Sauvage Elixir 100 ml' }).offers).toEqual([]));
it('uses the own-bottle rules on each path in isolation', () => expect(judged({}, { name: 'Dior Sauvage Eau de Toilette tester 100 ml' }).offers).toEqual([]));
it('requires a concentration or no unexplained identity words', () => expect(judged({}, { name: 'Dior Sauvage Hydrating Shampoo 100 ml' }).offers).toEqual([]));
it.each([
  ['price', { price: undefined }], ['currency', { priceCurrency: 'RON' }], ['stock', { availability: undefined }], ['sold out', { availability: 'https://schema.org/OutOfStock' }], ['used', { itemCondition: 'https://schema.org/UsedCondition' }], ['expiry', { priceValidUntil: '2026-12-01' }],
])('refuses %s', (_rule, extra) => expect(judged(extra).offers).toEqual([]));
it('refuses unknown or multiple sizes and sizes below the bottle floor', () => {
  for (const name of ['Dior Sauvage', 'Dior Sauvage 3 x 20 ml', 'Dior Sauvage 5 ml']) expect(judged({}, { name }).offers).toEqual([]);
});
it('keeps an offer valid through the end of its stated day', () => expect(judged({ priceValidUntil: '2026-12-02' }).offers).toHaveLength(1));
it('discards a sold-out path before testing for conflicting prices', () => {
  const p = product({ offers: [offer({ size: '100 ml' }), offer({ size: '100 ml', price: 99, availability: 'https://schema.org/OutOfStock' })] });
  expect(judgeProducts(readProducts(html(p)), 'https://shop.example/sauvage', ask)).toMatchObject({ offers: [{ price: 89.9 }], unresolved: false });
});
it('keeps an orderable sibling while another size is sold out', () => {
  const p = product({ offers: [offer({ size: '50 ml' }), offer({ size: '100 ml', price: 99, availability: 'https://schema.org/OutOfStock' })] });
  expect(judgeProducts(readProducts(html(p)), 'https://shop.example/sauvage', ask).offers.map(o => o.ml)).toEqual([50]);
});
it('retains a group when an embedded variant repeats its id', () => {
  const p = product({ '@type': 'ProductGroup', '@id': '#bottle', offers: undefined, hasVariant: [product({ '@id': '#bottle', size: '100 ml', offers: offer({ priceValidUntil: '2026-12-01' }) })] });
  expect(judgeProducts(readProducts(html(p)), 'https://shop.example/sauvage', ask).refused).toContain('expired');
});
it.each([{ validForMemberTier: '#loyalty' }, { eligibleCustomerType: 'Member' }, { referenceQuantity: { value: 100, unitCode: 'MLT' } }])('refuses constrained prices %j', constraint => {
  expect(judged(constraint).offers).toEqual([]);
});
it('does not partially read a document beyond its node bound', () => {
  const page = { '@graph': [product(), ...Array.from({ length: 2001 }, () => ({ '@type': 'Thing' }))] };
  expect(readProducts(html(page))).toEqual([]);
});
it.each(['1.029,90', '1,029.90'])('reads a grouped decimal price %s', price => {
  expect(judged({ price }).offers[0].price).toBe(1029.9);
});
it('does not make a negative observation from an unsupported availability or date', () => {
  expect(judged({ availability: 'Maybe' }).unresolved).toBe(true);
  expect(judged({ priceValidUntil: '2027-02-31' }).unresolved).toBe(true);
});
it('checks each explicitly stated brand on the path', () => {
  expect(judged({}, { brand: ['Dior', 'Chanel'] }).offers).toEqual([]);
});

it.each(['UsedCondition', 'RefurbishedCondition', 'DamagedCondition'])('refuses product-level %s even with a new offer', condition => {
  expect(judged({ itemCondition: 'NewCondition' }, { itemCondition: `https://schema.org/${condition}` }).offers).toEqual([]);
});
it('retains non-new conditions from a variant parent', () => {
  expect(judged({}, { '@type': 'ProductGroup', itemCondition: 'UsedCondition', offers: undefined, hasVariant: [product()] }).offers).toEqual([]);
});
it.each([
  { price: undefined, priceSpecification: { price: 90, validThrough: '2020-01-01T00:00:00Z' } },
  { validFrom: '2027-01-01T00:00:00Z' },
  { price: undefined, priceSpecification: { price: 90, validFrom: '2027-01-01T00:00:00Z' } },
])('refuses expired or future price paths %j', constraint => expect(judged(constraint).offers).toEqual([]));
it('keeps current prices when expired and future offers quote a different amount', () => {
  const p = product({ offers: [offer({ size: '100 ml', price: 90 }), offer({ size: '100 ml', price: 120, priceValidUntil: '2020-01-01' }), offer({ size: '100 ml', price: 150, validFrom: '2027-01-01' })] });
  expect(judgeProducts(readProducts(html(p)), 'https://shop.example/sauvage', ask).offers).toMatchObject([{ price: 90 }]);
});
it('refuses conflicting current prices after filtering invalid paths', () => {
  expect(judged({}, { offers: [offer({ size: '100 ml', price: 90 }), offer({ size: '100 ml', price: 120 })] })).toMatchObject({ offers: [], unresolved: true });
});

const withRates = { ...ask, table: { day: '2026-12-01', perEuro: { EUR: 1, GBP: 0.8, USD: 1.2 } } };
it('keeps an orderable record in a convertible currency', () => {
  expect(judgeProducts(readProducts(html(product({ offers: offer({ price: 80, priceCurrency: 'GBP' }) }))), 'https://dior.co.uk/sauvage', withRates).offers).toMatchObject([{ price: 80, currency: 'GBP' }]);
});
it('prefers a valid EUR record over a foreign record for the size', () => {
  const p = product({ offers: [offer({ size: '100 ml', price: 80, priceCurrency: 'GBP' }), offer({ size: '100 ml', price: 100 })] });
  expect(judgeProducts(readProducts(html(p)), 'https://dior.com/sauvage', withRates).offers).toMatchObject([{ price: 100, currency: 'EUR' }]);
});
it('compares record conflicts at the rate of the day', () => {
  const p = product({ offers: [offer({ size: '100 ml', price: 80, priceCurrency: 'GBP' }), offer({ size: '100 ml', price: 120, priceCurrency: 'USD' })] });
  expect(judgeProducts(readProducts(html(p)), 'https://shop.example/sauvage', withRates).offers).toHaveLength(1);
});
