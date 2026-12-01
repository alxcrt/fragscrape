/**
 * What a perfume costs.
 *
 * Beside each perfume page the first source keeps a page of shop offers: one shop's price
 * for one bottle size per offer, every size on one page. Read from this server they are
 * the offers of US online shops, in dollars (a few come without a currency sign). So one
 * request per perfume gives what each size costs, and it is made only when a price is
 * asked for: offers are stored and read again when a week old.
 *
 * From the offers:
 * - per size, the middle of the shops' prices (a shop counts once per size, with its
 *   lowest price), and the lowest and highest;
 * - for a size no shop lists, an estimate scaled from the sizes that are listed.
 *
 * The scaling was measured on the offers of 30 perfumes (1 December 2026), hiding one size
 * at a time: between bottles a price grows with size to the power 0.55 (twice the perfume
 * costs about 1.46 times as much); towards a sample or travel size the power is nearer
 * 0.8. Scaled from every listed bottle size at once, weighted by how many shops list it
 * and how near it is, the estimate was within 15% of the real price for half the sizes
 * and within 35% for four in five. The two neighbouring sizes alone came out the same
 * (14% and 35%), and with them one shop's odd price for a size decides the whole estimate.
 *
 * Amounts in another currency use the European Central Bank's daily reference rates
 * (one small file, read a few times a day).
 */
import * as cheerio from 'cheerio';
import logger from '../utils/logger';
import { rawDb } from './catalog';
import { normalizeText } from './normalize';
import { SourceBusyError, Upstream } from './upstream';

const HOUR = 60 * 60;
const DAY = 24 * HOUR;
const now = () => Math.floor(Date.now() / 1000);
const cents = (amount: number) => Math.round(amount * 100) / 100;

// ---------- offers ----------

export interface Offer {
  shop: string;
  /** Bottle size in millilitres */
  ml: number;
  price: number;
  currency: string;
  /** The shop's own page for it, when the offer's link names one */
  link: string | null;
}

/** Every offer of a perfume on one page, whichever size was looked at last. */
export const offersUrl = (perfumeUrl: string) => `${perfumeUrl}/prices?provider=&order=prog_name&reset=1`;
/** Text every offers page carries, also one without offers */
export const OFFERS_MARK = 'prices-header';

const SIGNS: Record<string, string> = { $: 'USD', '€': 'EUR', '£': 'GBP' };
/** The offers this server is shown are US shops': an offer without a currency sign is in dollars */
const UNSIGNED = 'USD';
const ML_PER_OZ = 29.5735;
/** An ounce size is the round millilitre size it stands for when that is this near (3.4 oz is 100 ml) */
const ROUND_WITHIN = 0.04;
const MAX_ML = 2000;
const MAX_PRICE = 100000;

/** An amount as a bottle size in millilitres, or null when it is none. */
function millilitres(amount: number, unit: 'ml' | 'cl' | 'oz'): number | null {
  let ml = unit === 'cl' ? amount * 10 : amount;
  if (unit === 'oz') {
    ml = amount * ML_PER_OZ;
    const round = Math.round(ml / 5) * 5;
    if (ml >= 10 && Math.abs(round - ml) / ml <= ROUND_WITHIN) ml = round;
  }
  ml = ml < 20 ? Math.round(ml * 2) / 2 : Math.round(ml);
  return ml > 0 && ml <= MAX_ML ? ml : null;
}

/** A size label in millilitres: "100 ml" is 100, "3.4 oz" is 100, "0.27 oz" is 8. Null for anything else. */
export function sizeInMl(label: string): number | null {
  const m = label.trim().match(/^(\d+(?:[.,]\d+)?)\s*(ml|oz)$/i);
  return m ? millilitres(parseFloat(m[1].replace(',', '.')), m[2].toLowerCase() as 'ml' | 'oz') : null;
}

/**
 * A number and a unit of volume anywhere in a text: "100ml", "3.4 FL.OZ.", ".5 oz",
 * "0.068 fl oz", "10 cl", "1.7 US fl oz". Never the tail of a longer number: "1,000 ml"
 * and "1.014 fl oz" are not read at all, where "000 ml" or "14 fl oz" would be a wrong size.
 * A full stop before the number is a decimal point only after a space (".25 fl oz"), not
 * after a word ("PARFUM.50ML" is 50 ml).
 */
const SIZE_IN_TEXT = /(?<!\d)(?<!\d[.,])(0[.,]\d{1,3}|(?<!\w)\.\d{1,3}|\d{1,4}[.,]\d{1,2}|\d{1,4})\s*(mls?|cl|(?:u\.?s\.?\s*)?fl\.?\s*oz|oz)(?![a-z])/gi;

