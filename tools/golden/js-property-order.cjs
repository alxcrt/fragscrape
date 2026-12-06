#!/usr/bin/env node
/**
 * Golden data of `js::property_order` and `js::array_index` (src/js.rs):
 * tests/golden/js/property_order.json.
 * Run: mise exec node@22 -- node tools/golden/js-property-order.cjs
 *
 * An object lists its own properties with the array indices first, by number, then the
 * other names in the order they were added. What is stored as an object (the perfumes of
 * each release year, stats.ts) is written in that order, so the Rust must find it for any
 * names: each case is a list of different names in the order they are added, and
 * `Object.keys` of the object they make.
 */
const corpus = require('./text-corpus.cjs');

const r = corpus.rng(53);
const NAMES = ['0', '1', '2', '9', '10', '11', '99', '100', '1070', '1533', '1668', '1900', '1999', '2000', '2024', '2025', '2026', '2027', '9999', '10000',
  '4294967293', '4294967294', '4294967295', '4294967296', '9999999999', '10000000000', '99999999999999999999', '2147483647', '2147483648',
  '00', '01', '07', '0999', '0001', '-0', '-1', '+1', '1.5', '1.0', '1e3', '0x10', ' 1', '1 ', '', ' ', '１２', '٣', 'Infinity', 'NaN', 'x', 'year', 'length', '__proto__x', 'a1', '1a'];
const cases = [];
const add = (names) => {
  const unique = [...new Set(names)];
  const made = {};
  for (const name of unique) made[name] = true;
  cases.push({ input: unique, output: Object.keys(made) });
};
// Every name alone, and beside one of each kind in both orders
for (const name of NAMES) add([name]);
for (const a of NAMES) for (const b of ['1', '2025', '4294967294', '4294967295', '07', '-1', '', 'x']) if (a !== b) add([a, b]), add([b, a]);
// Longer lists: of the names above, and of years as a page lists them (newest first, or in any order)
for (let i = 0; i < 400; i++) add(Array.from({ length: 2 + r.below(14) }, () => NAMES[r.below(NAMES.length)]));
for (let i = 0; i < 100; i++) add(Array.from({ length: 2 + r.below(40) }, () => String(1500 + r.below(600))));
for (let i = 0; i < 100; i++) add(Array.from({ length: 2 + r.below(12) }, () => String(r.below(2) ? r.next() : r.below(100000)).padStart(r.below(3) ? 0 : 6, '0')));
add(Array.from({ length: 130 }, (_, i) => String(2029 - i)));
corpus.write('js', 'property_order', cases);
