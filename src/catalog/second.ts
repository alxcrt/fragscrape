/**
 * Second data source: a cross-check and a second photo for each perfume.
 *
 * A catalog perfume is linked to its page on the second source through that source's
 * brand listing (one request per brand, stored). Linking is strict: the names must be
 * equal once concentration and punctuation are set aside, so a wrong link is unlikely;
 * perfumes without an exact counterpart simply stay single-source.
 *
 * Every page request goes through a paced, budgeted queue (upstream.ts), with a share of
 * the budget kept for requests someone is waiting on. Everything fetched is stored: the
 * API never depends on this source being reachable.
 */
import * as cheerio from 'cheerio';
import logger from '../utils/logger';
import { normalizeText } from './normalize';
import { rawDb } from './catalog';
import { Upstream, SourceBusyError, Urgency } from './upstream';
import type { CatalogRow } from './catalog';

const HOST = 'https://www.fragrantica.com';
const PHOTO_HOST = 'https://fimgs.net/mdimg/perfume';

const BRAND_FRESH_DAYS = 14;
const DETAIL_FRESH_DAYS = 30;
const EMPTY_DETAIL_DAYS = 3; // a page that could not be read is tried again after this
const MAX_BRAND_ENTRIES = 5000;
const RECHECK_DAYS = 14; // perfumes without a counterpart are looked up again after this

export interface Entry { sid: number; path: string; name: string; year: number | null; gender: string | null }
export interface Accord { name: string; strength: number }
export interface SecondDetail {
  rating?: number; // 0-5
  votes?: number;
  accords: Accord[];
  notes?: { top: string[]; heart: string[]; base: string[] };
  /** Notes listed without a pyramid */
  flatNotes?: string[];
  perfumers: string[];
  gender?: 'male' | 'female' | 'unisex';
  /** Nothing could be read (page missing or unreadable): looked up again sooner */
  empty?: true;
}

// ---------- requests ----------

/**
 * About 60 pages in ten minutes got a 12-minute block, so stay far below: a few per ten
 * minutes, a few dozen per hour.
 */
export const upstream = new Upstream('second', HOST, {
  budget: [[10 * 60, 8, 4], [60 * 60, 40, 28], [24 * 60 * 60, 400, 320]],
  gapMs: 3000,
  pauseMs: 60 * 60 * 1000,
  maxPauseMs: 12 * 60 * 60 * 1000,
});

/**
 * Fetch one page; null when it does not exist. The source redirects brand names to their
 * current spelling, and unknown names to its front page (which is "not found").
 */
async function fetchPage(url: string, urgency: Urgency): Promise<{ html: string; url: string } | null> {
  const res = await upstream.page(url, urgency, (next) => next.pathname !== '/');
  if (res.status === 404) return null;
  if (res.status !== 200) throw new Error(`second source HTTP ${res.status}`);
  return { html: res.body, url: res.url };
}

// ---------- names ----------

const CONCENTRATIONS: Array<[RegExp, string]> = [
  [/\bextrait de parfum\b|\bextrait\b/, 'extrait'],
  [/\beau de parfum\b|\bedp\b/, 'edp'],
  [/\beau de toilette\b|\bedt\b/, 'edt'],
  [/\beau de cologne\b|\bedc\b|\bcologne\b/, 'edc'],
  [/\bparfum\b|\bperfume\b(?! oil)/, 'parfum'],
];
const GENDER_WORDS = /\b(?:pour homme|pour femme|for men|for women|for him|for her|homme|femme|man|men|woman|women)\b/g;

export interface NameKey { key: string; conc: string; year: number | null }

/**
 * Identity of a perfume name: letters and digits only, without the concentration
 * ("Eau de Parfum") and a trailing release year, which the sources write differently.
 * With `loose`, words for the wearer ("pour Homme", "Man") are set aside too.
 */
