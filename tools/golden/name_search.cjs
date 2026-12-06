'use strict';
// Golden data for src/catalog/name_search.rs: what the TypeScript's nameSearch.ts answers.
//
//   mise exec node@22 -- node tools/golden/name_search.cjs
//
// Writes tests/golden/name_search/:
//
//   search_page.json   parseSearchPage over pages composed here: the application's name in
//                      every spelling, long texts of every length around the limits, keys
//                      with and without an expiry, the expiry at every place of a base64 group
//   hits.json          parseHits over answers composed here: every shape that is no answer,
//                      and every field at and beyond what is taken
//   queries.json       what the index is asked for a text (null: it is not asked), through
//                      `search` itself
//   ways.json          the index's pace: budget, pauses, gap, what counts as a refusal
//   scenarios.json     what `search` and `askIndex` do with requests, time and the store: the
//                      same steps are played against the TypeScript here and against Rust in
//                      the test (tools/golden/index-stage.cjs tells the steps)
//
// Left out on purpose, because the Rust answers them differently (the report PORTING.md asks
// for lists them): a year with a fraction, and JSON that only JavaScript reads (a number
// beyond a double, half a surrogate pair) where the value is one the reader takes or the
// name of a field beside those; in what is passed over they are here, and read alike.
//
// Reaches nothing but the oracle's dist/ and node_modules/. No page is downloaded: every
// page and answer is composed here from what the Jest tests and the code show of them.

const stage = require('./index-stage.cjs');
const corpus = require('./text-corpus.cjs');

const { nameSearch, mem, state, T0, DAY, QUERIES, SEARCH_PAGE, keyFor, searchPage, serve, page, index, sql, set, stored, search, askIndex, together, start, spent, advance, op } = stage;
const HOUR = 3600;
const NOW = T0 / 1000;
const write = (name, cases) => corpus.write('name_search', name, cases);
const b64 = (text) => Buffer.from(text, 'latin1').toString('base64');

// ---------- the search page ----------

function searchPages() {
  const cases = [];
  const add = (html) => cases.push({ input: html, output: nameSearch.parseSearchPage(html) });
  const app = '{"algoliaAppId":"FGVI612DFZ"}';
  const good = keyFor(NOW + 20 * DAY);

  // The pages of the Jest tests
  add(searchPage(keyFor(NOW + 5 * DAY)));
  add('<html>Perfumes Search</html>');
  add(searchPage(keyFor(NOW + HOUR), 'OTHERAPP01'));
  add('');

  // The application's name, in every spelling around the one that is taken
  const spaces = ['', ' ', '  ', '\t', '\n', '\r\n', ' ', ' ', ' ', '　', '﻿', ' ', ' ', '​', '᠎', '\u0085', '\v', '\f'];
  for (const before of spaces) for (const after of ['', ' ', before]) add(`"${good}" {"algoliaAppId"${before}:${after}"FGVI612DFZ"}`);
  for (const named of [
    '"algoliaAppId":"fgvi612dfz"', '"algoliaAppId":"FGVI612DFZX"', '"algoliaAppId":"XFGVI612DFZ"', '"algoliaAppId":\'FGVI612DFZ\'', '\'algoliaAppId\':"FGVI612DFZ"',
    'algoliaAppId:"FGVI612DFZ"', '"algoliaappid":"FGVI612DFZ"', '"algoliaAppId"="FGVI612DFZ"', '"algoliaAppId"::"FGVI612DFZ"', '"algoliaAppId":"FGVI612DFZ', '"algoliaAppId":""',
    'x"algoliaAppId":"FGVI612DFZ"x', '"algoliaAppId":"OTHER" "algoliaAppId":"FGVI612DFZ"', '"algoliaAppId" : "FGVI612DFZ" "algoliaAppId":"OTHER"', '"algoliaAppId":\n\n\t "FGVI612DFZ"',
  ]) add(`<script>let k = "${good}"; let r = {${named}};</script>`);
  // The key before and after the name, and with nothing else on the page
  add(`${app}"${good}"`);
  add(`"${good}"${app}`);
  add(`"${good}"`);
  add(app);

  // Long texts of every length around the limits, with and without an expiry
  const expiry = `validUntil=${NOW + 20 * DAY}`;
  for (const length of [1, 20, 58, 59, 60, 61, 62, 63, 64, 100, 599, 600, 601, 602, 603, 604, 700, 2000]) {
    for (const padding of ['', '=', '==', '===']) {
      // As many letters as `length`, the expiry at their start (so that every length holds it whole when it is long enough)
      const text = b64(`${expiry}${'k'.repeat(1500)}`).slice(0, Math.max(0, length - padding.length)) + padding;
      add(`${app} "${text}"`);
    }
  }
  // The expiry at every place of a group of four letters, and at the very end of the text
  for (let lead = 44; lead < 52; lead++) {
    for (const tail of ['', 'x', 'xy', 'xyz']) {
      const text = b64(`${'a'.repeat(lead)}${expiry}${tail}`);
      add(`${app} "${text}"`);
      // ...and with the padding left off, or more of it than there should be
      add(`${app} "${text.replace(/=+$/, '')}"`);
      add(`${app} "${text.replace(/=+$/, '')}=="`);
    }
  }
  // An expiry of every length, and what stands around it
  for (const digits of ['', '1', '12345678', '123456789', '1796558400', '17965584000', '179655840001', '1796558400123456', '0000000000', '9'.repeat(11)]) {
    for (const after of ['', '&x=1', 'abc', ' ', '.5']) add(`${app} "${b64(`${'a'.repeat(64)}validUntil=${digits}${after}`)}"`);
  }
  for (const said of [
    'validuntil=1796558400', 'VALIDUNTIL=1796558400', 'validUntil:1796558400', 'validUntil =1796558400', 'validUntil= 1796558400', 'xvalidUntil=1796558400', 'validUntil=17965x58400',
    'validUntil=12345678&validUntil=1796558400', 'validUntil=1796558400&validUntil=1896558400', 'validUntil=²796558400', 'validUntil=-1796558400', 'validUntil=+1796558400',
    'restrictIndices=fragrantica_perfumes&validUntil=1796558400', 'éÿ\u0080validUntil=1796558400ÿ', 'validUntil=1796558400\u0000', 'validUntil=179655840\n0',
  ]) add(`${app} "${b64(`${'a'.repeat(64)}${said}`)}"`);

  // Several long texts: the first that carries an expiry is the key
  const other = b64('x'.repeat(90));
  const md5 = '45036c42ccf9bca9e70cc5b98c3efe4b';
  const later = keyFor(NOW + 30 * DAY, 'b');
  const tooLong = b64(`${expiry}${'k'.repeat(600)}`);
  add(`${app} "${other}" "${md5}" "${good}" "${later}"`);
  add(`${app} "${later}" "${good}"`);
  add(`${app} "${tooLong}" "${good}"`);
  add(`${app} "${tooLong}"`);
  add(`${app} "${other}" "${other}"`);
  add(`${app} '${good}'`);
  add(`${app} "${good}`);
  add(`${app} ${good}"`);
  add(`${app} "${good} "`);
  add(`${app} " ${good}"`);
  add(`${app} "${good.slice(0, 40)}-${good.slice(40)}"`);
  add(`${app} "${good.slice(0, 40)}_${good.slice(40)}"`);
  add(`${app} "${good.slice(0, 70)}\n${good.slice(70)}"`);
  add(`${app} "short"${good}"`);
  add(`${app} "${other}"${good}"`);
  add(`${app} "${other}""${good}"`);
  add(`${app} ""${good}""`);
  add(`${app} "${good}=${good}"`);
  add(`${app} "${good.replace(/=+$/, '')}=${good}"`);
  add(`${app} "é${good}"`);
  add(`${app} "${good}" "${good}"`);

  // Made up from a seed: a page of several texts, each of them one of the kinds above
  const r = corpus.rng(20261206);
  const letters = 'ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/';
  const any = (length) => Array.from({ length }, () => r.pick([...letters])).join('');
  for (let i = 0; i < 400; i++) {
    const parts = [];
    for (let n = r.below(5); n >= 0; n--) {
      const kind = r.below(8);
      if (kind === 0) parts.push(`"${any(40 + r.below(40))}"`);
      else if (kind === 1) parts.push(`"${any(590 + r.below(20))}${r.pick(['', '=', '=='])}"`);
      else if (kind === 2) parts.push(`"${b64(`${any(r.below(70))}validUntil=${String(r.next()).padStart(8 + r.below(5), '1')}${any(r.below(30))}`)}"`);
      else if (kind === 3) parts.push(`"${b64(Array.from({ length: 40 + r.below(80) }, () => String.fromCharCode(r.below(256))).join(''))}"`);
      else if (kind === 4) parts.push(`"${keyFor(NOW + r.below(60) * DAY, r.pick([...'abcxyz']))}${r.pick(['', '', '=', '=='])}"`);
      else if (kind === 5) parts.push(r.pick(['{"algoliaAppId":"FGVI612DFZ"}', '{"algoliaAppId" : "FGVI612DFZ"}', '{"algoliaAppId":"OTHER"}', '<p>', '\n']));
      else if (kind === 6) parts.push(`"${any(60 + r.below(10))}${r.pick(['', '=', '==', '===', '"', ' '])}"`);
      else parts.push(`let x = ${r.below(1000)};`);
    }
    if (r.chance(3, 4)) parts.splice(r.below(parts.length + 1), 0, app);
    add(parts.join(r.pick([' ', '', '\n', ';'])));
  }
  return cases;
}

