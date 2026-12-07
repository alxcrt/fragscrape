//! The prices search results quote for a perfume, of shops whose pages could not be read:
//! the sizes and amounts in a result's snippet, each amount with the size beside it, kept
//! only where two retailers agree or the shop is the house's own (webSnippets.ts).
//!
//! The TypeScript read a snippet with patterns built from every sign and code of a
//! currency its Node knows. Those patterns are followed here by hand, on the text as
//! UTF-16 code units (which is what they counted positions and distances in): each
//! function below names the pattern it stands for and tries what the pattern tried, in
//! the pattern's order, so that it finds the same amounts at the same places
//! (tests/golden/web_snippets/).

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

use indexmap::IndexMap;
use serde::{Deserialize, Serialize};
use url::Url;

use crate::catalog::markets::market_currency;
use crate::catalog::normalize::{OtherProduct, normalize_text, other_product, tokens_of};
use crate::catalog::prices::{BOTTLE_ML, MAX_PRICE, Offer, Rates, SIZE_IN_TEXT, convert, link_path_tokens};
use crate::catalog::web_discovery::{SearchEvidence, address, hostname, path_as_node_writes, registrable};
use crate::catalog::web_offers::{distinct_offers, house_shop, market_offers, storefront};
use crate::catalog::web_products::{JudgeAsk, PreparedSold};
use crate::js;

/// How the reading of a page ended, of the pages whose search results may be quoted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SnippetStatus {
    /// The page gave no answer that could be read
    Unread,
    /// The page was read and what it records is no offer of the perfume
    Refused,
}

/// A page that was tried, and how that ended.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SnippetPage {
    pub url: String,
    pub status: SnippetStatus,
}

// ---------- the signs of money ----------

/// Every sign of a currency, in lower case, with the currencies it may stand for: a
/// currency's symbol, its narrow symbol and its code as `Intl.NumberFormat` writes them in
/// international English (the TypeScript asked its Node 22, ICU 78; tools/golden/web_snippets.cjs
/// lists them from there). In the order the TypeScript met them, by currency.
const SIGNS: [(&str, &str); 231] = [
    ("aed", "AED"),
    ("afn", "AFN"),
    ("\u{60b}", "AFN"),
    ("all", "ALL"),
    ("amd", "AMD"),
    ("\u{58f}", "AMD"),
    ("ang", "ANG"),
    ("aoa", "AOA"),
    ("kz", "AOA"),
    ("ars", "ARS"),
    ("$", "ARS AUD BBD BMD BND BSD BZD CAD CLP COP CUC CUP DOP FJD GYD HKD JMD KYD LRD MXN NAD NZD SBD SGD SRD TTD TWD USD UYU XCD"),
    ("a$", "AUD"),
    ("aud", "AUD"),
    ("awg", "AWG"),
    ("azn", "AZN"),
    ("₼", "AZN"),
    ("bam", "BAM"),
    ("km", "BAM"),
    ("bbd", "BBD"),
    ("bdt", "BDT"),
    ("\u{9f3}", "BDT"),
    ("bgn", "BGN"),
    ("bhd", "BHD"),
    ("bif", "BIF"),
    ("bmd", "BMD"),
    ("bnd", "BND"),
    ("bob", "BOB"),
    ("bs", "BOB"),
    ("r$", "BRL"),
    ("brl", "BRL"),
    ("bsd", "BSD"),
    ("btn", "BTN"),
    ("bwp", "BWP"),
    ("p", "BWP"),
    ("byn", "BYN"),
    ("bzd", "BZD"),
    ("ca$", "CAD"),
    ("cad", "CAD"),
    ("cdf", "CDF"),
    ("chf", "CHF"),
    ("clp", "CLP"),
    ("cn¥", "CNY"),
    ("¥", "CNY JPY"),
    ("cny", "CNY"),
    ("cop", "COP"),
    ("crc", "CRC"),
    ("₡", "CRC"),
    ("cuc", "CUC"),
    ("cup", "CUP"),
    ("cve", "CVE"),
    ("czk", "CZK"),
    ("kč", "CZK"),
    ("djf", "DJF"),
    ("dkk", "DKK"),
    ("kr", "DKK ISK NOK SEK"),
    ("dop", "DOP"),
    ("dzd", "DZD"),
    ("egp", "EGP"),
    ("e£", "EGP"),
    ("ern", "ERN"),
    ("etb", "ETB"),
    ("€", "EUR"),
    ("eur", "EUR"),
    ("fjd", "FJD"),
    ("fkp", "FKP"),
    ("£", "FKP GBP GIP SHP SSP SYP"),
    ("gbp", "GBP"),
    ("gel", "GEL"),
    ("₾", "GEL"),
    ("ghs", "GHS"),
    ("gh₵", "GHS"),
    ("gip", "GIP"),
    ("gmd", "GMD"),
    ("gnf", "GNF"),
    ("fg", "GNF"),
    ("gtq", "GTQ"),
    ("q", "GTQ"),
    ("gyd", "GYD"),
    ("hk$", "HKD"),
    ("hkd", "HKD"),
    ("hnl", "HNL"),
    ("l", "HNL"),
    ("hrk", "HRK"),
    ("kn", "HRK"),
    ("htg", "HTG"),
    ("huf", "HUF"),
    ("ft", "HUF"),
    ("idr", "IDR"),
    ("rp", "IDR"),
    ("₪", "ILS"),
    ("ils", "ILS"),
    ("₹", "INR"),
    ("inr", "INR"),
    ("iqd", "IQD"),
    ("irr", "IRR"),
    ("isk", "ISK"),
    ("jmd", "JMD"),
    ("jod", "JOD"),
    ("jp¥", "JPY"),
    ("jpy", "JPY"),
    ("kes", "KES"),
    ("kgs", "KGS"),
    ("\u{20c0}", "KGS"),
    ("khr", "KHR"),
    ("\u{17db}", "KHR"),
    ("kmf", "KMF"),
    ("cf", "KMF"),
    ("kpw", "KPW"),
    ("₩", "KPW KRW"),
    ("krw", "KRW"),
    ("kwd", "KWD"),
    ("kyd", "KYD"),
    ("kzt", "KZT"),
    ("₸", "KZT"),
    ("lak", "LAK"),
    ("₭", "LAK"),
    ("lbp", "LBP"),
    ("l£", "LBP"),
    ("lkr", "LKR"),
    ("rs", "LKR MUR NPR PKR"),
    ("lrd", "LRD"),
    ("lsl", "LSL"),
    ("lyd", "LYD"),
    ("mad", "MAD"),
    ("mdl", "MDL"),
    ("mga", "MGA"),
    ("ar", "MGA"),
    ("mkd", "MKD"),
    ("mmk", "MMK"),
    ("k", "MMK"),
    ("mnt", "MNT"),
    ("₮", "MNT"),
    ("mop", "MOP"),
    ("mru", "MRU"),
    ("mur", "MUR"),
    ("mvr", "MVR"),
    ("mwk", "MWK"),
    ("mx$", "MXN"),
    ("mxn", "MXN"),
    ("myr", "MYR"),
    ("rm", "MYR"),
    ("mzn", "MZN"),
    ("nad", "NAD"),
    ("ngn", "NGN"),
    ("₦", "NGN"),
    ("nio", "NIO"),
    ("c$", "NIO"),
    ("nok", "NOK"),
    ("npr", "NPR"),
    ("nz$", "NZD"),
    ("nzd", "NZD"),
    ("omr", "OMR"),
    ("pab", "PAB"),
    ("pen", "PEN"),
    ("pgk", "PGK"),
    ("₱", "PHP"),
    ("php", "PHP"),
    ("pkr", "PKR"),
    ("pln", "PLN"),
    ("zł", "PLN"),
    ("pyg", "PYG"),
    ("₲", "PYG"),
    ("qar", "QAR"),
    ("ron", "RON"),
    ("lei", "RON"),
    ("rsd", "RSD"),
    ("rub", "RUB"),
    ("₽", "RUB"),
    ("rwf", "RWF"),
    ("rf", "RWF"),
    ("sar", "SAR"),
    ("sbd", "SBD"),
    ("scr", "SCR"),
    ("sdg", "SDG"),
    ("sek", "SEK"),
    ("sgd", "SGD"),
    ("shp", "SHP"),
    ("sle", "SLE"),
    ("sll", "SLL"),
    ("sos", "SOS"),
    ("srd", "SRD"),
    ("ssp", "SSP"),
    ("stn", "STN"),
    ("db", "STN"),
    ("svc", "SVC"),
    ("syp", "SYP"),
    ("szl", "SZL"),
    ("thb", "THB"),
    ("\u{e3f}", "THB"),
    ("tjs", "TJS"),
    ("tmt", "TMT"),
    ("tnd", "TND"),
    ("top", "TOP"),
    ("t$", "TOP"),
    ("try", "TRY"),
    ("₺", "TRY"),
    ("ttd", "TTD"),
    ("nt$", "TWD"),
    ("twd", "TWD"),
    ("tzs", "TZS"),
    ("uah", "UAH"),
    ("₴", "UAH"),
    ("ugx", "UGX"),
    ("us$", "USD"),
    ("usd", "USD"),
    ("uyu", "UYU"),
    ("uzs", "UZS"),
    ("ves", "VES"),
    ("₫", "VND"),
    ("vnd", "VND"),
    ("vuv", "VUV"),
    ("wst", "WST"),
    ("fcfa", "XAF"),
    ("xaf", "XAF"),
    ("ec$", "XCD"),
    ("xcd", "XCD"),
    ("cg.", "XCG"),
    ("xcg", "XCG"),
    ("xdr", "XDR"),
    ("f\u{202f}cfa", "XOF"),
    ("xof", "XOF"),
    ("cfpf", "XPF"),
    ("xpf", "XPF"),
    ("xsu", "XSU"),
    ("yer", "YER"),
    ("zar", "ZAR"),
    ("r", "ZAR"),
    ("zmw", "ZMW"),
    ("zk", "ZMW"),
    ("zwg", "ZWG"),
    ("zwl", "ZWL"),
];

