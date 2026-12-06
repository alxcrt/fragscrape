#!/usr/bin/env node
/**
 * Compare two recordings of the same script (record.cjs, replay.cjs) and print every
 * difference: status, the headers that matter, bodies field by field, what was asked of the
 * sources after each request, how the service ended and what it left in the database.
 *
 *   mise exec node@22 -- node tools/e2e/diff.cjs out/old.json out/new.json
 *       [--images exact|pixels|shape]  exact: the same bytes (default). pixels: same format and size, and the
 *                                      16x16 thumbnails within --pixel-tolerance (default 12 of 255) per channel.
 *                                      shape: same format and size.
 *       [--ignore-upstream]            do not compare what was asked of the sources
 *       [--all-headers]                compare every header, not only the ones that matter
 *       [--accept FILE.json]           differences that are known and wanted: [{ scenario?, step?, request?, what?, old?, new?, why }]
 *                                      (* matches anything); they are listed apart and do not fail the comparison
 *       [--max 40]                     most differences printed per request (0: all)
 *
 * Exit status: 0 no difference, 1 differences, 2 the recordings cannot be compared.
 *
 * What is NOT compared as it stands, and why (the whole list; each use is counted in the summary):
 *
 *   timestamp      "timestamp" in a body is the moment of the answer. Checked instead: a time within that run.
 *   uptime         /health's uptime counts from the start. Checked instead: within 3 s of that run's own clock.
 *   moved times    The seeded database is moved to the moment of each run (lib/harness.cjs), so a stored time
 *                  ("asOf" of a price) differs by exactly what the runs' starts differ. Checked instead: the same
 *                  distance to the run's "now" (to the second), or both written during the run.
 *   moved days     The same for a day ("2026-12-06"): the same day, or the same distance in days to the run's.
 *   countdowns     "retryAfter" in a body, Retry-After, RateLimit-Reset and X-RateLimit-Reset say how long until
 *                  a moment, so they depend on when the request was sent. Checked instead: the same number, or
 *                  the same moment counted from the run's "now" (within 2 s), or the same moment counted from the
 *                  run's first request (within 2 s plus what the two runs' clocks have drifted apart by then).
 *   tags of JSON   The ETag the old service puts on a JSON answer is a hash of its text, which holds the
 *                  answer's "timestamp": no two are alike. Checked instead: both are weak tags of that form
 *                  (W/"length-hash"). The tags of images are the service's own and are compared as they are.
 *   how long       "at" and "ms" of a request, "readyMs": how long things took is measure.cjs's subject.
 *   the address    The service's own address is written {base} when recording (the port differs per run).
 *   headers        Date, Connection, Keep-Alive, Transfer-Encoding are not recorded; of the rest only those in
 *                  HEADERS below are compared unless --all-headers.
 */
const { parseArgs, readJson } = require('./lib/common.cjs');

const HEADERS = ['content-type', 'cache-control', 'etag', 'retry-after', 'ratelimit-limit', 'ratelimit-remaining', 'ratelimit-reset', 'ratelimit-policy', 'ratelimit',
  'x-ratelimit-limit', 'x-ratelimit-remaining', 'x-ratelimit-reset', 'www-authenticate', 'location', 'allow', 'vary', 'last-modified',
  'cross-origin-resource-policy', 'access-control-allow-origin', 'access-control-allow-headers', 'access-control-allow-methods'];
const COUNTDOWN_HEADERS = new Set(['retry-after', 'ratelimit-reset']);
const ISO_TIME = /^\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d(\.\d+)?Z$/;
const ISO_DAY = /^\d{4}-\d\d-\d\d$/;
const WEAK_TAG = /^W\/"[0-9a-f]+-[A-Za-z0-9+/=_-]+"$/;

const args = parseArgs();
if (args._.length !== 2) { console.error('usage: diff.cjs old.json new.json [--images exact|pixels|shape] [--ignore-upstream] [--all-headers] [--accept FILE] [--max N]'); process.exit(2); }
const [oldFile, newFile] = args._;
const A = readJson(oldFile), B = readJson(newFile);
const imageMode = String(args.images ?? 'exact');
const pixelTolerance = Number(args['pixel-tolerance'] ?? 12);
const maxPerStep = Number(args.max ?? 40);
const accepted = args.accept ? readJson(String(args.accept)) : [];
const glob = (pattern, text) => pattern === undefined || new RegExp(`^${String(pattern).split('*').map((s) => s.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')).join('.*')}$`).test(String(text));

