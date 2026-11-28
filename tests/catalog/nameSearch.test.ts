import Database from 'better-sqlite3';

const mem = new Database(':memory:');
jest.mock('../../src/database/database', () => ({ __esModule: true, default: { getDb: () => mem } }));

import * as catalog from '../../src/catalog/catalog';
import { transport, PageRequest } from '../../src/catalog/upstream';
import { parseSearchPage, parseHits, search } from '../../src/catalog/nameSearch';

const HOUR = 3600;
const now = () => Math.floor(Date.now() / 1000);
const keyFor = (until: number, seed = 'a') => Buffer.from(`${seed.repeat(64)}validUntil=${until}`).toString('base64');
const pageWith = (key: string, app = 'FGVI612DFZ') => `<html><script>
  let md5 = "45036c42ccf9bca9e70cc5b98c3efe4b"; let other = "${Buffer.from('x'.repeat(90)).toString('base64')}";
  let toAbby = "${key}"; window.fragranticaRuntime = {"algoliaAppId":"${app}","tinyApiKey":"7hgk"};
</script></html>`;
const answer = (hits: unknown[]) => JSON.stringify({ results: [{ hits }] });
const loren = { naslov: 'Loren', dizajner: 'Al Ambra', godina: 2024, id: 91360 };

const original = transport.get;
let calls: Array<{ url: string; request?: PageRequest }>;
let page: string;
let index: () => { status: number; body: string };
const setState = (key: string, value: number) => mem.prepare('INSERT OR REPLACE INTO upstream_state (key, value) VALUES (?, ?)').run(`search:${key}`, String(value));

beforeAll(() => {
  catalog.initCatalog();
  transport.noGap = true;
  transport.get = async (url, request) => {
    calls.push({ url, request });
    if (url.includes('algolia.net')) return { ...index(), redirect: '' };
    return { status: 200, body: page, redirect: '' };
  };
});
afterAll(() => { transport.get = original; transport.noGap = false; });
beforeEach(() => {
  calls = [];
  page = pageWith(keyFor(now() + 20 * 24 * HOUR));
  index = () => ({ status: 200, body: answer([loren]) });
  for (const table of ['upstream_requests', 'upstream_state', 'name_search']) mem.prepare(`DELETE FROM ${table}`).run();
});

describe('search page', () => {
  it('finds the key by the expiry it carries, among other long texts', () => {
    const until = now() + 5 * 24 * HOUR;
    expect(parseSearchPage(pageWith(keyFor(until)))).toEqual({ key: keyFor(until), until });
  });
  it('gives nothing for a page without a key or for another search application', () => {
    expect(parseSearchPage('<html>Perfumes Search</html>')).toBeNull();
    expect(parseSearchPage(pageWith(keyFor(now() + HOUR), 'OTHERAPP01'))).toBeNull();
  });
});

describe('answers', () => {
  it('reads house, name and year, and skips incomplete or broken ones', () => {
    const body = answer([loren, { naslov: 'No House' }, { naslov: 5, dizajner: 'X' }, { naslov: ' Lorena ', dizajner: 'Amzan', godina: '2025' }]);
    expect(parseHits(body)).toEqual([{ brand: 'Al Ambra', name: 'Loren', year: 2024 }, { brand: 'Amzan', name: 'Lorena', year: null }]);
    expect(parseHits('<html>error</html>')).toEqual([]);
    expect(parseHits('{"results":[]}')).toEqual([]);
  });
});

