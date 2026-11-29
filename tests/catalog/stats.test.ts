import Database from 'better-sqlite3';

const mem = new Database(':memory:');
jest.mock('../../src/database/database', () => ({ __esModule: true, default: { getDb: () => mem } }));

import * as catalog from '../../src/catalog/catalog';
import { transport, PageResponse } from '../../src/catalog/upstream';
import { parseTotals, parseYears, parseIndexCounts, refresh, world, summary } from '../../src/catalog/stats';

const HOUR = 3600;
const now = () => Math.floor(Date.now() / 1000);
const thisYear = new Date().getUTCFullYear();
const lastYear = thisYear - 1;

// The front page's own markup around its totals (29 November 2026)
const frontPage = (perfumes = '240,056', brands = '15,071') => `<html><head><title>Perfumes, Reviews and Fragrance News; 240000+ Fragrance Directory</title></head><body>
<div class="sidebar"><div class="text-xl lightgrey text-center mt-1 mb-3">
	${perfumes} <a href="https://www.parfumo.com/Perfumes" class="lightgrey">Perfumes</a> by<br><a href="https://www.parfumo.com/Brands" class="lightgrey">${brands} Brands</a>
</div>
<div class="text-lg"><a href="https://www.parfumo.com/Recently_added" class="black bold">Recently added</a></div>
<span class="release_year"> <a href="https://www.parfumo.com/Release_Years/2026">(2026)</a></span></div></body></html>`;

// The page of release years: one box per year, in the page's own markup
const yearBox = (year: number, perfumes: number) => `<a href="https://www.parfumo.com/Release_Years/${year}" class="year_toggle rounded">
	<span class="text-lg mt-0-5 block">${year}</span>
	<span class="block text-2xs leading-6 lightgrey upper">
		${perfumes} ${perfumes === 1 ? 'Perfume' : 'Perfumes'} <i class="fa fa-angle-right" aria-hidden="true"></i>
	</span>
</a>`;
/** A perfume for each of 60 years of the 20th century, and the given years on top */
const yearsPage = (counts: Record<number, number>) => `<html><title>Years of Release - Perfumes</title><nav class="years-boxes mt-1 mb-1">
${Array.from({ length: 60 }, (_, i) => yearBox(1900 + i, 1)).join('\n')}
${Object.entries(counts).map(([year, perfumes]) => yearBox(Number(year), perfumes)).join('\n')}
</nav><div class="lightgrey upper pb-1">Popular from this era</div>
<span class="release_year"><a href="https://www.parfumo.com/Release_Years/1999">(1999)</a></span></html>`;

/** The index's answer: all perfumes counted per year, wearer and country; then the most frequent notes and perfumers */
const indexAnswer = (perfumes: number, years: Record<string, number>, more: Record<string, unknown> = {}) => JSON.stringify({
  results: [
    {
      hits: [], nbHits: perfumes, exhaustiveNbHits: true,
      facets: {
        godina: { 0: 26695, ...Object.fromEntries(Array.from({ length: 60 }, (_, i) => [1900 + i, 2])), ...years },
        spol: { unisex: 60, female: 30, male: 10 },
        'designer_meta.country': { France: 30, 'United States': 50, Italy: 20 },
        ...more,
      },
    },
    { hits: [], nbHits: perfumes, facets: { 'ingredients.EN': { Vanilla: Math.floor(perfumes / 4), Musk: perfumes / 2 }, nosevi: { 'Alberto Morillas': 562, 'Dominique Ropion': 465 } } },
  ],
});

const searchPage = `<html><script>let toAbby = "${Buffer.from(`${'a'.repeat(64)}validUntil=${now() + 20 * 24 * HOUR}`).toString('base64')}";
  window.fragranticaRuntime = {"algoliaAppId":"FGVI612DFZ"};</script></html>`;

const original = transport.get;
let calls: string[];
let pages: { front: string; years: string; index: () => Pick<PageResponse, 'status' | 'body'> };