if (A.meta.script?.sha256 !== B.meta.script?.sha256 && !args.force) {
  console.error(`the two recordings are of different scripts (${String(A.meta.script?.sha256).slice(0, 12)} and ${String(B.meta.script?.sha256).slice(0, 12)}): record both from the same requests.json (--force compares what they share)`);
  process.exit(2);
}

const masked = {};
const mask = (rule) => { masked[rule] = (masked[rule] ?? 0) + 1; };
const found = [];       // { scenario, step, request, what, old, new }
const show = (value) => { const text = value === undefined ? '(nothing)' : JSON.stringify(value); return text.length > 220 ? `${text.slice(0, 220)}… (${text.length} characters)` : text; };

/** The clocks of a request in both runs: ms from the run's "now" (the anchor) and from its first request. */
function clocks(sa, sb, stepA, stepB, drift) {
  const at = (s, step) => ({ fromAnchor: (s.startedAt + (step?.at ?? 0) - s.anchor) / 1000, fromFirst: ((step?.at ?? 0) - (s.steps?.[0]?.at ?? 0)) / 1000 });
  return { a: at(sa, stepA), b: at(sb, stepB), drift };
}

/** Two countdowns (seconds until a moment) agree: see the list at the top. */
function sameCountdown(a, b, clock) {
  if (a === b) return true;
  if (typeof a !== 'number' || typeof b !== 'number' || Number.isNaN(a) || Number.isNaN(b)) return false;
  mask('countdowns');
  if (Math.abs((a + clock.a.fromAnchor) - (b + clock.b.fromAnchor)) <= 2) return true;
  return Math.abs((a + clock.a.fromFirst) - (b + clock.b.fromFirst)) <= 2 + clock.drift;
}

function compareJson(a, b, path, ctx, out) {
  const key = path[path.length - 1];
  if (key === 'timestamp' && typeof a === 'string' && typeof b === 'string' && ISO_TIME.test(a) && ISO_TIME.test(b)) {
    mask('timestamp');
    for (const [side, value, s] of [['old', a, ctx.sa], ['new', b, ctx.sb]]) {
      const t = Date.parse(value);
      if (t < s.startedAt - 2000 || t > s.startedAt + (s.end?.at ?? 0) + 120000) out.push({ what: `body ${path.join('.')}`, note: `${side}: not a time within its run`, old: a, new: b });
    }
    return;
  }
  if (key === 'uptime' && path.length === 2 && a && b && typeof a === 'object' && typeof b === 'object' && typeof a.seconds === 'number' && typeof b.seconds === 'number') {
    mask('uptime');
    for (const [side, value, s, step] of [['old', a, ctx.sa, ctx.stepA], ['new', b, ctx.sb, ctx.stepB]]) {
      if (Math.abs(value.seconds - step.at / 1000) > 3 || !/^\d+h \d+m$/.test(String(value.readable))) out.push({ what: `body ${path.join('.')}`, note: `${side}: not the time since its start (${(step.at / 1000).toFixed(1)} s)`, old: a, new: b });
    }
    if (Object.keys(a).sort().join() !== Object.keys(b).sort().join()) out.push({ what: `body ${path.join('.')}`, old: a, new: b });
    return;
  }
  if (key === 'retryAfter' && typeof a === 'number' && typeof b === 'number') {
    if (!sameCountdown(a, b, ctx.clock)) out.push({ what: `body ${path.join('.')}`, note: 'not the same moment', old: a, new: b });
    return;
  }
  if (typeof a === 'string' && typeof b === 'string' && a !== b) {
    if (ISO_TIME.test(a) && ISO_TIME.test(b)) {
      const ra = Date.parse(a) - Math.floor(ctx.sa.anchor / 1000) * 1000, rb = Date.parse(b) - Math.floor(ctx.sb.anchor / 1000) * 1000;
      mask('moved times');
      if ((ra >= 0 && rb >= 0) || ra === rb) return;
      out.push({ what: `body ${path.join('.')}`, note: `${(ra / 1000).toFixed(0)} s and ${(rb / 1000).toFixed(0)} s from the run's now`, old: a, new: b });
      return;
    }
    if (ISO_DAY.test(a) && ISO_DAY.test(b)) {
      const day = (ms) => Math.floor(ms / 86400000);
      mask('moved days');
      if (day(Date.parse(a)) - day(ctx.sa.anchor) === day(Date.parse(b)) - day(ctx.sb.anchor)) return;
    }
  }
  if (a === b) return;
  if (a === null || b === null || typeof a !== 'object' || typeof b !== 'object' || Array.isArray(a) !== Array.isArray(b)) { out.push({ what: `body ${path.join('.')}`, old: a, new: b }); return; }
  if (Array.isArray(a)) {
    if (a.length !== b.length) out.push({ what: `body ${path.join('.')}.length`, old: a.length, new: b.length });
    for (let i = 0; i < Math.min(a.length, b.length); i++) compareJson(a[i], b[i], [...path, `[${i}]`], ctx, out);
    return;
  }
  for (const name of new Set([...Object.keys(a), ...Object.keys(b)])) {
    if (!(name in a)) out.push({ what: `body ${[...path, name].join('.')}`, note: 'only in the new', old: undefined, new: b[name] });
    else if (!(name in b)) out.push({ what: `body ${[...path, name].join('.')}`, note: 'only in the old', old: a[name], new: undefined });
    else compareJson(a[name], b[name], [...path, name], ctx, out);
  }
  // The order of fields is part of what a client sees when it reads the text
  const ka = Object.keys(a).join(), kb = Object.keys(b).join();
  if (ka !== kb && Object.keys(a).sort().join() === Object.keys(b).sort().join()) out.push({ what: `body ${path.join('.')} (order of fields)`, old: Object.keys(a), new: Object.keys(b) });
}

