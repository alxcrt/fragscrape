import { getDomainWithoutSuffix } from 'tldts';
import { z } from 'zod';
import config from '../config/config';
import logger from '../utils/logger';
import { Market, marketSearch } from './markets';
import { Sold } from './prices';
import { Pace, SourceBusyError } from './upstream';

const MINUTE = 60;
const HOUR = 60 * MINUTE;
const DAY = 24 * HOUR;

export interface SearchEvidence { title: string; snippet: string }
/** Pages read of one search at most, and of one retailer: the allowance goes to more shops, not one shop's country pages */
const MOST_PAGES = 12;
const PAGES_PER_RETAILER = 2;

/**
 * Which nominated pages are read, in the order nominated: at most two of one retailer
 * (its domains by their registrable name: dior.com/de_de and dior.com/fr_fr, notino.de
 * and notino.fr are one), and at most twelve in all. `truncated` says that pages were cut
 * by the second rule only: that is a search not read in full.
 */
export function choosePages(nominated: readonly string[]): { addresses: string[]; truncated: boolean } {
  const perRetailer = new Map<string, number>();
  const kept = nominated.filter((at) => {
    const retailer = getDomainWithoutSuffix(new URL(at).hostname, { allowPrivateDomains: true }) ?? new URL(at).hostname;
    const seen = perRetailer.get(retailer) ?? 0;
    perRetailer.set(retailer, seen + 1);
    return seen < PAGES_PER_RETAILER;
  });
  return { addresses: kept.slice(0, MOST_PAGES), truncated: kept.length > MOST_PAGES };
}

export interface Searched { addresses: string[]; pages: Map<string, SearchEvidence[]>; searches?: number; tokens?: number; truncated?: boolean }
export interface WebAsk { sold: Sold; market: Market }

/** Whether prices are looked for on the web at all: only with a key for the gateway */
export const open = (): boolean => config.priceSearch.key !== undefined;

/**
 * How often a search is made. Each costs money and is only ever background work, so the
 * windows are small and the same for both shares: a shelf of perfumes no list carries is
 * worked off over hours.
 */
export const PER_TEN_MINUTES = 6;
export const pace = new Pace('price-search', [[10 * MINUTE, PER_TEN_MINUTES, PER_TEN_MINUTES], [HOUR, 20, 20], [DAY, 60, 60]]);
/** After the gateway or the search tool refused or could not be reached: no search for ten minutes, doubling up to six hours */
const REST_MS = 10 * MINUTE * 1000;
const REST_MAX_MS = 6 * HOUR * 1000;
/** For how many more seconds no search can be made: it rests, or its budget is used up (0: one can be made now) */
export const waitFor = (): number => Math.max(pace.pausedFor(), pace.freeIn('background'));

// ---------- the search ----------

const RESULTS = 10;
const TOKENS_PER_PAGE = 600;
/**
 * A bound on the requests one search may take. As tried (the contract test runs the real
 * SDK against a stand-in for the network), the gateway makes the model's searches inside
 * one request, and the SDK takes no second step for a tool the provider runs; the bound
 * is for the day that changes.
 */
const STEPS = 4;
const TIME_LIMIT_MS = 90 * 1000;

const NOMINATED = z.object({
  pages: z.array(z.string().describe('An exact search-result address of a shop or house product page')),
});
export const question = (sold: Sold, shops: string): string => `Find product pages where ${shops} sell a new bottle of the perfume "${[sold.house, sold.name, sold.version].filter(Boolean).join(' ')}".
Make at most two searches. Then nominate the exact addresses of search results that are shops' or the house's own product pages, the most likely first. At most twelve pages.
Exclude listings of many products, marketplaces, price comparisons, reviews, forums, articles, gift sets, testers, refills, samples, decants and other editions. Leave pages empty when no result is such a product page.`;
const NOT_SHOPS = new Set(['ebay', 'etsy', 'vinted', 'amazon', 'idealo', 'guenstiger', 'billiger', 'geizhals', 'geizkragen', 'klarna', 'testberichte', 'kaufland', 'rakuten', 'kleinanzeigen', 'willhaben', 'shpock', 'catawiki', 'vestiairecollective', 'mercari', 'poshmark', 'pricerunner', 'kelkoo']);

