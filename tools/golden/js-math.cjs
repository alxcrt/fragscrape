#!/usr/bin/env node
/**
 * Golden data of `js::ln`, `js::exp` and `js::pow` (src/js.rs): tests/golden/js/{ln,exp,pow}.json.
 * Run: mise exec node@22 -- node tools/golden/js-math.cjs
 * With `--bulk <n>`: nothing is written to the repository; `n` cases of each go to stdout
 * as lines of bits (`ln x out`, `exp x out`, `pow x y out`), for a check far larger than
 * the files (the ignored test `every_line_of_a_bulk_file_is_answered_as_v8_answers_it` in src/js_test.rs reads
 * them from the file named by JS_MATH_BULK).
 *
 * A price for a size no shop lists is worked out with `Math.log`, `Math.exp` and `**`
 * (prices.ts: estimate), and is rounded to the cent afterwards: the Rust must answer every
 * number as V8 does, to the last bit, or a price a hair from half a cent comes out a cent
 * off. V8 computes all three by its own routines (fdlibm's), not the system's: on this
 * machine glibc differs from it in the last bit for one number in ten. Numbers and answers
 * are written as their 64 bits ("nan" for any NaN), since JSON has no infinity and a
 * decimal would have to be read back exactly.
 */
const corpus = require('./text-corpus.cjs');

const r = corpus.rng(43);
const view = new DataView(new ArrayBuffer(8));
/** Any number at all: 64 bits of the seed's */
const any = () => { view.setUint32(0, r.next()); view.setUint32(4, r.next()); return view.getFloat64(0); };
/** A number between 0 and 1 with 53 bits of the seed's */
const unit = () => (r.next() * 2 ** 21 + (r.next() >>> 11)) / 2 ** 53;
const between = (low, high) => low + unit() * (high - low);
/** A hair beside `x`: up to `ulps` steps away */
const beside = (x, ulps) => { view.setFloat64(0, x); view.setBigUint64(0, view.getBigUint64(0) + BigInt(r.below(2 * ulps + 1) - ulps)); return view.getFloat64(0); };

const SPECIAL = [0, -0, 1, -1, 2, -2, 0.5, -0.5, 10, 100, 1000, 0.1, 0.01, 3, 4, 1.5, Math.E, Math.PI, Math.LN2, Math.SQRT2, Math.SQRT1_2, Infinity, -Infinity, NaN,
  Number.MIN_VALUE, Number.MAX_VALUE, Number.EPSILON, Number.MAX_SAFE_INTEGER, 2 ** -1022, 2 ** -1023, 2 ** -1074, 1 - Number.EPSILON / 2, 1 + Number.EPSILON,
  709.782712893384, 709.7827128933841, -745.1332191019411, -745.1332191019412, 708, -708, 1024, -1075, 1e300, 1e-300, 2 ** 31, 2 ** 53, 2 ** 64, 0.3465735902799727, 1.0397207708399179];
/** The sizes of bottles and samples, in millilitres */
const SIZES = [1, 1.5, 2, 2.5, 3, 5, 7.5, 8, 10, 12, 12.5, 15, 20, 25, 30, 35, 40, 45, 50, 55, 60, 70, 75, 80, 90, 100, 105, 120, 125, 150, 175, 200, 240, 250, 300, 350, 490, 500, 1000, 2000];

function lnInputs(count) {
  const out = [...SPECIAL];
  // The ratio of two sizes (estimate, usualSize), and prices times a power of such a ratio
  for (const a of SIZES) for (const b of SIZES) out.push(a / b);
  for (const a of SIZES) out.push(a / 100);
  while (out.length < count) {
    const kind = out.length % 6;
    out.push(kind === 0 ? any() : kind === 1 ? between(0, 3) : kind === 2 ? between(0.01, 100000) : kind === 3 ? beside(1, 4000) : kind === 4 ? between(0.5, 2) : 2 ** (r.below(2098) - 1074) * between(1, 2));
  }
  return out;
}

