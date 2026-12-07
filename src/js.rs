//! JavaScript semantics, where the service's rules were written against them.
//!
//! The matching, naming and price rules were tuned on JavaScript strings and numbers, and
//! the stored data and the API's answers were written by JavaScript. Where Rust's own
//! behaviour differs (what counts as white space, how a number is printed, how `.5` is
//! rounded, how a string's length is counted), the helpers here give the JavaScript answer,
//! so a rule keeps deciding as it did and an answer keeps reading as it did.

use std::borrow::Cow;
use std::cmp::Ordering;

use serde_json::Value;
use unicode_normalization::UnicodeNormalization;

/// The characters JavaScript's `\s` matches and `String.prototype.trim` strips, as a regex
/// character class body (use as `[{SPACE}]`). Rust's `\s` differs: it has U+0085 and lacks
/// U+FEFF.
pub const SPACE: &str = r"\t\n\x0B\x0C\r \u{a0}\u{1680}\u{2000}-\u{200a}\u{2028}\u{2029}\u{202f}\u{205f}\u{3000}\u{feff}";

/// Whether JavaScript counts `c` as white space (`\s`, `trim`).
pub const fn is_space(c: char) -> bool {
    matches!(
        c,
        '\t' | '\n' | '\u{0B}' | '\u{0C}' | '\r' | ' ' | '\u{a0}' | '\u{1680}' | '\u{2000}'
            ..='\u{200a}' | '\u{2028}' | '\u{2029}' | '\u{202f}' | '\u{205f}' | '\u{3000}' | '\u{feff}'
    )
}

/// `s.trim()`
pub fn trim(s: &str) -> &str {
    s.trim_matches(is_space)
}

/// `s.trimStart()`
pub fn trim_start(s: &str) -> &str {
    s.trim_start_matches(is_space)
}

/// `s.trimEnd()`
pub fn trim_end(s: &str) -> &str {
    s.trim_end_matches(is_space)
}

/// `s.replace(/\s+/g, ' ')`: every run of white space becomes one space.
pub fn collapse_spaces(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut in_space = false;
    for c in s.chars() {
        if is_space(c) {
            if !in_space {
                out.push(' ');
            }
            in_space = true;
        } else {
            out.push(c);
            in_space = false;
        }
    }
    out
}

/// `s.split(/\s+/)` for a string already trimmed, or any string when empty pieces do not
/// matter: the pieces between runs of white space, none of them empty.
pub fn words(s: &str) -> impl Iterator<Item = &str> {
    s.split(is_space).filter(|w| !w.is_empty())
}

/// `s.length`: UTF-16 code units, which is what every length limit counted.
pub fn len(s: &str) -> usize {
    if s.is_ascii() { s.len() } else { s.encode_utf16().count() }
}

/// `s.slice(start, end)`, counting UTF-16 code units, negative positions from the end. A cut
/// through the middle of a character outside the Basic Multilingual Plane leaves that
/// character out (JavaScript would keep half of it, which no Rust string can hold).
pub fn slice(s: &str, start: isize, end: Option<isize>) -> String {
    if s.is_ascii() {
        let n = s.len() as isize;
        let (from, to) = bounds(n, start, end);
        return s[from..to].to_owned();
    }
    let units: Vec<u16> = s.encode_utf16().collect();
    let (from, to) = bounds(units.len() as isize, start, end);
    char::decode_utf16(units[from..to].iter().copied()).filter_map(Result::ok).collect()
}

fn bounds(n: isize, start: isize, end: Option<isize>) -> (usize, usize) {
    let clamp = |i: isize| if i < 0 { (n + i).max(0) } else { i.min(n) };
    let from = clamp(start);
    let to = clamp(end.unwrap_or(n)).max(from);
    (from as usize, to as usize)
}

/// The first `count` UTF-16 code units: `s.slice(0, count)`.
pub fn take(s: &str, count: usize) -> String {
    prefix(s, count).to_owned()
}

/// The first `count` UTF-16 code units, borrowed: `s.slice(0, count)` or
/// `s.substring(0, count)` of a long text, without copying or counting the whole of it. As
/// with [`slice`], a character the cut goes through is left out.
pub fn prefix(s: &str, count: usize) -> &str {
    // No character has more code units than bytes
    if s.len() <= count {
        return s;
    }
    let mut units = 0;
    for (at, c) in s.char_indices() {
        units += c.len_utf16();
        if units > count {
            return &s[..at];
        }
    }
    s
}

/// How two strings sort with JavaScript's default `sort()` and with `<`: by UTF-16 code
/// units. That is byte order except between characters above U+FFFF and those from U+E000.
pub fn cmp(a: &str, b: &str) -> Ordering {
    if a.is_ascii() && b.is_ascii() { a.cmp(b) } else { a.encode_utf16().cmp(b.encode_utf16()) }
}