// ---------- answers ----------

const loren = { naslov: 'Loren', dizajner: 'Al Ambra', godina: 2024, id: 91360, slug: 'Al-Ambra/Loren', spol: 'unisex' };

function answers() {
  const cases = [];
  const add = (body) => cases.push({ input: body, output: nameSearch.parseHits(body) });
  const answer = (hits) => JSON.stringify({ results: [{ hits }] });
  const one = (changed) => add(answer([{ ...loren, ...changed }]));

  // The answers of the Jest tests
  add(answer([loren, { naslov: 'No House' }, { naslov: 5, dizajner: 'X' }, { naslov: ' Lorena ', dizajner: 'Amzan', godina: '2025' }]));
  add(answer([{ ...loren, slug: '../../etc/passwd', id: 12.5, spol: 'robots' }, { ...loren, slug: 'Al-Ambra/Loren?x=1', id: '91360' }]));
  add(answer([null, 7, loren]));
  add(answer([]));
  add('<html>error</html>');
  add('{"results":[]}');
  add('{"message":"indexName is not valid"}');

  // What is no answer
  for (const body of [
    '', ' ', 'null', 'true', '0', '"results"', '[]', '{}', '[{"hits":[]}]', '{"results":null}', '{"results":{}}', '{"results":5}', '{"results":true}', '{"results":"x"}',
    '{"results":[null]}', '{"results":[5]}', '{"results":["abc"]}', '{"results":[[]]}', '{"results":[[{"hits":[]}]]}', '{"results":[{}]}', '{"results":[{"hits":null}]}',
    '{"results":[{"hits":{}}]}', '{"results":[{"hits":"abc"}]}', '{"results":[{"hits":5}]}', '{"results":[{"hits":{"0":{"naslov":"A","dizajner":"B"},"length":1}}]}',
    '{"results":[{"Hits":[]}]}', '{"Results":[{"hits":[]}]}', '{"results":[{"hits":[]}', '{"results":[{"hits":[]}]} x', '﻿{"results":[{"hits":[]}]}', '{"results":[{"hits":[],}]}',
    "{'results':[{'hits':[]}]}", '{"results":[{"hits":[NaN]}]}', '{"results":[{"hits":[undefined]}]}', '{"results":[{"hits":[01]}]}', '{"results":[{"hits":[.5]}]}',
    '{"results":[{"hits":[1.]}]}', '{"results":[{"hits":[+1]}]}', '{"results":[{"hits":["\t"]}]}', '{"results":[{"hits":["\\x41"]}]}', '// a comment\n{"results":[{"hits":[]}]}',
  ]) add(body);
  // What is one all the same
  for (const body of [
    '{"results":[{"hits":[]}]}', ' \t\r\n{ "results" : [ { "hits" : [ ] } ] } \n', '{"results":[{"hits":[]},{"hits":[{"naslov":"A","dizajner":"B"}]}]}',
    '{"results":[{"hits":[{"naslov":"A","dizajner":"B"}]},null,5]}', '{"results":{"0":{"hits":[{"naslov":"A","dizajner":"B"}]}}}', '{"results":{"1":{"hits":[]}}}',
    '{"results":[{"hits":[]}],"results":[{"hits":[{"naslov":"A","dizajner":"B"}]}]}', '{"results":[{"hits":[{"naslov":"A","dizajner":"B"}],"hits":[]}]}',
    '{"results":[{"hits":[{"naslov":"A","naslov":"Z","dizajner":"B"}]}]}', '{"__proto__":{"results":[{"hits":[]}]}}', '{"results":[{"__proto__":{"hits":[]}}]}',
    '{"results":[{"hits":[{"__proto__":{"naslov":"A","dizajner":"B"}}]}]}', '{"results":[{"hits":[{"naslov":"\\u004c\\u00f3ren \\ud83d\\ude00","dizajner":"\\"B\\"\\/\\\\"}]}]}',
    '{"results":[{"hits":[[],{},"x",1.5,true,false,null,[{"naslov":"A","dizajner":"B"}],{"naslov":"A","dizajner":"B"}]}]}',
    '{"results":[{"hits":[{"naslov":"A","dizajner":"B","godina":2.024e3,"id":9.136e4}]}]}', '{"results":[{"hits":[{"naslov":"A","dizajner":"B","godina":2024.0,"id":91360.0}]}]}',
    '{"results":[{"hits":[{"naslov":"A","dizajner":"B","godina":20240E-1,"id":-0}]}]}', '{"results":[{"hits":[{"naslov":"A","dizajner":"B","godina":1e30,"id":1E+3}]},{"x":1}]}',
  ]) add(body);

  // A name written twice holds what was written last, of whatever kind either is
  for (const body of [
    '{"results":5,"results":[{"hits":[{"naslov":"A","dizajner":"B"}]}]}', '{"results":[{"hits":[{"naslov":"A","dizajner":"B"}]}],"results":5}',
    '{"results":[{"hits":[{"naslov":"A","dizajner":"B"}]}],"results":null}', '{"results":[{"hits":5,"hits":[{"naslov":"A","dizajner":"B"}]}]}',
    '{"results":[{"hits":[{"naslov":"A","dizajner":"B"}],"hits":{}}]}', '{"results":{"0":5,"0":{"hits":[{"naslov":"A","dizajner":"B"}]}}}',
    '{"results":{"0":{"hits":[{"naslov":"A","dizajner":"B"}]},"0":[]}}', '{"results":{"0":{"hits":[{"naslov":"A","dizajner":"B"}]},"00":5,"0.0":5," 0":5}}',
    '{"results":{"00":{"hits":[]}}}', '{"results":[{"hits":[{"naslov":5,"naslov":"A","dizajner":"B"}]}]}', '{"results":[{"hits":[{"naslov":"A","naslov":5,"dizajner":"B"}]}]}',
    '{"results":[{"hits":[{"naslov":"A","dizajner":"B","godina":"x","godina":2024,"id":7,"id":null,"slug":"A/B","slug":["A/B"],"spol":5,"spol":"male"}]}]}',
    '{"results":[{"hits":[{"naslov":"A","dizajner":"B","godina":2024,"godina":"2025","id":null,"id":7,"slug":5,"slug":"A/B","spol":"male","spol":"x"}]}]}',
  ]) add(body);
  // Names of fields are taken to the letter, once their escapes are read
  for (const body of [
    '{"results":[{"hits":[{"n\\u0061slov":"A","dizajner":"B","Godina":2024,"id ":5," id":6,"\\u0069d":7}]}]}', '{"\\u0072esults":[{"h\\u0069ts":[{"naslov":"A","dizajner":"B"}]}]}',
    '{"results":{"\\u0030":{"hits":[{"naslov":"A","dizajner":"B"}]}}}', '{"results ":[{"hits":[]}]}', '{"results":[{" hits":[]}]}',
  ]) add(body);
  // What is passed over may be anything, as long as it is JSON
  const passed = (over) => `{"results":[{"hits":[{"naslov":"A","dizajner":"B","x":${over}}]}]}`;
  for (const over of [
    '[[[[{"a":{"b":[1,2,{"c":null}]}}]]]]', '{"hits":[{"naslov":"Q","dizajner":"R"}],"results":[]}', '"\\u00e9\\n\\t\\"\\\\\\/\\b\\f\\r"', '-0.0e-0', '1E+2', '1e5', '0', '-0', '123456789012345678901234567890',
    '0.000000000000000000000000000000000000001', '1e999', '-1e999', '1e-999', '"\\ud800"', '"\\udc00\\ud800"', '"\\ud83d\\ude00"', 'true', 'false', 'null', '""', '[]', '{}',
    // ... and nothing that is not
    '01', '1.', '.5', '+1', '-', '1e', '1e+', '0x10', 'tru', 'nul', 'True', 'undefined', 'NaN', 'Infinity', '"\\q"', '"\\u12"', '"\\u12g4"', '"a\nb"', '"a\tb"', '"', "'a'", '[1,]', '[,1]', '[1 2]',
    '{"a":1,}', '{,"a":1}', '{"a" 1}', '{a:1}', '{5:1}', '{"a":1 "b":2}', '{"a"}', '[', '{', '[}', '{]', '',
  ]) add(passed(over));
  add('{"x":[[[[{"a":{"b":[1,2,{"c":null}]}}]]]],"results":[{"y":{"hits":[5]},"hits":[{"naslov":"A","dizajner":"B","z":[{"naslov":"Q"}],"ingredients":{"EN":["a","b"]}}],"nbHits":1},{"hits":7}],"w":"\\u00e9"}');
  add('{"results":[{"hits":[{"naslov":"A","dizajner":"B"}]},{"hits":[5');
  add('{"results":[{"hits":[{"naslov":"A","dizajner":"B"}]}],"x":tru}');
  add('{"results":[{"hits":[{"naslov":"A","dizajner":"B"}]}]}{}');
  add('{"results":[{"hits":[{"naslov":"A","dizajner":"B"}]}]},');

  // Names and houses
  const space = ['', ' ', '  ', '\t', '\n', ' ', '﻿', ' ', '　', ' ', '​', '᠎', '\u0085'];
  for (const around of space) {
    one({ naslov: `${around}Loren${around}`, dizajner: `${around}Al Ambra${around}` });
    one({ naslov: around });
    one({ dizajner: around });
  }
  for (const length of [0, 1, 79, 80, 81, 119, 120, 121, 122, 200]) {
    one({ naslov: 'n'.repeat(length) });
    one({ dizajner: 'h'.repeat(length) });
    // Counted as JavaScript counts: a character outside the basic plane is two
    one({ naslov: '\u{1f600}'.repeat(Math.floor(length / 2)) + 'n'.repeat(length % 2) });
    one({ dizajner: `\u{10437}${'h'.repeat(Math.max(0, length - 2))}` });
    one({ naslov: ` ${'é'.repeat(length)} `, dizajner: `\t${'ß'.repeat(Math.min(length, 80))}\n` });
  }
  for (const value of [null, undefined, 5, 0, true, false, [], ['Loren'], {}, { naslov: 'Loren' }, 'Loren']) {
    one({ naslov: value });
    one({ dizajner: value });
    one({ godina: value });
    one({ id: value });
    one({ slug: value });
    one({ spol: value });
  }

  // Years and numbers: whole ones only (a year with a fraction is left out, see above)
  for (const year of [1699, 1700, 1701, 1900, 2024, 2099, 2100, 2101, 0, -2024, 1e3, 1e4, 1e21, -1e21, 2 ** 31, 2 ** 53, '2024', ' 2024', [2024]]) one({ godina: year });
  for (const id of [0, 1, -1, 91360, 999999998, 999999999, 1e9, 1e9 + 1, 2 ** 31, 2 ** 32, 2 ** 53, 1e21, -1e21, 12.5, 0.5, 91360.000001, 1e-7, '91360', [91360]]) one({ id });

  // The perfume's page: "House/Name" as the source writes it, and nothing else
  const ok = 'AZaz09%_.~-';
  for (const slug of [
    'Al-Ambra/Loren', 'A/B', '/', 'A/', '/B', 'A', '', 'A/B/C', 'A//B', '/A/B', 'A/B/', ok, `${ok}/${ok}`, 'Al Ambra/Loren', 'Al-Ambra/Loren ', ' Al-Ambra/Loren', 'Al-Ambra/Loren\n',
    '\nAl-Ambra/Loren', 'Al-Ambra/Lor\nen', 'Al-Ambra\\Loren', 'Al-Ambra/Loren?x=1', 'Al-Ambra/Loren#top', 'Al-Ambra/Lorén', 'Al-Àmbra/Loren', 'Al-Ambra/Loren&', 'Al+Ambra/Loren',
    'Al-Ambra/Loren!', 'Al-Ambra/Lor,en', "Al-Ambra/L'oren", 'Al-Ambra/(Loren)', 'Al-Ambra/Loren:', 'Al-Ambra/Lor@en', '../../etc/passwd', './x', '../x', '%2e%2e/%2f', 'Al-Ambra/Loren\u0000',
    'https://www.fragrantica.com/perfume/Al-Ambra/Loren-91360.html', 'Al-Ambra/Loren-91360.html', 'А/Б', 'A​/B', 'A/B﻿',
  ]) one({ slug });
  for (const [house, name] of [[119, 1], [120, 1], [121, 1], [1, 159], [1, 160], [1, 161], [120, 160], [121, 161], [0, 5], [5, 0]]) one({ slug: `${'h'.repeat(house)}/${'n'.repeat(name)}` });

  // Whom it is for
  for (const spol of ['male', 'female', 'unisex', 'Male', 'MALE', ' male', 'male ', 'men', 'women', 'for women and men', '', 'unisex\n', 'unısex']) one({ spol });

  // More perfumes than are taken, and the ones skipped among them
  const many = Array.from({ length: 30 }, (_, i) => ({ ...loren, naslov: `Loren ${i}`, id: 1000 + i }));
  for (const count of [7, 8, 9, 30]) add(answer(many.slice(0, count)));
  add(answer(many.flatMap((hit, i) => (i % 3 === 0 ? [null, { naslov: 'No House' }, hit] : [hit]))));
  add(answer([...Array.from({ length: 20 }, () => ({ naslov: '', dizajner: 'X' })), ...many]));

  // Made up from a seed: each field one of its kinds
  const r = corpus.rng(612);
  const names = ['Loren', ' Lorena ', '', ' ', 'N°5', 'Oud & Roses', 'x'.repeat(120), 'x'.repeat(121), '\u{1f600}', 'L’Homme', 'a\tb', 5, null, undefined, {}, []];
  const houses = ['Al Ambra', ' Amzan', '', ' ', 'h'.repeat(80), 'h'.repeat(81), 'Hermès', 7, null, undefined, true];
  const years = [2024, 1700, 1701, 2099, 2100, 0, -1, '2024', null, undefined, 1999, 2 ** 40, [], {}];
  const ids = [91360, 1, 0, -3, 999999999, 1e9, 12.5, '7', null, undefined, 2 ** 40, false];
  const slugs = ['Al-Ambra/Loren', 'A/B', 'A', 'A/B/C', 'A B/C', '', null, undefined, 5, 'x/y.z~_-%', 'x/y?z', 'é/x'];
  const wearers = ['male', 'female', 'unisex', 'Unisex', '', null, undefined, 3, ['male']];
  for (let i = 0; i < 500; i++) {
    const hits = [];
    for (let n = r.below(14); n > 0; n--) {
      if (r.chance(1, 12)) hits.push(r.pick([null, 5, 'x', [], true]));
      else hits.push({ naslov: r.pick(names), dizajner: r.pick(houses), godina: r.pick(years), id: r.pick(ids), slug: r.pick(slugs), spol: r.pick(wearers), other: r.below(100) });
    }
    add(answer(hits));
  }
  return cases;
}

