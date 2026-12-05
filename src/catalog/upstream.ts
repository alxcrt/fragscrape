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
import { randomBytes } from 'crypto';
import https from 'https';
import logger from '../utils/logger';
import { AppError } from '../api/middleware/errorHandler';
import { DEFAULT_USER_AGENT, DEFAULT_HEADERS } from './headers';
import { rawDb } from './catalog';

export type Urgency = 'waiting' | 'background';
/**
 * A place in a source's line, held for a request to be made later (Upstream.hold): the line waits there
 * until a request uses it (made with it as its asker's `place`) or it is given up (Upstream.release).
 */
export interface Place {
  readonly at: number;
}
/**
 * Who a request is for: an urgency, or a reading whose urgency is read when its turn comes, as it can
 * rise while the request waits in the line (someone came to wait for that reading). A reading can carry
 * a place held for it: its next request is made there instead of at the end of the line.
 */
export type Asker = Urgency | { readonly urgency: Urgency; place?: Place };
const urgencyOf = (asker: Asker): Urgency => (typeof asker === 'string' ? asker : asker.urgency);

/** One turn in a source's line: a request to make, or a place held for one (no `work` yet). */
interface Turn extends Place {
  work?: () => Promise<void>;
  given?: boolean;
  timer?: ReturnType<typeof setTimeout>;
}
/**
 * The longest the line waits at a place held for a request that has not come. It is meant to come within
 * the same moment (the reading's next step, with no request between); this only keeps a mistake from
 * stopping a source.
 */
const HOLD_MAX_MS = 10_000;
export interface PageResponse { status: number; body: string; redirect: string }
/** What to send instead of a plain page request: other headers, a body (which makes it a POST), a shorter time limit. */
export interface PageRequest {
  headers?: Record<string, string>;
  body?: string;
  timeoutSeconds?: number;
  /** Send over a connection that stays open between requests (an API asked many times in a row) */
  keptOpen?: boolean;
  /** An HTTP proxy the request leaves through ("http://host:port"), for a page asked from another country */
  proxy?: string;
  /** The largest page this request takes, in bytes as read (unpacked); MAX_PAGE_BYTES when not given */
  maxBytes?: number;
}

/** The source cannot be asked right now (budget used up, or it refused us recently). */
export class SourceBusyError extends AppError {
  constructor(message = 'This perfume\'s data is not stored yet and cannot be fetched right now; try again later') {
    super(503, message);
    this.name = 'SourceBusyError';
    Object.setPrototypeOf(this, SourceBusyError.prototype);
  }
}

const MB = 1024 * 1024;
const MAX_PAGE_BYTES = 6 * MB;

/**
 * A request through a proxy failed before the source was reached: the proxy could not be
 * found or reached, reset the connection, or would not carry it. Nothing was asked of the
 * source, so it is neither a refusal nor the page's fault. Anything that goes wrong once
 * the connection to the source stands (the source too slow, an answer too large or
 * broken off) is that request's failure, as on a way without a proxy.
 */
export class WayError extends Error {
  constructor(message: string) {
    super(message);
    this.name = 'WayError';
    Object.setPrototypeOf(this, WayError.prototype);
  }
}

/**
 * One request with the system's curl. No shell is involved; redirects are not followed.
 * --disable: ignore any curlrc. --globoff: brackets in a URL are never expanded into
 * several requests.
 */