thread_local! {
    static COLLATOR: icu_collator::CollatorBorrowed<'static> =
        icu_collator::Collator::try_new(Default::default(), Default::default()).expect("the root collation is compiled in");
}

/// `a.localeCompare(b)` as Node answers it in an English locale: the Unicode collation
/// order (letters before their accented forms, lower case before upper, punctuation first).
pub fn locale_compare(a: &str, b: &str) -> Ordering {
    if a == b {
        return Ordering::Equal;
    }
    COLLATOR.with(|collator| collator.compare(a, b))
}

/// The number a property name is when it is an array index: "0", "7", "2025", but not "07",
/// "-1", "1.5", nor anything from 4294967295 on. An object keeps such properties apart from
/// its others ([`property_order`]).
pub fn array_index(key: &str) -> Option<u32> {
    let canonical = key == "0" || (key.len() <= 10 && !key.starts_with('0') && !key.is_empty() && key.bytes().all(|b| b.is_ascii_digit()));
    if !canonical {
        return None;
    }
    key.parse::<u32>().ok().filter(|index| *index != u32::MAX)
}

/// How two property names stand in the order an object lists its own properties in
/// (`Object.keys`, `Object.entries`, `JSON.stringify`): array indices first, by number,
/// then the other names in the order they were added. Two other names are `Equal` here: a
/// stable sort by this of names in the order they were added gives the object's order.
pub fn property_order(a: &str, b: &str) -> Ordering {
    match (array_index(a), array_index(b)) {
        (Some(a), Some(b)) => a.cmp(&b),
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => Ordering::Equal,
    }
}

/// `s.normalize('NFKD')`
pub fn nfkd(s: &str) -> String {
    if s.is_ascii() { s.to_owned() } else { s.nfkd().collect() }
}

/// `s.normalize('NFD')`
pub fn nfd(s: &str) -> String {
    if s.is_ascii() { s.to_owned() } else { s.nfd().collect() }
}

/// `s.normalize('NFC')` (also what `normalize()` does without an argument)
pub fn nfc(s: &str) -> String {
    if s.is_ascii() { s.to_owned() } else { s.nfc().collect() }
}

/// `Math.round(x)`: halves go up (towards positive infinity), so -2.5 becomes -2.
pub fn round(x: f64) -> f64 {
    if !x.is_finite() {
        return x;
    }
    let floor = x.floor();
    if x - floor >= 0.5 { floor + 1.0 } else { floor }
}

/// `Math.round(x * 10 ** places) / 10 ** places`, the way the service rounds what it shows.
pub fn round_to(x: f64, places: i32) -> f64 {
    let scale = 10f64.powi(places);
    round(x * scale) / scale
}

/// `Math.min(a, b)`: NaN when either is (Rust's `f64::min` then answers the other one).
pub fn min(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() {
        f64::NAN
    } else if a < b || (a == b && a.is_sign_negative()) {
        a
    } else {
        b
    }
}

/// `Math.max(a, b)`: NaN when either is.
pub fn max(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() {
        f64::NAN
    } else if a > b || (a == b && a.is_sign_positive()) {
        a
    } else {
        b
    }
}

/// The two halves of a number's bits, as the routines below read them.
const fn halves(x: f64) -> (i32, u32) {
    let bits = x.to_bits();
    ((bits >> 32) as i32, bits as u32)
}

const fn from_halves(high: i32, low: u32) -> f64 {
    f64::from_bits(((high as u32 as u64) << 32) | low as u64)
}

// The numbers of the two routines below are written by their bits, as fdlibm states them
// beside each; the decimal is there to be read.
const TWO54: f64 = f64::from_bits(0x4350_0000_0000_0000); // 1.8014398509481984e+16