beforeAll(() => {
  catalog.initCatalog();
  transport.noGap = true;
  transport.get = async (url) => {
    calls.push(url);
    const answer = (body: string, status = 200) => ({ status, body, redirect: '' });
    if (url.includes('algolia.net')) return { ...pages.index(), redirect: '' };
    if (url === 'https://www.fragrantica.com/search/') return answer(searchPage);
    if (url === 'https://www.parfumo.com/') return answer(pages.front);
    if (url === 'https://www.parfumo.com/Release_Years') return answer(pages.years);
    return answer('', 404);
  };
});
afterAll(() => { transport.get = original; transport.noGap = false; });
beforeEach(() => {
  calls = [];
  pages = {
    front: frontPage(),
    years: yearsPage({ [lastYear]: 13239, [thisYear]: 10011, 1668: 1 }),
    index: () => ({ status: 200, body: indexAnswer(146318, { [lastYear]: 13409, [thisYear]: 9000, [thisYear + 1]: 12, 1533: 1, 1070: 1 }) }),
  };
  for (const table of ['upstream_requests', 'upstream_state', 'source_counts', 'catalog', 'image_meta']) mem.prepare(`DELETE FROM ${table}`).run();
});

/** Make the stored counts look this many hours older */
const age = (hours: number) => mem.prepare('UPDATE source_counts SET fetched_at = fetched_at - ?, tried_at = MAX(0, tried_at - ?)').run(hours * HOUR, hours * HOUR);
const pageRequests = () => calls.filter((url) => !url.endsWith('/search/')).map((url) => new URL(url).host + new URL(url).pathname);

describe('front page', () => {
  it('gives the number of perfumes and brands', () => {
    expect(parseTotals(frontPage())).toEqual({ perfumes: 240056, brands: 15071 });
    expect(parseTotals(frontPage('1.240.056', '15.071'))).toEqual({ perfumes: 1240056, brands: 15071 });
  });
  it('gives nothing for another page, or for numbers that cannot be a whole listing', () => {
    expect(parseTotals('<html><a href="https://www.parfumo.com/Brands">Brands</a> 240,056 Perfumes</html>')).toBeNull();
    expect(parseTotals(frontPage('56', '15,071'))).toBeNull();
    expect(parseTotals(frontPage('240,056', '12'))).toBeNull();
    expect(parseTotals(frontPage('15,071', '240,056'))).toBeNull();
  });
});

describe('page of release years', () => {
  it('gives the perfumes of each year, also a single one, and skips the year links of perfume cards', () => {
    const years = parseYears(yearsPage({ 2025: 13239, 1668: 1 }))!;
    expect(years['2025']).toBe(13239);
    expect(years['1668']).toBe(1);
    expect(years['1999']).toBeUndefined();
    expect(Object.keys(years)).toHaveLength(62);
  });
  it('gives nothing for a page with only a few years', () => {
    expect(parseYears(`<html>${yearBox(2025, 13239)}${yearBox(2024, 11187)}</html>`)).toBeNull();
  });
});

describe('index answer', () => {
  it('gives the total and the counts, most frequent first, without the unknown year', () => {
    const counts = parseIndexCounts(indexAnswer(146318, { 2025: 13409 }))!;
    expect(counts.perfumes).toBe(146318);
    expect(counts.years['2025']).toBe(13409);
    expect(counts.years['0']).toBeUndefined();
    expect(counts.gender).toEqual({ female: 30, male: 10, unisex: 60 });
    expect(counts.notes).toEqual([['Musk', 73159], ['Vanilla', 36579]]);
    expect(counts.perfumers).toEqual([['Alberto Morillas', 562], ['Dominique Ropion', 465]]);
    expect(counts.countries).toEqual([['United States', 50], ['France', 30], ['Italy', 20]]);
  });
  it('leaves out names that are empty or too long and counts that are not whole numbers', () => {
    const counts = parseIndexCounts(indexAnswer(146318, {}, { 'designer_meta.country': { France: 30, ' ': 9, ['x'.repeat(81)]: 8, Italy: '7', Spain: 2.5, Chile: 0 } }))!;
    expect(counts.countries).toEqual([['France', 30]]);
  });
  it('gives nothing for an error, a search answer, or a listing far too small', () => {
    expect(parseIndexCounts('<html>error</html>')).toBeNull();
    expect(parseIndexCounts('{"message":"indexName is not valid"}')).toBeNull();
    expect(parseIndexCounts(JSON.stringify({ results: [{ hits: [{ naslov: 'Loren' }], nbHits: 3 }] }))).toBeNull();
    expect(parseIndexCounts(indexAnswer(900, { 2025: 13409 }))).toBeNull();
    expect(parseIndexCounts(JSON.stringify({ results: [{ nbHits: 146318, facets: { godina: { 2025: 5 } } }, {}] }))).toBeNull();
  });
});

