#!/usr/bin/env node
/**
 * What the TypeScript's validation answers, for the Rust validator to answer the same
 * (src/api/validation.rs, src/api/middleware/validate.rs).
 *
 *   mise exec node@22 -- node tools/golden/validate.cjs
 *
 * Writes tests/golden/validate/routes.json (every route's own schemas, run through the
 * route's own `validate` middleware: a raw query string, path parameters or a JSON body in,
 * the values the handler is given or the refusal's message out) and
 * tests/golden/validate/faults.json (the schemas of tests/api/validate.test.ts and a few
 * more of each kind, with what `faults` says of an input).
 *
 * The routes are loaded for their schemas only: the service behind them is replaced by
 * nothing, and no handler runs. Nothing here reaches the network.
 */
const fs = require('fs');
const path = require('path');

const ORACLE = require('../e2e/lib/common.cjs').oraclePath();
const dist = (file) => path.join(ORACLE, 'dist', file);
const stub = (file, exports) => {
  const id = require.resolve(dist(file));
  require.cache[id] = { id, filename: id, loaded: true, exports };
};
const quiet = { error() {}, warn() {}, info() {}, debug() {} };
stub('utils/logger.js', { __esModule: true, default: quiet });
stub('catalog/service.js', {});
stub('catalog/stats.js', {});
stub('catalog/prices.js', {});
stub('catalog/imageVariant.js', {});

const { default: router } = require(dist('api/routes/simple.js'));
const { faults } = require(dist('api/middleware/validate.js'));
const qs = require(path.join(ORACLE, 'node_modules/qs'));
const { z } = require(path.join(ORACLE, 'node_modules/zod'));

/** The `validate` middleware of a route: the first of its handlers */
function validator(method, routePath) {
  const layer = router.stack.find((l) => l.route && l.route.path === routePath && l.route.methods[method]);
  if (!layer) throw new Error(`no route ${method} ${routePath}`);
  return layer.route.stack[0].handle;
}

/** What a route's validation makes of a request: the values in place of what was sent, or the refusal */
function ask(route, input) {
  const [method, routePath] = route.split(' ');
  const req = {
    // Express's own reading of a query string ("extended")
    query: qs.parse(input.query ?? '', { allowPrototypes: true }),
    body: input.body === undefined ? {} : input.body,
    params: input.params ?? {},
  };
  let output;
  validator(method.toLowerCase(), routePath)(req, {}, (err) => {
    if (err) output = { error: err.message, status: err.statusCode };
    else {
      output = { ok: {} };
      for (const part of ['query', 'body', 'params']) if (part in input) output.ok[part] = req[part];
    }
  });
  return output;
}

const long = (n, ch = 'x') => ch.repeat(n);
const enc = encodeURIComponent;
const cases = [];
const add = (route, ...inputs) => { for (const input of inputs) cases.push({ input: { route, ...input }, output: ask(route, input) }); };
const queries = (route, ...list) => add(route, ...list.map((query) => ({ query })));

