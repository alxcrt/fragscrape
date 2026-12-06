/**
 * What a perfume costs.
 *
 * Beside each perfume page the first source keeps a page of shop offers: one shop's price
 * for one bottle size per offer, every size on one page. Which shops it lists depends on
 * the country that asks: read from this server they are 8 US online shops, in dollars
 * (a few without a currency sign); read from a server in Germany they are up to 18 German
 * and EU shops, in euros. These are two markets, kept apart. Measured on 28 perfumes with
 * a price in both (2 December 2026, 64 bottle sizes): the converted US price is between 0.54
 * and 2.18 times the EU price (designer perfumes far dearer in the US list, some niche
 * ones far cheaper), and 12 of 18 perfumes no US shop listed had EU offers. So a price is
 * answered from one market's shops, the one that fits the currency asked for, and from
 * the other only when the first has none; the two are never mixed in one figure.
 *
 * One request per perfume and market gives what each size costs there, and it is made
 * only when a price is asked for: offers are stored and read again when a week old.
 *
 * From the offers of one market:
 * - per size, the middle of the shops' prices (a shop counts once per size, with its
 *   one distinct price, or none when its prices conflict), and the lowest and highest;
 * - for a size no shop lists, an estimate scaled from the sizes that are listed.
 *
 * A perfume's offers page also carries what is not that perfume: the "Intense" beside it,
 * a tester, a refill, a gift set with a size on it, the eau de toilette under the parfum.
 * Measured on 46 saved EU lists and 71 stored US records (2 December 2026): 949 offers,
 * of which ownOffers leaves out 22 EU offers. The US records were already stored without
 * shop addresses, so their product identity cannot be checked again here. Of 880 shop-size
 * groups, 32 have conflicting prices and are omitted. Of the remaining 225 sizes, inLine
 * leaves out 5. Before conflicting groups are omitted, two false 1 ml sizes cost over 15
 * times the other sizes' estimate; the next-highest ratio is 2.72. bySize rejects sizes
 * above five times that estimate. These checks do not prove every remaining offer is the
 * right product, especially when its address cannot be read.
 *
 * A price grows with size to the power 0.55 between bottles, and 0.8 towards a sample or
 * travel size. It is scaled from every listed size, weighted by shop count and distance.
 * Re-measured on these saved lists, hiding each retained size in turn: 183 estimates,
 * half within 11% of the listed price, four in five within 24%. This measures consistency
 * with the saved shop prices, not an independent check of what the products really cost.
 *
 * Amounts in another currency use the European Central Bank's daily reference rates
 * (one small file, read a few times a day).
 */
import * as cheerio from 'cheerio';
import logger from '../utils/logger';
import { rawDb, runOnce } from './catalog';
import { Market, marketCurrency } from './markets';
import { isVariantWord, otherProduct, strength, tokenize } from './normalize';
import { SourceBusyError, Upstream } from './upstream';

const HOUR = 60 * 60;
const DAY = 24 * HOUR;
const now = () => Math.floor(Date.now() / 1000);
const cents = (amount: number) => Math.round(amount * 100) / 100;

// ---------- offers ----------

export interface Offer {
  verified?: false;
  shop: string;
  /** Bottle size in millilitres */
  ml: number;
  price: number;
  currency: string;
  /** The shop's own page for it, when the offer's link names one */
  link: string | null;
  /** What that page calls the product, when it was read from the page itself (an offer found by a web search) */
  title?: string;
}

/** Every offer of a perfume on one page, whichever size was looked at last. */
export const offersUrl = (perfumeUrl: string) => `${perfumeUrl}/prices?provider=&order=prog_name&reset=1`;
/** Text every offers page carries, also one without offers */
export const OFFERS_MARK = 'prices-header';

const SIGNS: Record<string, string> = { $: 'USD', '€': 'EUR', '£': 'GBP' };
const ML_PER_OZ = 29.5735;
/** An ounce size is the round millilitre size it stands for when that is this near (3.4 oz is 100 ml) */
const ROUND_WITHIN = 0.04;
const MAX_ML = 2000;
/** A price of this much or more is no perfume's */
export const MAX_PRICE = 100000;

/**
 * An amount as a bottle size in millilitres, or null when it is none.
 *
 * Bottles are made in round millilitre sizes, and US shops print them in ounces: rounded
 * ("3.4 oz" for 100 ml) or cut off after one decimal ("1.6 oz" for 50 ml, "1.3 oz" for
 * 40 ml), and some print the millilitres worked back from that ("74 ml" for 75 ml). So an
 * ounce size is the round size its last decimal can stand for, else the round size within
 * 4%; and, on a shop's offer only (`shopLabel`), a millilitre size one short of a round
 * one is that round one. Without this the same bottle is two sizes ("74 ml" at one shop,
 * "75 ml" at three). Millilitres printed on a bottle or typed by its owner are taken as
 * they stand: nobody worked those back from ounces.
 */
