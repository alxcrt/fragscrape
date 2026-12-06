// Makes tests/golden/upstream/*.json: what the TypeScript's upstream.ts answers.
//
//   mise exec node@22 -- node tools/golden/upstream.cjs
//
// Nothing here reaches the network or starts a process: curl's start (execFile), the
// transport, the clock, the random mark, the log and the database (in memory) are all
// stand-ins.
const fs = require('fs');
const path = require('path');

const ORACLE = require('../e2e/lib/common.cjs').oraclePath();
const OUT = path.join(__dirname, '..', '..', 'tests', 'golden', 'upstream');

// The log writes files where it is loaded from: a silent one in its place
const loggerPath = require.resolve(`${ORACLE}/dist/utils/logger.js`);
const silent = { warn() {}, info() {}, error() {}, debug() {} };
require.cache[loggerPath] = { id: loggerPath, filename: loggerPath, loaded: true, exports: { __esModule: true, default: silent } };

const Database = require(`${ORACLE}/node_modules/better-sqlite3`);
const childProcess = require('child_process');
const crypto = require('crypto');

/** The mark every request's last line starts with here (randomBytes(8) as hex) */
const MARK = '0123456789abcdef';
crypto.randomBytes = (count) => Buffer.from(MARK, 'hex').subarray(0, count);

const mem = new Database(':memory:');
require(`${ORACLE}/dist/database/database.js`).default.db = mem;
require(`${ORACLE}/dist/catalog/catalog.js`).initCatalog();
const { Pace, Upstream, SourceBusyError, WayError, transport } = require(`${ORACLE}/dist/catalog/upstream.js`);
const curlGet = transport.get;

const realNow = Date.now;
let now = realNow();
Date.now = () => now;

