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
const loren = { naslov: 'Loren', dizajner: 'Al Ambra', godina: 2024, id: 91360, slug: 'Al-Ambra/Loren', spol: 'unisex' };
const lorenHit = { brand: 'Al Ambra', name: 'Loren', year: 2024, sid: 91360, slug: 'Al-Ambra/Loren', gender: 'unisex' };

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
  it('reads house, name, year, wearer and the perfume\'s page, and skips incomplete or broken ones', () => {
    const body = answer([loren, { naslov: 'No House' }, { naslov: 5, dizajner: 'X' }, { naslov: ' Lorena ', dizajner: 'Amzan', godina: '2025' }]);
    expect(parseHits(body)).toEqual([lorenHit, { brand: 'Amzan', name: 'Lorena', year: null, sid: null, slug: null, gender: null }]);
    // A page address is taken only in the shape the source writes it; a number only as a whole one
    const odd = answer([{ ...loren, slug: '../../etc/passwd', id: 12.5, spol: 'robots' }, { ...loren, slug: 'Al-Ambra/Loren?x=1', id: '91360' }]);
    expect(parseHits(odd)).toEqual([{ ...lorenHit, sid: null, slug: null, gender: null }, { ...lorenHit, sid: null, slug: null }]);
    expect(parseHits(answer([null, 7, loren]))).toHaveLength(1);
    expect(parseHits(answer([]))).toEqual([]);
  });
  it('tells an answer without perfumes from something that is not an answer', () => {
    expect(parseHits('<html>error</html>')).toBeNull();
    expect(parseHits('{"results":[]}')).toBeNull();
    expect(parseHits('{"message":"indexName is not valid"}')).toBeNull();
  });
});

