import { WebAsk, discover } from './webDiscovery';
import { readPages } from './webPages';
import { JudgeAsk, judgeProducts, readProducts } from './webProducts';
import { Offer, rates } from './prices';
import { housePrices, marketOffers } from './webOffers';
import { snippetOffers, SnippetPage } from './webSnippets';

export { open, waitFor, PER_TEN_MINUTES, said, finder, SearchFailed } from './webDiscovery';
export type { WebAsk } from './webDiscovery';
interface SearchReport { searches?: number; tokens?: number; discovered: number; answered: number; unread: number; refused: number }
export type SearchReading =
  | { status: 'found'; offers: [Offer, ...Offer[]]; report: SearchReport }
  | { status: 'none' | 'unread'; report: SearchReport };

export async function search(ask: WebAsk & Pick<JudgeAsk, 'names' | 'knowsHouse'>): Promise<SearchReading> {
  const table = rates();
  const discovered = await discover({ sold: ask.sold, market: ask.market });
  const pages = await readPages(discovered.addresses);
  const query = { ...ask, table, at: Date.now() };
  const report: SearchReport = { searches: discovered.searches, tokens: discovered.tokens, discovered: discovered.addresses.length, answered: 0, unread: discovered.truncated ? 1 : 0, refused: 0 };
  const offers: Offer[] = [];
  const snippetPages: SnippetPage[] = [];
  for (const [i, page] of pages.entries()) {
    snippetPages.push({ url: discovered.addresses[i], status: page.status === 'unread' ? 'unread' : 'refused' });
    if (page.status === 'unread') { report.unread++; continue; }
    if (page.status === 'gone') { snippetPages.push({ url: page.address, status: 'refused' }); report.refused++; continue; }
    snippetPages.push({ url: page.address, status: 'refused' });
    report.answered++;
    const judged = judgeProducts(readProducts(page.html), page.address, query);
    report.refused += judged.refused.length;
    if (judged.unresolved) report.unread++;
    offers.push(...judged.offers);
  }
  const snippets = snippetOffers(discovered.pages, snippetPages, query);
  const preferred = marketOffers([...offers, ...snippets], ask.market, query.table);
  const records = preferred.filter(o => o.verified !== false);
  const selected = housePrices(records.length ? records : preferred, ask.sold.house, ask.market, query.table)
    .sort((a, b) => a.shop.localeCompare(b.shop) || a.ml - b.ml || a.price - b.price || a.currency.localeCompare(b.currency) || (a.link ?? '').localeCompare(b.link ?? ''));
  const seen = new Set<string>();
  const distinct = selected.filter((offer) => { const key = `${offer.shop} ${offer.ml} ${offer.price} ${offer.currency}`; return !seen.has(key) && !!seen.add(key); });
  if (distinct.length) return { status: 'found', offers: [distinct[0], ...distinct.slice(1, 40)], report };
  return { status: report.unread ? 'unread' : 'none', report };
}
