import Database from 'better-sqlite3';
const mem = new Database(':memory:');
jest.mock('../../src/database/database', () => ({ __esModule: true, default: { getDb: () => mem } }));
import * as catalog from '../../src/catalog/catalog';
import { transport } from '../../src/catalog/upstream';
import http from 'http';
import { BlockList, type AddressInfo } from 'net';
import { network, readPages, shopClient, publicLookup, PAGE_AGENT } from '../../src/catalog/webPages';
const original = shopClient.get;
const lookup = network.lookup;
const response = (body = '', status = 200, redirect = '') => ({ status, body, redirect });
let calls: string[];
beforeAll(() => catalog.initCatalog());
beforeEach(() => {
  mem.prepare('DELETE FROM upstream_state').run();
  transport.noGap = true; calls = [];
  network.lookup = async () => [{ address: '93.184.216.34', family: 4 }];
  shopClient.get = async url => { calls.push(url); return url.endsWith('/robots.txt') ? response('', 404) : response('<html>hello</html>'); };
});
afterAll(() => { shopClient.get = original; network.lookup = lookup; transport.noGap = false; });
it('asks each page once, through the shop client, within 15 seconds', async () => {
  shopClient.get = jest.fn(async () => response('', 404));
  const [page] = await readPages(['https://shop.example/Case?Size=100']);
  expect(page.status).toBe('gone');
  expect(shopClient.get).toHaveBeenLastCalledWith('https://shop.example/Case?Size=100', expect.any(Number));
  expect((shopClient.get as jest.Mock).mock.calls.every(c => c[1] <= 15)).toBe(true);
});
it('honours robots for the name it gives, and caches the file for a day', async () => {
  shopClient.get = async url => { calls.push(url); return response(url.endsWith('/robots.txt') ? 'User-agent: *\nDisallow: /private\nAllow: /private/open\n\nUser-agent: PriceCheck\nDisallow: /ours' : 'ok'); };
  // The group for its own name is the one that applies: a browser would keep out of /private, this reader out of /ours
  expect((await readPages(['https://shop.example/private', 'https://shop.example/private/open', 'https://shop.example/ours'])).map(p => p.status)).toEqual(['answered', 'answered', 'unread']);
  expect(calls).toEqual(['https://shop.example/robots.txt', 'https://shop.example/private', 'https://shop.example/private/open']);
});
it.each([403, 429])('rests a refusing host for a day after HTTP %s, including its robots file', async status => {
  shopClient.get = async url => { calls.push(url); return response('', status); };
  await readPages(['https://shop.example/a', 'https://shop.example/b']);
  expect(calls).toEqual(['https://shop.example/robots.txt']);
  const clock = jest.spyOn(Date, 'now').mockReturnValue(Date.now() + 86400001);
  await readPages(['https://shop.example/c']);
  clock.mockRestore();
  expect(calls).toHaveLength(2);
});
it('tells a page the shop says is gone (404, 410) from one it would not show', async () => {
  shopClient.get = async url => { calls.push(url); return url.endsWith('/robots.txt') ? response('', 404) : response('', url.includes('/gone') ? 404 : url.includes('/removed') ? 410 : url.includes('/busy') ? 503 : 200); };
  expect((await readPages(['https://a.example/gone', 'https://b.example/removed', 'https://c.example/busy'])).map(p => p.status)).toEqual(['gone', 'gone', 'unread']);
});
it('stops after a refusal of the product page without another endpoint', async () => {
  shopClient.get = async url => { calls.push(url); return response('', url.endsWith('/robots.txt') ? 404 : 403); };
  await readPages(['https://shop.example/a', 'https://shop.example/b']);
  expect(calls).toEqual(['https://shop.example/robots.txt', 'https://shop.example/a']);
});
it('checks every redirect and its robots, preserving the final address', async () => {
  shopClient.get = async url => { calls.push(url); return url.endsWith('/robots.txt') ? response('', 404) : url.includes('shop.example') ? response('', 302, 'https://next.example/Case?Size=50#top') : response('ok'); };
  expect(await readPages(['https://shop.example/a'])).toMatchObject([{ status: 'answered', address: 'https://next.example/Case?Size=50' }]);
  expect(calls).toEqual(['https://shop.example/robots.txt', 'https://shop.example/a', 'https://next.example/robots.txt', 'https://next.example/Case?Size=50']);
});
it.each(['http://shop.example/a', 'https://localhost/a', 'https://127.0.0.1/a', 'https://www.parfumo.de/a', 'https://www.fragrantica.com/a', 'https://www.ebay.de/a'])('does not request forbidden address %s, also as a redirect', async url => {
  await readPages([url]); expect(calls).toEqual([]);
  shopClient.get = async at => { calls.push(at); return at.endsWith('/robots.txt') ? response('', 404) : response('', 302, url); };
  expect((await readPages(['https://shop.example/a']))[0].status).toBe('unread');
  expect(calls).toHaveLength(2);
});
it('follows at most three redirects', async () => {
  shopClient.get = async url => { calls.push(url); return url.endsWith('/robots.txt') ? response('', 404) : response('', 302, '/again'); };
  expect((await readPages(['https://shop.example/a']))[0].status).toBe('unread');
  expect(calls).toHaveLength(5);
});
it('a timeout or body cap failure is unread, with no second try', async () => {
  shopClient.get = async url => { calls.push(url); if (url.endsWith('/robots.txt')) return response('', 404); throw new Error('answer too large'); };
  expect((await readPages(['https://shop.example/a']))[0].status).toBe('unread');
  expect(calls).toHaveLength(2);
});
it('keeps at most three pages active and one request per host', async () => {
  let active = 0, most = 0;
  const hosts = new Set<string>();
  shopClient.get = async url => {
    const host = new URL(url).hostname;
    expect(hosts.has(host)).toBe(false); hosts.add(host); active++; most = Math.max(most, active);
    await new Promise(r => setTimeout(r, 5));
    active--; hosts.delete(host);
    return response('', url.endsWith('/robots.txt') ? 404 : 200);
  };
  await readPages(['https://a.example/1', 'https://a.example/2', 'https://b.example/1', 'https://c.example/1', 'https://d.example/1']);
  expect(most).toBeLessThanOrEqual(3);
});
it('separates requests by the host gap and honours a longer robots crawl delay', async () => {
  jest.useFakeTimers(); transport.noGap = false;
  try {
    shopClient.get = async url => { calls.push(url); return url.endsWith('/robots.txt') ? response('User-agent: *\nCrawl-delay: 4') : response('ok'); };
    const pending = readPages(['https://gap.example/a']);
    await jest.advanceTimersByTimeAsync(0);
    expect(calls).toEqual(['https://gap.example/robots.txt']);
    await jest.advanceTimersByTimeAsync(3999);
    expect(calls).toHaveLength(1);
    await jest.advanceTimersByTimeAsync(1);
    expect((await pending)[0].status).toBe('answered');
    expect(calls).toHaveLength(2);
  } finally { jest.useRealTimers(); transport.noGap = true; }
});