function millilitres(amount: number, unit: 'ml' | 'cl' | 'oz', decimals: number, shopLabel: boolean): number | null {
  let ml = unit === 'cl' ? amount * 10 : amount;
  if (unit === 'oz') {
    ml = amount * ML_PER_OZ;
    // Bottles come in fives of a millilitre. A large one printed in whole ounces is told
    // only roughly, and is the round fifty it stands for ("17 oz" is 500 ml, not 505)
    const step = decimals === 0 && ml >= 250 ? 50 : 5;
    // The round size inside what the printed figure can stand for when it was cut off (1.6 is 1.6 to 1.7)
    const within = Math.ceil(ml / step) * step;
    const round = Math.round(ml / step) * step;
    if (ml >= 10 && within < (amount + 10 ** -decimals) * ML_PER_OZ) ml = within;
    else if (ml >= 10 && Math.abs(round - ml) / ml <= ROUND_WITHIN) ml = round;
  } else if (shopLabel && ml >= 20 && ml % 5 === 4) {
    ml += 1;
  }
  ml = ml < 20 ? Math.round(ml * 2) / 2 : Math.round(ml);
  return ml > 0 && ml <= MAX_ML ? ml : null;
}

/** How many decimals a printed number has ("1.6" has one) */
const decimalsOf = (printed: string) => printed.replace(',', '.').split('.')[1]?.length ?? 0;

/** A shop's size label in millilitres: "100 ml" is 100, "3.4 oz" is 100, "0.27 oz" is 8, "74 ml" is 75. Null for anything else. */
export function sizeInMl(label: string): number | null {
  const m = label.trim().match(/^(\d+(?:[.,]\d+)?)\s*(ml|oz)$/i);
  return m ? millilitres(parseFloat(m[1].replace(',', '.')), m[2].toLowerCase() as 'ml' | 'oz', decimalsOf(m[1]), true) : null;
}

/**
 * A number and a unit of volume anywhere in a text: "100ml", "3.4 FL.OZ.", ".5 oz",
 * "0.068 fl oz", "10 cl", "1.7 US fl oz". Never the tail of a longer number: "1,000 ml"
 * and "1.014 fl oz" are not read at all, where "000 ml" or "14 fl oz" would be a wrong size.
 * A full stop before the number is a decimal point only after a space (".25 fl oz"), not
 * after a word ("PARFUM.50ML" is 50 ml).
 */
export const SIZE_IN_TEXT = /(?<!\d)(?<!\d[.,])(0[.,]\d{1,3}|(?<!\w)\.\d{1,3}|\d{1,4}[.,]\d{1,2}|\d{1,4})\s*(mls?|cl|(?:u\.?s\.?\s*)?fl\.?\s*oz|oz)(?![a-z])/gi;

/**
 * The bottle size a text names, in millilitres: what a label or a box says beside the
 * perfume's name ("CREED AVENTUS eau de parfum 100ml", "50 ml e 1.7 FL.OZ."). A label
 * prints the size in millilitres and again in ounces, rounded: the millilitres are taken,
 * the ounces only when there are no millilitres. Null when the text names no size, or
 * different ones (a set: "100 ml + 10 ml"), where which one is the bottle cannot be said.
 */
export function sizeInText(text: string): number | null {
  const { metric, ounces } = sizesInText(text);
  const named = metric.size > 0 ? metric : ounces;
  return named.size === 1 ? [...named][0] : null;
}

/**
 * Every size a text names, in millilitres: those written in millilitres or centilitres,
 * and those written in ounces. With `shopLabel` they are read as a shop prints them
 * (millilitres).
 */
export function sizesInText(text: string, shopLabel = false): { metric: Set<number>; ounces: Set<number> } {
  const metric = new Set<number>();
  const ounces = new Set<number>();
  for (const m of text.matchAll(SIZE_IN_TEXT)) {
    const unit = m[2].toLowerCase();
    const ml = millilitres(parseFloat(m[1].replace(',', '.')), unit.endsWith('oz') ? 'oz' : unit === 'cl' ? 'cl' : 'ml', decimalsOf(m[1]), shopLabel);
    if (ml !== null) (unit.endsWith('oz') ? ounces : metric).add(ml);
  }
  return { metric, ounces };
}

/** The shop's own page inside an affiliate link (its `url` or `murl` parameter). */
function shopLink(href: string | undefined): string | null {
  try {
    const params = new URL(href ?? '').searchParams;
    const target = new URL(params.get('url') ?? params.get('murl') ?? '');
    return target.protocol === 'https:' || target.protocol === 'http:' ? target.href.slice(0, 500) : null;
  } catch {
    return null;
  }
}

/**
 * The offers on an offers page that name a shop, a size and a price. Offers without a size
 * (gift sets, "1 piece") are left out: nothing says how much perfume they are. `market`
 * says whose shops the page was asked for: it decides what an unsigned price is in.
 */
