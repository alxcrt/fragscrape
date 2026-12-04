import Database from 'better-sqlite3';

const mem = new Database(':memory:');
jest.mock('../../src/database/database', () => ({ __esModule: true, default: { getDb: () => mem } }));

import * as catalog from '../../src/catalog/catalog';
import { Pace, Upstream, SourceBusyError, WayError, transport } from '../../src/catalog/upstream';

const ORIGIN = 'https://source.example';
const make = (name: string) => new Upstream(name, ORIGIN, { budget: [[60, 4, 2], [3600, 6, 3]], gapMs: 1000, pauseMs: 60000, maxPauseMs: 180000 });
const ok = { status: 200, body: 'page', redirect: '' };
const original = transport.get;

beforeAll(() => {
  catalog.initCatalog();
  transport.noGap = true;
});
afterAll(() => { transport.get = original; transport.noGap = false; });
beforeEach(() => {
  mem.prepare('DELETE FROM upstream_requests').run();
  mem.prepare('DELETE FROM upstream_state').run();
});

describe('Upstream budget', () => {
  it('keeps part of each window for requests someone is waiting on', async () => {
    transport.get = async () => ok;
    const source = make('a');
    await source.get(`${ORIGIN}/1`, 'background');
    await source.get(`${ORIGIN}/2`, 'background');
    expect(source.budgetLeft('background')).toBe(false);
    await expect(source.get(`${ORIGIN}/3`, 'background')).rejects.toThrow(SourceBusyError);
    expect(source.budgetLeft('waiting')).toBe(true);
    await source.get(`${ORIGIN}/3`, 'waiting');
    await source.get(`${ORIGIN}/4`, 'waiting');
    await expect(source.get(`${ORIGIN}/5`, 'waiting')).rejects.toThrow(SourceBusyError);
  });
  it('applies the longer window too, and counts each source separately', async () => {
    transport.get = async () => ok;
    const source = make('b');
    const old = Math.floor(Date.now() / 1000) - 600;
    for (let i = 0; i < 6; i++) mem.prepare('INSERT INTO upstream_requests (source, at) VALUES (?, ?)').run('b', old);
    expect(source.budgetLeft('waiting')).toBe(false);
    expect(make('c').budgetLeft('waiting')).toBe(true);
  });
  it('survives a restart: a new instance sees the stored requests and pause', async () => {
    transport.get = async () => ({ status: 403, body: '', redirect: '' });
    await expect(make('d').get(`${ORIGIN}/1`, 'waiting')).rejects.toThrow(SourceBusyError);
    expect(make('d').paused()).toBe(true);
  });
});