function compareBody(a, b, ctx, out) {
  if (!a || !b || a.kind !== b.kind) { out.push({ what: 'body', note: 'another kind of body', old: a && { ...a, thumb: undefined }, new: b && { ...b, thumb: undefined } }); return; }
  if (a.kind === 'json') return void compareJson(a.value, b.value, ['$'], ctx, out);
  if (a.kind === 'image') {
    for (const field of ['format', 'width', 'height', 'alpha', 'unreadable']) if (a[field] !== b[field]) out.push({ what: `image ${field}`, old: a[field], new: b[field] });
    if (imageMode === 'exact') {
      if (a.sha256 !== b.sha256) out.push({ what: 'image bytes', old: `${a.length} bytes, sha256 ${a.sha256.slice(0, 16)}…`, new: `${b.length} bytes, sha256 ${b.sha256.slice(0, 16)}…` });
    } else if (imageMode === 'pixels' && a.thumb && b.thumb) {
      const pa = Buffer.from(a.thumb, 'base64'), pb = Buffer.from(b.thumb, 'base64');
      let worst = 0;
      // Colour only where there is something to see: what lies under a clear pixel is nobody's business
      for (let i = 0; i < Math.min(pa.length, pb.length); i += 4) {
        worst = Math.max(worst, Math.abs(pa[i + 3] - pb[i + 3]));
        for (let c = 0; c < 3; c++) worst = Math.max(worst, Math.abs(pa[i + c] * pa[i + 3] - pb[i + c] * pb[i + 3]) / 255);
      }
      if (a.sha256 !== b.sha256) mask('image bytes (pixels compared)');
      if (pa.length !== pb.length || worst > pixelTolerance) out.push({ what: 'image pixels', note: `thumbnails differ by up to ${worst.toFixed(0)} of 255`, old: `${a.length} bytes`, new: `${b.length} bytes` });
    } else if (a.sha256 !== b.sha256) mask('image bytes (shape compared)');
    return;
  }
  if (a.kind === 'text' || a.kind === 'bytes') {
    if (a.text !== b.text || a.sha256 !== b.sha256 || a.length !== b.length) out.push({ what: 'body', old: a.text ?? `${a.length} ${a.kind === 'text' ? 'characters' : 'bytes'}, sha256 ${String(a.sha256).slice(0, 16)}…`, new: b.text ?? `${b.length} ${b.kind === 'text' ? 'characters' : 'bytes'}, sha256 ${String(b.sha256).slice(0, 16)}…` });
  }
}

function compareHeaders(a, b, ctx, out) {
  const names = args['all-headers'] ? [...new Set([...Object.keys(a), ...Object.keys(b)])].sort() : HEADERS;
  for (const name of names) {
    const va = a[name], vb = b[name];
    if (va === vb) continue;
    if (va !== undefined && vb !== undefined) {
      if (COUNTDOWN_HEADERS.has(name) && sameCountdown(Number(va), Number(vb), ctx.clock)) continue;
      // The moment the limit's window ends, as a time of day in seconds: a countdown once the request's own time is taken off
      if (name === 'x-ratelimit-reset' && sameCountdown(Number(va) - (ctx.sa.startedAt + ctx.stepA.at) / 1000, Number(vb) - (ctx.sb.startedAt + ctx.stepB.at) / 1000, ctx.clock)) continue;
      // The body's length follows the body's (masked) times
      if (name === 'content-length') continue;
      if (name === 'etag' && ctx.json && WEAK_TAG.test(va) && WEAK_TAG.test(vb)) { mask('tags of JSON answers'); continue; }
    }
    out.push({ what: `header ${name}`, old: va, new: vb });
  }
}

