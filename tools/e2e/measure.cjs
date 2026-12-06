#!/usr/bin/env node
/**
 * Measure a service: how long it takes to start, what memory and CPU time it uses, and how
 * fast it answers each group of endpoints under 1, 8 and 64 connections.
 *
 *   mise exec node@22 -- node tools/e2e/measure.cjs --db out/seed.db --out out/measure-old.json
 *       [--service typescript | rust | FILE.json] [--service-cmd "program args"]   which service (see lib/harness.cjs)
 *       [--duration 5]   seconds measured per run            [--warmup 1]      seconds before that, not measured
 *       [--connections 1,8,64]                               [--groups a,b]    only these groups (lib/loads.cjs)
 *       [--starts 5]     how many times the start is timed   [--idle 5]        seconds of rest before memory is read
 *       [--storage disk|ram]   where the run's database lies: beside the results (default), or in /dev/shm
 *       [--no-jail]
 *
 * Writes the results as JSON (--out) and as a Markdown table beside it (.md). compare.cjs
 * puts two of them side by side.
 *
 * The conditions, the same for every service:
 * - a fresh copy of the seeded database (read once before the start, so it is in the page cache), on the
 *   disk of the results or, with --storage ram, in memory. The difference is what a commit costs: the
 *   TypeScript service commits a row for every request that shows a perfume whose cut-out is not made yet,
 *   and on a disk that is most of such a request's time. How long a small commit takes on the storage
 *   used is measured and written down with the results;
 * - the environment of lib/harness.cjs (the made-up API key, the stand-in for the sources), with
 *   the rate limit of /api raised out of the way (RATE_LIMIT_MAX_REQUESTS);
 * - the sources resting (as after a refusal), so that no request needs one: every request of
 *   the load is answered from the database, and what is timed is the service, not the pace it
 *   keeps towards the sources. That nothing was asked of a source during a run is checked
 *   and written down per run;
 * - the load of examples/e2e_load.rs (a fixed list per group, lib/loads.cjs), from this machine.
 *
 * What is recorded:
 * - start: ms from starting the process to the first 200 on /health (asked every 3 ms), --starts times;
 * - memory: VmRSS and VmHWM of the service and of each child process (/proc/PID/status), and Pss
 *   (/proc/PID/smaps_rollup; pages shared between the processes counted once), at rest after
 *   the start, the highest sum seen during the load (read five times a second), right after
 *   the load, and at rest again;
 * - CPU time (user + system, of the service and its children, /proc/PID/stat): for the start and
 *   rest, and per run;
 * - per group and number of connections: requests per second, and the median, 95th and 99th
 *   of a hundred and the slowest answer, of the answers that arrived within the measured time;
 *   how many requests were still unanswered when it ended, and how long the service then took
 *   to come to rest (the next run starts only after that).
 */
const { execFileSync, spawn } = require('child_process');
const fs = require('fs');
const os = require('os');
const path = require('path');
const { parseArgs, oraclePath, readJson, writeJson, sleep, API_KEY, E2E, REPO } = require('./lib/common.cjs');
const { enterJail, startTraps, prepareDatabase, loadSpec, startService, request, busy } = require('./lib/harness.cjs');
const { buildWorld } = require('./lib/world.cjs');
const { startStub } = require('./lib/stub.cjs');
const { GROUPS, makeLoads } = require('./lib/loads.cjs');

const TICKS = (() => { try { return Number(execFileSync('getconf', ['CLK_TCK']).toString()) || 100; } catch { return 100; } })();

// ---------- /proc ----------

/** Every process of the machine: pid -> { ppid, name, ticks, reapedTicks, threads }. */
function processes() {
  const all = new Map();
  for (const entry of fs.readdirSync('/proc')) {
    if (!/^\d+$/.test(entry)) continue;
    try {
      const stat = fs.readFileSync(`/proc/${entry}/stat`, 'utf8');
      const close = stat.lastIndexOf(')');
      const f = stat.slice(close + 2).split(' ');   // f[0] is the state (field 3)
      all.set(Number(entry), { ppid: Number(f[1]), name: stat.slice(stat.indexOf('(') + 1, close), ticks: Number(f[11]) + Number(f[12]), reapedTicks: Number(f[13]) + Number(f[14]), threads: Number(f[17]) });
    } catch { /* gone meanwhile */ }
  }
  return all;
}