describe('a pace by itself (for what is asked otherwise than by a page request)', () => {
  const now = () => Math.floor(Date.now() / 1000);
  const made = (name: string, secondsAgo: number) => mem.prepare('INSERT INTO upstream_requests (source, at) VALUES (?, ?)').run(name, now() - secondsAgo);

  it('counts what is spent against each window, and says when the next request can be made', () => {
    const pace = new Pace('p', [[60, 3, 2], [3600, 5, 4]]);
    expect(pace.freeIn('background')).toBe(0);
    pace.spend();
    expect(pace.budgetLeft('background')).toBe(true);
    expect(pace.freeIn('background')).toBe(0);
    pace.spend();
    // Two in this minute: background work has to wait until the first of them is a minute old; a waiting caller need not
    expect(pace.budgetLeft('background')).toBe(false);
    expect(pace.freeIn('background')).toBeGreaterThan(58);
    expect(pace.freeIn('background')).toBeLessThanOrEqual(60);
    expect(pace.budgetLeft('waiting')).toBe(true);
    expect(pace.freeIn('waiting')).toBe(0);
  });

  it('waits for the request that fills a window to leave it: the longest such wait of all windows', () => {
    const pace = new Pace('q', [[60, 3, 2], [3600, 5, 4]]);
    // Four in the last hour, none in the last minute: the hour is full for background work
    for (const ago of [3000, 2400, 1800, 1200]) made('q', ago);
    expect(pace.budgetLeft('background')).toBe(false);
    // ...until the oldest of the four is an hour old: in 600 seconds
    expect(pace.freeIn('background')).toBeGreaterThan(597);
    expect(pace.freeIn('background')).toBeLessThanOrEqual(600);
    expect(pace.freeIn('waiting')).toBe(0);
    // A fifth: also the hour's total is reached, and a waiting caller waits as long
    made('q', 30);
    expect(pace.freeIn('waiting')).toBeGreaterThan(597);
    // Another pace's requests do not count
    expect(new Pace('r', [[60, 3, 2]]).freeIn('background')).toBe(0);
  });

  it('...whichever window that is: a short one that is full makes one wait longer than a long one that is nearly free again', () => {
    const pace = new Pace('t', [[60, 3, 2], [3600, 5, 4]]);
    // Two a few seconds ago fill the minute for background work (free in about 55 s); with two
    // from nearly an hour ago the hour is full as well, but that is free again in about 10 s
    for (const ago of [5, 5, 3590, 3590]) made('t', ago);
    expect(pace.freeIn('background')).toBeGreaterThan(50);
    expect(pace.freeIn('background')).toBeLessThanOrEqual(55);
  });

  it('rests for a cause, twice as long with each repeat up to the longest, and from the start again once the cause is over', () => {
    const pace = new Pace('s', [[60, 3, 2]]);
    expect(pace.rest('trouble', 60_000, 200_000)).toBe(60_000);
    expect(pace.paused()).toBe(true);
    expect(pace.budgetLeft('waiting')).toBe(false);
    expect(pace.pausedFor()).toBeGreaterThan(58);
    expect(pace.rest('trouble', 60_000, 200_000)).toBe(120_000);
    expect(pace.rest('trouble', 60_000, 200_000)).toBe(200_000);
    // Another cause has its own count
    expect(pace.rest('other', 60_000, 200_000)).toBe(60_000);
    pace.over('trouble');
    expect(pace.rest('trouble', 60_000, 200_000)).toBe(60_000);
    expect(pace.rest('other', 60_000, 200_000)).toBe(120_000);
  });
});

describe('Upstream circuit breaker', () => {
  it('pauses after a refusal, longer after each repeat, and resets on success', async () => {
    const source = make('e');
    const pausedFor = () => Number((mem.prepare("SELECT value FROM upstream_state WHERE key = 'e:paused_until'").get() as { value: string }).value) - Date.now();
    const endPause = () => mem.prepare("UPDATE upstream_state SET value = '0' WHERE key = 'e:paused_until'").run();
    let calls = 0;
    transport.get = async () => { calls++; return { status: 429, body: '', redirect: '' }; };
    await expect(source.get(`${ORIGIN}/1`, 'waiting')).rejects.toThrow(SourceBusyError);
    expect(pausedFor()).toBeGreaterThan(50000);
    expect(pausedFor()).toBeLessThanOrEqual(60000);
    // While paused nothing is sent
    await expect(source.get(`${ORIGIN}/1`, 'waiting')).rejects.toThrow(SourceBusyError);
    expect(calls).toBe(1);
    endPause();
    await expect(source.get(`${ORIGIN}/1`, 'waiting')).rejects.toThrow(SourceBusyError);
    expect(pausedFor()).toBeGreaterThan(110000);
    endPause();
    await expect(source.get(`${ORIGIN}/1`, 'waiting')).rejects.toThrow(SourceBusyError);
    expect(pausedFor()).toBeLessThanOrEqual(180000); // capped
    endPause();
    transport.get = async () => ok;
    await source.get(`${ORIGIN}/1`, 'waiting');
    transport.get = async () => ({ status: 403, body: '', redirect: '' });
    mem.prepare('DELETE FROM upstream_requests').run();
    await expect(source.get(`${ORIGIN}/1`, 'waiting')).rejects.toThrow(SourceBusyError);
    expect(pausedFor()).toBeLessThanOrEqual(60000); // back to the first pause
  });
});

