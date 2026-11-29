/**
 * Name search on the second source: which perfumes a text could mean.
 *
 * The first source's search lists the most popular results first and mixes houses with
 * names, so a perfume called "Loren" is buried under 13 pages of Lorenzo Villoresi and
 * Lorenzo Pazzaglia, and it matches whole phrases only, so one misread word ("Al Anbar
 * Loren") finds nothing. The second source's search ranks names first and forgives typos.
 *
 * An answer names each perfume in full: house, name, year, who it is for, and its page
 * on that source. That is enough to put it in the catalog at once, with no request to
 * either site (service.ts); its page at the first source is looked for when it is opened.
 *
 * The search is a hosted index that the source's own pages query from the browser, with
 * a key published on its search page and valid for a few weeks. The key is read from that
 * page when it is missing or about to expire, and kept in the database. Requests are
 * paced like every other request (upstream.ts); answers are stored, so a text is asked once.
 */
import logger from '../utils/logger';
import { rawDb } from './catalog';
import { searchPhrase } from './normalize';
import { upstream as secondSource } from './second';
import { Upstream, SourceBusyError, Urgency } from './upstream';

const SEARCH_PAGE = 'https://www.fragrantica.com/search/';
const APP = 'FGVI612DFZ';
const ORIGIN = `https://${APP.toLowerCase()}-dsn.algolia.net`;
const INDEX = 'fragrantica_perfumes';

const HITS = 8;
const DAY = 24 * 60 * 60;
const HOUR = 60 * 60;
/** A key is replaced when it has less than this left */
const KEY_MARGIN = DAY;
/** The search page is read again this long after a read that gave no key */
const KEY_RETRY = HOUR;
/** ...and this long after the source refused the page: each refusal pauses the whole source */
const KEY_REFUSED_RETRY = 12 * HOUR;
/** A key refused within this time of being read is the page's current one: the search has changed */
const KEY_FRESH = HOUR;
/** After a current key is refused, the search is left alone for this long */
const OFF = 6 * HOUR;
/** After the index fails or does not answer in time, so callers stop waiting on it */
const FAILURE_PAUSE = 5 * 60;
const INDEX_TIMEOUT_SECONDS = 8;
const MAX_QUERY = 200;
const MAX_KEY = 600;

export interface Hit {
  brand: string;
  name: string;
  year: number | null;
  /** The perfume's number at the source, and the "House/Name" part of its page address */
  sid: number | null;
  slug: string | null;
  gender: 'male' | 'female' | 'unisex' | null;
}

/**
 * Light JSON requests, a few per search a person would type. A refused key (403) is this
 * module's business; only "too many requests" pauses the queue.
 */
export const upstream = new Upstream('search', ORIGIN, {
  // Someone typing asks a few times per name (answers are stored, so each text is asked once)
  budget: [[60, 30, 8], [60 * 60, 300, 60], [DAY, 1500, 300]],
  gapMs: 40,
  pauseMs: 30 * 60 * 1000,
  maxPauseMs: 6 * 60 * 60 * 1000,
  refused: (res) => res.status === 429,
});

const now = () => Math.floor(Date.now() / 1000);

function state(key: string): string | null {
  const row = rawDb().prepare('SELECT value FROM upstream_state WHERE key = ?').get(`search:${key}`) as { value: string } | undefined;
  return row ? row.value : null;
}
function setState(key: string, value: string | number): void {
  rawDb().prepare('INSERT OR REPLACE INTO upstream_state (key, value) VALUES (?, ?)').run(`search:${key}`, String(value));
}
const stateNumber = (key: string) => parseInt(state(key) ?? '0', 10) || 0;

/**
 * The search key on the source's search page and when it expires. The key is the one
 * long base64 text that carries its own expiry ("validUntil=..."), whatever the page calls it.
 */
export function parseSearchPage(html: string): { key: string; until: number } | null {
  if (!new RegExp(`"algoliaAppId"\\s*:\\s*"${APP}"`).test(html)) return null;
  for (const [, text] of html.matchAll(/"([A-Za-z0-9+/]{60,}={0,2})"/g)) {
    if (text.length > MAX_KEY) continue;
    const until = Buffer.from(text, 'base64').toString('latin1').match(/validUntil=(\d{9,11})/);
    if (until) return { key: text, until: parseInt(until[1], 10) };
  }
  return null;
}

let reading: Promise<string | null> | null = null;

/**
 * A usable key, read from the search page when needed; null when there is none right now.
 * The page is one request in about three weeks, so it always takes the share kept for
 * waiting requests: background work that has used up its own share must not leave the
 * search without a key.
 */
