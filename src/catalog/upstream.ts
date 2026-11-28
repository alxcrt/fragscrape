/**
 * Paced, budgeted page requests to a data source.
 *
 * Both sources sit behind a bot filter that reacts to two things:
 * - the client: Node's own HTTP client and older curl builds get a bot-check page, a
 *   current curl (the image's, from Debian 13) does not. So pages are fetched with curl.
 * - bursts: 61 lookups in one minute (one scanned shelf) got the server's address
 *   challenged on every request; about 60 pages in ten minutes got a 12-minute block.
 *
 * So each source has one queue: one request at a time, a minimum gap, and a budget over
 * rolling windows, with a share kept free for requests someone is waiting on. A refusal
 * opens a circuit breaker: no requests for a while (longer after each repeat), so we
 * neither dig deeper nor make callers wait on a source that will not answer. Budget and
 * breaker are stored, so restarts and deploys do not reset them.
 */
import { execFile } from 'child_process';
import logger from '../utils/logger';
import { AppError } from '../api/middleware/errorHandler';
import { DEFAULT_USER_AGENT, DEFAULT_HEADERS } from '../proxy/headers';
import { rawDb } from './catalog';

export type Urgency = 'waiting' | 'background';
export interface PageResponse { status: number; body: string; redirect: string }
/** What to send instead of a plain page request: other headers, a body (which makes it a POST), a shorter time limit. */
export interface PageRequest { headers?: Record<string, string>; body?: string; timeoutSeconds?: number }

/** The source cannot be asked right now (budget used up, or it refused us recently). */
export class SourceBusyError extends AppError {
  constructor(message = 'This perfume\'s data is not stored yet and cannot be fetched right now; try again later') {
    super(503, message);
    this.name = 'SourceBusyError';
    Object.setPrototypeOf(this, SourceBusyError.prototype);
  }
}

const MAX_PAGE_BYTES = 6 * 1024 * 1024;

/**
 * One request with the system's curl. No shell is involved; redirects are not followed.
 * --disable: ignore any curlrc. --globoff: brackets in a URL are never expanded into
 * several requests.
 */
function curlGet(url: string, request: PageRequest = {}): Promise<PageResponse> {
  const seconds = request.timeoutSeconds ?? 25;
  return new Promise((resolve, reject) => {
    execFile('curl', [
      '--disable', '--globoff', '--silent', '--show-error', '--compressed', '--proto', '=https', '--max-time', String(seconds),
      // IPv6 first, with IPv4 only if it cannot connect within 2 s: an address the source
      // has flagged in one family must not answer by winning a connection race
      '--happy-eyeballs-timeout-ms', '2000',
      '--max-filesize', String(MAX_PAGE_BYTES), '--user-agent', DEFAULT_USER_AGENT,
      ...Object.entries(request.headers ?? DEFAULT_HEADERS).flatMap(([k, v]) => ['--header', `${k}: ${v}`]),
      ...(request.body === undefined ? [] : ['--data-raw', request.body]),
      '--write-out', '\n%{http_code} %{redirect_url}', url,
    ], { maxBuffer: MAX_PAGE_BYTES + 4096, timeout: (seconds + 5) * 1000, encoding: 'utf8' }, (err, stdout, stderr) => {
      // curl's own message ("curl: (28) Operation timed out...") says why; the exec error only repeats the command
      if (err) return reject(new Error(`request failed: ${(stderr.trim().split('\n').pop() || `exit ${err.code ?? 'unknown'}`).slice(0, 160)}`));
      const cut = stdout.lastIndexOf('\n');
      const [status, redirect = ''] = stdout.slice(cut + 1).split(' ');
      resolve({ status: parseInt(status, 10), body: stdout.slice(0, cut), redirect });
    });
  });
}

/** Replaceable in tests; `noGap` skips the pause between requests. */
export const transport = { get: curlGet, noGap: false };

/**
 * The bot-check page served in place of the content, should it arrive with status 200.
 * Only its title identifies it: normal pages of these sites carry the same protection
 * script, so the script says nothing.
 */
const isBotCheck = (body: string) => /<title>\s*Just a moment/i.test(body.slice(0, 2000));

const nowSeconds = () => Math.floor(Date.now() / 1000);
const MINUTE = 60 * 1000;