export function parseOffers(html: string, market: Market): Offer[] {
  const $ = cheerio.load(html);
  const offers: Offer[] = [];
  $('.prices-grid a.card').each((_, el) => {
    const card = $(el);
    const shop = (card.find('img.prog_img').attr('alt') ?? '').replace(/\s*\([A-Z]{2}\)\s*$/, '').trim().toLowerCase().slice(0, 60);
    const whole = card.find('.price-int').first().text().replace(/\D/g, '');
    const part = card.find('.price-sup').first().text().replace(/\D/g, '');
    const price = whole ? parseFloat(`${whole}.${part || '0'}`) : NaN;
    const ml = sizeInMl(card.find('.price .label_a').first().text());
    const sign = card.find('.price-cur').first().text().trim();
    // Two US shops print no sign
    const currency = sign ? SIGNS[sign] : marketCurrency(market);
    if (!shop || !ml || !currency || !(price > 0 && price < MAX_PRICE)) return;
    offers.push({ shop, ml, price, currency, link: shopLink(card.attr('href')) });
  });
  return offers;
}

/**
 * What a shop's own page says the offer is: the words of its address, and of its title
 * when the page itself was read (an offer found by a web search). Null when there is
 * neither.
 */
function pageWords(offer: Offer): string[] | null {
  let address: string[] = [];
  if (offer.link) {
    try {
      const { pathname } = new URL(offer.link);
      let page = pathname;
      try { page = decodeURIComponent(pathname); } catch { /* as it is */ }
      address = tokenize(page.replace(/[-_/+.]/g, ' '));
    } catch {
      if (!offer.title) return null;
    }
  }
  return offer.link || offer.title ? [...tokenize(offer.title ?? ''), ...address] : null;
}

/** A perfume as shops sell it: its house, its name, and its version when the catalog states one ("Eau de Toilette", "Parfum") */
export interface Sold { house: string; name: string; version?: string | null }

/**
 * The offers that are this perfume's own bottle, as far as the shops' page addresses tell.
 *
 * A shop's page address spells out the product, and so says when an offer filed under a
 * perfume is something else (the words: normalize.otherProduct). An offer is left out when
 * its page
 *  - names what is never the perfume's bottle: a tester, a refill, a gift set, a
 *    deodorant ("…-tester-…", "…-refill-…"), unless that is a word of the perfume's name;
 *  - names another edition or form ("…/mancera-intense-cedrat-boise-…" under Cedrat
 *    Boise), when that is no word of the perfume's own name (Le Mâle Elixir keeps
 *    "elixir") and another shop's page for the same perfume does without it. When every
 *    page that can be read carries the word, it belongs to the product (a "perfume mist"
 *    that every shop calls a mist);
 *  - names the perfume without such a word that its name has and most shops' pages
 *    carry: "…/dior-homme-eau-de-toilette-…" under Dior Homme Intense is Dior Homme;
 *  - states the other strength than the perfume's version: an "eau de toilette" under
 *    the Parfum of the same name. "Eau de parfum", "parfum" and "extrait" are not told
 *    apart: shops write them for one another.
 * Words are compared whole ("Angel" has no "gel"). A page address that does not name the
 * perfume at all (numbers only, or the house alone) is not held to carry any word.
 *
 * Offers without a readable page address stay, with one exception: when every page that
 * states a strength states the other one (two or more), the list is the other product's,
 * and the offers that say nothing by an address go with it. Under Club de Nuit Intense
 * Man (Parfum) all four readable EU pages were the eau de toilette, and the five without
 * an address were priced like it (20 to 37 EUR; the Parfum costs 45). A page that can be
 * read and does not state the other strength still stays: it may well be the Parfum.
 *
 * A few perfumes are sold as "Eau de Toilette Intense" by some shops and without the word
 * by others (Ultra Mâle). Their "intense" offers are left out too: the same wording is far
 * more often another perfume ("Y Eau de Parfum Intense" beside "Y"), a wrong product in
 * the price is worse than a shop less, and nothing on the page tells the two apart.
 *
 * With `alone`, each offer is judged by itself, as one found by a web search has to be:
 * such offers were not filed under the perfume by anyone, so what the other pages say
 * proves nothing. A word for another edition or form that is not in the perfume's own
 * name is then another product, and an edition word of the perfume's name has to be
 * there, whatever the other offers carry.
 */