describe('a bot-check page served with status 200', () => {
  it('counts as a refusal, not as an answer or a recovery', async () => {
    const source = make('i');
    transport.get = async () => ({ status: 200, body: '<html><head><title>Just a moment...</title></head><script src="/cdn-cgi/challenge-platform/h/b/orchestrate.js"></script></html>', redirect: '' });
    await expect(source.get(`${ORIGIN}/1`, 'waiting')).rejects.toThrow(SourceBusyError);
    expect(source.paused()).toBe(true);
  });
  it('is not confused with a normal page, which carries the same protection script', async () => {
    const source = make('j');
    transport.get = async () => ({ status: 200, body: '<html><head><title>Aventus by Creed</title></head><body>page<script src="/cdn-cgi/challenge-platform/scripts/jsd/main.js"></script></body></html>', redirect: '' });
    expect(await source.get(`${ORIGIN}/1`, 'waiting')).toMatchObject({ status: 200 });
    expect(source.paused()).toBe(false);
  });
});

describe('Upstream requests', () => {
  it('refuses URLs outside the source', async () => {
    let calls = 0;
    transport.get = async () => { calls++; return ok; };
    await expect(make('f').get('https://elsewhere.example/x', 'waiting')).rejects.toThrow(/outside/);
    expect(calls).toBe(0);
  });
  it('follows one redirect on the same host only', async () => {
    const source = make('g');
    const seen: string[] = [];
    transport.get = async (url) => {
      seen.push(url);
      if (url.endsWith('/old')) return { status: 301, body: '', redirect: '/new' };
      if (url.endsWith('/away')) return { status: 302, body: '', redirect: 'https://elsewhere.example/x' };
      if (url.endsWith('/loop')) return { status: 302, body: '', redirect: '/loop' };
      return ok;
    };
    expect(await source.page(`${ORIGIN}/old`, 'waiting')).toMatchObject({ status: 200, url: `${ORIGIN}/new` });
    expect(await source.page(`${ORIGIN}/away`, 'waiting')).toMatchObject({ status: 404 });
    expect(seen).not.toContain('https://elsewhere.example/x');
    mem.prepare('DELETE FROM upstream_requests').run();
    expect(await source.page(`${ORIGIN}/loop`, 'waiting')).toMatchObject({ status: 404 });
    expect(await source.page(`${ORIGIN}/old`, 'waiting', () => false)).toMatchObject({ status: 404 });
  });
  it('runs one request at a time', async () => {
    const source = make('h');
    let active = 0, peak = 0;
    transport.get = async () => {
      active++; peak = Math.max(peak, active);
      await new Promise((r) => setTimeout(r, 20));
      active--;
      return ok;
    };
    await Promise.all([1, 2, 3].map((i) => source.get(`${ORIGIN}/${i}`, 'waiting')));
    expect(peak).toBe(1);
  });
});

describe('a place held in the line', () => {
  /** The source answers each request when `open` is called, and notes the order it was asked in. */
  const gated = () => {
    const order: string[] = [];
    let open!: () => void;
    const gate = new Promise<void>((r) => { open = r; });
    transport.get = async (url: string) => { order.push(url.slice(ORIGIN.length)); await gate; return ok; };
    return { order, open: () => open() };
  };

  it('is where a request made with it goes, ahead of requests that came after the place was held', async () => {
    const source = make('i');
    const { order, open } = gated();
    const first = source.get(`${ORIGIN}/first`, 'waiting');
    const place = source.hold();
    const later = source.get(`${ORIGIN}/later`, 'waiting');
    const reading = { urgency: 'waiting' as const, place };
    const held = source.get(`${ORIGIN}/held`, reading);
    open();
    await Promise.all([first, later, held]);
    expect(order).toEqual(['/first', '/held', '/later']);
    // The place is used once: the reading's next request goes to the end of the line
    expect(reading.place).toBeUndefined();
  });

  it('keeps the line waiting until it is used, and lets it go on once it is given up', async () => {
    const source = make('j');
    const { order, open } = gated();
    open();
    const place = source.hold();
    const later = source.get(`${ORIGIN}/later`, 'waiting');
    await new Promise((r) => setTimeout(r, 20));
    expect(order).toEqual([]);
    source.release(place);
    await later;
    expect(order).toEqual(['/later']);
    // A place given up is not used afterwards: a request made with it goes to the end of the line
    await source.get(`${ORIGIN}/after`, { urgency: 'waiting', place });
    expect(order).toEqual(['/later', '/after']);
  });

  it('never stops the line for good: one neither used nor given up is passed after ten seconds', async () => {
    jest.useFakeTimers({ doNotFake: ['queueMicrotask', 'nextTick', 'setImmediate'] });
    try {
      const source = make('k');
      transport.get = async () => ok;
      source.hold();
      let done = false;
      const later = source.get(`${ORIGIN}/later`, 'waiting').then(() => { done = true; });
      await jest.advanceTimersByTimeAsync(9_000);
      expect(done).toBe(false);
      await jest.advanceTimersByTimeAsync(1_000);
      await later;
      expect(done).toBe(true);
    } finally {
      jest.useRealTimers();
    }
  });
});

