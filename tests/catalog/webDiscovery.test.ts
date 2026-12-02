import Database from 'better-sqlite3';
process.env.AI_GATEWAY_API_KEY = 'test-key-that-is-long-enough-0123456789';
const mem = new Database(':memory:');
jest.mock('../../src/database/database', () => ({ __esModule: true, default: { getDb: () => mem } }));
import * as catalog from '../../src/catalog/catalog';
import * as web from '../../src/catalog/webDiscovery';
import { SourceBusyError } from '../../src/catalog/upstream';
import logger from '../../src/utils/logger';
const sold = { house: 'Maison Alhambra', name: 'Gray Ash', version: null };
const answer = (): web.Searched => ({ addresses: [], pages: new Map(), searches: 1 });
beforeAll(() => catalog.initCatalog());
beforeEach(() => { for (const table of ['upstream_requests', 'upstream_state']) mem.prepare(`DELETE FROM ${table}`).run(); });

it('keeps only valid public shop addresses without changing path case or query', () => {
  expect(web.address('https://www.shop.example/Case?Size=100#top')).toBe('https://www.shop.example/Case?Size=100');
  for (const value of ['https://localhost/a', 'https://127.0.0.1/a', 'https://[::1]/a', 'https://u:p@shop.example/a', 'https://shop.example:444/a', 'https://ebay.de/a', 'https://parfumo.com/a', 'https://parfumo.de/a', 'https://fragrantica.com/a']) expect(web.address(value)).toBeNull();
});
it('keeps each address with its own title and snippet', () => {
  const urls = new Map<string, web.SearchEvidence[]>();
  web.readResult({ results: [{ url: 'https://shop.example/Case#top', title: 'wrong', snippet: '100 ml 1 EUR' }] }, urls);
  expect([...urls]).toEqual([['https://shop.example/Case', [{ title: 'wrong', snippet: '100 ml 1 EUR' }]]]);
});
it('rejects malformed or failed tool output instead of reading it as empty', () => {
  for (const output of [{ error: 'rate_limit' }, 'not a result', {}, null]) expect(() => web.readResult(output, new Map())).toThrow(web.SearchFailed);
});
describe('the pages chosen from the nominations', () => {
  const at = (shop: string, page: string) => `https://${shop}/${page}`;
  it('are at most two of one retailer, in the order nominated, whatever its country domains', () => {
    // As nominated for Dior Vanilla Diorama on 2 December 2026: twelve pages of dior.com, which gave one shop's price
    const dior = ['de_de/a-C1', 'de_de/a-C2', 'en_at/a-Y1', 'fr_fr/a-E2'].map((page) => at('www.dior.com', page));
    const nominated = [...dior, at('www.notino.de', 'a'), at('www.notino.fr', 'a'), at('www.notino.at', 'a'), at('shop-b.example', 'a')];
    expect(web.choosePages(nominated)).toEqual({ addresses: [dior[0], dior[1], at('www.notino.de', 'a'), at('www.notino.fr', 'a'), at('shop-b.example', 'a')], truncated: false });
  });
  it('are at most twelve; only then is the list cut short', () => {
    const many = Array.from({ length: 14 }, (_, i) => at(`shop-${i}.example`, 'a'));
    expect(web.choosePages(many)).toEqual({ addresses: many.slice(0, 12), truncated: true });
    expect(web.choosePages(many.slice(0, 12))).toEqual({ addresses: many.slice(0, 12), truncated: false });
  });
});
describe('without a key for the gateway', () => {
  it('there is no search: none is made, whoever asks for one', async () => {
    const saved = process.env.AI_GATEWAY_API_KEY;
    delete process.env.AI_GATEWAY_API_KEY;
    try {
      let fresh!: typeof web;
      await jest.isolateModulesAsync(async () => { fresh = await import('../../src/catalog/webDiscovery'); });
      const asked = jest.fn(async () => answer());
      fresh.finder.leads = asked;
      expect(fresh.open()).toBe(false);
      const refusal = await fresh.discover({ sold, market: 'eu' }).catch((err: Error) => err);
      expect((refusal as Error).name).toBe('SourceBusyError');
      expect(asked).not.toHaveBeenCalled();
      // Nothing was counted either
      expect(mem.prepare("SELECT COUNT(*) AS n FROM upstream_requests WHERE source = 'price-search'").get()).toEqual({ n: 0 });
    } finally {
      process.env.AI_GATEWAY_API_KEY = saved;
    }
    expect(web.open()).toBe(true);
  });
});