export function ownOffers(offers: Offer[], sold: Sold, alone = false): Offer[] {
  const house = tokenize(sold.house);
  const name = tokenize(`${sold.name} ${sold.version ?? ''}`);
  const own = (word: string) => [...house, ...name].some((part) => part === word || part === `${word}s`);
  const stated = strength(tokenize(sold.version ?? '').join(' '), true);
  const pages = offers.map(pageWords);
  const read = pages.filter((words): words is string[] => words !== null);
  const strengths = read.map((words) => strength(words.join(' '))).filter((says) => says !== null);
  /** Every page that says how strong it is says the other strength: what says nothing by an address is not believed */
  const otherThroughout = stated !== null && strengths.length >= 2 && strengths.every((says) => says !== stated);
  // Pages that name the perfume (by a word of its name that is neither the house's nor a
  // word for a version), and the edition words of that name that most of them carry
  const telling = name.filter((part) => part.length >= 3 && !house.includes(part) && !isVariantWord(part));
  const naming = read.filter((words) => telling.some((part) => words.includes(part)));
  const needed = name.filter((part) => otherProduct(part) === 'perhaps' && (alone || naming.filter((words) => words.includes(part)).length * 2 > naming.length));
  const keep = offers.map((_, i) => {
    const words = pages[i];
    if (!words) return !otherThroughout;
    const says = strength(words.join(' '));
    if (stated && says && says !== stated) return false;
    if (naming.includes(words) && needed.some((part) => !words.includes(part))) return false;
    return !words.some((word) => {
      if (own(word)) return false;
      const kind = otherProduct(word);
      return kind === 'other' || (kind === 'perhaps' && (alone || read.some((page) => !page.includes(word))));
    });
  });
  // One shop, one size, several prices: when some of those pages name every word and
  // number of the perfume's name, the others are another product (jomashop's "Hersh
  // Lahab" at 56.99 beside "Hersh 2" at 80.74). When the pages cannot tell, all stay and
  // the shop's prices for that size do not count (perShop).
  const whole = tokenize(sold.name).filter((part) => !house.includes(part));
  const groups = new Map<string, number[]>();
  offers.forEach((offer, i) => { if (keep[i]) groups.set(`${offer.shop} ${offer.ml}`, [...(groups.get(`${offer.shop} ${offer.ml}`) ?? []), i]); });
  for (const members of groups.values()) {
    if (new Set(members.map((i) => offers[i].price)).size < 2) continue;
    const named = members.filter((i) => whole.every((part) => pages[i]?.includes(part)));
    if (named.length > 0) for (const i of members) keep[i] = named.includes(i);
  }
  return offers.filter((_, i) => keep[i]);
}

// ---------- what a size costs ----------

export interface SizePrice {
  ml: number;
  /** The middle of the shops' prices */
  price: number;
  low: number;
  high: number;
  shops: number;
}

export interface Estimate {
  ml: number;
  price: number;
  /** 'shops': shops list this size. 'scaled': worked out from the sizes they do list */
  basis: 'shops' | 'scaled';
  low?: number;
  high?: number;
  shops?: number;
}

type Priced = Pick<Offer, 'shop' | 'ml' | 'price'>;

/** One unambiguous price per shop and size, smallest size first, cheapest first. */
function perShop(offers: Priced[]): Priced[] {
  const unique = new Map<string, Priced | null>();
  for (const offer of offers) {
    const key = `${offer.ml} ${offer.shop}`;
    if (!unique.has(key)) unique.set(key, { shop: offer.shop, ml: offer.ml, price: offer.price });
    else if (unique.get(key)?.price !== offer.price) unique.set(key, null);
  }
  return [...unique.values()].filter((offer): offer is Priced => offer !== null)
    .sort((a, b) => a.ml - b.ml || a.price - b.price || a.shop.localeCompare(b.shop));
}

/**
 * Whether a size's price fits the other sizes. A size priced below what any shop asks for
 * a smaller bottle, or above what any shop asks for a larger one, is most likely another
 * product filed under this perfume: one shop's "2.5 oz" at 241 where four shops ask 265
 * to 386 for 1.7 oz; a 150 ml refill at 81 where thirteen shops ask 89 to 97 for 100 ml;
 * a "55 ml" travel set at 235 beside the 70 ml bottle at 208. It is measured only against
 * a size that more shops list: the fewer shops' price cannot rule out the more shops'.
 * On the saved lists, after conflicting shop prices are omitted, this leaves out 5 of 225 sizes.
 */
function inLine(size: SizePrice, sizes: SizePrice[]): boolean {
  return !sizes.some((other) => other.shops > size.shops
    && ((other.ml < size.ml && size.price < other.low) || (other.ml > size.ml && size.price > other.high)));
}

/** The next-highest ratio on the saved lists was 2.72; the two false 1 ml sizes were above 15. */
const MAX_CURVE_RATIO = 5;

/** What each size costs, excluding inverted prices and sizes far above the other sizes' price curve. */
export function bySize(offers: Priced[]): SizePrice[] {
  const prices = new Map<number, number[]>();
  for (const offer of perShop(offers)) prices.set(offer.ml, [...(prices.get(offer.ml) ?? []), offer.price]);
  const sizes = [...prices].map(([ml, asked]) => {
    const middle = asked.length >> 1;
    const price = asked.length % 2 ? asked[middle] : (asked[middle - 1] + asked[middle]) / 2;
    return { ml, price, low: asked[0], high: asked[asked.length - 1], shops: asked.length };
  });
  const consistent = sizes.filter((size) => inLine(size, sizes));
  return consistent.filter((size) => {
    const from = estimate(consistent.filter((other) => other !== size), size.ml);
    return !from || size.price <= MAX_CURVE_RATIO * from.price;
  });
}

/** Below this many millilitres a size is a sample or a travel spray, priced unlike a bottle */
export const BOTTLE_ML = 15;
/** How a price grows with size: between bottles, and where a sample or travel size is involved */
const BETWEEN_BOTTLES = 0.55;
const WITH_SMALL = 0.8;

/** A size counts as commonly sold when at least this share of the most-listed size's shops list it */
const COMMON = 0.75;