describe('the shop client itself', () => {
  let server: http.Server, base: string, seen: http.IncomingHttpHeaders;
  beforeAll(async () => {
    server = http.createServer((req, res) => {
      seen = req.headers;
      if (req.url === '/stall') return;
      if (req.url === '/latin-header') { res.writeHead(200, { 'Content-Type': 'text/html; charset=iso-8859-1' }); res.end(Buffer.from('<html>Größe</html>', 'latin1')); return; }
      if (req.url === '/latin-meta') { res.writeHead(200); res.end(Buffer.from('<meta charset=windows-1252>Größe', 'latin1')); return; }
      if (req.url === '/moved') { res.writeHead(302, { Location: 'https://next.example/page' }); res.end(); return; }
      if (req.url === '/huge') { res.writeHead(200); res.end(Buffer.alloc(6 * 1024 * 1024 + 1, 'x')); return; }
      res.writeHead(200, { 'Content-Type': 'text/html' }); res.end('<html>ok</html>');
    });
    await new Promise<void>((resolve) => server.listen(0, '127.0.0.1', resolve));
    base = `http://127.0.0.1:${(server.address() as AddressInfo).port}`;
  });
  afterAll(() => new Promise<void>((resolve) => { server.closeAllConnections(); server.close(() => resolve()); }));

  it('gives its own name, not a browser\'s, and reads the page', async () => {
    expect(await original(`${base}/page`, 5)).toEqual({ status: 200, body: '<html>ok</html>', redirect: '' });
    expect(seen['user-agent']).toBe(PAGE_AGENT);
    expect(PAGE_AGENT).toBe('PriceCheck/1.0');
  });
  it('does not follow a redirect itself: the reader checks each hop', async () => {
    expect(await original(`${base}/moved`, 5)).toMatchObject({ status: 302, redirect: 'https://next.example/page' });
  });
  it('aborts a real server that never answers within the specified limit', async () => {
    const started = Date.now();
    await expect(original(`${base}/stall`, 0.1)).rejects.toThrow();
    expect(Date.now() - started).toBeLessThan(1500);
  });
  it.each(['/latin-header', '/latin-meta'])('decodes the declared charset for %s', async path => {
    expect((await original(`${base}${path}`, 5)).body).toContain('Größe');
  });
  it.each(['127.0.0.1', '10.0.0.1', '100.64.0.1', '169.254.169.254', '192.168.1.1', '::1', 'fc00::1', '::ffff:127.0.0.1', '2002:5db8:d822::1'])('refuses DNS address %s at the connection lookup', async address => {
    network.lookup = jest.fn(async () => [{ address, family: address.includes(':') ? 6 : 4 }]);
    await expect(new Promise((resolve, reject) => publicLookup('shop.example', { all: true }, (err, addresses) => err ? reject(err) : resolve(addresses)))).rejects.toThrow('host is not public');
    expect(network.lookup).toHaveBeenCalled();
  });
  it('refuses a mixed DNS answer even when its first address is public', async () => {
    network.lookup = async () => [{ address: '93.184.216.34', family: 4 }, { address: '127.0.0.1', family: 4 }];
    await expect(new Promise((resolve, reject) => publicLookup('shop.example', { all: true }, (err, addresses) => err ? reject(err) : resolve(addresses)))).rejects.toThrow('host is not public');
  });
  it('connects to exactly the checked resolution without resolving twice', async () => {
    const check = jest.spyOn(BlockList.prototype, 'check').mockReturnValue(false);
    network.lookup = jest.fn(async () => [{ address: '127.0.0.1', family: 4 }]);
    try {
      expect((await original(base.replace('127.0.0.1', 'localhost') + '/page', 1)).body).toBe('<html>ok</html>');
      expect(network.lookup).toHaveBeenCalledTimes(1);
      expect(check).toHaveBeenCalledWith('127.0.0.1');
    } finally { check.mockRestore(); }
  });
  it('refuses a page larger than six megabytes', async () => {
    await expect(original(`${base}/huge`, 5)).rejects.toThrow('page too large');
  });
});

