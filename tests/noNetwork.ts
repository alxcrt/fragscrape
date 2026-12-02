/**
 * No test reaches the network. A child process that is handed an address on another
 * machine is not started, and a connection to another machine is not opened. The test
 * that tried fails and is told the address, also when the code under test took the
 * refusal for a request that failed and carried on.
 */
import childProcess from 'child_process';
import net from 'net';
import { promisify } from 'util';

type Callable = (this: unknown, ...args: unknown[]) => unknown;

const REAL = Symbol.for('fragscrape.noNetwork.real');
const HERE = new Set(['127.0.0.1', '::1', 'localhost']);
const tried: string[] = [];

const refuse = (what: string): Error => {
  tried.push(what);
  return new Error(`no network in tests: ${what}`);
};

export function failIfNetworkWasTried(): void {
  if (tried.length === 0) return;
  throw new Error(`The test tried to reach the network (${tried.splice(0).join(', ')}). Give it a stand-in for that request.`);
}

/** Node's own function: core modules outlive a test file, so an earlier file's guard may be in its place. */
const asShipped = <F>(fn: F): F => (fn as F & { [REAL]?: F })[REAL] ?? fn;

const elsewhere = (url: string): boolean => {
  try {
    return !HERE.has(new URL(url).hostname.replace(/^\[|\]$/g, ''));
  } catch {
    return true;
  }
};

/** An argument, or a word of a shell command, that is a URL on another machine. */
const addressesElsewhere = ([command, args]: unknown[]): string[] =>
  [...String(command).split(/\s+/), ...(Array.isArray(args) ? args : [])]
    .map((word) => String(word).replace(/^['"]|['"]$/g, ''))
    .filter((word) => /^https?:\/\//i.test(word) && elsewhere(word));

const startsNothingElsewhere = (real: Callable): Callable =>
  Object.assign(function (this: unknown, ...args: unknown[]) {
    const addresses = addressesElsewhere(args);
    if (addresses.length > 0) throw refuse(`${String(args[0]).split(/\s+/)[0]} ${addresses.join(' ')}`);
    return real.apply(this, args);
  }, { [REAL]: real });

const starters = childProcess as unknown as Record<string, Callable & { [promisify.custom]?: Callable }>;
for (const name of ['spawn', 'spawnSync', 'exec', 'execSync', 'execFile', 'execFileSync']) {
  const real = asShipped(starters[name]);
  // promisify(execFile) calls this function of Node's, not execFile itself
  const promised = real[promisify.custom];
  starters[name] = Object.assign(startsNothingElsewhere(real), promised ? { [promisify.custom]: startsNothingElsewhere(promised) } : {});
}

/** Where a socket is asked to connect, in each form net.Socket.connect takes; null for a pipe. */
const destination = (args: unknown[]): { host: string; port: unknown } | null => {
  const [first, second] = Array.isArray(args[0]) ? args[0] : args;
  if (typeof first === 'object' && first !== null) {
    const { host = 'localhost', port, path } = first as { host?: string; port?: unknown; path?: string };
    return path ? null : { host, port };
  }
  if (typeof first === 'string' && Number.isNaN(Number(first))) return null;
  return { host: typeof second === 'string' ? second : 'localhost', port: first };
};

// fetch, http and https all open their connections here
const sockets = net.Socket.prototype as unknown as { connect: (this: net.Socket, ...args: unknown[]) => unknown };
const connect = asShipped(sockets.connect);
sockets.connect = Object.assign(function (this: net.Socket, ...args: unknown[]) {
  const to = destination(args);
  if (to && !HERE.has(to.host)) throw refuse(`a connection to ${to.host}:${to.port}`);
  return connect.apply(this, args);
}, { [REAL]: connect });

afterEach(failIfNetworkWasTried);
afterAll(failIfNetworkWasTried);
