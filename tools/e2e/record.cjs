#!/usr/bin/env node
/**
 * Record what a service answers to the whole script, under conditions that are the same for
 * every service: each scenario gets a fresh copy of the seeded database (its times moved to
 * the moment of the start), its own stand-in for the sources, and a fresh start of the
 * service; nothing leaves the machine.
 *
 *   mise exec node@22 -- node tools/e2e/record.cjs --db out/seed.db --script out/requests.json --out out/old.json
 *       [--service typescript | rust | FILE.json]   which service to start: the only thing that differs between two runs
 *       [--service-cmd "program args"]              ...or its command line, straight
 *       [--scenario a,b]   only these               [--skip-slow]   leave out the scenarios that run past a minute
 *       [--jobs 4]         scenarios at a time      [--work DIR]    where the runs' files go (default: out/work/<name of --out>)
 *       [--keep]           keep each run's database [--no-jail]     see lib/harness.cjs
 *       [--limit 52]       seconds a scenario may take (0: any; for finding out how long a new one takes)
 *       [--start-wait 20]  seconds to wait for what a service asks of the sources by itself when it starts,
 *                          before the first request (the TypeScript downloads a photo after a few seconds; a
 *                          service that asks nothing at its start costs every scenario this wait, so lower it)
 *
 * The run fails (exit 3) if anything tried to reach a host that is not stood in for, through
 * the gate or around it; (exit 2) if a scenario could not be recorded, or took so long that
 * the service's own timers fell into it.
 */
const fs = require('fs');
const path = require('path');
const { parseArgs, oraclePath, readJson, writeJson, sha256, sleep, E2E } = require('./lib/common.cjs');
const { enterJail, startTraps, prepareDatabase, loadSpec, startService, family, busy, calm } = require('./lib/harness.cjs');
const { buildWorld } = require('./lib/world.cjs');
const { startStub, makeCertificates } = require('./lib/stub.cjs');
const { replaySteps, upstreamList } = require('./lib/replay.cjs');

/**
 * After an answer the recorder waits this long (ms), and then for as long as the service is seen to be doing
 * something (lib/harness.cjs, busy): what it goes on to do behind an answer has then either reached a source
 * or been put off by a timer of its pace, and the silence below covers that. The time alone is not enough: on
 * a busy machine a service has taken longer than this to get its first request to a source out.
 */
const GRACE_MS = 350;
/** ...and how long the sources must have been silent before the next request: longer than the longest pause the service keeps between two requests to one source (3 s). */
const QUIET_MS = 3600;
/** At its start a service may ask the sources something by itself: how long to wait for the first such request, and how long they must then be silent (ms). */
const START_WAIT_MS = 20000;
const START_QUIET_MS = 1000;
/** ...but a service that has been at rest this long on end since its start is not going to ask anything by itself (ms). */
const START_REST_MS = 2000;
/** A scenario must be over this long after the service's start: at 60 s the service retries image work and looks at the sources' counts. */
const SCENARIO_LIMIT_MS = 52000;

