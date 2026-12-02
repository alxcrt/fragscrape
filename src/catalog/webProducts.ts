import { z } from 'zod';
import * as cheerio from 'cheerio';
import type { Element } from 'domhandler';
import { sizesInText, MAX_PRICE } from './prices';

const money = z.object({ amount: z.number().positive().lt(MAX_PRICE), currency: z.string().regex(/^[A-Z]{3}$/) });
const path = z.object({
  names: z.array(z.string()), brands: z.array(z.string()),
  price: money.nullable(), size: z.number().positive().nullable(),
  availability: z.string().nullable(), condition: z.string().nullable(), validUntil: z.string().nullable(),
});
const product = z.object({ name: z.string(), brand: z.string().nullable(), offers: z.array(path) });
export type ProductPath = z.infer<typeof path>;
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
  return /^\d+(?:[.,]\d{1,2})?$/.test(s) ? Number(s.replace(',', '.')) : null;
}
function priceOf(n: Node): ProductPath['price'] {
  if (types(n).includes('AggregateOffer')) return null;
  let value = n.price, currency = n.priceCurrency;
  if (value == null) {
    const specs = array(n.priceSpecification).map(nodeOf).filter((s): s is Node => !!s)
      .filter(s => s.referenceQuantity == null && (s.priceType == null || text(s.priceType) === 'SalePrice' || text(s.priceType) === 'https://schema.org/SalePrice' || text(s.priceType) === 'http://schema.org/SalePrice'));
    if (specs.length !== 1) return null;
    value = specs[0].price; currency = specs[0].priceCurrency ?? currency;
  }
  const parsed = money.safeParse({ amount: amount(value), currency: text(currency)?.toUpperCase() });
  return parsed.success ? parsed.data : null;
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
  function index(v: unknown, depth = 0): void {
    if (depth > 12 || nodes.length >= 2000) return;
    if (Array.isArray(v)) { v.forEach(x => index(x, depth + 1)); return; }
    const n = nodeOf(v);
    if (!n) return;
    nodes.push(n);
    if (typeof n['@id'] === 'string' && Object.keys(n).length > 1) ids.set(n['@id'], n);
    Object.values(n).forEach(x => index(x, depth + 1));
  }
  roots.forEach(r => index(r));
  const resolve = (v: unknown): Node | null => {
    const n = nodeOf(v);
    return n && Object.keys(n).length === 1 && typeof n['@id'] === 'string' ? ids.get(n['@id']) ?? n : n;
  };
  const excluded = new Set<string | Node>();
  function mark(v: unknown, depth = 0): void {
    if (depth > 12) return;
    if (Array.isArray(v)) { v.forEach(x => mark(x, depth + 1)); return; }
    const n = resolve(v);
    if (!n) return;
    if (typeof n['@id'] === 'string') excluded.add(n['@id']);
    // Embedded objects keep their own identity even when they have no @id.
    excluded.add(v as Node);
    Object.values(n).forEach(x => mark(x, depth + 1));
  }
  for (const n of nodes) {
    if (types(n).some(t => LISTS.has(t))) Object.values(n).forEach(v => mark(v));
    for (const raw of [...array(n.hasVariant), ...array(n.model)]) {
      const variant = resolve(raw);
      if (variant && typeof variant['@id'] === 'string') excluded.add(variant['@id']);
      if (raw && typeof raw === 'object') excluded.add(raw as Node);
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
      return path.parse({
        names: [...own, ...chain].map(p => text(p.name)).filter((v): v is string => !!v),
        brands: [...own, ...chain].map(p => text(p.brand ?? p.manufacturer)).filter((v): v is string => !!v),
        price: priceOf(o), size: stated?.size ?? null,
        availability: text(o.availability) ? term(text(o.availability)!) : null,
        condition: text(o.itemCondition) ? term(text(o.itemCondition)!) : null,
        validUntil: text(o.priceValidUntil),
      });
    });
    return [...paths, ...variants.flatMap(v => offers(v, chain, depth + 1))];
  }
  function visit(v: unknown, depth = 0): void {
    if (depth > 12 || visited.has(v)) return;
    visited.add(v);
    if (Array.isArray(v)) { v.forEach(x => visit(x, depth + 1)); return; }
    const n = resolve(v);
    if (!n || excluded.has(v as Node) || (typeof n['@id'] === 'string' && excluded.has(n['@id']))) return;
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
