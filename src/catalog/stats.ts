/**
 * How many perfumes there are.
 *
 * The catalog holds the perfumes someone has looked for, a few thousand, so it cannot say
 * how many exist. Both sources count their own listings in public:
 * - the first source's front page gives its perfumes and houses, and its page of release
 *   years gives the perfumes of every year: two page requests;
 * - the second source's search index (nameSearch.ts) counts its perfumes per year, wearer,
 *   note, perfumer and country of the house in one answer.
 * So the whole picture costs three requests, made once a day as background work. Each
 * source's counts are stored on their own: when one cannot be read, its last counts stay.
 *
 * The two listings overlap and neither is complete, so a figure both give is the larger of
 * the two: at least that many perfumes are listed. Shares (of a note, a wearer, a country)
 * are within the one listing that gives them.
 */
import * as cheerio from 'cheerio';
import config from '../config/config';
import logger from '../utils/logger';
import { rawDb } from './catalog';
import { askIndex } from './nameSearch';
import { fetchHtml } from './source';
import { SourceBusyError } from './upstream';

const HOUR = 60 * 60;
/** Counts are read again when they are this old */
const FRESH = 24 * HOUR;
/** A reading that failed (a page that changed, an error) is tried again after this long */
const RETRY = 6 * HOUR;
/** How many notes and perfumers are kept, most frequent first */
const TOP = 100;
const MAX_NAME = 80;
/** A whole listing has more perfumes than this; fewer means the answer is something else */
const MIN_PERFUMES = 50000;
const MIN_YEARS = 50;
const FIRST_YEAR = 1500;

type Source = 'first' | 'second';
type Gender = 'female' | 'male' | 'unisex';
const GENDERS: Gender[] = ['female', 'male', 'unisex'];
/** Name and number of perfumes, most first */
type Ranked = Array<[string, number]>;
type Years = Record<string, number>;

export interface FirstCounts { perfumes: number; brands: number; years: Years }
export interface SecondCounts { perfumes: number; years: Years; gender: Record<Gender, number>; notes: Ranked; perfumers: Ranked; countries: Ranked }

// ---------- reading the sources ----------

const digits = (text: string) => parseInt(text.replace(/\D/g, ''), 10);
const wholeListing = (perfumes: unknown): perfumes is number => typeof perfumes === 'number' && Number.isInteger(perfumes) && perfumes >= MIN_PERFUMES && perfumes < 5e6;

/** "240,056 Perfumes by 15,071 Brands" on the first source's front page. */
export function parseTotals(html: string): { perfumes: number; brands: number } | null {
  const $ = cheerio.load(html);
  for (const el of $('a[href$="/Brands"]').toArray()) {
    const m = $(el).parent().text().match(/(\d[\d.,]*)\s*Perfumes\s*by\s*(\d[\d.,]*)\s*Brands/);
    if (!m) continue;
    const perfumes = digits(m[1]), brands = digits(m[2]);
    if (wholeListing(perfumes) && brands >= 1000 && brands < perfumes) return { perfumes, brands };
  }
  return null;
}

/** Perfumes per release year on the first source's page of years: a box per year, "2025" over "13239 Perfumes". */
export function parseYears(html: string): Years | null {
  const $ = cheerio.load(html);
  const years: Years = {};
  $('a[href*="/Release_Years/"]').each((_, el) => {
    const year = ($(el).attr('href') ?? '').match(/\/Release_Years\/(\d{4})$/);
    const count = $(el).text().match(/(\d[\d.,]*)\s*Perfumes?\b/);
    if (year && count) years[year[1]] = digits(count[1]);
  });
  return Object.keys(years).length >= MIN_YEARS ? years : null;
}

/**
 * What the index is asked: every perfume, none of them returned, counted per release year,
 * wearer and country of the house; and the most frequent notes and perfumers. (The index
 * names its fields in Serbian.)
 */
const QUESTIONS = [
  { query: '', hitsPerPage: 0, facets: ['godina', 'spol', 'designer_meta.country'], maxValuesPerFacet: 1000 },
  { query: '', hitsPerPage: 0, facets: ['ingredients.EN', 'nosevi'], maxValuesPerFacet: TOP },
];