function expInputs(count) {
  const out = [...SPECIAL];
  for (let i = 0; i < 300; i++) out.push(beside(r.pick([0.3465735902799727, 1.0397207708399179, -0.3465735902799727, -1.0397207708399179, 1, -1, 709.782712893384, -745.1332191019411, 2 ** -28]), 3));
  while (out.length < count) {
    const kind = out.length % 6;
    // The logarithm of a price is between -5 and 12; the rest is every range the routine tells apart
    out.push(kind === 0 ? any() : kind === 1 ? between(-5, 12) : kind === 2 ? between(-1.1, 1.1) : kind === 3 ? between(-750, 710) : kind === 4 ? between(-40, 40) : between(-1, 1) * 2 ** -r.below(60));
  }
  return out;
}

function powInputs(count) {
  const out = [];
  for (const x of SPECIAL) for (const y of [0, -0, 1, -1, 2, -2, 0.5, -0.5, 3, -3, 0.55, 0.8, 1e300, -1e300, 2 ** 31, 2 ** 53 + 2, 5, 4, 0.1, Infinity, -Infinity, NaN]) out.push([x, y]);
  // 10 ** -decimals (millilitres), and the retry of a failed search (2 ** failures)
  for (let n = -30; n <= 30; n++) out.push([10, n], [2, n], [0.1, n]);
  // A size's ratio to another, to the power between bottles, towards a sample, and the weight's square
  for (const a of SIZES) for (const b of SIZES) out.push([a / b, 0.55], [a / b, 0.8]);
  for (const a of SIZES) for (const b of SIZES) if (r.chance(1, 4)) out.push([1 + Math.abs(Math.log(a / b)), 2]);
  while (out.length < count) {
    const kind = out.length % 8;
    out.push(
      kind === 0 ? [any(), any()]
        : kind === 1 ? [between(0.0005, 2000), r.pick([0.55, 0.8])]
          : kind === 2 ? [between(0, 40), between(-4, 4)]
            : kind === 3 ? [between(-40, 40), r.below(41) - 20]
              : kind === 4 ? [beside(1, 3000), between(-1e9, 1e9) * 2 ** r.below(40)]
                : kind === 5 ? [2 ** (r.below(2098) - 1074) * between(1, 2), between(-3, 3)]
                  : kind === 6 ? [between(0, 4), between(-1100, 1100)]
                    : [between(0, 1e6), r.pick([0.5, 2, -1, 1, 3, -2, 1 / 3, 1.5])],
    );
  }
  return out;
}

const bulk = process.argv.indexOf('--bulk');
if (bulk >= 0) {
  const count = Number(process.argv[bulk + 1]) || 1_000_000;
  const lines = [];
  const flush = () => { process.stdout.write(lines.join('\n') + '\n'); lines.length = 0; };
  for (const x of lnInputs(count)) { lines.push(`ln ${corpus.bits(x)} ${corpus.bits(Math.log(x))}`); if (lines.length >= 50000) flush(); }
  for (const x of expInputs(count)) { lines.push(`exp ${corpus.bits(x)} ${corpus.bits(Math.exp(x))}`); if (lines.length >= 50000) flush(); }
  for (const [x, y] of powInputs(count)) { lines.push(`pow ${corpus.bits(x)} ${corpus.bits(y)} ${corpus.bits(x ** y)}`); if (lines.length >= 50000) flush(); }
  flush();
} else {
  corpus.write('js', 'ln', lnInputs(4000).map(x => ({ input: corpus.bits(x), output: corpus.bits(Math.log(x)) })));
  corpus.write('js', 'exp', expInputs(4000).map(x => ({ input: corpus.bits(x), output: corpus.bits(Math.exp(x)) })));
  corpus.write('js', 'pow', powInputs(8000).map(([x, y]) => ({ input: [corpus.bits(x), corpus.bits(y)], output: corpus.bits(x ** y) })));
}
