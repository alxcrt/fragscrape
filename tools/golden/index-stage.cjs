'use strict';
// The stage that tools/golden/name_search.cjs and tools/golden/stats.cjs play their
// scenarios on: the TypeScript's name search and statistics (the oracle's dist/), with
// stand-ins for everything around them. src/catalog/index_stage_test.rs plays the same steps
// against the Rust, and the two outcomes are compared.
//
// Nothing here reaches the network: the transport, the log, the configuration, the clock
// and the database (in memory) are stand-ins.
//
// The clock stands still at T0 and moves only when a step moves it (`advance`, `wait`, a
// route's `delayMs`), so what is stored of a moment (a key's expiry, a pause's end, when
// counts were read) is the same number in every run, here and in Rust. SQLite's own
// `datetime('now')` is not the stand-in's: the age of a stored answer is set with SQL and
// told in whole hours.
//
// A scenario is { name, pages, steps }; playing it adds `output`:
// { steps: [what each step answered], asked: [every request], logged: [[level, message]], rows }.
//
// Steps ({ op, ... }):
//   serve { routes }        what is answered from here on. A route is { url, status, page | body, redirect, fail, delayMs }
//                           for a page, or { index: true, query?, status, hits | page | body, fail, delayMs } for the
//                           index (`query`: only the name search for that text). Anything else is "not found" (404).
//   sql { sql, params }     a statement on the database
//   spend { source, count, ago }   `count` requests of a source, made `ago` seconds ago
//   forget                  the requests made so far are forgotten (the pace is not what is asked about)
//   advance { seconds }     the clock moves on
//   wait { ms }             the clock moves on while what is under way goes on
//   settle                  what is under way goes on as far as it can
//   switch { off: [..] }    SECOND_SOURCE and NAME_SEARCH: which of them are "false" from here on
//   item { item }           a perfume in the catalog, as a listing gives it
//   search { text, urgency }, askIndex { questions, urgency }, refresh
//                           one call, waited for
//   together { calls }      several begun in a row ({ fn: 'search' | 'askIndex' | 'refresh' | 'spend', ... }), then all waited for
//   start { as, fn, ... }   one begun and left until `await { of }`
//   world, summary          what they answer
//   dump                    the rows

const path = require('node:path');

const ORACLE = require('../e2e/lib/common.cjs').oraclePath();
const ROOT = path.join(__dirname, '..', '..');
const INDEX = 'https://fgvi612dfz-dsn.algolia.net';
const QUERIES = `${INDEX}/1/indexes/*/queries`;
const SEARCH_PAGE = 'https://www.fragrantica.com/search/';
const FIRST = 'https://www.parfumo.com';

// ---------- the clock ----------

/** The moment every scenario starts at: 6 December 2026, noon (UTC). */
const T0 = Date.UTC(2026, 11, 6, 12, 0, 0);
const RealDate = Date;
/**
 * The time of day is `base + run`. `run` is the time that passed while something was waited
 * for (a `wait` step, a route's `delayMs`): the paused runtime's own clock in Rust. `base`
 * is where the clock was set (`advance` moves it, and waits for nothing).
 */
const clock = { base: T0, run: 0 };
const nowMs = () => clock.base + clock.run;
class StagedDate extends RealDate {
  constructor(...args) {
    if (args.length > 0) super(...args);
    else super(nowMs());
  }

  static now() {
    return nowMs();
  }
}
global.Date = StagedDate;
/** Seconds since 1970, by the stand-in clock. */
const now = () => Math.floor(nowMs() / 1000);
const realSleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
/** Wait for real while what is under way goes on; `ms` have passed then. */
async function pass(ms) {
  const due = clock.run + ms;
  await realSleep(ms);
  clock.run = Math.max(clock.run, due);
}

// ---------- the stand-ins ----------

function replace(file, exports) {
  const id = require.resolve(file);
  require.cache[id] = { id, filename: id, loaded: true, exports, children: [], paths: [] };
}
let logged = [];
const log = (level) => (message) => logged.push([level, String(message)]);
replace(`${ORACLE}/dist/utils/logger.js`, { __esModule: true, default: { error: log('error'), warn: log('warn'), info: log('info'), debug: () => {} } });
replace(`${ORACLE}/dist/config/config.js`, { __esModule: true, default: { scraper: { baseUrl: FIRST }, offers: { homeMarket: 'us', proxies: {} } } });