// ---------- what is asked for a text ----------

/** A key that is good for long, stored; nothing asked and nothing answered yet. */
function fresh() {
  stage.reset();
  for (const step of stored()) mem.prepare(step.sql).run(...step.params);
  state.routes = [index({ hits: [] })];
}

async function queries() {
  const r = corpus.rng(8);
  const words = (count, word = (i) => `word${i}`) => Array.from({ length: count }, (_, i) => word(i)).join(' ');
  const texts = corpus.unique([
    // The texts of the Jest tests
    'Loren', '  LOREN ', 'Oud & Roses EXTRAIT DE PARFUM 60 ml', 'oud and roses', 'oldformat', 'zzzzzz', 'first text', 'lo', 'one', 'two', words(80),
    // "&" and "and"
    'and', 'AND', 'And And', 'and and and', 'andy and sand', 'band and', 'and band', 'a and b', 'x and', 'and x', 'andand', 'and&and', '&', '&&&', 'a&b', 'A & B & C', 'ab&', '&ab',
    'Dolce & Gabbana', 'Dolce&Gabbana The One', 'D&G', '＆', 'a＆b', 'salt and pepper and', 'and and', 'ands', '&amp;', 'rock & roll and blues', 'AND AND oud',
    // Short ones: under three characters nothing is asked
    '', ' ', 'a', 'ab', 'abc', 'a b', ' ab ', 'a&b', 'ab and', 'and ab', 'éé', 'ééé', '\u{10437}', '\u{10437}a', '\u{10437}\u{10437}', '香水', '香水香', '12', '123', 'x 1',
    // Long ones: cut at 200 characters, between words where there is a space to cut at
    'x'.repeat(199), 'x'.repeat(200), 'x'.repeat(201), 'x'.repeat(500), words(40), words(41), words(60), words(200),
    `${'a'.repeat(199)} b`, `${'a'.repeat(200)} b`, `${'a'.repeat(201)} b`, `${'a'.repeat(198)} b c`, `${'a'.repeat(197)} bb cc`, `a ${'b'.repeat(250)}`, `ab ${'c'.repeat(197)} d`,
    `ab ${'c'.repeat(196)} d e`, `${'ab '.repeat(66)}abc`, `${'ab '.repeat(67)}`, `${'abc '.repeat(50)}tail`, `${'abcd '.repeat(40)}tail`, `${'abcd '.repeat(39)}abcde tail more`,
    `${'é'.repeat(199)} b c`, `${'香'.repeat(150)} ${'水'.repeat(48)} ${'香'.repeat(10)}`, `${'and '.repeat(80)}oud`, `${'oud & '.repeat(60)}roses`,
    `${'w'.repeat(100)} ${'v'.repeat(99)} u`, `${'w'.repeat(100)} ${'v'.repeat(100)} u`, `${'w'.repeat(100)} ${'v'.repeat(98)} u t`,
    ...corpus.JEST_TEXTS, ...corpus.ODD_TEXTS,
    ...corpus.perfumes(r, 60).flatMap((row) => corpus.labels(r, row)),
    ...Array.from({ length: 400 }, () => corpus.madeUp(r, 40)),
    ...Array.from({ length: 80 }, () => Array.from({ length: 20 + r.below(40) }, () => corpus.madeUp(r, 8)).join(r.pick([' ', ' ', ' & ', ' and ']))),
  ]);
  const cases = [];
  for (const text of texts) {
    fresh();
    await nameSearch.search(text, 'waiting');
    if (state.asked.length > 1) throw new Error(`${text}: asked more than once`);
    const query = state.asked.length ? JSON.parse(state.asked[0].body).requests[0].query : null;
    // What is asked has no character outside the basic plane (searchPhrase leaves none), so a cut never goes through one
    if (query !== null && [...query].length !== query.length) throw new Error(`${text}: a character outside the basic plane is asked`);
    cases.push({ input: text, output: query });
  }
  return cases;
}