function compareAnswer(a, b, ctx, out, prefix = '') {
  const mine = [];
  if (a.status !== b.status) mine.push({ what: 'status', old: a.status, new: b.status });
  // (a HEAD has the headers of the JSON answer and no body)
  const json = (x) => x.body?.kind === 'json' || (x.body?.kind === 'empty' && String(x.headers?.['content-type'] ?? '').includes('json'));
  const jsonReplies = json(a) && json(b);
  compareHeaders(a.headers ?? {}, b.headers ?? {}, { ...ctx, json: jsonReplies }, mine);
  compareBody(a.body, b.body, ctx, mine);
  for (const d of mine) out.push({ ...d, what: prefix + d.what, jsonReplies, status: b.status });
}

function compareUpstream(a, b, where, out) {
  if (args['ignore-upstream'] || (a === undefined && b === undefined)) return;
  const line = (u) => `${u.view === 'eu' ? 'through the EU proxy: ' : ''}${u.host}${u.target} -> ${u.status}${u.rule ? ` (${u.rule})` : ''}`;
  const la = (a ?? []).map(line), lb = (b ?? []).map(line);
  const count = (list) => list.reduce((m, x) => m.set(x, (m.get(x) ?? 0) + 1), new Map());
  const ca = count(la), cb = count(lb);
  for (const x of new Set([...la, ...lb])) {
    const na = ca.get(x) ?? 0, nb = cb.get(x) ?? 0;
    if (na !== nb) out.push({ what: `asked of the sources ${where}`, note: x, old: `${na} time${na === 1 ? '' : 's'}`, new: `${nb} time${nb === 1 ? '' : 's'}` });
  }
}

let steps = 0, requests = 0;
const namesA = A.scenarios.map((s) => s.name), namesB = new Map(B.scenarios.map((s) => [s.name, s]));
for (const name of B.scenarios.map((s) => s.name)) if (!namesA.includes(name)) found.push({ scenario: name, what: 'scenario', old: undefined, new: 'recorded' });
for (const sa of A.scenarios) {
  const sb = namesB.get(sa.name);
  const add = (list, step, request) => { for (const d of list) found.push({ scenario: sa.name, step, request, ...d }); };
  if (!sb) { found.push({ scenario: sa.name, what: 'scenario', old: 'recorded', new: undefined }); continue; }
  if (sa.error || sb.error) add([{ what: 'the recording failed', old: sa.error, new: sb.error }]);
  if ((sa.violations ?? []).length || (sb.violations ?? []).length) add([{ what: 'attempts to leave the machine', old: sa.violations, new: sb.violations }]);
  const first = [];
  compareUpstream(sa.start?.upstream, sb.start?.upstream, 'at the start', first);
  add(first, 'start');
  let drift = 0;
  const count = Math.max(sa.steps?.length ?? 0, sb.steps?.length ?? 0);
  for (let i = 0; i < count; i++) {
    const a = sa.steps?.[i], b = sb.steps?.[i];
    const label = a ?? b;
    const request = label.method ? `${label.method} ${label.path}` : '';
    const stepName = `${label.index} "${label.name}"`;
    if (!a || !b || a.name !== b.name || a.path !== b.path) { add([{ what: 'request', note: 'not the same request in both recordings', old: a && `${a.method} ${a.path}`, new: b && `${b.method} ${b.path}` }], stepName, request); continue; }
    steps++;
    if (a.method) requests += a.runs ? a.runs.reduce((n, r) => n + r.to - r.from + 1, 0) : 1;
    drift = Math.max(drift, Math.abs((a.at - sa.steps[0].at) - (b.at - sb.steps[0].at)) / 1000);
    const ctx = { sa, sb, stepA: a, stepB: b, clock: clocks(sa, sb, a, b, drift) };
    const out = [];
    if (a.runs || b.runs) {
      const shape = (r) => (r ?? []).map((x) => `${x.from}-${x.to}: ${x.status}`).join(', ');
      if (shape(a.runs) !== shape(b.runs)) out.push({ what: 'statuses of the repeated request', old: shape(a.runs), new: shape(b.runs) });
      else {
        // Each of the repeated requests has its own moment: the last of 600 is seconds after the first
        const at = (k, which) => { const sA = { ...a, at: a.runs[k][which] ?? a.at }, sB = { ...b, at: b.runs[k][which] ?? b.at }; return { ...ctx, stepA: sA, stepB: sB, clock: clocks(sa, sb, sA, sB, drift + Math.abs((sA.at - a.at) - (sB.at - b.at)) / 1000) }; };
        a.runs.forEach((run, k) => { compareAnswer(run.first, b.runs[k].first, at(k, 'firstAt'), out, `request ${run.from}: `); if (run.to > run.from) compareAnswer(run.last, b.runs[k].last, at(k, 'lastAt'), out, `request ${run.to}: `); });
      }
    } else if (a.method) compareAnswer(a, b, ctx, out);
    compareUpstream(a.upstream, b.upstream, 'after this request', out);
    if (maxPerStep && out.length > maxPerStep) { const more = out.length - maxPerStep; out.length = maxPerStep; out.push({ what: `…and ${more} more differences in this answer (--max 0 prints all)` }); }
    add(out, stepName, request);
  }
  const last = [];
  compareUpstream(sa.end?.upstream, sb.end?.upstream, 'at the end', last);
  if (JSON.stringify(sa.end?.exit) !== JSON.stringify(sb.end?.exit)) last.push({ what: 'how the service ended (SIGTERM)', old: sa.end?.exit, new: sb.end?.exit });
  const rowsA = sa.end?.rows ?? {}, rowsB = sb.end?.rows ?? {};
  for (const table of new Set([...Object.keys(rowsA), ...Object.keys(rowsB)])) if (rowsA[table] !== rowsB[table]) last.push({ what: `rows left in the database: ${table}`, old: rowsA[table], new: rowsB[table] });
  add(last, 'end');
}
for (const [side, r] of [['old', A], ['new', B]]) {
  const leaks = [...(r.meta.leaks?.throughTheGate ?? []), ...(r.meta.leaks?.aroundTheGate ?? [])];
  if (leaks.length) found.push({ scenario: '(whole run)', what: `attempts to leave the machine in the ${side} recording`, old: side === 'old' ? leaks : undefined, new: side === 'new' ? leaks : undefined });
}