/// The natural logarithm as V8 computes it (fdlibm's `e_log.c`): [`log10`] is built on it.
fn fdlibm_ln(mut x: f64) -> f64 {
    const LN2_HI: f64 = f64::from_bits(0x3fe6_2e42_fee0_0000); // 0.6931471803691238
    const LN2_LO: f64 = f64::from_bits(0x3dea_39ef_3579_3c76); // 1.9082149292705877e-10
    const LG1: f64 = f64::from_bits(0x3fe5_5555_5555_5593); // 0.6666666666666735
    const LG2: f64 = f64::from_bits(0x3fd9_9999_9997_fa04); // 0.3999999999940942
    const LG3: f64 = f64::from_bits(0x3fd2_4924_9422_9359); // 0.2857142874366239
    const LG4: f64 = f64::from_bits(0x3fcc_71c5_1d8e_78af); // 0.22222198432149784
    const LG5: f64 = f64::from_bits(0x3fc7_4664_96cb_03de); // 0.1818357216161805
    const LG6: f64 = f64::from_bits(0x3fc3_9a09_d078_c69f); // 0.15313837699209373
    const LG7: f64 = f64::from_bits(0x3fc2_f112_df3e_5244); // 0.14798198605116586

    let (mut hx, lx) = halves(x);
    let mut k = 0;
    if hx < 0x0010_0000 {
        if ((hx & 0x7fff_ffff) as u32 | lx) == 0 {
            return f64::NEG_INFINITY;
        }
        if hx < 0 {
            return f64::NAN;
        }
        // A subnormal number is scaled up
        k -= 54;
        x *= TWO54;
        hx = halves(x).0;
    }
    if hx >= 0x7ff0_0000 {
        return x + x;
    }
    k += (hx >> 20) - 1023;
    hx &= 0x000f_ffff;
    let i = (hx + 0x95f64) & 0x10_0000;
    // x, or x / 2, between √½ and √2
    x = from_halves(hx | (i ^ 0x3ff0_0000), halves(x).1);
    k += i >> 20;
    let f = x - 1.0;
    let dk = f64::from(k);
    if (0x000f_ffff & (2 + hx)) < 3 {
        // |f| < 2^-20
        if f == 0.0 {
            return if k == 0 { 0.0 } else { dk * LN2_HI + dk * LN2_LO };
        }
        let r = f * f * (0.5 - (1.0 / 3.0) * f);
        return if k == 0 { f - r } else { dk * LN2_HI - ((r - dk * LN2_LO) - f) };
    }
    let s = f / (2.0 + f);
    let z = s * s;
    let w = z * z;
    let t1 = w * (LG2 + w * (LG4 + w * LG6));
    let t2 = z * (LG1 + w * (LG3 + w * (LG5 + w * LG7)));
    let r = t2 + t1;
    if ((hx - 0x6147a) | (0x6b851 - hx)) > 0 {
        let hfsq = 0.5 * f * f;
        if k == 0 { f - (hfsq - s * (hfsq + r)) } else { dk * LN2_HI - ((hfsq - (s * (hfsq + r) + dk * LN2_LO)) - f) }
    } else if k == 0 {
        f - s * (f - r)
    } else {
        dk * LN2_HI - ((s * (f - r) - dk * LN2_LO) - f)
    }
}

/// `Math.log10(x)`, to the last bit as V8 answers it (fdlibm's `e_log10.c`). The system's
/// `log10` differs from it in the last place for some numbers, and from one system to the
/// next; a score that is rounded from it must not.
pub fn log10(mut x: f64) -> f64 {
    const IVLN10: f64 = f64::from_bits(0x3fdb_cb7b_1526_e50e); // 0.4342944819032518
    const LOG10_2HI: f64 = f64::from_bits(0x3fd3_4413_509f_6000); // 0.30102999566361177
    const LOG10_2LO: f64 = f64::from_bits(0x3d59_fef3_11f1_2b36); // 3.694239077158931e-13

    let (mut hx, mut lx) = halves(x);
    let mut k = 0;
    if hx < 0x0010_0000 {
        if ((hx & 0x7fff_ffff) as u32 | lx) == 0 {
            return f64::NEG_INFINITY;
        }
        if hx < 0 {
            return f64::NAN;
        }
        k -= 54;
        x *= TWO54;
        (hx, lx) = halves(x);
    }
    if hx >= 0x7ff0_0000 {
        return x + x;
    }
    if hx == 0x3ff0_0000 && lx == 0 {
        return 0.0;
    }
    k += (hx >> 20) - 1023;
    let i = i32::from(k < 0);
    let y = f64::from(k + i);
    let x = from_halves((hx & 0x000f_ffff) | ((0x3ff - i) << 20), lx);
    let z = y * LOG10_2LO + IVLN10 * fdlibm_ln(x);
    z + y * LOG10_2HI
}

/// `Math.log(x)`, to the last bit as V8 answers it (fdlibm's `e_log.c`). The system's `ln`
/// differs from it in the last place for one number in twenty-five, and a price worked out
/// from it is rounded to the cent afterwards.
pub fn ln(x: f64) -> f64 {
    fdlibm_ln(x)
}