/// The two letters at the end of a host that stand for a region under another code:
/// "uk" is GB, as `Intl.Locale` says of the TypeScript's Node (the same generator lists them).
const REGIONS_NOW: [(&str, &str); 27] = [
    ("an", "CW"),
    ("bu", "MM"),
    ("cs", "RS"),
    ("ct", "KI"),
    ("dd", "DE"),
    ("dy", "BJ"),
    ("fq", "AQ"),
    ("fx", "FR"),
    ("hv", "BF"),
    ("jt", "UM"),
    ("mi", "UM"),
    ("nh", "VU"),
    ("nq", "AQ"),
    ("nt", "SA"),
    ("pc", "FM"),
    ("pu", "UM"),
    ("pz", "PA"),
    ("qu", "EU"),
    ("rh", "ZW"),
    ("su", "RU"),
    ("tp", "TL"),
    ("uk", "GB"),
    ("vd", "VN"),
    ("wk", "UM"),
    ("yd", "YE"),
    ("yu", "RS"),
    ("zr", "CD"),
];

const SPACE: u16 = b' ' as u16;
/// "§": where a heading starts in a text made plain
const SECTION: u16 = 0xa7;
/// "−", the minus sign
const MINUS: u16 = 0x2212;

/// `\d`
const fn digit(unit: u16) -> bool {
    unit >= b'0' as u16 && unit <= b'9' as u16
}

/// `[a-z]`
const fn lower(unit: u16) -> bool {
    unit >= b'a' as u16 && unit <= b'z' as u16
}

/// `[a-zà-ÿ]`
const fn letter(unit: u16) -> bool {
    lower(unit) || (unit >= 0xe0 && unit <= 0xff)
}

/// `[.,]`
const fn point(unit: u16) -> bool {
    unit == b'.' as u16 || unit == b',' as u16
}

/// `[-–—]`
const fn dash(unit: u16) -> bool {
    unit == b'-' as u16 || unit == 0x2013 || unit == 0x2014
}

const fn space(unit: u16) -> bool {
    unit == SPACE
}

/// The code unit at a place; past the end, one that is no digit, letter, space or mark.
fn unit(text: &[u16], at: usize) -> u16 {
    text.get(at).copied().unwrap_or(0)
}

/// How many digits stand at a place (`\d*`).
fn digits(text: &[u16], at: usize) -> usize {
    text.get(at..).map_or(0, |rest| rest.iter().take_while(|unit| digit(**unit)).count())
}

/// Whether a word of ASCII stands at a place.
fn stands(text: &[u16], at: usize, word: &[u8]) -> bool {
    text.get(at..at + word.len()).is_some_and(|there| there.iter().zip(word).all(|(unit, byte)| *unit == u16::from(*byte)))
}

/// Where a pattern goes on after a character that may stand there (`x?`): past it first,
/// when it does, then before it.
fn optional(text: &[u16], at: usize, takes: fn(u16) -> bool) -> impl Iterator<Item = usize> {
    text.get(at).is_some_and(|unit| takes(*unit)).then_some(at + 1).into_iter().chain(std::iter::once(at))
}

/// One sign of a currency.
struct Sign {
    /// As the table writes it, in lower case
    text: &'static str,
    units: Vec<u16>,
    /// A sign of letters stands as a word of its own: "19 résultats" holds no rand ("r").
    /// No letter before one that starts with a letter,
    word_start: bool,
    /// and none after one that ends with a letter
    word_end: bool,
}