describe('search', () => {
  it('reads the key once, asks the index with it, and stores the answer', async () => {
    expect(await search('Loren', 'waiting')).toEqual([{ brand: 'Al Ambra', name: 'Loren', year: 2024 }]);
    expect(calls.map((c) => new URL(c.url).host)).toEqual(['www.fragrantica.com', 'fgvi612dfz-dsn.algolia.net']);
    const sent = calls[1].request!;
    expect(sent.headers!['X-Algolia-API-Key']).toBe(keyFor(now() + 20 * 24 * HOUR));
    expect(JSON.parse(sent.body!).requests[0]).toMatchObject({ indexName: 'fragrantica_perfumes', query: 'loren', removeWordsIfNoResults: 'allOptional' });
    // Asked again, in any spelling: no request
    expect(await search('  LOREN ', 'background')).toHaveLength(1);
    expect(calls).toHaveLength(2);
    // Another text: the stored key is used
    await search('Oud & Roses EXTRAIT DE PARFUM 60 ml', 'waiting');
    expect(calls.map((c) => new URL(c.url).host).slice(2)).toEqual(['fgvi612dfz-dsn.algolia.net']);
    // Sizes, the concentration and "&" are not part of what is asked
    expect(JSON.parse(calls[2].request!.body!).requests[0].query).toBe('oud roses');
    await search('oud and roses', 'waiting');
    expect(calls).toHaveLength(3);
  });

  it('remembers that nothing was found, for a day', async () => {
    index = () => ({ status: 200, body: answer([]) });
    expect(await search('zzzzzz', 'waiting')).toEqual([]);
    expect(await search('zzzzzz', 'waiting')).toEqual([]);
    expect(calls).toHaveLength(2);
    mem.prepare("UPDATE name_search SET fetched_at = datetime('now', '-2 days')").run();
    await search('zzzzzz', 'waiting');
    expect(calls).toHaveLength(3);
  });

  it('replaces a key that is about to expire', async () => {
    setState('key_until', now() + HOUR);
    mem.prepare("INSERT OR REPLACE INTO upstream_state (key, value) VALUES ('search:key', 'oldkey')").run();
    await search('loren', 'waiting');
    expect(calls).toHaveLength(2);
    expect(calls[1].request!.headers!['X-Algolia-API-Key']).not.toBe('oldkey');
  });

  it('replaces a refused key at the next search, when it was read over an hour ago', async () => {
    await search('first text', 'waiting');
    setState('key_read_at', now() - 2 * HOUR);
    index = () => ({ status: 403, body: '{"message":"Invalid Application-ID or API key"}' });
    expect(await search('second text', 'waiting')).toBeNull();
    page = pageWith(keyFor(now() + 20 * 24 * HOUR, 'b'));
    index = () => ({ status: 200, body: answer([loren]) });
    expect(await search('second text', 'waiting')).toHaveLength(1);
    expect(calls.map((c) => new URL(c.url).host).slice(2)).toEqual(['fgvi612dfz-dsn.algolia.net', 'www.fragrantica.com', 'fgvi612dfz-dsn.algolia.net']);
    expect(calls[4].request!.headers!['X-Algolia-API-Key']).toBe(keyFor(now() + 20 * 24 * HOUR, 'b'));
  });

  it('stops searching for a while when a key fresh from the page is refused', async () => {
    index = () => ({ status: 403, body: '' });
    expect(await search('one', 'waiting')).toBeNull();
    expect(await search('two', 'waiting')).toBeNull();
    expect(await search('three', 'waiting')).toBeNull();
    expect(calls).toHaveLength(2);
  });

  it('reads the search page at most once an hour when it holds no key', async () => {
    page = '<html>Perfumes Search</html>';
    expect(await search('one', 'waiting')).toBeNull();
    expect(await search('two', 'waiting')).toBeNull();
    expect(calls).toHaveLength(1);
  });

  it('gives up quietly when the page or the index cannot be asked', async () => {
    index = () => ({ status: 500, body: 'error' });
    expect(await search('one', 'waiting')).toBeNull();
    // Not stored: the same text is asked again
    index = () => ({ status: 200, body: answer([loren]) });
    expect(await search('one', 'waiting')).toHaveLength(1);
  });

  it('pauses after "too many requests"', async () => {
    index = () => ({ status: 429, body: '' });
    expect(await search('one', 'waiting')).toBeNull();
    index = () => ({ status: 200, body: answer([loren]) });
    expect(await search('two', 'waiting')).toBeNull();
    expect(calls).toHaveLength(2);
  });

  it('is off together with the second source, and ignores texts too short to mean anything', async () => {
    process.env.SECOND_SOURCE = 'false';
    const off = await search('loren', 'waiting').finally(() => { delete process.env.SECOND_SOURCE; });
    expect(off).toBeNull();
    expect(await search('lo', 'waiting')).toBeNull();
    expect(calls).toHaveLength(0);
  });
});