async function searchKey(): Promise<string | null> {
  const key = state('key');
  const until = stateNumber('key_until');
  if (key && until - now() > KEY_MARGIN) return key;
  const usable = key && until > now() ? key : null;
  if (now() < stateNumber('key_retry_at') || !secondSource.budgetLeft('waiting')) return usable;
  reading ??= (async () => {
    try {
      const page = await secondSource.page(SEARCH_PAGE, 'waiting');
      setState('key_retry_at', now() + KEY_RETRY);
      const found = page.status === 200 ? parseSearchPage(page.body) : null;
      if (!found || found.until <= now()) {
        logger.warn('Name search: no usable key on the search page');
        return usable;
      }
      setState('key', found.key);
      setState('key_until', found.until);
      setState('key_read_at', now());
      return found.key;
    } catch (err) {
      // Refused (the source is now paused): its other pages may be fine, so do not ask for this
      // one again soon. Not sent at all (the share went to another request meanwhile): no wait
      if (!(err instanceof SourceBusyError)) {
        setState('key_retry_at', now() + KEY_RETRY);
        logger.warn(`Name search: the search page could not be read: ${(err as Error).message}`);
      } else if (secondSource.paused()) {
        setState('key_retry_at', now() + KEY_REFUSED_RETRY);
        logger.warn('Name search: the search page was refused; next try in 12 h');
      }
      return usable;
    } finally {
      reading = null;
    }
  })();
  return reading;
}

/** The fields of an answer this module reads (the index names them in Serbian). */
interface RawHit { naslov?: unknown; dizajner?: unknown; godina?: unknown; id?: unknown; slug?: unknown; spol?: unknown }
const FIELDS = ['naslov', 'dizajner', 'godina', 'id', 'slug', 'spol'];
/** "House/Name" as the source writes it in a page address */
const SLUG = /^[A-Za-z0-9%_.~-]{1,120}\/[A-Za-z0-9%_.~-]{1,160}$/;
const GENDERS = ['male', 'female', 'unisex'] as const;

/** The perfumes in an answer; null when it is not an answer of the expected shape. */
export function parseHits(body: string): Hit[] | null {
  let hits: unknown;
  try {
    hits = (JSON.parse(body) as { results?: Array<{ hits?: unknown }> }).results?.[0]?.hits;
  } catch {
    return null;
  }
  if (!Array.isArray(hits)) return null;
  const out: Hit[] = [];
  for (const hit of hits as Array<RawHit | null>) {
    if (!hit || typeof hit !== 'object') continue;
    const name = typeof hit.naslov === 'string' ? hit.naslov.trim() : '';
    const brand = typeof hit.dizajner === 'string' ? hit.dizajner.trim() : '';
    const year = typeof hit.godina === 'number' && hit.godina > 1700 && hit.godina < 2100 ? hit.godina : null;
    if (!name || !brand || name.length > 120 || brand.length > 80) continue;
    const sid = typeof hit.id === 'number' && Number.isInteger(hit.id) && hit.id > 0 && hit.id < 1e9 ? hit.id : null;
    const slug = typeof hit.slug === 'string' && SLUG.test(hit.slug) ? hit.slug : null;
    const gender = GENDERS.find((g) => g === hit.spol) ?? null;
    out.push({ brand, name, year, sid, slug, gender });
  }
  return out.slice(0, HITS);
}

function stored(query: string): Hit[] | null {
  const row = rawDb().prepare(`
    SELECT hits FROM name_search WHERE query = ?
    AND fetched_at > datetime('now', CASE WHEN hits = '[]' THEN '-1 day' ELSE '-7 days' END)
  `).get(query) as { hits: string } | undefined;
  if (!row) return null;
  const hits = JSON.parse(row.hits) as Hit[];
  // Stored before answers kept the perfume's number and page: asked again, once
  return hits.every((hit) => 'sid' in hit) ? hits : null;
}

const running = new Map<string, Promise<Hit[] | null>>();

const switchedOff = () => process.env.SECOND_SOURCE === 'false' || process.env.NAME_SEARCH === 'false';

/**
 * Perfumes the text could mean, best first. Null when the search cannot be asked right
 * now (switched off, no key, pace limit reached, or it failed): nothing is stored then.
 * When no perfume has all the words, the ones with most of them are returned, which is
 * what finds a perfume behind a misread house.
 */