describe('search', () => {
  it('reads the key once, asks the index with it, and stores the answer', async () => {
    expect(await search('Loren', 'waiting')).toEqual([lorenHit]);
    expect(calls.map((c) => new URL(c.url).host)).toEqual(['www.fragrantica.com', 'fgvi612dfz-dsn.algolia.net']);
    const sent = calls[1].request!;
    expect(sent.headers!['X-Algolia-API-Key']).toBe(keyFor(now() + 20 * 24 * HOUR));
    expect(JSON.parse(sent.body!).requests[0]).toMatchObject({
      indexName: 'fragrantica_perfumes', query: 'loren', removeWordsIfNoResults: 'allOptional',
      attributesToRetrieve: ['naslov', 'dizajner', 'godina', 'id', 'slug', 'spol'],
    });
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

  it('asks once more for a text whose stored answer lacks the perfumes\' pages (stored before they were kept)', async () => {
    mem.prepare("INSERT INTO name_search (query, hits) VALUES ('oldformat', ?)").run(JSON.stringify([{ brand: 'Al Ambra', name: 'Loren', year: 2024 }]));
    const toIndex = () => calls.filter((c) => c.url.includes('algolia.net')).length;
    expect(await search('oldformat', 'waiting')).toEqual([lorenHit]);
    expect(toIndex()).toBe(1);
    expect(await search('oldformat', 'waiting')).toEqual([lorenHit]);
    expect(toIndex()).toBe(1);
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
    setState('key_retry_at', now() - HOUR);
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

  it('stops asking for five minutes after the index fails, and stores nothing', async () => {
    for (const failure of [{ status: 500, body: 'error' }, { status: 200, body: '<html>maintenance</html>' }]) {
      setState('off_until', 0);
      calls = [];
      index = () => failure;
      expect(await search('one', 'waiting')).toBeNull();
      index = () => ({ status: 200, body: answer([loren]) });
      // Thirty more labels in the same scan: none of them waits on the index
      for (let i = 0; i < 30; i++) expect(await search(`label ${i}`, 'waiting')).toBeNull();
      expect(calls.filter((c) => c.url.includes('algolia')).length).toBe(1);
    }
    // Later: the same text is asked again, as nothing was stored for it
    setState('off_until', now() - 1);
    expect(await search('one', 'waiting')).toHaveLength(1);
  });

  it('gives the index a short time limit, and carries on when the request itself fails', async () => {
    await search('one', 'waiting');
    expect(calls[1].request!.timeoutSeconds).toBeLessThanOrEqual(10);
    const working = transport.get;
    transport.get = async (url) => {
      if (url.includes('algolia')) throw new Error('request failed: curl: (28) Operation timed out');
      return { status: 200, body: page, redirect: '' };
    };
    try {
      expect(await search('two', 'waiting')).toBeNull();
      expect(await search('three', 'waiting')).toBeNull();
    } finally {
      transport.get = working;
    }
  });

  it('reads the key on the share kept for waiting requests, whoever asks first', async () => {
    // Background work has used up its share of the second source, as the enrichment job does all day
    const used = mem.prepare('INSERT INTO upstream_requests (source, at) VALUES (?, ?)');
    for (let i = 0; i < 4; i++) used.run('second', now());
    expect(await search('typed text', 'background')).toHaveLength(1);
    expect(calls.map((c) => new URL(c.url).host)).toEqual(['www.fragrantica.com', 'fgvi612dfz-dsn.algolia.net']);
  });

  it('does not start the hour of waiting when no request for the page could be sent', async () => {
    const used = mem.prepare('INSERT INTO upstream_requests (source, at) VALUES (?, ?)');
    for (let i = 0; i < 8; i++) used.run('second', now());
    expect(await search('one', 'waiting')).toBeNull();
    expect(calls).toHaveLength(0);
    mem.prepare("DELETE FROM upstream_requests WHERE source = 'second'").run();
    expect(await search('one', 'waiting')).toHaveLength(1);
  });

  it('waits twelve hours after the search page is refused: every refusal pauses the whole source', async () => {
    const working = transport.get;
    transport.get = async (url, request) => {
      calls.push({ url, request });
      return { status: 403, body: 'refused', redirect: '' };
    };
    try {
      expect(await search('one', 'waiting')).toBeNull();
    } finally {
      transport.get = working;
    }
    // The pause of the source ends after an hour; the page is still left alone
    mem.prepare("UPDATE upstream_state SET value = '0' WHERE key = 'second:paused_until'").run();
    expect(await search('two', 'waiting')).toBeNull();
    expect(calls).toHaveLength(1);
    const retry = Number((mem.prepare("SELECT value FROM upstream_state WHERE key = 'search:key_retry_at'").get() as { value: string }).value);
    expect(retry - now()).toBeGreaterThan(11 * HOUR);
  });

  it('ignores the refusal of a key that has been replaced meanwhile', async () => {
    await search('first text', 'waiting');
    const oldKey = keyFor(now() + 20 * 24 * HOUR);
    const newKey = keyFor(now() + 20 * 24 * HOUR, 'b');
    // A request with the old key is still under way when another search has already stored a new key
    index = () => {
      mem.prepare("INSERT OR REPLACE INTO upstream_state (key, value) VALUES ('search:key', ?)").run(newKey);
      setState('key_read_at', now());
      return { status: 403, body: '' };
    };
    expect(await search('second text', 'waiting')).toBeNull();
    expect(calls[calls.length - 1].request!.headers!['X-Algolia-API-Key']).toBe(oldKey);
    // The search is not switched off, and the new key is used
    index = () => ({ status: 200, body: answer([loren]) });
    expect(await search('third text', 'waiting')).toHaveLength(1);
    expect(calls[calls.length - 1].request!.headers!['X-Algolia-API-Key']).toBe(newKey);
  });

  it('asks with at most 200 characters, cut between words', async () => {
    await search(Array.from({ length: 80 }, (_, i) => `word${i}`).join(' '), 'waiting');
    const query = JSON.parse(calls[1].request!.body!).requests[0].query as string;
    expect(query.length).toBeLessThanOrEqual(200);
    expect(query.endsWith(' ')).toBe(false);
    expect(query.split(' ').every((word) => /^word\d+$/.test(word))).toBe(true);
  });

  it('pauses after "too many requests"', async () => {
    index = () => ({ status: 429, body: '' });
    expect(await search('one', 'waiting')).toBeNull();
    index = () => ({ status: 200, body: answer([loren]) });
    expect(await search('two', 'waiting')).toBeNull();
    expect(calls).toHaveLength(2);
  });

  it('is off together with the second source or on its own, and ignores texts too short to mean anything', async () => {
    for (const name of ['SECOND_SOURCE', 'NAME_SEARCH']) {
      process.env[name] = 'false';
      const off = await search('loren', 'waiting').finally(() => { delete process.env[name]; });
      expect(off).toBeNull();
    }
    expect(await search('lo', 'waiting')).toBeNull();
    expect(calls).toHaveLength(0);
  });
});
