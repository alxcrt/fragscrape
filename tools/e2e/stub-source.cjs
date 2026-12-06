#!/usr/bin/env node
/**
 * The stand-in for the sources, by itself: for trying a service against it by hand.
 * (record.cjs and measure.cjs start their own; lib/stub.cjs says how it works.)
 *
 *   mise exec node@22 -- node tools/e2e/stub-source.cjs --db out/seed.db [--dir out/stub] [--latency 0] [--no-jail]
 *
 * It prints the environment a service has to be started with (proxy variables, the run's
 * certificate authority, the proxy "in another country") and the address of its control
 * port, then serves until it is interrupted. On the control port:
 *
 *   GET  /log[?from=N] every request answered so far (from the N-th on)
 *   GET  /violations   every attempt to reach a host that is not stood in for (must stay [])
 *   POST /rules        failures and delays, e.g. [{"host":"first","path":"/Perfumes/","action":"refuse","times":1}]
 *                      actions: refuse (403), tooMany (429), botCheck, error (500), errorPage, empty, notFound,
 *                      reset (connection dropped), hang (never answered); or only {"latencyMs":300}; [] ends them
 *   POST /gate         {"view":"eu","down":true}: the proxy of that market is out
 *   POST /quiet        {"quietMs":3600}: answers once the sources have been asked nothing for that long
 *
 * Inside the jail (the default) the stand-in is reachable only by what is started in the
 * same jail; with --no-jail it listens on this machine's loopback.
 */
const http = require('http');
const path = require('path');
const { parseArgs, oraclePath, readJson, SEED_NOW_DEFAULT, E2E } = require('./lib/common.cjs');
const { buildWorld } = require('./lib/world.cjs');
const { startStub } = require('./lib/stub.cjs');

async function main() {
  const args = parseArgs();
  const facts = args.db ? readJson(`${path.resolve(String(args.db))}.json`) : { perfumes: Number(args.perfumes ?? 20000), seed: Number(args.seed ?? 1), now: SEED_NOW_DEFAULT };
  const world = buildWorld({ perfumes: facts.perfumes, seed: facts.seed });
  const sharp = require(path.join(oraclePath(args), 'node_modules', 'sharp'));
  const stub = await startStub({ world, sharp, dir: path.resolve(String(args.dir ?? path.join(E2E, 'out', 'stub'))), ratesDay: new Date(facts.now - 86400000).toISOString().slice(0, 10) });
  if (args.latency) stub.setRules([{ latencyMs: Number(args.latency) }]);
  const control = http.createServer((req, res) => {
    const send = (value) => { res.writeHead(200, { 'content-type': 'application/json' }); res.end(`${JSON.stringify(value, null, 1)}\n`); };
    const url = new URL(req.url, 'http://control');
    if (req.method === 'GET' && url.pathname === '/log') return send(stub.log.slice(Number(url.searchParams.get('from') ?? 0)));
    if (req.method === 'GET' && req.url === '/violations') return send(stub.violations());
    let body = '';
    req.on('data', (chunk) => { body += chunk; });
    req.on('end', () => {
      try {
        if (req.method === 'POST' && req.url === '/rules') { stub.setRules(JSON.parse(body)); return send({ ok: true }); }
        if (req.method === 'POST' && req.url === '/gate') { const { view, down } = JSON.parse(body); stub.setGateDown(view, down); return send({ ok: true }); }
        if (req.method === 'POST' && req.url === '/quiet') { const { quietMs, maxMs } = JSON.parse(body || '{}'); return void stub.quiet(Number(quietMs ?? 3600), Number(maxMs ?? 45000)).then((quiet) => send({ quiet })); }
      } catch (err) { res.writeHead(400); return res.end(String(err.message)); }
      res.writeHead(404); return res.end();
    });
    return undefined;
  });
  await new Promise((resolve) => control.listen(Number(args['control-port'] ?? 0), '127.0.0.1', resolve));
  console.log(JSON.stringify({ control: `http://127.0.0.1:${control.address().port}`, ports: stub.ports, env: stub.env }, null, 1));
  const end = async () => {
    const left = stub.violations();
    await stub.close();
    control.close();
    if (left.length) { console.error(`${left.length} attempts to leave the machine:\n${JSON.stringify(left, null, 1)}`); process.exit(1); }
    process.exit(0);
  };
  process.on('SIGINT', end);
  process.on('SIGTERM', end);
}

main().catch((err) => { console.error(err.stack || String(err)); process.exit(1); });