describe('a search', () => {
  const ask = { sold, market: 'eu' as const };
  let real: typeof web.finder.leads;
  let warned: jest.SpyInstance;
  beforeEach(() => { real = web.finder.leads; warned = jest.spyOn(logger, 'warn').mockImplementation(() => logger); });
  afterEach(() => { web.finder.leads = real; warned.mockRestore(); });
  const requests = () => (mem.prepare("SELECT COUNT(*) AS n FROM upstream_requests WHERE source = 'price-search'").get() as { n: number }).n;

  it('is counted, and hands on what the finder found', async () => {
    const given = answer();
    web.finder.leads = jest.fn(async () => given);
    expect(await web.discover(ask)).toBe(given);
    expect(web.finder.leads).toHaveBeenCalledWith(ask);
    expect(requests()).toBe(1);
    expect(web.waitFor()).toBe(0);
  });

  it('is not made beyond six in ten minutes: the seventh has to wait, and is told for how long', async () => {
    web.finder.leads = jest.fn(async () => answer());
    for (let i = 0; i < 6; i++) await web.discover(ask);
    await expect(web.discover(ask)).rejects.toBeInstanceOf(SourceBusyError);
    expect(web.finder.leads).toHaveBeenCalledTimes(6);
    expect(requests()).toBe(6);
    const wait = web.waitFor();
    expect(wait).toBeGreaterThan(9 * 60);
    expect(wait).toBeLessThanOrEqual(10 * 60);
  });

  it('is not made beyond twenty in an hour or sixty in a day either', async () => {
    web.finder.leads = jest.fn(async () => answer());
    const at = () => Math.floor(Date.now() / 1000);
    const fill = mem.prepare('INSERT INTO upstream_requests (source, at) VALUES (?, ?)');
    // Nineteen in the last hour, none in the last ten minutes: one more can be made, and then none
    for (let i = 0; i < 19; i++) fill.run('price-search', at() - 1800);
    await web.discover(ask);
    await expect(web.discover(ask)).rejects.toBeInstanceOf(SourceBusyError);
    expect(web.waitFor()).toBeGreaterThan(29 * 60);
    expect(web.waitFor()).toBeLessThanOrEqual(30 * 60);
    // Fifty-nine in the last day, none in the last hour: one more, and then none until the oldest is a day old
    mem.prepare('DELETE FROM upstream_requests').run();
    for (let i = 0; i < 59; i++) fill.run('price-search', at() - 7200);
    await web.discover(ask);
    await expect(web.discover(ask)).rejects.toBeInstanceOf(SourceBusyError);
    expect(web.waitFor()).toBeGreaterThan(21 * 3600);
    expect(web.finder.leads).toHaveBeenCalledTimes(2);
  });

  it('rests six hours at most, however often it is refused', async () => {
    web.finder.leads = jest.fn(async () => { throw Object.assign(new Error('down'), { statusCode: 503 }); });
    for (let i = 0; i < 9; i++) {
      // Each time the rest is over and the budget free again
      mem.prepare("UPDATE upstream_state SET value = '0' WHERE key = 'price-search:paused_until'").run();
      mem.prepare('DELETE FROM upstream_requests').run();
      await expect(web.discover(ask)).rejects.toBeInstanceOf(SourceBusyError);
    }
    expect(web.finder.leads).toHaveBeenCalledTimes(9);
    expect(web.waitFor()).toBeGreaterThan(6 * 3600 - 5);
    expect(web.waitFor()).toBeLessThanOrEqual(6 * 3600);
  });

  it('that the gateway answers with a refusal rests every search: ten minutes, then twice as long, and from the start again after one that worked', async () => {
    const refused = Object.assign(new Error('Insufficient credit'), { name: 'GatewayError', statusCode: 402 });
    web.finder.leads = jest.fn(async () => { throw refused; });
    await expect(web.discover(ask)).rejects.toBeInstanceOf(SourceBusyError);
    expect(web.waitFor()).toBeGreaterThan(9 * 60);
    expect(web.waitFor()).toBeLessThanOrEqual(10 * 60);
    expect(warned.mock.calls[0][0]).toMatch(/price search cannot be asked \(GatewayError \(HTTP 402\)\); none for 10 min/);
    // While it rests nothing is asked
    await expect(web.discover(ask)).rejects.toBeInstanceOf(SourceBusyError);
    expect(web.finder.leads).toHaveBeenCalledTimes(1);
    // The rest over, refused again: twenty minutes
    mem.prepare("UPDATE upstream_state SET value = '0' WHERE key = 'price-search:paused_until'").run();
    await expect(web.discover(ask)).rejects.toBeInstanceOf(SourceBusyError);
    expect(web.waitFor()).toBeGreaterThan(19 * 60);
    expect(warned.mock.calls[1][0]).toMatch(/none for 20 min/);
    // One that works: the next refusal rests ten minutes again
    mem.prepare("UPDATE upstream_state SET value = '0' WHERE key = 'price-search:paused_until'").run();
    web.finder.leads = jest.fn(async () => answer());
    await web.discover(ask);
    web.finder.leads = jest.fn(async () => { throw refused; });
    await expect(web.discover(ask)).rejects.toBeInstanceOf(SourceBusyError);
    expect(web.waitFor()).toBeLessThanOrEqual(10 * 60);
  });

  it('that never reached the gateway rests every search too; so does a status or a failure to connect that the SDK wraps in an error of its own', async () => {
    for (const err of [
      Object.assign(new TypeError('fetch failed'), { cause: Object.assign(new Error('getaddrinfo'), { code: 'ENOTFOUND' }) }),
      Object.assign(new Error('Cannot connect to API'), { cause: new TypeError('fetch failed') }),
      Object.assign(new Error('No object generated'), { cause: Object.assign(new Error('Too many requests'), { statusCode: 429 }) }),
      // As the SDK gives up after its own retries: the gateway's answer is the last of the errors it holds
      Object.assign(new Error('Failed after 2 attempts. Last error: slow down'), { name: 'AI_RetryError', reason: 'maxRetriesExceeded', lastError: Object.assign(new Error('slow down'), { name: 'GatewayRateLimitError', statusCode: 429 }), errors: [] }),
      Object.assign(new Error('Failed after 2 attempts'), { name: 'AI_RetryError', errors: [Object.assign(new Error('upstream down'), { statusCode: 503 })] }),
      Object.assign(new Error('Failed after 2 attempts'), { name: 'AI_RetryError', lastError: Object.assign(new Error('Cannot connect'), { cause: Object.assign(new TypeError('fetch failed'), { cause: Object.assign(new Error('connect ECONNREFUSED'), { code: 'ECONNREFUSED' }) }) }) }),
      // A connection that broke while the answer was read says so only by its code
      Object.assign(new TypeError('terminated'), { cause: Object.assign(new Error('other side closed'), { name: 'SocketError', code: 'UND_ERR_SOCKET' }) }),
      Object.assign(new Error('read ECONNRESET'), { code: 'ECONNRESET' }),
      // The SDK's error for a key the gateway does not accept carries no status at all: it is told by what it is
      Object.assign(new Error('\u001b[1m\u001b[31mUnauthenticated request to AI Gateway.\u001b[0m\n\nTo authenticate, set the key.'), { name: 'GatewayAuthenticationError' }),
    ]) {
      // Each error meets a search that could be made: neither resting nor over its budget
      mem.prepare('DELETE FROM upstream_state').run();
      mem.prepare('DELETE FROM upstream_requests').run();
      expect(web.waitFor()).toBe(0);
      const finder = jest.fn(async () => { throw err; });
      web.finder.leads = finder;
      await expect(web.discover(ask)).rejects.toBeInstanceOf(SourceBusyError);
      expect(finder).toHaveBeenCalledTimes(1);
      expect(web.waitFor()).toBeGreaterThan(9 * 60);
    }
  });

  it('whose search tool says it failed rests every search: the tool\'s trouble is not this perfume\'s', async () => {
    // Also a kind this module has never heard of: whatever the tool says but "I will not take this question" is its trouble
    for (const kind of ['rate_limit', 'api_error', 'timeout', 'unknown', 'unreadable', 'gateway_rate_limit', 'configuration_error', 'a kind of tomorrow']) {
      mem.prepare('DELETE FROM upstream_state').run();
      mem.prepare('DELETE FROM upstream_requests').run();
      web.finder.leads = jest.fn(async () => { throw new web.SearchFailed(kind, kind === 'rate_limit' ? 429 : null); });
      await expect(web.discover(ask)).rejects.toBeInstanceOf(SourceBusyError);
      expect(web.waitFor()).toBeGreaterThan(9 * 60);
    }
    expect(warned.mock.calls[0][0]).toMatch(/price search cannot be asked \(SearchFailed \(HTTP 429\): the search tool failed \(rate_limit, HTTP 429\)\)/);
    // A question the tool would not take is this search's own failure
    mem.prepare('DELETE FROM upstream_state').run();
    mem.prepare('DELETE FROM upstream_requests').run();
    const refused = new web.SearchFailed('invalid_input', 400);
    web.finder.leads = jest.fn(async () => { throw refused; });
    await expect(web.discover(ask)).rejects.toBe(refused);
    expect(web.waitFor()).toBe(0);
  });

  it('that fails for a reason of its own (no list from the model, no search made) is that search\'s failure: nothing rests', async () => {
    for (const err of [Object.assign(new Error('No object generated: response did not match schema.'), { name: 'AI_NoObjectGeneratedError' }), Object.assign(new Error('the model answered without searching'), { name: 'NoSearchMade' })]) {
      web.finder.leads = jest.fn(async () => { throw err; });
      await expect(web.discover(ask)).rejects.toBe(err);
      expect(web.waitFor()).toBe(0);
    }
    expect(warned).not.toHaveBeenCalled();
    // Each was counted against the budget all the same: it was made
    expect(requests()).toBe(2);
  });

  it('that ran out of its time rests every search, and is that search\'s failure too: one perfume whose search never ends is not first in line after every rest', async () => {
    const slow = Object.assign(new Error('The operation was aborted due to timeout'), { name: 'TimeoutError' });
    // Also as the SDK hands it on: inside an error of its own
    for (const err of [slow, Object.assign(new Error('Failed to process successful response'), { name: 'AI_APICallError', cause: slow })]) {
      mem.prepare('DELETE FROM upstream_state').run();
      web.finder.leads = jest.fn(async () => { throw err; });
      await expect(web.discover(ask)).rejects.toBe(err);
      expect(web.waitFor()).toBeGreaterThan(9 * 60);
    }
    expect(warned.mock.calls[0][0]).toMatch(/price search cannot be asked \(TimeoutError\); none for 10 min/);
  });

  it('puts into the log the kind of failure and its status, and of its words only this module\'s own', () => {
    // A gateway may repeat what it was sent, and the SDK quotes the model, whose words are a page's: neither reaches the log
    expect(web.said(Object.assign(new Error('Invalid API key vck_0123456789abcdefghijklmnopqrstuvwxyz provided'), { name: 'GatewayAuthenticationError', statusCode: 401 }))).toBe('GatewayAuthenticationError (HTTP 401)');
    expect(web.said(Object.assign(new Error('No object generated: could not parse the response.'), { name: 'AI_NoObjectGeneratedError', text: 'Gray Ash 100 ml 20,29 €' }))).toBe('AI_NoObjectGeneratedError');
    expect(web.said('plain words')).toBe('string');
    expect(web.said(new web.SearchFailed('rate_limit', 429))).toBe('SearchFailed (HTTP 429): the search tool failed (rate_limit, HTTP 429)');
    expect(web.said(Object.assign(new Error('the model answered without searching'), { name: 'NoSearchMade' }))).toBe('NoSearchMade: the model answered without searching');
  });
});
