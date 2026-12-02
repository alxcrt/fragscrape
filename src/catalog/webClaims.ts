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

/**
 * The product ids an address carries: path words of five characters or more with a digit
 * in them, that are no size ("100ml"). A retailer that runs one catalogue on several
 * domains gives a product the same id on each (parfum-zentrum.de and parfumsetmoi.fr:
 * `…-100-ml-unisex_z903408/`).
 */
function productIds(url: string): string[] {
  return (new URL(url).pathname.toLowerCase().match(/[a-z0-9]+/g) ?? [])
    .filter(word => word.length >= 5 && /\d/.test(word) && !/^\d+(?:ml|cl|oz)$/.test(word));
}

/** The retailer each shop is: domains that share a product id in their claimed addresses are one */
function retailers(claims: Array<{ shop: string; url: string }>): Map<string, string> {
  const parent = new Map<string, string>();
  const find = (x: string): string => { while (parent.get(x) !== x) x = parent.get(x)!; return x; };
  const join = (x: string, y: string) => { parent.set(find(x), find(y)); };
  const byId = new Map<string, string>();
  for (const { shop, url } of claims) {
    if (!parent.has(shop)) parent.set(shop, shop);
    for (const id of productIds(url)) {
      const seen = byId.get(id);
      if (seen) join(shop, seen); else byId.set(id, shop);
    }
  }
  return new Map([...parent.keys()].map(shop => [shop, find(shop)]));
}

export function claimOffers(claims: SearchClaim[], pages: ClaimPage[], ask: JudgeAsk): Offer[] {
  const unread = new Set(pages.filter(p => p.status === 'unread').map(p => p.url));
  for (const page of pages) if (page.status === 'refused') unread.delete(page.url);
  const sizes = new Map<number, Map<string, Offer | null>>();
  const sources = retailers(claims.flatMap(c => { const shop = getDomain(c.url, { allowPrivateDomains: true }); return shop ? [{ shop, url: c.url }] : []; }));
  for (const claim of claims) {
    if (!unread.has(claim.url) || address(claim.url) !== claim.url) continue;
    if (claim.currency !== marketCurrency(ask.market) || !Number.isFinite(claim.ml) || claim.ml < BOTTLE_ML || !(claim.price > 0 && claim.price < MAX_PRICE)) continue;
    const evidence = claim.evidence.find(e => statesPrice(e.snippet, claim.price) && identity({ names: [e.title], brands: [ask.sold.house] }, claim.url, ask) === null);
    const shop = getDomain(claim.url, { allowPrivateDomains: true });
    if (!evidence || !shop) continue;
    // One retailer counts once, also on several domains: its claims conflict, or are one
    const source = sources.get(shop) ?? shop;
    const shops = sizes.get(claim.ml) ?? new Map<string, Offer | null>();
    const previous = shops.get(source);
    if (!shops.has(source)) shops.set(source, { shop, ml: claim.ml, price: claim.price, currency: claim.currency, link: claim.url, title: evidence.title.slice(0, 200), verified: false });
    else if (previous?.price !== claim.price) shops.set(source, null);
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
