import { getDomain, getDomainWithoutSuffix } from 'tldts';
import { address, SearchEvidence } from './webDiscovery';
import { BOTTLE_ML, MAX_PRICE, Offer, SIZE_IN_TEXT, sizesInText, Rates, convert } from './prices';
import { marketCurrency } from './markets';
import { normalizeText, otherProduct, tokenize } from './normalize';
import { distinctOffers, houseShop, marketOffers, storefront } from './webOffers';
import { identity, JudgeAsk } from './webProducts';

export interface SnippetPage { url: string; status: 'unread' | 'refused' }

const UNAVAILABLE = /(?<![a-zà-ÿ])(?:out of stock|sold out|currently unavailable|not available|no longer available|discontinued|nicht (?:mehr )?(?:lieferbar|verfügbar|vorrätig|auf lager)|ausverkauft|derzeit nicht|vergriffen|épuisé|rupture de stock|indisponible|victime de son succès|esaurito|non disponibile|agotado|no disponible|uitverkocht|niet op voorraad|niet leverbaar)(?![a-zà-ÿ])/i;

/**
 * What a figure is when one of these stands right before it: not the price asked now. A
 * "from" amount is a least price or a threshold ("ab 49 €" for free delivery, "desde 83 €"
 * for another bottle), never what one size costs.
 */
const NOT_THE_PRICE = /(?<![a-zà-ÿ])(?:uvp|rrp|recommended(?: retail)? price|list price|original price|prix de vente conseillé|prix conseillé|statt|anstatt|instead of|was|war|vorher|ancien prix|au lieu de|gratisversand|versand|versandkosten|free shipping|shipping|delivery|livraison offerte|livraison|spedizione|envío|envio|porto|ab|from|starting at|over|über|dès|à partir de|a partir de|desde|a partire da|vanaf|od)\W{0,3}$/;