export function nameKey(text: string, loose = false): NameKey {
  let s = normalizeText(text);
  let conc = '';
  for (const [re, id] of CONCENTRATIONS) {
    if (re.test(s)) {
      conc = conc || id;
      s = s.replace(new RegExp(re.source, 'g'), ' ');
    }
  }
  if (loose) s = s.replace(GENDER_WORDS, ' ');
  s = s.replace(/\s+/g, ' ').trim();
  let year: number | null = null;
  const m = s.match(/^(.+) ((?:19|20)\d{2})$/);
  if (m) {
    s = m[1];
    year = parseInt(m[2], 10);
  }
  return { key: s.replace(/ /g, ''), conc, year };
}

const brandWords = (brand: string) => normalizeText(brand).split(' ').filter((w) => w && w !== 'and');
const brandKey = (brand: string) => brandWords(brand).join('');

/**
 * Whether two spellings name the same brand: every word of the shorter one is a word of
 * the longer one ("Kilian" and "By Kilian", "Rabanne" and "Paco Rabanne"). Parts of
 * words do not count: "Lab" is not "Le Labo".
 */
export function sameBrand(a: string, b: string): boolean {
  const [short, long] = [brandWords(a), brandWords(b)].sort((x, y) => x.length - y.length);
  return short.length > 0 && short.every((w) => long.includes(w));
}

/** Brand page address: the source redirects close spellings ("Kilian" to "By Kilian") itself. */
function brandUrl(brand: string): string {
  const slug = brand.normalize('NFKD').replace(/[̀-ͯ]/g, '').replace(/&/g, ' ').replace(/[^A-Za-z0-9]+/g, '-').replace(/^-|-$/g, '');
  return `${HOST}/designers/${slug}.html`;
}

/**
 * Perfumes on a brand page. With `slug` (the brand's name in the page address), links to
 * other brands' perfumes on the same page (side bars, "popular" strips) are left out.
 */
export function parseBrandPage(html: string, slug?: string): Entry[] {
  const $ = cheerio.load(html);
  const entries = new Map<number, Entry>();
  $('a[href^="/perfume/"][title]').each((_, el) => {
    const href = $(el).attr('href') ?? '';
    const m = href.match(/^\/perfume\/([A-Za-z0-9%_.~-]+)\/([A-Za-z0-9%_.~-]+)-(\d{1,9})\.html$/);
    if (!m || (slug && m[1].toLowerCase() !== slug.toLowerCase())) return;
    const sid = parseInt(m[3], 10);
    if (entries.has(sid)) return;
    // Title: "<brand> <name> <unisex|female|male> <year>"
    const title = ($(el).attr('title') ?? '').replace(/\u00a0/g, ' ').trim();
    const t = title.match(/^(.*?)\s+(unisex|female|male)\s*((?:19|20)\d{2})?\s*$/);
    const words = (t ? t[1] : '').split(/\s+/).filter(Boolean);
    // Drop the brand from the front of the title
    const brand = brandKey(m[1].replace(/-/g, ' '));
    let name = '';
    for (let i = 1; i < words.length; i++) {
      if (brandKey(words.slice(0, i).join(' ')) === brand) {
        name = words.slice(i).join(' ');
        break;
      }
    }
    entries.set(sid, {
      sid, path: href, name: (name || m[2].replace(/-/g, ' ')).slice(0, 200),
      year: t?.[3] ? parseInt(t[3], 10) : null, gender: t?.[2] ?? null,
    });
  });
  return [...entries.values()].slice(0, MAX_BRAND_ENTRIES);
}

const ageDays = (at: string) => (Date.now() - Date.parse(at.replace(' ', 'T') + 'Z')) / 86400000;
const brandLoads = new Map<string, Promise<Entry[]>>();

const BRAND_RETRY_DAYS = 1; // a listing that could not be fetched is tried again after this

interface StoredBrand {
  entries: Entry[];
  /** Not due for a request yet */
  fresh: boolean;
  /** The last request for it failed and nothing usable is stored: wait before asking again */
  backedOff: boolean;
}

interface BrandRow { key: string; entries: string; failed: number; fetched_at: string }

