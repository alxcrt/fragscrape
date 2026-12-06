#!/usr/bin/env node
/**
 * Two measurements (measure.cjs) side by side: old, new, and new divided by old, per row.
 *
 *   mise exec node@22 -- node tools/e2e/compare.cjs out/measure-old.json out/measure-new.json [--out out/compare.md]
 *
 * For requests per second a ratio above 1 is the new service doing better; for every other
 * row (times, memory, CPU) a ratio below 1 is. The table is Markdown.
 */
const fs = require('fs');
const { parseArgs, readJson } = require('./lib/common.cjs');

const args = parseArgs();
if (args._.length !== 2) { console.error('usage: compare.cjs old.json new.json [--out compare.md]'); process.exit(2); }
const [A, B] = args._.map((file) => readJson(file));

const number = (x, digits) => (x === undefined || x === null || Number.isNaN(x) ? '' : x >= 1000 ? x.toFixed(0) : x.toFixed(digits));
const rows = [];
const row = (what, a, b, digits = 1, unit = '') => {
  const ratio = a > 0 && b !== undefined && b !== null ? b / a : null;
  rows.push(`| ${what} | ${number(a, digits)}${unit} | ${number(b, digits)}${unit} | ${ratio === null ? '' : ratio.toFixed(ratio < 0.1 ? 3 : 2)} |`);
};
const mb = (k) => (k === undefined || k === null ? undefined : k / 1024);
const section = (title) => rows.push(`| **${title}** | | | |`);

section('start');
row('ms to the first 200 on /health (median)', A.start.medianMs, B.start.medianMs, 0);
row('CPU seconds for the start and the rest after it', A.cpu.startSeconds, B.cpu.startSeconds, 2);
section('memory, MB (the service and its children)');
for (const [label, key] of [['at rest after the start', 'idle'], ['right after the load', 'afterLoad'], ['at rest after the load', 'afterRest']]) {
  row(`VmRSS ${label}`, mb(A.memory[key]?.rssKb), mb(B.memory[key]?.rssKb));
  row(`Pss ${label}`, mb(A.memory[key]?.pssKb), mb(B.memory[key]?.pssKb));
}
row('VmRSS, highest sum seen during the load', mb(A.memory.peakDuringLoad?.rssKb), mb(B.memory.peakDuringLoad?.rssKb));
const service = (m) => m.memory.afterLoad?.processes.find((p) => p.role === 'service');
const children = (m) => (m.memory.afterLoad?.processes ?? []).filter((p) => p.role === 'child');
row('VmHWM of the service itself (its highest ever)', mb(service(A)?.hwmKb), mb(service(B)?.hwmKb));
row('VmHWM of its children, summed', mb(children(A).reduce((n, p) => n + (p.hwmKb ?? 0), 0)), mb(children(B).reduce((n, p) => n + (p.hwmKb ?? 0), 0)));
row('processes', (A.memory.afterLoad?.processes ?? []).length, (B.memory.afterLoad?.processes ?? []).length, 0);
section('CPU');
row('CPU seconds in all', A.cpu.totalSeconds, B.cpu.totalSeconds, 2);
for (const a of A.load) {
  const b = B.load.find((r) => r.group === a.group && r.connections === a.connections);
  section(`${a.group}, ${a.connections} connection${a.connections === 1 ? '' : 's'}`);
  row('requests per second', a.perSecond, b?.perSecond, a.perSecond < 10 ? 2 : 1);
  // No answer within the measured time: no latency to show
  const latency = (r, key) => (r && r.requests > 0 ? r[key] / 1000 : undefined);
  for (const [label, key] of [['p50', 'p50Us'], ['p95', 'p95Us'], ['p99', 'p99Us'], ['slowest', 'maxUs']]) row(`${label}, ms`, latency(a, key), latency(b, key), 2);
  if (a.unfinished || b?.unfinished) row('unfinished when the time was up', a.unfinished, b?.unfinished, 0);
  if (a.restSeconds >= 1 || b?.restSeconds >= 1) row('seconds until at rest afterwards', a.restSeconds, b?.restSeconds, 0);
  row('CPU ms per request', a.cpuMsPerRequest, b?.cpuMsPerRequest, 3);
  const bad = (r) => (r ? Object.values(r.not200).reduce((n, x) => n + x, 0) + r.broken : undefined);
  if (bad(a) || bad(b)) row('answers that were not 200', bad(a), bad(b), 0);
}

const describe = (m) => `${m.meta.service} (\`${m.meta.command.join(' ')}\`, ${m.meta.recorded}, load average before ${m.meta.machine.loadBefore[0].toFixed(2)}, database ${m.meta.storage === 'ram' ? 'in memory' : 'on disk'}: a small commit takes ${Number(m.meta.commitMs).toFixed(m.meta.commitMs < 1 ? 3 : 1)} ms)`;
const text = [
  '# Old and new, measured the same way', '',
  `- old: ${describe(A)}`, `- new: ${describe(B)}`,
  `- database: ${A.meta.seed.perfumes} perfumes, seed ${A.meta.seed.seed}${A.meta.seed.sha256 === B.meta.seed.sha256 ? '' : ' (**NOT the same database in both**)'}`,
  `- each run: ${A.meta.warmupSeconds} s warm-up, ${A.meta.durationSeconds} s measured${A.meta.durationSeconds === B.meta.durationSeconds && A.meta.warmupSeconds === B.meta.warmupSeconds ? '' : ` (**the new was measured for ${B.meta.durationSeconds} s after ${B.meta.warmupSeconds} s**)`}`, '',
  ...(A.meta.storage === B.meta.storage ? [] : ['- **the two were measured on different storage: rows that write to the database cannot be compared**']), '',
  'Requests per second: above 1 is better. Everything else: below 1 is better.', '',
  '| | old | new | new / old |', '|---|---:|---:|---:|', ...rows, '',
].join('\n');
console.log(text);
if (args.out) fs.writeFileSync(String(args.out), text);
