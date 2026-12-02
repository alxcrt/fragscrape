/**
 * Prices found on the web, for a perfume no shop list carries.
 *
 * The first source's shop lists (prices.ts) do not carry every perfume: one that is no
 * longer made, one sold only in its house's own shops, one of a small house. For such a
 * perfume, and only once every market's list has been asked and none gives a price,
 * shops' own pages are looked for with a web search, and the prices that stand on them
 * are that market's offers (`via: 'search'` in the answer).
 *
 * One search is one call to a small language model that is given a search tool, through
 * the Vercel AI Gateway. It searches as from the market's country, reads the results and
 * lists what each page offers: shop, the product as the page names it, size, price,
 * currency, what the page says about stock, and whether the page is a shop's, the
 * house's own, or a resale listing. That list is not believed as it stands. An offer is
 * kept only when
 *  - the page is a shop's or the house's own: never a marketplace or a price comparison,
 *    whose listings for a perfume no longer made run to three times what a shop asked;
 *  - the page does not say the bottle is out of stock;
 *  - its price is in the market's currency, and that amount stands, with the currency
 *    beside it, in the text the search handed back for that very page; and its size
 *    stands there too. A price the model worked out, remembered or took from another
 *    page fails this;
 *  - the service's own label matcher, given the product as the page names it, puts this
 *    perfume first among all the catalog knows (matcher.ts). A page for another edition,
 *    for another house's perfume of the same name, or one that does not name the perfume
 *    at all is left out so. On the house's own shop the house goes without saying
 *    ("Layton 125ml" on the house's site);
 *  - and it is the perfume's own bottle by the words of its title and address, as for a
 *    shop list (prices.ownOffers): no tester, refill or set.
 *
 * Tried on 1 December 2026, before this was built, on 14 perfumes with a known EU price
 * and the 6 of a real shelf that no list carried. For the 14, the middle of the offers
 * kept by the price and size checks was within 10% of the shop list's for 11: exact for
 * niche houses, up to a third higher for designer perfumes, where a search finds the
 * full-price shops and the lists carry the discounters. That is why a search is never
 * made for a perfume a list gives a price for. For 5 of the 6, prices were found (two at
 * the house's own shop, one at four small shops, two no longer made at shops with stock
 * left), and for the sixth, rightly, none. A search took 7 to 32 seconds and 5,000 to
 * 82,000 tokens: one to two cents.
 *
 * The matcher rule was measured on 2 December 2026 over the real catalog (5,707
 * entries) on the offers those trials had found, 273 of them at shops. 252 pass, and by
 * its title none of them is another product. Of the 21 that do not, 2 do not name the
 * perfume; 8 name it without its house where the catalog knows another house's perfume
 * of that name; and 11 were the perfume: a title with "Eau de Parfum" beside an edition
 * word, which the matcher takes for the plain perfume's eau de parfum (4), a second
 * catalog entry for the same perfume (2), the house's own shop under another address
 * than its name (2), and three more. A shop less is the cheaper mistake.
 *
 * Not measured yet with this module itself: how often a real price fails the check
 * that it stands on the page with its currency beside it. The trials checked only that
 * the figure stands there.
 */
import { z } from 'zod';
import config from '../config/config';
import logger from '../utils/logger';
import { Market, marketCurrency, marketSearch } from './markets';
import { brandKey } from './names';
import { MAX_PRICE, Offer, Sold, ownOffers, sizeInMl, sizesInText } from './prices';
import { Pace, SourceBusyError } from './upstream';

const MINUTE = 60;
const HOUR = 60 * MINUTE;
const DAY = 24 * HOUR;

/** An offer as the model read it from a search result, before anything is checked */
export interface Found {
  /** The page the price was read from */
  url: string;
  /** The product as that page names it */
  title: string;
  ml: number;
  price: number;
  currency: string;
  kind: 'shop' | 'brand' | 'resale';
  stock: 'in' | 'out' | 'unknown';
}

