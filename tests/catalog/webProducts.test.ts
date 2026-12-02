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
  expect(readProducts(html(product({ offers: offer({ availability: undefined, priceCurrency: 'RON', itemCondition: 'https://schema.org/UsedCondition', priceValidUntil: '2026-12-01' }) })))[0].offers[0]).toMatchObject({ availability: null, condition: 'UsedCondition', validUntil: '2026-12-01', price: { currency: 'RON' } });
});
it('does not read listing items, including graph references', () => {
  const p = { '@id': '#p', ...product() };
  expect(readProducts(html({ '@graph': [{ '@type': 'ItemList', itemListElement: [{ item: { '@id': '#p' } }] }, p] }))).toEqual([]);
});
it('refuses pack sizes', () => {
  expect(readProducts(html(product({ name: 'Dior Sauvage 3 x 20 ml' })))[0].offers[0].size).toBeNull();
});
