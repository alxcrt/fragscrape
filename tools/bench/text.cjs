#!/usr/bin/env node
/**
 * Timings of the TypeScript's text part, on the inputs benches/text.rs times the Rust on.
 * Run: mise exec node@22 -- node tools/bench/text.cjs
 * Prints one line per case: name<TAB>ns per call.
 *
 * The inputs are made from a seed and the word lists of tools/bench/text-words.json, the
 * same way in both files (`CHECK` is a sum over all of them, and the same number there):
 * a catalog of 50,000 made-up perfumes, and 2,000 texts as a label or a shop writes one of
 * them. A call is one text normalised, one perfume scored, one list ranked, one search.
 */
const fs = require('node:fs');
const path = require('node:path');

const ORACLE = require('../e2e/lib/common.cjs').oraclePath();
const load = name => require(path.join(ORACLE, 'dist', name));
Object.assign(process.env, { NODE_ENV: 'test', LOG_LEVEL: 'error' });
const { normalizeText, tokenize } = load('catalog/normalize.js');
const { scoreDetail, rank } = load('catalog/matcher.js');
const catalog = load('catalog/catalog.js');

// --- the inputs (the same in benches/text.rs) ---
const WORDS = JSON.parse(fs.readFileSync(path.join(__dirname, 'text-words.json'), 'utf8'));
const SEED = 20261206, ROWS = 50_000, TEXTS = 2_000, CHECK = 2818554650;
/** mulberry32 */
function rng(seed) {
  let a = seed >>> 0;
  const next = () => {
    a = (a + 0x6d2b79f5) >>> 0;
    let t = a;
    t = Math.imul(t ^ (t >>> 15), t | 1);
    t ^= t + Math.imul(t ^ (t >>> 7), t | 61);
    return (t ^ (t >>> 14)) >>> 0;
  };
  const below = n => next() % n;
  return { below, pick: list => list[below(list.length)] };
}
const r = rng(SEED);
const rows = [];
for (let i = 0; i < ROWS; i++) {
  const brand = r.pick(WORDS.houses);
  const words = [];
  for (let n = 1 + r.below(3); n > 0; n--) words.push(r.pick(WORDS.names));
  const variant = r.below(2) === 0 ? r.pick(WORDS.variants) : null;
  rows.push({ brand, name: words.join(' '), variant, votes: r.below(100_000) });
}
const texts = [];
for (let i = 0; i < TEXTS; i++) {
  const row = rows[r.below(ROWS)];
  const text = `${row.brand} ${row.name} ${row.variant ?? ''} ${r.pick(WORDS.packaging)}`;
  texts.push(r.below(4) === 0 ? text.toUpperCase() : text);
}
/** What is typed into a search box: the start of a text in small letters, or its second word. */
const typed = texts.slice(0, 64).map((text, i) => (i % 2 ? [...text.toLowerCase()].slice(0, 4 + (i % 9)).join('') : text.split(' ')[1]));
let check = 2166136261;
const add = text => { for (const c of text) check = Math.imul(check ^ c.codePointAt(0), 16777619) >>> 0; };
for (const row of rows) { add(row.brand); add(row.name); add(row.variant ?? '-'); add(String(row.votes)); }
for (const text of [...texts, ...typed]) add(text);
if (check !== CHECK) throw new Error(`The inputs are not the ones benches/text.rs has: their sum is ${check}, not ${CHECK}`);

// --- the store, holding the same catalog ---
const mem = new (require(path.join(ORACLE, 'node_modules', 'better-sqlite3')))(':memory:');
load('database/database.js').default.getDb = () => mem;
catalog.initCatalog();
const insert = mem.prepare('INSERT INTO catalog (path, name, brand, variant, votes, search_text) VALUES (?, ?, ?, ?, ?, ?)');
mem.transaction(() => rows.forEach((row, i) => insert.run(`p/${i}`, row.name, row.brand, row.variant, row.votes, ` ${normalizeText(`${row.brand} ${row.name} ${row.variant ?? ''}`)} `)))();

// --- both files time the same work: what the calls answer on these inputs, as one number ---
const ANSWERS = 1135431897;
let answers = 0;
const count = found => { for (const r of found) answers += Math.round(r.score * 1e6) + r.row.votes; answers += found.length; };
for (let i = 0; i < 64; i++) {
  answers += catalog.candidates(texts[i], 300).length + catalog.candidates(typed[i], 300).length;
  count(rank(texts[i], catalog.candidates(texts[i], 300), 'match', 10));
  count(rank(typed[i], catalog.candidates(typed[i], 300), 'autocomplete', 10));
}
for (let i = 0; i < 8; i++) { count(rank(texts[i], rows, 'match', 10)); count(rank(typed[i], rows, 'autocomplete', 10)); }
if (answers !== ANSWERS) throw new Error(`The answers are not the ones benches/text.rs has: their sum is ${answers}, not ${ANSWERS}`);

// --- timing ---
let sink = 0;
/** Time `call(i)` for about `seconds`, after a warm-up of a fifth of that: ns per call. */
function time(name, call, seconds = 2) {
  const run = until => {
    let calls = 0;
    const start = process.hrtime.bigint();
    let now = start;
    while (now < until(start)) {
      for (let k = 0; k < 16; k++) sink += call(calls++);
      now = process.hrtime.bigint();
    }
    return Number(now - start) / calls;
  };
  run(start => start + BigInt(Math.round(seconds * 2e8)));
  console.log(`${name}\t${Math.round(run(start => start + BigInt(Math.round(seconds * 1e9))))}`);
}
/** The same for a call that takes long: one at a time. */
function timeSlow(name, call, seconds = 6) {
  call(0);
  let calls = 0;
  const start = process.hrtime.bigint();
  const end = start + BigInt(Math.round(seconds * 1e9));
  let now = start;
  while (now < end || calls < 5) { sink += call(calls++); now = process.hrtime.bigint(); }
  console.log(`${name}\t${Math.round(Number(now - start) / calls)}`);
}

time('normalize', i => normalizeText(texts[i % TEXTS]).length);
time('tokenize', i => tokenize(texts[i % TEXTS]).length);
time('score_match', i => scoreDetail(texts[i % 64], rows[(i * 7919) % ROWS], 'match').score);
time('score_autocomplete', i => scoreDetail(typed[i % 64], rows[(i * 7919) % ROWS], 'autocomplete').score);
timeSlow('rank_match_50k', i => rank(texts[i % 8], rows, 'match', 10).length);
timeSlow('rank_autocomplete_50k', i => rank(typed[i % 8], rows, 'autocomplete', 10).length);
time('candidates_label', i => catalog.candidates(texts[i % 64], 300).length, 4);
time('candidates_typed', i => catalog.candidates(typed[i % 64], 300).length, 4);
time('search_label', i => { const text = texts[i % 64]; return rank(text, catalog.candidates(text, 300), 'match', 10).length; }, 4);
time('search_typed', i => { const text = typed[i % 64]; return rank(text, catalog.candidates(text, 300), 'autocomplete', 10).length; }, 4);
if (!Number.isFinite(sink)) throw new Error('The calls answered nothing');