// --- GET /api/autocomplete ---
queries('GET /autocomplete',
  'q=cre', 'q=cre&limit=8', 'q=cre&limit=1', 'q=cre&limit=50', 'q=cre&limit=51', 'q=cre&limit=0', 'q=cre&limit=-1', 'q=cre&limit=abc',
  'q=cre&limit=', 'q=cre&limit=8.9', 'q=cre&limit=%208', 'q=cre&limit=+8', 'q=cre&limit=%2B8', 'q=cre&limit=8abc', 'q=cre&limit=0x10', 'q=cre&limit=1e1',
  'q=cre&limit=00012', 'q=cre&limit=99999999999999999999', 'q=cre&limit=8&limit=9', 'q=cre&limit[]=8', 'q=cre&limit[a]=8',
  '', 'q=', 'q=%20%20', 'q=+', 'q=%C2%A0', 'q=%EF%BB%BF', 'q=%20cre%20', 'q=cre+ed', 'q=Cr%C3%A9ed', 'q=%E2%9C%93', 'q=%zz', 'q=100%', 'q=a%26b%3Dc',
  `q=${long(100)}`, `q=${long(101)}`, `q=%20${long(100)}%20`, `q=${enc('😀'.repeat(100))}`, `q=${enc('😀'.repeat(101))}`, `q=${enc('😀'.repeat(50))}`,
  'q=a&q=b', 'q[]=a', 'q[0]=a', 'q[x]=a', 'q[x][y]=a', 'q=a&q[x]=b', 'Q=cre', 'q=cre&other=1', 'q=cre&&limit=3', '&q=cre', 'q', 'q&limit=3', '=cre',
  'q=cre&brand=Creed', 'q=cre&brand=', 'q=cre&brand=%20', 'q=cre&brand=%20Tom%20Ford%20', `q=cre&brand=${long(100)}`, `q=cre&brand=${long(101)}`,
  'q=cre&brand=a&brand=b', 'q=cre&brand[x]=a', 'brand=Creed', 'limit=3', 'limit=abc', 'brand=&limit=abc', 'q=&brand=', 'q=&brand=&limit=99',
  `q=${long(101)}&brand=${long(101)}`, 'q=cre;limit=3', 'q=a=b', 'q==', 'limit=5&q=x&brand=y', 'q=%00', 'q=cre%0A', 'q=%E0%A4%A', 'q=%ff');

// --- GET /api/match ---
queries('GET /match',
  'text=Creed+Aventus', 'text=CREED%20AVENTUS%20eau%20de%20parfum%20100ml', 'text=x&limit=1', 'text=x&limit=10', 'text=x&limit=11', 'text=x&limit=0',
  'text=x&limit=', 'text=x&limit=five', '', 'text=', 'text=%20', `text=${long(500)}`, `text=${long(501)}`, `text=%20${long(500)}`, 'text=a&text=b',
  'text[]=a', 'limit=3', 'limit=30', 'text=%09tab%09', `text=${enc('𝒜'.repeat(500))}`, `text=${enc('𝒜'.repeat(501))}`);

// --- POST /api/match ---
const bodies = (route, ...list) => add(route, ...list.map((body) => ({ body })));
bodies('POST /match',
  { text: 'Creed Aventus' }, { text: '  Creed Aventus  ' }, { text: 'x', limit: 1 }, { text: 'x', limit: 10 }, { text: 'x', limit: 11 }, { text: 'x', limit: 0 },
  { text: 'x', limit: 1.5 }, { text: 'x', limit: '3' }, { text: 'x', limit: null }, { text: 'x', limit: -2 }, { text: 'x', limit: 1e20 }, { text: 'x', limit: -1e20 },
  { text: 'x', limit: 3.0 }, { text: 'x', limit: true }, { text: 'x', limit: [3] }, { text: 'x', limit: 0.5 }, { text: 'x', limit: 10.5 },
  { text: '' }, { text: '   ' }, { text: 5 }, { text: null }, { text: ['a'] }, { text: { a: 1 } }, { text: true }, { text: long(2000) }, { text: long(2001) },
  { text: ` ${long(2000)} ` }, { text: '😀'.repeat(2000) }, { text: '😀'.repeat(2001) }, { text: 'x', extra: 1 },
  { texts: ['Creed Aventus 100 ml', 'Creed Aventus'] }, { texts: [' a ', 'b'] }, { texts: [] }, { texts: ['a', ''] }, { texts: ['', ''] }, { texts: 'a' },
  { texts: [1, 2] }, { texts: ['a', 2, ''] }, { texts: [null] }, { texts: Array(20).fill('Creed Aventus') }, { texts: Array(21).fill('Creed Aventus') },
  { texts: Array(21).fill('') }, { texts: Array(22).fill(' ') }, { texts: ['a'], limit: 5 }, { texts: ['a'], limit: 0 }, { texts: ['a'], limit: 1.5 },
  { texts: ['a'], limit: 'x' }, { texts: [long(2001)] }, { texts: ['a', long(2001), ''] }, { texts: { 0: 'a' } }, { texts: null },
  {}, [], ['a'], { limit: 3 }, { limit: 0 }, { limit: 1.5 }, { limit: 'x' }, { other: 1 },
  { text: 'x', texts: ['a'] }, { text: '', texts: ['a'] }, { text: 'x', texts: [] }, { text: '', texts: [] }, { text: '', texts: ['', '', ''] },
  { text: '', limit: 0, texts: ['a'] }, { text: 5, texts: 5 }, { text: '', texts: 5 }, { text: 5, texts: [''] }, { text: '', texts: [''] },
  { text: '', texts: [''], limit: 0 }, { text: '', limit: 1.5 }, { text: 5, limit: 0 }, { text: '', texts: Array(21).fill('a') },
  { text: long(2001), texts: [long(2001), long(2001)] }, { text: 5, texts: ['a'], limit: 0 }, { text: '', limit: 0 }, { text: '', limit: 'x' },
  { texts: [''], limit: 0 }, { texts: [''], limit: 1.5 }, { texts: [5], limit: 0 });