/// The signs that stand at one place, the longest first: where each ends, and its text.
#[derive(Default)]
struct SignsAt {
    found: [(usize, &'static str); 5],
    count: usize,
}

impl SignsAt {
    fn iter(&self) -> impl Iterator<Item = (usize, &'static str)> + '_ {
        self.found[..self.count].iter().copied()
    }
}

/// Stack-allocated currency markers attached to an [`Amount`] (at most 3: sign, code_before, code_after).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Markers {
    items: [&'static str; 3],
    len: u8,
}

impl Markers {
    #[inline]
    fn from_parts(sign: &'static str, a: Option<&'static str>, b: Option<&'static str>) -> Self {
        let mut items = [""; 3];
        items[0] = sign;
        let mut len = 1u8;
        if let Some(m) = a {
            items[usize::from(len)] = m;
            len += 1;
        }
        if let Some(m) = b {
            items[usize::from(len)] = m;
            len += 1;
        }
        Self { items, len }
    }

    #[inline]
    fn as_slice(&self) -> &[&'static str] {
        &self.items[..usize::from(self.len)]
    }

    #[cfg(test)]
    #[inline]
    fn iter(&self) -> std::slice::Iter<'_, &'static str> {
        self.as_slice().iter()
    }
}

/// An amount of money found in a text: a figure with the sign of a currency before or
/// after it, and a currency's code beside that where one stands.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Amount {
    start: usize,
    end: usize,
    /// Where its figure stands
    figure: (usize, usize),
    /// What says the currency: the sign, then the codes
    markers: Markers,
}

#[inline]
fn has_digit_within(text: &[u16], start: usize, window: usize) -> bool {
    text[start..text.len().min(start + window)].iter().any(|&u| digit(u))
}

/// What the patterns were built from: every sign and code of a currency, by where it may stand.
struct Money {
    signs: Vec<Sign>,
    /// For each ASCII character the signs that start with it, the longest first: the order
    /// the pattern lists them in, so the order it tries them in
    ascii: Vec<Vec<u16>>,
    /// The same for every other character a sign starts with, in the characters' order
    others: Vec<(u16, Vec<u16>)>,
    /// For every three letters which code they are, counted from one; 0 where they are none
    codes: Vec<u8>,
    code_names: Vec<&'static str>,
    /// The currencies each sign and code may stand for
    means: HashMap<&'static str, &'static str>,
    /// What stands before a figure that is not the price ([`NOT_THE_PRICE`]), as code units
    not_prices: Vec<Vec<u16>>,
}

/// The codes of the currencies, in lower case, in the table's order: the signs that are
/// the code of a currency they stand for.
fn codes() -> impl Iterator<Item = &'static str> {
    SIGNS.iter().filter(|(sign, means)| sign.len() == 3 && means.split(' ').any(|code| code.eq_ignore_ascii_case(sign))).map(|(sign, _)| *sign)
}

static MONEY: LazyLock<Money> = LazyLock::new(|| {
    let signs: Vec<Sign> = SIGNS
        .iter()
        .map(|(text, _)| Sign {
            text,
            units: text.encode_utf16().collect(),
            word_start: text.as_bytes().first().is_some_and(u8::is_ascii_lowercase),
            word_end: text.as_bytes().last().is_some_and(u8::is_ascii_lowercase),
        })
        .collect();
    // The longest first; those of one length in the table's order
    let mut order: Vec<usize> = (0..signs.len()).collect();
    order.sort_by_key(|index| std::cmp::Reverse(signs[*index].units.len()));
    let mut ascii = vec![Vec::new(); 128];
    let mut others: Vec<(u16, Vec<u16>)> = Vec::new();
    for index in order {
        let Some(&first) = signs[index].units.first() else { continue };
        if first < 128 {
            ascii[usize::from(first)].push(index as u16);
        } else {
            match others.binary_search_by_key(&first, |(unit, _)| *unit) {
                Ok(place) => others[place].1.push(index as u16),
                Err(place) => others.insert(place, (first, vec![index as u16])),
            }
        }
    }
    let code_names: Vec<&'static str> = codes().collect();
    let mut places = vec![0u8; 26 * 26 * 26];
    for (index, code) in code_names.iter().enumerate() {
        let place = code.bytes().fold(0, |place, letter| place * 26 + usize::from(letter - b'a'));
        places[place] = index as u8 + 1;
    }
    Money {
        signs,
        ascii,
        others,
        codes: places,
        code_names,
        means: SIGNS.iter().copied().collect(),
        not_prices: NOT_THE_PRICE.iter().map(|words| words.encode_utf16().collect()).collect(),
    }
});

impl Money {
    /// The signs that stand at a place, the longest first: the pattern's `(?:SIGN|SIGN|…)`,
    /// each sign of letters with `(?<![a-zà-ÿ])` before it or `(?![a-zà-ÿ])` after it.
    fn signs_at(&self, text: &[u16], at: usize) -> SignsAt {
        let mut signs = SignsAt::default();
        let Some(&first) = text.get(at) else { return signs };
        let after_letter = at > 0 && letter(text[at - 1]);
        let starting = if first < 128 {
            // Most of a text is letters inside words, where no sign of letters starts
            if after_letter && lower(first) {
                return signs;
            }
            &self.ascii[usize::from(first)]
        } else {
            match self.others.binary_search_by_key(&first, |(unit, _)| *unit) {
                Ok(place) => &self.others[place].1,
                Err(_) => return signs,
            }
        };
        for index in starting {
            let sign = &self.signs[usize::from(*index)];
            let end = at + sign.units.len();
            if !(sign.word_start && after_letter)
                && text.get(at..end) == Some(&sign.units[..])
                && !(sign.word_end && letter(unit(text, end)))
                && signs.count < signs.found.len()
            {
                signs.found[signs.count] = (end, sign.text);
                signs.count += 1;
            }
        }
        signs
    }

    /// The code of a currency that stands at a place (`(?:aed|afn|…)`).
    fn code_at(&self, text: &[u16], at: usize) -> Option<&'static str> {
        let place = text.get(at..at + 3)?.iter().try_fold(0, |place, unit| lower(*unit).then(|| place * 26 + usize::from(*unit - u16::from(b'a'))))?;
        match self.codes[place] {
            0 => None,
            index => self.code_names.get(usize::from(index) - 1).copied(),
        }
    }

    /// A code after an amount, and where the amount ends with it:
    /// `(?: ?(?<codeAfter>CODES)(?![a-zà-ÿ]))?`.
    fn code_after(&self, text: &[u16], at: usize) -> (usize, Option<&'static str>) {
        for start in optional(text, at, space) {
            if let Some(code) = self.code_at(text, start)
                && !letter(unit(text, start + 3))
            {
                return (start + 3, Some(code));
            }
        }
        (at, None)
    }