describe('a source asked through a proxy', () => {
  it('sends every request through it, with whatever else the request carries', async () => {
    const source = new Upstream('viaproxy', ORIGIN, { budget: [[60, 9, 9]], gapMs: 0, pauseMs: 60000, maxPauseMs: 60000, proxy: 'http://10.0.0.9:8888' });
    const seen: unknown[] = [];
    transport.get = async (_url, request) => { seen.push(request); return ok; };
    await source.get(`${ORIGIN}/a`, 'waiting');
    await source.get(`${ORIGIN}/b`, 'waiting', { timeoutSeconds: 5 });
    expect(seen).toEqual([{ proxy: 'http://10.0.0.9:8888' }, { timeoutSeconds: 5, proxy: 'http://10.0.0.9:8888' }]);
  });

  it('rests when the way itself fails, briefly and longer with each repeat, and takes it up again by itself', async () => {
    const source = new Upstream('wayfails', ORIGIN, { budget: [[60, 99, 99]], gapMs: 0, pauseMs: 60 * 60000, maxPauseMs: 60 * 60000, proxy: 'http://10.0.0.9:8888' });
    let calls = 0;
    transport.get = async () => { calls++; throw new WayError('request failed: curl: (7) Failed to connect to 10.0.0.9 port 8888'); };
    const paused = () => Number((mem.prepare("SELECT value FROM upstream_state WHERE key = 'wayfails:paused_until'").get() as { value: string }).value) - Date.now();
    // Nothing was asked of the source: not a refusal, and not this page's fault. The caller hears "not now"
    await expect(source.get(`${ORIGIN}/a`, 'waiting')).rejects.toThrow(SourceBusyError);
    expect(source.paused()).toBe(true);
    expect(paused()).toBeGreaterThan(1.9 * 60000);
    expect(paused()).toBeLessThanOrEqual(2 * 60000);
    // While it rests nothing is sent
    await expect(source.get(`${ORIGIN}/a`, 'waiting')).rejects.toThrow(SourceBusyError);
    expect(calls).toBe(1);
    // The rest over and the way still down: twice as long, and never more than half an hour
    for (const minutes of [4, 8, 16, 30, 30]) {
      mem.prepare("UPDATE upstream_state SET value = '0' WHERE key = 'wayfails:paused_until'").run();
      await expect(source.get(`${ORIGIN}/a`, 'waiting')).rejects.toThrow(SourceBusyError);
      expect(Math.round(paused() / 60000)).toBe(minutes);
    }
    // Back: the request goes through, and the next failure starts at two minutes again
    mem.prepare("UPDATE upstream_state SET value = '0' WHERE key = 'wayfails:paused_until'").run();
    transport.get = async () => ok;
    expect(await source.get(`${ORIGIN}/a`, 'waiting')).toEqual(ok);
    transport.get = async () => { throw new WayError('request failed: curl: (56) CONNECT tunnel failed, response 403'); };
    await expect(source.get(`${ORIGIN}/a`, 'waiting')).rejects.toThrow(SourceBusyError);
    expect(Math.round(paused() / 60000)).toBe(2);
    expect(source.pausedFor()).toBeGreaterThan(110);
    expect(source.pausedFor()).toBeLessThanOrEqual(120);
  });

  it('only the way\'s own failures rest it: a request that fails once the source is reached fails as on any way', async () => {
    const source = new Upstream('wayother', ORIGIN, { budget: [[60, 99, 99]], gapMs: 0, pauseMs: 60 * 60000, maxPauseMs: 60 * 60000, proxy: 'http://10.0.0.9:8888' });
    // The same words curl has for a way that failed: what tells is where it failed (curl.test.ts), not the words
    for (const message of ['curl: (28) Connection timed out after 25001 milliseconds', 'curl: (35) Recv failure: Connection reset by peer', 'curl: (63) Exceeded the maximum allowed file size']) {
      transport.get = async () => { throw new Error(`request failed: ${message}`); };
      await expect(source.get(`${ORIGIN}/a`, 'waiting')).rejects.toThrow(message);
      expect(source.paused()).toBe(false);
      expect(source.pausedFor()).toBe(0);
    }
    transport.get = async () => { throw new WayError('request failed: curl: (56) Recv failure: Connection reset by peer'); };
    await expect(source.get(`${ORIGIN}/a`, 'waiting')).rejects.toThrow(SourceBusyError);
    expect(source.paused()).toBe(true);
  });

  it('a refusal by the source through the proxy is still a refusal, with the source\'s own long pause', async () => {
    const source = new Upstream('wayrefused', ORIGIN, { budget: [[60, 99, 99]], gapMs: 0, pauseMs: 60 * 60000, maxPauseMs: 60 * 60000, proxy: 'http://10.0.0.9:8888' });
    transport.get = async () => ({ status: 403, body: '', redirect: '' });
    await expect(source.get(`${ORIGIN}/a`, 'waiting')).rejects.toThrow(SourceBusyError);
    const paused = Number((mem.prepare("SELECT value FROM upstream_state WHERE key = 'wayrefused:paused_until'").get() as { value: string }).value) - Date.now();
    expect(Math.round(paused / 60000)).toBe(60);
  });

  it('a source asked directly keeps failing loudly: the failure is the request\'s, and nothing rests', async () => {
    const source = new Upstream('direct', ORIGIN, { budget: [[60, 99, 99]], gapMs: 0, pauseMs: 60000, maxPauseMs: 60000 });
    transport.get = async () => { throw new Error('request failed: curl: (28) Operation timed out'); };
    await expect(source.get(`${ORIGIN}/a`, 'waiting')).rejects.toThrow('Operation timed out');
    await expect(source.get(`${ORIGIN}/a`, 'waiting')).rejects.not.toThrow(SourceBusyError);
    expect(source.paused()).toBe(false);
  });

  it('leaves the requests of a source without one as they are', async () => {
    const source = new Upstream('noproxy', ORIGIN, { budget: [[60, 9, 9]], gapMs: 0, pauseMs: 60000, maxPauseMs: 60000 });
    const seen: unknown[] = [];
    transport.get = async (_url, request) => { seen.push(request); return ok; };
    await source.get(`${ORIGIN}/a`, 'waiting');
    expect(seen).toEqual([undefined]);
  });
});

describe('requests that are not plain page fetches', () => {
  it('passes headers and a body on, and applies the source\'s own refusal rule', async () => {
    const source = new Upstream('k', ORIGIN, { budget: [[60, 9, 9]], gapMs: 0, pauseMs: 60000, maxPauseMs: 60000, refused: (res) => res.status === 429 });
    const seen: unknown[] = [];
    transport.get = async (_url, request) => { seen.push(request); return { status: 403, body: 'key refused', redirect: '' }; };
    const request = { headers: { 'X-Key': 'k' }, body: '{"q":1}' };
    // 403 is this source's own business: it is handed back, and nothing is paused
    expect(await source.get(`${ORIGIN}/q`, 'waiting', request)).toMatchObject({ status: 403 });
    expect(seen).toEqual([request]);
    expect(source.paused()).toBe(false);
    transport.get = async () => ({ status: 429, body: '', redirect: '' });
    await expect(source.get(`${ORIGIN}/q`, 'waiting', request)).rejects.toThrow(SourceBusyError);
    expect(source.paused()).toBe(true);
  });
});