// ---------- the index's pace ----------

async function ways() {
  const way = stage.ways.search;
  fresh();
  await way.get(QUERIES, 'waiting');
  const sent = state.asked[0];
  const budget = [];
  for (const age of [0, 61, 3601, 86401]) {
    for (const urgency of ['waiting', 'background']) {
      fresh();
      let full = null;
      for (let made = 0; made <= 1600 && full === null; made++) {
        if (!way.budgetLeft(urgency)) full = made;
        else mem.prepare('INSERT INTO upstream_requests (source, at) VALUES (?, ?)').run(way.name, NOW - age);
      }
      budget.push({ age, urgency, full });
    }
  }
  // Which answers the index is taken to refuse with, and the pause after each of six refusals in a row, in seconds
  const refused = [];
  for (const status of [200, 204, 301, 400, 401, 403, 404, 429, 500, 502, 503]) {
    fresh();
    state.routes = [index({ status, body: '' })];
    const answered = await way.get(QUERIES, 'waiting').then((res) => res.status, (err) => err.message);
    refused.push({ status, answered, paused: way.paused() });
  }
  fresh();
  const pauses = [];
  state.routes = [index({ status: 429, body: '' })];
  for (let i = 0; i < 6; i++) {
    // The pause is ended, its count kept; the requests made so far are forgotten (the budget is not asked here)
    mem.prepare("UPDATE upstream_state SET value = '0' WHERE key = ?").run(`${way.name}:paused_until`);
    mem.prepare('DELETE FROM upstream_requests').run();
    await way.get(QUERIES, 'waiting').catch(() => undefined);
    pauses.push(way.pausedFor());
  }
  // The gap between two requests, on a clock that only timers move
  fresh();
  const realTimeout = global.setTimeout;
  global.setTimeout = (fn, ms, ...rest) => realTimeout(() => { stage.clock.run += ms; fn(...rest); }, 0);
  stage.transport.noGap = false;
  const at = [];
  const get = stage.transport.get;
  stage.transport.get = async (url, request) => { at.push(stage.nowMs()); return get(url, request); };
  await way.get(QUERIES, 'waiting');
  await way.get(QUERIES, 'waiting');
  stage.transport.get = get;
  stage.transport.noGap = true;
  global.setTimeout = realTimeout;
  // A request outside the index is refused
  const outside = await way.get(SEARCH_PAGE, 'waiting').then(() => null, (err) => err.message);
  return [{ input: 'search', output: { name: way.name, url: sent.url, budget, refused, pauses, gapMs: at[1] - at[0], outside } }];
}