    /// The amount that starts at a place, as the pattern finds it there:
    /// `(?:(?<![a-zà-ÿ])(?<codeBefore>CODES) ?)?(?<before>SIGN) ?(?<prefix>FIGURE)(?: ?(?<codeAfter>CODES)(?![a-zà-ÿ]))?`
    /// or else `(?<suffix>FIGURE) ?(?<after>SIGN)(?: ?(?<suffixCode>CODES)(?![a-zà-ÿ]))?`.
    fn amount_at(&self, text: &[u16], start: usize) -> Option<Amount> {
        if digit(unit(text, start)) {
            // The figure first: no sign and no code starts with a digit
            let mut amount = None;
            figure(text, start, |figure_end| {
                for sign_start in optional(text, figure_end, space) {
                    // Nothing after the sign can fail: the longest sign that stands there is taken
                    if let Some((sign_end, sign)) = self.signs_at(text, sign_start).iter().next() {
                        let (end, code) = self.code_after(text, sign_end);
                        amount = Some(Amount { start, end, figure: (start, figure_end), markers: Markers::from_parts(sign, code, None) });
                        return true;
                    }
                }
                false
            });
            return amount;
        }
        // Prefix form: max codeBefore (3) + space (1) + max sign (5) + space (1) = 10 units before first digit
        if !has_digit_within(text, start, 11) {
            return None;
        }
        // The sign first, with a code before it or without
        let code = if start > 0 && letter(text[start - 1]) { None } else { self.code_at(text, start) };
        let with_code = code.into_iter().flat_map(|code| optional(text, start + 3, space).map(move |sign_start| (Some(code), sign_start)));
        for (code_before, sign_start) in with_code.chain(std::iter::once((None, start))) {
            for (sign_end, sign) in self.signs_at(text, sign_start).iter() {
                for figure_start in optional(text, sign_end, space) {
                    // Nothing after the figure can fail: the first end the figure finds is taken
                    let mut figure_end = None;
                    figure(text, figure_start, |end| {
                        figure_end = Some(end);
                        true
                    });
                    if let Some(figure_end) = figure_end {
                        let (end, code_after) = self.code_after(text, figure_end);
                        let markers = Markers::from_parts(sign, code_before, code_after);
                        return Some(Amount { start, end, figure: (figure_start, figure_end), markers });
                    }
                }
            }
        }
        None
    }

    /// Every amount of money in a text, from its start to its end, none inside another
    /// (the pattern's `matchAll`).
    fn amounts(&self, text: &[u16]) -> Vec<Amount> {
        let mut found = Vec::new();
        let mut at = 0;
        while at < text.len() {
            match self.amount_at(text, at) {
                Some(amount) => {
                    at = amount.end.max(at + 1);
                    found.push(amount);
                }
                None => at += 1,
            }
        }
        found
    }

    /// Where a price per measure that starts at a place ends ("53.17 EUR/100ml", "9,99 €
    /// pro 100 ml", "(90 EUR / l)": what a litre or a hundred millilitres cost is no
    /// bottle's price):
    /// `(?:(?<!\d ?)SIGN ?)?\d[\d., ]*(?: ?SIGN)? ?(?:/|pro|per|je|par|al|por) ?\d*[.,]?\d* ?(?:ml|cl|l|liter|litre|litro|oz|fl\.? ?oz|kg|g)(?![a-z])`.
    fn per_measure_at(&self, text: &[u16], start: usize) -> Option<usize> {
        // Max sign (5) + optional space (1) before the leading digit
        if !has_digit_within(text, start, 7) {
            return None;
        }
        // Where the number may start: after a sign, with a space or without, or, last, right here
        // (five signs at most stand at one place, each with a space after it or without)
        let mut starts = [start; 11];
        let mut count = 0;
        let after_number = start > 0 && (digit(text[start - 1]) || (text[start - 1] == SPACE && start > 1 && digit(text[start - 2])));
        if !after_number {
            for (sign_end, _) in self.signs_at(text, start).iter() {
                for number in optional(text, sign_end, space) {
                    starts[count] = number;
                    count += 1;
                }
            }
        }
        count += 1;
        for &number in &starts[..count] {
            if !digit(unit(text, number)) {
                continue;
            }
            // \d[\d., ]*: all of it, then less
            let more = text[number + 1..].iter().take_while(|unit| digit(**unit) || point(**unit) || **unit == SPACE).count();
            for more in (0..=more).rev() {
                let end = number + 1 + more;
                // (?: ?SIGN)?
                for sign_start in optional(text, end, space) {
                    for (sign_end, _) in self.signs_at(text, sign_start).iter() {
                        if let Some(end) = per_and_measure(text, sign_end) {
                            return Some(end);
                        }
                    }
                }
                if let Some(end) = per_and_measure(text, end) {
                    return Some(end);
                }
            }
        }
        None
    }

    /// Where the price shown at a place ends when it is shown twice with a size right
    /// after ("€25.00€25.0030ml": a page's price beside its selected size's):
    /// `(SIGN ?\d{1,5}[.,]\d{2}|\d{1,5}[.,]\d{2} ?SIGN)\1(?=\d+(?:[.,]\d+)? ?(?:ml|cl|oz)(?![a-z]))`.
    fn shown_twice_at(&self, text: &[u16], start: usize) -> Option<usize> {
        if !has_digit_within(text, start, 7) {
            return None;
        }
        let twice = |end: usize| {
            let again = end + (end - start);
            text.get(end..again) == Some(&text[start..end]) && size_follows(text, again)
        };
        for (sign_end, _) in self.signs_at(text, start).iter() {
            // A space after the sign is taken: no figure starts with one
            let figure = if unit(text, sign_end) == SPACE { sign_end + 1 } else { sign_end };
            if let Some(end) = to_the_cent(text, figure)
                && twice(end)
            {
                return Some(end);
            }
        }
        let figure_end = to_the_cent(text, start)?;
        let sign = if unit(text, figure_end) == SPACE { figure_end + 1 } else { figure_end };
        self.signs_at(text, sign).iter().map(|(end, _)| end).find(|end| twice(*end))
    }

    /// A snippet in one line as its prices are read: plain, without its prices per
    /// measure, a price shown twice before its size shown once.
    fn flat(&self, snippet: &str) -> Vec<u16> {
        let mut text: Vec<u16> = plain(snippet).encode_utf16().collect();
        // Pass 1: strip prices per measure in place (writes at most as many units as read)
        let mut read = 0;
        let mut write = 0;
        while read < text.len() {
            match self.per_measure_at(&text, read) {
                Some(end) => {
                    text[write] = SPACE;
                    write += 1;
                    read = end;
                }
                None => {
                    text[write] = text[read];
                    write += 1;
                    read += 1;
                }
            }
        }
        text.truncate(write);
        // Pass 2: deduplicate prices shown twice before a size, in place
        let mut read = 0;
        let mut write = 0;
        while read < text.len() {
            match self.shown_twice_at(&text, read) {
                Some(end) => {
                    let span = end - read;
                    if write != read {
                        text.copy_within(read..end, write);
                    }
                    write += span;
                    text[write] = SPACE;
                    write += 1;
                    read = end + span;
                }
                None => {
                    text[write] = text[read];
                    write += 1;
                    read += 1;
                }
            }
        }
        text.truncate(write);
        text
    }