/** The service and everything it started, the service first. */
function treeOf(root, all = processes()) {
  const pids = [root];
  for (let i = 0; i < pids.length; i++) for (const [pid, p] of all) if (p.ppid === pids[i]) pids.push(pid);
  return pids.filter((pid) => all.has(pid)).map((pid) => ({ pid, ...all.get(pid) }));
}

const kb = (text, field) => { const m = text.match(new RegExp(`^${field}:\\s+(\\d+) kB`, 'm')); return m ? Number(m[1]) : null; };

/** Memory of the service's processes now. `full` also reads Pss (slower). */
function memory(root, full = false) {
  const list = [];
  for (const p of treeOf(root)) {
    try {
      const status = fs.readFileSync(`/proc/${p.pid}/status`, 'utf8');
      const rssKb = kb(status, 'VmRSS');
      if (rssKb === null) continue;   // a process that is ending
      const item = { pid: p.pid, role: p.pid === root ? 'service' : 'child', name: p.name, threads: p.threads, rssKb, hwmKb: kb(status, 'VmHWM') };
      if (full) {
        try { item.pssKb = kb(fs.readFileSync(`/proc/${p.pid}/smaps_rollup`, 'utf8'), 'Pss'); } catch { item.pssKb = null; }
        try { item.command = fs.readFileSync(`/proc/${p.pid}/cmdline`, 'utf8').split('\0').filter(Boolean).map((part) => path.basename(part)).slice(0, 3).join(' '); } catch { /* gone */ }
      }
      list.push(item);
    } catch { /* gone meanwhile */ }
  }
  const sum = (field) => list.reduce((n, p) => n + (p[field] ?? 0), 0);
  return { rssKb: sum('rssKb'), ...(full ? { pssKb: sum('pssKb') } : {}), processes: list };
}

/** CPU seconds used so far by the service, its children, and the children it has seen end. */
function cpuSeconds(root) {
  const tree = treeOf(root);
  return tree.reduce((n, p) => n + p.ticks + (p.pid === root ? p.reapedTicks : 0), 0) / TICKS;
}

/** Bytes the service's processes have had written to storage so far (/proc/PID/io). */
function writtenBytes(root) {
  let sum = 0;
  for (const p of treeOf(root)) { try { sum += Number(fs.readFileSync(`/proc/${p.pid}/io`, 'utf8').match(/^write_bytes: (\d+)/m)?.[1] ?? 0); } catch { /* gone, or not ours to read */ } }
  return sum;
}

/**
 * Wait until the service is at rest again, and say how many seconds that took. The load
 * does not wait for requests still unanswered when its time is up, and a service goes on
 * working through them: the next run must not start on top of that. At rest means, three
 * times in a row a quarter of a second apart: next to no CPU time used, nothing written
 * to storage, and /health answered within 25 ms.
 */
async function atRest(service, maxSeconds = 600) {
  const from = Date.now();
  let calm = 0, cpu = cpuSeconds(service.pid), written = writtenBytes(service.pid);
  while (calm < 3 && Date.now() - from < maxSeconds * 1000) {
    await sleep(250);
    const asked = Date.now();
    const healthy = await request(service.base, { path: '/health', timeoutMs: 5000 }).then((res) => res.status === 200 && Date.now() - asked < 25, () => false);
    const cpuNow = cpuSeconds(service.pid), writtenNow = writtenBytes(service.pid);
    calm = healthy && cpuNow - cpu < 0.03 && writtenNow === written ? calm + 1 : 0;
    cpu = cpuNow;
    written = writtenNow;
  }
  return Math.max(0, (Date.now() - from) / 1000 - 0.75);
}

// ---------- the load ----------