/**
 * A listing whose refresh failed keeps its stored entries in use and is tried again a
 * day later; with nothing stored, the brand is "backed off" for that day.
 */
function brandState(row: BrandRow): StoredBrand {
  const failed = row.failed === 1;
  const entries = JSON.parse(row.entries) as Entry[];
  const fresh = ageDays(row.fetched_at) < (failed ? BRAND_RETRY_DAYS : BRAND_FRESH_DAYS);
  return { entries, fresh, backedOff: failed && fresh && entries.length === 0 };
}

function storedBrand(key: string): StoredBrand | null {
  const row = rawDb().prepare('SELECT key, entries, failed, fetched_at FROM second_brand WHERE key = ?').get(key) as BrandRow | undefined;
  return row ? brandState(row) : null;
}

/**
 * A brand's perfumes on the second source (stored; an unknown brand is stored as empty).
 * A listing that cannot be fetched (timeout, server error) is remembered for a day, so
 * the brand's other perfumes do not ask for the same page again. Until then an older
 * stored list stays in use; with nothing stored this throws SourceBusyError and those
 * perfumes stay unlinked.
 */
async function brandEntries(brand: string, urgency: Urgency): Promise<Entry[]> {
  const key = brandKey(brand);
  if (!key) return [];
  const hit = storedBrand(key);
  if (hit?.fresh) {
    if (hit.backedOff) throw new SourceBusyError();
    return hit.entries;
  }
  let load = brandLoads.get(key);
  if (!load) {
    load = (async () => {
      const db = rawDb();
      let page: { html: string; url: string } | null;
      try {
        page = await fetchPage(brandUrl(brand), urgency);
      } catch (err) {
        if (!(err instanceof SourceBusyError)) {
          logger.warn(`Second source listing for "${brand}" failed: ${(err as Error).message}`);
          // Keep a stored list in use; only the time and the failure are recorded
          db.prepare(`
            INSERT INTO second_brand (key, entries, failed, fetched_at) VALUES (?, '[]', 1, datetime('now'))
            ON CONFLICT(key) DO UPDATE SET failed = 1, fetched_at = excluded.fetched_at
          `).run(key);
          throw new SourceBusyError();
        }
        throw err;
      }
      let entries: Entry[] = [];
      const resolved = page?.url.match(/\/designers\/([^/]+)\.html$/)?.[1];
      // A redirect must still land on this brand ("Rabanne" for "Paco Rabanne"), not a lookalike
      if (page && resolved && sameBrand(brand, safeDecode(resolved).replace(/-/g, ' '))) entries = parseBrandPage(page.html, resolved);
      db.prepare("INSERT OR REPLACE INTO second_brand (key, entries, failed, fetched_at) VALUES (?, ?, 0, datetime('now'))").run(key, JSON.stringify(entries));
      return entries;
    })();
    brandLoads.set(key, load);
    void load.then(() => brandLoads.delete(key), () => brandLoads.delete(key));
  }
  try {
    return await load;
  } catch (err) {
    if (hit && hit.entries.length > 0) return hit.entries; // an older stored list is still better than none
    throw err;
  }
}

function safeDecode(text: string): string {
  try { return decodeURIComponent(text); } catch { return text; }
}

/**
 * The counterpart of a catalog perfume among a brand's entries, or null.
 *
 * Names must be equal. Among entries with the same name, the one from the same release
 * (year within one) wins, preferring the same concentration, then one that leaves the
 * concentration unstated (from the very same year, if the source lists the wanted
 * concentration under another year). Without a year match, only an entry with the same
 * concentration is accepted (an "Eau de Parfum" is never linked to the original
 * "Eau de Toilette"), and only when the years are unknown or at most five apart: the
 * sources often disagree by a few years on one perfume (1986 and 1990 for one Eau de
 * Parfum), while a relaunch decades later is another perfume. A tie means no link.
 * If nothing has the exact name, wearer words are set aside ("Reflection 45" and
 * "Reflection 45 Man") but then the release year and the gender must agree.
 */
