#!/usr/bin/env node
/**
 * Golden data of `js::log10` (src/js.rs): tests/golden/js/log10.json.
 * Run: mise exec node@22 -- node tools/golden/js-log10.cjs
 *
 * `Math.log10` is part of a perfume's score (how many voted on it), and the score is
 * compared with others to the last digit: the Rust must answer every number as V8 does, to
 * the last bit. Numbers and answers are written as their 64 bits ("nan" for any NaN), since
 * JSON has no infinity and a decimal would have to be read back exactly.
 */
const corpus = require('./text-corpus.cjs');

const r = corpus.rng(41);
const numbers = [0, -0, 1, -1, 2, 10, 100, 1000, 1e4, 1e5, 0.1, 0.5, 0.01, Math.E, Math.PI, Infinity, -Infinity, NaN, Number.MIN_VALUE, Number.MAX_VALUE, Number.EPSILON,
  Number.MAX_SAFE_INTEGER, 2 ** -1022, 2 ** -1023, 2 ** -1074, 1 - Number.EPSILON / 2, 1 + Number.EPSILON, Math.SQRT2, Math.SQRT1_2, -5, -0.5, 4.9e-324, 1.7976931348623157e308];
// How many people voted, plus one: every count a catalog is likely to hold
for (let votes = 0; votes <= 3000; votes++) numbers.push(votes + 1);
for (let exponent = -320; exponent <= 308; exponent += 4) numbers.push(Number(`1e${exponent}`), Number(`9.999999999999999e${exponent}`), Number(`3e${exponent}`));
for (let power = -1074; power <= 1023; power += 13) numbers.push(2 ** power);
// Any number at all: 64 bits of the seed's
const view = new DataView(new ArrayBuffer(8));
for (let i = 0; i < 1500; i++) {
  view.setUint32(0, r.next());
  view.setUint32(4, r.next());
  numbers.push(view.getFloat64(0));
}
// Larger counts, and numbers a hair from one and from the powers of ten
for (let i = 0; i < 600; i++) numbers.push(1 + r.below(10_000_000), 1 + r.below(2 ** 31), (1 + r.below(2 ** 31)) / (1 + r.below(2 ** 31)), 1 + (r.below(2001) - 1000) * Number.EPSILON, 10 ** r.below(16) + r.below(3) - 1);
corpus.write('js', 'log10', numbers.map(x => ({ input: corpus.bits(x), output: corpus.bits(Math.log10(x)) })));