// ---------- requests, time and the store ----------

const lorenHit = { brand: 'Al Ambra', name: 'Loren', year: 2024, sid: 91360, slug: 'Al-Ambra/Loren', gender: 'unisex' };
const lorena = { naslov: ' Lorena ', dizajner: 'Amzan', godina: '2025', id: 5, slug: 'Amzan/Lorena', spol: 'female' };
const refusedKey = '{"message":"Invalid Application-ID or API key"}';
/** The search page with a key good for twenty days, and the index answering every search with one perfume. */
const PAGES = { search: searchPage(keyFor(NOW + 20 * DAY)), searchB: searchPage(keyFor(NOW + 20 * DAY, 'b')), none: '<html>Perfumes Search</html>', expired: searchPage(keyFor(NOW - 5)) };
const key = (name = 'search', more = {}) => page(SEARCH_PAGE, name, more);
const works = serve(key(), index({ hits: [loren] }));
const dump = op('dump');
const QUESTION = { query: '', hitsPerPage: 0, facets: ['godina'], maxValuesPerFacet: 3 };

const made = [];
const scenario = (name, steps, pages = PAGES) => made.push({ name, pages, steps: steps.flat() });

// The Jest tests of tests/catalog/nameSearch.test.ts, step for step

scenario('reads the key once, asks the index with it, and stores the answer', [
  works, search('Loren'), dump,
  // Asked again, in any spelling: no request
  search('  LOREN ', 'background'),
  // Another text: the stored key is used
  search('Oud & Roses EXTRAIT DE PARFUM 60 ml'), search('oud and roses'), dump,
]);