/** What one search gave: the offers the model listed, and the text the search handed back for each page, by its address */
export interface WebAnswer {
  offers: Found[];
  pages: Map<string, string>;
  /** What it cost, for the log: how often the model searched, and the tokens it read and wrote */
  searches?: number;
  tokens?: number;
}
export interface WebAsk { sold: Sold; market: Market }

/** Whether prices are looked for on the web at all: only with a key for the gateway */
export const open = (): boolean => config.priceSearch.key !== undefined;

/**
 * How often a search is made. Each costs money and is only ever background work, so the
 * windows are small and the same for both shares: a shelf of perfumes no list carries is
 * worked off over hours, and a day never costs more than about a dollar.
 */
export const pace = new Pace('price-search', [[10 * MINUTE, 6, 6], [HOUR, 20, 20], [DAY, 60, 60]]);
/** After the gateway refused or could not be reached: no search for ten minutes, doubling up to six hours */
const REST_MS = 10 * MINUTE * 1000;
const REST_MAX_MS = 6 * HOUR * 1000;
/** For how many more seconds no search can be made: it rests, or its budget is used up (0: one can be made now) */
export const waitFor = (): number => Math.max(pace.pausedFor(), pace.freeIn('background'));

// ---------- the search ----------

const RESULTS = 10;
const TOKENS_PER_PAGE = 1500;
/** The model may search, read and search again this often before it has to answer */
const STEPS = 4;
const TIME_LIMIT_MS = 90 * 1000;

const LISTED = z.object({
  offers: z.array(z.object({
    shop: z.string().describe('The shop, as its domain, e.g. "notino.de"'),
    url: z.string().describe('The page the price was read from'),
    title: z.string().describe('The product as that page names it, with its size'),
    ml: z.number().describe('The size that price is for, in millilitres'),
    price: z.number().describe('The price of one bottle of that size, as a number'),
    currency: z.string().describe('Three-letter code, e.g. EUR'),
    kind: z.enum(['shop', 'brand', 'resale']).describe('shop: an online shop selling it new; brand: the house\'s own shop; resale: a marketplace listing, a price comparison or a private seller'),
    stock: z.enum(['in', 'out', 'unknown']).describe('What that page says: in stock or can be ordered; out of stock or unavailable; or says nothing'),
    evidence: z.string().describe('The words of the search result the price was copied from, exactly as written there'),
  })),
  discontinued: z.boolean().describe('True only when a result says the perfume is no longer made'),
});

/** The question as it was tried: what to find, what not to take for it, and that a price is copied, never worked out */
export const question = (sold: Sold, shops: string): string => `Find what ${shops} charge today for a new bottle of the perfume "${[sold.house, sold.name, sold.version].filter(Boolean).join(' ')}", in each bottle size they sell.
Only that perfume: not a gift set, tester, refill, travel set, decant, sample, deodorant or body product, and not another edition of it (Intense, Elixir, Parfum, Absolu, a newer version) unless that word is part of the name given here.
Search the web, then list every offer the results show a price for, with its size. Copy each price from a search result; never estimate, remember or compute one, and never take a price per 100 ml for a bottle's price. Say what each page says about stock.
Leave the list empty when no result shows a price. When shops no longer sell it, list what marketplaces ask for a new, sealed bottle, as resale.`;