/**
 * The bottle a perfume is usually bought in: of the bottle sizes that about as many shops
 * list as the most-listed one, the one nearest 100 ml. (The most-listed size alone would
 * often be the smallest: for one perfume six shops listed 30 ml and five each 60, 100 and
 * 200 ml.) Null when no bottle size is listed.
 */
export function usualSize(sizes: SizePrice[], listing?: Map<number, number>): number | null {
  // A shop whose prices for a size conflict still sells that size (shopsListing)
  const shops = (s: SizePrice) => listing?.get(s.ml) ?? s.shops;
  const bottles = sizes.filter((s) => s.ml >= BOTTLE_ML);
  const most = Math.max(0, ...bottles.map(shops));
  const far = (s: SizePrice) => Math.abs(Math.log(s.ml / 100));
  const common = bottles.filter((s) => shops(s) >= COMMON * most).sort((a, b) => far(a) - far(b) || shops(b) - shops(a) || a.ml - b.ml);
  return common[0]?.ml ?? null;
}

/** How many shops list each size, whether or not their price for it is clear */
function shopsListing(offers: Priced[]): Map<number, number> {
  const shops = new Map<number, Set<string>>();
  for (const offer of offers) shops.set(offer.ml, (shops.get(offer.ml) ?? new Set<string>()).add(offer.shop));
  return new Map([...shops].map(([ml, listing]) => [ml, listing.size]));
}

/**
 * What `ml` of the perfume costs: the shops' price when they list that size, otherwise
 * scaled from the sizes they list (see the head of this file). A bottle is never worked
 * out from samples alone: a sample's price says little about a bottle's.
 */
export function estimate(sizes: SizePrice[], ml: number): Estimate | null {
  const listed = sizes.find((s) => s.ml === ml);
  if (listed) return { ml, price: listed.price, basis: 'shops', low: listed.low, high: listed.high, shops: listed.shops };
  const from = ml >= BOTTLE_ML ? sizes.filter((s) => s.ml >= BOTTLE_ML) : sizes;
  if (from.length === 0) return null;
  let sum = 0, weight = 0;
  for (const size of from) {
    const power = Math.min(size.ml, ml) < BOTTLE_ML ? WITH_SMALL : BETWEEN_BOTTLES;
    const w = size.shops / (1 + Math.abs(Math.log(ml / size.ml))) ** 2;
    sum += w * Math.log(size.price * (ml / size.ml) ** power);
    weight += w;
  }
  return { ml, price: Math.exp(sum / weight), basis: 'scaled' };
}

// ---------- exchange rates ----------

export interface Rates {
  /** The day the rates are of */
  day: string;
  /** Units of each currency per euro */
  perEuro: Record<string, number>;
}

const RATES_URL = 'https://www.ecb.europa.eu/stats/eurofxref/eurofxref-daily.xml';
/** New rates come once every working day, in the afternoon: looked for a few times a day */
const RATES_FRESH = 6 * HOUR;
const RATES_RETRY = HOUR;
/** The file lists about thirty currencies; far fewer means it is something else */
const MIN_CURRENCIES = 20;

const rateSource = new Upstream('rates', new URL(RATES_URL).origin, {
  budget: [[HOUR, 4, 4], [DAY, 12, 12]],
  gapMs: 1000,
  pauseMs: 6 * HOUR * 1000,
  maxPauseMs: DAY * 1000,
});

