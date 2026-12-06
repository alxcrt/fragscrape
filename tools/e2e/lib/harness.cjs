/**
 * What a run is made of: a fresh copy of the seeded database with its times moved to now,
 * a service started from a command line with nothing but the harness's environment, and
 * the jail that makes "no request leaves this machine" a fact rather than a promise.
 */
const { spawn, spawnSync } = require('child_process');
const fs = require('fs');
const http = require('http');
const net = require('net');
const dgram = require('dgram');
const path = require('path');
const { API_KEY, REPO, E2E, ORACLE_DEFAULT, readJson, sleep } = require('./common.cjs');

// ---------- the jail ----------

/**
 * Run the calling script again inside a network of its own that has the loopback interface
 * and nothing else (a user and network namespace: no privileges needed). Whatever a service
 * does there, no packet can leave the machine: there is no interface to leave through.
 *
 * Returns true in the jailed copy (the caller goes on), and never returns in the outer one
 * (it exits with the copy's status). With `--no-jail` (or where the kernel refuses), the
 * run goes on unjailed and says so: the gate still refuses and reports every other host.
 */
function enterJail(args) {
  if (process.env.E2E_JAILED === '1') return true;
  if (args['no-jail']) { console.error('e2e: --no-jail: running in the machine\'s own network; only the gate guards the way out'); return false; }
  const setup = [
    'ip link set lo up',
    // Every address is this machine, so an attempt to reach any host at all ends at the traps (startTraps)
    'ip route add local default dev lo 2>/dev/null; ip -6 route add local default dev lo 2>/dev/null',
    // The name service of the machine is reached through a socket file, which a network of its own does not cut off
    'for d in /run/systemd/resolve /run/nscd /run/dbus /var/run/nscd; do [ -d "$d" ] && mount -t tmpfs none "$d" 2>/dev/null; done',
    'exec "$@"',
  ].join('; ');
  const probe = spawnSync('unshare', ['--user', '--map-root-user', '--net', '--mount', 'sh', '-c', 'ip link set lo up'], { stdio: 'ignore' });
  if (probe.status !== 0) { console.error('e2e: this kernel gives no network of its own (unshare failed); running unjailed, guarded by the gate only'); return false; }
  const run = spawnSync('unshare', ['--user', '--map-root-user', '--net', '--mount', 'sh', '-c', setup, 'sh', process.execPath, ...process.argv.slice(1)],
    { stdio: 'inherit', env: { ...process.env, E2E_JAILED: '1' } });
  process.exit(run.status ?? 1);
}

/**
 * Inside the jail: listeners where an escaping request would land (DNS, http, https on every
 * address). Anything that arrives is an attempt to reach the outside that went around the
 * gate; `attempts` lists them. Outside the jail there is nothing to listen on: [].
 */
async function startTraps() {
  const attempts = [];
  const closers = [];
  if (process.env.E2E_JAILED !== '1') return { attempts, jailed: false, close() {} };
  const dns = dgram.createSocket('udp4');
  dns.on('message', (message, from) => {
    // The name asked for: labels after the 12-byte header
    const labels = [];
    for (let i = 12; i < message.length && message[i] > 0;) { labels.push(message.subarray(i + 1, i + 1 + message[i]).toString('latin1')); i += message[i] + 1; }
    attempts.push({ kind: 'dns', name: labels.join('.') });
    // "No such name": the asker gives up at once instead of waiting for a time-out
    const reply = Buffer.from(message.subarray(0, Math.min(message.length, 512)));
    if (reply.length >= 4) { reply[2] = 0x81; reply[3] = 0x83; }
    dns.send(reply, from.port, from.address);
  });
  await new Promise((resolve) => { dns.once('error', resolve); dns.bind(53, '0.0.0.0', resolve); });
  closers.push(() => dns.close());
  for (const port of [53, 80, 443]) {
    const server = net.createServer((socket) => {
      attempts.push({ kind: 'connection', to: `${socket.localAddress}:${socket.localPort}` });
      socket.destroy();
    });
    await new Promise((resolve) => { server.once('error', resolve); server.listen(port, '::', resolve); });
    closers.push(() => server.close());
  }
  return { attempts, jailed: true, close() { for (const close of closers) { try { close(); } catch { /* closed */ } } } };
}