// --- GET /api/perfumes?ids= ---
queries('GET /perfumes',
  'ids=1,2,3', 'ids=3,1,2', 'ids=1', 'ids=1,1,2,1', 'ids=007,7', 'ids=0', 'ids=', '', 'ids=1,', 'ids=,1', 'ids=1,,2', 'ids=1%2C2', 'ids=1, 2', 'ids=a', 'ids=1.5',
  'ids=-1', 'ids=1e3', 'ids=%201', 'ids=1%0A', 'ids=1&ids=2', 'ids[]=1', `ids=${Array.from({ length: 50 }, (_, i) => i + 1).join(',')}`,
  `ids=${Array.from({ length: 51 }, (_, i) => i + 1).join(',')}`, `ids=${Array(60).fill(7).join(',')}`, `ids=${Array.from({ length: 51 }, (_, i) => i % 50).join(',')}`,
  'ids=1&include=notes', 'ids=1&include=', 'ids=1&include=notes,notes', 'ids=1&include=%20notes%20,', 'ids=1&include=,,', 'ids=1&include=notes,prices',
  'ids=1&include=prices', 'ids=1&include=prices,notes,images', 'ids=1&include=Notes', 'ids=1&include=notes&include=notes', 'ids=1&include[]=notes',
  'include=notes', 'ids=x&include=prices', 'ids=1&include=%20', 'ids=1&include=a,,b', `ids=${Array.from({ length: 51 }, (_, i) => i + 1).join(',')}&include=prices`,
  'ids=4294967296,9007199254740991');

// --- GET /api/perfumes/:id ---
const ids = ['1', '12', '0', '-1', 'abc', '12abc', '1.9', ' 7', '+7', '007', '0x1A', '1e3', '', '9007199254740991', '٣', '12 ', 'NaN', 'Infinity', '1,2', '४२'];
add('GET /perfumes/:id', ...ids.map((id) => ({ params: { id } })));