describe('reading the counts', () => {
  it('asks each source once: two pages of the first, one question to the index', async () => {
    expect(world()).toBeNull();
    await refresh();
    expect(pageRequests().sort()).toEqual(['fgvi612dfz-dsn.algolia.net/1/indexes/*/queries', 'www.parfumo.com/', 'www.parfumo.com/Release_Years']);
    expect(world()).toMatchObject({ perfumes: 240056, brands: 15071, asOf: new Date().toISOString().slice(0, 10) });
  });

  it('does not ask again for a day, then asks again', async () => {
    await refresh();
    calls = [];
    age(23);
    await refresh();
    expect(calls).toEqual([]);
    age(2);
    pages.front = frontPage('240,100', '15,080');
    await refresh();
    expect(pageRequests()).toHaveLength(3);
    expect(world()).toMatchObject({ perfumes: 240100, brands: 15080 });
  });

  it('keeps the last counts of a source that cannot be read, and tries it again only after six hours', async () => {
    await refresh();
    age(25);
    pages.front = '<html>Something else</html>';
    pages.index = () => ({ status: 500, body: 'error' });
    calls = [];
    await refresh();
    expect(pageRequests().sort()).toEqual(['fgvi612dfz-dsn.algolia.net/1/indexes/*/queries', 'www.parfumo.com/']);
    expect(world()).toMatchObject({ perfumes: 240056, gender: { unisex: 0.6 } });
    calls = [];
    age(5);
    await refresh();
    expect(calls).toEqual([]);
    age(2);
    pages.front = frontPage('240,300');
    await refresh();
    expect(pageRequests()).toContain('www.parfumo.com/');
    expect(world()!.perfumes).toBe(240300);
  });

  it('takes an index answer without counts as a failed reading: no second question right away', async () => {
    pages.index = () => ({ status: 200, body: '{"results":[{"hits":[],"nbHits":0},{"hits":[]}]}' });
    await refresh();
    expect(world()).toMatchObject({ perfumes: 240056, gender: null });
    calls = [];
    await refresh();
    expect(calls).toEqual([]);
  });

  it('keeps the last release years when only their page cannot be read', async () => {
    await refresh();
    age(25);
    pages.front = frontPage('240,200');
    pages.years = '<html>Years of Release</html>';
    pages.index = () => ({ status: 200, body: indexAnswer(146318, { [lastYear]: 5 }) });
    await refresh();
    expect(world()).toMatchObject({ perfumes: 240200, growth: { year: lastYear, perfumes: 13239 } });
  });

  it('looks again at the next chance when a source could not be asked at all', async () => {
    const used = mem.prepare('INSERT INTO upstream_requests (source, at) VALUES (?, ?)');
    for (let i = 0; i < 80; i++) used.run('first', now());
    await refresh();
    expect(pageRequests()).toEqual(['fgvi612dfz-dsn.algolia.net/1/indexes/*/queries']);
    expect(world()).toMatchObject({ perfumes: 146318, brands: null });
    mem.prepare('DELETE FROM upstream_requests').run();
    calls = [];
    await refresh();
    expect(pageRequests()).toEqual(['www.parfumo.com/', 'www.parfumo.com/Release_Years']);
    expect(world()).toMatchObject({ perfumes: 240056, brands: 15071 });
  });
});