const SAME_NAME_YEAR_SLACK = 5;

export function matchEntry(row: Pick<CatalogRow, 'name' | 'variant' | 'year' | 'gender'>, entries: Entry[]): Entry | null {
  const text = `${row.name} ${row.variant ?? ''}`;
  // undefined: no entry has this name. null: some do, but none is this perfume.
  const attempt = (loose: boolean): Entry | null | undefined => {
    const want = nameKey(text, loose);
    if (!want.key) return undefined;
    const year = row.year ?? want.year;
    const same = entries.map((e) => ({ e, k: nameKey(e.name, loose) })).filter(({ k }) => k.key === want.key);
    if (same.length === 0) return undefined;
    const gap = ({ e, k }: { e: Entry; k: NameKey }) => {
      const other = e.year ?? k.year;
      return year && other ? Math.abs(year - other) : null;
    };
    const one = (list: typeof same): Entry | null => {
      if (list.length === 1) return list[0].e;
      const exactYear = list.filter((c) => gap(c) === 0);
      return exactYear.length === 1 ? exactYear[0].e : null;
    };
    const near = same.filter((c) => (gap(c) ?? 9) <= 1);
    if (loose) {
      const gendered = near.filter(({ e }) => !row.gender || !e.gender || e.gender === row.gender);
      const exact = gendered.filter(({ k }) => k.conc === want.conc);
      return one(exact.length ? exact : gendered.filter(({ k }) => k.conc === '' || want.conc === ''));
    }
    if (near.length > 0) {
      const exact = near.filter(({ k }) => k.conc === want.conc);
      if (exact.length > 0) return one(exact);
      // When the source also lists this concentration by name (for another year), an
      // entry that leaves it unstated is the other concentration, unless it is from the
      // very same year: an Eau de Parfum of 2005 is not the unlabelled original of 2004
      const listedByName = want.conc !== '' && same.some(({ k }) => k.conc === want.conc);
      const unstated = near.filter((c) => (c.k.conc === '' || want.conc === '') && (!listedByName || gap(c) === 0));
      if (unstated.length > 0) return one(unstated);
    }
    return one(same.filter((c) => c.k.conc === want.conc && (gap(c) ?? 0) <= SAME_NAME_YEAR_SLACK));
  };
  // Wearer words are set aside only when nothing has the exact name: entries with the
  // exact name that were turned down must not come back through the looser comparison
  const exact = attempt(false);
  return exact !== undefined ? exact : attempt(true) ?? null;
}

// ---------- links ----------

export interface Link { sid: number; path: string; photo: boolean | null }

/** Stored link: a link, null (no counterpart) or undefined (not looked up yet, or due again). */
export function linked(id: number): Link | null | undefined {
  const row = rawDb().prepare('SELECT sid, path, photo, checked_at FROM second_link WHERE id = ?').get(id) as
    { sid: number | null; path: string | null; photo: number | null; checked_at: string } | undefined;
  if (!row) return undefined;
  if (row.sid && row.path) return { sid: row.sid, path: row.path, photo: row.photo === null ? null : row.photo === 1 };
  return ageDays(row.checked_at) < RECHECK_DAYS ? null : undefined;
}

/** Find and store the counterpart of a catalog perfume. Throws when the source cannot be asked now. */
export async function link(row: CatalogRow, urgency: Urgency): Promise<Link | null> {
  const known = linked(row.id);
  if (known !== undefined) return known;
  const entry = matchEntry(row, await brandEntries(row.brand, urgency));
  rawDb().prepare("INSERT OR REPLACE INTO second_link (id, sid, path, photo, checked_at) VALUES (?, ?, ?, NULL, datetime('now'))")
    .run(row.id, entry?.sid ?? null, entry?.path ?? null);
  return entry ? { sid: entry.sid, path: entry.path, photo: null } : null;
}