/// `Math.exp(x)`, to the last bit as V8 answers it (fdlibm's `e_exp.c`, in the form FreeBSD
/// and V8 have it). The system's `exp` differs from it in the last place for one number in
/// ten.
pub fn exp(mut x: f64) -> f64 {
    const HALF: [f64; 2] = [0.5, -0.5];
    const O_THRESHOLD: f64 = f64::from_bits(0x4086_2e42_fefa_39ef); // 7.09782712893383973096e+02
    const U_THRESHOLD: f64 = f64::from_bits(0xc087_4910_d52d_3051); // -7.45133219101941108420e+02
    const LN2_HI: [f64; 2] = [f64::from_bits(0x3fe6_2e42_fee0_0000), f64::from_bits(0xbfe6_2e42_fee0_0000)]; // ±6.93147180369123816490e-01
    const LN2_LO: [f64; 2] = [f64::from_bits(0x3dea_39ef_3579_3c76), f64::from_bits(0xbdea_39ef_3579_3c76)]; // ±1.90821492927058770002e-10
    const INV_LN2: f64 = f64::from_bits(0x3ff7_1547_652b_82fe); // 1.44269504088896338700e+00
    const P1: f64 = f64::from_bits(0x3fc5_5555_5555_553e); // 1.66666666666666019037e-01
    const P2: f64 = f64::from_bits(0xbf66_c16c_16be_bd93); // -2.77777777770155933842e-03
    const P3: f64 = f64::from_bits(0x3f11_566a_af25_de2c); // 6.61375632143793436117e-05
    const P4: f64 = f64::from_bits(0xbebb_bd41_c5d2_6bf1); // -1.65339022054652515390e-06
    const P5: f64 = f64::from_bits(0x3e66_3769_72be_a4d0); // 4.13813679705723846039e-08
    const E: f64 = f64::from_bits(0x4005_bf0a_8b14_5769); // 2.718281828459045
    const TWOM1000: f64 = f64::from_bits(0x0170_0000_0000_0000); // 2**-1000
    const TWO1023: f64 = f64::from_bits(0x7fe0_0000_0000_0000); // 2**1023

    let (high, lx) = halves(x);
    // The sign of x, and the high word of |x|
    let xsb = usize::from(high < 0);
    let hx = high as u32 & 0x7fff_ffff;

    if hx >= 0x4086_2e42 {
        // |x| >= 709.78...
        if hx >= 0x7ff0_0000 {
            if ((hx & 0xf_ffff) | lx) != 0 {
                return x + x;
            }
            return if xsb == 0 { x } else { 0.0 };
        }
        if x > O_THRESHOLD {
            return f64::INFINITY;
        }
        if x < U_THRESHOLD {
            return 0.0;
        }
    }

    // x = k ln2 + r, |r| <= 0.5 ln2, r as hi - lo
    let (mut hi, mut lo, mut k) = (0.0, 0.0, 0i32);
    if hx > 0x3fd6_2e42 {
        // |x| > 0.5 ln2
        if hx < 0x3ff0_a2b2 {
            // and |x| < 1.5 ln2. e itself is answered as it is known: the sum below gets
            // its last bit wrong
            if x == 1.0 {
                return E;
            }
            hi = x - LN2_HI[xsb];
            lo = LN2_LO[xsb];
            k = if xsb == 0 { 1 } else { -1 };
        } else {
            k = (INV_LN2 * x + HALF[xsb]) as i32;
            let t = f64::from(k);
            // t * LN2_HI is exact here
            hi = x - t * LN2_HI[0];
            lo = t * LN2_LO[0];
        }
        x = hi - lo;
    } else if hx < 0x3e30_0000 {
        // |x| < 2**-28
        return 1.0 + x;
    }

    let t = x * x;
    let exponent = if k >= -1021 { k } else { k + 1000 };
    let two_pk = from_halves(0x3ff0_0000_i32.wrapping_add(exponent.wrapping_shl(20)), 0);
    let c = x - t * (P1 + t * (P2 + t * (P3 + t * (P4 + t * P5))));
    if k == 0 {
        return 1.0 - ((x * c) / (c - 2.0) - x);
    }
    let y = 1.0 - ((lo - (x * c) / (2.0 - c)) - hi);
    if k >= -1021 {
        if k == 1024 {
            return y * 2.0 * TWO1023;
        }
        y * two_pk
    } else {
        y * two_pk * TWOM1000
    }
}

/// A number with its low half cleared.
const fn high_only(x: f64) -> f64 {
    f64::from_bits(x.to_bits() & 0xffff_ffff_0000_0000)
}

/// `x * 2**n`, rounded once (C's `scalbn`).
fn scalbn(mut x: f64, n: i32) -> f64 {
    const TWOM54: f64 = f64::from_bits(0x3c90_0000_0000_0000); // 2**-54
    let (mut hx, lx) = halves(x);
    let mut k = (hx & 0x7ff0_0000) >> 20;
    if k == 0 {
        // 0 or a subnormal number
        if (lx | (hx & 0x7fff_ffff) as u32) == 0 {
            return x;
        }
        x *= TWO54;
        hx = halves(x).0;
        k = ((hx & 0x7ff0_0000) >> 20) - 54;
    }
    if k == 0x7ff {
        return x + x;
    }
    // Further than any number is from any other
    if n > 50000 {
        return f64::INFINITY.copysign(x);
    }
    if n < -50000 {
        return 0.0_f64.copysign(x);
    }
    k += n;
    if k > 0x7fe {
        return f64::INFINITY.copysign(x);
    }
    if k > 0 {
        return from_halves((hx & 0x800f_ffff_u32 as i32) | (k << 20), halves(x).1);
    }
    if k <= -54 {
        return 0.0_f64.copysign(x);
    }
    k += 54;
    from_halves((hx & 0x800f_ffff_u32 as i32) | (k << 20), halves(x).1) * TWOM54
}

