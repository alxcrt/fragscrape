import Database from 'better-sqlite3';

const mem = new Database(':memory:');
jest.mock('../../src/database/database', () => ({ __esModule: true, default: { getDb: () => mem } }));

import * as catalog from '../../src/catalog/catalog';
import { Upstream, SourceBusyError, transport } from '../../src/catalog/upstream';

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