    /// Whether what stands before a figure says it is not the price asked now:
    /// `(?<![a-zà-ÿ])(?:uvp|rrp|…)\W{0,3}$` of the 64 code units before it.
    fn not_the_price(&self, before: &[u16]) -> bool {
        for after in 0..=before.len().min(3) {
            let words = &before[..before.len() - after];
            // \W{0,3}: up to three that are no letter of ASCII, digit or "_"
            if after > 0 && matches!(char::from_u32(u32::from(before[words.len()])), Some(c) if c.is_ascii_alphanumeric() || c == '_') {
                break;
            }
            let said = self
                .not_prices
                .iter()
                .any(|word| word.last() == words.last() && words.ends_with(word) && !(words.len() > word.len() && letter(words[words.len() - word.len() - 1])));
            if said {
                return true;
            }
        }
        false
    }
}

/// The ends of the figures that start at a place, asked in the order the pattern tries
/// them until `ends` takes one: "90", "1.090,50", "1 090", "90,5", "90.-", "90,–".
/// `(?<![\d.,−-])\d{1,5}(?:[., ]\d{3}(?!\d))*(?:[.,]\d{1,2}|[.,] ?[-–—])?(?![\d.,])`.
fn figure(text: &[u16], at: usize, mut ends: impl FnMut(usize) -> bool) -> bool {
    if at > 0 && matches!(text[at - 1], before if digit(before) || point(before) || before == MINUS || before == u16::from(b'-')) {
        return false;
    }
    // \d{1,5}: all the digits there are (what follows a digit left out is a digit, which nothing after takes)
    let whole = digits(text, at);
    if !(1..=5).contains(&whole) {
        return false;
    }
    // (?:[., ]\d{3}(?!\d))*: thousands, as many as stand there, then fewer
    let thousands = |groups: usize| {
        let at = at + whole + 4 * groups;
        (point(unit(text, at)) || unit(text, at) == SPACE) && digits(text, at + 1) == 3
    };
    let mut groups = 0;
    while thousands(groups) {
        groups += 1;
    }
    // (?![\d.,])
    let free = |end: usize| !matches!(unit(text, end), after if digit(after) || point(after));
    for groups in (0..=groups).rev() {
        let end = at + whole + 4 * groups;
        if point(unit(text, end)) {
            // [.,]\d{1,2}: two digits, then one
            for cents in [2, 1] {
                if digits(text, end + 1) >= cents && free(end + 1 + cents) && ends(end + 1 + cents) {
                    return true;
                }
            }
            // [.,] ?[-–—]
            let dashed = if unit(text, end + 1) == SPACE { end + 2 } else { end + 1 };
            if dash(unit(text, dashed)) && free(dashed + 1) && ends(dashed + 1) {
                return true;
            }
        }
        if free(end) && ends(end) {
            return true;
        }
    }
    false
}

/// The amount a figure is: "1.090,50" is 1090.5, "90,–" is 90.
fn price_of(figure: &[u16]) -> f64 {
    // Without `[.,] ?[-–—]` at its end
    let mut raw = figure;
    if let [rest @ .., last] = raw
        && dash(*last)
    {
        let rest = rest.strip_suffix(&[SPACE]).unwrap_or(rest);
        if let [rest @ .., mark] = rest
            && point(*mark)
        {
            raw = rest;
        }
    }
    // `[.,](\d{1,2})$`: the cents
    let cents = match raw {
        [.., mark, a, b] if point(*mark) && digit(*a) && digit(*b) => 2,
        [.., mark, a] if point(*mark) && digit(*a) => 1,
        _ => 0,
    };
    let whole = if cents == 0 { raw } else { &raw[..raw.len() - cents - 1] };
    // Figures contain only ASCII digits, dots, commas, and spaces
    let mut buf = [0u8; 32];
    let mut len = 0usize;
    let mut overflow: Option<Vec<u16>> = None;
    let mut push_u16 = |u: u16| {
        if let Some(v) = overflow.as_mut() {
            v.push(u);
        } else if u < 128 && len < buf.len() {
            buf[len] = u as u8;
            len += 1;
        } else {
            let mut v: Vec<u16> = buf[..len].iter().map(|&b| u16::from(b)).collect();
            v.push(u);
            overflow = Some(v);
        }
    };
    for &u in whole {
        if !(point(u) || u == SPACE) {
            push_u16(u);
        }
    }
    if cents > 0 {
        push_u16(u16::from(b'.'));
        for &u in &raw[raw.len() - cents..] {
            push_u16(u);
        }
    }
    match overflow {
        Some(v) => js::to_number(&String::from_utf16_lossy(&v)),
        None => js::to_number(std::str::from_utf8(&buf[..len]).unwrap_or_default()),
    }
}

/// Where "per" and the measure that follow a price end:
/// ` ?(?:/|pro|per|je|par|al|por) ?\d*[.,]?\d* ?(?:ml|cl|…)(?![a-z])`.
fn per_and_measure(text: &[u16], at: usize) -> Option<usize> {
    for word in optional(text, at, space) {
        let per = match unit(text, word) {
            47 => 1,
            _ if stands(text, word, b"pro") || stands(text, word, b"per") || stands(text, word, b"par") || stands(text, word, b"por") => 3,
            _ if stands(text, word, b"je") || stands(text, word, b"al") => 2,
            _ => continue,
        };
        // ` ?\d*[.,]?\d* ?`: each takes all it can, then less
        for number in optional(text, word + per, space) {
            for whole in (0..=digits(text, number)).rev() {
                for part in optional(text, number + whole, point) {
                    for parts in (0..=digits(text, part)).rev() {
                        for measure in optional(text, part + parts, space) {
                            if let Some(end) = measure_at(text, measure) {
                                return Some(end);
                            }
                        }
                    }
                }
            }
        }
    }
    None
}

/// Where the measure that stands at a place ends:
/// `(?:ml|cl|l|liter|litre|litro|oz|fl\.? ?oz|kg|g)(?![a-z])`, the first of them no letter follows.
fn measure_at(text: &[u16], at: usize) -> Option<usize> {
    let whole = |end: usize| !lower(unit(text, end));
    let word = |word: &[u8]| (stands(text, at, word) && whole(at + word.len())).then_some(at + word.len());
    let ounces = || {
        // fl\.? ?oz
        let mut end = at + 2;
        end += usize::from(unit(text, end) == u16::from(b'.'));
        end += usize::from(unit(text, end) == SPACE);
        (stands(text, at, b"fl") && stands(text, end, b"oz") && whole(end + 2)).then_some(end + 2)
    };
    word(b"ml")
        .or_else(|| word(b"cl"))
        .or_else(|| word(b"l"))
        .or_else(|| word(b"liter"))
        .or_else(|| word(b"litre"))
        .or_else(|| word(b"litro"))
        .or_else(|| word(b"oz"))
        .or_else(ounces)
        .or_else(|| word(b"kg"))
        .or_else(|| word(b"g"))
}