function curlGet(url: string, request: PageRequest = {}): Promise<PageResponse> {
  const seconds = request.timeoutSeconds ?? 25;
  // curl's own limit counts the bytes that arrive, packed; the page it writes out is unpacked
  // (a brand listing: 22 times larger), and only the buffer below holds that to the limit
  const limit = request.maxBytes ?? MAX_PAGE_BYTES;
  // What curl writes after the page starts with a word made for this request, so that no
  // piece of a page can be taken for it
  const mark = randomBytes(8).toString('hex');
  return new Promise((resolve, reject) => {
    execFile('curl', [
      '--disable', '--globoff', '--silent', '--show-error', '--compressed', '--proto', '=https', '--max-time', String(seconds),
      '--connect-timeout', String(Math.min(CONNECT_SECONDS, seconds)),
      // IPv6 first, with IPv4 only if it cannot connect within 2 s: an address the source
      // has flagged in one family must not answer by winning a connection race
      '--happy-eyeballs-timeout-ms', '2000',
      '--max-filesize', String(limit), '--user-agent', DEFAULT_USER_AGENT,
      ...Object.entries(request.headers ?? DEFAULT_HEADERS).flatMap(([k, v]) => ['--header', `${k}: ${v}`]),
      ...(request.body === undefined ? [] : ['--data-raw', request.body]),
      // The proxy only carries the connection (CONNECT): the page is still asked for by this curl, over TLS
      ...(request.proxy ? ['--proxy', request.proxy] : []),
      // After the page, on a line of its own: the mark, the status, the proxy's answer to
      // CONNECT (000 without a proxy, or when none came), a redirect's target
      '--write-out', `\n${mark} %{http_code} %{http_connect} %{redirect_url}`, url,
    ], { maxBuffer: limit + 4096, timeout: (seconds + 5) * 1000, encoding: 'utf8' }, (err, stdout, stderr) => {
      // curl's last line, when it got to write one: a request cut off from outside (the
      // answer too large for the buffer, the time limit of this process) ends in a piece of
      // the page instead, of which nothing is concluded. Only a line that starts with this
      // request's mark is curl's: a page may end in anything, also in "404 000".
      const cut = stdout.lastIndexOf('\n');
      const last = stdout.slice(cut + 1);
      const written = last.startsWith(`${mark} `) ? last.slice(mark.length + 1).match(/^(\d{3}) (\d{3})(?: (.*))?$/) : null;
      if (err) {
        // curl's own message ("curl: (28) Operation timed out...") says why; the exec error only repeats the
        // command. A page larger than the buffer is stopped from here, and curl says nothing about that
        const message = err.code === 'ERR_CHILD_PROCESS_STDIO_MAXBUFFER'
          ? `request failed: the page is larger than ${Math.round(limit / MB)} MB`
          : `request failed: ${(stderr.trim().split('\n').pop() || `exit ${err.code ?? 'unknown'}`).slice(0, 160)}`;
        // Through a proxy curl also says whether the connection to the source ever stood: the
        // proxy's answer to CONNECT. The same message ("Recv failure: Connection reset by
        // peer", "Connection timed out") comes before and after that point, so only this tells.
        return reject(request.proxy && written && written[2] !== '200' ? new WayError(message) : new Error(message));
      }
      if (!written) return reject(new Error('request failed: curl ended without a status'));
      resolve({ status: parseInt(written[1], 10), body: stdout.slice(0, cut), redirect: written[3] ?? '' });
    });
  });
}

const kept = new https.Agent({ keepAlive: true, maxSockets: 4 });

/**
 * One request over a connection kept open between requests: for an API that is asked
 * several times while someone types, where a new process and a new TLS handshake for
 * every question tripled the wait (about 450 ms against 140 ms from the server). Not for
 * the sources' pages: those tell clients apart by how they connect, and curl is the one
 * they accept. Redirects are not followed. A connection the other side has closed
 * meanwhile fails at once; the request is then sent once more on a new one.
 */
function keptOpenGet(url: string, request: PageRequest, again = true): Promise<PageResponse> {
  const seconds = request.timeoutSeconds ?? 25;
  return new Promise((resolve, reject) => {
    const at = new URL(url);
    if (at.protocol !== 'https:') return reject(new Error('request failed: not https'));
    const body = request.body;
    const req = https.request({
      host: at.hostname, port: at.port || 443, path: at.pathname + at.search, method: body === undefined ? 'GET' : 'POST', agent: kept,
      headers: { 'User-Agent': DEFAULT_USER_AGENT, ...(request.headers ?? DEFAULT_HEADERS), ...(body === undefined ? {} : { 'Content-Length': Buffer.byteLength(body) }) },
    }, (res) => {
      const chunks: Buffer[] = [];
      let size = 0;
      res.on('data', (chunk: Buffer) => {
        size += chunk.length;
        if (size > (request.maxBytes ?? MAX_PAGE_BYTES)) req.destroy(new Error('answer too large'));
        else chunks.push(chunk);
      });
      res.on('end', () => resolve({ status: res.statusCode ?? 0, body: Buffer.concat(chunks).toString('utf8'), redirect: String(res.headers.location ?? '') }));
      res.on('error', (err) => reject(new Error(`request failed: ${err.message}`)));
    });
    req.setTimeout(seconds * 1000, () => req.destroy(new Error(`timed out after ${seconds} s`)));
    req.on('error', (err: NodeJS.ErrnoException) => {
      const stale = req.reusedSocket && (err.code === 'ECONNRESET' || err.code === 'EPIPE');
      if (stale && again) keptOpenGet(url, request, false).then(resolve, reject);
      else reject(new Error(`request failed: ${err.message}`.slice(0, 180)));
    });
    req.end(body);
  });
}

/** Replaceable in tests; `noGap` skips the pause between requests. */
export const transport = {
  get: (url: string, request: PageRequest = {}): Promise<PageResponse> => (request.keptOpen ? keptOpenGet(url, request) : curlGet(url, request)),
  noGap: false,
};

/**
 * The bot-check page served in place of the content, should it arrive with status 200.
 * Only its title identifies it: normal pages of these sites carry the same protection
 * script, so the script says nothing.
 */
