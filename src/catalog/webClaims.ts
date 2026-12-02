import { getDomain } from 'tldts';
import { address, SearchClaim } from './webDiscovery';
import { BOTTLE_ML, MAX_PRICE, Offer } from './prices';
import { marketCurrency } from './markets';
import { identity, JudgeAsk } from './webProducts';

export interface ClaimPage { url: string; status: 'unread' | 'refused' }

function statesPrice(snippet: string, price: number): boolean {
  const numbers = snippet.match(/[-−]?\d+(?:(?:[ \u00a0\u202f]\d{3})+)?(?:[.,]\d+)*/g) ?? [];
  return numbers.some(printed => {
    if (/^[-−]/.test(printed)) return false;
    const compact = printed.replace(/[ \u00a0\u202f]/g, '');
    const decimal = compact.match(/[.,](\d{1,2})$/);
    const whole = decimal ? compact.slice(0, -decimal[0].length) : compact;
    if (!/^\d+$/.test(whole) && !/^\d{1,3}(?:[.,]\d{3})+$/.test(whole)) return false;
    return Number(`${whole.replace(/[.,]/g, '')}${decimal ? `.${decimal[1]}` : ''}`) === price;
  });
}

export function claimOffers(claims: SearchClaim[], pages: ClaimPage[], ask: JudgeAsk): Offer[] {
  const unread = new Set(pages.filter(p => p.status === 'unread').map(p => p.url));
  for (const page of pages) if (page.status === 'refused') unread.delete(page.url);
  const sizes = new Map<number, Map<string, Offer | null>>();
  for (const claim of claims) {
    if (!unread.has(claim.url) || address(claim.url) !== claim.url) continue;
    if (claim.currency !== marketCurrency(ask.market) || !Number.isFinite(claim.ml) || claim.ml < BOTTLE_ML || !(claim.price > 0 && claim.price < MAX_PRICE)) continue;
    const evidence = claim.evidence.find(e => statesPrice(e.snippet, claim.price) && identity({ names: [e.title], brands: [ask.sold.house] }, claim.url, ask) === null);
    const shop = getDomain(claim.url, { allowPrivateDomains: true });
    if (!evidence || !shop) continue;
    const shops = sizes.get(claim.ml) ?? new Map<string, Offer | null>();
    const previous = shops.get(shop);
    if (!shops.has(shop)) shops.set(shop, { shop, ml: claim.ml, price: claim.price, currency: claim.currency, link: claim.url, title: evidence.title.slice(0, 200), verified: false });
    else if (previous?.price !== claim.price) shops.set(shop, null);
    sizes.set(claim.ml, shops);
  }
  const kept: Offer[] = [];
  for (const shops of sizes.values()) {
    const offers = [...shops.values()].filter((o): o is Offer => o !== null).sort((a, b) => a.price - b.price);
    if (offers.length < 2) continue;
    const middle = Math.floor(offers.length / 2);
    const median = offers.length % 2 ? offers[middle].price : (offers[middle - 1].price + offers[middle].price) / 2;
    const agreed = offers.filter(o => Math.abs(o.price - median) <= median * 0.15);
    if (agreed.length >= 2) kept.push(...agreed);
  }
  return kept.sort((a, b) => a.shop.localeCompare(b.shop) || a.ml - b.ml || a.price - b.price);
}