async function recordScenario(scenario, { seedDb, facts, world, sharp, Database, spec, work, keep, limitMs, startWaitMs }) {
  const runDir = path.join(work, scenario.name);
  fs.rmSync(runDir, { recursive: true, force: true });
  fs.mkdirSync(runDir, { recursive: true });
  const databasePath = path.join(runDir, 'data.db');
  const anchor = Date.now();
  prepareDatabase({ seedDb, target: databasePath, anchor, Database, changes: scenario.db ?? [] });
  const stub = await startStub({ world, sharp, dir: path.join(work, 'certificates'), ratesDay: new Date(facts.now - 86400000).toISOString().slice(0, 10) });
  const out = { name: scenario.name, about: scenario.about, anchor };
  let service;
  try {
    service = await startService({ spec, runDir, databasePath, stubEnv: stub.env, extraEnv: scenario.env ?? {} });
    Object.assign(out, { startedAt: service.startedAt, readyMs: Math.round(service.readyMs) });
    let cursor = 0;
    const taken = () => { const { entries, next } = stub.since(cursor); cursor = next; return upstreamList(entries); };
    // The processes the service has at rest (set once its start is over): any other is at work for it
    let known = null;
    const settled = async () => {
      await sleep(GRACE_MS);
      for (let round = 0; round < 3; round++) {
        // A process that stays is part of the service from now on (a helper it started again)
        if (!await calm(service.pid, known) && known) known = new Set(family(service.pid));
        await stub.quiet(QUIET_MS, 45000);
        if (!busy(service.pid, known)) return;
      }
    };
    // What the service does by itself when it starts (the TypeScript looks through its stored
    // cut-outs, which takes seconds, then downloads the photos of the first queued image):
    // the first request is not sent before that is over
    let restSince = null;
    for (const from = Date.now(); stub.log.length === 0 && Date.now() - from < startWaitMs;) {
      if (busy(service.pid, null)) restSince = null;
      else if (restSince === null) restSince = Date.now();
      else if (Date.now() - restSince >= START_REST_MS) break;
      await sleep(25);
    }
    await stub.quiet(START_QUIET_MS, 20000);
    await calm(service.pid, null);
    await stub.quiet(START_QUIET_MS, 20000);
    known = new Set(family(service.pid));
    out.start = { at: Date.now() - service.startedAt, upstream: taken() };
    out.steps = await replaySteps({
      base: service.base, steps: scenario.steps, sharp, startedAt: service.startedAt,
      hooks: {
        rules: (rules) => stub.setRules(rules),
        gate: ({ view, down }) => stub.setGateDown(view, down),
        // A request refused for what it is (invalid, no key, over the limit) never got as far as a source: nothing to wait for
        settle: async (_step, status) => { if (status !== 400 && status !== 401 && status !== 429) await settled(); return taken(); },
      },
    });
    await settled();
    const took = Date.now() - service.startedAt;
    out.end = { at: took, upstream: taken() };
    if (!scenario.slow && limitMs && took > limitMs) out.late = true;
    if (out.late) out.error = `took ${(took / 1000).toFixed(1)} s: past ${limitMs / 1000} s the service's own timers fall into the recording (run fewer scenarios at a time, or split it)`;
    out.end.exit = await service.stop();
    // What the run left in the database: rows per table
    const db = new Database(databasePath, { readonly: true });
    out.end.rows = Object.fromEntries(db.prepare("SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%' ORDER BY name").all()
      .map(({ name }) => [name, db.prepare(`SELECT count(*) AS n FROM "${name}"`).get().n]));
    db.close();
  } catch (err) {
    out.error = String(err.stack || err);
    if (service) await service.stop().catch(() => {});
  } finally {
    out.violations = stub.violations();
    await stub.close();
    if (!keep) for (const suffix of ['', '-wal', '-shm', '-journal']) fs.rmSync(databasePath + suffix, { force: true });
  }
  return out;
}