/** A text as it is compared: lower case, without crossed-out words and the marks of formatting, in one line; a heading's start stays as "§" */
const plain = (text: string): string => text.toLowerCase().replace(/~~[^~]*~~/g, ' ').replace(/#+(?= )/g, ' § ').replace(/[#*`|]+/g, ' ').replace(/\s+/g, ' ').trim();
const literal = (text: string): string => text.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');

const currencies = new Map<string, Set<string>>();
for (const currency of Intl.supportedValuesOf('currency')) {
  for (const currencyDisplay of ['symbol', 'narrowSymbol', 'code'] as const) {
    const sign = new Intl.NumberFormat('en-001', { style: 'currency', currency, currencyDisplay }).formatToParts(1).find(p => p.type === 'currency')!.value.toLowerCase();
    currencies.set(sign, (currencies.get(sign) ?? new Set()).add(currency));
  }
}
const codes = Intl.supportedValuesOf('currency').map(c => c.toLowerCase()).join('|');
const signs = [...currencies.keys()].sort((a, b) => b.length - a.length);
// A sign of letters stands as a word of its own: "19 résultats" holds no rand ("r")
const moneyPattern = signs.map(sign => `${/^[a-z]/.test(sign) ? '(?<![a-zà-ÿ])' : ''}${literal(sign)}${/[a-z]$/.test(sign) ? '(?![a-zà-ÿ])' : ''}`).join('|');

function currencyOf(markers: string[], url: string): string | null {
  const possible = [...currencies.get(markers[0]) ?? []].filter(code => markers.every(sign => currencies.get(sign)?.has(code)));
  if (possible.length === 1) return possible[0];
  const suffix = new URL(url).hostname.split('.').at(-1)!;
  if (!/^[a-z]{2}$/.test(suffix)) return null;
  const region = new Intl.Locale(`und-${suffix.toUpperCase()}`).region!;
  const local = possible.filter(code => code.startsWith(region));
  return local.length === 1 ? local[0] : null;
}

function gtin(word: string): boolean {
  if (!/^(?:\d{8}|\d{12,14})$/.test(word)) return false;
  const digits = [...word].reverse().map(Number);
  return digits.reduce((sum, digit, i) => sum + digit * (i % 2 ? 3 : 1), 0) % 10 === 0;
}

function productIds(url: string): string[] {
  return (new URL(url).pathname.toLowerCase().match(/[a-z0-9]+/g) ?? [])
    .filter(word => word.length >= 5 && /\d/.test(word) && !/^\d+(?:ml|cl|oz)$/.test(word) && !gtin(word));
}

/** The retailer each shop is: domains that share a product id in their addresses are one */
function retailers(pages: Array<{ shop: string; url: string }>): Map<string, string> {
  const parent = new Map<string, string>();
  const find = (x: string): string => { while (parent.get(x) !== x) x = parent.get(x)!; return x; };
  const join = (x: string, y: string) => { parent.set(find(x), find(y)); };
  const byId = new Map<string, string>();
  for (const { shop, url } of pages) {
    if (!parent.has(shop)) parent.set(shop, shop);
    for (const id of productIds(url)) {
      const seen = byId.get(id);
      if (seen) join(shop, seen); else byId.set(id, shop);
    }
  }
  return new Map([...parent.keys()].map(shop => [shop, find(shop)]));
}

interface Quote { ml: number; price: number; currency: string }
/** An amount pairs with its uniquely nearest adjacent size token. */
function quotes(snippet: string, url: string, currency: string, table: Rates | null): Quote[] {
  if (UNAVAILABLE.test(snippet) || tokenize(snippet).some(w => otherProduct(w) === 'other') || /\b(?:samples?|decants?)\b/.test(normalizeText(snippet))) return [];
  const sign = `(?:${moneyPattern})`;
  const perMeasure = new RegExp(`(?:(?<!\\d ?)${sign} ?)?\\d[\\d., ]*(?: ?${sign})? ?(?:/|pro|per|je|par|al|por) ?\\d*[.,]?\\d* ?(?:ml|cl|l|liter|litre|litro|oz|fl\\.? ?oz|kg|g)(?![a-z])`, 'g');
  const display = new RegExp(`(${sign} ?\\d{1,5}[.,]\\d{2}|\\d{1,5}[.,]\\d{2} ?${sign})\\1(?=\\d+(?:[.,]\\d+)? ?(?:ml|cl|oz)(?![a-z]))`, 'g');
  const flat = plain(snippet).replace(/[\u00a0\u202f]/g, ' ').replace(perMeasure, ' ').replace(display, '$1 ');
  const figure = '(?<![\\d.,−-])\\d{1,5}(?:[., ]\\d{3}(?!\\d))*(?:[.,]\\d{1,2}|[.,] ?[-–—])?(?![\\d.,])';
  const amounts = new RegExp(`(?:(?<![a-zà-ÿ])(?<codeBefore>${codes}) ?)?(?<before>${sign}) ?(?<prefix>${figure})(?: ?(?<codeAfter>${codes})(?![a-zà-ÿ]))?|(?<suffix>${figure}) ?(?<after>${sign})(?: ?(?<suffixCode>${codes})(?![a-zà-ÿ]))?`, 'g');
  const tokens: Array<{ start: number; end: number; ml?: number; price?: number; currency?: string }> = [];
  for (const found of flat.matchAll(amounts)) {
    if (NOT_THE_PRICE.test(flat.slice(Math.max(0, found.index - 64), found.index))) continue;
    const raw = (found.groups!.prefix ?? found.groups!.suffix).trim().replace(/[.,] ?[-–—]$/, '');
    const decimal = raw.match(/[.,](\d{1,2})$/);
    const whole = decimal ? raw.slice(0, -decimal[0].length) : raw;
    const price = Number(`${whole.replace(/[., ]/g, '')}${decimal ? `.${decimal[1]}` : ''}`);
    const markers = ['before', 'after', 'codeBefore', 'codeAfter', 'suffixCode'].flatMap(key => found.groups?.[key] ? [found.groups[key]] : []);
    const quoted = currencyOf(markers, url);
    if (!(price > 0 && price < MAX_PRICE) || !quoted || convert(price, quoted, currency, table) === null) return [];
    tokens.push({ start: found.index, end: found.index + found[0].length, price, currency: quoted });
  }
  // Use the size reader's own pattern and conversions, including shops' rounded ounce labels.
  for (const found of flat.matchAll(SIZE_IN_TEXT)) {
    if (tokens.some(t => found.index < t.end && found.index + found[0].length > t.start)) continue;
    const { metric, ounces } = sizesInText(found[0], true);
    const ml = [...metric, ...ounces][0];
    tokens.push({ start: found.index, end: found.index + found[0].length, ml });
  }
  tokens.sort((a, b) => a.start - b.start);
  const nearest = (i: number): number | null => {
    const before = tokens[i - 1], after = tokens[i + 1];
    const left = before ? tokens[i].start - before.end : Infinity;
    const right = after ? after.start - tokens[i].end : Infinity;
    return left === right ? null : left < right ? i - 1 : i + 1;
  };
  const result: Quote[] = [];
  for (const [i, token] of tokens.entries()) {
    if (token.price === undefined) continue;
    const j = nearest(i), size = j === null ? undefined : tokens[j];
    if (j === null || size?.ml === undefined) return [];
    // A price followed by a list of sizes is the price of whichever the page has selected,
    // which the text does not say: "Pacific Chill 440,00 € Größe - 100ML - 200ML" is the 200 ml one
    const listed = new Set<number>();
    for (let k = j; j > i && tokens[k]?.ml !== undefined; k++) listed.add(tokens[k].ml!);
    if (listed.size > 1) continue;
    // ...and so is one whose size opens a section after it, as a list cut short does: "300,00€ ## Taille - 100ml …"
    if (j > i && flat.slice(token.end, size.start).includes('§')) continue;
    if (size.ml >= BOTTLE_ML) result.push({ ml: size.ml, price: token.price, currency: token.currency! });
  }
  return result;
}

export function snippetOffers(results: Map<string, SearchEvidence[]>, pages: SnippetPage[], ask: JudgeAsk): Offer[] {
  const unread = new Set(pages.filter(p => p.status === 'unread').map(p => p.url));
  for (const page of pages) if (page.status === 'refused') unread.delete(page.url);
  const candidates: Offer[] = [];
  for (const [url, evidence] of results) {
    if (!unread.has(url) || address(url) !== url) continue;
    if (!getDomain(url, { allowPrivateDomains: true })) continue;
    const shop = storefront(url);
    for (const { title, snippet } of evidence) {
      if (identity({ names: [title], brands: [ask.sold.house] }, url, ask) !== null) continue;
      for (const quote of quotes(snippet, url, marketCurrency(ask.market), ask.table ?? null)) {
        const offer = { ...quote, shop, link: url, title: title.slice(0, 200), verified: false as const };
        candidates.push(offer);
      }
    }
  }
  const preferred = marketOffers(candidates, ask.market, ask.table ?? null);
  const value = (offer: Offer) => Math.round(convert(offer.price, offer.currency, marketCurrency(ask.market), ask.table ?? null)! * 100);
  const house = (offer: Offer) => houseShop(offer.link!, ask.sold.house);
  // The house's own storefronts count alone, each at the price it asks, unless it asks two for one size
  const official = preferred.filter(o => house(o) && preferred.every(other => other.shop !== o.shop || other.ml !== o.ml || value(other) === value(o)));
  const pool = [...official, ...preferred.filter(o => !house(o))];
  const label = (offer: Offer) => getDomainWithoutSuffix(new URL(offer.link!).hostname, { allowPrivateDomains: true })!;
  const sources = retailers(pool.map(o => ({ shop: label(o), url: o.link! })));
  const sizes = new Map<number, Map<string, Offer | null>>();
  for (const offer of pool) {
    const source = sources.get(label(offer))!;
    const shops = sizes.get(offer.ml) ?? new Map<string, Offer | null>();
    if (!shops.has(source)) shops.set(source, offer);
    else if (shops.get(source) && value(shops.get(source)!) !== value(offer)) shops.set(source, null);
    sizes.set(offer.ml, shops);
  }
  const kept: Offer[] = [...official];
  for (const shops of sizes.values()) {
    const offers = [...shops.values()].filter((o): o is Offer => o !== null).sort((a, b) => value(a) - value(b) || a.shop.localeCompare(b.shop));
    let agreed: Offer[] = [];
    for (const [i, low] of offers.entries()) {
      const group = offers.slice(i).filter(o => value(o) * 100 <= value(low) * 115);
      if (group.length > agreed.length) agreed = group;
    }
    if (agreed.length >= 2) kept.push(...agreed.filter(o => !house(o)));
  }
  return distinctOffers(kept.sort((a, b) => a.shop.localeCompare(b.shop) || a.ml - b.ml || a.price - b.price));
}
