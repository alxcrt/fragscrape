import { getDomainWithoutSuffix } from 'tldts';
import { convert, Offer, Rates } from './prices';
import { Market, marketCurrency } from './markets';

export function houseShop(url: string, house: string): boolean {
  const name = getDomainWithoutSuffix(new URL(url).hostname, { allowPrivateDomains: true });
  const compact = house.normalize('NFKD').replace(/\p{M}/gu, '').toLowerCase().replace(/[^a-z0-9]/g, '');
  return !!name && (compact === name || (/^[a-z]{6,}$/.test(name) && compact.endsWith(name)));
}

const regions = new Intl.DisplayNames(['en'], { type: 'region', fallback: 'none' });
const languages = new Intl.DisplayNames(['en'], { type: 'language', fallback: 'none' });
const region = (code: string): boolean => /^[a-z]{2}$/.test(code) && regions.of(code.toUpperCase()) !== undefined;
const language = (code: string): boolean => /^[a-z]{2,3}$/.test(code) && languages.of(code) !== undefined;

/**
 * The shop an offer is from: its host, and the country storefront when the address starts
 * with one ("lush.com/de" for lush.com/de/de/p/…, "dior.com/fr_fr", "louisvuitton.com/fra-fr").
 * One host's country storefronts ask their own prices; each is a shop of its own.
 */
export function storefront(url: string): string {
  const at = new URL(url);
  const host = at.hostname.replace(/^www\./, '');
  const first = at.pathname.split('/')[1]?.toLowerCase() ?? '';
  const [lead, country, ...rest] = first.split(/[-_]/);
  const local = !rest.length && (country === undefined
    ? /^[a-z]{2}$/.test(lead) && (region(lead) || language(lead))
    : language(lead) && region(country));
  return local ? `${host}/${first}` : host;
}

export function marketOffers<T extends { currency: string }>(offers: T[], market: Market, table: Rates | null): T[] {
  const currency = marketCurrency(market);
  const local = offers.filter(o => o.currency === currency);
  return local.length ? local : offers.filter(o => convert(1, o.currency, currency, table) !== null);
}

/**
 * One offer per host, size and price: a shop's storefronts asking the same are one offer
 * (the first, in the order given), and storefronts asking different prices are each kept.
 */
export function distinctOffers(offers: Offer[]): Offer[] {
  const seen = new Set<string>();
  return offers.filter((offer) => {
    const key = `${offer.link ? new URL(offer.link).hostname.replace(/^www\./, '') : offer.shop} ${offer.ml} ${offer.price} ${offer.currency}`;
    return !seen.has(key) && !!seen.add(key);
  });
}