/** Whether linking this perfume now needs a page request (its brand listing is not stored). */
export function linkNeedsRequest(row: CatalogRow): boolean {
  if (linked(row.id) !== undefined) return false;
  const brand = storedBrand(brandKey(row.brand));
  return !brand?.fresh || brand.backedOff;
}

/**
 * Record which photo to use for a linked perfume, or (null) that it could not be decided
 * now because a photo did not download: it stays undecided and is tried again in a day.
 */
export function setPhotoChoice(id: number, useSecond: boolean | null): void {
  rawDb().prepare("UPDATE second_link SET photo = ?, photo_tried_at = datetime('now') WHERE id = ?")
    .run(useSecond === null ? null : useSecond ? 1 : 0, id);
}

export function photoUrl(sid: number): string {
  return `${PHOTO_HOST}/o.${sid}.jpg`;
}

// ---------- details ----------

const titleCase = (s: string) => s.replace(/\s+/g, ' ').trim().replace(/(^|[\s-])([a-z])/g, (_, a, b) => a + b.toUpperCase());
const clean = (s: string) => s.replace(/\s+/g, ' ').trim().slice(0, 80);

export function parseDetailPage(html: string): SecondDetail {
  const $ = cheerio.load(html);
  const out: SecondDetail = { accords: [], perfumers: [] };
  const rating = parseFloat($('[itemprop="ratingValue"]').first().text());
  const votes = parseInt($('[itemprop="ratingCount"]').first().attr('content') ?? '', 10);
  if (Number.isFinite(rating) && rating > 0 && rating <= 5 && Number.isFinite(votes) && votes > 0) {
    out.rating = rating;
    out.votes = votes;
  }
  // The "search by accords" link lists every accord with its strength (0-100)
  const accordLink = $('a[href*="/accords-search/?"]').first().attr('href');
  if (accordLink) {
    for (const [name, value] of new URLSearchParams(accordLink.split('?')[1])) {
      const strength = parseInt(value, 10);
      if (!name.startsWith('f_') && /^[a-z][a-z -]{1,30}$/i.test(name) && strength >= 0 && strength <= 100) {
        out.accords.push({ name: titleCase(name), strength });
      }
    }
    out.accords.sort((a, b) => b.strength - a.strength);
    out.accords = out.accords.slice(0, 20);
  }
  const labels = (selector: string) => [...new Set($(selector).map((_, el) => clean($(el).text())).get().filter(Boolean))].slice(0, 40);
  const notes = {
    top: labels('pyramid-level-new[notes="top"] .pyramid-note-label'),
    heart: labels('pyramid-level-new[notes="middle"] .pyramid-note-label'),
    base: labels('pyramid-level-new[notes="base"] .pyramid-note-label'),
  };
  if (notes.top.length + notes.heart.length + notes.base.length > 0) {
    out.notes = notes;
  } else {
    const flat = labels('.pyramid-note-label');
    if (flat.length) out.flatNotes = flat;
  }
  $('a[href^="/noses/"][href$=".html"]').each((_, el) => {
    let name = ($(el).attr('href') ?? '').replace(/^\/noses\/|\.html$/g, '');
    try { name = decodeURIComponent(name); } catch { /* keep as written */ }
    name = clean(name.replace(/_/g, ' '));
    if (name && !out.perfumers.includes(name) && out.perfumers.length < 6) out.perfumers.push(name);
  });
  const who = $('h1').first().find('span').text().toLowerCase();
  if (/women and men/.test(who)) out.gender = 'unisex';
  else if (/women/.test(who)) out.gender = 'female';
  else if (/men/.test(who)) out.gender = 'male';
  return out;
}

/** Stored details from the second source, with their age. */
export function storedDetail(id: number): { detail: SecondDetail; fresh: boolean } | null {
  const row = rawDb().prepare('SELECT data, fetched_at FROM second_detail WHERE id = ?').get(id) as { data: string; fetched_at: string } | undefined;
  if (!row) return null;
  const detail = JSON.parse(row.data) as SecondDetail;
  return { detail, fresh: ageDays(row.fetched_at) < (detail.empty ? EMPTY_DETAIL_DAYS : DETAIL_FRESH_DAYS) };
}