/** The counts in the index's answer to QUESTIONS; null when it is not such an answer. */
export function parseIndexCounts(body: string): SecondCounts | null {
  let results: unknown;
  try {
    results = (JSON.parse(body) as { results?: unknown }).results;
  } catch {
    return null;
  }
  if (!Array.isArray(results) || results.length < QUESTIONS.length) return null;
  const [all, top] = results as Array<{ nbHits?: unknown; facets?: Record<string, unknown> } | null>;
  const perfumes = all?.nbHits;
  if (!wholeListing(perfumes)) return null;
  const counted = (result: typeof all, name: string): Ranked => {
    const values = result?.facets?.[name];
    if (!values || typeof values !== 'object') return [];
    return Object.entries(values as Record<string, unknown>)
      .map(([key, count]): [string, unknown] => [key.trim(), count])
      .filter((entry): entry is [string, number] => entry[0].length > 0 && entry[0].length <= MAX_NAME
        && typeof entry[1] === 'number' && Number.isInteger(entry[1]) && entry[1] > 0)
      .sort((a, b) => b[1] - a[1] || a[0].localeCompare(b[0]));
  };
  const years = Object.fromEntries(counted(all, 'godina').filter(([year]) => /^\d{4}$/.test(year)));
  if (Object.keys(years).length < MIN_YEARS) return null;
  const wearers = new Map(counted(all, 'spol'));
  return {
    perfumes,
    years,
    gender: { female: wearers.get('female') ?? 0, male: wearers.get('male') ?? 0, unisex: wearers.get('unisex') ?? 0 },
    notes: counted(top, 'ingredients.EN').slice(0, TOP),
    perfumers: counted(top, 'nosevi').slice(0, TOP),
    countries: counted(all, 'designer_meta.country'),
  };
}

async function readFirst(): Promise<FirstCounts> {
  const totals = parseTotals(await fetchHtml(`${config.scraper.baseUrl}/`, undefined, 'background'));
  if (!totals) throw new Error('no totals on the front page');
  const years = parseYears(await fetchHtml(`${config.scraper.baseUrl}/Release_Years`, undefined, 'background'));
  if (!years) logger.warn('World counts: the page of release years could not be read; keeping the last ones');
  return { ...totals, years: years ?? stored<FirstCounts>('first')?.counts.years ?? {} };
}

async function readSecond(): Promise<SecondCounts> {
  const body = await askIndex(QUESTIONS, 'background');
  if (body === null) throw new SourceBusyError();
  const counts = parseIndexCounts(body);
  if (!counts) throw new Error('the index did not answer with counts');
  return counts;
}

// ---------- storage ----------

const now = () => Math.floor(Date.now() / 1000);

function stored<T>(source: Source): { counts: T; at: number } | null {
  const row = rawDb().prepare('SELECT data, fetched_at FROM source_counts WHERE source = ? AND data IS NOT NULL').get(source) as { data: string; fetched_at: number } | undefined;
  return row ? { counts: JSON.parse(row.data) as T, at: row.fetched_at } : null;
}

function due(source: Source): boolean {
  const row = rawDb().prepare('SELECT fetched_at, tried_at FROM source_counts WHERE source = ?').get(source) as { fetched_at: number | null; tried_at: number } | undefined;
  return !row || (now() - (row.fetched_at ?? 0) >= FRESH && now() - row.tried_at >= RETRY);
}

async function refreshOne(source: Source, read: () => Promise<FirstCounts | SecondCounts>): Promise<void> {
  if (!due(source)) return;
  try {
    const counts = await read();
    rawDb().prepare(`
      INSERT INTO source_counts (source, data, fetched_at) VALUES (?, ?, ?)
      ON CONFLICT(source) DO UPDATE SET data = excluded.data, fetched_at = excluded.fetched_at
    `).run(source, JSON.stringify(counts), now());
    logger.info(`World counts: the ${source} source lists ${counts.perfumes} perfumes`);
  } catch (err) {
    // Not asked at all (pace limit reached, or the source is resting): looking again costs nothing
    if (err instanceof SourceBusyError) return;
    rawDb().prepare(`
      INSERT INTO source_counts (source, tried_at) VALUES (?, ?)
      ON CONFLICT(source) DO UPDATE SET tried_at = excluded.tried_at
    `).run(source, now());
    logger.warn(`World counts: the ${source} source could not be read: ${(err as Error).message}`);
  }
}

