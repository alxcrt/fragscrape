import { getDomainWithoutSuffix } from 'tldts';
import { convert, Offer, Rates } from './prices';
import { Market, marketCurrency } from './markets';

export function houseShop(url: string, house: string): boolean {
  const name = getDomainWithoutSuffix(new URL(url).hostname, { allowPrivateDomains: true });
  const compact = house.normalize('NFKD').replace(/\p{M}/gu, '').toLowerCase().replace(/[^a-z0-9]/g, '');
  return !!name && (compact === name || (/^[a-z]{6,}$/.test(name) && compact.endsWith(name)));
}

export function marketOffers<T extends { currency: string }>(offers: T[], market: Market, table: Rates | null): T[] {
  const currency = marketCurrency(market);
  const local = offers.filter(o => o.currency === currency);
  return local.length ? local : offers.filter(o => convert(1, o.currency, currency, table) !== null);
}

export function housePrices(offers: Offer[], house: string, market: Market, table: Rates | null): Offer[] {
  const kept = offers.filter(o => !o.link || !houseShop(o.link, house));
  const sizes = new Map<number, Offer[]>();
  for (const offer of offers) if (offer.link && houseShop(offer.link, house)) {
    const group = sizes.get(offer.ml) ?? [];
    if (!group.some(o => o.link === offer.link && o.price === offer.price && o.currency === offer.currency)) group.push(offer);
    sizes.set(offer.ml, group);
  }
  const currency = marketCurrency(market);
  for (const group of sizes.values()) {
    const amount = (offer: Offer) => convert(offer.price, offer.currency, currency, table)!;
    const consistent = group.filter(o => !group.some(other => other.link === o.link && Math.round(amount(other) * 100) !== Math.round(amount(o) * 100)));
    if (!consistent.length) continue;
    const sorted = consistent.map(offer => ({ offer, price: amount(offer) }))
      .sort((a, b) => a.price - b.price || (a.offer.link ?? '').localeCompare(b.offer.link ?? ''));
    const middle = sorted.length >> 1;
    const chosen = sorted[middle];
    const price = sorted.length % 2 ? chosen.price : (sorted[middle - 1].price + chosen.price) / 2;
    kept.push({ ...chosen.offer, price: convert(price, currency, chosen.offer.currency, table)! });
  }
  return kept;
}