const isBotCheck = (body: string) => /<title>\s*Just a moment/i.test(body.slice(0, 2000));

const nowSeconds = () => Math.floor(Date.now() / 1000);
const MINUTE = 60 * 1000;

export interface UpstreamOptions {
  budget: Budget;
  gapMs: number;
  /** First pause after a refusal; doubles with each repeat up to `maxPauseMs` */
  pauseMs: number;
  maxPauseMs: number;
  /** Which answers mean "stop asking". Default: 429, 403, or the bot-check page */
  refused?: (res: PageResponse) => boolean;
  /** An HTTP proxy every request of this source leaves through (PageRequest.proxy) */
  proxy?: string;
}

/**
 * How long a way through a proxy rests after a request on it failed before the source
 * was reached (WayError): two minutes, doubling with each repeat up to half an hour. The
 * request is worth making again once the way is back.
 */
const WAY_REST_MS = 2 * MINUTE;
const WAY_REST_MAX_MS = 30 * MINUTE;
/** Reaching the other end (the source, or the proxy) may take this long; the whole request has its own limit */
const CONNECT_SECONDS = 10;

const refusedByDefault = (res: PageResponse) => res.status === 429 || res.status === 403 || (res.status === 200 && isBotCheck(res.body));

/** Allowed requests per rolling window: [window in seconds, total, share usable by background work] */
export type Budget = Array<[number, number, number]>;

/**
 * How often something outside may be asked: a budget of requests over rolling windows,
 * with a share kept free for requests someone is waiting on, and a rest after it refused
 * or could not be reached (longer after each repeat of the same cause). Both are stored,
 * so restarts and deploys do not reset them.
 */
export class Pace {
  constructor(protected readonly name: string, private readonly budget: Budget) {}

  private state(key: string): number {
    const row = rawDb().prepare('SELECT value FROM upstream_state WHERE key = ?').get(`${this.name}:${key}`) as { value: string } | undefined;
    return row ? parseInt(row.value, 10) : 0;
  }

  private setState(key: string, value: number): void {
    rawDb().prepare('INSERT OR REPLACE INTO upstream_state (key, value) VALUES (?, ?)').run(`${this.name}:${key}`, String(value));
  }

  /** It refused us recently, or the way to it failed: no requests until the rest ends. */
  paused(): boolean {
    return Date.now() < this.state('paused_until');
  }

  /** For how many more seconds no request is made (0 when it is not paused) */
  pausedFor(): number {
    return Math.max(0, Math.ceil((this.state('paused_until') - Date.now()) / 1000));
  }

  /** Whether a request may be made now without exceeding any window. */
  budgetLeft(urgency: Urgency): boolean {
    if (this.paused()) return false;
    const count = rawDb().prepare('SELECT COUNT(*) AS n FROM upstream_requests WHERE source = ? AND at > ?');
    const now = nowSeconds();
    return this.budget.every(([window, total, background]) =>
      (count.get(this.name, now - window) as { n: number }).n < (urgency === 'waiting' ? total : background));
  }

  /**
   * In how many seconds a request may be made again as far as the budget goes (0: now).
   * A window is free again once the request that fills it has left it.
   */
  freeIn(urgency: Urgency): number {
    const filling = rawDb().prepare('SELECT at FROM upstream_requests WHERE source = ? AND at > ? ORDER BY at DESC LIMIT 1 OFFSET ?');
    const now = nowSeconds();
    let wait = 0;
    for (const [window, total, background] of this.budget) {
      const allowed = urgency === 'waiting' ? total : background;
      const row = filling.get(this.name, now - window, Math.max(allowed - 1, 0)) as { at: number } | undefined;
      if (row) wait = Math.max(wait, row.at + window - now);
    }
    return wait;
  }

  /** Count one request, made now. */
  spend(): void {
    const db = rawDb();
    db.prepare('INSERT INTO upstream_requests (source, at) VALUES (?, ?)').run(this.name, nowSeconds());
    db.prepare('DELETE FROM upstream_requests WHERE at < ?').run(nowSeconds() - 2 * 24 * 60 * 60);
  }

  /**
   * No requests for a while: `first` milliseconds, twice as long with each repeat of the
   * same `cause` (counted until `over`), `longest` at most. Returns how long.
   */
  rest(cause: string, first: number, longest: number): number {
    const repeats = this.state(cause) + 1;
    const rest = Math.min(first * 2 ** (repeats - 1), longest);
    this.setState(cause, repeats);
    this.setState('paused_until', Date.now() + rest);
    return rest;
  }

  /** A cause of rests is over: the next rest for it starts short again. */
  over(cause: string): void {
    if (this.state(cause) > 0) this.setState(cause, 0);
  }
}