// ---------- the database of a run ----------

const TEXT_TIMES = [
  ['list_cache', 'fetched_at'], ['live_queries', 'fetched_at'], ['name_search', 'fetched_at'], ['second_brand', 'fetched_at'],
  ['second_link', 'checked_at'], ['second_link', 'photo_tried_at'], ['second_link', 'photo_none_at'], ['second_detail', 'fetched_at'],
  ['first_missing', 'checked_at'], ['image_jobs', 'added_at'],
];
const NUMBER_TIMES = [
  ['source_counts', 'fetched_at'], ['source_counts', 'tried_at'], ['market_offers', 'seen_at'], ['market_offers', 'fetched_at'], ['market_offers', 'tried_at'],
  ['web_offers', 'seen_at'], ['web_offers', 'fetched_at'], ['web_offers', 'tried_at'], ['price_offers', 'fetched_at'], ['price_offers', 'tried_at'],
  ['exchange_rates', 'fetched_at'], ['exchange_rates', 'tried_at'], ['upstream_requests', 'at'],
];

/**
 * A fresh copy of the seeded database for one start of a service, as if the seed had been
 * made at `anchor` (a time in ms): every time that says how old something is moves by the
 * same amount, so "read two hours ago" is still two hours ago whenever the run is made.
 * Times that are plain facts stay: the day a price was read on, the day of the exchange
 * rates, when a cut-out was rendered (it is part of image addresses).
 * `changes` are SQL statements for a scenario's own state; {anchor} is the anchor in
 * seconds, {anchorMs} in ms.
 */
function prepareDatabase({ seedDb, target, anchor, Database, changes = [] }) {
  const facts = readJson(`${seedDb}.json`);
  const shift = Math.floor(anchor / 1000) - Math.floor(facts.now / 1000);
  if (shift < 0) throw new Error('the seed describes a moment later than now: seed with an earlier --now');
  fs.mkdirSync(path.dirname(target), { recursive: true });
  for (const suffix of ['', '-journal', '-wal', '-shm']) fs.rmSync(target + suffix, { force: true });
  fs.copyFileSync(seedDb, target, fs.constants.COPYFILE_FICLONE);
  const db = new Database(target);
  db.transaction(() => {
    db.prepare("UPDATE perfumes SET scraped_at = strftime('%Y-%m-%dT%H:%M:%fZ', scraped_at, ?)").run(`+${shift} seconds`);
    for (const [table, column] of TEXT_TIMES) db.prepare(`UPDATE ${table} SET ${column} = datetime(${column}, ?) WHERE ${column} IS NOT NULL`).run(`+${shift} seconds`);
    for (const [table, column] of NUMBER_TIMES) db.prepare(`UPDATE ${table} SET ${column} = ${column} + ? WHERE ${column} IS NOT NULL AND ${column} > 0`).run(shift);
    db.prepare("UPDATE upstream_state SET value = CAST(CAST(value AS INTEGER) + ? AS TEXT) WHERE key LIKE '%:paused_until'").run(shift * 1000);
    for (const sql of changes) db.exec(sql.replace(/\{anchorMs\}/g, String(anchor)).replace(/\{anchor\}/g, String(Math.floor(anchor / 1000))));
  })();
  db.close();
  return { shift, facts };
}

// ---------- a service ----------

const freePort = () => new Promise((resolve, reject) => {
  const server = net.createServer();
  server.once('error', reject);
  server.listen(0, '127.0.0.1', () => { const { port } = server.address(); server.close(() => resolve(port)); });
});