/// `Math.pow(x, y)` and `x ** y`, to the last bit as V8 answers them in Node 22 (fdlibm's
/// `e_pow.c` as V8 12.4 has it: with JavaScript's own answers for 1 and -1 to an infinite
/// power, NaN, and with its own grouping of the last division, read from the compiled
/// routine). The system's `pow` differs from it in the last place for one pair in
/// fourteen: `100 ** -2` is 0.00009999999999999999 here and there, not 0.0001.
pub fn pow(x: f64, y: f64) -> f64 {
    const BP: [f64; 2] = [1.0, 1.5];
    const DP_H: [f64; 2] = [0.0, f64::from_bits(0x3fe2_b803_4000_0000)]; // 5.84962487220764160156e-01
    const DP_L: [f64; 2] = [0.0, f64::from_bits(0x3e4c_fdeb_43cf_d006)]; // 1.35003920212974897128e-08
    const TWO53: f64 = 9_007_199_254_740_992.0;
    // Coefficients for (3/2)*(log(x)-2s-2/3*s**3)
    const L1: f64 = f64::from_bits(0x3fe3_3333_3333_3303); // 5.99999999999994648725e-01
    const L2: f64 = f64::from_bits(0x3fdb_6db6_db6f_abff); // 4.28571428578550184252e-01
    const L3: f64 = f64::from_bits(0x3fd5_5555_518f_264d); // 3.33333329818377432918e-01
    const L4: f64 = f64::from_bits(0x3fd1_7460_a91d_4101); // 2.72728123808534006489e-01
    const L5: f64 = f64::from_bits(0x3fcd_864a_93c9_db65); // 2.30660745775561754067e-01
    const L6: f64 = f64::from_bits(0x3fca_7e28_4a45_4eef); // 2.06975017800338417784e-01
    const P1: f64 = f64::from_bits(0x3fc5_5555_5555_553e); // 1.66666666666666019037e-01
    const P2: f64 = f64::from_bits(0xbf66_c16c_16be_bd93); // -2.77777777770155933842e-03
    const P3: f64 = f64::from_bits(0x3f11_566a_af25_de2c); // 6.61375632143793436117e-05
    const P4: f64 = f64::from_bits(0xbebb_bd41_c5d2_6bf1); // -1.65339022054652515390e-06
    const P5: f64 = f64::from_bits(0x3e66_3769_72be_a4d0); // 4.13813679705723846039e-08
    const LG2: f64 = f64::from_bits(0x3fe6_2e42_fefa_39ef); // 6.93147180559945286227e-01
    const LG2_H: f64 = f64::from_bits(0x3fe6_2e43_0000_0000); // 6.93147182464599609375e-01
    const LG2_L: f64 = f64::from_bits(0xbe20_5c61_0ca8_6c39); // -1.90465429995776804525e-09
    /// -(1024-log2(ovfl+.5ulp))
    const OVT: f64 = 8.008_566_259_537_294e-17;
    const CP: f64 = f64::from_bits(0x3fee_c709_dc3a_03fd); // 9.61796693925975554329e-01 = 2/(3ln2)
    const CP_H: f64 = f64::from_bits(0x3fee_c709_e000_0000); // 9.61796700954437255859e-01 = (float)cp
    const CP_L: f64 = f64::from_bits(0xbe3e_2fe0_145b_01f5); // -7.02846165095275826516e-09 = tail of cp_h
    const IVLN2: f64 = f64::from_bits(0x3ff7_1547_652b_82fe); // 1.44269504088896338700e+00 = 1/ln2
    const IVLN2_H: f64 = f64::from_bits(0x3ff7_1547_6000_0000); // 1.44269502162933349609e+00 = 24 bits of 1/ln2
    const IVLN2_L: f64 = f64::from_bits(0x3e54_ae0b_f85d_df44); // 1.92596299112661746302e-08 = 1/ln2 tail

    let (hx, lx) = halves(x);
    let (hy, ly) = halves(y);
    let mut ix = hx & 0x7fff_ffff;
    let iy = hy & 0x7fff_ffff;

    // x**0 = 1, also for a NaN
    if (iy as u32 | ly) == 0 {
        return 1.0;
    }
    if ix > 0x7ff0_0000 || (ix == 0x7ff0_0000 && lx != 0) || iy > 0x7ff0_0000 || (iy == 0x7ff0_0000 && ly != 0) {
        return f64::NAN;
    }

    // For a negative x: 0 when y is no integer, 1 when it is an odd one, 2 an even one
    let mut yisint = 0;
    if hx < 0 {
        if iy >= 0x4340_0000 {
            yisint = 2;
        } else if iy >= 0x3ff0_0000 {
            let k = (iy >> 20) - 0x3ff;
            if k > 20 {
                let j = ly >> (52 - k);
                if (j << (52 - k)) == ly {
                    yisint = 2 - (j & 1) as i32;
                }
            } else if ly == 0 {
                let j = iy >> (20 - k);
                if (j << (20 - k)) == iy {
                    yisint = 2 - (j & 1);
                }
            }
        }
    }

    if ly == 0 {
        if iy == 0x7ff0_0000 {
            // y is infinite
            return if ((ix - 0x3ff0_0000) as u32 | lx) == 0 {
                f64::NAN
            } else if ix >= 0x3ff0_0000 {
                if hy >= 0 { y } else { 0.0 }
            } else if hy < 0 {
                -y
            } else {
                0.0
            };
        }
        if iy == 0x3ff0_0000 {
            return if hy < 0 { 1.0 / x } else { x };
        }
        if hy == 0x4000_0000 {
            return x * x;
        }
        if hy == 0x3fe0_0000 && hx >= 0 {
            return x.sqrt();
        }
    }

    let mut ax = x.abs();
    if lx == 0 && (ix == 0x7ff0_0000 || ix == 0 || ix == 0x3ff0_0000) {
        // x is ±0, ±infinity or ±1
        let mut z = ax;
        if hy < 0 {
            z = 1.0 / z;
        }
        if hx < 0 {
            if ((ix - 0x3ff0_0000) | yisint) == 0 {
                // (-1)**non-integer
                z = f64::NAN;
            } else if yisint == 1 {
                z = -z;
            }
        }
        return z;
    }

    // (x<0)**(non-integer)
    if hx < 0 && yisint == 0 {
        return f64::NAN;
    }
    // The sign of the answer: minus for a negative number to an odd power
    let s = if hx < 0 && yisint == 1 { -1.0 } else { 1.0 };

    let (t1, t2);
    if iy > 0x41e0_0000 {
        // |y| > 2**31
        if iy > 0x43f0_0000 {
            // |y| > 2**64: over or under
            if ix <= 0x3fef_ffff {
                return if hy < 0 { f64::INFINITY } else { 0.0 };
            }
            if ix >= 0x3ff0_0000 {
                return if hy > 0 { f64::INFINITY } else { 0.0 };
            }
        }
        // Over or under when x is not close to one
        if ix < 0x3fef_ffff {
            return if hy < 0 { s * f64::INFINITY } else { s * 0.0 };
        }
        if ix > 0x3ff0_0000 {
            return if hy > 0 { s * f64::INFINITY } else { s * 0.0 };
        }
        // |1-x| is at most 2**-20: log(x) by x-x^2/2+x^3/3-x^4/4
        let t = ax - 1.0;
        let w = (t * t) * (0.5 - t * (0.333_333_333_333_333_3 - t * 0.25));
        let u = IVLN2_H * t;
        let v = t * IVLN2_L - w * IVLN2;
        t1 = high_only(u + v);
        t2 = v - (t1 - u);
    } else {
        let mut n = 0;
        if ix < 0x0010_0000 {
            // A subnormal number is scaled up
            ax *= TWO53;
            n -= 53;
            ix = halves(ax).0;
        }
        n += (ix >> 20) - 0x3ff;
        let j = ix & 0x000f_ffff;
        // Which interval |x| is in, with its high word made that of a number from 1 to 2
        ix = j | 0x3ff0_0000;
        let k: usize;
        if j <= 0x3988e {
            // |x| < sqrt(3/2)
            k = 0;
        } else if j < 0xbb67a {
            // |x| < sqrt(3)
            k = 1;
        } else {
            k = 0;
            n += 1;
            ix -= 0x0010_0000;
        }
        ax = from_halves(ix, halves(ax).1);

        // ss = s_h + s_l = (x-1)/(x+1) or (x-1.5)/(x+1.5)
        let u = ax - BP[k];
        let v = 1.0 / (ax + BP[k]);
        let ss = u * v;
        let s_h = high_only(ss);
        // t_h = ax + bp[k], its high part
        let mut t_h = from_halves(((ix >> 1) | 0x2000_0000) + 0x0008_0000 + ((k as i32) << 18), 0);
        let mut t_l = ax - (t_h - BP[k]);
        let s_l = v * ((u - s_h * t_h) - s_h * t_l);
        // log(ax)
        let mut s2 = ss * ss;
        let mut r = s2 * s2 * (L1 + s2 * (L2 + s2 * (L3 + s2 * (L4 + s2 * (L5 + s2 * L6)))));
        r += s_l * (s_h + ss);
        s2 = s_h * s_h;
        t_h = high_only(3.0 + s2 + r);
        t_l = r - ((t_h - 3.0) - s2);
        // u + v = ss * (1 + ...)
        let u = s_h * t_h;
        let v = s_l * t_h + t_l * ss;
        // 2/(3 log2) * (ss + ...)
        let p_h = high_only(u + v);
        let p_l = v - (p_h - u);
        let z_h = CP_H * p_h;
        let z_l = CP_L * p_h + p_l * CP + DP_L[k];
        // log2(ax) = (ss + ..) * 2/(3 log2) = n + dp_h + z_h + z_l
        let t = f64::from(n);
        t1 = high_only(((z_h + z_l) + DP_H[k]) + t);
        t2 = z_l - (((t1 - t) - DP_H[k]) - z_h);
    }

    // y as y1 + y2, and (y1 + y2) * (t1 + t2)
    let y1 = high_only(y);
    let p_l = (y - y1) * t1 + y * t2;
    let mut p_h = y1 * t1;
    let mut z = p_l + p_h;
    let (j, i) = halves(z);
    if j >= 0x4090_0000 {
        // z >= 1024
        if ((j - 0x4090_0000) as u32 | i) != 0 || p_l + OVT > z - p_h {
            return s * f64::INFINITY;
        }
    } else if (j & 0x7fff_ffff) >= 0x4090_cc00 {
        // z <= -1075
        if (j as u32).wrapping_sub(0xc090_cc00) | i != 0 || p_l <= z - p_h {
            return s * 0.0;
        }
    }

    // 2**(p_h + p_l)
    let i = j & 0x7fff_ffff;
    let mut k = (i >> 20) - 0x3ff;
    let mut n = 0;
    if i > 0x3fe0_0000 {
        // |z| > 0.5: n = [z + 0.5]
        n = j.wrapping_add(0x0010_0000 >> (k + 1));
        k = ((n & 0x7fff_ffff) >> 20) - 0x3ff;
        let t = from_halves(n & !(0x000f_ffff >> k), 0);
        n = ((n & 0x000f_ffff) | 0x0010_0000) >> (20 - k);
        if j < 0 {
            n = -n;
        }
        p_h -= t;
    }
    let t = high_only(p_l + p_h);
    let u = t * LG2_H;
    let v = (p_l - (t - p_h)) * LG2 + t * LG2_L;
    z = u + v;
    let w = v - (z - u);
    let t = z * z;
    let t1 = z - t * (P1 + t * (P2 + t * (P3 + t * (P4 + t * P5))));
    // V8's own grouping, and so Node's answers: fdlibm takes `w + z * w` from the quotient,
    // not from the divisor, and differs from this in the last bit for one pair in thirty
    let r = (z * t1) / ((t1 - 2.0) - (w + z * w));
    z = 1.0 - (r - z);
    let (high, low) = halves(z);
    let scaled = high.wrapping_add(n.wrapping_shl(20));
    // A subnormal answer is rounded where it is made
    z = if (scaled >> 20) <= 0 { scalbn(z, n) } else { from_halves(scaled, low) };
    s * z
}