const Database = require(`${ORACLE}/node_modules/better-sqlite3`);
const mem = new Database(':memory:');
require(`${ORACLE}/dist/database/database.js`).default.db = mem;
const catalog = require(`${ORACLE}/dist/catalog/catalog.js`);
catalog.initCatalog();
const upstreamModule = require(`${ORACLE}/dist/catalog/upstream.js`);
const { transport, SourceBusyError } = upstreamModule;
// The sources' lines by name: the name search keeps its own to itself, and its pace is asked about
const ways = {};
upstreamModule.Upstream = class extends upstreamModule.Upstream {
  constructor(name, ...rest) {
    super(name, ...rest);
    ways[name] = this;
  }
};
const nameSearch = require(`${ORACLE}/dist/catalog/nameSearch.js`);
const stats = require(`${ORACLE}/dist/catalog/stats.js`);

// The collation of names (stats.ts sorts values of one count by name) is the default
// locale's: an English one in the service's image, and so it must be here
const locale = new Intl.Collator().resolvedOptions().locale;
if (!/^en\b/.test(locale)) throw new Error(`run with an English locale (LC_ALL=en_US.UTF-8), not ${locale}`);

const state = { asked: [], routes: [], pages: {} };

/** A request as the scenarios tell one: what was sent, the headers in their order. */
const sent = (url, request) => ({
  url,
  headers: request?.headers ? Object.entries(request.headers) : null,
  body: request?.body ?? null,
  timeoutSeconds: request?.timeoutSeconds ?? null,
  keptOpen: request?.keptOpen === true,
});

function routeFor(url, request) {
  if (!url.startsWith(`${INDEX}/`)) return state.routes.find((route) => route.url === url);
  let query;
  try { query = JSON.parse(request.body).requests[0].query; } catch { /* not a question */ }
  return state.routes.find((route) => route.index && (route.query === undefined || route.query === query));
}

/** The index's answer to a name search with these perfumes. */
const answer = (hits) => JSON.stringify({ results: [{ hits }] });

transport.noGap = true;
transport.get = async (url, request) => {
  state.asked.push(sent(url, request));
  const route = routeFor(url, request);
  if (route?.delayMs) await pass(route.delayMs);
  if (route?.fail) throw new Error(route.fail);
  const body = route?.body ?? (route?.page !== undefined ? state.pages[route.page] : route?.hits !== undefined ? answer(route.hits) : '');
  return { status: route?.status ?? 404, body, redirect: route?.redirect ?? '' };
};

const TABLES = ['catalog', 'image_meta', 'name_search', 'source_counts', 'upstream_requests', 'upstream_state'];
function reset() {
  for (const table of TABLES) mem.prepare(`DELETE FROM ${table}`).run();
  mem.prepare("DELETE FROM sqlite_sequence WHERE name = 'catalog'").run();
  delete process.env.SECOND_SOURCE;
  delete process.env.NAME_SEARCH;
  state.asked = [];
  state.routes = [];
  state.pages = {};
  logged = [];
  clock.base = T0;
  clock.run = 0;
}

const hours = (column) => `CASE WHEN ${column} IS NULL THEN NULL ELSE CAST(ROUND((julianday('now') - julianday(${column})) * 24) AS INTEGER) END`;
/** The same queries are in the Rust (src/catalog/index_stage_test.rs). */
const DUMP = {
  state: 'SELECT key, value FROM upstream_state ORDER BY key',
  searches: `SELECT query, hits, ${hours('fetched_at')} AS fetched FROM name_search ORDER BY query`,
  counts: 'SELECT source, data, fetched_at, tried_at FROM source_counts ORDER BY source',
  requests: 'SELECT source, at, COUNT(*) AS n FROM upstream_requests GROUP BY source, at ORDER BY source, at',
};
const dump = () => Object.fromEntries(Object.entries(DUMP).map(([name, sql]) => [name, mem.prepare(sql).all()]));

const settled = (promise) => promise.then(
  (value) => ({ value: value === undefined ? null : value }),
  (err) => (err instanceof SourceBusyError ? { busy: true } : { error: err.message }),
);
const tick = async (rounds = 40) => { for (let i = 0; i < rounds; i++) await new Promise((resolve) => setImmediate(resolve)); };
const failed = (work) => { try { return work(); } catch (err) { return { error: err.message }; } };

function spend({ source, count, ago = 0 }) {
  const made = mem.prepare('INSERT INTO upstream_requests (source, at) VALUES (?, ?)');
  for (let i = 0; i < count; i++) made.run(source, now() - ago);
}

/** Begin one of the functions that ask a source: at once, as its caller would. A promise of what it answers. */
function begin(call) {
  try {
    switch (call.fn) {
      case 'search': return settled(nameSearch.search(call.text, call.urgency));
      case 'askIndex': return settled(nameSearch.askIndex(call.questions, call.urgency));
      case 'refresh': return settled(stats.refresh());
      case 'spend': spend(call); return Promise.resolve(null);
      default: throw new Error(`no function ${call.fn}`);
    }
  } catch (err) {
    return Promise.resolve({ error: err.message });
  }
}