/** A page's address as it is compared: without a fragment or a trailing slash */
const sameAddress = (url: string): string => url.trim().replace(/#.*$/, '').replace(/\/+$/, '');

/** Every text in a search tool's result, gathered under the address of the page it belongs to */
export function collect(value: unknown, url: string | null, pages: Map<string, string>): void {
  if (value === null || value === undefined) return;
  if (typeof value === 'string') {
    if (url) pages.set(url, `${pages.get(url) ?? ''} ${value}`);
    return;
  }
  if (Array.isArray(value)) {
    for (const item of value) collect(item, url, pages);
    return;
  }
  if (typeof value === 'object') {
    const own = (value as { url?: unknown }).url;
    const at = typeof own === 'string' ? sameAddress(own) : url;
    for (const item of Object.values(value)) collect(item, at, pages);
  }
}

async function askGateway({ sold, market }: WebAsk): Promise<WebAnswer> {
  // ES modules only: loaded when first needed, and never where no key is set
  const [{ generateText, Output, stepCountIs }, { createGateway }] = await Promise.all([import('ai'), import('@ai-sdk/gateway')]);
  // The SDK's own remarks go to the console, one or more with every search: not wanted in the log
  (globalThis as { AI_SDK_LOG_WARNINGS?: boolean }).AI_SDK_LOG_WARNINGS = false;
  const gateway = createGateway({ apiKey: config.priceSearch.key });
  const { country, shops } = marketSearch(market);
  const result = await generateText({
    model: gateway(config.priceSearch.model),
    tools: { search: gateway.tools.perplexitySearch({ maxResults: RESULTS, country, maxTokensPerPage: TOKENS_PER_PAGE }) },
    stopWhen: stepCountIs(STEPS),
    output: Output.object({ schema: LISTED }),
    maxRetries: 1,
    abortSignal: AbortSignal.timeout(TIME_LIMIT_MS),
    prompt: question(sold, shops),
  });
  const pages = new Map<string, string>();
  let searches = 0;
  for (const step of result.steps) {
    for (const made of step.toolResults) {
      searches += 1;
      collect((made as { output?: unknown }).output, null, pages);
    }
  }
  return { offers: result.output.offers, pages, searches, tokens: result.totalUsage.totalTokens };
}

/** Replaceable in tests */
export const finder = { find: askGateway };

/** The HTTP status an error of the gateway carries, itself or in what caused it */
function statusOf(err: unknown): number | null {
  for (let at = err, depth = 0; at && depth < 4; at = (at as { cause?: unknown }).cause, depth++) {
    const status = (at as { statusCode?: unknown }).statusCode;
    if (typeof status === 'number') return status;
  }
  return null;
}

/** Whether the request never got an answer: the gateway could not be reached */
function unreached(err: unknown): boolean {
  for (let at = err, depth = 0; at && depth < 4; at = (at as { cause?: unknown }).cause, depth++) {
    const code = (at as { code?: unknown }).code;
    if (typeof code === 'string' && /^(?:E[A-Z_]+|UND_ERR_[A-Z_]+)$/.test(code)) return true;
    if (at instanceof TypeError && /fetch failed/i.test(at.message)) return true;
  }
  return false;
}

/**
 * What went wrong, for the log: the kind of error and the start of its message, with
 * anything long enough to be a key or a token taken out. A gateway may repeat what it
 * was sent in what it answers.
 */
export function said(err: unknown): string {
  const status = statusOf(err);
  const name = err instanceof Error ? err.name : typeof err;
  const message = (err instanceof Error ? err.message : String(err)).replace(/[A-Za-z0-9_\-.]{24,}/g, '[…]').slice(0, 160);
  return `${name}${status === null ? '' : ` (HTTP ${status})`}: ${message}`;
}

/**
 * One search for a perfume's prices in a market. Throws SourceBusyError when none can be
 * made now: no key, the budget used up, or the gateway refusing or out of reach, after
 * which it rests. Any other failure is this search's own (the model gave no list, or
 * took too long) and is thrown as it is.
 */
export async function find(ask: WebAsk): Promise<WebAnswer> {
  if (!open() || !pace.budgetLeft('background')) throw new SourceBusyError();
  pace.spend();
  try {
    const answer = await finder.find(ask);
    pace.over('failures');
    return answer;
  } catch (err) {
    // An answer with a status, whichever (no credit, a key not accepted, too many
    // requests, a model it does not know, its own failure), is the gateway's word on
    // every search, not on this perfume; so is not reaching it
    if (statusOf(err) === null && !unreached(err)) throw err;
    const rest = pace.rest('failures', REST_MS, REST_MAX_MS);
    logger.warn(`The price search cannot be asked (${said(err)}); none for ${Math.round(rest / 60000)} min`);
    throw new SourceBusyError();
  }
}

// ---------- what is kept of an answer ----------

/** Offers kept of one search at most: more than any perfume's real shops */
const MOST = 40;

const flat = (text: string): string => text.toLowerCase().replace(/\s+/g, ' ');
const literal = (text: string): string => text.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');

/**
 * Whether `price` stands in `text` as an amount of money: the figure by itself (not the
 * tail or the head of a longer one), with the currency's sign or name right before or
 * after it. "94" is found in "94,00 €", "€94" and "EUR 94.-", not in "94 ml", "1994" or
 * "94,95 €"; 1299 also as "1.299,00 €". `money`: how the currency is written, lower case.
 */
export function priceIn(text: string, price: number, money: readonly string[]): boolean {
  const cents = Math.round(price * 100);
  const whole = Math.trunc(cents / 100);
  const part = cents % 100;
  // Thousands may be set apart by a point, a comma or a space
  const digits = String(whole).replace(/\B(?=(\d{3})+(?!\d))/g, '[., ]?');
  const amount = part === 0 ? `${digits}(?:[.,]00|[.,]-)?(?![.,]?\\d)` : `${digits}[.,]${String(part).padStart(2, '0')}(?!\\d)`;
  const sign = `(?:${money.map(literal).join('|')})`;
  return new RegExp(`${sign} ?(?<![\\d.,])${amount}|(?<![\\d.,])${amount} ?${sign}`).test(flat(text));
}

/** Whether `text` names the size `ml`, in millilitres or in ounces, as a shop prints it */
export function sizeIn(text: string, ml: number): boolean {
  const { metric, ounces } = sizesInText(text, true);
  return metric.has(ml) || ounces.has(ml);
}

/** A page's shop: its host, without "www." */
function shopOf(url: string): string | null {
  try {
    const { protocol, hostname } = new URL(url);
    const shop = hostname.toLowerCase().replace(/^www\./, '');
    return (protocol === 'https:' || protocol === 'http:') && shop.includes('.') && shop.length <= 60 ? shop : null;
  } catch {
    return null;
  }
}

/**
 * Whether a shop is the house's own, by its address: a part of it starts with the house's
 * name written together ("zara.com", "diptyqueparis.com", "parfums-de-marly.com"). A
 * page there need not name the house. Houses of fewer than four letters are not told so.
 */
export function ownShop(shop: string, house: string): boolean {
  const key = brandKey(house);
  return key.length >= 4 && shop.split('.').slice(0, -1).some((part) => brandKey(part).startsWith(key));
}

/**
 * The offers of an answer that hold (see the head of this file), as a shop list's offers
 * are kept. `names`: whether a text names this perfume before any other the catalog
 * knows.
 */
export function verified(answer: WebAnswer, sold: Sold, market: Market, names: (text: string) => boolean): Offer[] {
  const currency = marketCurrency(market);
  const { money } = marketSearch(market);
  const offers: Offer[] = [];
  for (const found of answer.offers) {
    if (found.kind === 'resale' || found.stock === 'out') continue;
    if (found.currency.trim().toUpperCase() !== currency) continue;
    const shop = shopOf(found.url);
    const ml = sizeInMl(`${found.ml} ml`);
    if (!shop || !ml || !(found.price > 0 && found.price < MAX_PRICE)) continue;
    const text = answer.pages.get(sameAddress(found.url)) ?? '';
    if (!priceIn(text, found.price, money) || !sizeIn(text, ml)) continue;
    const title = found.title.trim().replace(/\s+/g, ' ').slice(0, 200);
    if (!names(ownShop(shop, sold.house) ? `${sold.house} ${title}` : title)) continue;
    offers.push({ shop, ml, price: found.price, currency, link: found.url.trim().slice(0, 500), title });
  }
  return ownOffers(offers, sold).slice(0, MOST);
}
