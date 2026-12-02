/**
 * Web prices for perfumes no shop list carries. The model nominates search-result
 * addresses. Only fetched schema.org product paths supply offer facts. The catalog
 * matcher and own-bottle rules decide identity. An unresolved reading is never none.
 */
import { WebAsk, discover } from './webDiscovery';
import { readPages } from './webPages';
import { JudgeAsk, judgeProducts, readProducts } from './webProducts';
import { Offer } from './prices';

export { open, waitFor, PER_TEN_MINUTES, said, finder, pace, SearchFailed } from './webDiscovery';
export type { WebAsk } from './webDiscovery';
export interface SearchReport { searches?: number; tokens?: number; discovered: number; answered: number; unread: number; refused: number }
export type SearchReading =
  | { status: 'found'; offers: [Offer, ...Offer[]]; report: SearchReport }
  | { status: 'none' | 'unread'; report: SearchReport };

export async function search(ask: WebAsk & Pick<JudgeAsk, 'names' | 'knowsHouse'>): Promise<SearchReading> {
  const discovered = await discover({ sold: ask.sold, market: ask.market });
  const pages = await readPages(discovered.addresses);
  const report: SearchReport = { searches: discovered.searches, tokens: discovered.tokens, discovered: discovered.addresses.length, answered: 0, unread: discovered.truncated ? 1 : 0, refused: 0 };
  const offers: Offer[] = [];
  for (const page of pages) {
    if (page.status === 'unread') { report.unread++; continue; }
    report.answered++;
    const judged = judgeProducts(readProducts(page.html), page.address, { ...ask, at: Date.now() });
    report.refused += judged.refused.length;
    if (judged.unresolved) report.unread++;
    offers.push(...judged.offers);
  }
  offers.sort((a, b) => a.shop.localeCompare(b.shop) || a.ml - b.ml || a.price - b.price || (a.link ?? '').localeCompare(b.link ?? ''));
  if (offers.length) return { status: 'found', offers: [offers[0], ...offers.slice(1, 40)], report };
  return { status: report.unread ? 'unread' : 'none', report };
}