/// `parseInt(s, 10)`: leading white space, an optional sign, then digits; `None` for NaN.
pub fn parse_int(s: &str) -> Option<i64> {
    let s = trim_start(s);
    let (negative, digits) = match s.as_bytes().first() {
        Some(b'-') => (true, &s[1..]),
        Some(b'+') => (false, &s[1..]),
        _ => (false, s),
    };
    let end = digits.bytes().position(|b| !b.is_ascii_digit()).unwrap_or(digits.len());
    if end == 0 {
        return None;
    }
    // Longer than an i64 holds: JavaScript answers a float; nothing here reads such a number
    let value = digits[..end].parse::<i64>().unwrap_or(i64::MAX);
    Some(if negative { -value } else { value })
}

/// `parseFloat(s)`: the longest decimal number the string starts with; NaN when none.
pub fn parse_float(s: &str) -> f64 {
    let s = trim_start(s);
    let bytes = s.as_bytes();
    let mut i = 0;
    if matches!(bytes.first(), Some(b'+' | b'-')) {
        i = 1;
    }
    if s[i..].starts_with("Infinity") {
        return if bytes[0] == b'-' { f64::NEG_INFINITY } else { f64::INFINITY };
    }
    let int_start = i;
    while i < bytes.len() && bytes[i].is_ascii_digit() {
        i += 1;
    }
    let mut digits = i - int_start;
    if i < bytes.len() && bytes[i] == b'.' {
        let mut j = i + 1;
        while j < bytes.len() && bytes[j].is_ascii_digit() {
            j += 1;
        }
        let fraction = j - i - 1;
        if digits + fraction > 0 {
            digits += fraction;
            i = j;
        }
    }
    if digits == 0 {
        return f64::NAN;
    }
    if i < bytes.len() && matches!(bytes[i], b'e' | b'E') {
        let mut j = i + 1;
        if j < bytes.len() && matches!(bytes[j], b'+' | b'-') {
            j += 1;
        }
        let exp_start = j;
        while j < bytes.len() && bytes[j].is_ascii_digit() {
            j += 1;
        }
        if j > exp_start {
            i = j;
        }
    }
    // "5." and ".5" are numbers to JavaScript and to Rust alike
    s[..i].parse::<f64>().unwrap_or(f64::NAN)
}