function storeDetail(id: number, detail: SecondDetail): void {
  rawDb().prepare("INSERT OR REPLACE INTO second_detail (id, data, fetched_at) VALUES (?, ?, datetime('now'))").run(id, JSON.stringify(detail));
}

/**
 * The page could not be read. Good stored details are kept (only their time is renewed);
 * otherwise an empty record is stored. Either way the page is not asked for again until
 * the record is due, so it can never be fetched in a loop.
 */
function storeUnreadable(id: number): void {
  const stored = storedDetail(id);
  if (stored && !stored.detail.empty) rawDb().prepare("UPDATE second_detail SET fetched_at = datetime('now') WHERE id = ?").run(id);
  else storeDetail(id, { accords: [], perfumers: [], empty: true });
}

const detailLoads = new Map<number, Promise<SecondDetail | null>>();

/** Link the perfume and fetch its details from the second source (stored for a month). One load per perfume at a time. */
export function fetchDetail(row: CatalogRow, urgency: Urgency): Promise<SecondDetail | null> {
  let load = detailLoads.get(row.id);
  if (!load) {
    load = (async () => {
      await Promise.resolve(); // let the load be registered (below) before any work
      try {
        return await loadDetail(row, urgency);
      } finally {
        detailLoads.delete(row.id);
      }
    })();
    detailLoads.set(row.id, load);
  }
  return load;
}

async function loadDetail(row: CatalogRow, urgency: Urgency): Promise<SecondDetail | null> {
  const target = await link(row, urgency);
  if (!target) return null;
  let page: { html: string } | null;
  try {
    page = await fetchPage(`${HOST}${target.path}`, urgency);
  } catch (err) {
    // Not a budget problem (a timeout, a server error)
    if (!(err instanceof SourceBusyError)) storeUnreadable(row.id);
    throw err;
  }
  if (!page || !(page.html.includes('itemprop="ratingValue"') || page.html.includes('pyramid-note-label'))) {
    storeUnreadable(row.id);
    return null;
  }
  const detail = parseDetailPage(page.html);
  storeDetail(row.id, detail);
  return detail;
}

/**
 * Details from the second source for a response: stored ones at once (refreshed in the
 * background when old), otherwise fetched, waiting at most `waitMs`. Never throws.
 */
export async function detailFor(row: CatalogRow, waitMs: number): Promise<SecondDetail | null> {
  const stored = storedDetail(row.id);
  const usable = stored && !stored.detail.empty ? stored.detail : null;
  if (stored?.fresh) return usable;
  // The response waits only when it has nothing yet and one request is enough: two (brand
  // listing, then the page) never fit in the wait. Everything else is background work
  // and must not use the share of the budget kept for someone waiting.
  const awaited = !usable && waitMs > 0 && !linkNeedsRequest(row);
  const urgency: Urgency = awaited ? 'waiting' : 'background';
  if (linked(row.id) === null || !upstream.budgetLeft(urgency)) return usable;
  const load = fetchDetail(row, urgency).catch((err) => {
    if (!(err instanceof SourceBusyError)) logger.warn(`Second source for ${row.id} failed: ${(err as Error).message}`);
    return null;
  });
  if (!awaited) return usable;
  return Promise.race([load, new Promise<null>((r) => setTimeout(() => r(null), waitMs))]);
}

/** Stored, readable details only (no request). */
export function knownDetail(id: number): SecondDetail | null {
  const stored = storedDetail(id);
  return stored && !stored.detail.empty ? stored.detail : null;
}

// ---------- background enrichment ----------

let enriching = false;

const PHOTO_RETRY_DAYS = 1;

