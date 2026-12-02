import dns from 'dns/promises';
import { BlockList, isIP, type LookupFunction } from 'net';
import { Agent, fetch } from 'undici';
import robotsParser from 'robots-parser';
import { rawDb, databaseBusy } from './catalog';
import { Pace, PageResponse, transport } from './upstream';
import { address } from './webDiscovery';

/**
 * What reading a page gave: the page; that the shop says it is gone (404, 410), which is
 * the shop's own answer; or nothing that can be read (a wall, a refusal, robots, a
 * time-out, another error).
 */
export type PageReading = { status: 'answered'; address: string; html: string } | { status: 'gone'; address: string } | { status: 'unread'; address: string };
export const network = { lookup: (host: string): Promise<Array<{ address: string; family: number }>> => dns.lookup(host, { all: true }) };
/**
 * The name this reader gives shops, and the one their robots.txt is read for. It says what
 * it is and no more: no contact address, which would name the service's owner to every shop.
 */
export const PAGE_AGENT = 'PriceCheck/1.0';
const ROBOTS_TOKEN = 'PriceCheck';
const MAX_PAGE_BYTES = 6 * 1024 * 1024;
async function fetchPage(url: string, seconds: number): Promise<PageResponse> {
  const res = await fetch(url, {
    dispatcher: shopAgent,
    redirect: 'manual',
    signal: AbortSignal.timeout(seconds * 1000),
    headers: { 'User-Agent': PAGE_AGENT, Accept: 'text/html,application/xhtml+xml', 'Accept-Language': 'en-US,en;q=0.9,de;q=0.8' },
  });
  const chunks: Uint8Array[] = [];
  let size = 0;
  const reader = res.body?.getReader();
  for (let part = await reader?.read(); reader && part && !part.done; part = await reader.read()) {
    size += part.value.byteLength;
    if (size > MAX_PAGE_BYTES) { await reader.cancel(); throw new Error('page too large'); }
    chunks.push(part.value);
  }
  const bytes = Buffer.concat(chunks);
  const charset = res.headers.get('content-type')?.match(/charset\s*=\s*["']?([^\s;"']+)/i)?.[1]
    ?? bytes.subarray(0, 4096).toString('latin1').match(/<meta\b[^>]*charset\s*=\s*["']?([^\s;"'/>]+)/i)?.[1]
    ?? 'utf-8';
  return { status: res.status, body: new TextDecoder(charset).decode(bytes), redirect: res.headers.get('location') ?? '' };
}
/** Replaceable in tests: how a shop's page is asked for */
export const shopClient = { get: fetchPage };
const DAY_MS = 86400000;
const GAP_MS = 2000;
const privateV4 = new BlockList();
for (const [ip, bits] of [['0.0.0.0', 8], ['10.0.0.0', 8], ['100.64.0.0', 10], ['127.0.0.0', 8], ['169.254.0.0', 16], ['172.16.0.0', 12], ['192.0.0.0', 24], ['192.0.2.0', 24], ['192.168.0.0', 16], ['198.18.0.0', 15], ['198.51.100.0', 24], ['203.0.113.0', 24], ['224.0.0.0', 4], ['240.0.0.0', 4]] as const) privateV4.addSubnet(ip, bits);
const globalV6 = new BlockList();
globalV6.addSubnet('2000::', 3, 'ipv6');
const privateV6 = new BlockList();
privateV6.addSubnet('2001::', 23, 'ipv6');
privateV6.addSubnet('2001:db8::', 32, 'ipv6');
privateV6.addSubnet('2002::', 16, 'ipv6');
const publicIP = (ip: string): boolean => isIP(ip) === 4 ? !privateV4.check(ip) : isIP(ip) === 6 && globalV6.check(ip, 'ipv6') && !privateV6.check(ip, 'ipv6');
export const publicLookup: LookupFunction = (host, options, callback) => {
  network.lookup(host).then(addresses => {
    if (!addresses.length || !addresses.every(a => publicIP(a.address))) {
      callback(new Error('host is not public'), '', 4);
    } else if (options.all) callback(null, addresses);
    else {
      const chosen = addresses.find(a => !options.family || a.family === options.family);
      if (chosen) callback(null, chosen.address, chosen.family);
      else callback(new Error('no address for family'), '', 4);
    }
  }, err => callback(err, '', 4));
};
const shopAgent = new Agent({ connect: { lookup: publicLookup } });
interface HostTurn { tail: Promise<unknown>; ended: number; gap: number }
const hosts = new Map<string, HostTurn>();
async function request(url: string, deadline: number): Promise<PageResponse> {
  const host = new URL(url).hostname;
  const turn = hosts.get(host) ?? { tail: Promise.resolve(), ended: 0, gap: GAP_MS };
  hosts.set(host, turn);
  const run = turn.tail.then(async () => {
    const pace = new Pace(`web-page:${host}`, []);
    if (pace.paused()) throw new Error('host resting');
    const wait = transport.noGap ? 0 : turn.ended + turn.gap - Date.now();
    if (wait > 0) {
      if (Date.now() + wait >= deadline) throw new Error('page time limit');
      await new Promise(r => setTimeout(r, wait));
    }
    try {
      const seconds = Math.min(15, Math.floor((deadline - Date.now()) / 1000));
      if (seconds <= 0) throw new Error('page time limit');
      const res = await shopClient.get(url, seconds);
      const interstitial = res.status === 200 && /<iframe\b[^>]*src=["'][^"']*\/interstitial\/ic\.html["']/i.test(res.body) && res.body.includes('/_sec/verify?provider=interstitial');
      if (res.status === 403 || res.status === 429 || interstitial) {
        pace.rest('refusal', DAY_MS, DAY_MS);
        throw new Error('host refused');
      }
      return res;
    } finally {
      turn.ended = Date.now();
    }
  });
  turn.tail = run.catch(() => undefined);
  return run;
}
interface Robots { at: number; text: string | null }
const robotLoads = new Map<string, Promise<Robots>>();
async function robots(url: string, deadline: number): Promise<boolean> {
  const origin = new URL(url).origin;
  const key = `web-robots:${new URL(url).hostname}`;
  const row = rawDb().prepare('SELECT value FROM upstream_state WHERE key = ?').get(key) as { value: string } | undefined;
  let held: Robots | null = row ? JSON.parse(row.value) as Robots : null;
  const loading = robotLoads.get(key);
  if (loading) held = await loading;
  else if (!held || Date.now() - held.at >= DAY_MS) {
    const load = async (): Promise<Robots> => {
      let text: string | null = null;
      let at = `${origin}/robots.txt`;
      for (let hop = 0; hop <= 3; hop++) {
        const res = await request(at, deadline);
        if (res.status >= 300 && res.status < 400) {
          const next = address(new URL(res.redirect, at).href);
          if (!next || hop === 3) break;
          at = next; continue;
        }
        text = res.status === 200 ? res.body : res.status === 404 || res.status === 410 ? '' : null;
        break;
      }
      const saved = { at: Date.now(), text };
      rawDb().prepare('INSERT OR REPLACE INTO upstream_state (key, value) VALUES (?, ?)').run(key, JSON.stringify(saved));
      return saved;
    };
    const pending = load();
    robotLoads.set(key, pending);
    try { held = await pending; } finally { robotLoads.delete(key); }
  }
  if (held.text === null) return false;
  const rules = robotsParser(`${origin}/robots.txt`, held.text);
  const delay = rules.getCrawlDelay(ROBOTS_TOKEN);
  const turn = hosts.get(new URL(url).hostname);
  if (turn) turn.gap = Math.max(GAP_MS, (delay ?? 0) * 1000);
  return rules.isAllowed(url, ROBOTS_TOKEN) === true;
}
async function readPage(start: string): Promise<PageReading> {
  const deadline = Date.now() + 15000;
  let at = address(start);
  try {
    for (let hop = 0; at && hop <= 3; hop++) {
      if (!(await robots(at, deadline))) break;
      const res = await request(at, deadline);
      if (res.status >= 300 && res.status < 400) { at = address(new URL(res.redirect, at).href); continue; }
      if (res.status === 200) return { status: 'answered', address: at, html: res.body };
      return res.status === 404 || res.status === 410 ? { status: 'gone', address: at } : { status: 'unread', address: at };
    }
  } catch (err) {
    if (databaseBusy(err)) throw err;
  }
  return { status: 'unread', address: start };
}

export async function readPages(addresses: readonly string[]): Promise<PageReading[]> {
  const results: PageReading[] = [];
  let next = 0;
  await Promise.all(Array.from({ length: Math.min(3, addresses.length) }, async () => {
    while (next < addresses.length) {
      const i = next++;
      results[i] = await readPage(addresses[i]);
    }
  }));
  return results;
}