// --- GET /api/perfumes/:id/prices ---
add('GET /perfumes/:id/prices',
  ...['', 'ml=100', 'ml=7.5', 'ml=0.5', 'ml=0.49', 'ml=2000', 'ml=2000.1', 'ml=0', 'ml=-3', 'ml=abc', 'ml=', 'ml=5000', 'ml=1e2', 'ml=0x64', 'ml=%20100%20',
    'ml=100ml', 'ml=1,5', 'ml=.5', 'ml=5.', 'ml=Infinity', 'ml=NaN', 'ml=+50', 'ml=0b11', 'ml=0o17', 'ml=1_000', 'ml=١٠٠', 'ml=100&ml=50', 'ml[]=100',
    'currency=EUR', 'currency=eur', 'currency=%20eur%20', 'currency=EURO', 'currency=E1', 'currency=', 'currency=XXX', 'currency=eu', 'currency=ÉUR',
    'currency=a&currency=b', 'currency[x]=EUR', 'market=us', 'market=US', 'market=%20Eu%20', 'market=asia', 'market=', 'market=e', 'market=us&market=eu',
    'market[]=us', 'ml=50&currency=eur&market=EU', 'ml=abc&currency=EURO&market=asia', 'currency=EURO&market=asia', 'market=asia&currency=EURO',
    'ml=100&other=1', 'currency=EURO&ml=abc'].map((query) => ({ query, params: { id: '12' } })),
  ...ids.map((id) => ({ query: '', params: { id } })),
  { query: 'ml=abc', params: { id: '0' } }, { query: 'currency=EURO', params: { id: 'abc' } }, { query: 'market=asia&ml=0', params: { id: '0' } });

// --- POST /api/prices ---
bodies('POST /prices',
  { items: [{ id: 12, ml: 100 }, { id: 5 }], currency: 'EUR' }, { items: [{ id: 1 }] }, { items: [{ id: 1 }], market: 'US' }, { items: [{ id: 1 }], market: ' Eu ' },
  { items: [{ id: 1 }], currency: ' eur ', market: 'us' }, {}, { items: [] }, { items: Array.from({ length: 50 }, (_, i) => ({ id: i + 1 })) },
  { items: Array.from({ length: 51 }, (_, i) => ({ id: i + 1 })) }, { items: [{ id: 'x' }] }, { items: [{ id: 1, ml: 0 }] }, { items: [{ id: 1 }], currency: 'euros' },
  { items: [{ id: 1 }], market: 'moon' }, { items: [{ id: 0 }] }, { items: [{ id: -1 }] }, { items: [{ id: 1.5 }] }, { items: [{ id: 1, ml: 0.5 }] },
  { items: [{ id: 1, ml: 0.49 }] }, { items: [{ id: 1, ml: 2000 }] }, { items: [{ id: 1, ml: 2000.5 }] }, { items: [{ id: 1, ml: '100' }] }, { items: [{ id: 1, ml: null }] },
  { items: [{}] }, { items: [1] }, { items: [null] }, { items: [[]] }, { items: 'x' }, { items: { id: 1 } }, { items: null },
  { items: [{ id: 1 }, { id: 'x' }, { id: 0, ml: 0 }, {}] }, { items: [{ id: 1, extra: true }], extra: 1 }, { items: [{ id: 1 }], currency: 5 },
  { items: [{ id: 1 }], currency: '' }, { items: [{ id: 1 }], currency: null }, { items: [{ id: 1 }], market: 5 }, { items: [{ id: 1 }], market: '' },
  { items: [], currency: 'euros', market: 'moon' }, { items: [{ id: 0 }], currency: 'E1', market: 'x' }, [], { items: [{ id: 9007199254740991 }] },
  { items: [{ id: 9007199254740992 }] }, { items: [{ id: 1e20 }] }, { items: [{ id: -1e20 }] }, { items: [{ id: 1, ml: -5 }] }, { items: [{ id: 0, ml: 5000 }] },
  { items: Array.from({ length: 51 }, () => ({ id: 0 })) }, { items: Array.from({ length: 51 }, () => ({ id: 'x' })) }, { items: [{ id: 7, ml: 30 }, { id: 7, ml: 50 }] });

// --- GET /api/brands/:name ---
add('GET /brands/:name',
  ...['Tom Ford', ' Creed ', '', '   ', long(100), long(101), ` ${long(100)} `, 'Maison Tahité', '😀'.repeat(100), '😀'.repeat(101)].map((name) => ({ query: '', params: { name } })),
  ...['page=1', 'page=2', 'page=500', 'page=501', 'page=0', 'page=', 'page=x', 'page=2.7', 'page=1&page=2', 'page[]=1'].map((query) => ({ query, params: { name: 'Creed' } })),
  { query: 'page=0', params: { name: '' } }, { query: 'page=x', params: { name: long(101) } });