const matches = (rule, d) => glob(rule.scenario, d.scenario)
  && glob(rule.step, String(d.step ?? '').replace(/^\d+ "(.*)"$/, '$1'))
  && glob(rule.request, d.request)
  && glob(rule.what, d.what)
  && (rule.jsonReplies === undefined || rule.jsonReplies === d.jsonReplies)
  && (rule.status === undefined || rule.status === d.status)
  && ['old', 'new'].every((side) => !(side in rule)
    || (rule[side] === null ? d[side] === undefined : JSON.stringify(rule[side]) === JSON.stringify(d[side])));
const isAccepted = (d) => accepted.find((rule) => matches(rule, d));
const open = found.filter((d) => !isAccepted(d)), known = found.filter((d) => isAccepted(d));
const print = (list) => {
  let where = '';
  for (const d of list) {
    const here = `${d.scenario}${d.step ? ` / ${d.step}` : ''}${d.request ? `  ${d.request.length > 100 ? `${d.request.slice(0, 100)}…` : d.request}` : ''}`;
    if (here !== where) { console.log(`\n${here}`); where = here; }
    console.log(`  ${d.what}${d.note ? ` [${d.note}]` : ''}${'old' in d || 'new' in d ? `\n      old: ${show(d.old)}\n      new: ${show(d.new)}` : ''}`);
  }
};
console.log(`old: ${oldFile} (${A.meta.service}, recorded ${A.meta.recorded})\nnew: ${newFile} (${B.meta.service}, recorded ${B.meta.recorded})`);
print(open);
if (known.length) {
  console.log(`\n---- accepted differences (${args.accept}) ----`);
  print(known);
  for (const rule of accepted) if (!found.some((d) => matches(rule, d))) console.log(`\n(accepted but not found: ${JSON.stringify(rule)})`);
}
console.log(`\n${A.scenarios.length} scenarios, ${steps} script steps, ${requests} HTTP requests replayed: ${open.length} difference${open.length === 1 ? '' : 's'}${known.length ? `, ${known.length} accepted` : ''}.`);
const rules = Object.entries(masked);
console.log(rules.length ? `Not compared as it stands (see the top of diff.cjs): ${rules.map(([rule, n]) => `${rule} ${n}x`).join(', ')}.` : 'Nothing had to be left out of the comparison.');
process.exit(open.length ? 1 : 0);
