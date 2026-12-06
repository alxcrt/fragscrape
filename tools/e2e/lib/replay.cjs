/**
 * Sending a script's requests one after another and writing down each answer: the status,
 * every header, and the body (JSON parsed; an image as its SHA-256, length, format, size and
 * a 16x16 thumbnail of its pixels; other text as it is when short, as a hash when long).
 *
 * Nothing is left out or changed here except the address of the service itself, which is
 * written as {base}: what may differ between two runs is decided in diff.cjs, where it can
 * be read in one place.
 */
const http = require('http');
const { API_KEY, sha256, sleep } = require('./common.cjs');

/** A key the service does not know (as made up as the right one). */
const WRONG_KEY = 'e2e-not-the-key-fedcba9876543210';

function headersOf(step, key) {
  const auth = step.auth ?? 'key';
  const headers = {};
  if (auth === 'key') headers['x-api-key'] = key;
  else if (auth === 'bearer') headers.authorization = `Bearer ${key}`;
  else if (auth === 'wrong') headers['x-api-key'] = WRONG_KEY;
  else if (auth === 'wrong-bearer') headers.authorization = `Bearer ${WRONG_KEY}`;
  else if (auth !== 'none') throw new Error(`unknown auth "${auth}" in step "${step.name}"`);
  return { ...headers, ...(step.headers ?? {}) };
}

/** {i} is the count of a repeated step (1..N), {i:hex6} the same as six hex digits. */
const fillPath = (target, i) => target.replace(/\{i:hex6\}/g, i.toString(16).padStart(6, '0')).replace(/\{i\}/g, String(i));

/** One request, with the path sent exactly as written (no "../" folded away). */
function send(base, { method, target, headers, body, timeoutMs = 120000 }) {
  return new Promise((resolve, reject) => {
    const url = new URL(base);
    const payload = body === undefined ? undefined : Buffer.from(body);
    const req = http.request({
      host: url.hostname, port: url.port, method, path: target, agent: false,
      headers: { ...headers, ...(payload ? { 'content-length': payload.length } : {}) },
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

const HOP_HEADERS = new Set(['date', 'connection', 'keep-alive', 'transfer-encoding']);

/** An answer as it is written into a recording. */
async function describe(res, { base, sharp }) {
  const local = (text) => String(text).split(base).join('{base}');
  const headers = {};
  for (const [name, value] of Object.entries(res.headers)) if (!HOP_HEADERS.has(name)) headers[name] = Array.isArray(value) ? value.map(local) : local(value);
  const type = String(res.headers['content-type'] ?? '').toLowerCase();
  const bytes = res.body;
  let body;
  if (bytes.length === 0) body = { kind: 'empty' };
  else if (type.startsWith('image/')) {
    body = { kind: 'image', sha256: sha256(bytes), length: bytes.length };
    try {
      const meta = await sharp(bytes).metadata();
      // heif is the container of AVIF
      Object.assign(body, { format: meta.format === 'heif' ? (meta.compression ?? 'heif') : meta.format, width: meta.width, height: meta.height, alpha: !!meta.hasAlpha });
      body.thumb = (await sharp(bytes).ensureAlpha().resize(16, 16, { fit: 'fill' }).raw().toBuffer()).toString('base64');
    } catch (err) { body.unreadable = String(err.message); }
  } else if (type.includes('json')) {
    const text = local(bytes.toString('utf8'));
    try { body = { kind: 'json', value: JSON.parse(text) }; } catch { body = { kind: 'text', text }; }
  } else if (type.startsWith('text/') || type.includes('xml') || type.includes('javascript')) {
    const text = local(bytes.toString('utf8'));
    body = text.length <= 2000 ? { kind: 'text', text } : { kind: 'text', sha256: sha256(text), length: text.length, start: text.slice(0, 120) };
  } else body = { kind: 'bytes', sha256: sha256(bytes), length: bytes.length };
  return { status: res.status, headers, body };
}

/**
 * Replay `steps` against `base`. `startedAt` is when the service was started (ms): each
 * answer carries how long after it the request was sent, which is what a countdown in an
 * answer ("retry in 1500 s") is measured against when two recordings are compared.
 *
 * hooks: rules(list) and gate({view, down}) pass a step's directive to the stand-in;
 * settle(step, status) is called after every request and resolves, once the sources are
 * quiet again, to the list of requests the stand-in answered since the last call (or
 * undefined).
 */
async function replaySteps({ base, steps, key = API_KEY, sharp, startedAt, hooks = {} }) {
  const out = [];
  let index = 0;
  const one = async (step, i) => {
    const target = step.times ? fillPath(step.path, i) : step.path;
    const body = step.json !== undefined ? JSON.stringify(step.json) : step.body;
    const headers = { ...(step.json !== undefined ? { 'content-type': 'application/json' } : {}), ...headersOf(step, key) };
    const sent = Date.now();
    const res = await send(base, { method: step.method, target, headers, body, timeoutMs: step.timeoutMs });
    return { target, at: sent - startedAt, ms: Date.now() - sent, answer: await describe(res, { base, sharp }) };
  };
  for (const step of steps) {
    if (step.stub !== undefined) { await hooks.rules?.(step.stub); continue; }
    if (step.gate !== undefined) { await hooks.gate?.(step.gate); continue; }
    if (step.sleepUntil !== undefined) {
      await sleep(Math.max(0, startedAt + step.sleepUntil * 1000 - Date.now()));
      out.push({ index: ++index, name: `(waited until ${step.sleepUntil} s after the start)`, at: Date.now() - startedAt, upstream: await hooks.settle?.(step) });
      continue;
    }
    const record = { index: ++index, name: step.name, method: step.method, path: step.path, auth: step.auth ?? 'key' };
    if (step.headers) record.requestHeaders = step.headers;
    if (step.json !== undefined) record.requestBody = step.json;
    else if (step.body !== undefined) record.requestBody = step.body;
    if (step.times) {
      // The same request N times without a pause: written down as runs of equal status, with the first and last answer of each
      record.times = step.times;
      record.runs = [];
      for (let i = 1; i <= step.times; i++) {
        const got = await one(step, i);
        if (i === 1) record.at = got.at;
        const run = record.runs[record.runs.length - 1];
        if (run && run.status === got.answer.status) Object.assign(run, { to: i, lastAt: got.at, last: got.answer });
        else record.runs.push({ from: i, to: i, status: got.answer.status, firstAt: got.at, lastAt: got.at, first: got.answer, last: got.answer });
      }
      record.ms = Date.now() - startedAt - record.at;
    } else {
      const got = await one(step, 0);
      Object.assign(record, { at: got.at, ms: got.ms, ...got.answer });
    }
    record.upstream = await hooks.settle?.(step, record.status ?? record.runs[record.runs.length - 1].status);
    out.push(record);
  }
  return out;
}

/** A request of the stand-in's log as it is written into a recording (no times: the order of a step's requests is by address). */
const upstreamEntry = (e) => ({ view: e.view, host: e.host, target: e.target, status: e.status, ...(e.rule ? { rule: e.rule } : {}), ...(e.error ? { error: e.error } : {}) });
const upstreamList = (entries) => entries.map(upstreamEntry)
  .map((e, i) => [`${e.host} ${e.target} ${e.view}`, i, e]).sort((a, b) => (a[0] < b[0] ? -1 : a[0] > b[0] ? 1 : a[1] - b[1])).map((x) => x[2]);

module.exports = { replaySteps, send, describe, upstreamList, WRONG_KEY };