scenario('asks once more for a text whose stored answer lacks the pages (stored before they were kept)', [
  works, sql("INSERT INTO name_search (query, hits) VALUES ('oldformat', ?)", JSON.stringify([{ brand: 'Al Ambra', name: 'Loren', year: 2024 }])),
  search('oldformat'), dump, search('oldformat'),
]);

scenario('remembers that nothing was found, for a day', [
  serve(key(), index({ hits: [] })), search('zzzzzz'), search('zzzzzz'), dump,
  sql("UPDATE name_search SET fetched_at = datetime('now', '-23 hours')"), search('zzzzzz'),
  sql("UPDATE name_search SET fetched_at = datetime('now', '-2 days')"), search('zzzzzz'), dump,
]);

scenario('remembers what was found for a week', [
  works, search('loren'),
  sql("UPDATE name_search SET fetched_at = datetime('now', '-6 days', '-23 hours')"), search('loren'), dump,
  sql("UPDATE name_search SET fetched_at = datetime('now', '-7 days', '-1 hours')"), serve(key(), index({ hits: [loren, lorena] })), search('loren'), dump,
]);

scenario('replaces a key that is about to expire', [
  works, set('key', 'oldkey'), set('key_until', NOW + HOUR), search('loren'), dump,
]);

scenario('replaces a refused key at the next search, when it was read over an hour ago', [
  works, search('first text'),
  set('key_read_at', NOW - 2 * HOUR), set('key_retry_at', NOW - HOUR),
  serve(key('searchB'), index({ status: 403, body: refusedKey })), search('second text'), dump,
  serve(key('searchB'), index({ hits: [loren] })), search('second text'), dump,
]);

scenario('stops searching for a while when a key fresh from the page is refused', [
  serve(key(), index({ status: 403, body: '' })), search('one'), dump, search('two'), search('three'),
  // Six hours later the search is tried again, with a key read again
  advance(6 * HOUR - 1), search('four'), advance(1), works, search('four'), dump,
]);

scenario('reads the search page at most once an hour when it holds no key', [
  serve(key('none'), index({ hits: [loren] })), search('one'), dump, search('two'),
  advance(HOUR - 1), search('three'), advance(1), search('four'), dump,
  works, advance(HOUR), search('five'), dump,
]);

scenario('stops asking for five minutes after the index fails, and stores nothing', [
  serve(key(), index({ status: 500, body: 'error' })), search('one'), dump,
  works, ...Array.from({ length: 30 }, (_, i) => search(`label ${i}`)),
  set('off_until', 0), serve(key(), index({ status: 200, body: '<html>maintenance</html>' })), search('one'), dump,
  works, search('label 1'),
  // Later: the same text is asked again, as nothing was stored for it
  advance(5 * 60 - 1), search('one'), advance(1), search('one'), dump,
]);