it('does not cache a failed robots read, so the next attempt can succeed', async () => {
  let failed = false;
  shopClient.get = async url => {
    calls.push(url);
    if (url.endsWith('/robots.txt') && !failed) { failed = true; throw new Error('timeout'); }
    return response('');
  };
  expect((await readPages(['https://retry.example/a']))[0].status).toBe('unread');
  expect(mem.prepare("SELECT value FROM upstream_state WHERE key = 'web-robots:retry.example'").get()).toBeUndefined();
  expect((await readPages(['https://retry.example/a']))[0].status).toBe('answered');
  expect(calls.filter(u => u.endsWith('/robots.txt'))).toHaveLength(2);
});
it('does not cache an in-flight robots read as a failed answer', async () => {
  let release!: () => void;
  const gate = new Promise<void>(r => { release = r; });
  shopClient.get = async url => { if (url.endsWith('/robots.txt')) await gate; return response(''); };
  const pending = readPages(['https://pending.example/a']);
  await Promise.resolve(); await Promise.resolve();
  expect(mem.prepare("SELECT value FROM upstream_state WHERE key = 'web-robots:pending.example'").get()).toBeUndefined();
  release();
  expect((await pending)[0].status).toBe('answered');
});
it.each([401, 500, 503])('treats a robots HTTP %s answer as a refusal rather than an absent file', async status => {
  shopClient.get = async url => { calls.push(url); return response('', status); };
  expect((await readPages(['https://robots-error.example/a']))[0].status).toBe('unread');
  expect(calls).toEqual(['https://robots-error.example/robots.txt']);
});

it('treats a successful HTTP response containing the Akamai interstitial as unread', async () => {
  const wall = '<html><meta http-equiv="refresh" content="5; URL=?bm-verify=challenge"><iframe src="/interstitial/ic.html"></iframe><script>xhr.open("POST", "/_sec/verify?provider=interstitial", false)</script></html>';
  shopClient.get = async url => { calls.push(url); return url.endsWith('/robots.txt') ? response('', 404) : response(wall); };
  expect(await readPages(['https://house.example/perfume'])).toEqual([{ status: 'unread', address: 'https://house.example/perfume' }]);
  expect(calls).toEqual(['https://house.example/robots.txt', 'https://house.example/perfume']);
});
