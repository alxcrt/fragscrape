#!/usr/bin/env node
/**
 * A recording at a glance: one line per request (status, time taken, what came back, what
 * was asked of the sources), or one answer in full.
 *
 *   mise exec node@22 -- node tools/e2e/show.cjs out/old.json [--scenario NAME] [--step N] [--slow MS]
 */
const { parseArgs, readJson } = require('./lib/common.cjs');

const args = parseArgs();
const recording = readJson(String(args._[0]));
const brief = (body) => {
  if (!body) return '';
  if (body.kind === 'json') { const text = JSON.stringify(body.value); return text.length > 110 ? `${text.slice(0, 110)}… (${text.length})` : text; }
  if (body.kind === 'image') return `${body.format} ${body.width}x${body.height} ${body.length} bytes`;
  if (body.kind === 'text') return body.text !== undefined ? JSON.stringify(body.text.slice(0, 100)) : `text, ${body.length} characters`;
  return body.kind;
};
const sources = (list) => (list && list.length ? `   <- ${list.map((u) => `${u.view === 'eu' ? 'eu:' : ''}${u.host.replace(/^www\./, '')}${u.target.length > 48 ? `${u.target.slice(0, 48)}…` : u.target} ${u.status}${u.rule ? ` (${u.rule})` : ''}`).join(', ')}` : '');

for (const scenario of recording.scenarios) {
  if (args.scenario && scenario.name !== String(args.scenario)) continue;
  if (args.step) { console.log(JSON.stringify((scenario.steps ?? []).find((s) => s.index === Number(args.step)), null, 1)); continue; }
  console.log(`\n== ${scenario.name}: ${scenario.about}\n   ready after ${scenario.readyMs} ms${scenario.end ? `, over after ${(scenario.end.at / 1000).toFixed(1)} s, exit ${JSON.stringify(scenario.end.exit)}` : ''}${scenario.error ? `\n   ERROR ${scenario.error}` : ''}`);
  if (scenario.start) console.log(`   at the start${sources(scenario.start.upstream) || ': nothing asked of the sources'}`);
  for (const step of scenario.steps ?? []) {
    if (args.slow && !(step.ms >= Number(args.slow))) continue;
    if (step.runs) {
      console.log(`${String(step.index).padStart(4)} ${step.name}\n       ${step.method} ${step.path} x${step.times}: ${step.runs.map((r) => `${r.from}-${r.to}: ${r.status}`).join(', ')}  ${step.ms} ms${sources(step.upstream)}`);
      for (const r of step.runs) console.log(`         ${r.status}: ${brief(r.last.body)}`);
    } else if (!step.method) console.log(`${String(step.index).padStart(4)} ${step.name}${sources(step.upstream)}`);
    else console.log(`${String(step.index).padStart(4)} ${step.name}\n       ${step.method} ${step.path.length > 90 ? `${step.path.slice(0, 90)}…` : step.path} -> ${step.status} in ${step.ms} ms  ${brief(step.body)}${sources(step.upstream)}`);
  }
  if (scenario.end) console.log(`   at the end${sources(scenario.end.upstream) || ': nothing more asked of the sources'}`);
}