/// `Number(s)`: the whole string must be a number (white space around it aside); an empty
/// string is 0; hex, octal and binary literals are read; anything else is NaN.
pub fn to_number(s: &str) -> f64 {
    let s = trim(s);
    if s.is_empty() {
        return 0.0;
    }
    let lower = s.as_bytes();
    if lower.len() > 2 && lower[0] == b'0' {
        let radix = match lower[1] {
            b'x' | b'X' => Some(16),
            b'o' | b'O' => Some(8),
            b'b' | b'B' => Some(2),
            _ => None,
        };
        if let Some(radix) = radix {
            return u64::from_str_radix(&s[2..], radix).map_or(f64::NAN, |v| v as f64);
        }
    }
    match s {
        "Infinity" | "+Infinity" => return f64::INFINITY,
        "-Infinity" => return f64::NEG_INFINITY,
        _ => {}
    }
    // Rust also reads "inf", "nan" and "infinity", which are no numbers to JavaScript
    let valid = s.bytes().all(|b| b.is_ascii_digit() || matches!(b, b'+' | b'-' | b'.' | b'e' | b'E'));
    if !valid {
        return f64::NAN;
    }
    s.parse::<f64>().unwrap_or(f64::NAN)
}

/// `String(x)` for a number: "8" for 8.0, "0.1", "1e+21".
pub fn number_to_string(x: f64) -> String {
    ryu_js::Buffer::new().format(x).to_owned()
}