/// Where a price to the cent that starts at a place ends: `\d{1,5}[.,]\d{2}`.
fn to_the_cent(text: &[u16], at: usize) -> Option<usize> {
    let whole = digits(text, at);
    ((1..=5).contains(&whole) && point(unit(text, at + whole)) && digits(text, at + whole + 1) >= 2).then_some(at + whole + 3)
}

/// Whether a size stands at a place: `\d+(?:[.,]\d+)? ?(?:ml|cl|oz)(?![a-z])`.
fn size_follows(text: &[u16], at: usize) -> bool {
    let whole = digits(text, at);
    if whole == 0 {
        return false;
    }
    let mut end = at + whole;
    if point(unit(text, end)) {
        let part = digits(text, end + 1);
        // A point with no digit after it is no number's, and no unit starts with one
        if part == 0 {
            return false;
        }
        end += 1 + part;
    }
    end += usize::from(unit(text, end) == SPACE);
    (stands(text, end, b"ml") || stands(text, end, b"cl") || stands(text, end, b"oz")) && !lower(unit(text, end + 2))
}

// ---------- what a snippet says ----------

/// What says a bottle cannot be had, in the languages of the shops: the alternatives of
/// `/(?<![a-zà-ÿ])(?:out of stock|sold out|…)(?![a-zà-ÿ])/i`.
const UNAVAILABLE: [&str; 28] = [
    "out of stock",
    "sold out",
    "currently unavailable",
    "not available",
    "no longer available",
    "discontinued",
    "nicht lieferbar",
    "nicht verfügbar",
    "nicht vorrätig",
    "nicht auf lager",
    "nicht mehr lieferbar",
    "nicht mehr verfügbar",
    "nicht mehr vorrätig",
    "nicht mehr auf lager",
    "ausverkauft",
    "derzeit nicht",
    "vergriffen",
    "épuisé",
    "rupture de stock",
    "indisponible",
    "victime de son succès",
    "esaurito",
    "non disponibile",
    "agotado",
    "no disponible",
    "uitverkocht",
    "niet op voorraad",
    "niet leverbaar",
];

/// What a figure is when one of these stands right before it: not the price asked now. A
/// "from" amount is a least price or a threshold ("ab 49 €" for free delivery, "desde 83 €"
/// for another bottle), never what one size costs.
const NOT_THE_PRICE: [&str; 40] = [
    "uvp",
    "rrp",
    "recommended price",
    "recommended retail price",
    "list price",
    "original price",
    "prix de vente conseillé",
    "prix conseillé",
    "statt",
    "anstatt",
    "instead of",
    "was",
    "war",
    "vorher",
    "ancien prix",
    "au lieu de",
    "gratisversand",
    "versand",
    "versandkosten",
    "free shipping",
    "shipping",
    "delivery",
    "livraison offerte",
    "livraison",
    "spedizione",
    "envío",
    "envio",
    "porto",
    "ab",
    "from",
    "starting at",
    "over",
    "über",
    "dès",
    "à partir de",
    "a partir de",
    "desde",
    "a partire da",
    "vanaf",
    "od",
];

/// A character as a pattern that looks past case compares it: a capital letter of ASCII
/// or of Latin-1 as its small one, "Ÿ" as "ÿ", every other as itself (the long s and the
/// Kelvin sign are no "s" and no "k" to such a pattern).
fn folded(c: char) -> char {
    match c {
        'A'..='Z' => c.to_ascii_lowercase(),
        'À'..='Þ' if c != '×' => char::from_u32(c as u32 + 0x20).unwrap_or(c),
        'Ÿ' => 'ÿ',
        _ => c,
    }
}

/// Whether a snippet says the bottle cannot be had ([`UNAVAILABLE`]), in whatever case,
/// as words of their own.
fn unavailable(snippet: &str) -> bool {
    let a_letter = |c: char| matches!(c, 'a'..='z' | 'à'..='ÿ');
    let mut after_letter = false;
    let mut rest = snippet.chars();
    loop {
        let here = rest.as_str();
        let Some(c) = rest.next().map(folded) else { return false };
        if !after_letter && matches!(c, 'o' | 's' | 'c' | 'n' | 'd' | 'a' | 'v' | 'é' | 'r' | 'i' | 'e' | 'u') {
            let said = UNAVAILABLE.iter().any(|words| {
                let mut there = here.chars().map(folded);
                words.chars().all(|c| there.next() == Some(c)) && !there.next().is_some_and(a_letter)
            });
            if said {
                return true;
            }
        }
        after_letter = a_letter(c);
    }
}

/// A text as it is compared: lower case, without crossed-out words and the marks of
/// formatting, in one line; a heading's start stays as "§".
fn plain(text: &str) -> String {
    let lower = text.to_lowercase();
    // `~~[^~]*~~`: what is crossed out (skip copy when no `~~` is present)
    let kept: Cow<'_, str> = if lower.contains("~~") {
        let bytes = lower.as_bytes();
        let mut out = String::with_capacity(lower.len());
        let (mut at, mut copied) = (0, 0);
        while at < bytes.len() {
            if bytes[at] == b'~' && bytes.get(at + 1) == Some(&b'~') {
                // What is crossed out runs to the next "~", and two must stand there
                let close = bytes[at + 2..].iter().position(|byte| *byte == b'~').map(|found| at + 2 + found);
                if let Some(close) = close
                    && bytes.get(close + 1) == Some(&b'~')
                {
                    out.push_str(&lower[copied..at]);
                    out.push(' ');
                    at = close + 2;
                    copied = at;
                    continue;
                }
            }
            at += 1;
        }
        out.push_str(&lower[copied..]);
        Cow::Owned(out)
    } else {
        Cow::Borrowed(&lower)
    };
    // `#+(?= )` is " § ", then `[#*`|]+` and `\s+` are one space each, and none at the ends
    let mut line = String::with_capacity(kept.len());
    fn gap(line: &mut String) {
        if !line.is_empty() && !line.ends_with(' ') {
            line.push(' ');
        }
    }
    let mut rest = kept.chars().peekable();
    while let Some(c) = rest.next() {
        match c {
            '#' => {
                while rest.peek() == Some(&'#') {
                    rest.next();
                }
                gap(&mut line);
                if rest.peek() == Some(&' ') {
                    line.push_str("§ ");
                }
            }
            '*' | '`' | '|' => gap(&mut line),
            c if js::is_space(c) => gap(&mut line),
            c => line.push(c),
        }
    }
    if line.ends_with(' ') {
        line.pop();
    }
    line
}