/** One request to the service: { status, headers, body (Buffer) }; rejects when it cannot be reached. */
function request(base, { method = 'GET', path: target = '/', headers = {}, body, timeoutMs = 120000 } = {}) {
  return new Promise((resolve, reject) => {
    const url = new URL(target, base);
    const payload = body === undefined ? undefined : Buffer.isBuffer(body) ? body : Buffer.from(typeof body === 'string' ? body : JSON.stringify(body));
    const req = http.request({
      host: url.hostname, port: url.port, method, path: url.pathname + url.search, agent: false,
      headers: { ...(payload && typeof body !== 'string' && !Buffer.isBuffer(body) ? { 'content-type': 'application/json' } : {}), ...(payload ? { 'content-length': payload.length } : {}), ...headers },
    }, (res) => {
      const chunks = [];
      res.on('data', (chunk) => chunks.push(chunk));
      res.on('end', () => resolve({ status: res.statusCode, headers: res.headers, body: Buffer.concat(chunks) }));
      res.on('error', reject);
    });
    req.setTimeout(timeoutMs, () => req.destroy(new Error(`no answer within ${timeoutMs} ms`)));
    req.on('error', reject);
    req.end(payload);
  });
}

/**
 * Which service to start: the one thing that differs between two runs. A spec is
 * { name, command: [program, ...arguments], env?: {...} }, from a file (--service FILE,
 * or a name under tools/e2e/services/) or built from --service-cmd "program args...".
 * In `command` and `env`, {node} is this Node, {oracle} the oracle checkout, {repo} this
 * checkout.
 */
function loadSpec(args) {
  const oracle = path.resolve(String(args.oracle || process.env.ORACLE || ORACLE_DEFAULT));
  let spec;
  if (args['service-cmd']) spec = { name: String(args['service-name'] ?? 'custom'), command: String(args['service-cmd']).split(/\s+/).filter(Boolean) };
  else {
    const named = String(args.service ?? 'typescript');
    const file = fs.existsSync(named) ? named : path.join(E2E, 'services', `${named}.json`);
    spec = readJson(file);
  }
  const fill = (text) => String(text).replace(/\{node\}/g, process.execPath).replace(/\{oracle\}/g, oracle).replace(/\{repo\}/g, REPO);
  return { name: spec.name, command: spec.command.map(fill), env: Object.fromEntries(Object.entries(spec.env ?? {}).map(([k, v]) => [k, fill(v)])) };
}

/**
 * The environment a service is started with: this and nothing else (nothing is inherited
 * but PATH, which finds curl). The same for every service; `spec.env` is for what only one
 * of them reads, and `extra` for what a scenario changes (the rate limit).
 */
function serviceEnv({ runDir, port, databasePath, stubEnv, spec, extra = {} }) {
  return {
    PATH: process.env.PATH, HOME: runDir, TMPDIR: path.join(runDir, 'tmp'), TZ: 'UTC', LANG: 'C.UTF-8',
    NODE_ENV: 'production', PORT: String(port), DATABASE_PATH: databasePath,
    API_KEYS: API_KEY, RATE_LIMIT_WINDOW_MS: '60000', RATE_LIMIT_MAX_REQUESTS: '1000000',
    LOG_LEVEL: 'info', LOG_DIR: path.join(runDir, 'logs'),
    // No model file there: both services then serve photos as they are and leave cut-outs pending
    BG_MODEL_DIR: path.join(runDir, 'no-model'),
    // Enrichment from the second source and its name search are background work on a timer: off
    SECOND_SOURCE: 'false',
    ...stubEnv, ...spec.env, ...extra,
  };
}

/**
 * Start the service in `runDir` (its working directory: logs and any .env are looked for
 * there, and there is none) and wait for /health to answer 200.
 */