// --- GET /api/rankings ---
queries('GET /rankings',
  'category=unisex', 'category=mens', 'category=womens', 'category=Mens', 'category=', '', 'category=kids', 'category=mens&category=womens', 'category[]=mens',
  'category=mens&page=2&limit=5', 'category=mens&page=100&limit=100', 'category=mens&page=101', 'category=mens&limit=101', 'category=mens&page=0', 'category=mens&limit=0',
  'category=mens&production=in-production', 'category=mens&production=discontinued', 'category=mens&production=all', 'category=mens&production=', 'category=mens&production=old',
  'category=mens&edition=regular', 'category=mens&edition=limited', 'category=mens&edition=collectors', 'category=mens&edition=all', 'category=mens&edition=rare',
  'category=mens&edition=', 'category=kids&production=old&edition=rare', 'production=old&edition=rare', 'category=kids&page=0', 'page=0', 'limit=x&page=y',
  'category=mens&production=all&production=all', 'category=mens&edition[]=all', 'category=%20mens', 'category=mens%20');

fs.mkdirSync(path.join(__dirname, '../../tests/golden/validate'), { recursive: true });
fs.writeFileSync(path.join(__dirname, '../../tests/golden/validate/routes.json'), `${JSON.stringify(cases, null, 1)}\n`);