export function address(raw: string): string | null {
  try {
    const u = new URL(raw.trim());
    const labels = u.hostname.toLowerCase().split('.');
    if (u.protocol !== 'https:' || u.username || u.password || u.port || !u.hostname.includes('.') || u.hostname.length > 253) return null;
    if (!labels.every(l => /^[a-z0-9](?:[a-z0-9-]*[a-z0-9])?$/.test(l)) || /^\d+$/.test(labels[labels.length - 1])) return null;
    if (labels.some(l => NOT_SHOPS.has(l) || ['parfumo', 'fragrantica', 'localhost', 'local', 'internal', 'lan', 'home', 'onion'].includes(l))) return null;
    if (u.hostname === new URL(config.scraper.baseUrl).hostname || u.hostname.endsWith(`.${new URL(config.scraper.baseUrl).hostname.replace(/^www\./, '')}`)) return null;
    u.hash = '';
    return u.href.length <= 500 ? u.href : null;
  } catch { return null; }
}

/** The search tool said it failed, or handed back something that is no result */
export class SearchFailed extends Error {
  constructor(readonly kind: string, readonly statusCode: number | null) {
    super(`the search tool failed (${kind}${statusCode === null ? '' : `, HTTP ${statusCode}`})`);
    this.name = 'SearchFailed';
    Object.setPrototypeOf(this, SearchFailed.prototype);
  }
}

/** What the search tool said when it failed, as a failure: its kind and status where it names them */
function failed(said: unknown): SearchFailed {
  const given = (said ?? {}) as { error?: unknown; statusCode?: unknown };
  return new SearchFailed(typeof given.error === 'string' ? given.error : 'unreadable', typeof given.statusCode === 'number' ? given.statusCode : null);
}

export function readResult(output: unknown, pages: Map<string, SearchEvidence[]>): void {
  const given = (output ?? {}) as { results?: unknown; error?: unknown };
  if (typeof given.error === 'string' || !Array.isArray(given.results)) throw failed(output);
  for (const result of given.results) {
    const parsed = z.object({ url: z.string(), title: z.string().catch(''), snippet: z.string().catch('') }).safeParse(result);
    const at = parsed.success ? address(parsed.data.url) : null;
    if (at && parsed.success) pages.set(at, [...(pages.get(at) ?? []), { title: parsed.data.title, snippet: parsed.data.snippet }]);
  }
}

async function askGateway({ sold, market }: WebAsk): Promise<Searched> {
  // ES modules only: loaded when first needed, and never where no key is set
  const [{ generateText, Output, stepCountIs }, { createGateway }] = await Promise.all([import('ai'), import('@ai-sdk/gateway')]);
  // The SDK's own remarks go to the console, one or more with every search: not wanted in the log
  (globalThis as { AI_SDK_LOG_WARNINGS?: boolean }).AI_SDK_LOG_WARNINGS = false;
  const gateway = createGateway({ apiKey: config.priceSearch.key, ...(finder.fetch ? { fetch: finder.fetch } : {}) });
  const { country, shops } = marketSearch(market);
  let searches: number | null = null, tokens: number | null = null;
  let outcome = 'failed';
  try {
    const result = await generateText({
      model: gateway(config.priceSearch.model),
      tools: { search: gateway.tools.perplexitySearch({ maxResults: RESULTS, country, maxTokensPerPage: TOKENS_PER_PAGE }) },
      stopWhen: stepCountIs(STEPS),
      output: Output.object({ schema: NOMINATED }),
      // No second try by the SDK: it would hide the gateway's answer in an error of its own, and a rest follows anyway
      maxRetries: 0,
      abortSignal: AbortSignal.timeout(TIME_LIMIT_MS),
      prompt: question(sold, shops),
      onLanguageModelCallEnd: event => {
        searches = (searches ?? 0) + event.content.filter(p => p.type === 'tool-call' && p.toolName === 'search').length;
        if (event.usage.totalTokens !== undefined) tokens = (tokens ?? 0) + event.usage.totalTokens;
      },
    });
    const pages = new Map<string, SearchEvidence[]>();
    for (const step of result.steps) {
      for (const part of step.content) {
        // A search the gateway marks as failed is no result at all: the SDK hands it on as an error of the tool
        if (part.type === 'tool-error') throw failed(part.error);
        if (part.type !== 'tool-result') continue;
        readResult(part.output, pages);
      }
    }
    // An answer from what the model remembers is no search
    if (!searches) throw Object.assign(new Error('the model answered without searching'), { name: 'NoSearchMade' });
    const nominated = [...new Set(result.output.pages.map(address).filter((at): at is string => !!at && pages.has(at)))];
    outcome = 'answered';
    return { ...choosePages(nominated), pages, searches, tokens: tokens ?? undefined };
  } finally {
    logger.info('Price search gateway call', { outcome, searches, tokens });
  }
}