/** The load generator, built from examples/e2e_load.rs when it is missing or older than its source. */
function loadTool(args) {
  if (args['load-tool']) return path.resolve(String(args['load-tool']));
  const source = path.join(REPO, 'examples', 'e2e_load.rs');
  const tool = path.join(E2E, 'out', 'e2e_load');
  if (!fs.existsSync(tool) || fs.statSync(tool).mtimeMs < fs.statSync(source).mtimeMs) {
    fs.mkdirSync(path.dirname(tool), { recursive: true });
    const home = process.env.HOME || os.homedir();
    execFileSync('rustc', ['--edition', '2024', '-C', 'opt-level=3', source, '-o', tool],
      { stdio: ['ignore', 'inherit', 'inherit'], env: { ...process.env, HOME: home, PATH: `${home}/.cargo/bin:${process.env.PATH}`, RUSTUP_TOOLCHAIN: process.env.RUSTUP_TOOLCHAIN ?? '1.100.1' } });
  }
  return tool;
}

const run = (tool, argv) => new Promise((resolve, reject) => {
  const child = spawn(tool, argv, { stdio: ['ignore', 'pipe', 'inherit'] });
  let out = '';
  child.stdout.on('data', (chunk) => { out += chunk; });
  child.on('error', reject);
  child.on('exit', (code) => { try { resolve(JSON.parse(out)); } catch { reject(new Error(`the load ended with ${code}: ${out}`)); } });
});

// ---------- the report ----------

const ms = (us) => (us / 1000 >= 100 ? (us / 1000).toFixed(0) : us / 1000 >= 10 ? (us / 1000).toFixed(1) : (us / 1000).toFixed(2));
const rate = (perSecond) => perSecond.toFixed(perSecond < 10 ? 2 : perSecond < 100 ? 1 : 0);
const mb = (k) => (k === null || k === undefined ? '' : (k / 1024).toFixed(1));

function markdown(result) {
  const m = result.meta;
  const lines = [
    `# ${m.service}: measurements`, '',
    `Command \`${m.command.join(' ')}\`, ${m.recorded}. Database of ${m.seed.perfumes} perfumes (seed ${m.seed.seed}).`,
    `Machine: ${m.machine.cpus} x ${m.machine.model}, ${(m.machine.memoryKb / 1048576).toFixed(1)} GB; load average before ${m.machine.loadBefore.map((x) => x.toFixed(2)).join(' ')}, after ${m.machine.loadAfter.map((x) => x.toFixed(2)).join(' ')}.`,
    `Each run: ${m.warmupSeconds} s of warm-up (not measured), then ${m.durationSeconds} s. The load runs on the same machine.`,
    `The database lies ${m.storage === 'ram' ? 'in memory (/dev/shm)' : 'on disk'}: a small commit takes ${m.commitMs.toFixed(m.commitMs < 1 ? 3 : 1)} ms there.`, '',
    '## Start', '',
    `Time from starting the process to the first 200 on /health, ${result.start.readyMs.length} starts: median **${result.start.medianMs.toFixed(0)} ms** (fastest ${result.start.minMs.toFixed(0)}, slowest ${result.start.maxMs.toFixed(0)}).`,
    `CPU time for the start and ${m.idleSeconds} s of rest: ${result.cpu.startSeconds.toFixed(2)} s. CPU time in all: ${result.cpu.totalSeconds.toFixed(2)} s.`, '',
    '## Memory (MB)', '',
    '| when | process | VmRSS | VmHWM | Pss |', '|---|---|---:|---:|---:|',
  ];
  for (const [label, key] of [['at rest after the start', 'idle'], ['right after the load', 'afterLoad'], ['at rest after the load', 'afterRest']]) {
    const at = result.memory[key];
    for (const p of at.processes) lines.push(`| ${label} | ${p.role}: ${p.command ?? p.name} | ${mb(p.rssKb)} | ${mb(p.hwmKb)} | ${mb(p.pssKb)} |`);
    lines.push(`| ${label} | **all** | **${mb(at.rssKb)}** | | **${mb(at.pssKb)}** |`);
  }
  lines.push(`| during the load | **all, highest sum seen** | **${mb(result.memory.peakDuringLoad.rssKb)}** | | |`, '',
    '## Load', '',
    '| group | connections | requests/s | p50 ms | p95 ms | p99 ms | max ms | answered | unfinished | at rest after, s | CPU ms/request | cores busy | not 200 | asked of sources |',
    '|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---|---:|');
  for (const r of result.load) {
    lines.push(`| ${r.group} | ${r.connections} | ${rate(r.perSecond)} | ${r.requests ? `${ms(r.p50Us)} | ${ms(r.p95Us)} | ${ms(r.p99Us)} | ${ms(r.maxUs)}` : '| | |'} | ${r.requests} | ${r.unfinished || ''} | ${r.restSeconds >= 1 ? r.restSeconds.toFixed(0) : ''} | ${r.cpuMsPerRequest.toFixed(3)} | ${r.coresBusy.toFixed(2)} | ${Object.entries(r.not200).map(([s, n]) => `${s}: ${n}`).join(', ') || (r.broken ? `${r.broken} broken` : '')} | ${r.upstream} |`);
  }
  const askedOf = [...new Set(result.load.flatMap((r) => r.upstreamAsked ?? []))];
  if (askedOf.length) lines.push('', `Asked of the sources while the load ran (by the service's work in the background, such as its image queue: no answer of the load waits for a source): ${askedOf.map((a) => `\`${a}\``).join(', ')}.`);
  lines.push('', 'Requests per second and the latencies are of the answers that arrived within the measured time. "unfinished" were still',
    'unanswered when it ended (with 64 connections and an endpoint that takes a second, most are): the latencies of such a row are those of',
    'the few answers that made it, and "at rest after" says how long the service went on working through what was left. "CPU ms/request" is',
    'the CPU time of the service and its children from the start of a run until it is at rest again, over every request it was given in',
    'that run (warm-up and unfinished included); "cores busy" is its CPU time over the time of the run itself.', '', 'Groups:', ...GROUPS.map(([name, about]) => `- \`${name}\`: ${about}`), '');
  return lines.join('\n');
}