/**
 * The bottle size a text names, in millilitres: what a label or a box says beside the
 * perfume's name ("CREED AVENTUS eau de parfum 100ml", "50 ml e 1.7 FL.OZ."). A label
 * prints the size in millilitres and again in ounces, rounded: the millilitres are taken,
 * the ounces only when there are no millilitres. Null when the text names no size, or
 * different ones (a set: "100 ml + 10 ml"), where which one is the bottle cannot be said.
 */
export function sizeInText(text: string): number | null {
  const metric = new Set<number>();
  const ounces = new Set<number>();
  for (const m of text.matchAll(SIZE_IN_TEXT)) {
    const unit = m[2].toLowerCase();
    const ml = millilitres(parseFloat(m[1].replace(',', '.')), unit.endsWith('oz') ? 'oz' : unit === 'cl' ? 'cl' : 'ml');
    if (ml !== null) (unit.endsWith('oz') ? ounces : metric).add(ml);
  }
  const named = metric.size > 0 ? metric : ounces;
  return named.size === 1 ? [...named][0] : null;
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
 * (gift sets, "1 piece") are left out: nothing says how much perfume they are.
 */
export function parseOffers(html: string): Offer[] {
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
    const currency = sign ? SIGNS[sign] : UNSIGNED;
    if (!shop || !ml || !currency || !(price > 0 && price < MAX_PRICE)) return;
    offers.push({ shop, ml, price, currency, link: shopLink(card.attr('href')) });
  });
  return offers;
}

/** Fewer shop pages than this say too little about whose offers they are */
const MIN_NAMED = 3;

/**
 * Whether the offers are this perfume's own, as far as the shops' page addresses tell.
 *
 * The first source has answered a marked address with another perfume's data under the
 * requested perfume's name (service.ts); another perfume's prices would be as wrong. A
 * shop's page address spells out the product ("…/dior-sauvage-edt-spray-1-oz…"): on the
 * 30 pages measured, 154 of 155 such addresses carried the perfume's name. So when
 * several can be read and fewer than a third carry a word of the name, the offers are
 * taken for another perfume's.
 */