/**
 * One small step of background enrichment, most popular perfumes first:
 * 1. choose the photo for a linked perfume that already has a cut-out (`choosePhoto`
 *    downloads the two photos, not a page): 'chose';
 * 2. link a perfume whose brand listing is stored (no request);
 * 3. fetch a brand listing, then 4. a perfume's details, inside the request budget.
 * Returns 'chose' or 'worked' (call again soon), 'waiting' (budget used up or the source
 * is paused) or 'idle' (nothing left to do).
 */
export async function enrichStep(choosePhoto: (row: CatalogRow) => Promise<void>): Promise<'chose' | 'worked' | 'idle' | 'waiting'> {
  if (enriching) return 'waiting';
  enriching = true;
  try {
    const db = rawDb();
    const undecided = db.prepare(`
      SELECT c.* FROM catalog c
      JOIN second_link l ON l.id = c.id AND l.sid IS NOT NULL AND l.photo IS NULL
        AND (l.photo_tried_at IS NULL OR l.photo_tried_at < datetime('now', '-${PHOTO_RETRY_DAYS} days'))
      WHERE c.image IS NOT NULL AND c.id IN (SELECT id FROM image_meta)
      ORDER BY c.votes DESC LIMIT 1
    `).get() as CatalogRow | undefined;
    if (undecided) {
      await choosePhoto(undecided).catch((err) => logger.warn(`Photo choice for ${undecided.id} failed: ${(err as Error).message}`));
      // Still undecided (a photo did not download): note the try, so it comes up again tomorrow, not now
      if (linked(undecided.id)?.photo === null) setPhotoChoice(undecided.id, null);
      return 'chose';
    }
    // Every unlinked perfume is looked at, most popular first, so brands that cannot be
    // asked now never hide the ones behind them. Brand states are read once, up front
    // (no query may run while the rows are being stepped through).
    const brands = new Map((db.prepare('SELECT key, entries, failed, fetched_at FROM second_brand').all() as BrandRow[])
      .map((row) => [row.key, brandState(row)]));
    let free: CatalogRow | undefined; // its brand listing is stored: no request
    let next: CatalogRow | undefined; // needs its brand listing, and the brand may be asked
    const unlinked = db.prepare(`
      SELECT c.* FROM catalog c
      LEFT JOIN second_link l ON l.id = c.id
      WHERE l.id IS NULL OR (l.sid IS NULL AND l.checked_at < datetime('now', '-${RECHECK_DAYS} days'))
      ORDER BY (c.id IN (SELECT id FROM image_meta)) DESC, c.votes DESC
    `).iterate() as IterableIterator<CatalogRow>;
    for (const row of unlinked) {
      const brand = brands.get(brandKey(row.brand));
      if (brand?.fresh && !brand.backedOff) {
        free = row;
        break;
      }
      if (!next && !brand?.backedOff) next = row;
    }
    if (free) {
      await link(free, 'background');
      return 'worked';
    }
    if (!upstream.budgetLeft('background')) return 'waiting';
    if (next) {
      await link(next, 'background');
      return 'worked';
    }
    const due = db.prepare(`
      SELECT c.* FROM catalog c
      JOIN second_link l ON l.id = c.id AND l.sid IS NOT NULL
      LEFT JOIN second_detail d ON d.id = c.id
      WHERE d.id IS NULL OR d.fetched_at < datetime('now', '-${DETAIL_FRESH_DAYS} days')
        OR (d.data LIKE '%"empty":true%' AND d.fetched_at < datetime('now', '-${EMPTY_DETAIL_DAYS} days'))
      ORDER BY (d.id IS NULL) DESC, c.votes DESC LIMIT 1
    `).get() as CatalogRow | undefined;
    if (!due) return 'idle';
    await fetchDetail(due, 'background').catch((err) => {
      if (err instanceof SourceBusyError) throw err;
      logger.warn(`Second source details for ${due.id} failed: ${(err as Error).message}`);
    });
    return 'worked';
  } catch (err) {
    if (!(err instanceof SourceBusyError)) logger.warn(`Second source enrichment failed: ${(err as Error).message}`);
    return 'waiting';
  } finally {
    enriching = false;
  }
}