/// The currency a quoted amount is in: the one every marker beside it may stand for, or,
/// of those, the one of the country the shop's address ends with ("$" at a ".ca" is CAD).
fn currency_of(markers: &[&str], url: &str) -> Option<&'static str> {
    let money = &*MONEY;
    let means = |sign: &str, code: &str| money.means.get(sign).is_some_and(|codes| codes.split(' ').any(|one| one == code));
    let possible: Vec<&'static str> = markers
        .first()
        .and_then(|first| money.means.get(*first))
        .map(|codes| codes.split(' ').filter(|code| markers.iter().all(|sign| means(sign, code))).collect())
        .unwrap_or_default();
    if let [only] = possible[..] {
        return Some(only);
    }
    let host = hostname(url);
    let suffix = host.rsplit('.').next().filter(|suffix| suffix.len() == 2 && suffix.bytes().all(|c| c.is_ascii_lowercase()))?;
    let region = REGIONS_NOW.iter().find(|(old, _)| *old == suffix).map_or_else(|| suffix.to_ascii_uppercase(), |(_, now)| (*now).to_owned());
    let mut local = possible.iter().filter(|code| code.starts_with(&region));
    match (local.next(), local.next()) {
        (Some(code), None) => Some(code),
        _ => None,
    }
}

/// Whether a word of digits is a product's number in trade (a GTIN of 8, 12, 13 or 14
/// digits whose last checks the others): the same on every shop's page of the product.
fn gtin(word: &str) -> bool {
    let digits = word.as_bytes();
    matches!(digits.len(), 8 | 12..=14)
        && digits.iter().all(u8::is_ascii_digit)
        && digits.iter().rev().enumerate().map(|(i, digit)| u32::from(digit - b'0') * if i % 2 == 1 { 3 } else { 1 }).sum::<u32>() % 10 == 0
}

/// The words in a page's address that are a shop's own number for the product: five
/// characters or more with a digit among them, no size ("100ml") and no GTIN.
fn product_ids(url: &str) -> Vec<String> {
    let Ok(at) = Url::parse(url) else { return Vec::new() };
    let path = path_as_node_writes(url, &at).to_ascii_lowercase();
    let a_size = |word: &str| {
        let digits = word.bytes().take_while(u8::is_ascii_digit).count();
        digits > 0 && matches!(&word[digits..], "ml" | "cl" | "oz")
    };
    path.split(|c: char| !(c.is_ascii_lowercase() || c.is_ascii_digit()))
        .filter(|word| word.len() >= 5 && word.bytes().any(|c| c.is_ascii_digit()) && !a_size(word) && !gtin(word))
        .map(str::to_owned)
        .collect()
}

/// The retailer each shop is: domains that share a product id in their addresses are one.
/// Each page is a shop and its address.
fn retailers<'a>(pages: &[(&'a str, &str)]) -> IndexMap<&'a str, &'a str> {
    fn find<'a>(parent: &IndexMap<&'a str, &'a str>, mut shop: &'a str) -> &'a str {
        while let Some(&above) = parent.get(shop)
            && above != shop
        {
            shop = above;
        }
        shop
    }
    let mut parent: IndexMap<&str, &str> = IndexMap::new();
    let mut by_id: HashMap<String, &str> = HashMap::new();
    for &(shop, url) in pages {
        parent.entry(shop).or_insert(shop);
        for id in product_ids(url) {
            // A shop without a name was never seen (no shop here has none)
            match by_id.get(&id).copied().filter(|seen| !seen.is_empty()) {
                Some(seen) => {
                    let (one, other) = (find(&parent, shop), find(&parent, seen));
                    parent.insert(one, other);
                }
                None => {
                    by_id.insert(id, shop);
                }
            }
        }
    }
    parent.keys().map(|shop| (*shop, find(&parent, shop))).collect()
}

/// A size and the price quoted for it.
#[derive(Debug, Clone, PartialEq)]
struct Quote {
    ml: f64,
    price: f64,
    currency: &'static str,
}