/// A number as a JSON value that also prints and compares as JavaScript's does: a whole
/// number is an integer (8, not 8.0), NaN and the infinities are `null`.
pub fn num(x: f64) -> Value {
    if !x.is_finite() {
        return Value::Null;
    }
    if x.fract() == 0.0 && x.abs() < 9.007_199_254_740_992e15 {
        return Value::from(x as i64);
    }
    serde_json::Number::from_f64(x).map_or(Value::Null, Value::Number)
}

/// Writes numbers as JavaScript does: 8 for 8.0, 0.000001 and 1e+21 where Rust would write
/// 1e-6 and 1e21.
struct JsNumbers;

impl serde_json::ser::Formatter for JsNumbers {
    fn write_f32<W: ?Sized + std::io::Write>(&mut self, writer: &mut W, value: f32) -> std::io::Result<()> {
        self.write_f64(writer, f64::from(value))
    }

    fn write_f64<W: ?Sized + std::io::Write>(&mut self, writer: &mut W, value: f64) -> std::io::Result<()> {
        writer.write_all(ryu_js::Buffer::new().format_finite(value).as_bytes())
    }
}

/// `JSON.stringify(value)`: the one way JSON is written, for an answer and for a stored
/// column alike. Fields keep the order they were declared or inserted in.
pub fn json(value: &(impl serde::Serialize + ?Sized)) -> String {
    String::from_utf8(json_bytes(value)).expect("JSON is UTF-8")
}

/// [`json`] as bytes.
pub fn json_bytes(value: &(impl serde::Serialize + ?Sized)) -> Vec<u8> {
    let mut out = Vec::with_capacity(256);
    let mut serializer = serde_json::Serializer::with_formatter(&mut out, JsNumbers);
    value.serialize(&mut serializer).expect("a value of maps, lists, strings and numbers is always JSON");
    out
}

/// The characters `encodeURIComponent` leaves as they are, besides letters and digits.
const COMPONENT: &percent_encoding::AsciiSet =
    &percent_encoding::NON_ALPHANUMERIC.remove(b'-').remove(b'_').remove(b'.').remove(b'!').remove(b'~').remove(b'*').remove(b'\'').remove(b'(').remove(b')');

/// `encodeURIComponent(s)`
pub fn encode_uri_component(s: &str) -> String {
    percent_encoding::utf8_percent_encode(s, COMPONENT).to_string()
}

/// `decodeURIComponent(s)`, borrowing `s` when it contains no `%` escapes.
pub fn decode_uri_component_cow(s: &str) -> Option<Cow<'_, str>> {
    let bytes = s.as_bytes();
    let Some(first) = bytes.iter().position(|&b| b == b'%') else {
        return Some(Cow::Borrowed(s));
    };
    let mut i = first;
    while let Some(found) = bytes[i..].iter().position(|&b| b == b'%') {
        let at = i + found;
        let escape = bytes.get(at + 1..at + 3)?;
        if !escape.iter().all(u8::is_ascii_hexdigit) {
            return None;
        }
        i = at + 3;
    }
    percent_encoding::percent_decode_str(s).decode_utf8().ok()
}

/// `decodeURIComponent(s)`: `None` where JavaScript throws (a broken escape, or bytes that
/// are no UTF-8).
pub fn decode_uri_component(s: &str) -> Option<String> {
    decode_uri_component_cow(s).map(Cow::into_owned)
}

#[cfg(test)]
#[path = "js_test.rs"]
mod tests;