/** A small seeded generator, so the files come out the same every time */
function seeded(seed) {
  let a = seed >>> 0;
  return () => {
    a = (a + 0x6d2b79f5) >>> 0;
    let t = a;
    t = Math.imul(t ^ (t >>> 15), t | 1);
    t ^= t + Math.imul(t ^ (t >>> 7), t | 61);
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}
const pick = (random, list) => list[Math.floor(random() * list.length)];
const write = (name, cases) => {
  fs.mkdirSync(OUT, { recursive: true });
  fs.writeFileSync(path.join(OUT, `${name}.json`), `${JSON.stringify(cases, null, 1)}\n`);
  console.log(`${name}: ${cases.length} cases`);
};
const forget = () => { mem.prepare('DELETE FROM upstream_requests').run(); mem.prepare('DELETE FROM upstream_state').run(); };

// ---------- what curl is started with, and what is read of how it ended ----------

async function curlCases() {
  const cases = [];
  const run = async (input, withStart = false) => {
    let started = null;
    childProcess.execFile = (command, args, options, done) => {
      started = { command, args, maxBuffer: options.maxBuffer, timeout: options.timeout };
      const { exit, stdout, stderr } = input.ended;
      done(exit === 0 ? null : Object.assign(new Error('Command failed'), { code: exit }), stdout, stderr);
    };
    let output;
    try {
      output = { answer: await curlGet(input.url, input.request) };
    } catch (err) {
      output = { error: { message: err.message, way: err instanceof WayError } };
    }
    // What curl was started with is the same for every way it may end: written once per request
    if (withStart) output.started = started;
    cases.push({ input, output });
  };

  // What it is started with
  const url = 'https://source.example/a?b=c&d=[1-3]';
  const requests = [
    {},
    { timeoutSeconds: 4 },
    { timeoutSeconds: 10 },
    { timeoutSeconds: 11 },
    { timeoutSeconds: 0 },
    { timeoutSeconds: 90 },
    { maxBytes: 48 * 1024 * 1024 },
    { maxBytes: 1 },
    { maxBytes: 1500000 },
    { proxy: 'http://100.64.0.9:13128' },
    { proxy: '' },
    { body: '' },
    { body: '{"q":"é \\" \n@file"}' },
    { headers: {} },
    { headers: { 'X-Key': 'k', Accept: 'application/json', 'Content-Type': 'application/json' } },
    { headers: { 'X-Empty': '' }, body: 'a=1&b=2', timeoutSeconds: 7, proxy: 'http://proxy.example:8080', maxBytes: 2 * 1024 * 1024 },
    // Not curl's business: the kept-open connection is chosen by transport.get, which this goes around
  ];
  for (const request of requests) await run({ url, request, ended: { exit: 0, stdout: `page\n${MARK} 200 000 `, stderr: '' } }, true);

  // What is read of its end
  const pages = ['', 'page', '<html>\n<body>é ü 香水 🧴</body>\n</html>', 'line\r\nline\r\n', '\n', '\n\n', `<html>\n200 000 \n</html>`, `x\n${MARK} 404 000 \ny`, 'ends in a break\n'];
  const lasts = [
    '200 000 ', '200 000', '200 200 ', '404 000 ', '301 000 https://source.example/b', '302 200 https://source.example/b?c=d%20e', '000 000 ', '000 403 ', '000 200 ',
    '302 000 /relative path with spaces', '200 000  ', '200 000 \r', '200 000 a b', '200 000 a\tb', '999 999 x',
    '200', '200 ', '2000 000 ', '20 000 ', '200 00 ', '200 0000 ', '200  000 ', ' 200 000 ', '200 000x', 'abc def ', '２００ 000 ', '',
  ];
  for (const page of pages) {
    for (const last of lasts) {
      for (const request of [{}, { proxy: 'http://100.64.0.9:13128' }]) {
        await run({ url, request, ended: { exit: 0, stdout: `${page}\n${MARK} ${last}`, stderr: '' } });
      }
    }
  }
  // curl's line is not there, or is not curl's
  const notCurls = [
    '', 'page', 'page\n', '<html>\n  <div class="x">', '<html>\n<div>404 000 ', 'x\n000  ', '<html>\n12 000 ', '<html>\n000 000 ', 'page\n200 403 ',
    'page\nfedcba9876543210 000 000 ', `page\n${MARK}`, `page\n${MARK} `, `page\n${MARK}200 000 `, `page\n ${MARK} 200 000 `, `page\n${MARK.toUpperCase()} 200 000 `,
    `page\n${MARK} 200 000 \nmore`, `page\n${MARK}  200 000 `,
  ];
  const exits = [0, 1, 2, 5, 7, 28, 35, 56, 63, 92, null, 'ERR_CHILD_PROCESS_STDIO_MAXBUFFER', 'ENOENT', 'EACCES', 'E2BIG'];
  const stderrs = [
    '', 'curl: (7) Failed to connect to source.example port 443 after 0 ms: Could not connect to server',
    'curl: (28) Connection timed out after 3002 milliseconds\n', '  curl: (56) CONNECT tunnel failed, response 403  \n\n',
    'Warning: something\ncurl: (35) Recv failure: Connection reset by peer', 'first\r\nsecond\r\n', '\n', ' \t ',
    `curl: (63) ${'Exceeded the maximum allowed file size '.repeat(8)}`, `curl: (6) Could not resolve host: ${'é'.repeat(200)}`, `${'🧴'.repeat(100)}`,
    'one\n\ntwo\n \n',
  ];
  for (const exit of exits) {
    for (const stdout of [...notCurls, `\n${MARK} 000 000 `, `\n${MARK} 000 403 `, `\n${MARK} 000 200 `, `part of a page\n${MARK} 200 200 `, `p\n${MARK} 502 503 https://source.example/x`]) {
      for (const request of [{}, { proxy: 'http://100.64.0.9:13128' }, { proxy: '' }]) {
        const stderr = exit === 0 ? '' : stderrs[cases.length % stderrs.length];
        await run({ url, request, ended: { exit, stdout, stderr } });
      }
    }
  }
  for (const stderr of stderrs) {
    for (const exit of [7, null, 'ENOENT']) {
      await run({ url, request: { proxy: 'http://100.64.0.9:13128' }, ended: { exit, stdout: `\n${MARK} 000 000 `, stderr } });
      await run({ url, request: {}, ended: { exit, stdout: '', stderr } });
    }
  }
  for (const maxBytes of [undefined, 1, 524287, 524288, 1048576, 1572863, 1572864, 3 * 1024 * 1024, 48 * 1024 * 1024, 100 * 1024 * 1024 + 7]) {
    await run({ url, request: maxBytes === undefined ? {} : { maxBytes }, ended: { exit: 'ERR_CHILD_PROCESS_STDIO_MAXBUFFER', stdout: '<html>\n<div class="card">', stderr: '' } });
  }
  write('curl', cases);
}

// ---------- the pace: budget windows and rests ----------

function paceCases() {
  const random = seeded(20261206);
  const cases = [];
  const windows = [10, 60, 600, 3600, 86400];
  const urgencies = ['waiting', 'background'];
  for (let n = 0; n < 400; n++) {
    forget();
    const budget = [];
    const count = Math.floor(random() * 4);
    for (let i = 0; i < count; i++) {
      const total = Math.floor(random() * 7);
      // Mostly a share of the total; now and then none of it, or more than it
      const share = random();
      const background = share < 0.1 ? 0 : share < 0.2 ? total + 1 : Math.floor(random() * (total + 1));
      budget.push([pick(random, windows), total, background]);
    }
    const start = 1796500000000 + Math.floor(random() * 1e9);
    now = start;
    const seconds = Math.floor(now / 1000);
    const requests = [];
    const made = Math.floor(random() * 14);
    for (let i = 0; i < made; i++) {
      const window = pick(random, windows);
      // At a window's edge, just inside, just outside, or anywhere in it; some of another source; some long ago
      const where = random();
      const ago = where < 0.2 ? window : where < 0.35 ? window - 1 : where < 0.45 ? window + 1 : where < 0.5 ? 2 * 86400 + pick(random, [-1, 0, 1]) : Math.floor(random() * window);
      requests.push([random() < 0.15 ? 'other' : 'p', seconds - ago]);
    }
    const state = [];
    if (random() < 0.5) state.push(['p:paused_until', String(now + pick(random, [-1000, -1, 0, 1, 999, 1000, 1001, 59999, 3600000]))]);
    if (random() < 0.4) state.push(['p:trouble', String(pick(random, [0, 1, 2, 3, 5, 30, 62, 63, 64, 70, 1000]))]);
    if (random() < 0.2) state.push(['other:paused_until', String(now + 60000)]);
    for (const [source, at] of requests) mem.prepare('INSERT INTO upstream_requests (source, at) VALUES (?, ?)').run(source, at);
    for (const [key, value] of state) mem.prepare('INSERT INTO upstream_state (key, value) VALUES (?, ?)').run(key, value);
    const pace = new Pace('p', budget);
    const steps = [];
    const results = [];
    const length = 3 + Math.floor(random() * 12);
    for (let i = 0; i < length; i++) {
      const what = random();
      let step;
      if (what < 0.22) step = { op: 'budgetLeft', urgency: pick(random, urgencies) };
      else if (what < 0.44) step = { op: 'freeIn', urgency: pick(random, urgencies) };
      else if (what < 0.52) step = { op: 'paused' };
      else if (what < 0.6) step = { op: 'pausedFor' };
      else if (what < 0.75) step = { op: 'spend' };
      else if (what < 0.83) step = { op: 'rest', cause: pick(random, ['trouble', 'other']), first: pick(random, [0, 1, 1000, 60000, 120000, 1800000]), longest: pick(random, [0, 1500, 180000, 1800000, 21600000]) };
      else if (what < 0.88) step = { op: 'over', cause: pick(random, ['trouble', 'other']) };
      else step = { op: 'tick', ms: pick(random, [1, 500, 999, 1000, 1001, 9000, 59000, 60000, 61000, 3600000]) };
      steps.push(step);
      if (step.op === 'budgetLeft') results.push(pace.budgetLeft(step.urgency));
      else if (step.op === 'freeIn') results.push(pace.freeIn(step.urgency));
      else if (step.op === 'paused') results.push(pace.paused());
      else if (step.op === 'pausedFor') results.push(pace.pausedFor());
      else if (step.op === 'spend') results.push(pace.spend() ?? null);
      else if (step.op === 'rest') results.push(pace.rest(step.cause, step.first, step.longest));
      else if (step.op === 'over') results.push(pace.over(step.cause) ?? null);
      else { now += step.ms; results.push(null); }
    }
    cases.push({
      input: { budget, now: start, requests, state, steps },
      output: {
        results,
        requests: mem.prepare('SELECT source, at FROM upstream_requests ORDER BY source, at, rowid').all().map((row) => [row.source, row.at]),
        state: mem.prepare('SELECT key, value FROM upstream_state ORDER BY key').all().map((row) => [row.key, row.value]),
      },
    });
  }
  write('pace', cases);
}

// ---------- which answers a source refuses with, when it has no rule of its own ----------

async function refusedCases() {
  const cases = [];
  const title = '<title>Just a moment';
  const filler = (units) => 'x'.repeat(units);
  const bodies = [
    '', 'page', '<html><head><title>Just a moment...</title></head><script src="/cdn-cgi/challenge-platform/h/b/orchestrate.js"></script></html>',
    '<html><head><title>Aventus by Creed</title></head><body>page<script src="/cdn-cgi/challenge-platform/scripts/jsd/main.js"></script></body></html>',
    '<TITLE>JUST A MOMENT</TITLE>', '<Title>just a Moment', '<title> \t\r\n   ﻿　Just a moment', '<title>\u0085Just a moment', '<title>​Just a moment',
    '<title>᠎Just a moment', '<title >Just a moment', '<title>Just  a moment', '<title>Just a moment', '<title>Juſt a moment', '<title>Just a momenT', '<title>Just a momen',
    '< title>Just a moment', '<title>Please wait: Just a moment', '<title lang="en">Just a moment', '<title></title><title>\nJust a moment', 'Just a moment',
    '<meta name="t" content="<title>Just a moment">',
    // Only the first 2000 characters are looked at, counted as JavaScript counts them
    filler(1980) + title, filler(1981) + title, filler(1979) + title, filler(2000) + title, filler(5000) + title,
    '🧴'.repeat(990) + title, '🧴'.repeat(990) + 'x' + title, '🧴'.repeat(989) + 'xx' + title, 'é'.repeat(1980) + title, 'é'.repeat(1981) + title,
    '香'.repeat(1980) + title, '香'.repeat(1981) + title, filler(1979) + '🧴' + title, filler(1978) + '🧴' + title,
    `<title>${' '.repeat(1970)}Just a moment`, `<title>${' '.repeat(1980)}Just a moment`, `<title>${' '.repeat(1981)}Just a moment`,
  ];
  const statuses = [200, 201, 204, 301, 302, 400, 401, 403, 404, 410, 429, 500, 502, 503, 0, 999];
  const source = new Upstream('refusals', 'https://source.example', { budget: [], gapMs: 0, pauseMs: 60000, maxPauseMs: 60000 });
  transport.noGap = true;
  const ask = async (status, body) => {
    forget();
    transport.get = async () => ({ status, body, redirect: '' });
    let output;
    try {
      const res = await source.get('https://source.example/a', 'waiting');
      output = { refused: false, status: res.status, paused: source.paused() };
    } catch (err) {
      if (!(err instanceof SourceBusyError)) throw err;
      output = { refused: true, paused: source.paused() };
    }
    cases.push({ input: { status, body }, output });
  };
  for (const body of bodies) await ask(200, body);
  for (const status of statuses) for (const body of ['', bodies[2]]) await ask(status, body);
  write('refused', cases);
}

// ---------- a page and its one redirect ----------

async function pageCases() {
  const cases = [];
  const origins = ['https://source.example', 'https://source.example:8443'];
  const targets = [
    '', '/new', 'new', './new', '../up', '../../up', '?q=1', '#part', '/new?a=b#c', '/a b', '/ä/ö?ü=香', '/%7Euser/%41', '/a/./b/../c', ' /spaced ', '/x\ny', '\t/tab',
    'https://source.example/abs', 'https://source.example:443/abs', 'https://source.example:8443/abs', 'HTTPS://SOURCE.EXAMPLE/Up', 'https://source.example', 'https://source.example./dot',
    '//source.example/pr', '//source.example:8443/pr', '//elsewhere.example/x', 'http://source.example/x', 'https://elsewhere.example/x', 'https://source.example.evil.example/',
    'https://user:pw@source.example/x', 'https://source.example@elsewhere.example/', 'https://elsewhere.example@source.example/x',
    'javascript:alert(1)', 'mailto:someone@source.example', 'data:text/html,x', 'ftp://source.example/x', 'file:///etc/passwd', 'about:blank',
    'http://[bad', 'https://', 'https://:443/', 'https://exa mple/', 'https://source.example:99999/', 'https://source.example:abc/',
    '\\\\elsewhere.example/x', '/\\elsewhere.example/x', '\\/elsewhere.example/x', 'https:\\\\source.example\\back', 'https:/source.example/one', 'https:source.example/none', 'https:new',
    '/', '/loop', '/same', 'x:y', ':', '?', '#', '..', '.', '/..', '%2e%2e/x', 'http:x',
    '/файл', 'https://xn--mnchen-3ya.example/', 'https://münchen.example/', '/a?b=c d', '/a#b c', '/a%zz',
  ];
  const urls = (origin) => [`${origin}/same`, `${origin}/dir/page.html?x=1#f`, `${origin}/dir/sub/`, `${origin}`];
  transport.noGap = true;
  for (const origin of origins) {
    const source = new Upstream('pages', origin, { budget: [], gapMs: 0, pauseMs: 60000, maxPauseMs: 60000, refused: () => false });
    const run = async (input) => {
      forget();
      const asked = [];
      transport.get = async (url) => {
        asked.push(url);
        const res = asked.length === 1 ? input.first : input.second;
        return { status: res.status, body: res.body ?? '', redirect: res.redirect ?? '' };
      };
      const followed = [];
      let output;
      try {
        const page = await source.page(input.url, 'waiting', (next) => { followed.push(next.href); return input.follow; });
        output = { page, asked, followed };
      } catch (err) {
        output = { error: err.message, asked, followed };
      }
      cases.push({ input, output });
    };
    for (const url of urls(origin)) {
      for (const redirect of targets) {
        await run({ origin, url, first: { status: 302, redirect }, second: { status: 200, body: 'arrived' }, follow: true });
      }
    }
    const url = `${origin}/old`;
    // Which answers are a redirect at all, and what the second answer may be
    for (const status of [200, 204, 299, 300, 301, 302, 303, 307, 308, 399, 400, 404, 500]) {
      await run({ origin, url, first: { status, body: 'first', redirect: '/new' }, second: { status: 200, body: 'second' }, follow: true });
      await run({ origin, url, first: { status: 301, redirect: '/new' }, second: { status, body: 'second', redirect: '/third' }, follow: true });
    }
    await run({ origin, url, first: { status: 301, redirect: '/new' }, second: { status: 200, body: 'second' }, follow: false });
    await run({ origin, url, first: { status: 301, redirect: 'https://elsewhere.example/' }, second: { status: 200 }, follow: false });
    await run({ origin, url: 'https://elsewhere.example/old', first: { status: 200 }, second: { status: 200 }, follow: true });
    await run({ origin, url: 'not an address', first: { status: 200 }, second: { status: 200 }, follow: true });
    await run({ origin, url: `${origin.replace('https', 'http')}/old`, first: { status: 200 }, second: { status: 200 }, follow: true });
    await run({ origin, url: `${origin.toUpperCase()}/Old`, first: { status: 200, body: 'first' }, second: { status: 200 }, follow: true });
  }
  write('page', cases);
}

(async () => {
  await curlCases();
  paceCases();
  await refusedCases();
  await pageCases();
  mem.close();
})().catch((err) => { console.error(err); process.exit(1); });
