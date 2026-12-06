#!/usr/bin/env node
/**
 * Send the script's requests to a service that is already running, one after another, and
 * write down the answers (status, headers, body: JSON parsed; images as SHA-256, length,
 * format and size).
 *
 *   mise exec node@22 -- node tools/e2e/replay.cjs --base http://127.0.0.1:3000 --script out/requests.json --out out/answers.json
 *       [--scenario a,b]          only these scenarios (default: every one that needs no state of its own)
 *       [--stub http://127.0.0.1:PORT]   the control port of stub-source.cjs: failures and delays a scenario asks
 *                                 for are set there, and what was asked of the sources is written down per request
 *       [--key KEY]               the API key to send (default: the harness's made-up key)
 *       [--settle 400]            without --stub: ms to wait after each request
 *
 * This is the plain replayer: it starts nothing and resets nothing. A scenario's answers
 * depend on the database and on what was asked before, so for a comparison that means
 * something use record.cjs, which gives every scenario a fresh copy of the seeded database,
 * its own stand-in and a fresh start of the service. Scenarios that need a database or
 * settings of their own (`db`, `env`), or run past a minute, are left out here unless named.
 *
 * To try a service by hand with no way out of the machine:
 *   node tools/e2e/jail.cjs bash      # a shell whose network is the loopback alone
 *   node tools/e2e/stub-source.cjs --db out/seed.db &    # prints the environment to start the service with
 *   ...start the service..., then replay.cjs --base ... --stub <control address>
 */
const path = require('path');
const { parseArgs, oraclePath, readJson, writeJson, sha256, sleep, API_KEY } = require('./lib/common.cjs');
const { request } = require('./lib/harness.cjs');
const { replaySteps, upstreamList } = require('./lib/replay.cjs');

async function main() {
  const args = parseArgs();
  if (!args.base || !args.script || !args.out) { console.error('usage: replay.cjs --base http://127.0.0.1:PORT --script requests.json --out answers.json [--scenario a,b] [--stub CONTROL] [--key KEY]'); process.exit(2); }
  const base = String(args.base).replace(/\/$/, '');
  if (!/^http:\/\/(127\.0\.0\.1|localhost|\[::1\])(:\d+)?$/.test(base)) throw new Error('--base must be a service on this machine (http://127.0.0.1:PORT): the harness sends nothing anywhere else');
  const script = readJson(String(args.script));
  const sharp = require(path.join(oraclePath(args), 'node_modules', 'sharp'));
  const only = args.scenario ? new Set(String(args.scenario).split(',')) : null;
  const scenarios = script.scenarios.filter((s) => (only ? only.has(s.name) : !s.db && !s.env && !s.slow));
  const control = args.stub ? String(args.stub).replace(/\/$/, '') : null;
  const stub = async (method, target, body) => JSON.parse((await request(control, { method, path: target, body })).body.toString('utf8'));
  let cursor = control ? (await stub('GET', '/log')).length : 0;
  const taken = async () => { const entries = (await stub('GET', `/log?from=${cursor}`)); cursor += entries.length; return upstreamList(entries); };
  const hooks = control ? {
    rules: (rules) => stub('POST', '/rules', rules),
    gate: (gate) => stub('POST', '/gate', gate),
    settle: async (_step, status) => { if (status !== 400 && status !== 401 && status !== 429) { await sleep(350); await stub('POST', '/quiet', { quietMs: 3600, maxMs: 45000 }); } return taken(); },
  } : { settle: async () => { await sleep(Number(args.settle ?? 400)); return undefined; } };
  const began = Date.now();
  const results = [];
  for (const scenario of scenarios) {
    if (!control && scenario.steps.some((step) => step.stub !== undefined || step.gate !== undefined)) console.error(`${scenario.name}: asks for failures of the sources, which cannot be set without --stub: recorded without them`);
    if (scenario.db || scenario.env) console.error(`${scenario.name}: needs a database or settings of its own (${[scenario.db && 'db', scenario.env && 'env'].filter(Boolean).join(', ')}), which replay.cjs does not make: see record.cjs`);
    const startedAt = Date.now();
    const out = { name: scenario.name, about: scenario.about, anchor: startedAt, startedAt };
    try {
      out.steps = await replaySteps({ base, steps: scenario.steps, key: String(args.key ?? API_KEY), sharp, startedAt, hooks });
      out.end = { at: Date.now() - startedAt, ...(control ? { upstream: await taken() } : {}) };
    } catch (err) { out.error = String(err.stack || err); }
    console.error(`${out.error ? 'FAILED ' : 'replayed'} ${out.name}${out.steps ? `: ${out.steps.length} steps` : ''}${out.error ? `\n  ${out.error}` : ''}`);
    results.push(out);
  }
  const violations = control ? await stub('GET', '/violations') : [];
  writeJson(String(args.out), {
    meta: { service: String(args.name ?? base), script: { ...script.meta, sha256: sha256(JSON.stringify(script)) }, recorded: new Date(began).toISOString(), seconds: Math.round((Date.now() - began) / 1000), jailed: process.env.E2E_JAILED === '1', leaks: { throughTheGate: violations, aroundTheGate: [] } },
    scenarios: results,
  });
  if (violations.length) { console.error(`attempts to leave the machine: ${JSON.stringify(violations, null, 1)}`); process.exit(3); }
  if (results.some((r) => r.error)) process.exit(2);
}

main().catch((err) => { console.error(err.stack || String(err)); process.exit(1); });