/// A size or an amount in a snippet, by where it stands.
struct Token {
    start: usize,
    end: usize,
    /// Of a size: the millilitres, when they are a bottle's
    ml: Option<f64>,
    /// Of an amount: how much, in which currency
    price: Option<(f64, &'static str)>,
}

/// The sizes a snippet quotes prices for, each with its price. An amount pairs with its
/// uniquely nearest adjacent size token.
fn quotes(snippet: &str, url: &str, currency: &str, table: Option<&Rates>) -> Vec<Quote> {
    if unavailable(snippet) {
        return Vec::new();
    }
    let normalized = normalize_text(snippet);
    // `\b(?:samples?|decants?)\b`, of words that end where no letter of ASCII, digit or "_" follows
    let small = |word: &str| matches!(word, "sample" | "samples" | "decant" | "decants");
    if tokens_of(&normalized).any(|word| other_product(word) == Some(OtherProduct::Other))
        || normalized.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_')).any(small)
    {
        return Vec::new();
    }
    let money = &*MONEY;
    let flat = money.flat(snippet);
    let mut tokens: Vec<Token> = Vec::new();
    for found in money.amounts(&flat) {
        if money.not_the_price(&flat[found.start.saturating_sub(64)..found.start]) {
            continue;
        }
        let price = price_of(&flat[found.figure.0..found.figure.1]);
        let quoted =
            currency_of(found.markers.as_slice(), url).filter(|quoted| price > 0.0 && price < MAX_PRICE && convert(price, quoted, currency, table).is_some());
        let Some(quoted) = quoted else { return Vec::new() };
        tokens.push(Token { start: found.start, end: found.end, ml: None, price: Some((price, quoted)) });
    }
    // Without a price there is nothing to quote, whatever the sizes
    if tokens.is_empty() {
        return Vec::new();
    }
    // Use the size reader's own pattern and conversions, including shops' rounded ounce labels.
    let line = String::from_utf16_lossy(&flat);
    // Where a place in the line (in bytes) is in code units; asked from the start on
    let ascii = line.len() == flat.len();
    let (mut bytes, mut units) = (0, 0);
    let mut place = |byte: usize| {
        if ascii {
            return byte;
        }
        units += line[bytes..byte].encode_utf16().count();
        bytes = byte;
        units
    };
    for found in SIZE_IN_TEXT.find_iter(&line) {
        let (start, end) = (place(found.start()), place(found.end()));
        if tokens.iter().any(|token| start < token.end && end > token.start) {
            continue;
        }
        tokens.push(Token { start, end, ml: found.ml(true), price: None });
    }
    tokens.sort_by_key(|token| token.start);
    let mut result = Vec::new();
    for (i, token) in tokens.iter().enumerate() {
        let Some((price, currency)) = token.price else { continue };
        // The nearer of the tokens beside it; none when both are as near
        let left = i.checked_sub(1).map(|before| token.start.saturating_sub(tokens[before].end));
        let right = tokens.get(i + 1).map(|after| after.start.saturating_sub(token.end));
        let j = match (left, right) {
            (Some(left), Some(right)) if left != right => {
                if left < right {
                    i - 1
                } else {
                    i + 1
                }
            }
            (Some(_), None) => i - 1,
            (None, Some(_)) => i + 1,
            _ => return Vec::new(),
        };
        let size = &tokens[j];
        let Some(ml) = size.ml else { return Vec::new() };
        if j > i {
            // A price followed by a list of sizes is the price of whichever the page has selected,
            // which the text does not say: "Pacific Chill 440,00 € Größe - 100ML - 200ML" is the 200 ml one
            let mut listed: Vec<f64> = Vec::new();
            for ml in tokens[j..].iter().map_while(|token| token.ml) {
                if !listed.contains(&ml) {
                    listed.push(ml);
                }
            }
            if listed.len() > 1 {
                continue;
            }
            // ...and so is one whose size opens a section after it, as a list cut short does: "300,00€ ## Taille - 100ml …"
            if flat.get(token.end..size.start).is_some_and(|between| between.contains(&SECTION)) {
                continue;
            }
        }
        if ml >= BOTTLE_ML {
            result.push(Quote { ml, price, currency });
        }
    }
    result
}

/// A quoted offer with what it is compared by.
struct Quoted {
    offer: Offer,
    /// Its price in the market's currency, in cents
    value: f64,
    /// Whether its shop is the house's own
    house: bool,
    /// The name of its shop's domain
    label: String,
}

/// The offers search results quote for the perfume asked for, of pages that could not be
/// read: `results` are a search's results by page, `pages` the pages tried and how that
/// ended. A result is quoted when its page was not read and none of its readings was
/// refused, its title names the perfume, and its snippet gives sizes with prices. Kept
/// are the offers of the house's own storefronts, and those of other shops where two
/// retailers quote one size within fifteen percent of each other. None of them is
/// verified: no shop's page has confirmed it.
pub fn snippet_offers(results: &IndexMap<String, Vec<SearchEvidence>>, pages: &[SnippetPage], ask: &JudgeAsk<'_>) -> Vec<Offer> {
    let mut unread: HashSet<&str> = pages.iter().filter(|page| page.status == SnippetStatus::Unread).map(|page| page.url.as_str()).collect();
    for page in pages.iter().filter(|page| page.status == SnippetStatus::Refused) {
        unread.remove(page.url.as_str());
    }
    let currency = market_currency(ask.market);
    let brands = [ask.sold.house.clone()];
    let prepared = PreparedSold::new(ask.sold);
    let mut candidates: Vec<Offer> = Vec::new();
    for (url, evidence) in results {
        if !unread.contains(url.as_str()) || address(url).as_deref() != Some(url.as_str()) {
            continue;
        }
        if registrable(&hostname(url)).is_none() {
            continue;
        }
        let shop = storefront(url);
        let link_tokens = link_path_tokens(url);
        for SearchEvidence { title, snippet } in evidence {
            if prepared.identity(std::slice::from_ref(title), &brands, link_tokens.as_deref(), ask).is_some() {
                continue;
            }
            for quote in quotes(snippet, url, currency, ask.table) {
                candidates.push(Offer {
                    shop: shop.clone(),
                    ml: quote.ml,
                    price: quote.price,
                    currency: quote.currency.to_owned(),
                    link: Some(url.clone()),
                    title: Some(js::take(title, 200)),
                    verified: Some(false),
                });
            }
        }
    }
    let preferred: Vec<Quoted> = market_offers(candidates, |offer| offer.currency.as_str(), ask.market, ask.table)
        .into_iter()
        .map(|offer| {
            let link = offer.link.as_deref().unwrap_or("");
            // Every offer here has a rate: a quote without one is none
            let value = js::round(convert(offer.price, &offer.currency, currency, ask.table).unwrap_or(0.0) * 100.0);
            let label = registrable(&hostname(link)).map(|domain| domain.without_suffix.to_owned()).unwrap_or_default();
            Quoted { value, house: house_shop(link, &ask.sold.house), label, offer }
        })
        .collect();
    // The house's own storefronts count alone, each at the price it asks, unless it asks two for one size
    let official = |one: &Quoted| {
        one.house && preferred.iter().all(|other| other.offer.shop != one.offer.shop || other.offer.ml != one.offer.ml || other.value == one.value)
    };
    let pool: Vec<&Quoted> = preferred.iter().filter(|one| official(one)).chain(preferred.iter().filter(|one| !one.house)).collect();
    let sources = retailers(&pool.iter().map(|one| (one.label.as_str(), one.offer.link.as_deref().unwrap_or(""))).collect::<Vec<_>>());
    // For each size the offer of each retailer, or none of a retailer that quotes two prices for it
    let mut sizes: IndexMap<u64, IndexMap<&str, Option<&Quoted>>> = IndexMap::new();
    for &one in &pool {
        let source = sources.get(one.label.as_str()).copied().unwrap_or("");
        let shops = sizes.entry(one.offer.ml.to_bits()).or_default();
        match shops.get_mut(source) {
            None => {
                shops.insert(source, Some(one));
            }
            Some(first) => {
                if first.is_some_and(|first| first.value != one.value) {
                    *first = None;
                }
            }
        }
    }
    let mut kept: Vec<&Quoted> = pool.iter().copied().filter(|one| one.house).collect();
    for shops in sizes.values() {
        let mut offers: Vec<&Quoted> = shops.values().flatten().copied().collect();
        offers.sort_by(|a, b| a.value.total_cmp(&b.value).then_with(|| js::locale_compare(&a.offer.shop, &b.offer.shop)));
        // The largest group within fifteen percent of its lowest price; the first of the largest
        let (mut best_start, mut best_len) = (0usize, 0usize);
        let mut right = 0usize;
        for (i, low) in offers.iter().enumerate() {
            let cap = low.value * 115.0;
            while right < offers.len() && offers[right].value * 100.0 <= cap {
                right += 1;
            }
            let len = right - i;
            if len > best_len {
                best_start = i;
                best_len = len;
            }
        }
        if best_len >= 2 {
            kept.extend(offers[best_start..best_start + best_len].iter().copied().filter(|one| !one.house));
        }
    }
    kept.sort_by(|a, b| {
        js::locale_compare(&a.offer.shop, &b.offer.shop).then_with(|| a.offer.ml.total_cmp(&b.offer.ml)).then_with(|| a.offer.price.total_cmp(&b.offer.price))
    });
    distinct_offers(kept.into_iter().map(|one| one.offer.clone()).collect())
}

#[cfg(test)]
#[path = "web_snippets_test.rs"]
mod tests;
