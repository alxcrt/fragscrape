/**
 * Prices found on the web, for a perfume no shop list carries.
 *
 * The first source's shop lists (prices.ts) do not carry every perfume: one that is no
 * longer made, one sold only in its house's own shops (the lists carry no Chanel), one of
 * a small house. For such a perfume, and only once every market's list has been asked
 * and none gives a price, shops' own pages are looked for with a web search, and the
 * prices that stand on them are that market's offers (`via: 'search'` in the answer).
 *
 * One search is one call to a small language model that is given a search tool, through
 * the Vercel AI Gateway. It searches as from the market's country; the tool hands back,
 * for each page, the page's own title, a piece of its text, and when it last changed.
 * The model reads those and lists offers: the page, the size, the price, and the words
 * of the page it took them from. Nothing the model says is believed by itself. An offer
 * is kept only when
 *  - the page is one the search handed back, and a shop's or the house's own: no
 *    marketplace or price comparison (told by the model, and by the address), whose
 *    listings for a perfume no longer made run to three times what a shop asked;
 *  - the words the model gives as its evidence stand on that page, and carry both the
 *    size and the price, as one offer: the price in the market's currency with the
 *    currency beside it, the one size and no other. Prices per litre or per 100 ml,
 *    which shops print beside the bottle's, are taken out first; a crossed-out, a
 *    recommended or a shipping price is none. A price the model worked out, remembered
 *    or took from another page fails this, and so does the price of another size;
 *  - the page does not say the bottle cannot be had, and was not last changed more than
 *    half a year ago;
 *  - the page's own title names the perfume: every word of its name that counts, and the
 *    service's own label matcher puts this perfume first among all the catalog knows
 *    for that title (matcher.ts), by more than its house. The house is put before the
 *    title when the page names it elsewhere: in its text, or in the name its site is
 *    registered under, as the house's own shop does;
 *  - and the title and address are the perfume's own bottle (prices.ownOffers, each
 *    offer by itself): no tester, refill or set, and no word for another edition that is
 *    not in the perfume's own name, whatever the catalog knows of that edition.
 *
 * A search that failed is never "the web has none": when the tool reports an error, or
 * the model answers without having searched, nothing is stored, and the search is made
 * again (the tool's or the gateway's failure rests every search; the model's is that one
 * search's).
 *
 * Tried on 1 December 2026, before this was built, with a script on 14 perfumes with a
 * known EU price and the 6 of a real shelf that no list carried. For the 14, the middle
 * of the offers whose price and size stood on the page was within 10% of the shop
 * list's for 11: exact for niche houses, up to a third higher for designer perfumes,
 * where a search finds the full-price shops and the lists carry the discounters. That
 * is why a search is never made for a perfume a list gives a price for. For 5 of the 6,
 * prices were found, and for the sixth, rightly, none. A search took 7 to 32 seconds and
 * 5,000 to 82,000 tokens: one to two cents, as measured; the budget below bounds how
 * many searches are made, not what one costs.
 *
 * The matcher rule was measured on 2 December 2026 over the real catalog (5,707
 * entries) on the titles the model gave in those trials, 273 of them at shops: 252 pass,
 * and none of them is another product. Of the 21 that do not, 2 do not name the
 * perfume, 8 name it without its house where the catalog knows another house's perfume
 * of that name, and 11 were the perfume.
 *
 * The evidence rule was measured the same day on the 74 shop offers in euros of the
 * second trial, with the model's evidence of then (asked for more loosely) standing in
 * for the page: 66 pass as one offer of that size at that price. The 8 that fail name
 * two sizes in one piece (a size picker on the house's own page), or no size at all.
 *
 * NOT MEASURED YET, and to be before this is switched on: everything above that reads
 * the page itself (its own title, the evidence standing on it, "cannot be had", its
 * date). The trials kept only what the model wrote. `tools/measure-price-search.cjs`
 * runs real perfumes through this module, keeps every answer as it came, and judges
 * kept answers again without asking anyone.
 */
import { z } from 'zod';
import config from '../config/config';
import logger from '../utils/logger';
import { Market, marketCurrency, marketSearch } from './markets';
import { editDistance } from './matcher';
import { normalizeText, tokenize } from './normalize';
import { MAX_PRICE, Offer, Sold, ownOffers, sizeInMl, sizesInText } from './prices';
import { Pace, SourceBusyError } from './upstream';

const MINUTE = 60;
const HOUR = 60 * MINUTE;
const DAY = 24 * HOUR;