// --- what is wrong with an input: the schemas of tests/api/validate.test.ts, and one more of each kind ---
const either = z.union([
  z.object({ text: z.string().min(1), limit: z.number().int().min(1).optional() }),
  z.object({ texts: z.array(z.string().min(1)).min(1).max(3), limit: z.number().int().min(1).optional() }),
]);
const schemas = {
  flat: z.object({ q: z.string().max(3), page: z.number() }),
  either,
  inner: z.object({ inner: either }),
  byKind: z.discriminatedUnion('kind', [z.object({ kind: z.literal('a') }), z.object({ kind: z.literal('b') })]),
  pair: z.object({ a: z.string(), b: z.number() }),
  numbers: z.object({ n: z.number().int().min(1).max(10), f: z.number().min(0.5).max(2000).optional(), p: z.number().int().positive() }),
  lists: z.object({ items: z.array(z.string().trim().min(1)).min(2).max(3), rows: z.array(z.object({ id: z.number().int().positive() })).max(2).optional() }),
  texts: z.object({ s: z.string().trim().min(2).max(4), e: z.enum(['a', 'b']), o: z.enum(['x', 'y']).optional().default('x'), one: z.enum(['only']).optional() }),
  three: z.union([z.object({ a: z.string().min(1) }), z.object({ b: z.string().min(1) }), z.object({ c: z.number().min(1), d: z.number().min(1) })]),
};
const inputs = {
  flat: [{ q: 'abcd', page: 'x' }, { q: 'abc', page: 1 }, { q: 'abcd', page: 1 }, {}, { q: 5 }, null, [], 'text', 5, true, { q: '😀😀😀', page: 0 }, { q: '😀😀😀😀', page: -1.5 }, { q: null, page: null }, { q: [], page: {} }],
  either: [{ text: 'x', limit: 1.5 }, { texts: ['a', 'b', 'c', 'd'] }, { texts: ['a', ''] }, { text: 5 }, { text: '', texts: ['', '', ''] }, { text: '', limit: 0, texts: ['a'] },
    {}, null, [], 'text', { text: 'x' }, { texts: ['a'] }, { text: '', texts: 5 }, { text: 5, texts: [''] }, { texts: [] }, { texts: ['', '', '', ''] }, { text: '' },
    { text: '', limit: 0 }, { limit: 0 }, { limit: 'x' }, { text: 'x', limit: 0 }, { texts: [5, ''] }, { text: '', texts: [] }, 7, { text: null, texts: null }],
  inner: [{ inner: { text: 'x', limit: 1.5 } }, { inner: { texts: ['a', 'b', 'c', 'd'] } }, { inner: {} }, {}, { inner: null }, { inner: 'x' }, { inner: { text: '' } }, null, { inner: { texts: ['a', ''] } }],
  byKind: [{ kind: 'c' }, { kind: 'a' }, {}, null, { kind: 5 }],
  pair: [{}, { a: 'x' }, { b: 1 }, { a: 1, b: 'x' }, { a: 'x', b: 1 }],
  numbers: [{ n: 1, p: 1 }, { n: 0, p: 0 }, { n: 11, p: -1 }, { n: 0.5, p: 0.5 }, { n: 10.5, p: 1, f: 0.4 }, { n: 5, p: 5, f: 2001 }, { n: 5, p: 5, f: '1' }, { n: '5', p: null },
    { n: 1e20, p: 1e20 }, { n: -1e20, p: -1e20 }, { n: 5, p: 5, f: null }, {}, { n: 9007199254740992, p: 9007199254740991 }, { n: -0, p: 1 }, { n: 1e-7, p: 1e21, f: 1e21 }],
  lists: [{ items: ['a', 'b'] }, { items: ['a'] }, { items: [] }, { items: ['a', 'b', 'c', 'd'] }, { items: ['', ' '] }, { items: ['', ' ', '', ''] }, { items: [' a ', 5] }, { items: [5] },
    { items: 'a' }, {}, { items: ['a', 'b'], rows: [{ id: 1 }, { id: 2 }] }, { items: ['a', 'b'], rows: [{ id: 0 }, { id: 2 }, { id: 3 }] }, { items: ['a', 'b'], rows: [{ id: 'x' }, {}, 5] },
    { items: ['a', 'b'], rows: [{ id: 0 }, { id: 0.5 }, { id: -1 }] }, { items: [''], rows: 5 }, { items: ['', ''], rows: [{ id: 0 }] }],
  texts: [{ s: 'ab', e: 'a' }, { s: ' a ', e: 'c' }, { s: 'abcde', e: 'b', o: 'y' }, { s: '  abcd  ', e: 'a', o: 'z' }, { s: 5, e: 5, o: 5 }, {}, { s: 'ab', e: 'a', o: null },
    { s: '😀', e: 'a' }, { s: '😀😀', e: 'a' }, { s: '😀😀😀😀', e: 'a' }, { s: '😀😀😀😀😀', e: 'a' }, { s: 'ab', e: 'a', one: 'only' }, { s: 'ab', e: 'a', one: 'other' }, { s: 'ab', e: 'A' }, { s: ' ab﻿', e: 'a' }],
  three: [{ a: 'x' }, { b: 'x' }, { c: 1, d: 1 }, {}, { a: '' }, { b: '' }, { c: 0, d: 0 }, { a: '', b: '' }, { a: '', c: 0, d: 0 }, { a: 5 }, { c: 0 }, { c: 0, d: 'x' }, { a: '', b: 5 },
    { a: '', b: '', c: 0, d: 0 }, { a: 5, b: 5, c: 'x', d: 'x' }, { a: 5, b: '' }, { d: 0 }],
};
const said = [];
for (const [schema, list] of Object.entries(inputs)) {
  for (const value of list) {
    const result = schemas[schema].safeParse(value);
    said.push({ input: { schema, value }, output: result.success ? { ok: result.data } : { faults: faults(result.error.issues, value) } });
  }
}
fs.writeFileSync(path.join(__dirname, '../../tests/golden/validate/faults.json'), `${JSON.stringify(said, null, 1)}\n`);
console.log(`${cases.length} route cases, ${said.length} fault cases`);