export interface UpstreamOptions {
  /** Allowed requests per rolling window: [window in seconds, total, share usable by background work] */
  budget: Array<[number, number, number]>;
  gapMs: number;
  /** First pause after a refusal; doubles with each repeat up to `maxPauseMs` */
  pauseMs: number;
  maxPauseMs: number;
  /** Which answers mean "stop asking". Default: 429, 403, or the bot-check page */
  refused?: (res: PageResponse) => boolean;
}

const refusedByDefault = (res: PageResponse) => res.status === 429 || res.status === 403 || (res.status === 200 && isBotCheck(res.body));

export class Upstream {
  private chain: Promise<unknown> = Promise.resolve();
  private lastRequest = 0;

  constructor(private readonly name: string, private readonly origin: string, private readonly options: UpstreamOptions) {}

  private state(key: string): number {
    const row = rawDb().prepare('SELECT value FROM upstream_state WHERE key = ?').get(`${this.name}:${key}`) as { value: string } | undefined;
    return row ? parseInt(row.value, 10) : 0;
  }

  private setState(key: string, value: number): void {
    rawDb().prepare('INSERT OR REPLACE INTO upstream_state (key, value) VALUES (?, ?)').run(`${this.name}:${key}`, String(value));
  }

  /** The source refused us recently: no requests until the pause ends. */
  paused(): boolean {
    return Date.now() < this.state('paused_until');
  }

  /** Whether a request may be made now without exceeding any window. */
  budgetLeft(urgency: Urgency): boolean {
    if (this.paused()) return false;
    const count = rawDb().prepare('SELECT COUNT(*) AS n FROM upstream_requests WHERE source = ? AND at > ?');
    const now = nowSeconds();
    return this.options.budget.every(([window, total, background]) =>
      (count.get(this.name, now - window) as { n: number }).n < (urgency === 'waiting' ? total : background));
  }

  /**
   * Fetch one page of this source. Throws SourceBusyError when the budget is used up or
   * the source refuses; other failures (timeouts, server errors) throw a plain Error.
   */
  get(url: string, urgency: Urgency, request?: PageRequest): Promise<PageResponse> {
    const run = async (): Promise<PageResponse> => {
      if (new URL(url).origin !== this.origin) throw new Error('request outside the source');
      if (!this.budgetLeft(urgency)) throw new SourceBusyError();
      const wait = transport.noGap ? 0 : this.lastRequest + this.options.gapMs - Date.now();
      if (wait > 0) await new Promise((r) => setTimeout(r, wait));
      const db = rawDb();
      db.prepare('INSERT INTO upstream_requests (source, at) VALUES (?, ?)').run(this.name, nowSeconds());
      db.prepare('DELETE FROM upstream_requests WHERE at < ?').run(nowSeconds() - 2 * 24 * 60 * 60);
      this.lastRequest = Date.now();
      const res = await transport.get(url, request);
      if ((this.options.refused ?? refusedByDefault)(res)) {
        const refusals = this.state('refusals') + 1;
        const pause = Math.min(this.options.pauseMs * 2 ** (refusals - 1), this.options.maxPauseMs);
        this.setState('refusals', refusals);
        this.setState('paused_until', Date.now() + pause);
        logger.warn(`Source "${this.name}" refused a request (${res.status}); no requests for ${Math.round(pause / MINUTE)} min`);
        throw new SourceBusyError();
      }
      if (res.status === 200 && this.state('refusals') > 0) this.setState('refusals', 0);
      return res;
    };
    const task = this.chain.then(run, run);
    this.chain = task.catch(() => undefined);
    return task;
  }

  /**
   * Fetch a page, following one redirect, and only to this source's own host and only if
   * `follow` accepts the target. Any other redirect reads as "not found" (status 404).
   * `url` in the result is the page actually read.
   */
  async page(url: string, urgency: Urgency, follow: (next: URL) => boolean = () => true): Promise<PageResponse & { url: string }> {
    const res = await this.get(url, urgency);
    if (res.status < 300 || res.status >= 400) return { ...res, url };
    let next: URL | null = null;
    try { next = new URL(res.redirect, url); } catch { /* unreadable target */ }
    if (!next || next.origin !== this.origin || !follow(next)) return { status: 404, body: '', redirect: '', url };
    const second = await this.get(next.href, urgency);
    return second.status >= 300 && second.status < 400 ? { status: 404, body: '', redirect: '', url } : { ...second, url: next.href };
  }
}