/** One page a search handed back: what it is called, a piece of its text, and when it last changed (when the search says) */
export interface Page { title: string; text: string; updated?: string }

/** An offer as the model read it from a page, before anything is checked */
export interface Claim {
  /** The page the price was read from */
  url: string;
  ml: number;
  price: number;
  currency: string;
  /** The words of that page that carry the size and its price, copied from it */
  evidence: string;
  kind: 'shop' | 'brand' | 'resale';
  stock: 'in' | 'out' | 'unknown';
}

/** What one search gave: the offers the model listed, and the pages the search handed back, by their address */
export interface WebAnswer {
  offers: Claim[];
  pages: Map<string, Page>;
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
const TOKENS_PER_PAGE = 1500;
/**
 * A bound on the requests one search may take. As tried (the contract test runs the real
 * SDK against a stand-in for the network), the gateway makes the model's searches inside
 * one request, and the SDK takes no second step for a tool the provider runs; the bound
 * is for the day that changes.
 */
const STEPS = 4;
const TIME_LIMIT_MS = 90 * 1000;

const LISTED = z.object({
  offers: z.array(z.object({
    url: z.string().describe('The page the price was read from, exactly as the search result gives it'),
    ml: z.number().describe('The size that price is for, in millilitres'),
    price: z.number().describe('The price of one bottle of that size, as a number'),
    currency: z.string().describe('Three-letter code, e.g. EUR'),
    evidence: z.string().describe('The words of that search result that carry the size and its price, copied exactly as they stand there, in one piece and no longer than a line or two'),
    kind: z.enum(['shop', 'brand', 'resale']).describe('shop: an online shop selling it new; brand: the house\'s own shop; resale: a marketplace listing, a price comparison or a private seller'),
    stock: z.enum(['in', 'out', 'unknown']).describe('What that page says: in stock or can be ordered; out of stock or unavailable; or says nothing'),
  })),
});

/** The question: what to find, what not to take for it, and that a price is copied with the words it stands in, never worked out */
export const question = (sold: Sold, shops: string): string => `Find what ${shops} charge today for a new bottle of the perfume "${[sold.house, sold.name, sold.version].filter(Boolean).join(' ')}", in each bottle size they sell.
Only that perfume: not a gift set, tester, refill, travel set, decant, sample, deodorant or body product, and not another edition of it (Intense, Elixir, Parfum, Absolu, a newer version) unless that word is part of the name given here.
Search the web, then list every offer the results show a price for, with its size. Copy each price from a search result; never estimate, remember or compute one, and never take a price per 100 ml or per litre, a crossed-out price or a shipping price for a bottle's price. For each offer give as evidence the words of that result in which the size and its price stand, copied exactly. Say what each page says about stock.
Leave the list empty when no result shows a price. When shops no longer sell it, list what marketplaces ask for a new, sealed bottle, as resale.`;

/** A page's address as it is compared: without the scheme, "www.", a fragment or a trailing slash */
export const sameAddress = (url: string): string => url.trim().toLowerCase().replace(/^https?:\/\//, '').replace(/^www\./, '').replace(/#.*$/, '').replace(/\/+$/, '');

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

/**
 * The pages of one result of the search tool, added to `pages` under their addresses.
 * The tool answers `{ results: [{ title, url, snippet, date?, lastUpdated? }] }`, or
 * `{ error, statusCode?, message }` when it failed: that is thrown, never read as "no
 * pages".
 */
export function readResult(output: unknown, pages: Map<string, Page>): void {
  const given = (output ?? {}) as { results?: unknown; error?: unknown };
  if (typeof given.error === 'string' || !Array.isArray(given.results)) throw failed(output);
  for (const result of given.results as Array<{ title?: unknown; url?: unknown; snippet?: unknown; date?: unknown; lastUpdated?: unknown }>) {
    if (typeof result?.url !== 'string') continue;
    const at = sameAddress(result.url);
    const known = pages.get(at);
    const updated = known?.updated ?? [result.lastUpdated, result.date].find((day): day is string => typeof day === 'string');
    pages.set(at, {
      title: known?.title || (typeof result.title === 'string' ? result.title : ''),
      text: [known?.text, typeof result.snippet === 'string' ? result.snippet : ''].filter(Boolean).join(' '),
      ...(updated ? { updated } : {}),
    });
  }
}

async function askGateway({ sold, market }: WebAsk): Promise<WebAnswer> {
  // ES modules only: loaded when first needed, and never where no key is set
  const [{ generateText, Output, stepCountIs }, { createGateway }] = await Promise.all([import('ai'), import('@ai-sdk/gateway')]);
  // The SDK's own remarks go to the console, one or more with every search: not wanted in the log
  (globalThis as { AI_SDK_LOG_WARNINGS?: boolean }).AI_SDK_LOG_WARNINGS = false;
  const gateway = createGateway({ apiKey: config.priceSearch.key, ...(finder.fetch ? { fetch: finder.fetch } : {}) });
  const { country, shops } = marketSearch(market);
  const result = await generateText({
    model: gateway(config.priceSearch.model),
    tools: { search: gateway.tools.perplexitySearch({ maxResults: RESULTS, country, maxTokensPerPage: TOKENS_PER_PAGE }) },
    stopWhen: stepCountIs(STEPS),
    output: Output.object({ schema: LISTED }),
    // No second try by the SDK: it would hide the gateway's answer in an error of its own, and a rest follows anyway
    maxRetries: 0,
    abortSignal: AbortSignal.timeout(TIME_LIMIT_MS),
    prompt: question(sold, shops),
  });
  const pages = new Map<string, Page>();
  let searches = 0;
  for (const step of result.steps) {
    for (const part of step.content) {
      // A search the gateway marks as failed is no result at all: the SDK hands it on as an error of the tool
      if (part.type === 'tool-error') throw failed(part.error);
      if (part.type !== 'tool-result') continue;
      searches += 1;
      readResult(part.output, pages);
    }
  }
  // An answer from what the model remembers is no search
  if (searches === 0) throw Object.assign(new Error('the model answered without searching'), { name: 'NoSearchMade' });
  return { offers: result.output.offers, pages, searches, tokens: result.totalUsage.totalTokens };
}

/** Replaceable in tests: the whole search, or only the network under the real SDK */
export const finder: { find: (ask: WebAsk) => Promise<WebAnswer>; fetch?: typeof fetch } = { find: askGateway };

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
export async function find(ask: WebAsk): Promise<WebAnswer> {
  if (!open() || !pace.budgetLeft('background')) throw new SourceBusyError();
  pace.spend();
  try {
    const answer = await finder.find(ask);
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

// ---------- what is kept of an answer ----------

/** Offers kept of one search at most: more than any perfume's real shops */
const MOST = 40;
/** A page last changed longer ago than this may show a price that no longer holds */
const STALE_MS = 180 * DAY * 1000;
/** The words given as evidence are a line or two: more is a page, not the place the price stands */
const EVIDENCE_MAX = 400;

/**
 * Sites that list what others sell, or what private sellers ask: never a shop's own page.
 * (The model is asked to say so too; its word alone let price comparisons through in the
 * trials.) Matched against the parts of a page's host.
 */
const NOT_SHOPS = new Set(['ebay', 'etsy', 'vinted', 'amazon', 'idealo', 'guenstiger', 'billiger', 'geizhals', 'geizkragen', 'klarna', 'testberichte', 'kaufland', 'rakuten', 'kleinanzeigen', 'willhaben', 'shpock', 'catawiki', 'vestiairecollective', 'mercari', 'poshmark', 'pricerunner', 'kelkoo']);

/** How a page says that the bottle cannot be had now, in the languages of the shops searched */
const UNAVAILABLE = /(?<![a-zà-ÿ])(?:out of stock|sold out|currently unavailable|not available|no longer available|discontinued|nicht (?:mehr )?(?:lieferbar|verfügbar|vorrätig|auf lager)|ausverkauft|derzeit nicht|vergriffen|épuisé|rupture de stock|indisponible|victime de son succès|esaurito|non disponibile|agotado|no disponible|uitverkocht|niet op voorraad|niet leverbaar)(?![a-zà-ÿ])/i;

/** What a figure is when one of these stands right before it: not the price asked now */
const NOT_THE_PRICE = /(?<![a-zà-ÿ])(?:uvp|rrp|statt|anstatt|instead of|was|war|vorher|ancien prix|au lieu de|versand|versandkosten|shipping|delivery|livraison|spedizione|envío|envio|porto)\W{0,3}$/;

/** A text as it is compared: lower case, without crossed-out words and the marks of formatting, in one line */
const plain = (text: string): string => text.toLowerCase().replace(/~~[^~]*~~/g, ' ').replace(/[#*`|]+/g, ' ').replace(/\s+/g, ' ').trim();
const literal = (text: string): string => text.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');

/** How an amount is written: the pattern of its figure, by itself (not the tail or the head of a longer one) */
function amountOf(price: number): string {
  const cents = Math.round(price * 100);
  const whole = Math.trunc(cents / 100);
  const part = cents % 100;
  // Thousands may be set apart by a point, a comma or a space
  const digits = String(whole).replace(/\B(?=(\d{3})+(?!\d))/g, '[., ]?');
  if (part === 0) return `(?<![\\d.,])${digits}(?:[.,]00?|[.,] ?[-–—])?(?![.,]?\\d)`;
  // "66,50", and "66,5" where a shop leaves the nought out
  const written = String(part).padStart(2, '0');
  return `(?<![\\d.,])${digits}[.,]${part % 10 === 0 ? `${written[0]}0?` : written}(?!\\d)`;
}

/**
 * Whether `price` stands in `text` as the amount of money asked: the figure by itself,
 * with the currency's sign or name right before or after it ("94,00 €", "€94",
 * "EUR 94.-", "1.299,00 €", and a shop's own data: `"price":245.0,"currency_code":"EUR"`),
 * and not as a recommended, former or shipping price. Not "94 ml", "1994 €" or
 * "94,95 €". `money`: how the currency is written, lower case.
 */
export function priceIn(text: string, price: number, money: readonly string[]): boolean {
  const flat = plain(text);
  const amount = amountOf(price);
  const sign = `(?:${money.map(literal).join('|')})`;
  for (const found of flat.matchAll(new RegExp(`${sign} ?${amount}|${amount} ?${sign}`, 'g'))) {
    if (!NOT_THE_PRICE.test(flat.slice(Math.max(0, found.index - 24), found.index))) return true;
  }
  // A shop's own data for its page: the price as a number, and the currency named after it
  const cents = Math.round(price * 100);
  const number = cents % 100 === 0 ? `${cents / 100}(?:\\.0+)?` : `${literal((cents / 100).toFixed(2)).replace(/0$/, '0?')}`;
  return new RegExp(`"price"\\s*:\\s*"?${number}"?\\s*,\\s*"(?:price_?)?currency(?:_code)?"\\s*:\\s*"${sign}"`).test(flat);
}

/** Whether `text` names the size `ml`, in millilitres or in ounces, as a shop prints it */
export function sizeIn(text: string, ml: number): boolean {
  const { metric, ounces } = sizesInText(text, true);
  return metric.has(ml) || ounces.has(ml);
}

/**
 * Whether the words the model gives as its evidence are an offer of `ml` at `price` that
 * stands on the page: every piece of them stands in the page's text; with the prices per
 * litre or per 100 ml taken out, they name the one size and no other; and the price is
 * asked there (priceIn). Two sizes with their prices in one piece are not told apart,
 * and are no evidence for either.
 */
export function grounded(evidence: string, page: string, price: number, ml: number, money: readonly string[]): boolean {
  if (evidence.length > EVIDENCE_MAX) return false;
  // The model marks what it left out with dots: each piece has to stand on the page
  const pieces = evidence.split(/\.{3,}|…/).map(plain).filter((piece) => piece.length > 0);
  const text = plain(page);
  if (pieces.length === 0 || !pieces.every((piece) => text.includes(piece))) return false;
  const sign = `(?:${money.map(literal).join('|')})`;
  // "940,00 € / 1 l", "(2.400,00 € / l)", "€99,50 / 100ml", "71.24 $ per oz": what a measure of it costs, not the
  // bottle. (A sign before the figure is the figure's own only when no other amount stands before the sign.)
  const perMeasure = new RegExp(`(?:(?<!\\d ?)${sign} ?)?\\d[\\d., ]*(?: ?${sign})? ?(?:/|pro|per|je|par|al|por) ?\\d*[.,]?\\d* ?(?:ml|cl|l|liter|litre|litro|oz|fl\\.? ?oz|kg|g)(?![a-z])`, 'g');
  const offer = pieces.join(' … ').replace(perMeasure, ' ');
  // The sizes are read with the amounts of money out of the way: a page may print "€25.0030ml"
  const figure = '\\d{1,3}(?:[., ]\\d{3}(?!\\d))*';
  const anyAmount = new RegExp(`${sign} ?${figure}(?:[.,]\\d{2})?|${figure}(?:[.,]\\d{1,2})? ?${sign}`, 'g');
  const { metric, ounces } = sizesInText(offer.replace(anyAmount, ' '), true);
  const sizes = new Set([...metric, ...ounces]);
  return sizes.size === 1 && sizes.has(ml) && priceIn(offer, price, money);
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

/** Whether a host is a marketplace or a price comparison */
const notAShop = (shop: string): boolean => shop.split('.').some((part) => NOT_SHOPS.has(part));

/** Whether a page was last changed too long ago for its price to be believed (false when it does not say) */
function stale(page: Page): boolean {
  const changed = page.updated ? Date.parse(page.updated) : NaN;
  return Number.isFinite(changed) && Date.now() - changed > STALE_MS;
}

/** The name a site is registered under: "xerjoff" of shop.xerjoff.com, "lush" of lush.co.uk */
function siteName(shop: string): string {
  const parts = shop.split('.');
  const ending = parts.length >= 3 && parts[parts.length - 1].length === 2 && ['co', 'com', 'org', 'net'].includes(parts[parts.length - 2]) ? 2 : 1;
  return parts[parts.length - 1 - ending] ?? '';
}

/**
 * Whether a page names the house: in its title or its text, as whole words, or in its
 * address (the house's own shop names the house there and nowhere near the product):
 * the name the site is registered under starts with the house's name written together
 * ("zara.com", "diptyqueparis.com", "shop.xerjoff.com"; not "zara.some-shop.example").
 */
export function namesHouse(page: Page, shop: string, house: string): boolean {
  const words = normalizeText(house);
  if (!words) return false;
  if (` ${normalizeText(`${page.title} ${page.text}`)} `.includes(` ${words} `)) return true;
  const key = words.replace(/ /g, '');
  return key.length >= 4 && normalizeText(siteName(shop)).replace(/ /g, '').startsWith(key);
}

/**
 * Whether a title carries every word of a name that counts: words of three letters or
 * more that are not numbers (a house leaves "N°06" out on its own page), a word of four
 * letters or more also with one letter wrong or two swapped ("Grey" for "Gray", "Bleu"
 * for "Blue"). This only says which pages are looked at further: the matcher has the
 * last word. Another perfume is not accepted for sharing a word with this one ("Velvet
 * Orchid" for "Velvet Amber"), whatever the catalog knows.
 */
export function carriesName(title: string, name: string): boolean {
  const said = tokenize(title);
  return tokenize(name)
    .filter((word) => word.length >= 3 && !/^\d+$/.test(word))
    .every((word) => said.some((other) => other === word || (word.length >= 4 && editDistance(other, word, 1) <= 1)));
}

/**
 * Why one offer of an answer does not hold, in a few words (for measuring what the rules
 * do), or the offer as it is kept. The rules are at the head of this file.
 */
export function judged(claim: Claim, answer: WebAnswer, sold: Sold, market: Market, names: (text: string) => boolean): Offer | string {
  const currency = marketCurrency(market);
  const { money } = marketSearch(market);
  const page = answer.pages.get(sameAddress(claim.url));
  const shop = shopOf(claim.url);
  const ml = sizeInMl(`${claim.ml} ml`);
  if (!page) return 'a page the search did not hand back';
  if (!shop || !ml) return 'no address or no size';
  if (claim.kind === 'resale' || notAShop(shop)) return 'not a shop\'s own page';
  if (claim.stock === 'out' || UNAVAILABLE.test(page.text)) return 'cannot be had';
  if (stale(page)) return 'a page last changed long ago';
  if (claim.currency.trim().toUpperCase() !== currency || !(claim.price > 0 && claim.price < MAX_PRICE)) return 'another currency, or no price';
  if (!grounded(claim.evidence, page.text, claim.price, ml, money)) return 'the evidence is no offer of that size at that price on the page';
  const title = page.title.trim().replace(/\s+/g, ' ').slice(0, 200);
  if (!carriesName(title, sold.name)) return 'the page\'s title does not carry the name';
  // The house goes before the title when the page names it elsewhere and the title does not
  const houseElsewhere = !carriesName(title, sold.house) && namesHouse(page, shop, sold.house);
  if (!names(houseElsewhere ? `${sold.house} ${title}` : title)) return 'the title does not name this perfume first';
  const offer: Offer = { shop, ml, price: claim.price, currency, link: claim.url.trim().slice(0, 500), title };
  return ownOffers([offer], sold, true).length === 1 ? offer : 'another product by its words';
}

/**
 * The offers of an answer that hold, as a shop list's offers are kept. `names`: whether
 * a text names this perfume before any other the catalog knows.
 */
export function verified(answer: WebAnswer, sold: Sold, market: Market, names: (text: string) => boolean): Offer[] {
  return answer.offers.map((claim) => judged(claim, answer, sold, market, names)).filter((kept): kept is Offer => typeof kept !== 'string').slice(0, MOST);
}