scenario('gives the index a short time limit, and carries on when the request itself fails', [
  works, search('one'),
  serve(key(), index({ fail: 'request failed: curl: (28) Operation timed out' })), search('two'), search('three'), dump,
]);

scenario('reads the key on the share kept for waiting requests, whoever asks first', [
  // Background work has used up its share of the second source, as the enrichment job does all day
  works, spent('second', 4), search('typed text', 'background'), dump,
]);

scenario('does not start the hour of waiting when no request for the page could be sent', [
  works, spent('second', 8), search('one'), dump, sql("DELETE FROM upstream_requests WHERE source = 'second'"), search('one'), dump,
]);

scenario('waits twelve hours after the search page is refused: every refusal pauses the whole source', [
  serve(key('search', { status: 403, body: 'refused' }), index({ hits: [loren] })), search('one'), dump,
  // The pause of the source ends after an hour; the page is still left alone
  sql("UPDATE upstream_state SET value = '0' WHERE key = 'second:paused_until'"), works, search('two'),
  advance(12 * HOUR - 1), search('three'), advance(1), sql("UPDATE upstream_state SET value = '0' WHERE key = 'second:paused_until'"), search('four'), dump,
]);

scenario('ignores the refusal of a key that has been replaced meanwhile', [
  works, search('first text'),
  // A request with the old key is still under way when another search has already stored a new key
  serve(key(), index({ status: 403, body: '', delayMs: 40 })), start('old', search('second text')), op('wait', { ms: 10 }),
  set('key', keyFor(NOW + 20 * DAY, 'b')), set('key_read_at', NOW), op('await', { of: 'old' }), dump,
  // The search is not switched off, and the new key is used
  works, search('third text'), dump,
]);

scenario('asks with at most 200 characters, cut between words', [
  works, search(Array.from({ length: 80 }, (_, i) => `word${i}`).join(' ')), dump,
]);

scenario('pauses after "too many requests"', [
  serve(key(), index({ status: 429, body: '' })), search('one'), dump, works, search('two'),
  advance(30 * 60 - 1), search('three'), advance(1), search('four'), dump,
]);

scenario('is off together with the second source or on its own, and ignores texts too short to mean anything', [
  works,
  op('switch', { off: ['SECOND_SOURCE'] }), search('loren'), askIndex([QUESTION]),
  op('switch', { off: ['NAME_SEARCH'] }), search('loren'), askIndex([QUESTION]),
  op('switch', { off: ['SECOND_SOURCE', 'NAME_SEARCH'] }), search('loren'),
  op('switch', { off: [] }), search('lo'), search(''), search(' & and '), dump, search('loren'),
]);

// What the Jest tests leave open

scenario('a text asked by several at once is asked once, and the key is read once for all of them', [
  works, together(search('Loren'), search('loren'), search('LOREN ', 'background'), search('other text'), search('third one', 'background')), dump,
  // ...and those who asked for the same text hear the same failure, told once for it
  serve(key(), index({ status: 500, body: '' })), together(search('fails'), search('Fails'), search('fails too')), dump,
]);

scenario('a search goes on to its end when nobody waits for it', [
  serve(key('search', { delayMs: 30 }), index({ hits: [loren], delayMs: 30 })), start('left', search('left alone')), op('settle'), dump,
  op('wait', { ms: 100 }), dump, search('left alone'),
]);

scenario('someone who asks while a text is under way joins it, whatever their urgency', [
  serve(key(), index({ hits: [loren], delayMs: 50 })), start('first', search('loren', 'background')), op('wait', { ms: 10 }),
  start('second', search('Loren')), op('wait', { ms: 10 }), together(search('loren'), search('lorena')), op('await', { of: 'first' }), op('await', { of: 'second' }), dump,
]);

scenario('those who wait have the larger share of the index, the background a smaller one', [
  works, ...stored(), spent('search', 7), search('a b c', 'background'), search('d e f', 'background'), dump,
  search('g h i'), spent('search', 20), search('j k l'), search('m n o'), search('p q r', 'background'), dump,
  // A minute later the share is whole again; the hour's is not
  advance(61), search('s t u', 'background'), op('forget'), spent('search', 60, 100), search('v w x', 'background'), search('v w x'), dump,
]);

scenario('a key that expires within a day is replaced, and used meanwhile when the page gives none', [
  serve(key('none'), index({ hits: [loren] })), set('key', 'old-but-good'), set('key_until', NOW + DAY - 5), set('key_read_at', NOW - 19 * DAY),
  search('one'), dump,
  // Within the hour the page is not read again: the old key goes on
  search('two'), advance(HOUR), serve(key(), index({ hits: [loren] })), search('three'), dump,
]);

scenario('a key past its time is not used, and one more than a day from it is not replaced', [
  serve(key('none'), index({ hits: [loren] })), set('key', 'expired'), set('key_until', NOW), search('one'), dump,
  set('key_until', NOW + 1), set('key_retry_at', 0), search('two'),
  set('key', 'good'), set('key_until', NOW + DAY + 1), set('key_retry_at', 0), search('three'),
  set('key_until', NOW + DAY), search('four'), dump,
  // What is stored of the key is read as a number as far as it is one
  set('key_until', `${NOW + 9 * DAY}.9 days`), set('key_retry_at', 'soon'), search('five'), set('key_until', 'never'), set('key', ''), search('six'), dump,
]);

scenario('the page gives a key that is past its time, or is not there', [
  serve(key('expired'), index({ hits: [loren] })), search('one'), dump,
  advance(HOUR), serve(key('search', { status: 404 }), index({ hits: [loren] })), search('two'),
  advance(HOUR), serve(key('search', { status: 500 }), index({ hits: [loren] })), search('three'),
  advance(HOUR), serve(key('search', { status: 302, redirect: '/search/?page=1' }), index({ hits: [loren] })), search('four'),
  advance(HOUR), serve(key('search', { status: 302, redirect: '/search/?page=1' }), page(`${SEARCH_PAGE}?page=1`, 'searchB'), index({ hits: [loren] })), search('five'), dump,
]);