export function search(text: string, urgency: Urgency): Promise<Hit[] | null> {
  // Without sizes and concentration, and without "&" or "and": the index wants every word, and
  // finds "Oud & Roses" for "oud roses" but nothing useful for "oud and roses"
  let query = searchPhrase(text.replace(/&/g, ' ')).split(' ').filter((word) => word !== 'and').join(' ');
  if (query.length > MAX_QUERY) query = query.slice(0, query.lastIndexOf(' ', MAX_QUERY) > 0 ? query.lastIndexOf(' ', MAX_QUERY) : MAX_QUERY);
  if (query.length < 3 || switchedOff()) return Promise.resolve(null);
  try {
    const known = stored(query);
    if (known) return Promise.resolve(known);
  } catch (err) {
    logger.warn(`Name search: stored answer unreadable: ${(err as Error).message}`);
  }
  const active = running.get(query);
  if (active) return active;
  // Whatever goes wrong here, the caller carries on without the search
  const task = ask(query, urgency)
    .catch((err) => {
      logger.warn(`Name search failed: ${(err as Error).message}`);
      return null;
    })
    .finally(() => running.delete(query));
  running.set(query, task);
  return task;
}

/** No searching for a while: the index failed, and nobody should wait on it again right away. */
function pause(seconds: number): void {
  setState('off_until', now() + seconds);
}

async function ask(query: string, urgency: Urgency): Promise<Hit[] | null> {
  if (now() < stateNumber('off_until') || !upstream.budgetLeft(urgency)) return null;
  const key = await searchKey();
  if (!key) return null;
  let res;
  try {
    res = await upstream.get(`${ORIGIN}/1/indexes/*/queries`, urgency, {
      timeoutSeconds: INDEX_TIMEOUT_SECONDS,
      keptOpen: true,
      headers: indexHeaders(key),
      body: JSON.stringify({
        requests: [{
          indexName: INDEX, query, hitsPerPage: HITS,
          attributesToRetrieve: FIELDS, attributesToHighlight: [],
          removeWordsIfNoResults: 'allOptional',
        }],
      }),
    });
  } catch (err) {
    if (!(err instanceof SourceBusyError)) {
      pause(FAILURE_PAUSE);
      logger.warn(`Name search failed: ${(err as Error).message}`);
    }
    return null;
  }
  if (res.status === 403) {
    // Another search already replaced this key: its refusal says nothing about the new one
    if (state('key') !== key) return null;
    // A key older than an hour is replaced at the next search. One refused fresh from the page
    // means the search has changed: leave it alone for a while
    if (now() - stateNumber('key_read_at') < KEY_FRESH) {
      pause(OFF);
      logger.warn('Name search: a fresh key was refused; not searching for 6 h');
    }
    setState('key_until', 0);
    return null;
  }
  const hits = res.status === 200 ? parseHits(res.body) : null;
  if (!hits) {
    pause(FAILURE_PAUSE);
    logger.warn(`Name search: unusable answer (status ${res.status})`);
    return null;
  }
  rawDb().prepare(`
    INSERT INTO name_search (query, hits, fetched_at) VALUES (?, ?, datetime('now'))
    ON CONFLICT(query) DO UPDATE SET hits = excluded.hits, fetched_at = excluded.fetched_at
  `).run(query, JSON.stringify(hits));
  rawDb().prepare("DELETE FROM name_search WHERE fetched_at < datetime('now', '-30 days')").run();
  return hits;
}

function indexHeaders(key: string): Record<string, string> {
  return {
    'X-Algolia-Application-Id': APP,
    'X-Algolia-API-Key': key,
    'Content-Type': 'application/json',
    Accept: 'application/json',
    Origin: 'https://www.fragrantica.com',
    Referer: 'https://www.fragrantica.com/',
  };
}

/**
 * Questions to the index other than a name search (stats.ts counts the perfumes with it).
 * The answer as text; null when the index was not asked (switched off, resting, pace limit
 * reached, or no key). An answer other than "OK" is an error.
 */
export async function askIndex(questions: Array<Record<string, unknown>>, urgency: Urgency): Promise<string | null> {
  if (switchedOff() || now() < stateNumber('off_until') || !upstream.budgetLeft(urgency)) return null;
  const key = await searchKey();
  if (!key) return null;
  const res = await upstream.get(`${ORIGIN}/1/indexes/*/queries`, urgency, {
    timeoutSeconds: INDEX_TIMEOUT_SECONDS,
    headers: indexHeaders(key),
    body: JSON.stringify({ requests: questions.map((question) => ({ indexName: INDEX, attributesToHighlight: [], ...question })) }),
  });
  if (res.status !== 200) throw new Error(`the index answered ${res.status}`);
  return res.body;
}
