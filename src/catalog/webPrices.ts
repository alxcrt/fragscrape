import { WebAsk, discover } from './webDiscovery';
import { readPages } from './webPages';
import { JudgeAsk, judgeProducts, readProducts } from './webProducts';
import { Offer } from './prices';
import { claimOffers, ClaimPage } from './webClaims';

export { open, waitFor, PER_TEN_MINUTES, said, finder, SearchFailed } from './webDiscovery';
export type { WebAsk } from './webDiscovery';
interface SearchReport { searches?: number; tokens?: number; discovered: number; answered: number; unread: number; refused: number }
export type SearchReading =
  | { status: 'found'; offers: [Offer, ...Offer[]]; report: SearchReport }
  | { status: 'none' | 'unread'; report: SearchReport };

export async function search(ask: WebAsk & Pick<JudgeAsk, 'names' | 'knowsHouse'>): Promise<SearchReading> {
  const discovered = await discover({ sold: ask.sold, market: ask.market });
  const pages = await readPages(discovered.addresses);
  const report: SearchReport = { searches: discovered.searches, tokens: discovered.tokens, discovered: discovered.addresses.length, answered: 0, unread: discovered.truncated ? 1 : 0, refused: 0 };
  const offers: Offer[] = [];
  const claimPages: ClaimPage[] = [];
  for (const [i, page] of pages.entries()) {
    claimPages.push({ url: discovered.addresses[i], status: page.status === 'unread' ? 'unread' : 'refused' });
    if (page.status === 'unread') { report.unread++; continue; }
    // The shop says the page is gone: its answer, and the model's word for that page does not count
    if (page.status === 'gone') { claimPages.push({ url: page.address, status: 'refused' }); report.refused++; continue; }
    claimPages.push({ url: page.address, status: 'refused' });
    report.answered++;
    const judged = judgeProducts(readProducts(page.html), page.address, { ...ask, at: Date.now() });
    report.refused += judged.refused.length;
    if (judged.unresolved) report.unread++;
    offers.push(...judged.offers);
  }
  offers.sort((a, b) => a.shop.localeCompare(b.shop) || a.ml - b.ml || a.price - b.price || (a.link ?? '').localeCompare(b.link ?? ''));
  if (offers.length) return { status: 'found', offers: [offers[0], ...offers.slice(1, 40)], report };
  const claims = claimOffers(discovered.offers, claimPages, { ...ask, at: Date.now() });
  if (claims.length) return { status: 'found', offers: [claims[0], ...claims.slice(1)], report };
  return { status: report.unread ? 'unread' : 'none', report };
}
