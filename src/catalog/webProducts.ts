import { z } from 'zod';
import * as cheerio from 'cheerio';
import type { Element } from 'domhandler';
import { sizesInText, MAX_PRICE, BOTTLE_ML, ownOffers, Offer, Sold, Rates, convert } from './prices';
import { Market, marketCurrency } from './markets';
import { marketOffers } from './webOffers';
import { normalizeText, tokenize, tokenWeight, strength } from './normalize';

const money = z.object({ amount: z.number().positive().lt(MAX_PRICE), currency: z.string().regex(/^[A-Z]{3}$/) });
const path = z.object({
  names: z.array(z.string()), brands: z.array(z.string()),
  price: money.nullable(), size: z.number().positive().nullable(),
  availability: z.string().nullable(), conditions: z.array(z.string()), validUntil: z.array(z.string()), validFrom: z.array(z.string()),
});
const product = z.object({ name: z.string(), brand: z.string().nullable(), offers: z.array(path) });
type ProductPath = z.infer<typeof path>;
export type ShopProduct = z.infer<typeof product>;

type Node = Record<string, unknown>;
const object = z.record(z.string(), z.unknown());
const nodeOf = (v: unknown): Node | null => { const p = object.safeParse(v); return p.success ? p.data : null; };
const array = (v: unknown): unknown[] => v == null ? [] : Array.isArray(v) ? v : [v];
const term = (v: string): string => v.replace(/^https?:\/\/schema.org\//, '');
const types = (n: Node): string[] => array(n['@type']).filter((t): t is string => typeof t === 'string').map(term);
const PRODUCTS = new Set(['Product', 'ProductGroup', 'ProductModel', 'IndividualProduct', 'SomeProducts']);
const LISTS = new Set(['ItemList', 'ListItem', 'OfferCatalog', 'CollectionPage', 'SearchResultsPage']);
const text = (v: unknown): string | null => {
  if (typeof v === 'string') return v.replace(/\s+/g, ' ').trim() || null;
  if (typeof v === 'number') return String(v);
  const n = nodeOf(v);
  return n ? text(n.name ?? n['@value'] ?? n.value) : null;
};
function amount(v: unknown): number | null {
  if (typeof v === 'number') return Number.isFinite(v) ? v : null;
  if (typeof v !== 'string') return null;
  const s = v.trim();
  // Schema prices are decimal scalars. A comma decimal is accepted, never currency prose.
  if (/^\d+(?:[.,]\d{1,2})?$/.test(s)) return Number(s.replace(',', '.'));
  if (/^\d{1,3}(?:\.\d{3})+,\d{1,2}$/.test(s)) return Number(s.replace(/\./g, '').replace(',', '.'));
  if (/^\d{1,3}(?:,\d{3})+\.\d{1,2}$/.test(s)) return Number(s.replace(/,/g, ''));
  return null;
}
function priceOf(n: Node): { price: ProductPath['price']; spec?: Node } {
  if (types(n).includes('AggregateOffer') || n.referenceQuantity != null || n.eligibleQuantity != null || n.validForMemberTier != null || n.eligibleCustomerType != null) return { price: null };
  let spec: Node | undefined;
  let value = n.price, currency = n.priceCurrency;
  if (value == null) {
    const specs = array(n.priceSpecification).map(nodeOf).filter((s): s is Node => !!s)
      .filter(s => s.referenceQuantity == null && s.validForMemberTier == null && s.eligibleCustomerType == null && (s.priceType == null || text(s.priceType) === 'SalePrice' || text(s.priceType) === 'https://schema.org/SalePrice' || text(s.priceType) === 'http://schema.org/SalePrice'));
    if (specs.length !== 1) return { price: null };
    spec = specs[0];
    value = specs[0].price; currency = specs[0].priceCurrency ?? currency;
  }
  const parsed = money.safeParse({ amount: amount(value), currency: text(currency)?.toUpperCase() });
  return { price: parsed.success ? parsed.data : null, spec };
}
const UNITS: Record<string, string> = { mlt: 'ml', ml: 'ml', clt: 'cl', cl: 'cl', oza: 'oz', oz: 'oz', 'fl oz': 'oz', floz: 'oz' };
const SIZE_PROPERTY = /size|inhalt|volum|conten|gr(ö|oe)(ß|ss)e|capaci|f(ü|ue)llmenge|menge|taille|format|quantit|inhoud|tama(ñ|n)o|dimension/i;
const PACK = /\d+\s*[x×]\s*\d+(?:[.,]\d+)?\s*(?:ml|cl|(?:fl\.?\s*)?oz)\b/i;
function sizeText(value: string): { stated: boolean; size: number | null } {
  const { metric, ounces } = sizesInText(value, true);
  const sizes = new Set([...metric, ...ounces]);
  return { stated: PACK.test(value) || sizes.size > 0, size: !PACK.test(value) && sizes.size === 1 ? [...sizes][0] : null };
}
function quantity(v: unknown): string {
  if (typeof v === 'string') return v.replace(/(\d)_(\d)/g, '$1.$2').replace(/_/g, ' ');
  const n = nodeOf(v);
  if (!n) return '';
  const unit = UNITS[(text(n.unitCode ?? n.unitText) ?? '').toLowerCase()];
  return unit ? `${text(n.value) ?? ''} ${unit}` : [text(n.name), text(n.value), text(n.description)].filter(Boolean).join(' ');
}
function sizeAt(n: Node): { stated: boolean; size: number | null } {
  const fields = ['size', 'netContent', 'hasMeasurement', 'weight'].flatMap(k => array(n[k]).map(quantity));
  for (const raw of array(n.additionalProperty)) {
    const p = nodeOf(raw);
    if (p && (SIZE_PROPERTY.test(text(p.name ?? p.propertyID) ?? '') || sizeText(text(p.value) ?? '').stated)) fields.push(quantity(p));
  }
  const field = sizeText(fields.join(' '));
  return field.stated ? field : sizeText(text(n.name) ?? '');
}

/** Page records only. Offer paths retain their ancestry; page prose supplies no facts. */
export function readProducts(html: string): ShopProduct[] {
  const $ = cheerio.load(html);
  const roots: unknown[] = [];
  $('script[type="application/ld+json"]').slice(0, 100).each((_, el) => {
    try { roots.push(JSON.parse($(el).text())); } catch { /* Invalid blocks are unsupported. */ }
  });
  const micro = (el: Element, depth = 0): Node => {
    const n: Node = { '@type': ($(el).attr('itemtype') ?? '').split(/\s+/) };
    if (depth > 12) return n;
    $(el).find('[itemprop]').each((_, child) => {
      if ($(child).parents('[itemscope]').first()[0] !== el) return;
      const at = $(child);
      const v = at.attr('itemscope') !== undefined ? micro(child, depth + 1)
        : at.attr('content') ?? at.attr('href') ?? at.attr('src') ?? at.attr('datetime') ?? at.attr('value') ?? at.text();
      for (const k of (at.attr('itemprop') ?? '').split(/\s+/)) n[k] = k in n ? [...array(n[k]), v] : v;
    });
    return n;
  };
  $('[itemscope]').filter((_, el) => $(el).parents('[itemscope]').length === 0 || ($(el).attr('itemprop') == null && !$(el).parents('[itemscope]').toArray().some(p => ($(p).attr('itemtype') ?? '').split(/\s+/).some(t => LISTS.has(term(t)))))).slice(0, 100).each((_, el) => { roots.push(micro(el)); });
  const ids = new Map<string, Node>();
  const nodes: Node[] = [];
  let limited = false;
  function index(v: unknown, depth = 0): void {
    if (depth > 12 || nodes.length >= 2000) { limited = true; return; }
    if (Array.isArray(v)) { v.forEach(x => index(x, depth + 1)); return; }
    const n = nodeOf(v);
    if (!n) return;
    nodes.push(n);
    if (typeof n['@id'] === 'string' && Object.keys(n).length > 1) ids.set(n['@id'], n);
    Object.values(n).forEach(x => index(x, depth + 1));
  }
  roots.forEach(r => index(r));
  if (limited) return [];
  const resolve = (v: unknown): Node | null => {
    const n = nodeOf(v);
    return n && Object.keys(n).length === 1 && typeof n['@id'] === 'string' ? ids.get(n['@id']) ?? n : n;
  };
  const excluded = new Set<unknown>();
  function mark(v: unknown, depth = 0): void {
    if (depth > 12) return;
    if (Array.isArray(v)) { v.forEach(x => mark(x, depth + 1)); return; }
    const n = resolve(v);
    if (!n) return;
    if (typeof n['@id'] === 'string') excluded.add(n['@id']);
    // Embedded objects keep their own identity even when they have no @id.
    excluded.add(v);
    Object.values(n).forEach(x => mark(x, depth + 1));
  }
  for (const n of nodes) {
    if (types(n).some(t => LISTS.has(t))) Object.values(n).forEach(v => mark(v));
    for (const raw of [...array(n.hasVariant), ...array(n.model)]) {
      const variant = resolve(raw);
      if (variant && Object.keys(nodeOf(raw) ?? {}).length === 1 && typeof variant['@id'] === 'string') excluded.add(variant['@id']);
      if (raw && typeof raw === 'object') excluded.add(raw);
    }
  }
  const result: ShopProduct[] = [];
  const visited = new Set<unknown>();
  function offers(n: Node, parents: Node[], depth = 0): ProductPath[] {
    if (depth > 12) return [];
    const chain = [n, ...parents];
    const direct = array(n.offers).map(resolve).filter((o): o is Node => !!o).flatMap(o => types(o).includes('AggregateOffer') && o.offers ? array(o.offers).map(resolve).filter((v): v is Node => !!v) : [o]);
    const variants = ['hasVariant', 'model'].flatMap(k => array(n[k])).map(resolve).filter((o): o is Node => !!o);
    const paths = direct.map(o => {
      const item = resolve(o.itemOffered);
      const own = [o, ...(item ? [item] : [])];
      // A shared product name is not a size label for several prices or variants.
      const levels = [...own, ...(!variants.length && direct.length === 1 && !types(n).includes('ProductGroup') ? [n] : [])];
      const stated = levels.map(sizeAt).find(s => s.stated);
      const priced = priceOf(o);
      const constraints = [...own, ...chain, ...(priced.spec ? [priced.spec] : [])];
      return path.parse({
        names: [...own, ...chain].map(p => text(p.name)).filter((v): v is string => !!v),
        brands: [...own, ...chain].flatMap(p => array(p.brand ?? p.manufacturer).map(text)).filter((v): v is string => !!v),
        price: priced.price, size: stated?.size ?? null,
        availability: text(o.availability) ? term(text(o.availability)!) : null,
        conditions: constraints.flatMap(n => array(n.itemCondition).map(text)).filter((v): v is string => !!v).map(term),
        validUntil: constraints.flatMap(n => [text(n.priceValidUntil), text(n.validThrough)]).filter((v): v is string => !!v),
        validFrom: constraints.map(n => text(n.validFrom)).filter((v): v is string => !!v),
      });
    });
    return [...paths, ...variants.flatMap(v => offers(v, chain, depth + 1))];
  }
  function visit(v: unknown, depth = 0): void {
    if (depth > 12 || visited.has(v)) return;
    visited.add(v);
    if (Array.isArray(v)) { v.forEach(x => visit(x, depth + 1)); return; }
    const n = resolve(v);
    if (!n || excluded.has(v) || (typeof n['@id'] === 'string' && excluded.has(n['@id']))) return;
    if (types(n).some(t => LISTS.has(t))) return;
    if (types(n).some(t => PRODUCTS.has(t))) {
      result.push(product.parse({ name: text(n.name) ?? '', brand: text(n.brand ?? n.manufacturer), offers: offers(n, []) }));
      return;
    }
    // A standalone Offer must identify its item rather than borrow a page title.
    if (types(n).includes('Offer') && n.itemOffered) {
      const item = resolve(n.itemOffered);
      if (item) result.push(product.parse({ name: text(item.name) ?? '', brand: text(item.brand), offers: offers({ ...item, offers: n }, []) }));
      return;
    }
    Object.values(n).forEach(x => visit(x, depth + 1));
  }
  roots.forEach(r => visit(r));
  return result;
}


export interface JudgeAsk {
  sold: Sold;
  market: Market;
  names: (text: string) => boolean;
  knowsHouse: (brand: string) => boolean;
  at: number;
  table?: Rates | null;
}
type Refusal = 'another house' | 'house not named' | 'not named first' | 'not own bottle'
  | 'not a fragrance' | 'no single price' | 'another currency' | 'no single size'
  | 'below bottle size' | 'stock unstated' | 'not orderable' | 'not new' | 'expired'
  | 'invalid expiry' | 'not yet valid' | 'two prices for one size' | 'no product records';
export interface Judgement { offers: Offer[]; refused: Refusal[]; unresolved: boolean }
const CLOSED = new Set(['OutOfStock', 'SoldOut', 'Discontinued', 'InStoreOnly', 'Reserved', 'MadeToOrder']);
const expiry = z.union([z.iso.date(), z.iso.datetime({ offset: true })]);
const ORDERABLE = new Set(['InStock', 'LimitedAvailability', 'OnlineOnly', 'PreOrder', 'PreSale', 'BackOrder']);
const compact = (s: string) => normalizeText(s).replace(/ /g, '');
function brandSays(brand: string, ask: JudgeAsk): 'own' | 'other' | 'unknown' {
  const b = compact(brand), h = compact(ask.sold.house);
  if (b && h && (b.includes(h) || h.includes(b))) return 'own';
  return ask.knowsHouse(brand) ? 'other' : 'unknown';
}
export function identity(p: Pick<ProductPath, 'names' | 'brands'>, link: string, ask: JudgeAsk): Refusal | null {
  const brands = p.brands.map(b => brandSays(b, ask));
  if (brands.includes('other')) return 'another house';
  const ownBrand = brands.includes('own');
  const house = normalizeText(ask.sold.house);
  const names = p.names.filter(n => tokenize(n).some(w => tokenWeight(w) >= 1 && !/^\d+$/.test(w)));
  if (!names.length) return 'not named first';
  const known = new Set(tokenize(`${ask.sold.house} ${ask.sold.name} ${ask.sold.version ?? ''}`));
  for (const name of names) {
    const hasHouse = ` ${normalizeText(name)} `.includes(` ${house} `);
    if (!ownBrand && !hasHouse) return 'house not named';
    if (!ask.names(ownBrand && !hasHouse ? `${ask.sold.house} ${name}` : name)) return 'not named first';
    const candidate: Offer = { shop: '', ml: 100, price: 1, currency: '', link, title: name };
    if (!ownOffers([candidate], ask.sold, true).length) return 'not own bottle';
    const words = tokenize(name);
    if (strength(words.join(' '), true) === null && !words.every(w => known.has(w) || tokenWeight(w) < 1 || /^\d+$/.test(w))) return 'not a fragrance';
  }
  return null;
}
function offerRefusal(p: ProductPath, currency: string, at: number, table: Rates | null): Refusal | null {
  if (!p.price) return 'no single price';
  if (convert(p.price.amount, p.price.currency, currency, table) === null) return 'another currency';
  if (p.size === null) return 'no single size';
  if (p.size < BOTTLE_ML) return 'below bottle size';
  if (!p.availability) return 'stock unstated';
  if (!ORDERABLE.has(p.availability)) return CLOSED.has(p.availability) ? 'not orderable' : 'stock unstated';
  if (p.conditions.some(c => c !== 'NewCondition')) return 'not new';
  for (const until of p.validUntil) {
    if (!expiry.safeParse(until).success) return 'invalid expiry';
    const day = /^\d{4}-\d{2}-\d{2}$/.test(until);
    const end = Date.parse(day ? `${until}T23:59:59.999Z` : until);
    if (!Number.isFinite(end)) return 'invalid expiry';
    if (end < at) return 'expired';
  }
  for (const from of p.validFrom) {
    if (!expiry.safeParse(from).success) return 'invalid expiry';
    if (Date.parse(from) > at) return 'not yet valid';
  }
  return null;
}
const UNRESOLVED = new Set<Refusal>(['no product records', 'no single price', 'no single size', 'stock unstated', 'invalid expiry', 'two prices for one size']);

/** Offers from shop records only. */
export function judgeProducts(products: ShopProduct[], link: string, ask: JudgeAsk): Judgement {
  const refused: Refusal[] = products.length ? [] : ['no product records'];
  const currency = marketCurrency(ask.market);
  const matching: ProductPath[] = [];
  for (const product of products) for (const p of product.offers) {
    const why = identity(p, link, ask);
    const invalid = why ?? offerRefusal(p, currency, ask.at, ask.table ?? null);
    if (invalid) refused.push(invalid); else matching.push(p);
  }
  if (products.some(p => !p.offers.length)) refused.push('no single price');
  const preferred = marketOffers(matching.map(p => ({ ...p, currency: p.price!.currency })), ask.market, ask.table ?? null);
  const prices = new Map<number, Set<number>>();
  for (const p of preferred) if (p.size !== null && p.price) {
    const values = prices.get(p.size) ?? new Set<number>();
    values.add(Math.round(convert(p.price.amount, p.price.currency, currency, ask.table ?? null)! * 100)); prices.set(p.size, values);
  }
  const offers = new Map<number, Offer>();
  for (const p of preferred) {
    const why = p.size !== null && (prices.get(p.size)?.size ?? 0) > 1 ? 'two prices for one size' : null;
    if (why) { refused.push(why); continue; }
    if (p.size !== null && p.price) offers.set(p.size, {
      shop: new URL(link).hostname.replace(/^www\./, ''), ml: p.size, price: p.price.amount, currency: p.price.currency,
      link, title: (p.names.find(n => normalizeText(n)) ?? '').slice(0, 200),
    });
  }
  return { offers: [...offers.values()].sort((a, b) => a.ml - b.ml), refused, unresolved: refused.some(r => UNRESOLVED.has(r)) };
}
