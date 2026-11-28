/**
 * Name search on the second source: which perfumes a text could mean.
 *
 * The first source's search lists the most popular results first and mixes houses with
 * names, so a perfume called "Loren" is buried under 13 pages of Lorenzo Villoresi and
 * Lorenzo Pazzaglia, and it matches whole phrases only, so one misread word ("Al Anbar
 * Loren") finds nothing. The second source's search ranks names first and forgives typos.
 *
 * Only (house, name) is taken from an answer. Each one is then looked up at the first
 * source, which stays the identity of every catalog entry.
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
/** A key is replaced when it has less than this left */
const KEY_MARGIN = DAY;
/** The search page is read at most this often, however many keys fail */
const KEY_RETRY = 60 * 60;
/** After a fresh key is refused, the search is left alone for this long */
const OFF = 6 * 60 * 60;

export interface Hit { brand: string; name: string; year: number | null }

/**
 * Light JSON requests, a few per search a person would type. A refused key (403) is this
 * module's business; only "too many requests" pauses the queue.
 */
export const upstream = new Upstream('search', ORIGIN, {
  budget: [[60, 20, 8], [60 * 60, 150, 60], [DAY, 800, 300]],
  gapMs: 200,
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
    const until = Buffer.from(text, 'base64').toString('latin1').match(/validUntil=(\d{9,11})/);
    if (until) return { key: text, until: parseInt(until[1], 10) };
  }
  return null;
}

let reading: Promise<string | null> | null = null;

/** A usable key, read from the search page when needed; null when there is none right now. */
async function searchKey(urgency: Urgency): Promise<string | null> {
  const key = state('key');
  const until = stateNumber('key_until');
  if (key && until - now() > KEY_MARGIN) return key;
  const usable = key && until > now() ? key : null;
  if (now() - stateNumber('key_read_at') < KEY_RETRY) return usable;
  reading ??= (async () => {
    setState('key_read_at', now());
    try {
      const page = await secondSource.page(SEARCH_PAGE, urgency);
      const found = page.status === 200 ? parseSearchPage(page.body) : null;
      if (!found || found.until <= now()) {
        logger.warn('Name search: no usable key on the search page');
        return usable;
      }
      setState('key', found.key);
      setState('key_until', found.until);
      return found.key;
    } catch (err) {
      if (!(err instanceof SourceBusyError)) logger.warn(`Name search: the search page could not be read: ${(err as Error).message}`);
      return usable;
    } finally {
      reading = null;
    }
  })();
  return reading;
}

/** The fields of an answer this module reads (the index names them in Serbian). */
interface RawHit { naslov?: unknown; dizajner?: unknown; godina?: unknown }

export function parseHits(body: string): Hit[] {
  let hits: RawHit[];
  try {
    hits = (JSON.parse(body) as { results?: Array<{ hits?: RawHit[] }> }).results?.[0]?.hits ?? [];
  } catch {
    return [];
  }
  const out: Hit[] = [];
  for (const hit of Array.isArray(hits) ? hits : []) {
    const name = typeof hit.naslov === 'string' ? hit.naslov.trim() : '';
    const brand = typeof hit.dizajner === 'string' ? hit.dizajner.trim() : '';
    const year = typeof hit.godina === 'number' && hit.godina > 1700 && hit.godina < 2100 ? hit.godina : null;
    if (name && brand && name.length <= 120 && brand.length <= 80) out.push({ brand, name, year });
  }
  return out.slice(0, HITS);
}

function stored(query: string): Hit[] | null {
  const row = rawDb().prepare(`
    SELECT hits FROM name_search WHERE query = ?
    AND fetched_at > datetime('now', CASE WHEN hits = '[]' THEN '-1 day' ELSE '-7 days' END)
  `).get(query) as { hits: string } | undefined;
  return row ? JSON.parse(row.hits) as Hit[] : null;
}

const running = new Map<string, Promise<Hit[] | null>>();

/**
 * Perfumes the text could mean, best first. Null when the search cannot be asked right
 * now (switched off, no key, pace limit reached, or it failed): nothing is stored then.
 * When no perfume has all the words, the ones with most of them are returned, which is
 * what finds a perfume behind a misread house.
 */
export function search(text: string, urgency: Urgency): Promise<Hit[] | null> {
  // Without sizes and concentration, and without "&" or "and": the index wants every word, and
  // finds "Oud & Roses" for "oud roses" but nothing useful for "oud and roses"
  const query = searchPhrase(text.replace(/&/g, ' ')).split(' ').filter((word) => word !== 'and').join(' ');
  if (query.length < 3 || process.env.SECOND_SOURCE === 'false') return Promise.resolve(null);
  const known = stored(query);
  if (known) return Promise.resolve(known);
  const active = running.get(query);
  if (active) return active;
  const task = ask(query, urgency).finally(() => running.delete(query));
  running.set(query, task);
  return task;
}

async function ask(query: string, urgency: Urgency): Promise<Hit[] | null> {
  if (now() < stateNumber('off_until') || !upstream.budgetLeft(urgency)) return null;
  const key = await searchKey(urgency);
  if (!key) return null;
  try {
    const res = await upstream.get(`${ORIGIN}/1/indexes/*/queries`, urgency, {
      headers: {
        'X-Algolia-Application-Id': APP,
        'X-Algolia-API-Key': key,
        'Content-Type': 'application/json',
        Accept: 'application/json',
        Origin: 'https://www.fragrantica.com',
        Referer: 'https://www.fragrantica.com/',
      },
      body: JSON.stringify({
        requests: [{
          indexName: INDEX, query, hitsPerPage: HITS,
          attributesToRetrieve: ['naslov', 'dizajner', 'godina'], attributesToHighlight: [],
          removeWordsIfNoResults: 'allOptional',
        }],
      }),
    });
    if (res.status === 403) {
      // The key no longer works. One read an hour old or more is replaced at the next search;
      // a key that fails fresh from the page means the search has changed: leave it alone for a while
      if (now() - stateNumber('key_read_at') < KEY_RETRY) {
        setState('off_until', now() + OFF);
        logger.warn('Name search: a fresh key was refused; not searching for 6 h');
      }
      setState('key_until', 0);
      return null;
    }
    if (res.status !== 200) {
      logger.warn(`Name search answered ${res.status}`);
      return null;
    }
    const hits = parseHits(res.body);
    rawDb().prepare(`
      INSERT INTO name_search (query, hits, fetched_at) VALUES (?, ?, datetime('now'))
      ON CONFLICT(query) DO UPDATE SET hits = excluded.hits, fetched_at = excluded.fetched_at
    `).run(query, JSON.stringify(hits));
    rawDb().prepare("DELETE FROM name_search WHERE fetched_at < datetime('now', '-30 days')").run();
    return hits;
  } catch (err) {
    if (!(err instanceof SourceBusyError)) logger.warn(`Name search failed: ${(err as Error).message}`);
    return null;
  }
}