export function offersBelong(offers: Offer[], name: string): boolean {
  const compact = (text: string) => normalizeText(text).replace(/ /g, '');
  const whole = compact(name);
  const words = normalizeText(name).split(' ').filter((w) => w.length >= 4);
  if (whole.length < 3 && words.length === 0) return true;
  const pages = offers.flatMap((offer) => {
    if (!offer.link) return [];
    const { pathname, search } = new URL(offer.link);
    try { return [compact(decodeURIComponent(pathname + search))]; } catch { return [compact(pathname + search)]; }
  });
  if (pages.length < MIN_NAMED) return true;
  const naming = pages.filter((page) => (whole.length >= 3 && page.includes(whole)) || words.some((w) => page.includes(w))).length;
  return naming * 3 >= pages.length;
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

/** One price per shop and size (its lowest), smallest size first, cheapest first. */
function perShop(offers: Priced[]): Priced[] {
  const lowest = new Map<string, Priced>();
  for (const offer of offers) {
    const key = `${offer.ml} ${offer.shop}`;
    const held = lowest.get(key);
    if (!held || offer.price < held.price) lowest.set(key, { shop: offer.shop, ml: offer.ml, price: offer.price });
  }
  return [...lowest.values()].sort((a, b) => a.ml - b.ml || a.price - b.price || a.shop.localeCompare(b.shop));
}

/**
 * Whether a size's price fits the other sizes. A size that a single shop lists, for less
 * than any shop asks for a smaller bottle or more than any shop asks for a larger one, is
 * most likely another product filed under this perfume (one shop's "2.5 oz" at 241 where
 * four shops ask 265 to 386 for 1.7 oz). Only sizes that several shops list are measured
 * against: one shop's price for one size cannot rule out another's.
 */
function inLine(size: SizePrice, sizes: SizePrice[]): boolean {
  if (size.shops > 1) return true;
  return !sizes.some((other) => other.shops > 1
    && ((other.ml < size.ml && size.price < other.low) || (other.ml > size.ml && size.price > other.high)));
}

/**
 * What each size costs across the shops, smallest size first. A size whose only price is
 * out of line with the other sizes (inLine) is left out.
 */
export function bySize(offers: Priced[]): SizePrice[] {
  const prices = new Map<number, number[]>();
  for (const offer of perShop(offers)) prices.set(offer.ml, [...(prices.get(offer.ml) ?? []), offer.price]);
  const sizes = [...prices].map(([ml, asked]) => {
    const middle = asked.length >> 1;
    const price = asked.length % 2 ? asked[middle] : (asked[middle - 1] + asked[middle]) / 2;
    return { ml, price, low: asked[0], high: asked[asked.length - 1], shops: asked.length };
  });
  return sizes.filter((size) => inLine(size, sizes));
}

/** Below this many millilitres a size is a sample or a travel spray, priced unlike a bottle */
const BOTTLE_ML = 15;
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
export function usualSize(sizes: SizePrice[]): number | null {
  const bottles = sizes.filter((s) => s.ml >= BOTTLE_ML);
  const most = Math.max(0, ...bottles.map((s) => s.shops));
  const far = (s: SizePrice) => Math.abs(Math.log(s.ml / 100));
  const common = bottles.filter((s) => s.shops >= COMMON * most).sort((a, b) => far(a) - far(b) || b.shops - a.shops || a.ml - b.ml);
  return common[0]?.ml ?? null;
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

/** Stored offers are read again when they are this old */
const OFFERS_FRESH = 7 * DAY;
/** ...and a reading that failed is tried again after this long */
const OFFERS_RETRY = 6 * HOUR;

export interface Held {
  /** Null when the offers were never read (only tried) */
  offers: Offer[] | null;
  /** When they were read, in seconds */
  at: number | null;
  /** Whether they should be read (again) now */
  due: boolean;
}

export function held(id: number): Held | null {
  const row = rawDb().prepare('SELECT offers, fetched_at, tried_at FROM price_offers WHERE id = ?').get(id) as
    { offers: string | null; fetched_at: number | null; tried_at: number } | undefined;
  if (!row) return null;
  return {
    offers: row.offers ? JSON.parse(row.offers) as Offer[] : null,
    at: row.fetched_at,
    due: now() - (row.fetched_at ?? 0) >= OFFERS_FRESH && now() - row.tried_at >= OFFERS_RETRY,
  };
}

/** Keep a perfume's offers (an empty list: no shop offers it). */
export function store(id: number, offers: Offer[]): void {
  rawDb().prepare(`
    INSERT INTO price_offers (id, offers, fetched_at) VALUES (?, ?, ?)
    ON CONFLICT(id) DO UPDATE SET offers = excluded.offers, fetched_at = excluded.fetched_at
  `).run(id, JSON.stringify(offers), now());
}

/** The offers could not be read: what is stored stays, and they are not asked for again for a while. */
export function storeUnread(id: number): void {
  rawDb().prepare(`
    INSERT INTO price_offers (id, tried_at) VALUES (?, ?)
    ON CONFLICT(id) DO UPDATE SET tried_at = excluded.tried_at
  `).run(id, now());
}

// ---------- the answer ----------

export interface Prices {
  id: number;
  /** The currency of every amount here; null when no price is known and none was asked for */
  currency: string | null;
  /** When the shops' prices were read */
  asOf?: string;
  /** The day of the exchange rate, when amounts were converted */
  rateDay?: string;
  /** What the size asked for (or else the usual bottle) costs; null when that is not known */
  estimate: Estimate | null;
  sizes: SizePrice[];
  offers: Priced[];
}

/** The currency most of the offers are in. */
function mainCurrency(offers: Offer[]): string | null {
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
 * A perfume's prices as they are answered: in `currency` (default: the one the shops ask
 * in), with the estimate for `ml` (default: the usual bottle). Offers whose currency
 * cannot be converted are left out.
 */
export function answer(id: number, stored: Held | null, options: { ml?: number; currency?: string }, table: Rates | null): Prices {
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
  const ml = options.ml ?? usualSize(sizes);
  const found = ml ? estimate(sizes, ml) : null;
  const rounded = <T extends { price: number; low?: number; high?: number }>(value: T): T => ({
    ...value, price: cents(value.price),
    ...(value.low !== undefined ? { low: cents(value.low) } : {}), ...(value.high !== undefined ? { high: cents(value.high) } : {}),
  });
  return {
    id,
    currency,
    ...(stored?.at ? { asOf: new Date(stored.at * 1000).toISOString() } : {}),
    ...(converted && table ? { rateDay: table.day } : {}),
    estimate: found ? rounded(found) : null,
    sizes: sizes.map(rounded),
    offers: priced.map(rounded),
  };
}