/** Read each source's counts again when they are a day old. Never throws. */
export async function refresh(): Promise<void> {
  await Promise.all([refreshOne('first', readFirst), refreshOne('second', readSecond)]);
}

/** Keep the counts fresh: a look shortly after the start, then every hour. */
export function start(): void {
  const look = () => void refresh().catch((err) => logger.warn(`World counts failed: ${(err as Error).message}`));
  setTimeout(look, 60 * 1000).unref();
  setInterval(look, HOUR * 1000).unref();
}

// ---------- the answer ----------

export interface World {
  /** The day the number of perfumes was read */
  asOf: string;
  perfumes: number;
  brands: number | null;
  /** The last complete year: how many perfumes came out, and the same per day */
  growth: { year: number; perfumes: number; perDay: number } | null;
  /** Newest first */
  years: Array<{ year: number; perfumes: number }>;
  gender: Record<Gender, number> | null;
  notes: Array<{ name: string; share: number }>;
  perfumers: Array<{ name: string; perfumes: number }>;
  countries: Array<{ name: string; share: number }>;
}

const share = (part: number, whole: number) => Math.round((part / whole) * 10000) / 10000;
const daysIn = (year: number) => ((year % 4 === 0 && year % 100 !== 0) || year % 400 === 0 ? 366 : 365);

/** Both sources' counts as one picture; null until one of them has been read. */
export function world(): World | null {
  const first = stored<FirstCounts>('first');
  const second = stored<SecondCounts>('second');
  if (!first && !second) return null;
  const larger = first && (!second || first.counts.perfumes >= second.counts.perfumes) ? first : second!;

  // Later years hold announcements, and the few before 1500 are typing mistakes (20, 1070)
  const thisYear = new Date().getUTCFullYear();
  const perYear = new Map<number, number>();
  for (const counts of [first?.counts.years, second?.counts.years]) {
    for (const [text, perfumes] of Object.entries(counts ?? {})) {
      const year = Number(text);
      if (year >= FIRST_YEAR && year <= thisYear) perYear.set(year, Math.max(perYear.get(year) ?? 0, perfumes));
    }
  }
  const lastYear = perYear.get(thisYear - 1);

  const s = second?.counts;
  const wearers = s ? GENDERS.reduce((sum, g) => sum + s.gender[g], 0) : 0;
  const withCountry = s ? s.countries.reduce((sum, [, n]) => sum + n, 0) : 0;
  return {
    asOf: new Date(larger.at * 1000).toISOString().slice(0, 10),
    perfumes: larger.counts.perfumes,
    brands: first?.counts.brands ?? null,
    growth: lastYear ? { year: thisYear - 1, perfumes: lastYear, perDay: Math.round((lastYear / daysIn(thisYear - 1)) * 10) / 10 } : null,
    years: [...perYear].sort((a, b) => b[0] - a[0]).map(([year, perfumes]) => ({ year, perfumes })),
    gender: s && wearers > 0 ? { female: share(s.gender.female, wearers), male: share(s.gender.male, wearers), unisex: share(s.gender.unisex, wearers) } : null,
    notes: s ? s.notes.map(([name, n]) => ({ name, share: share(n, s.perfumes) })) : [],
    perfumers: s ? s.perfumers.map(([name, perfumes]) => ({ name, perfumes })) : [],
    countries: s ? s.countries.map(([name, n]) => ({ name, share: share(n, withCountry) })) : [],
  };
}

export interface Summary {
  world: World | null;
  /** What this service holds itself and answers at once */
  catalog: { perfumes: number; brands: number; images: number };
}

export function summary(): Summary {
  const count = (sql: string) => (rawDb().prepare(sql).get() as { n: number }).n;
  return {
    world: world(),
    catalog: {
      perfumes: count('SELECT COUNT(*) AS n FROM catalog'),
      brands: count('SELECT COUNT(DISTINCT brand) AS n FROM catalog'),
      images: count('SELECT COUNT(*) AS n FROM image_meta'),
    },
  };
}