async function run(step, begun) {
  switch (step.op) {
    case 'serve': state.routes = step.routes; return null;
    case 'sql': mem.prepare(step.sql).run(...(step.params ?? [])); return null;
    case 'spend': spend(step); return null;
    case 'forget': mem.prepare('DELETE FROM upstream_requests').run(); return null;
    case 'advance': clock.base += step.seconds * 1000; await tick(); return null;
    case 'wait': await pass(step.ms); await tick(); return null;
    case 'settle': await tick(); return null;
    case 'switch':
      for (const name of ['SECOND_SOURCE', 'NAME_SEARCH']) {
        if (step.off.includes(name)) process.env[name] = 'false';
        else delete process.env[name];
      }
      return null;
    case 'item': return catalog.upsertItem(step.item);
    case 'search': case 'askIndex': case 'refresh': return begin({ ...step, fn: step.op });
    case 'together': return Promise.all(step.calls.map(begin));
    case 'start': begun[step.as] = begin(step); return null;
    case 'await': return begun[step.of];
    case 'world': return failed(() => stats.world());
    case 'summary': return failed(() => stats.summary());
    case 'dump': return dump();
    default: throw new Error(`no step ${step.op}`);
  }
}

/** Play the scenarios, one after the other, each from an empty database at T0. */
async function play(scenarios) {
  const out = [];
  for (const { name, pages, steps } of scenarios) {
    reset();
    state.pages = pages;
    const begun = {};
    const answers = [];
    for (const step of steps) {
      let answered;
      try {
        answered = await run(step, begun);
      } catch (err) {
        answered = { error: err.message };
      }
      answers.push(answered === undefined ? null : answered);
    }
    // Whatever was left running comes to its end
    await pass(150);
    await tick();
    out.push({ name, pages, steps, output: { steps: JSON.parse(JSON.stringify(answers)), asked: state.asked, logged, rows: dump() } });
  }
  reset();
  return out;
}

// ---------- what scenarios are made of ----------

/** A key as the search page carries one: base64 of some text and its expiry (seconds since 1970). */
const keyFor = (until, seed = 'a') => Buffer.from(`${seed.repeat(64)}validUntil=${until}`).toString('base64');
/** The search page with that key, among other long texts (the page of the Jest tests). */
const searchPage = (key, app = 'FGVI612DFZ') => `<html><script>
  let md5 = "45036c42ccf9bca9e70cc5b98c3efe4b"; let other = "${Buffer.from('x'.repeat(90)).toString('base64')}";
  let toAbby = "${key}"; window.fragranticaRuntime = {"algoliaAppId":"${app}","tinyApiKey":"7hgk"};
</script></html>`;

const DAY = 24 * 60 * 60;
const serve = (...routes) => ({ op: 'serve', routes });
const page = (url, name, more = {}) => ({ url, status: 200, page: name, ...more });
const index = (more = {}) => ({ index: true, status: 200, ...more });
const sql = (text, ...params) => ({ op: 'sql', sql: text, params });
/** What the name search keeps under `key`, set to `value`. */
const set = (key, value) => sql('INSERT OR REPLACE INTO upstream_state (key, value) VALUES (?, ?)', `search:${key}`, String(value));
/** A key good for twenty days, as if read `ago` seconds ago. */
const stored = (seed = 'a', ago = 0) => [set('key', keyFor(T0 / 1000 + 20 * DAY, seed)), set('key_until', T0 / 1000 + 20 * DAY), set('key_read_at', T0 / 1000 - ago)];
const search = (text, urgency = 'waiting') => ({ op: 'search', text, urgency });
const askIndex = (questions, urgency = 'background') => ({ op: 'askIndex', questions, urgency });
const together = (...calls) => ({ op: 'together', calls: calls.map(({ op, ...rest }) => ({ fn: op, ...rest })) });
const start = (as, one) => ({ ...one, fn: one.op, op: 'start', as });
const spent = (source, count, ago = 0) => ({ op: 'spend', source, count, ago });
const advance = (seconds) => ({ op: 'advance', seconds });
const op = (name, more = {}) => ({ op: name, ...more });

module.exports = {
  ORACLE, ROOT, INDEX, QUERIES, SEARCH_PAGE, FIRST, T0, DAY, clock, now, nowMs, pass, ways, mem, catalog, transport, nameSearch, stats, state, reset, play, dump, sent, tick,
  keyFor, searchPage, serve, page, index, sql, set, stored, search, askIndex, together, start, spent, advance, op, answer,
  logged: () => logged,
};
