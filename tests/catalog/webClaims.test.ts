import { claimOffers, ClaimPage } from '../../src/catalog/webClaims';
import type { SearchClaim } from '../../src/catalog/webDiscovery';
import { JudgeAsk } from '../../src/catalog/webProducts';

const ask: JudgeAsk = {
  sold: { house: 'Dior', name: 'Sauvage', version: 'Eau de Parfum' }, market: 'eu', at: 0,
  names: text => /Dior Sauvage/.test(text) && !/Elixir|Other/.test(text), knowsHouse: () => false,
};
const claim = (host: string, price = 90, ml = 100, snippet = `${ml} ml ${price} EUR`): SearchClaim => ({
  url: `https://${host}/sauvage`, ml, price, currency: 'EUR', evidence: [{ title: 'Sauvage Eau de Parfum', snippet }],
});
const a = claim('shop-a.com'), b = claim('shop-b.co.uk', 100);
const pages = (...claims: SearchClaim[]): ClaimPage[] => claims.map(c => ({ url: c.url, status: 'unread' }));
const kept = (claims: SearchClaim[], read = pages(...claims)) => claimOffers(claims, read, ask);

it('keeps two unread shops within fifteen percent of the median, with search verification false', () => {
  expect(kept([a, b])).toEqual([
    expect.objectContaining({ shop: 'shop-a.com', ml: 100, price: 90, verified: false, link: a.url }),
    expect.objectContaining({ shop: 'shop-b.co.uk', ml: 100, price: 100, verified: false, link: b.url }),
  ]);
});
it('never uses a claim for a page that answered and was refused, even beside unread pages', () => {
  expect(kept([a, b], [{ url: a.url, status: 'refused' }, { url: b.url, status: 'unread' }])).toEqual([]);
});
it('never uses a claim for a page that was not attempted', () => {
  expect(kept([a, b], pages(a))).toEqual([]);
});
it('does not count country pages or subdomains of one registrable shop as two shops', () => {
  const one = claim('www.shop.co.uk'), two = { ...claim('de.shop.co.uk'), url: 'https://de.shop.co.uk/de/sauvage' };
  expect(kept([one, two])).toEqual([]);
});
it('one shop alone is no agreement', () => { expect(kept([a])).toEqual([]); });
it('requires agreement separately for each bottle size', () => { expect(kept([a, { ...b, ml: 50 }])).toEqual([]); });
it('includes the fifteen-percent boundary and excludes figures just beyond it', () => {
  expect(kept([claim('low.com', 85), claim('middle.com', 100), claim('high.com', 115)])).toHaveLength(3);
  expect(kept([claim('low.com', 85), claim('middle.com', 100), claim('high.com', 115.01)])).toHaveLength(2);
});
it('removes outliers beyond fifteen percent of the median', () => {
  expect(kept([a, b, claim('expensive.com', 200)])).toHaveLength(2);
});
it('does not use a group when no two shops agree with its median', () => { expect(kept([a, claim('costly.com', 200)])).toEqual([]); });
it('does not let repeated pages shift the median or multiply a shop', () => {
  const duplicates = Array.from({ length: 10 }, (_, n) => ({ ...a, url: `${a.url}/${n}` }));
  expect(kept([...duplicates, b, claim('outlier.com', 200)])).toHaveLength(2);
});
it('excludes a shop whose claims conflict for the same size', () => {
  expect(kept([a, { ...claim('shop-a.com', 98), url: `${a.url}/de` }, b])).toEqual([]);
});
it.each([
  ['another currency', { currency: 'USD' }], ['small bottle', { ml: 14 }], ['zero price', { price: 0 }],
  ['negative price', { price: -2 }], ['price ceiling', { price: 100000 }], ['infinite price', { price: Infinity }], ['invalid size', { ml: NaN }],
])('rejects %s', (_why, change) => { expect(kept([{ ...a, ...change }, b])).toEqual([]); });
it('rejects a figure absent from that address\'s own snippet', () => {
  expect(kept([{ ...a, evidence: [{ title: a.evidence[0].title, snippet: '100 ml 95 EUR' }] }, b])).toEqual([]);
});
it.each(['190 EUR', '90.99 EUR', '190,00 EUR', '-90 EUR', '−90 EUR'])('does not find the claimed number inside %s', snippet => {
  expect(kept([{ ...a, evidence: [{ title: a.evidence[0].title, snippet }] }, b])).toEqual([]);
});
it.each(['90,00 €', 'EUR 90.00', '90 €'])('reads the number as shops write it in %s', snippet => {
  expect(kept([{ ...a, evidence: [{ title: a.evidence[0].title, snippet }] }, b])).toHaveLength(2);
});
it.each(['1.090,50 €', '€1,090.50', '1 090,50 EUR', '1\u202f090,50 €'])('reads grouped numbers in %s', snippet => {
  expect(kept([claim('one.com', 1090.5, 100, snippet), claim('two.com', 1100)])).toHaveLength(2);
});
it('rejects a title naming another perfume even when the url names this one', () => {
  expect(kept([{ ...a, evidence: [{ title: 'Dior Other Eau de Parfum', snippet: '90 EUR' }] }, b])).toEqual([]);
});
it.each(['Sauvage Elixir', 'Sauvage Eau de Toilette', 'Sauvage Eau de Parfum refill'])('applies own-bottle identity to %s', title => {
  expect(kept([{ ...a, evidence: [{ title, snippet: '90 EUR' }] }, b])).toEqual([]);
});
it('does not take a matching title from one result and the price from another result', () => {
  expect(kept([{ ...a, evidence: [{ title: 'Sauvage Eau de Parfum', snippet: '95 EUR' }, { title: 'Dior Other Eau de Parfum', snippet: '90 EUR' }] }, b])).toEqual([]);
});
it.each(['ebay.de', 'www.idealo.de', 'amazon.co.uk'])('rejects marketplace and comparison host %s', host => {
  expect(kept([claim(host), b])).toEqual([]);
});
it('counts two domains that carry one product id in their addresses as one retailer', () => {
  // As found for Maison Alhambra Gray Ash on 2 December 2026: one shop's catalogue on two domains
  const one = { ...claim('parfum-zentrum.de', 20.29), url: 'https://www.parfum-zentrum.de/maison-alhambra-gray-ash-eau-de-parfum-100-ml-unisex_z903408/' };
  const two = { ...claim('parfumsetmoi.fr', 25.95), url: 'https://www.parfumsetmoi.fr/maison-alhambra-gray-ash-eau-de-parfum-unisexe-100-ml_z903408/' };
  expect(kept([one, two])).toEqual([]);
  // Its two prices conflict, so it counts for nothing beside a third shop either
  expect(kept([one, two, claim('third.example', 23)])).toEqual([]);
  // A size written into both addresses is no product id: two shops stay two
  expect(kept([{ ...a, url: 'https://shop-a.com/sauvage-100ml' }, { ...b, url: 'https://shop-b.co.uk/sauvage-100ml' }])).toHaveLength(2);
});