scenario('the search page cannot be fetched', [
  serve(key('search', { fail: 'request failed: curl: (7) Failed to connect' }), index({ hits: [loren] })), search('one'), dump,
  search('two'), advance(HOUR), search('three'), dump,
  // ...while a key that is still good goes on being used
  works, advance(HOUR), search('four'), set('key_until', NOW + 3 * HOUR + 60), set('key_retry_at', 0),
  serve(key('search', { fail: 'request failed: curl: (7) Failed to connect' }), index({ hits: [loren] })), search('five'), dump,
]);

scenario('the second source rests: the page is not asked for, and a key that is good is used', [
  works, sql("INSERT OR REPLACE INTO upstream_state (key, value) VALUES ('second:paused_until', ?)", String((NOW + 600) * 1000)), search('one'), dump,
  ...stored(), set('key_until', NOW + 600), search('two'), dump,
]);

scenario('the share of the second source goes to another request while the page waits in line', [
  works, together(search('one'), spent('second', 8)), dump,
  // No hour of waiting was started: the page is read at the next search
  op('forget'), search('two'), dump,
]);

scenario('the index answers with something else', [
  serve(key(), index({ status: 200, body: '{"results":[]}' })), search('one'), dump,
  set('off_until', 0), serve(key(), index({ status: 404, body: '' })), search('two'),
  set('off_until', 0), serve(key(), index({ status: 301, body: '', redirect: 'https://example.com/' })), search('three'),
  set('off_until', 0), serve(key(), index({ status: 200, body: '' })), search('four'),
  set('off_until', 0), serve(key(), index({ status: 200, hits: [null, { naslov: 'No House' }, lorena, loren] })), search('five'), dump,
]);

scenario('what is stored of a text cannot be read: it is asked again', [
  works, ...stored(),
  sql("INSERT INTO name_search (query, hits) VALUES ('broken', '[{\"brand\"')"), search('broken'), search('broken'),
  sql("INSERT INTO name_search (query, hits) VALUES ('no list', '{}')"), search('no list'),
  sql("INSERT INTO name_search (query, hits) VALUES ('nothing', 'null')"), search('nothing'),
  sql("INSERT INTO name_search (query, hits) VALUES ('numbers', '[1,2]')"), search('numbers'),
  sql("INSERT INTO name_search (query, hits) VALUES ('holes', '[null]')"), search('holes'), dump,
]);

scenario('what the TypeScript stored is read back', [
  serve(index({ status: 500, body: '' })), ...stored(),
  sql("INSERT INTO name_search (query, hits) VALUES ('first', ?)", JSON.stringify([lorenHit, { brand: 'Amzan', name: 'Lorena', year: null, sid: null, slug: null, gender: null }])),
  sql("INSERT INTO name_search (query, hits) VALUES ('second', ?)", JSON.stringify([{ ...lorenHit, gender: 'female', year: 1999 }, { ...lorenHit, gender: 'male', sid: 999999999 }])),
  sql("INSERT INTO name_search (query, hits) VALUES ('third', '[]')"),
  search('first'), search('second'), search('third'), search('First', 'background'), dump,
]);

scenario('answers older than thirty days are cleared when one is stored', [
  works, ...stored(),
  sql("INSERT INTO name_search (query, hits, fetched_at) VALUES ('old', '[]', datetime('now', '-31 days'))"),
  sql("INSERT INTO name_search (query, hits, fetched_at) VALUES ('older', ?, datetime('now', '-300 days'))", JSON.stringify([lorenHit])),
  sql("INSERT INTO name_search (query, hits, fetched_at) VALUES ('not yet', '[]', datetime('now', '-29 days'))"),
  dump, search('old'), dump,
]);

scenario('a key refused when it was read under an hour ago, and when it was read exactly an hour ago', [
  serve(key(), index({ status: 403, body: refusedKey })), ...stored('a', HOUR), search('one'), dump,
  ...stored('a', HOUR - 1), set('key_retry_at', NOW + HOUR), search('two'), dump, search('three'),
]);

scenario('questions other than a name search', [
  serve(key(), index({ status: 200, body: '{"results":[{"nbHits":7}]}' })),
  askIndex([QUESTION]), dump,
  askIndex([QUESTION, { query: 'oud', hitsPerPage: 2, indexName: 'another', attributesToHighlight: ['x'], facets: [] }, {}], 'waiting'),
  askIndex([]),
  // Any answer but "OK" is a failure, which rests nothing
  serve(key(), index({ status: 500, body: 'error' })), askIndex([QUESTION]),
  serve(key(), index({ status: 403, body: refusedKey })), askIndex([QUESTION]),
  serve(key(), index({ fail: 'request failed: curl: (28) Operation timed out' })), askIndex([QUESTION]), dump,
  serve(key(), index({ status: 429, body: '' })), askIndex([QUESTION]), askIndex([QUESTION]), dump,
]);

scenario('questions wait with the searches: while the index rests, at its limit, and without a key', [
  serve(key('none'), index({ status: 200, body: '{"results":[]}' })), askIndex([QUESTION]), dump,
  works, ...stored(), set('off_until', NOW + 60), askIndex([QUESTION]), askIndex([QUESTION], 'waiting'),
  set('off_until', NOW), spent('search', 8), askIndex([QUESTION]), askIndex([QUESTION], 'waiting'), dump,
]);

scenario('a question and a search begun together read the key once', [
  serve(key('search', { delayMs: 20 }), index({ hits: [loren] })), together(askIndex([QUESTION]), search('loren'), askIndex([QUESTION], 'waiting')), dump,
]);

async function main() {
  write('search_page', searchPages());
  write('hits', answers());
  write('queries', await queries());
  write('ways', await ways());
  write('scenarios', await stage.play(made));
}

main().catch((err) => {
  console.error(err);
  process.exit(1);
});