async function main() {
  const args = parseArgs();
  if (!args.db || !args.script || !args.out) { console.error('usage: record.cjs --db seed.db --script requests.json --out answers.json [--service NAME|FILE] [--scenario a,b] [--jobs N]'); process.exit(2); }
  enterJail(args);
  const traps = await startTraps();
  const oracle = oraclePath(args);
  const sharp = require(path.join(oracle, 'node_modules', 'sharp'));
  const Database = require(path.join(oracle, 'node_modules', 'better-sqlite3'));
  const seedDb = path.resolve(String(args.db));
  const facts = readJson(`${seedDb}.json`);
  const script = readJson(String(args.script));
  if (script.meta.seedSha256 !== facts.sha256) throw new Error(`${args.script} was made for another database (make-script.cjs --db ${args.db})`);
  const spec = loadSpec(args);
  const outFile = path.resolve(String(args.out));
  const work = path.resolve(String(args.work ?? path.join(E2E, 'out', 'work', path.basename(outFile, '.json'))));
  const only = args.scenario ? new Set(String(args.scenario).split(',')) : null;
  const scenarios = script.scenarios.filter((s) => (only ? only.has(s.name) : !(args['skip-slow'] && s.slow)));
  if (only) for (const name of only) if (!scenarios.some((s) => s.name === name)) throw new Error(`no scenario "${name}" in ${args.script}`);
  const world = buildWorld({ perfumes: facts.perfumes, seed: facts.seed });
  makeCertificates(path.join(work, 'certificates'));

  const context = { seedDb, facts, world, sharp, Database, spec, work, keep: !!args.keep, limitMs: args.limit !== undefined ? Number(args.limit) * 1000 : SCENARIO_LIMIT_MS, startWaitMs: args['start-wait'] !== undefined ? Number(args['start-wait']) * 1000 : START_WAIT_MS };
  const began = Date.now();
  const results = new Array(scenarios.length);
  // The longest first, so that it does not run alone at the end
  const queue = scenarios.map((_, i) => i).sort((a, b) => Number(!!scenarios[b].slow) - Number(!!scenarios[a].slow) || a - b);
  const worker = async (n) => {
    // Not all at the same moment: a start is the heaviest part of a scenario
    await sleep(n * 2500);
    while (queue.length > 0) {
      const i = queue.shift();
      results[i] = await recordScenario(scenarios[i], context);
      const r = results[i];
      console.error(`${r.error ? 'FAILED ' : 'recorded'} ${r.name}: ${r.steps ? `${r.steps.length} steps, over ${(r.end ? r.end.at / 1000 : 0).toFixed(1)} s after the start` : ''}${r.error ? `\n  ${r.error.split('\n').join('\n  ')}` : ''}`);
    }
  };
  await Promise.all(Array.from({ length: Math.max(1, Number(args.jobs ?? 4)) }, (_, n) => worker(n)));
  // A scenario that ran past its time (a busy machine) is recorded again by itself, up to twice: every
  // scenario starts from nothing, so recording one again is the same recording
  for (let attempt = 2; attempt <= 3; attempt++) {
    for (const [i, r] of results.entries()) {
      if (!r.late) continue;
      console.error(`again, by itself (attempt ${attempt}): ${r.name}`);
      results[i] = await recordScenario(scenarios[i], context);
      results[i].attempts = attempt;
      results[i].violations.unshift(...r.violations);
      const now = results[i];
      console.error(`${now.error ? 'FAILED ' : 'recorded'} ${now.name}: ${now.steps ? `${now.steps.length} steps, over ${(now.end ? now.end.at / 1000 : 0).toFixed(1)} s after the start` : ''}${now.error ? `\n  ${now.error.split('\n').join('\n  ')}` : ''}`);
    }
  }

  const gate = results.flatMap((r) => r.violations.map((v) => ({ scenario: r.name, ...v })));
  const around = traps.attempts.slice();
  traps.close();
  writeJson(outFile, {
    meta: {
      service: spec.name, command: spec.command, script: { ...script.meta, sha256: sha256(JSON.stringify(script)) },
      recorded: new Date(began).toISOString(), seconds: Math.round((Date.now() - began) / 1000), jailed: traps.jailed,
      leaks: { throughTheGate: gate, aroundTheGate: around },
    },
    scenarios: results,
  });
  const failed = results.filter((r) => r.error);
  const requests = results.reduce((n, r) => n + (r.steps ?? []).reduce((m, s) => m + (s.times ?? (s.method ? 1 : 0)), 0), 0);
  console.error(`${outFile}: ${results.length} scenarios, ${requests} requests, ${Math.round((Date.now() - began) / 1000)} s; `
    + `${traps.jailed ? 'jailed (no interface but loopback)' : 'NOT jailed'}; attempts to leave the machine: ${gate.length} through the gate, ${around.length} around it`);
  if (gate.length || around.length) { console.error(JSON.stringify({ throughTheGate: gate, aroundTheGate: around }, null, 1)); process.exit(3); }
  if (failed.length) process.exit(2);
}

main().catch((err) => { console.error(err.stack || String(err)); process.exit(1); });