/** Replaceable in tests: the whole search, or only the network under the real SDK */
export const finder: { leads: (ask: WebAsk) => Promise<Searched>; fetch?: typeof fetch } = { leads: askGateway };

/** The errors an error carries inside: what caused it, and (the SDK's error after its own retries) the errors it gave up on */
function inside(err: unknown): unknown[] {
  const held = err as { cause?: unknown; lastError?: unknown; errors?: unknown } | null;
  return [held?.cause, held?.lastError, ...(Array.isArray(held?.errors) ? held.errors : [])].filter((inner) => inner !== undefined && inner !== null);
}

/** The HTTP status an error of the gateway carries, itself or inside */
function statusOf(err: unknown, depth = 0): number | null {
  const status = (err as { statusCode?: unknown } | null)?.statusCode;
  if (typeof status === 'number') return status;
  if (depth >= 4) return null;
  for (const inner of inside(err)) {
    const found = statusOf(inner, depth + 1);
    if (found !== null) return found;
  }
  return null;
}

/**
 * Whether an error is the gateway's own word, or says it was never reached: one of the
 * SDK's gateway errors by its name (the one for a key that is not accepted carries no
 * status), a failed connection by its code, itself or inside.
 */
function ofTheGateway(err: unknown, depth = 0): boolean {
  const { name, code, message } = (err ?? {}) as { name?: unknown; code?: unknown; message?: unknown };
  if (typeof name === 'string' && name.startsWith('Gateway')) return true;
  if (typeof code === 'string' && /^(?:E[A-Z_]+|UND_ERR_[A-Z_]+)$/.test(code)) return true;
  if (name === 'TypeError' && /fetch failed/i.test(String(message))) return true;
  return depth < 4 && inside(err).some((inner) => ofTheGateway(inner, depth + 1));
}

/** Whether a search ran out of its time, itself or inside what the SDK made of it */
function timedOut(err: unknown, depth = 0): boolean {
  if ((err as { name?: unknown } | null)?.name === 'TimeoutError') return true;
  return depth < 4 && inside(err).some((inner) => timedOut(inner, depth + 1));
}

/** Whether a failure says that no search can be made just now, whichever perfume is asked for */
function everySearch(err: unknown): boolean {
  // A question the tool would not take is that search's own; whatever else the tool says, also a kind not known here, is its trouble
  if (err instanceof SearchFailed) return err.kind !== 'invalid_input';
  // An answer of the gateway, whichever (no credit, a key not accepted, too many requests,
  // a model it does not know, its own failure), or not reaching it
  return statusOf(err) !== null || ofTheGateway(err);
}

/**
 * What went wrong, for the log: the kind of error and its status. Of its message only
 * what this module wrote itself: a gateway may repeat what it was sent in what it
 * answers, and the SDK quotes the model's words, which are a page's.
 */
export function said(err: unknown): string {
  const status = statusOf(err);
  const { name, message } = (err ?? {}) as { name?: unknown; message?: unknown };
  const ours = err instanceof SearchFailed || name === 'NoSearchMade';
  return `${typeof name === 'string' ? name : typeof err}${status === null ? '' : ` (HTTP ${status})`}${ours ? `: ${String(message)}` : ''}`;
}

/**
 * One search for a perfume's prices in a market. Throws SourceBusyError when none can be
 * made now: no key, the budget used up, or the gateway or the search tool refusing or
 * out of reach, after which every search rests. Any other failure is this search's own
 * (the model gave no list or never searched) and is thrown as it is; so is a search that
 * ran out of time, after which every search rests as well.
 */
export async function discover(ask: WebAsk): Promise<Searched> {
  if (!open() || !pace.budgetLeft('background')) throw new SourceBusyError();
  pace.spend();
  try {
    const answer = await finder.leads(ask);
    pace.over('failures');
    return answer;
  } catch (err) {
    const slow = timedOut(err);
    if (!slow && !everySearch(err)) throw err;
    const rest = pace.rest('failures', REST_MS, REST_MAX_MS);
    logger.warn(`The price search cannot be asked (${said(err)}); none for ${Math.round(rest / 60000)} min`);
    // A search that ran out of time may be the gateway's slowness or this question's own:
    // every search rests, and this one is also handed on as failed, so that one perfume
    // whose search never ends cannot be first in line after every rest
    throw slow ? err : new SourceBusyError();
  }
}