// ---------- the run ----------

async function main() {
  const args = parseArgs();
  if (!args.db || !args.out) { console.error('usage: measure.cjs --db seed.db --out measure.json [--service NAME|FILE] [--duration 5] [--warmup 1] [--connections 1,8,64] [--groups a,b]'); process.exit(2); }
  enterJail(args);
  const traps = await startTraps();
  const oracle = oraclePath(args);
  const sharp = require(path.join(oracle, 'node_modules', 'sharp'));
  const Database = require(path.join(oracle, 'node_modules', 'better-sqlite3'));
  const seedDb = path.resolve(String(args.db));
  const facts = readJson(`${seedDb}.json`);
  const spec = loadSpec(args);
  const outFile = path.resolve(String(args.out));
  const work = path.resolve(String(args.work ?? path.join(E2E, 'out', 'work', path.basename(outFile, '.json'))));
  const duration = Number(args.duration ?? 5), warmup = Number(args.warmup ?? 1), idle = Number(args.idle ?? 5), starts = Math.max(1, Number(args.starts ?? 5));
  const connections = String(args.connections ?? '1,8,64').split(',').map(Number);
  const groups = GROUPS.map(([name]) => name).filter((name) => !args.groups || String(args.groups).split(',').includes(name));
  const tool = loadTool(args);
  const world = buildWorld({ perfumes: facts.perfumes, seed: facts.seed });
  fs.rmSync(work, { recursive: true, force: true });
  fs.mkdirSync(path.join(work, 'loads'), { recursive: true });

  // The request lists. Every run of the group that renders new images gets a part of the list to itself
  const loads = makeLoads(world, facts);
  const listFor = (group, k) => {
    const file = path.join(work, 'loads', `${group}${group === 'image-variant' ? `-${k}` : ''}.tsv`);
    if (!fs.existsSync(file)) {
      const lines = loads[group];
      const share = group === 'image-variant' ? lines.slice(Math.floor(k * lines.length / connections.length), Math.floor((k + 1) * lines.length / connections.length)) : lines;
      fs.writeFileSync(file, `${share.join('\n')}\n`);
    }
    return file;
  };

  // Where the database of each start lies
  const storage = String(args.storage ?? 'disk');
  if (storage !== 'disk' && storage !== 'ram') throw new Error('--storage is disk or ram');
  const dataDir = storage === 'ram' ? fs.mkdtempSync('/dev/shm/fragscrape-e2e-') : path.join(work, 'data');
  fs.mkdirSync(dataDir, { recursive: true });
  // What a small commit costs there (the median of 15), with SQLite as the service opens it
  const commitMs = (() => {
    const probe = new Database(path.join(dataDir, 'probe.db'));
    probe.exec('CREATE TABLE t (id INTEGER PRIMARY KEY, n INTEGER)');
    const put = probe.prepare('INSERT OR REPLACE INTO t (id, n) VALUES (1, ?)');
    const took = Array.from({ length: 15 }, (_, i) => { const from = process.hrtime.bigint(); put.run(i); return Number(process.hrtime.bigint() - from) / 1e6; }).sort((a, b) => a - b);
    probe.close();
    for (const suffix of ['', '-journal', '-wal', '-shm']) fs.rmSync(path.join(dataDir, `probe.db${suffix}`), { force: true });
    return took[7];
  })();

  const stub = await startStub({ world, sharp, dir: path.join(work, 'certificates'), ratesDay: new Date(facts.now - 86400000).toISOString().slice(0, 10) });
  // The sources rest (as the service leaves them after a refusal): nothing in the load may need one
  const resting = ["INSERT OR REPLACE INTO upstream_state (key, value) VALUES ('first:paused_until', {anchorMs} + 86400000), ('first-eu:paused_until', {anchorMs} + 86400000), ('second:paused_until', {anchorMs} + 86400000)"];
  const extraEnv = { RATE_LIMIT_MAX_REQUESTS: '1000000000', TRUST_PROXY: '1' };
  const machine = { cpus: os.cpus().length, model: os.cpus()[0]?.model ?? '', memoryKb: Math.round(os.totalmem() / 1024), loadBefore: os.loadavg() };
  const began = Date.now();

  const start = async (n) => {
    const runDir = path.join(work, `start-${n}`);
    fs.mkdirSync(runDir, { recursive: true });
    const databasePath = path.join(dataDir, `start-${n}.db`);
    prepareDatabase({ seedDb, target: databasePath, anchor: Date.now(), Database, changes: resting });
    fs.readFileSync(databasePath);   // into the page cache: no service pays for a cold disk
    return { service: await startService({ spec, runDir, databasePath, stubEnv: stub.env, extraEnv }), databasePath };
  };
  const drop = (databasePath) => { for (const suffix of ['', '-wal', '-shm', '-journal']) fs.rmSync(databasePath + suffix, { force: true }); };

  console.error(`database ${storage === 'ram' ? 'in memory' : 'on disk'}: a small commit takes ${commitMs.toFixed(commitMs < 1 ? 3 : 1)} ms`);
  const readyMs = [];
  let service, databasePath;
  for (let n = 1; n <= starts; n++) {
    ({ service, databasePath } = await start(n));
    readyMs.push(service.readyMs);
    console.error(`start ${n}: ready after ${service.readyMs.toFixed(0)} ms`);
    if (n < starts) { await service.stop(); drop(databasePath); }
  }
  const sorted = readyMs.slice().sort((a, b) => a - b);
  const result = {
    meta: { service: spec.name, command: spec.command, recorded: new Date(began).toISOString(), seed: { perfumes: facts.perfumes, seed: facts.seed, sha256: facts.sha256 }, machine, durationSeconds: duration, warmupSeconds: warmup, idleSeconds: idle, connections, jailed: traps.jailed, storage, commitMs },
    start: { readyMs, medianMs: sorted[Math.floor((sorted.length - 1) / 2)], minMs: sorted[0], maxMs: sorted[sorted.length - 1] },
    memory: {}, cpu: {}, load: [],
  };

  try {
    // What the service does by itself after its start is over before anything is read
    // (a first request to a source is waited for, unless the service has been at rest for 2 s on end: then none is coming)
    let restSince = null;
    for (const from = Date.now(); stub.log.length === 0 && Date.now() - from < 20000;) {
      if (busy(service.pid, null)) restSince = null;
      else if (restSince === null) restSince = Date.now();
      else if (Date.now() - restSince >= 2000) break;
      await sleep(25);
    }
    await stub.quiet(1000, 20000);
    await sleep(idle * 1000);
    result.memory.idle = memory(service.pid, true);
    result.cpu.startSeconds = cpuSeconds(service.pid);
    console.error(`at rest: ${mb(result.memory.idle.rssKb)} MB in ${result.memory.idle.processes.length} process(es)`);

    // Every group answers at all before it is timed
    const headers = [`X-API-Key: ${API_KEY}`];
    for (const group of groups) {
      const [method, target, body] = loads[group][0].split('\t');
      const res = await request(service.base, { method, path: target, body: body || undefined, headers: { 'x-api-key': API_KEY, ...(body ? { 'content-type': 'application/json' } : {}) } });
      if (res.status !== 200) throw new Error(`${group}: ${method} ${target} answered ${res.status}: ${res.body.toString('utf8').slice(0, 300)}`);
    }

    let peak = { rssKb: 0 };
    const watch = setInterval(() => { const now = memory(service.pid); if (now.rssKb > peak.rssKb) peak = now; }, 200);
    for (const group of groups) {
      for (const [k, c] of connections.entries()) {
        const cpuBefore = cpuSeconds(service.pid), logBefore = stub.log.length, wallBefore = Date.now();
        const got = await run(tool, [service.base.replace('http://', ''), listFor(group, k), String(c), String(duration), String(warmup), ...headers]);
        const cpu = cpuSeconds(service.pid) - cpuBefore, wall = (Date.now() - wallBefore) / 1000;
        const restSeconds = await atRest(service);
        // The CPU a request costs: everything spent from the start of the run until the service is at rest
        // again, over every request it was given (those of the warm-up and the unfinished ones included)
        const cpuToRest = cpuSeconds(service.pid) - cpuBefore;
        const all = got.asked ?? got.requests * (wall / got.seconds);
        const row = {
          group, connections: c, requests: got.requests, seconds: got.seconds, perSecond: got.requests / got.seconds,
          p50Us: got.p50_us, p95Us: got.p95_us, p99Us: got.p99_us, maxUs: got.max_us, meanUs: got.mean_us,
          not200: got.not_200, broken: got.broken, unfinished: got.unfinished, restSeconds, bytes: got.bytes,
          asked: all, cpuSeconds: cpu, cpuToRestSeconds: cpuToRest, coresBusy: cpu / wall, cpuMsPerRequest: all > 0 ? (cpuToRest * 1000) / all : 0,
          upstream: stub.log.length - logBefore,
          upstreamAsked: stub.log.slice(logBefore).slice(0, 20).map((e) => `${e.host}${e.target}`),
        };
        result.load.push(row);
        console.error(`${group} x${c}: ${row.requests ? `${rate(row.perSecond)}/s, p50 ${ms(row.p50Us)} ms, p99 ${ms(row.p99Us)} ms` : 'no answer within the measured time'}${Object.keys(row.not200).length ? `, NOT 200: ${JSON.stringify(row.not200)}` : ''}${row.upstream ? `, ${row.upstream} requests to sources` : ''}${row.unfinished ? `, ${row.unfinished} unfinished, at rest ${restSeconds.toFixed(0)} s later` : ''}`);
      }
    }
    clearInterval(watch);
    result.memory.peakDuringLoad = peak;
    result.memory.afterLoad = memory(service.pid, true);
    await sleep(idle * 1000);
    result.memory.afterRest = memory(service.pid, true);
    result.cpu.totalSeconds = cpuSeconds(service.pid);
  } finally {
    result.exit = await service.stop();
    drop(databasePath);
    if (storage === 'ram') fs.rmSync(dataDir, { recursive: true, force: true });
  }
  machine.loadAfter = os.loadavg();
  result.meta.seconds = Math.round((Date.now() - began) / 1000);
  result.leaks = { throughTheGate: stub.violations(), aroundTheGate: traps.attempts.slice() };
  await stub.close();
  traps.close();
  writeJson(outFile, result);
  fs.writeFileSync(outFile.replace(/\.json$/, '') + '.md', markdown(result));
  console.error(`${outFile} and .md written (${result.meta.seconds} s)`);
  if (result.leaks.throughTheGate.length || result.leaks.aroundTheGate.length) { console.error(`attempts to leave the machine: ${JSON.stringify(result.leaks, null, 1)}`); process.exit(3); }
  if (result.load.some((r) => Object.keys(r.not200).length || r.broken)) { console.error('some answers of the load were not 200: the numbers of those runs do not measure what they should'); process.exit(2); }
}

main().catch((err) => { console.error(err.stack || String(err)); process.exit(1); });