/** The bank's daily file: `<Cube time="2026-12-01">` around one `<Cube currency="USD" rate="1.16"/>` per currency. */
export function parseRates(xml: string): Rates | null {
  const day = xml.match(/<Cube\s+time=["'](\d{4}-\d{2}-\d{2})["']/)?.[1];
  if (!day) return null;
  const perEuro: Record<string, number> = { EUR: 1 };
  for (const m of xml.matchAll(/<Cube\s+currency=["']([A-Z]{3})["']\s+rate=["']([\d.]+)["']/g)) {
    const rate = parseFloat(m[2]);
    if (rate > 0 && Number.isFinite(rate)) perEuro[m[1]] = rate;
  }
  return Object.keys(perEuro).length >= MIN_CURRENCIES && perEuro.USD ? { day, perEuro } : null;
}

/** The exchange rates last read, if any. */
export function rates(): Rates | null {
  const row = rawDb().prepare("SELECT day, rates FROM exchange_rates WHERE base = 'EUR' AND rates IS NOT NULL").get() as { day: string; rates: string } | undefined;
  return row ? { day: row.day, perEuro: JSON.parse(row.rates) as Record<string, number> } : null;
}

/** Read the exchange rates again when they are a few hours old. Never throws. */
export async function refreshRates(): Promise<void> {
  const row = rawDb().prepare("SELECT fetched_at, tried_at FROM exchange_rates WHERE base = 'EUR'").get() as { fetched_at: number | null; tried_at: number } | undefined;
  if (row && (now() - (row.fetched_at ?? 0) < RATES_FRESH || now() - row.tried_at < RATES_RETRY)) return;
  try {
    const res = await rateSource.get(RATES_URL, 'background');
    const read = res.status === 200 ? parseRates(res.body) : null;
    if (!read) throw new Error(`unreadable answer (HTTP ${res.status})`);
    rawDb().prepare(`
      INSERT INTO exchange_rates (base, day, rates, fetched_at) VALUES ('EUR', ?, ?, ?)
      ON CONFLICT(base) DO UPDATE SET day = excluded.day, rates = excluded.rates, fetched_at = excluded.fetched_at
    `).run(read.day, JSON.stringify(read.perEuro), now());
  } catch (err) {
    // Not asked at all (pace limit): looking again costs nothing
    if (err instanceof SourceBusyError) return;
    rawDb().prepare(`
      INSERT INTO exchange_rates (base, tried_at) VALUES ('EUR', ?)
      ON CONFLICT(base) DO UPDATE SET tried_at = excluded.tried_at
    `).run(now());
    logger.warn(`Exchange rates could not be read: ${(err as Error).message}`);
  }
}

/** Keep the exchange rates fresh: a look shortly after the start, then every hour. */
export function startRates(): void {
  const look = () => void refreshRates();
  setTimeout(look, 30 * 1000).unref();
  setInterval(look, HOUR * 1000).unref();
}

/** An amount in another currency; null when a rate is missing. */
export function convert(amount: number, from: string, to: string, table: Rates | null): number | null {
  if (from === to) return amount;
  const a = table?.perEuro[from], b = table?.perEuro[to];
  return a && b ? (amount / a) * b : null;
}

// ---------- storage ----------

/**
 * How a perfume's offers in a market were found: on the shop list the first source keeps
 * for the perfume (`list`), or, for a perfume no shop list carries, on shops' own pages
 * found by a web search (`search`, webPrices.ts).
 */
export type Via = 'list' | 'search';

/** Where offers found one way are kept, and for how long */
interface Kept {
  table: 'market_offers' | 'web_offers';
  unverified?: number;
  /** Stored offers are read again when they are this old */
  fresh: number;
  /** ...and a reading that failed is tried again after this long (`failures`: how many failed running) */
  retry: (failures: number) => number;
  /** Whether each reading's prices go into the price history */
  history: boolean;
  /**
   * Whether the last offers seen are let go when a second reading running finds none.
   * A shop list's last offers stay for good (a perfume no longer made keeps the price it
   * was last sold for). What a search found is noisier, and has no list behind it that
   * someone keeps: twice nothing, and it is gone.
   */
  forgets: boolean;
}

/** A shop list is read again after a week, and a failed reading tried again after six hours */
const OFFERS_FRESH = 7 * DAY;
const KEPT: Record<Via, Kept> = {
  list: { table: 'market_offers', fresh: OFFERS_FRESH, retry: () => 6 * HOUR, history: true, forgets: false },
  // A search costs money, and what it finds changes slowly: asked again after a month. One
  // that failed is tried again a day on, then two, four: a perfume the search always
  // fails on costs one search a month in the end, not one a day.
  search: { table: 'web_offers', unverified: 7 * DAY, fresh: 30 * DAY, retry: (failures) => Math.min(DAY * 2 ** Math.max(failures - 1, 0), 30 * DAY), history: false, forgets: true },
};

export interface Held {
  /** Null when the offers were never read (only tried); empty when no shop of the market ever listed it */
  offers: Offer[] | null;
  /** When the page was last read, in seconds */
  at: number | null;
  /**
   * When these offers were on the page. Earlier than `at` when the shops have since stopped
   * listing the perfume: the offers are then the last ones seen.
   */
  seenAt: number | null;
  /** Whether the last reading that worked is less than a week old */
  fresh: boolean;
  /** Whether they should be read (again) now: no longer fresh, and no failed reading in the last hours */
  due: boolean;
  /** Readings that failed one after another since the last one that worked */
  failures: number;
  /** After a failed reading: in how many seconds it is tried again (0 when it can be now) */
  retryIn: number;
}

export function held(id: number, market: Market, via: Via = 'list'): Held | null {
  const kept = KEPT[via];
  const row = rawDb().prepare(`SELECT offers, seen_at, fetched_at, tried_at, failures FROM ${kept.table} WHERE id = ? AND market = ?`).get(id, market) as
    { offers: string | null; seen_at: number | null; fetched_at: number | null; tried_at: number; failures: number } | undefined;
  if (!row) return null;
  const retryIn = Math.max(0, kept.retry(row.failures) - (now() - row.tried_at));
  let offers = row.offers ? JSON.parse(row.offers) as Offer[] : null;
  const unverified = offers?.some(o => o.verified === false);
  const expired = unverified && kept.unverified !== undefined && now() - (row.seen_at ?? row.fetched_at ?? 0) >= kept.unverified;
  if (expired && offers) {
    offers = offers.filter(o => o.verified !== false);
    if (!offers.length) offers = null;
  }
  const fresh = !expired && now() - (row.fetched_at ?? 0) < kept.fresh;
  return {
    offers,
    at: row.fetched_at,
    seenAt: row.seen_at,
    fresh,
    due: !fresh && retryIn === 0,
    failures: row.failures,
    retryIn,
  };
}

/** Whether the shops listed the perfume at the last reading: false when the stored offers are the last ones seen before */
export const listedNow = (stored: Held): boolean => !(stored.seenAt && stored.at && stored.seenAt < stored.at);

/** After this many failed readings in a row a market's page is passed over as if it listed nothing (and still tried again) */
const GIVEN_UP = 3;

/**
 * Whether a market has said what it has to say about a perfume for now: its offers are
 * stored (also old ones, which are read again behind the answer), or a reading less than
 * a week old found none, or its page failed so often that it is passed over. Until then
 * an answer from another market is not final: the caller is told to ask again. (A market
 * that listed nothing a week ago and could not be read since is not settled: "nothing"
 * is then only what it said last week.)
 */
export function settled(stored: Held | null): boolean {
  if (!stored) return false;
  if (stored.offers?.length) return true;
  return (stored.offers !== null && stored.fresh) || stored.failures >= GIVEN_UP;
}

/**
 * Keep what a market's shops ask for a perfume, as just read. An empty list where offers
 * are stored means the shops stopped listing it: the stored offers stay as the last ones
 * seen, with the day they were seen, and only the day of this reading moves. (A perfume
 * that is no longer made keeps the price it was last sold for; and one page that comes
 * back empty by mistake wipes nothing.) An empty list where nothing is stored is kept as
 * "no shop of this market offers it". Each size's price is also added to the history.
 */
export function store(id: number, offers: Offer[], market: Market, via: Via = 'list'): void {
  const db = rawDb();
  const kept = KEPT[via];
  const at = now();
  if (offers.length === 0) {
    // The reading before this one found none either when the offers were last seen before
    // it was made: `seen_at` earlier than `fetched_at`
    db.prepare(`
      INSERT INTO ${kept.table} (id, market, offers, fetched_at) VALUES (?, ?, '[]', ?)
      ON CONFLICT(id, market) DO UPDATE SET
        offers = CASE WHEN ? AND seen_at IS NOT NULL AND seen_at < fetched_at THEN '[]' ELSE COALESCE(NULLIF(offers, '[]'), '[]') END,
        fetched_at = excluded.fetched_at, failures = 0
    `).run(id, market, at, kept.forgets ? 1 : 0);
    return;
  }
  db.prepare(`
    INSERT INTO ${kept.table} (id, market, offers, seen_at, fetched_at) VALUES (?, ?, ?, ?, ?)
    ON CONFLICT(id, market) DO UPDATE SET offers = excluded.offers, seen_at = excluded.seen_at, fetched_at = excluded.fetched_at, failures = 0
  `).run(id, market, JSON.stringify(offers), at, at);
  if (!kept.history) return;
  const day = new Date(at * 1000).toISOString().slice(0, 10);
  const currency = marketCurrency(market);
  const add = db.prepare(`
    INSERT INTO price_history (id, market, day, ml, price, low, high, shops, currency) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)
    ON CONFLICT(id, market, day, ml) DO UPDATE SET price = excluded.price, low = excluded.low, high = excluded.high, shops = excluded.shops
  `);
  for (const size of bySize(offers.filter((offer) => offer.currency === currency))) {
    add.run(id, market, day, size.ml, cents(size.price), cents(size.low), cents(size.high), size.shops, currency);
  }
}

/** The offers could not be read: what is stored stays, the failure is counted, and they are not asked for again for a while. */
export function storeUnread(id: number, market: Market, via: Via = 'list'): void {
  rawDb().prepare(`
    INSERT INTO ${KEPT[via].table} (id, market, tried_at, failures) VALUES (?, ?, ?, 1)
    ON CONFLICT(id, market) DO UPDATE SET tried_at = excluded.tried_at, failures = failures + 1
  `).run(id, market, now());
}

/**
 * Once, at the first start with markets: the offers stored before (table `price_offers`,
 * API 2.8 and 2.9) become those of `market`, the one this server read by itself. They
 * were read by the rules of then, so they are put through today's (the perfume's own
 * bottle only, sizes as they are read now) and dated a week older than they are: each
 * answers at once and is read again behind its first answer. What is already stored for
 * a market stays. The old table is left as it is, for the release before this one.
 * Returns how many perfumes were taken over.
 */
export function takeOver(market: Market, soldAs: (id: number) => Sold | null): number {
  let taken = 0;
  runOnce('offers-by-market', () => {
    const db = rawDb();
    const rows = db.prepare('SELECT id, offers, fetched_at, tried_at FROM price_offers').all() as Array<{ id: number; offers: string | null; fetched_at: number | null; tried_at: number }>;
    const put = db.prepare('INSERT OR IGNORE INTO market_offers (id, market, offers, seen_at, fetched_at, tried_at) VALUES (?, ?, ?, ?, ?, ?)');
    for (const row of rows) {
      const read = row.offers ? (JSON.parse(row.offers) as Offer[]).map((offer) => ({ ...offer, ml: sizeInMl(`${offer.ml} ml`) ?? offer.ml })) : null;
      const sold = soldAs(row.id);
      const own = read && sold ? ownOffers(read, sold) : read;
      put.run(row.id, market, own ? JSON.stringify(own) : null, own?.length ? row.fetched_at : null, row.fetched_at === null ? null : row.fetched_at - OFFERS_FRESH, row.tried_at);
    }
    taken = rows.length;
  });
  return taken;
}

/** One day's price of one size in one market, as the history keeps it */
export interface PricePoint { day: string; ml: number; price: number; low: number; high: number; shops: number; currency: string }

/** What a market's shops asked for a perfume on the days it was read, oldest first. */
export function history(id: number, market: Market): PricePoint[] {
  return rawDb().prepare('SELECT day, ml, price, low, high, shops, currency FROM price_history WHERE id = ? AND market = ? ORDER BY day, ml').all(id, market) as PricePoint[];
}

// ---------- the answer ----------

export interface Prices {
  converted?: true;
  verified?: false;
  id: number;
  /** The currency of every amount here; null when no price is known and none was asked for */
  currency: string | null;
  /** Whose shops the prices are from; absent when no price is known */
  market?: Market;
  /** How they were found: on a shop list, or by a web search for a perfume no list carries. Absent when no price is known */
  via?: Via;
  /** When these prices were on the shops' pages */
  asOf?: string;
  /**
   * False when the shops have since stopped listing the perfume: the prices are then the
   * last ones seen, on `asOf`. Absent when no price is known.
   */
  listed?: boolean;
  /** The day of the exchange rate, when amounts were converted */
  rateDay?: string;
  /** What the size asked for (or else the usual bottle) costs; null when that is not known */
  estimate: Estimate | null;
  sizes: SizePrice[];
  offers: Priced[];
}

/** The currency most of the offers are in. */
export function mainCurrency(offers: Offer[]): string | null {
  const count = new Map<string, number>();
  for (const offer of offers) count.set(offer.currency, (count.get(offer.currency) ?? 0) + 1);
  return [...count].sort((a, b) => b[1] - a[1] || a[0].localeCompare(b[0]))[0]?.[0] ?? null;
}

/** Whether amounts for this answer have to be converted: then exchange rates are needed. */
export function needsRates(stored: Held | null, currency?: string): boolean {
  const offers = stored?.offers ?? [];
  const target = currency ?? mainCurrency(offers);
  return offers.some((offer) => offer.currency !== target);
}

/**
 * Whether a market's stored offers give a price for `ml` (with no size: for the usual
 * bottle). When they do not, the other market is asked.
 */
export function givesPrice(stored: Held | null, ml: number | undefined): boolean {
  const sizes = bySize(stored?.offers ?? []);
  const size = ml ?? usualSize(sizes, shopsListing(stored?.offers ?? []));
  return size !== null && estimate(sizes, size) !== null;
}

/**
 * A perfume's prices as they are answered, from one market's stored offers: in `currency`
 * (default: the one the shops ask in), with the estimate for `ml` (default: the usual
 * bottle). `market` says whose shops they are. Offers whose currency cannot be converted
 * are left out.
 */
export function answer(id: number, stored: Held | null, options: { ml?: number; currency?: string }, table: Rates | null, market?: Market, via: Via = 'list'): Prices {
  const offers = stored?.offers ?? [];
  const currency = options.currency ?? mainCurrency(offers);
  if (!currency || offers.length === 0) return { id, currency: currency ?? null, estimate: null, sizes: [], offers: [] };
  let converted = false;
  const priced = perShop(offers.flatMap((offer) => {
    const price = convert(offer.price, offer.currency, currency, table);
    if (price === null) return [];
    converted ||= offer.currency !== currency;
    return [{ shop: offer.shop, ml: offer.ml, price }];
  }));
  const sizes = bySize(priced);
  const ml = options.ml ?? usualSize(sizes, shopsListing(offers));
  const found = ml ? estimate(sizes, ml) : null;
  const rounded = <T extends { price: number; low?: number; high?: number }>(value: T): T => ({
    ...value, price: cents(value.price),
    ...(value.low !== undefined ? { low: cents(value.low) } : {}), ...(value.high !== undefined ? { high: cents(value.high) } : {}),
  });
  const from = found ? sizes.filter(s => found.basis === 'shops' ? s.ml === found.ml : found.ml < BOTTLE_ML || s.ml >= BOTTLE_ML) : [];
  const unverified = offers.some(o => o.verified === false && from.some(s => s.ml === o.ml) && priced.some(p => p.ml === o.ml && p.shop === o.shop));
  const seen = stored?.seenAt ?? stored?.at ?? null;
  return {
    id,
    currency,
    ...(market ? { market, via } : {}),
    ...(unverified ? { verified: false as const } : {}),
    ...(seen ? { asOf: new Date(seen * 1000).toISOString() } : {}),
    listed: !stored || listedNow(stored),
    ...(converted && table ? { converted: true as const, rateDay: table.day } : {}),
    estimate: found ? rounded(found) : null,
    sizes: sizes.map(rounded),
    offers: priced.map(rounded),
  };
}