async function startService({ spec, runDir, databasePath, stubEnv, extraEnv, port, readyTimeoutMs = 60000 }) {
  fs.mkdirSync(path.join(runDir, 'tmp'), { recursive: true });
  port = port ?? await freePort();
  const env = serviceEnv({ runDir, port, databasePath, stubEnv, spec, extra: extraEnv });
  const out = fs.openSync(path.join(runDir, 'service.out'), 'a');
  const startedAt = Date.now();
  const startedHr = process.hrtime.bigint();
  const child = spawn(spec.command[0], spec.command.slice(1), { cwd: runDir, env, stdio: ['ignore', out, out] });
  fs.closeSync(out);
  let exited = null;
  const gone = new Promise((resolve) => child.once('exit', (code, signal) => { exited = { code, signal }; resolve(exited); }));
  child.once('error', (err) => { exited = { code: null, signal: null, error: err.message }; });
  const base = `http://127.0.0.1:${port}`;
  let readyMs = null;
  while (Date.now() - startedAt < readyTimeoutMs) {
    if (exited) break;
    try {
      const res = await request(base, { path: '/health', timeoutMs: 2000 });
      if (res.status === 200) { readyMs = Number(process.hrtime.bigint() - startedHr) / 1e6; break; }
    } catch { /* not listening yet */ }
    await sleep(3);
  }
  const stop = async () => {
    if (!exited) {
      child.kill('SIGTERM');
      await Promise.race([gone, sleep(10000)]);
      if (!exited) { child.kill('SIGKILL'); await gone; }
    }
    return exited;
  };
  if (readyMs === null) {
    await stop();
    const tail = fs.existsSync(path.join(runDir, 'service.out')) ? fs.readFileSync(path.join(runDir, 'service.out'), 'utf8').slice(-2000) : '';
    throw new Error(`the service (${spec.command.join(' ')}) did not answer /health with 200 within ${readyTimeoutMs} ms${exited ? ` (it ended: ${JSON.stringify(exited)})` : ''}\n${tail}`);
  }
  return { child, pid: child.pid, base, port, startedAt, readyMs, env, stop, exited: () => exited };
}

// ---------- a service seen from outside ----------

/** The processes a service consists of at this moment: itself and everything it started (pids, the service first). */
function family(root) {
  const pids = [root];
  for (let i = 0; i < pids.length; i++) {
    let tasks;
    try { tasks = fs.readdirSync(`/proc/${pids[i]}/task`); } catch { continue; }
    for (const task of tasks) {
      try {
        for (const child of fs.readFileSync(`/proc/${pids[i]}/task/${task}/children`, 'utf8').split(/\s+/).filter(Boolean)) pids.push(Number(child));
      } catch { /* ended meanwhile */ }
    }
  }
  return pids;
}

/**
 * Whether a service is doing something at this moment, as far as that shows from outside: one of
 * its threads, or of a process it started, is running, waiting for a processor or waiting for the
 * disk (anything but asleep); or it has a process it does not have at rest (`known`, a Set of pids:
 * curl reading a page for it is such a process). A service that waits for a timer or for an answer
 * from the network is asleep, and not busy in this sense.
 */
function busy(root, known) {
  for (const pid of family(root)) {
    if (known && !known.has(pid)) return true;
    let tasks;
    try { tasks = fs.readdirSync(`/proc/${pid}/task`); } catch { continue; }
    for (const task of tasks) {
      try {
        const stat = fs.readFileSync(`/proc/${pid}/task/${task}/stat`, 'utf8');
        const state = stat[stat.lastIndexOf(')') + 2];
        if (state !== 'S' && state !== 'I') return true;
      } catch { /* ended meanwhile */ }
    }
  }
  return false;
}

/** Resolves true once the service has not been busy for `calmMs` on end (looked at every `everyMs`); false if it still is after `maxMs`. */
async function calm(root, known, { calmMs = 60, everyMs = 15, maxMs = 15000 } = {}) {
  const from = Date.now();
  let since = null;
  while (Date.now() - from < maxMs) {
    if (busy(root, known)) since = null;
    else if (since === null) since = Date.now();
    else if (Date.now() - since >= calmMs) return true;
    await sleep(everyMs);
  }
  return false;
}

module.exports = { enterJail, startTraps, prepareDatabase, loadSpec, serviceEnv, startService, request, freePort, family, busy, calm };