describe('the picture of both sources', () => {
  beforeEach(() => refresh());

  it('takes the larger number of perfumes, in total and for each year', () => {
    const w = world()!;
    expect(w.perfumes).toBe(240056);
    expect(w.years.find((y) => y.year === lastYear)).toEqual({ year: lastYear, perfumes: 13409 });
    expect(w.years.find((y) => y.year === thisYear)).toEqual({ year: thisYear, perfumes: 10011 });
    expect(w.years.find((y) => y.year === 1900)).toEqual({ year: 1900, perfumes: 2 });
  });

  it('lists the years newest first, without next year\'s announcements and without mistyped early years', () => {
    const years = world()!.years.map((y) => y.year);
    expect(years[0]).toBe(thisYear);
    expect(years.slice(-2)).toEqual([1668, 1533]);
    expect(years).toEqual([...years].sort((a, b) => b - a));
  });

  it('gives the last complete year as the pace of new perfumes', () => {
    const leap = (lastYear % 4 === 0 && lastYear % 100 !== 0) || lastYear % 400 === 0;
    expect(world()!.growth).toEqual({ year: lastYear, perfumes: 13409, perDay: Math.round((13409 / (leap ? 366 : 365)) * 10) / 10 });
  });

  it('gives shares of wearers, notes and countries, and perfumes per perfumer', () => {
    const w = world()!;
    expect(w.gender).toEqual({ female: 0.3, male: 0.1, unisex: 0.6 });
    expect(w.notes).toEqual([{ name: 'Musk', share: 0.5 }, { name: 'Vanilla', share: 0.25 }]);
    expect(w.countries).toEqual([{ name: 'United States', share: 0.5 }, { name: 'France', share: 0.3 }, { name: 'Italy', share: 0.2 }]);
    expect(w.perfumers).toEqual([{ name: 'Alberto Morillas', perfumes: 562 }, { name: 'Dominique Ropion', perfumes: 465 }]);
  });

  it('dates the number of perfumes by the reading it came from', () => {
    mem.prepare("UPDATE source_counts SET fetched_at = ? WHERE source = 'first'").run(Date.UTC(2026, 9, 3) / 1000);
    expect(world()!.asOf).toBe('2026-10-03');
    // The other listing has grown past it: its number, and its day
    mem.prepare("UPDATE source_counts SET data = json_set(data, '$.perfumes', 300000), fetched_at = ? WHERE source = 'second'").run(Date.UTC(2026, 10, 7) / 1000);
    expect(world()).toMatchObject({ perfumes: 300000, asOf: '2026-11-07', brands: 15071 });
  });

  it('answers with one source alone', () => {
    mem.prepare("DELETE FROM source_counts WHERE source = 'second'").run();
    expect(world()).toMatchObject({ perfumes: 240056, brands: 15071, gender: null, notes: [], perfumers: [], countries: [], growth: { perfumes: 13239 } });
    mem.prepare("DELETE FROM source_counts WHERE source = 'first'").run();
    expect(world()).toBeNull();
  });
});

describe('summary', () => {
  it('counts what the catalog itself holds', async () => {
    const base = { mediaKey: null, image: null, variant: null, year: null, gender: null, rating: null, votes: null };
    const aventus = catalog.upsertItem({ ...base, path: 'Creed/aventus', name: 'Aventus', brand: 'Creed' });
    catalog.upsertItem({ ...base, path: 'Creed/viking', name: 'Viking', brand: 'Creed' });
    catalog.upsertItem({ ...base, path: 'Dior/sauvage', name: 'Sauvage', brand: 'Dior' });
    mem.prepare('INSERT INTO image_meta (id) VALUES (?)').run(aventus);
    expect(summary()).toEqual({ world: null, catalog: { perfumes: 3, brands: 2, images: 1 } });
    await refresh();
    expect(summary().world).toMatchObject({ perfumes: 240056 });
  });
});