export class Upstream extends Pace {
  /** Requests are made one at a time, in the order their turns were taken: the order of `line` (`at` numbers them). */
  private line: Turn[] = [];
  private turns = 0;
  private busy = false;
  private lastRequest = 0;

  constructor(name: string, private readonly origin: string, private readonly options: UpstreamOptions) {
    super(name, options.budget);
  }

  /**
   * Fetch one page of this source. Throws SourceBusyError when the budget is used up or
   * the source refuses; other failures (timeouts, server errors) throw a plain Error.
   */
  get(url: string, asker: Asker, request?: PageRequest): Promise<PageResponse> {
    const run = async (): Promise<PageResponse> => {
      if (new URL(url).origin !== this.origin) throw new Error('request outside the source');
      if (!this.budgetLeft(urgencyOf(asker))) throw new SourceBusyError();
      const wait = transport.noGap ? 0 : this.lastRequest + this.options.gapMs - Date.now();
      if (wait > 0) await new Promise((r) => setTimeout(r, wait));
      this.spend();
      this.lastRequest = Date.now();
      let res: PageResponse;
      try {
        res = await transport.get(url, this.options.proxy ? { ...request, proxy: this.options.proxy } : request);
      } catch (err) {
        if (!(err instanceof WayError)) throw err;
        const rest = this.rest('way_failures', WAY_REST_MS, WAY_REST_MAX_MS);
        logger.warn(`The way to source "${this.name}" failed (${(err as Error).message}); no requests on it for ${Math.round(rest / MINUTE)} min`);
        throw new SourceBusyError();
      }
      if (this.options.proxy) this.over('way_failures');
      if ((this.options.refused ?? refusedByDefault)(res)) {
        const pause = this.rest('refusals', this.options.pauseMs, this.options.maxPauseMs);
        logger.warn(`Source "${this.name}" refused a request (${res.status}); no requests for ${Math.round(pause / MINUTE)} min`);
        throw new SourceBusyError();
      }
      if (res.status === 200) this.over('refusals');
      return res;
    };
    return new Promise<PageResponse>((resolve, reject) => {
      const work = () => run().then(resolve, reject);
      const held = typeof asker === 'string' ? undefined : (asker.place as Turn | undefined);
      if (typeof asker !== 'string') asker.place = undefined;
      if (held && !held.given && !held.work && this.line.includes(held)) {
        held.work = work;
        clearTimeout(held.timer);
      } else {
        this.line.push({ at: this.turns++, work });
      }
      void Promise.resolve().then(() => this.next());
    });
  }

  /**
   * A place in the line, now, for a request to be made later: one made with it (as its asker's `place`)
   * goes there, ahead of requests that came after it. Give it up with `release` once it will not be used.
   */
  hold(): Place {
    const turn: Turn = { at: this.turns++ };
    this.line.push(turn);
    return turn;
  }

  /** A held place will not be used: the line goes on past it. Nothing when it was used. */
  release(place: Place): void {
    const turn = place as Turn;
    if (turn.work || turn.given) return;
    turn.given = true;
    clearTimeout(turn.timer);
    void Promise.resolve().then(() => this.next());
  }

  /** Makes the next request of the line, unless one is under way or the line waits at a held place. */
  private next(): void {
    if (this.busy) return;
    while (this.line[0]?.given) this.line.shift();
    const head = this.line[0];
    if (!head) return;
    if (!head.work) {
      if (!head.timer) {
        head.timer = setTimeout(() => {
          logger.warn(`Source "${this.name}": a place held in its line was neither used nor given up within ${HOLD_MAX_MS / 1000} s; the line goes on`);
          this.release(head);
        }, HOLD_MAX_MS);
        head.timer.unref?.();
      }
      return;
    }
    this.line.shift();
    this.busy = true;
    void head.work().finally(() => {
      this.busy = false;
      this.next();
    });
  }

  /**
   * Fetch a page, following one redirect, and only to this source's own host and only if
   * `follow` accepts the target. Any other redirect reads as "not found" (status 404).
   * `url` in the result is the page actually read. `request` applies to both requests.
   */
  async page(url: string, asker: Asker, follow: (next: URL) => boolean = () => true, request?: PageRequest): Promise<PageResponse & { url: string }> {
    const res = await this.get(url, asker, request);
    if (res.status < 300 || res.status >= 400) return { ...res, url };
    let next: URL | null = null;
    try { next = new URL(res.redirect, url); } catch { /* unreadable target */ }
    if (!next || next.origin !== this.origin || !follow(next)) return { status: 404, body: '', redirect: '', url };
    const second = await this.get(next.href, asker, request);
    return second.status >= 300 && second.status < 400 ? { status: 404, body: '', redirect: '', url } : { ...second, url: next.href };
  }
}
