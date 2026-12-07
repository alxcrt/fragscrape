//! What a perfume costs.
//!
//! Beside each perfume page the first source keeps a page of shop offers: one shop's price
//! for one bottle size per offer, every size on one page. Which shops it lists depends on
//! the country that asks: read from this server they are 8 US online shops, in dollars
//! (a few without a currency sign); read from a server in Germany they are up to 18 German
//! and EU shops, in euros. These are two markets, kept apart. Measured on 28 perfumes with
//! a price in both (2 December 2026, 64 bottle sizes): the converted US price is between 0.54
//! and 2.18 times the EU price (designer perfumes far dearer in the US list, some niche
//! ones far cheaper), and 12 of 18 perfumes no US shop listed had EU offers. So a price is
//! answered from one market's shops, the one that fits the currency asked for, and from
//! the other only when the first has none; the two are never mixed in one figure.
//!
//! One request per perfume and market gives what each size costs there, and it is made
//! only when a price is asked for: offers are stored and read again when a week old.
//!
//! From the offers of one market:
//! - per size, the middle of the shops' prices (a shop counts once per size, with its
//!   one distinct price, or none when its prices conflict), and the lowest and highest;
//! - for a size no shop lists, an estimate scaled from the sizes that are listed.
//!
//! A perfume's offers page also carries what is not that perfume: the "Intense" beside it,
//! a tester, a refill, a gift set with a size on it, the eau de toilette under the parfum.
//! Measured on 46 saved EU lists and 71 stored US records (2 December 2026): 949 offers,
//! of which [`own_offers`] leaves out 22 EU offers. The US records were already stored
//! without shop addresses, so their product identity cannot be checked again here. Of 880
//! shop-size groups, 32 have conflicting prices and are omitted. Of the remaining 225 sizes,
//! `in_line` leaves out 5. Before conflicting groups are omitted, two false 1 ml sizes cost
//! over 15 times the other sizes' estimate; the next-highest ratio is 2.72. [`by_size`]
//! rejects sizes above five times that estimate. These checks do not prove every remaining
//! offer is the right product, especially when its address cannot be read.
//!
//! A price grows with size to the power 0.55 between bottles, and 0.8 towards a sample or
//! travel size. It is scaled from every listed size, weighted by shop count and distance.
//! Re-measured on these saved lists, hiding each retained size in turn: 183 estimates,
//! half within 11% of the listed price, four in five within 24%. This measures consistency
//! with the saved shop prices, not an independent check of what the products really cost.
//!
//! Amounts in another currency use the European Central Bank's daily reference rates
//! (one small file, read a few times a day).
//!
//! Every figure is worked out by the same steps on the same 64-bit numbers as the
//! TypeScript service did, in the same order: a price is rounded to the cent only where
//! it is answered or goes into the history, so one step done another way shows as a cent.

use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::sync::LazyLock;

use futures::future::LocalBoxFuture;
use indexmap::IndexMap;
use regex::Regex;
use rusqlite::params;
use serde::ser::SerializeMap;
use serde::{Deserialize, Serialize, Serializer};
use url::{Position, Url};

use crate::catalog::catalog::{raw_db, run_once};
use crate::catalog::markets::{Market, market_currency};
use crate::catalog::normalize::{OtherProduct, Strength, is_variant_word, normalize_onto, other_product, strength, tokenize, tokens_of};
use crate::catalog::upstream::{PageResponse, Upstream, UpstreamOptions, Urgency};
use crate::errors::{Error, Result};
use crate::html::{Document, selector};
use crate::{clock, js, logger, rt};

const HOUR: i64 = 60 * 60;
const DAY: i64 = 24 * HOUR;

/// Which reading of the stored offers a price answer was made with (`pricingRevision` in
/// the envelope of both price answers, since API 3.0).
///
/// Raise it whenever a stored offer would be read, sized or estimated differently for many
/// perfumes at once: another rule for which offers are a perfume's own, for the size an
/// offer's text names, for which prices are in line, for how a size no shop lists is
/// estimated, for how a figure is rounded or converted. A client that keeps prices
/// compares the number with the one it kept them under, and fetches them again when it is
/// another: nothing else tells it that the same offers now give other figures. Do not
/// raise it for new offers of a perfume (they come with a newer `asOf`), nor for a change
/// that touches a perfume or two.
pub const REVISION: i64 = 4;

/// Whole seconds since 1970
fn now() -> i64 {
    clock::now_seconds()
}

/// An amount to the cent, as it is answered and kept in the history
fn cents(amount: f64) -> f64 {
    js::round_to(amount, 2)
}

/// Whether two numbers are one key of a JavaScript `Map` or one member of a `Set`
fn same_number(a: f64, b: f64) -> bool {
    a == b || (a.is_nan() && b.is_nan())
}

/// A number as a key: one key for what [`same_number`] holds to be the same
pub(crate) fn number_key(x: f64) -> u64 {
    if x == 0.0 {
        0
    } else if x.is_nan() {
        f64::NAN.to_bits()
    } else {
        x.to_bits()
    }
}

/// The order of two numbers in a sort by `a - b`: a difference that is zero or no number
/// decides nothing. A number that is none sorts last, so the order holds whatever comes.
pub(crate) fn by_number(a: f64, b: f64) -> Ordering {
    a.partial_cmp(&b).unwrap_or_else(|| a.is_nan().cmp(&b.is_nan()))
}

// ---------- offers ----------

/// One shop's price for one bottle size.
///
/// Stored as JSON (`market_offers.offers`, `web_offers.offers`) with the keys in the order
/// the TypeScript service wrote them: `shop, ml, price, currency, link` and then `title`,
/// for an offer read from a shop list or from a shop's own page; `ml, price, currency,
/// shop, link, title, verified` for one quoted from a search result (the only kind that
/// says whether it is verified). Read back whatever the order, and with `link` missing.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Offer {
    pub shop: String,
    /// Bottle size in millilitres
    pub ml: f64,
    pub price: f64,
    pub currency: String,
    /// The shop's own page for it, when the offer's link names one
    #[serde(default)]
    pub link: Option<String>,
    /// What that page calls the product, when it was read from the page itself (an offer found by a web search)
    #[serde(default)]
    pub title: Option<String>,
    /// `Some(false)` for a price quoted in a search result that no shop's page has confirmed
    #[serde(default)]
    pub verified: Option<bool>,
}

impl Serialize for Offer {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut map = serializer.serialize_map(None)?;
        // What a search result quotes is written quote first, the shop after it
        let quoted = self.verified.is_some();
        if !quoted {
            map.serialize_entry("shop", &self.shop)?;
        }
        map.serialize_entry("ml", &self.ml)?;
        map.serialize_entry("price", &self.price)?;
        map.serialize_entry("currency", &self.currency)?;
        if quoted {
            map.serialize_entry("shop", &self.shop)?;
        }
        map.serialize_entry("link", &self.link)?;
        if let Some(title) = &self.title {
            map.serialize_entry("title", title)?;
        }
        if let Some(verified) = self.verified {
            map.serialize_entry("verified", &verified)?;
        }
        map.end()
    }
}

/// Every offer of a perfume on one page, whichever size was looked at last.
pub fn offers_url(perfume_url: &str) -> String {
    format!("{perfume_url}/prices?provider=&order=prog_name&reset=1")
}

/// Text every offers page carries, also one without offers
pub const OFFERS_MARK: &str = "prices-header";

/// The currency a price's sign stands for
fn currency_of_sign(sign: &str) -> Option<&'static str> {
    match sign {
        "$" => Some("USD"),
        "€" => Some("EUR"),
        "£" => Some("GBP"),
        _ => None,
    }
}

const ML_PER_OZ: f64 = 29.5735;
/// An ounce size is the round millilitre size it stands for when that is this near (3.4 oz is 100 ml)
const ROUND_WITHIN: f64 = 0.04;
const MAX_ML: f64 = 2000.0;
/// A price of this much or more is no perfume's
pub const MAX_PRICE: f64 = 100_000.0;

/// The unit a size is printed in
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Unit {
    Ml,
    Cl,
    Oz,
}

/// An amount as a bottle size in millilitres, or `None` when it is none.
///
/// Bottles are made in round millilitre sizes, and US shops print them in ounces: rounded
/// ("3.4 oz" for 100 ml) or cut off after one decimal ("1.6 oz" for 50 ml, "1.3 oz" for
/// 40 ml), and some print the millilitres worked back from that ("74 ml" for 75 ml). So an
/// ounce size is the round size its last decimal can stand for, else the round size within
/// 4%; and, on a shop's offer only (`shop_label`), a millilitre size one short of a round
/// one is that round one. Without this the same bottle is two sizes ("74 ml" at one shop,
/// "75 ml" at three). Millilitres printed on a bottle or typed by its owner are taken as
/// they stand: nobody worked those back from ounces.
fn millilitres(amount: f64, unit: Unit, decimals: usize, shop_label: bool) -> Option<f64> {
    let mut ml = if unit == Unit::Cl { amount * 10.0 } else { amount };
    if unit == Unit::Oz {
        ml = amount * ML_PER_OZ;
        // Bottles come in fives of a millilitre. A large one printed in whole ounces is told
        // only roughly, and is the round fifty it stands for ("17 oz" is 500 ml, not 505)
        let step = if decimals == 0 && ml >= 250.0 { 50.0 } else { 5.0 };
        // The round size inside what the printed figure can stand for when it was cut off (1.6 is 1.6 to 1.7)
        let within = (ml / step).ceil() * step;
        let round = js::round(ml / step) * step;
        if ml >= 10.0 && within < (amount + js::pow(10.0, -(decimals as f64))) * ML_PER_OZ {
            ml = within;
        } else if ml >= 10.0 && (round - ml).abs() / ml <= ROUND_WITHIN {
            ml = round;
        }
    } else if shop_label && ml >= 20.0 && ml % 5.0 == 4.0 {
        ml += 1.0;
    }
    ml = if ml < 20.0 { js::round(ml * 2.0) / 2.0 } else { js::round(ml) };
    (ml > 0.0 && ml <= MAX_ML).then_some(ml)
}

/// A printed number as an amount: "3.4", "12,5", ".25"
fn amount_of(printed: &str) -> f64 {
    if printed.contains(',') { js::parse_float(&printed.replacen(',', ".", 1)) } else { js::parse_float(printed) }
}

/// How many decimals a printed number has ("1.6" has one)
fn decimals_of(printed: &str) -> usize {
    printed.find(['.', ',']).map_or(0, |at| printed.len() - at - 1)
}

/// The end of the white space that starts at `at`
fn after_spaces(text: &str, at: usize) -> usize {
    text[at..].char_indices().find(|(_, c)| !js::is_space(*c)).map_or(text.len(), |(offset, _)| at + offset)
}

/// A shop's size label in millilitres: "100 ml" is 100, "3.4 oz" is 100, "0.27 oz" is 8, "74 ml" is 75. `None` for anything else.
pub fn size_in_ml(label: &str) -> Option<f64> {
    // A number, a unit and nothing else: `^(\d+(?:[.,]\d+)?)\s*(ml|oz)$`, whatever the case
    let label = js::trim(label);
    let bytes = label.as_bytes();
    let digits = |from: usize| bytes[from..].iter().take_while(|b| b.is_ascii_digit()).count();
    let whole = digits(0);
    if whole == 0 {
        return None;
    }
    let mut number = whole;
    if matches!(bytes.get(whole), Some(b'.' | b',')) {
        let decimals = digits(whole + 1);
        if decimals > 0 {
            number = whole + 1 + decimals;
        }
    }
    let unit = &label[after_spaces(label, number)..];
    let unit = if unit.eq_ignore_ascii_case("ml") {
        Unit::Ml
    } else if unit.eq_ignore_ascii_case("oz") {
        Unit::Oz
    } else {
        return None;
    };
    let printed = &label[..number];
    millilitres(amount_of(printed), unit, decimals_of(printed), true)
}

/// A number and a unit of volume anywhere in a text: "100ml", "3.4 FL.OZ.", ".5 oz",
/// "0.068 fl oz", "10 cl", "1.7 US fl oz". Never the tail of a longer number: "1,000 ml"
/// and "1.014 fl oz" are not read at all, where "000 ml" or "14 fl oz" would be a wrong size.
/// A full stop before the number is a decimal point only after a space (".25 fl oz"), not
/// after a word ("PARFUM.50ML" is 50 ml).
///
/// It finds what the TypeScript's pattern of this name found,
/// `(?<!\d)(?<!\d[.,])(0[.,]\d{1,3}|(?<!\w)\.\d{1,3}|\d{1,4}[.,]\d{1,2}|\d{1,4})\s*(mls?|cl|(?:u\.?s\.?\s*)?fl\.?\s*oz|oz)(?![a-z])`
/// whatever the case: [`SizeInText::find_iter`] is its `matchAll`.
pub const SIZE_IN_TEXT: SizeInText = SizeInText;

/// The reader of sizes in a text: see [`SIZE_IN_TEXT`].
#[derive(Debug, Clone, Copy)]
pub struct SizeInText;

impl SizeInText {
    /// Every size in `text`, from its start to its end, none inside another.
    pub const fn find_iter(self, text: &str) -> SizeMatches<'_> {
        SizeMatches { text, at: 0 }
    }
}

/// The sizes [`SizeInText::find_iter`] finds, one after the other.
#[derive(Debug, Clone)]
pub struct SizeMatches<'t> {
    text: &'t str,
    /// Where the search goes on: the end of the size found last
    at: usize,
}

impl<'t> Iterator for SizeMatches<'t> {
    type Item = SizeMatch<'t>;

    fn next(&mut self) -> Option<SizeMatch<'t>> {
        let bytes = self.text.as_bytes();
        while let Some(&byte) = bytes.get(self.at) {
            if (byte.is_ascii_digit() || byte == b'.')
                && let Some(found) = size_at(self.text, self.at)
            {
                self.at = found.end;
                return Some(found);
            }
            self.at += 1;
        }
        None
    }
}

/// One size found in a text: a number and its unit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SizeMatch<'t> {
    text: &'t str,
    start: usize,
    number_end: usize,
    unit_start: usize,
    end: usize,
    unit: Unit,
}

impl<'t> SizeMatch<'t> {
    /// Where it starts in the text, in bytes (the pattern's `index` counted UTF-16 units).
    pub const fn start(&self) -> usize {
        self.start
    }

    /// Where it ends in the text, in bytes.
    pub const fn end(&self) -> usize {
        self.end
    }

    /// All of it, number and unit: "3.4 FL.OZ" (the match's `[0]`).
    pub fn as_str(&self) -> &'t str {
        &self.text[self.start..self.end]
    }

    /// The number as printed: "3.4", "12,5", ".25" (the match's `[1]`).
    pub fn number(&self) -> &'t str {
        &self.text[self.start..self.number_end]
    }

    /// The unit as printed: "ml", "FL.OZ", "U.S. fl oz" (the match's `[2]`).
    pub fn unit(&self) -> &'t str {
        &self.text[self.unit_start..self.end]
    }

    /// Whether the size is written in ounces.
    pub fn is_ounces(&self) -> bool {
        self.unit == Unit::Oz
    }

    /// The size in millilitres; with `shop_label`, read as a shop prints it. `None` when
    /// it is no size a bottle has (nothing, or more than two litres).
    pub fn ml(&self, shop_label: bool) -> Option<f64> {
        let printed = self.number();
        millilitres(amount_of(printed), self.unit, decimals_of(printed), shop_label)
    }
}

/// The size that starts at `start`, if one does.
fn size_at(text: &str, start: usize) -> Option<SizeMatch<'_>> {
    let bytes = text.as_bytes();
    let digit = |at: usize| bytes.get(at).is_some_and(u8::is_ascii_digit);
    let separator = |at: usize| matches!(bytes.get(at), Some(b'.' | b','));
    let digits = |from: usize| bytes[from.min(bytes.len())..].iter().take_while(|b| b.is_ascii_digit()).count();
    // Never the tail of a longer number: no digit before it, and no digit and a point or comma
    if start >= 1 && digit(start - 1) {
        return None;
    }
    if start >= 2 && separator(start - 1) && digit(start - 2) {
        return None;
    }
    // The number has to end where the unit (or the space before it) starts, so each run of
    // digits is taken whole or the number is none
    let number_end = if bytes.get(start) == Some(&b'.') {
        // A full stop is a decimal point only where no word stands before it
        if start >= 1 && (bytes[start - 1].is_ascii_alphanumeric() || bytes[start - 1] == b'_') {
            return None;
        }
        let decimals = digits(start + 1);
        if !(1..=3).contains(&decimals) {
            return None;
        }
        start + 1 + decimals
    } else {
        let whole = digits(start);
        if !(1..=4).contains(&whole) {
            return None;
        }
        let after = start + whole;
        if separator(after) && digit(after + 1) {
            let decimals = digits(after + 1);
            // Three decimals only after a lone zero ("0.068")
            let most = if whole == 1 && bytes[start] == b'0' { 3 } else { 2 };
            if decimals > most {
                return None;
            }
            after + 1 + decimals
        } else {
            after
        }
    };
    let unit_start = after_spaces(text, number_end);
    let (unit, end) = unit_at(text, unit_start)?;
    // "5 ozone" names no size
    if bytes.get(end).is_some_and(u8::is_ascii_alphabetic) {
        return None;
    }
    Some(SizeMatch { text, start, number_end, unit_start, end, unit })
}

/// The unit of volume that starts at `at`, and where it ends: "ml", "mls", "cl", "oz",
/// "fl oz", "fl.oz", "US fl. oz", "u.s. fl oz", in any case.
fn unit_at(text: &str, at: usize) -> Option<(Unit, usize)> {
    let bytes = text.as_bytes();
    let is = |at: usize, letter: u8| bytes.get(at).is_some_and(|byte| byte.eq_ignore_ascii_case(&letter));
    let point = |at: usize| if bytes.get(at) == Some(&b'.') { at + 1 } else { at };
    if is(at, b'm') && is(at + 1, b'l') {
        return Some((Unit::Ml, if is(at + 2, b's') { at + 3 } else { at + 2 }));
    }
    if is(at, b'c') && is(at + 1, b'l') {
        return Some((Unit::Cl, at + 2));
    }
    if is(at, b'o') && is(at + 1, b'z') {
        return Some((Unit::Oz, at + 2));
    }
    let mut i = at;
    if is(i, b'u') {
        i = point(i + 1);
        if !is(i, b's') {
            return None;
        }
        i = after_spaces(text, point(i + 1));
    }
    if !(is(i, b'f') && is(i + 1, b'l')) {
        return None;
    }
    i = after_spaces(text, point(i + 2));
    (is(i, b'o') && is(i + 1, b'z')).then_some((Unit::Oz, i + 2))
}

/// The bottle size a text names, in millilitres: what a label or a box says beside the
/// perfume's name ("CREED AVENTUS eau de parfum 100ml", "50 ml e 1.7 FL.OZ."). A label
/// prints the size in millilitres and again in ounces, rounded: the millilitres are taken,
/// the ounces only when there are no millilitres. `None` when the text names no size, or
/// different ones (a set: "100 ml + 10 ml"), where which one is the bottle cannot be said.
pub fn size_in_text(text: &str) -> Option<f64> {
    let Sizes { metric, ounces } = sizes_in_text(text, false);
    let named = if metric.is_empty() { ounces } else { metric };
    if named.len() == 1 { named.first().copied() } else { None }
}

/// The sizes a text names ([`sizes_in_text`]): each once, in the order the text names them.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Sizes {
    /// Those written in millilitres or centilitres
    pub metric: Vec<f64>,
    /// Those written in ounces
    pub ounces: Vec<f64>,
}

/// Every size a text names, in millilitres: those written in millilitres or centilitres,
/// and those written in ounces. With `shop_label` they are read as a shop prints them
/// (millilitres).
pub fn sizes_in_text(text: &str, shop_label: bool) -> Sizes {
    let mut sizes = Sizes::default();
    for found in SIZE_IN_TEXT.find_iter(text) {
        if let Some(ml) = found.ml(shop_label) {
            let named = if found.is_ounces() { &mut sizes.ounces } else { &mut sizes.metric };
            if !named.contains(&ml) {
                named.push(ml);
            }
        }
    }
    sizes
}

/// The shop's own page inside an affiliate link (its `url` or `murl` parameter).
fn shop_link(href: Option<&str>) -> Option<String> {
    let link = Url::parse(href?).ok()?;
    let mut inside = None;
    for (name, value) in link.query_pairs() {
        // The first `url` there is; a `murl` only when there is none
        if name == "url" {
            inside = Some(value);
            break;
        }
        if name == "murl" && inside.is_none() {
            inside = Some(value);
        }
    }
    let inside = inside?;
    let target = Url::parse(&inside).ok()?;
    matches!(target.scheme(), "https" | "http").then(|| js::take(&as_node_writes(&inside, &target), 500))
}

/// An address as Node writes it. The `url` crate follows the URL standard as it is now,
/// which writes a `^` in a path as "%5E"; Node 22, which stored the offers there are, leaves
/// it as it is. Everything else the two write alike (tests/golden/prices/shop_links.json).
fn as_node_writes(text: &str, target: &Url) -> String {
    if !text.contains('^') {
        return target.as_str().to_owned();
    }
    // Which "%5E" of the path was a `^` and which was written so: read with a `~` for every
    // `^` (a path keeps it as it is, and it changes nothing else), only those written so are left
    let Ok(other) = Url::parse(&text.replace('^', "~")) else { return target.as_str().to_owned() };
    let (mut path, mut written, mut rest) = (String::new(), target.path(), other.path());
    while let Some(c) = written.chars().next() {
        let caret = written.starts_with("%5E") && !rest.starts_with("%5E");
        path.push(if caret { '^' } else { c });
        written = &written[if caret { 3 } else { c.len_utf8() }..];
        rest = rest.get(c.len_utf8()..).unwrap_or("");
    }
    format!("{}{path}{}", &target[..Position::BeforePath], &target[Position::AfterPath..])
}

/// A shop's name as the page gives it, without the country some carry at the end: "FragranceX.com (US)"
fn without_country(name: &str) -> &str {
    let ended = js::trim_end(name);
    match ended.as_bytes() {
        [.., b'(', a, b, b')'] if a.is_ascii_uppercase() && b.is_ascii_uppercase() => js::trim_end(&ended[..ended.len() - 4]),
        _ => name,
    }
}

/// Parse integer and fractional price parts (filtering to ASCII digits) using a stack buffer.
fn parse_price_parts(whole_text: &str, part_text: &str) -> f64 {
    let mut buf = [0u8; 64];
    let mut len = 0usize;
    let mut overflow: Option<String> = None;
    let mut push = |b: u8| {
        if let Some(s) = overflow.as_mut() {
            s.push(b as char);
        } else if len < buf.len() {
            buf[len] = b;
            len += 1;
        } else {
            let mut s = String::with_capacity(whole_text.len() + part_text.len() + 2);
            s.push_str(std::str::from_utf8(&buf[..len]).unwrap_or_default());
            s.push(b as char);
            overflow = Some(s);
        }
    };
    let mut has_whole = false;
    for b in whole_text.bytes() {
        if b.is_ascii_digit() {
            has_whole = true;
            push(b);
        }
    }
    if !has_whole {
        return f64::NAN;
    }
    push(b'.');
    let mut has_part = false;
    for b in part_text.bytes() {
        if b.is_ascii_digit() {
            has_part = true;
            push(b);
        }
    }
    if !has_part {
        push(b'0');
    }
    let s = match overflow.as_deref() {
        Some(s) => s,
        None => std::str::from_utf8(&buf[..len]).unwrap_or_default(),
    };
    js::parse_float(s)
}

/// The most offers read from one page. The longest lists seen have some hundreds; what is
/// done with a list afterwards compares its sizes with each other.
const MAX_OFFERS: usize = 2000;

/// The offers on an offers page that name a shop, a size and a price. Offers without a size
/// (gift sets, "1 piece") are left out: nothing says how much perfume they are. `market`
/// says whose shops the page was asked for: it decides what an unsigned price is in.
pub fn parse_offers(html: &str, market: Market) -> Vec<Offer> {
    offers_in(&Document::parse(html), market)
}

/// [`parse_offers`] for a page that is already read: who looks at the page for something
/// else too reads it once.
pub fn offers_in(page: &Document, market: Market) -> Vec<Offer> {
    let mut offers = Vec::new();
    for card in page.select(selector!(".prices-grid a.card")).iter() {
        if offers.len() == MAX_OFFERS {
            logger::warn(format!("An offers page lists more than {MAX_OFFERS} offers: the rest is left out"));
            break;
        }
        let name = card.find_first(selector!("img.prog_img")).attr("alt").unwrap_or("");
        let trimmed_name = js::trim(without_country(name));
        let shop = if trimmed_name.is_ascii() {
            let slice = &trimmed_name[..trimmed_name.len().min(60)];
            slice.to_ascii_lowercase()
        } else {
            js::take(&trimmed_name.to_lowercase(), 60)
        };
        let price = parse_price_parts(&card.find_first(selector!(".price-int")).text(), &card.find_first(selector!(".price-sup")).text());
        let ml = size_in_ml(&card.find_first(selector!(".price .label_a")).text());
        let sign = card.find_first(selector!(".price-cur")).text();
        let sign = js::trim(&sign);
        // Two US shops print no sign
        let currency = if sign.is_empty() { Some(market_currency(market)) } else { currency_of_sign(sign) };
        let (Some(ml), Some(currency)) = (ml, currency) else { continue };
        if shop.is_empty() || !(price > 0.0 && price < MAX_PRICE) {
            continue;
        }
        offers.push(Offer { shop, ml, price, currency: currency.to_owned(), link: shop_link(card.attr("href")), title: None, verified: None });
    }
    offers
}

/// Append the normalised tokens of `input` into `arena`, separated by single spaces.
fn append_tokens(input: &str, norm: &mut String, arena: &mut String, start: usize) {
    if input.is_empty() {
        return;
    }
    norm.clear();
    normalize_onto(input, norm);
    for token in tokens_of(norm) {
        if arena.len() > start {
            arena.push(' ');
        }
        arena.push_str(token);
    }
}

/// Append the normalised tokens of a URL path (with `-`, `_`, `/`, `+`, `.` replaced by spaces) into `arena`.
fn append_link_path_tokens(link: &str, raw_buf: &mut String, norm: &mut String, arena: &mut String, start: usize) -> bool {
    let Ok(page) = Url::parse(link) else { return false };
    let path = page.path();
    // An address that cannot be decoded is read as it is written
    let decoded = js::decode_uri_component_cow(path);
    let page_path = decoded.as_deref().unwrap_or(path);
    raw_buf.clear();
    raw_buf.reserve(page_path.len());
    for c in page_path.chars() {
        raw_buf.push(if matches!(c, '-' | '_' | '/' | '+' | '.') { ' ' } else { c });
    }
    append_tokens(raw_buf, norm, arena, start);
    true
}

/// Tokenise a link's URL path once for repeated single-offer checks (`web_products::judge_products`).
pub(crate) fn link_path_tokens(link: &str) -> Option<String> {
    if link.is_empty() {
        return None;
    }
    let mut raw_buf = String::new();
    let mut norm = String::new();
    let mut out = String::new();
    append_link_path_tokens(link, &mut raw_buf, &mut norm, &mut out, 0).then_some(out)
}

/// Write what a shop's own page says the offer is into `arena` as space-separated tokens.
fn page_words_into(offer: &Offer, raw_buf: &mut String, norm: &mut String, arena: &mut String) -> Option<Range<usize>> {
    let link = offer.link.as_deref().filter(|link| !link.is_empty());
    let title = offer.title.as_deref().filter(|title| !title.is_empty());
    if link.is_none() && title.is_none() {
        return None;
    }
    let start = arena.len();
    if let Some(title) = title {
        append_tokens(title, norm, arena, start);
    }
    if let Some(link) = link
        && !append_link_path_tokens(link, raw_buf, norm, arena, start)
        && title.is_none()
    {
        arena.truncate(start);
        return None;
    }
    Some(start..arena.len())
}

#[inline]
fn has_word(words: &str, word: &str) -> bool {
    !words.is_empty() && words.split(' ').any(|carried| carried == word)
}

/// Precomputed single-offer bottle check (`own_offers(..., alone = true)`), reused across all
/// offers of a shop page or snippet list without constructing dummy `Offer`s.
pub(crate) struct OwnCheck {
    house: Vec<String>,
    name: Vec<String>,
    stated: Option<Strength>,
    telling: Vec<usize>,
    needed: Vec<usize>,
}

impl OwnCheck {
    pub(crate) fn new(sold: &Sold) -> Self {
        let version = sold.version.as_deref().unwrap_or("");
        let house = tokenize(&sold.house);
        let name = tokenize(&format!("{} {version}", sold.name));
        let stated = strength(&tokenize(version).join(" "), true);
        let telling =
            name.iter().enumerate().filter(|(_, part)| js::len(part) >= 3 && !house.contains(part) && !is_variant_word(part)).map(|(i, _)| i).collect();
        let needed = name.iter().enumerate().filter(|(_, part)| other_product(part) == Some(OtherProduct::Perhaps)).map(|(i, _)| i).collect();
        Self { house, name, stated, telling, needed }
    }

    fn own(&self, word: &str) -> bool {
        self.house.iter().chain(&self.name).any(|part| part == word || part.strip_suffix('s') == Some(word))
    }

    /// Whether a single offer with pre-tokenized URL path `link_tokens` (from [`link_path_tokens`])
    /// and `title` passes `own_offers(..., alone = true)`.
    pub(crate) fn accepts(&self, link_tokens: Option<&str>, title: &str) -> bool {
        let title_opt = (!title.is_empty()).then_some(title);
        if link_tokens.is_none() && title_opt.is_none() {
            return true;
        }
        let mut norm = String::new();
        let mut words = String::with_capacity(title.len() + link_tokens.map_or(0, str::len) + 1);
        if let Some(title) = title_opt {
            append_tokens(title, &mut norm, &mut words, 0);
        }
        if let Some(lt) = link_tokens
            && !lt.is_empty()
        {
            if !words.is_empty() {
                words.push(' ');
            }
            words.push_str(lt);
        }
        if let (Some(stated), Some(says)) = (self.stated, strength(&words, false))
            && says != stated
        {
            return false;
        }
        let naming = self.telling.iter().any(|&idx| has_word(&words, &self.name[idx]));
        if naming && self.needed.iter().any(|&idx| !has_word(&words, &self.name[idx])) {
            return false;
        }
        if words.is_empty() {
            return true;
        }
        !words.split(' ').any(|word| !self.own(word) && matches!(other_product(word), Some(OtherProduct::Other | OtherProduct::Perhaps)))
    }
}

/// A perfume as shops sell it: its house, its name, and its version when the catalog states one ("Eau de Toilette", "Parfum")
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Sold {
    pub house: String,
    pub name: String,
    pub version: Option<String>,
}

/// The offers that are this perfume's own bottle, as far as the shops' page addresses tell.
///
/// A shop's page address spells out the product, and so says when an offer filed under a
/// perfume is something else (the words: `normalize::other_product`). An offer is left out
/// when its page
///  - names what is never the perfume's bottle: a tester, a refill, a gift set, a
///    deodorant ("…-tester-…", "…-refill-…"), unless that is a word of the perfume's name;
///  - names another edition or form ("…/mancera-intense-cedrat-boise-…" under Cedrat
///    Boise), when that is no word of the perfume's own name (Le Mâle Elixir keeps
///    "elixir") and another shop's page for the same perfume does without it. When every
///    page that can be read carries the word, it belongs to the product (a "perfume mist"
///    that every shop calls a mist);
///  - names the perfume without such a word that its name has and most shops' pages
///    carry: "…/dior-homme-eau-de-toilette-…" under Dior Homme Intense is Dior Homme;
///  - states the other strength than the perfume's version: an "eau de toilette" under
///    the Parfum of the same name. "Eau de parfum", "parfum" and "extrait" are not told
///    apart: shops write them for one another.
///
/// Words are compared whole ("Angel" has no "gel"). A page address that does not name the
/// perfume at all (numbers only, or the house alone) is not held to carry any word.
///
/// Offers without a readable page address stay, with one exception: when every page that
/// states a strength states the other one (two or more), the list is the other product's,
/// and the offers that say nothing by an address go with it. Under Club de Nuit Intense
/// Man (Parfum) all four readable EU pages were the eau de toilette, and the five without
/// an address were priced like it (20 to 37 EUR; the Parfum costs 45). A page that can be
/// read and does not state the other strength still stays: it may well be the Parfum.
///
/// A few perfumes are sold as "Eau de Toilette Intense" by some shops and without the word
/// by others (Ultra Mâle). Their "intense" offers are left out too: the same wording is far
/// more often another perfume ("Y Eau de Parfum Intense" beside "Y"), a wrong product in
/// the price is worse than a shop less, and nothing on the page tells the two apart.
///
/// With `alone`, each offer is judged by itself, as one found by a web search has to be:
/// such offers were not filed under the perfume by anyone, so what the other pages say
/// proves nothing. A word for another edition or form that is not in the perfume's own
/// name is then another product, and an edition word of the perfume's name has to be
/// there, whatever the other offers carry.
pub fn own_offers(offers: &[Offer], sold: &Sold, alone: bool) -> Vec<Offer> {
    let version = sold.version.as_deref().unwrap_or("");
    let house = tokenize(&sold.house);
    let name = tokenize(&format!("{} {version}", sold.name));
    let own = |word: &str| house.iter().chain(&name).any(|part| part == word || part.strip_suffix('s') == Some(word));
    let stated = strength(&tokenize(version).join(" "), true);
    let mut raw_buf = String::new();
    let mut norm_buf = String::new();
    let mut arena = String::with_capacity(offers.len() * 48);
    let page_ranges: Vec<Option<Range<usize>>> = offers.iter().map(|offer| page_words_into(offer, &mut raw_buf, &mut norm_buf, &mut arena)).collect();
    let page_str = |range: &Option<Range<usize>>| range.as_ref().map(|r| &arena[r.clone()]);
    // What each page that can be read says of its strength
    let says: Vec<_> = page_ranges.iter().map(|r| page_str(r).and_then(|words| strength(words, false))).collect();
    // Every page that says how strong it is says the other strength: what says nothing by an address is not believed
    let other_throughout = stated.is_some() && says.iter().flatten().count() >= 2 && says.iter().flatten().all(|says| Some(*says) != stated);
    // Pages that name the perfume (by a word of its name that is neither the house's nor a
    // word for a version), and the edition words of that name that most of them carry
    let telling: Vec<&String> = name.iter().filter(|part| js::len(part) >= 3 && !house.contains(part) && !is_variant_word(part)).collect();
    let naming: Vec<bool> = page_ranges.iter().map(|r| page_str(r).is_some_and(|words| telling.iter().any(|part| has_word(words, part)))).collect();
    let named = naming.iter().filter(|names| **names).count();
    let needed: Vec<&String> = name
        .iter()
        .filter(|part| {
            other_product(part) == Some(OtherProduct::Perhaps)
                && (alone
                    || page_ranges.iter().zip(&naming).filter(|(r, names)| **names && page_str(r).is_some_and(|words| has_word(words, part))).count() * 2
                        > named)
        })
        .collect();
    // Whether a page that can be read does without a word: asked once for each word
    let mut without: HashMap<&str, bool> = HashMap::new();
    let mut some_page_without = |word: &str| match without.get(word) {
        Some(known) => *known,
        None => {
            let found = page_ranges.iter().filter_map(&page_str).any(|page| !has_word(page, word));
            // (The key is borrowed from `arena`, which outlives this map)
            if let Some(kept) = page_ranges.iter().filter_map(&page_str).flat_map(|p| p.split(' ')).find(|carried| *carried == word) {
                without.insert(kept, found);
            }
            found
        }
    };
    let mut keep: Vec<bool> = page_ranges
        .iter()
        .enumerate()
        .map(|(i, range)| {
            let Some(words) = page_str(range) else { return !other_throughout };
            if let (Some(stated), Some(says)) = (stated, says[i])
                && says != stated
            {
                return false;
            }
            if naming[i] && needed.iter().any(|part| !has_word(words, part)) {
                return false;
            }
            if words.is_empty() {
                return true;
            }
            !words.split(' ').any(|word| {
                if own(word) {
                    return false;
                }
                match other_product(word) {
                    Some(OtherProduct::Other) => true,
                    Some(OtherProduct::Perhaps) => alone || some_page_without(word),
                    None => false,
                }
            })
        })
        .collect();
    // One shop, one size, several prices: when some of those pages name every word and
    // number of the perfume's name, the others are another product (jomashop's "Hersh
    // Lahab" at 56.99 beside "Hersh 2" at 80.74). When the pages cannot tell, all stay and
    // the shop's prices for that size do not count (per_shop).
    let mut groups: HashMap<(&str, u64), Vec<usize>> = HashMap::with_capacity(offers.len());
    for (i, offer) in offers.iter().enumerate() {
        if keep[i] {
            groups.entry((offer.shop.as_str(), number_key(offer.ml))).or_default().push(i);
        }
    }
    let mut whole: Option<Vec<String>> = None;
    for members in groups.values() {
        if members.len() < 2 || members.iter().all(|&i| same_number(offers[i].price, offers[members[0]].price)) {
            continue;
        }
        let whole = whole.get_or_insert_with(|| tokenize(&sold.name).into_iter().filter(|part| !house.contains(part)).collect());
        let names = |i: usize| whole.iter().all(|part| page_str(&page_ranges[i]).is_some_and(|words| has_word(words, part)));
        if members.iter().any(|&i| names(i)) {
            for &i in members {
                keep[i] = names(i);
            }
        }
    }
    offers.iter().zip(&keep).filter(|(_, keep)| **keep).map(|(offer, _)| offer.clone()).collect()
}

// ---------- what a size costs ----------

/// What one size costs at the shops that list it.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct SizePrice {
    pub ml: f64,
    /// The middle of the shops' prices
    pub price: f64,
    pub low: f64,
    pub high: f64,
    pub shops: u32,
}

/// What an estimate is made from
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Basis {
    /// Shops list this size
    Shops,
    /// Worked out from the sizes they do list
    Scaled,
}

/// What a size costs: the shops' price for it, or one worked out from the other sizes.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct Estimate {
    pub ml: f64,
    pub price: f64,
    /// `Shops`: shops list this size. `Scaled`: worked out from the sizes they do list
    pub basis: Basis,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub low: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub high: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shops: Option<u32>,
}

/// One shop's price for one size, as it is answered.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Priced {
    pub shop: String,
    pub ml: f64,
    pub price: f64,
}

/// What says which shop asks which price for which size: an [`Offer`], a [`Priced`].
pub trait Asking {
    fn shop(&self) -> &str;
    fn ml(&self) -> f64;
    fn price(&self) -> f64;
}

impl Asking for Offer {
    fn shop(&self) -> &str {
        &self.shop
    }

    fn ml(&self) -> f64 {
        self.ml
    }

    fn price(&self) -> f64 {
        self.price
    }
}

impl Asking for Priced {
    fn shop(&self) -> &str {
        &self.shop
    }

    fn ml(&self) -> f64 {
        self.ml
    }

    fn price(&self) -> f64 {
        self.price
    }
}

/// One shop's price for one size, while prices are worked out: the shop's name stays where it is
#[derive(Debug, Clone, Copy)]
struct Ask<'a> {
    shop: &'a str,
    ml: f64,
    price: f64,
}

fn asks<T: Asking>(offers: &[T]) -> impl Iterator<Item = Ask<'_>> {
    offers.iter().map(|offer| Ask { shop: offer.shop(), ml: offer.ml(), price: offer.price() })
}

/// One unambiguous price per shop and size, smallest size first, cheapest first.
/// When `sort_shop` is false, skips `locale_compare` tiebreaking (callers that only read
/// `ml` and `price` never observe the shop order).
fn per_shop<'a>(offers: impl Iterator<Item = Ask<'a>>, sort_shop: bool) -> Vec<Ask<'a>> {
    per_shop_inner(offers, sort_shop, None)
}

/// Sort-and-dedup implementation of [`per_shop`] that avoids `HashMap` / `HashSet` hashing
/// and optionally records distinct shop counts per size (for [`usual_size`]) in the same pass.
fn per_shop_inner<'a>(offers: impl Iterator<Item = Ask<'a>>, sort_shop: bool, mut counts: Option<&mut Vec<(f64, u32)>>) -> Vec<Ask<'a>> {
    let mut raw: Vec<Ask<'a>> = offers.collect();
    if raw.is_empty() {
        return raw;
    }
    raw.sort_unstable_by(|a, b| by_number(a.ml, b.ml).then_with(|| a.shop.cmp(b.shop)));
    let mut write = 0usize;
    let mut i = 0usize;
    while i < raw.len() {
        let ml = raw[i].ml;
        let group_start = write;
        let mut distinct_shops = 0u32;
        while i < raw.len() && same_number(raw[i].ml, ml) {
            let shop = raw[i].shop;
            let price = raw[i].price;
            let first = raw[i];
            let mut conflict = false;
            i += 1;
            while i < raw.len() && same_number(raw[i].ml, ml) && raw[i].shop == shop {
                if raw[i].price != price {
                    conflict = true;
                }
                i += 1;
            }
            distinct_shops += 1;
            if !conflict {
                raw[write] = first;
                write += 1;
            }
        }
        if let Some(counts) = counts.as_deref_mut() {
            counts.push((ml, distinct_shops));
        }
        let bucket = &mut raw[group_start..write];
        if bucket.len() > 1 {
            if sort_shop {
                bucket.sort_unstable_by(|a, b| by_number(a.price, b.price).then_with(|| js::locale_compare(a.shop, b.shop)));
            } else {
                bucket.sort_unstable_by(|a, b| by_number(a.price, b.price));
            }
        }
    }
    raw.truncate(write);
    raw
}

/// Whether a size's price fits the other sizes. A size priced below what any shop asks for
/// a smaller bottle, or above what any shop asks for a larger one, is most likely another
/// product filed under this perfume: one shop's "2.5 oz" at 241 where four shops ask 265
/// to 386 for 1.7 oz; a 150 ml refill at 81 where thirteen shops ask 89 to 97 for 100 ml;
/// a "55 ml" travel set at 235 beside the 70 ml bottle at 208. It is measured only against
/// a size that more shops list: the fewer shops' price cannot rule out the more shops'.
/// On the saved lists, after conflicting shop prices are omitted, this leaves out 5 of 225 sizes.
fn in_line(size: &SizePrice, sizes: &[SizePrice]) -> bool {
    !sizes.iter().any(|other| other.shops > size.shops && ((other.ml < size.ml && size.price < other.low) || (other.ml > size.ml && size.price > other.high)))
}

/// The next-highest ratio on the saved lists was 2.72; the two false 1 ml sizes were above 15.
const MAX_CURVE_RATIO: f64 = 5.0;

/// What each size costs, excluding inverted prices and sizes far above the other sizes' price curve.
pub fn by_size<T: Asking>(offers: &[T]) -> Vec<SizePrice> {
    sizes_of(&per_shop(asks(offers), false))
}

/// [`by_size`] of what [`per_shop`] has put in order: it is not sorted again.
fn sizes_of(priced: &[Ask<'_>]) -> Vec<SizePrice> {
    let mut sizes: Vec<SizePrice> = Vec::new();
    let mut from = 0;
    while from < priced.len() {
        let ml = priced[from].ml;
        let to = from + priced[from..].iter().take_while(|offer| same_number(offer.ml, ml)).count();
        // The prices asked for this size, cheapest first
        let asked = &priced[from..to];
        let middle = asked.len() >> 1;
        let price = if asked.len() % 2 == 1 { asked[middle].price } else { (asked[middle - 1].price + asked[middle].price) / 2.0 };
        sizes.push(SizePrice { ml, price, low: asked[0].price, high: asked[asked.len() - 1].price, shops: asked.len() as u32 });
        from = to;
    }
    let consistent: Vec<SizePrice> = sizes.iter().filter(|size| in_line(size, &sizes)).copied().collect();
    consistent
        .iter()
        .enumerate()
        .filter(|(i, size)| {
            let others = consistent.iter().enumerate().filter(|(j, _)| j != i).map(|(_, other)| other);
            estimate_from(others, size.ml).is_none_or(|from| size.price <= MAX_CURVE_RATIO * from.price)
        })
        .map(|(_, size)| *size)
        .collect()
}

/// Below this many millilitres a size is a sample or a travel spray, priced unlike a bottle
pub const BOTTLE_ML: f64 = 15.0;
/// How a price grows with size: between bottles, and where a sample or travel size is involved
const BETWEEN_BOTTLES: f64 = 0.55;
const WITH_SMALL: f64 = 0.8;

/// A size counts as commonly sold when at least this share of the most-listed size's shops list it
const COMMON: f64 = 0.75;

/// The bottle a perfume is usually bought in: of the bottle sizes that about as many shops
/// list as the most-listed one, the one nearest 100 ml. (The most-listed size alone would
/// often be the smallest: for one perfume six shops listed 30 ml and five each 60, 100 and
/// 200 ml.) `None` when no bottle size is listed. `listing`: how many shops list each size
/// (millilitres, shops), where that is known apart from the sizes' own count.
pub fn usual_size(sizes: &[SizePrice], listing: Option<&[(f64, u32)]>) -> Option<f64> {
    // A shop whose prices for a size conflict still sells that size (shops_listing)
    let shops = |size: &SizePrice| listing.and_then(|listing| listing.iter().find(|(ml, _)| same_number(*ml, size.ml))).map_or(size.shops, |(_, shops)| *shops);
    let mut most = 0u32;
    for size in sizes {
        if size.ml >= BOTTLE_ML {
            most = most.max(shops(size));
        }
    }
    let cutoff = COMMON * f64::from(most);
    let mut best: Option<(f64, u32, f64)> = None;
    for size in sizes {
        if size.ml < BOTTLE_ML {
            continue;
        }
        let s = shops(size);
        if f64::from(s) < cutoff {
            continue;
        }
        let far = js::ln(size.ml / 100.0).abs();
        let better = match best {
            None => true,
            Some((bf, bs, bml)) => by_number(far, bf).then_with(|| bs.cmp(&s)).then_with(|| by_number(size.ml, bml)) == Ordering::Less,
        };
        if better {
            best = Some((far, s, size.ml));
        }
    }
    best.map(|(_, _, ml)| ml)
}

/// How many shops list each size, whether or not their price for it is clear
fn shops_listing(offers: &[Offer]) -> Vec<(f64, u32)> {
    // Sizes in the order they first come, each with the distinct shops that list it
    let mut seen: HashSet<(u64, &str)> = HashSet::with_capacity(offers.len());
    let mut counts: Vec<(u64, f64, u32)> = Vec::new();
    for offer in offers {
        let key = number_key(offer.ml);
        if seen.insert((key, offer.shop.as_str())) {
            match counts.iter_mut().find(|(k, _, _)| *k == key) {
                Some((_, _, count)) => *count += 1,
                None => counts.push((key, offer.ml, 1)),
            }
        }
    }
    counts.into_iter().map(|(_, ml, count)| (ml, count)).collect()
}

/// What `ml` of the perfume costs: the shops' price when they list that size, otherwise
/// scaled from the sizes they list (see the head of this file). A bottle is never worked
/// out from samples alone: a sample's price says little about a bottle's.
pub fn estimate(sizes: &[SizePrice], ml: f64) -> Option<Estimate> {
    estimate_from(sizes.iter(), ml)
}

/// [`estimate`] from sizes wherever they are kept.
fn estimate_from<'a>(sizes: impl Iterator<Item = &'a SizePrice> + Clone, ml: f64) -> Option<Estimate> {
    if let Some(listed) = sizes.clone().find(|size| size.ml == ml) {
        return Some(Estimate { ml, price: listed.price, basis: Basis::Shops, low: Some(listed.low), high: Some(listed.high), shops: Some(listed.shops) });
    }
    let (mut sum, mut weight, mut any) = (0.0, 0.0, false);
    for size in sizes {
        let bottle = size.ml >= BOTTLE_ML;
        if ml >= BOTTLE_ML && !bottle {
            continue;
        }
        any = true;
        let power = if js::min(size.ml, ml) < BOTTLE_ML { WITH_SMALL } else { BETWEEN_BOTTLES };
        let dist = 1.0 + js::ln(ml / size.ml).abs();
        let w = f64::from(size.shops) / (dist * dist);
        sum += w * js::ln(size.price * js::pow(ml / size.ml, power));
        weight += w;
    }
    any.then(|| Estimate { ml, price: js::exp(sum / weight), basis: Basis::Scaled, low: None, high: None, shops: None })
}

// ---------- exchange rates ----------

/// Exchange rates of one day.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Rates {
    /// The day the rates are of
    pub day: String,
    /// Units of each currency per euro, in the order the bank's file lists them, the euro first
    pub per_euro: IndexMap<String, f64>,
}

const RATES_URL: &str = "https://www.ecb.europa.eu/stats/eurofxref/eurofxref-daily.xml";
/// Where that file is: the one place the rate source asks
const RATES_ORIGIN: &str = "https://www.ecb.europa.eu";
/// New rates come once every working day, in the afternoon: looked for a few times a day
const RATES_FRESH: i64 = 6 * HOUR;
const RATES_RETRY: i64 = HOUR;
/// The file lists about thirty currencies; far fewer means it is something else
const MIN_CURRENCIES: usize = 20;

thread_local! {
    static RATE_SOURCE: Upstream = Upstream::new("rates", RATES_ORIGIN, UpstreamOptions::new(vec![(HOUR, 4, 4), (DAY, 12, 12)], 1000, 6 * HOUR * 1000, DAY * 1000));
}

/// The bank's daily file: `<Cube time="2026-12-01">` around one `<Cube currency="USD" rate="1.16"/>` per currency.
pub fn parse_rates(xml: &str) -> Option<Rates> {
    static DAY_OF: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(&format!(r#"<Cube[{}]+time=["']([0-9]{{4}}-[0-9]{{2}}-[0-9]{{2}})["']"#, js::SPACE)).expect("the pattern is valid"));
    static RATE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(&format!(r#"<Cube[{space}]+currency=["']([A-Z]{{3}})["'][{space}]+rate=["']([0-9.]+)["']"#, space = js::SPACE))
            .expect("the pattern is valid")
    });
    let day = DAY_OF.captures(xml)?[1].to_owned();
    let mut per_euro = IndexMap::new();
    per_euro.insert("EUR".to_owned(), 1.0);
    for found in RATE.captures_iter(xml) {
        let rate = js::parse_float(&found[2]);
        if rate > 0.0 && rate.is_finite() {
            per_euro.insert(found[1].to_owned(), rate);
        }
    }
    (per_euro.len() >= MIN_CURRENCIES && per_euro.contains_key("USD")).then_some(Rates { day, per_euro })
}

/// The exchange rates last read, if any.
pub fn rates() -> Result<Option<Rates>> {
    let row = raw_db().get("SELECT day, rates FROM exchange_rates WHERE base = 'EUR' AND rates IS NOT NULL", [], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
    })?;
    let Some((day, rates)) = row else { return Ok(None) };
    Ok(Some(Rates { day, per_euro: serde_json::from_str(&rates)? }))
}

/// Read the exchange rates again when they are a few hours old. Whether they are due is
/// looked up, and the file asked for, when this is called; the rest goes on whether or not
/// anyone waits. That the file could not be read is no failure (it is noted, and warned
/// of): only the database failing is.
pub fn refresh_rates() -> rt::Promise<Result<()>> {
    match ask_for_rates() {
        Err(err) => rt::Promise::resolved(Err(err)),
        Ok(None) => rt::Promise::resolved(Ok(())),
        Ok(Some(answer)) => rt::Promise::new(async move {
            let read: Result<()> = async {
                let res = answer.await?;
                let read = if res.status == 200 { parse_rates(&res.body) } else { None };
                let read = read.ok_or_else(|| Error::new(format!("unreadable answer (HTTP {})", res.status)))?;
                raw_db().run(
                    "INSERT INTO exchange_rates (base, day, rates, fetched_at) VALUES ('EUR', ?, ?, ?)
                     ON CONFLICT(base) DO UPDATE SET day = excluded.day, rates = excluded.rates, fetched_at = excluded.fetched_at",
                    params![read.day, js::json(&read.per_euro), now()],
                )?;
                Ok(())
            }
            .await;
            match read {
                Ok(()) => Ok(()),
                // Not asked at all (pace limit): looking again costs nothing
                Err(err) if err.is_source_busy() => Ok(()),
                Err(err) => {
                    raw_db().run(
                        "INSERT INTO exchange_rates (base, tried_at) VALUES ('EUR', ?)
                         ON CONFLICT(base) DO UPDATE SET tried_at = excluded.tried_at",
                        [now()],
                    )?;
                    logger::warn(format!("Exchange rates could not be read: {}", err.message()));
                    Ok(())
                }
            }
        }),
    }
}

/// The request for the bank's file, in the rate source's line from now on; `None` while
/// the rates are fresh, or a reading failed in the last hour.
fn ask_for_rates() -> Result<Option<LocalBoxFuture<'static, Result<PageResponse>>>> {
    let row = raw_db()
        .get("SELECT fetched_at, tried_at FROM exchange_rates WHERE base = 'EUR'", [], |row| Ok((row.get::<_, Option<i64>>(0)?, row.get::<_, i64>(1)?)))?;
    if let Some((fetched_at, tried_at)) = row
        && (now() - fetched_at.unwrap_or(0) < RATES_FRESH || now() - tried_at < RATES_RETRY)
    {
        return Ok(None);
    }
    Ok(Some(RATE_SOURCE.with(|source| source.get(RATES_URL, Urgency::Background, None))))
}

/// Keep the exchange rates fresh: a look shortly after the start, then every hour.
pub fn start_rates() {
    fn look() {
        let looked = refresh_rates();
        rt::spawn(async move {
            if let Err(err) = looked.await {
                logger::error(format!("Exchange rates could not be looked for: {}", err.message()));
            }
        });
    }
    rt::set_timeout(30 * 1000, look);
    rt::set_interval(HOUR.unsigned_abs() * 1000, look);
}

/// An amount in another currency; `None` when a rate is missing.
pub fn convert(amount: f64, from: &str, to: &str, table: Option<&Rates>) -> Option<f64> {
    if from == to {
        return Some(amount);
    }
    // A rate of nothing is no rate
    let rate = |currency: &str| table?.per_euro.get(currency).copied().filter(|rate| *rate != 0.0 && !rate.is_nan());
    let (a, b) = (rate(from)?, rate(to)?);
    Some((amount / a) * b)
}

// ---------- storage ----------

/// How a perfume's offers in a market were found: on the shop list the first source keeps
/// for the perfume (`List`), or, for a perfume no shop list carries, on shops' own pages
/// found by a web search (`Search`, web_prices.rs).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Via {
    List,
    Search,
}

/// Where offers found one way are kept, and for how long
struct Kept {
    /// How long an unverified offer (a price quoted in a search result) is believed
    unverified: Option<i64>,
    /// Stored offers are read again when they are this old
    fresh: i64,
    /// Whether each reading's prices go into the price history
    history: bool,
    /// Whether the last offers seen are let go when a second reading running finds none.
    /// A shop list's last offers stay for good (a perfume no longer made keeps the price it
    /// was last sold for). What a search found is noisier, and has no list behind it that
    /// someone keeps: twice nothing, and it is gone.
    forgets: bool,
}

/// A shop list is read again after a week, and a failed reading tried again after six hours
const OFFERS_FRESH: i64 = 7 * DAY;

impl Via {
    const fn kept(self) -> Kept {
        match self {
            Self::List => Kept { unverified: None, fresh: OFFERS_FRESH, history: true, forgets: false },
            // A search costs money, and what it finds changes slowly: asked again after a month
            Self::Search => Kept { unverified: Some(7 * DAY), fresh: 30 * DAY, history: false, forgets: true },
        }
    }

    /// A reading that failed is tried again after this long (`failures`: how many failed running)
    fn retry(self, failures: i64) -> i64 {
        match self {
            Self::List => 6 * HOUR,
            // One that failed is tried again a day on, then two, four: a perfume the search
            // always fails on costs one search a month in the end, not one a day.
            Self::Search => match failures.saturating_sub(1).max(0) {
                doublings @ 0..5 => (DAY << doublings).min(30 * DAY),
                _ => 30 * DAY,
            },
        }
    }
}

/// A statement on the table offers found one way are kept in (`market_offers`, `web_offers`)
macro_rules! on_table {
    ($via:expr, $before:literal, $after:literal) => {
        match $via {
            Via::List => concat!($before, "market_offers", $after),
            Via::Search => concat!($before, "web_offers", $after),
        }
    };
}

/// What is stored of a perfume's offers in one market.
#[derive(Debug, Clone, PartialEq)]
pub struct Held {
    /// `None` when the offers were never read (only tried); empty when no shop of the market ever listed it
    pub offers: Option<Vec<Offer>>,
    /// When the page was last read, in seconds
    pub at: Option<i64>,
    /// When these offers were on the page. Earlier than `at` when the shops have since stopped
    /// listing the perfume: the offers are then the last ones seen.
    pub seen_at: Option<i64>,
    /// Whether the last reading that worked is less than a week old
    pub fresh: bool,
    /// Whether they should be read (again) now: no longer fresh, and no failed reading in the last hours
    pub due: bool,
    /// Readings that failed one after another since the last one that worked
    pub failures: i64,
    /// After a failed reading: in how many seconds it is tried again (0 when it can be now)
    pub retry_in: i64,
}

fn parse_held(stored: Option<String>, seen_at: Option<i64>, fetched_at: Option<i64>, tried_at: i64, failures: i64, now: i64, via: Via) -> Result<Held> {
    let kept = via.kept();
    let retry_in = (via.retry(failures) - (now - tried_at)).max(0);
    let mut offers: Option<Vec<Offer>> = match stored.as_deref() {
        Some("[]") => Some(Vec::new()),
        Some(stored) if !stored.is_empty() => serde_json::from_str(stored)?,
        _ => None,
    };
    let unverified = offers.as_ref().is_some_and(|offers| offers.iter().any(|offer| offer.verified == Some(false)));
    let expired = unverified && kept.unverified.is_some_and(|believed| now - seen_at.or(fetched_at).unwrap_or(0) >= believed);
    if expired {
        offers = offers.map(|offers| offers.into_iter().filter(|offer| offer.verified != Some(false)).collect::<Vec<_>>()).filter(|offers| !offers.is_empty());
    }
    let fresh = !expired && now - fetched_at.unwrap_or(0) < kept.fresh;
    Ok(Held { offers, at: fetched_at, seen_at, fresh, due: !fresh && retry_in == 0, failures, retry_in })
}

/// What is stored of a perfume's offers in a market, found one way; `None` when the
/// market's page was never read or tried.
pub fn held(id: i64, market: Market, via: Via) -> Result<Option<Held>> {
    let row = raw_db().get(
        on_table!(via, "SELECT offers, seen_at, fetched_at, tried_at, failures FROM ", " WHERE id = ? AND market = ?"),
        params![id, market.as_str()],
        |row| {
            Ok((row.get::<_, Option<String>>(0)?, row.get::<_, Option<i64>>(1)?, row.get::<_, Option<i64>>(2)?, row.get::<_, i64>(3)?, row.get::<_, i64>(4)?))
        },
    )?;
    let Some((stored, seen_at, fetched_at, tried_at, failures)) = row else { return Ok(None) };
    Ok(Some(parse_held(stored, seen_at, fetched_at, tried_at, failures, now(), via)?))
}

/// Batch [`held`] for many perfume IDs in one market in a single SQLite query.
pub(crate) fn held_batch(ids: &[i64], market: Market, via: Via) -> Result<HashMap<i64, Held>> {
    if ids.is_empty() {
        return Ok(HashMap::new());
    }
    let now = now();
    let ids_json = js::json(ids);
    let rows = raw_db().all(
        on_table!(via, "SELECT id, offers, seen_at, fetched_at, tried_at, failures FROM ", " WHERE id IN (SELECT value FROM json_each(?)) AND market = ?"),
        params![ids_json, market.as_str()],
        |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, Option<String>>(1)?,
                row.get::<_, Option<i64>>(2)?,
                row.get::<_, Option<i64>>(3)?,
                row.get::<_, i64>(4)?,
                row.get::<_, i64>(5)?,
            ))
        },
    )?;
    let mut out = HashMap::with_capacity(rows.len());
    for (id, stored, seen_at, fetched_at, tried_at, failures) in rows {
        out.insert(id, parse_held(stored, seen_at, fetched_at, tried_at, failures, now, via)?);
    }
    Ok(out)
}

/// Whether the shops listed the perfume at the last reading: false when the stored offers are the last ones seen before
pub fn listed_now(stored: &Held) -> bool {
    !matches!((stored.seen_at, stored.at), (Some(seen_at), Some(at)) if seen_at != 0 && at != 0 && seen_at < at)
}

/// After this many failed readings in a row a market's page is passed over as if it listed nothing (and still tried again)
const GIVEN_UP: i64 = 3;

/// Whether a market has said what it has to say about a perfume for now: its offers are
/// stored (also old ones, which are read again behind the answer), or a reading less than
/// a week old found none, or its page failed so often that it is passed over. Until then
/// an answer from another market is not final: the caller is told to ask again. (A market
/// that listed nothing a week ago and could not be read since is not settled: "nothing"
/// is then only what it said last week.)
pub fn settled(stored: Option<&Held>) -> bool {
    let Some(stored) = stored else { return false };
    match &stored.offers {
        Some(offers) if !offers.is_empty() => true,
        offers => (offers.is_some() && stored.fresh) || stored.failures >= GIVEN_UP,
    }
}

/// Keep what a market's shops ask for a perfume, as just read. An empty list where offers
/// are stored means the shops stopped listing it: the stored offers stay as the last ones
/// seen, with the day they were seen, and only the day of this reading moves. (A perfume
/// that is no longer made keeps the price it was last sold for; and one page that comes
/// back empty by mistake wipes nothing.) An empty list where nothing is stored is kept as
/// "no shop of this market offers it". Each size's price is also added to the history.
/// Offers and history are kept together or not at all.
pub fn store(id: i64, offers: &[Offer], market: Market, via: Via) -> Result<()> {
    let db = raw_db();
    let kept = via.kept();
    let at = now();
    if offers.is_empty() {
        // The reading before this one found none either when the offers were last seen before
        // it was made: `seen_at` earlier than `fetched_at`
        db.run(
            on_table!(
                via,
                "INSERT INTO ",
                " (id, market, offers, fetched_at) VALUES (?, ?, '[]', ?)
                 ON CONFLICT(id, market) DO UPDATE SET
                   offers = CASE WHEN ? AND seen_at IS NOT NULL AND seen_at < fetched_at THEN '[]' ELSE COALESCE(NULLIF(offers, '[]'), '[]') END,
                   fetched_at = excluded.fetched_at, failures = 0"
            ),
            params![id, market.as_str(), at, i64::from(kept.forgets)],
        )?;
        return Ok(());
    }
    db.transaction(|| {
        db.run(
            on_table!(
                via,
                "INSERT INTO ",
                " (id, market, offers, seen_at, fetched_at) VALUES (?, ?, ?, ?, ?)
                 ON CONFLICT(id, market) DO UPDATE SET offers = excluded.offers, seen_at = excluded.seen_at, fetched_at = excluded.fetched_at, failures = 0"
            ),
            params![id, market.as_str(), js::json(offers), at, at],
        )?;
        if !kept.history {
            return Ok(());
        }
        let day = clock::day(at.saturating_mul(1000));
        let currency = market_currency(market);
        for size in sizes_of(&per_shop(asks(offers).zip(offers).filter(|(_, offer)| offer.currency == currency).map(|(ask, _)| ask), false)) {
            db.run(
                "INSERT INTO price_history (id, market, day, ml, price, low, high, shops, currency) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)
                 ON CONFLICT(id, market, day, ml) DO UPDATE SET price = excluded.price, low = excluded.low, high = excluded.high, shops = excluded.shops",
                params![id, market.as_str(), day, size.ml, cents(size.price), cents(size.low), cents(size.high), size.shops, currency],
            )?;
        }
        Ok(())
    })
}

/// The offers could not be read: what is stored stays, the failure is counted, and they are not asked for again for a while.
pub fn store_unread(id: i64, market: Market, via: Via) -> Result<()> {
    raw_db().run(
        on_table!(
            via,
            "INSERT INTO ",
            " (id, market, tried_at, failures) VALUES (?, ?, ?, 1)
             ON CONFLICT(id, market) DO UPDATE SET tried_at = excluded.tried_at, failures = failures + 1"
        ),
        params![id, market.as_str(), now()],
    )?;
    Ok(())
}

/// Once, at the first start with markets: the offers stored before (table `price_offers`,
/// API 2.8 and 2.9) become those of `market`, the one this server read by itself. They
/// were read by the rules of then, so they are put through today's (the perfume's own
/// bottle only, sizes as they are read now) and dated a week older than they are: each
/// answers at once and is read again behind its first answer. What is already stored for
/// a market stays. The old table is left as it is, for the release before this one.
/// Returns how many perfumes were taken over. `sold_as`: the perfume of an id as shops
/// sell it, `None` for one the catalog no longer has.
pub fn take_over(market: Market, sold_as: impl Fn(i64) -> Result<Option<Sold>>) -> Result<usize> {
    let mut taken = 0;
    run_once("offers-by-market", || {
        let db = raw_db();
        let rows = db.all("SELECT id, offers, fetched_at, tried_at FROM price_offers", [], |row| {
            Ok((row.get::<_, i64>(0)?, row.get::<_, Option<String>>(1)?, row.get::<_, Option<i64>>(2)?, row.get::<_, i64>(3)?))
        })?;
        for (id, stored, fetched_at, tried_at) in &rows {
            let mut read: Option<Vec<Offer>> = match stored.as_deref() {
                Some(stored) if !stored.is_empty() => serde_json::from_str(stored)?,
                _ => None,
            };
            for offer in read.iter_mut().flatten() {
                offer.ml = size_in_ml(&format!("{} ml", js::number_to_string(offer.ml))).unwrap_or(offer.ml);
            }
            let own = match (read, sold_as(*id)?) {
                (Some(read), Some(sold)) => Some(own_offers(&read, &sold, false)),
                (read, _) => read,
            };
            db.run(
                "INSERT OR IGNORE INTO market_offers (id, market, offers, seen_at, fetched_at, tried_at) VALUES (?, ?, ?, ?, ?, ?)",
                params![
                    id,
                    market.as_str(),
                    own.as_ref().map(js::json),
                    if own.as_ref().is_some_and(|own| !own.is_empty()) { *fetched_at } else { None },
                    fetched_at.map(|at| at - OFFERS_FRESH),
                    tried_at
                ],
            )?;
        }
        taken = rows.len();
        Ok(())
    })?;
    Ok(taken)
}

/// One day's price of one size in one market, as the history keeps it
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PricePoint {
    pub day: String,
    pub ml: f64,
    pub price: f64,
    pub low: f64,
    pub high: f64,
    pub shops: u32,
    pub currency: String,
}

/// What a market's shops asked for a perfume on the days it was read, oldest first.
pub fn history(id: i64, market: Market) -> Result<Vec<PricePoint>> {
    raw_db().all(
        "SELECT day, ml, price, low, high, shops, currency FROM price_history WHERE id = ? AND market = ? ORDER BY day, ml",
        params![id, market.as_str()],
        |row| {
            Ok(PricePoint {
                day: row.get(0)?,
                ml: row.get(1)?,
                price: row.get(2)?,
                low: row.get(3)?,
                high: row.get(4)?,
                shops: row.get(5)?,
                currency: row.get(6)?,
            })
        },
    )
}

// ---------- the answer ----------

/// A perfume's prices as they are answered.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Prices {
    pub id: i64,
    /// The currency of every amount here; `None` when no price is known and none was asked for
    pub currency: Option<String>,
    /// Whose shops the prices are from; absent when no price is known
    #[serde(skip_serializing_if = "Option::is_none")]
    pub market: Option<Market>,
    /// How they were found: on a shop list, or by a web search for a perfume no list carries. Absent when no price is known
    #[serde(skip_serializing_if = "Option::is_none")]
    pub via: Option<Via>,
    /// `Some(false)` when the estimate rests on a price no shop's page has confirmed; absent otherwise
    #[serde(skip_serializing_if = "Option::is_none")]
    pub verified: Option<bool>,
    /// When these prices were on the shops' pages
    #[serde(skip_serializing_if = "Option::is_none")]
    pub as_of: Option<String>,
    /// False when the shops have since stopped listing the perfume: the prices are then the
    /// last ones seen, on `as_of`. Absent when no price is known.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub listed: Option<bool>,
    /// `Some(true)` when amounts were converted; absent otherwise
    #[serde(skip_serializing_if = "Option::is_none")]
    pub converted: Option<bool>,
    /// The day of the exchange rate, when amounts were converted
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rate_day: Option<String>,
    /// What the size asked for (or else the usual bottle) costs; `None` when that is not known
    pub estimate: Option<Estimate>,
    pub sizes: Vec<SizePrice>,
    pub offers: Vec<Priced>,
}

/// The offers that are stored, none when there are none
fn offers_of(stored: Option<&Held>) -> &[Offer] {
    stored.and_then(|stored| stored.offers.as_deref()).unwrap_or(&[])
}

/// The currency most of the offers are in.
pub fn main_currency(offers: &[Offer]) -> Option<&str> {
    if offers.is_empty() {
        return None;
    }
    let mut small: [(&str, u32); 4] = [("", 0); 4];
    let mut len = 0usize;
    let mut overflow: Option<Vec<(&str, u32)>> = None;
    for offer in offers {
        let cur = offer.currency.as_str();
        if let Some(vec) = overflow.as_mut() {
            match vec.iter_mut().find(|(c, _)| *c == cur) {
                Some((_, n)) => *n += 1,
                None => vec.push((cur, 1)),
            }
        } else if let Some((_, n)) = small[..len].iter_mut().find(|(c, _)| *c == cur) {
            *n += 1;
        } else if len < small.len() {
            small[len] = (cur, 1);
            len += 1;
        } else {
            let mut vec = Vec::with_capacity(8);
            vec.extend_from_slice(&small);
            vec.push((cur, 1));
            overflow = Some(vec);
        }
    }
    let slice: &[(&str, u32)] = match overflow.as_deref() {
        Some(v) => v,
        None => &small[..len],
    };
    // The first in order of: in most offers, first in the alphabet
    slice.iter().copied().min_by(|a, b| b.1.cmp(&a.1).then_with(|| js::locale_compare(a.0, b.0))).map(|(currency, _)| currency)
}

/// Whether amounts for this answer have to be converted: then exchange rates are needed.
pub fn needs_rates(stored: Option<&Held>, currency: Option<&str>) -> bool {
    let offers = offers_of(stored);
    let target = currency.or_else(|| main_currency(offers));
    offers.iter().any(|offer| Some(offer.currency.as_str()) != target)
}

/// Whether a market's stored offers give a price for `ml` (with no size: for the usual
/// bottle). When they do not, the other market is asked.
pub fn gives_price(stored: Option<&Held>, ml: Option<f64>) -> bool {
    let offers = offers_of(stored);
    if offers.is_empty() {
        return false;
    }
    let sizes = by_size(offers);
    match ml {
        Some(size) if size < BOTTLE_ML || size.is_nan() => !sizes.is_empty(),
        _ => sizes.iter().any(|size| size.ml >= BOTTLE_ML),
    }
}

/// What an answer is asked for: the size and the currency, each or neither.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct AnswerOptions<'a> {
    /// The size the estimate is for; with none, the usual bottle
    pub ml: Option<f64>,
    /// The currency of every amount; with none, the one the shops ask in
    pub currency: Option<&'a str>,
}

/// A perfume's prices as they are answered, from one market's stored offers: in `currency`
/// (default: the one the shops ask in), with the estimate for `ml` (default: the usual
/// bottle). `market` says whose shops they are. Offers whose currency cannot be converted
/// are left out.
pub fn answer(id: i64, stored: Option<&Held>, options: AnswerOptions<'_>, table: Option<&Rates>, market: Option<Market>, via: Via) -> Prices {
    let offers = offers_of(stored);
    let currency = options.currency.or_else(|| main_currency(offers));
    let Some(currency) = currency.filter(|currency| !currency.is_empty() && !offers.is_empty()) else {
        return Prices {
            id,
            currency: currency.map(str::to_owned),
            market: None,
            via: None,
            verified: None,
            as_of: None,
            listed: None,
            converted: None,
            rate_day: None,
            estimate: None,
            sizes: Vec::new(),
            offers: Vec::new(),
        };
    };
    let mut converted = false;
    let mut dropped = false;
    let mut listing_counts = Vec::new();
    let priced = per_shop_inner(
        offers.iter().filter_map(|offer| {
            let Some(price) = convert(offer.price, &offer.currency, currency, table) else {
                dropped = true;
                return None;
            };
            converted |= offer.currency != currency;
            Some(Ask { shop: &offer.shop, ml: offer.ml, price })
        }),
        true,
        options.ml.is_none().then_some(&mut listing_counts),
    );
    let sizes = sizes_of(&priced);
    let ml = options.ml.or_else(|| if dropped { usual_size(&sizes, Some(&shops_listing(offers))) } else { usual_size(&sizes, Some(&listing_counts)) });
    let found = ml.filter(|ml| *ml != 0.0 && !ml.is_nan()).and_then(|ml| estimate(&sizes, ml));
    // The sizes the estimate is made from
    let from = |size: &SizePrice| {
        found.is_some_and(|found| match found.basis {
            Basis::Shops => size.ml == found.ml,
            Basis::Scaled => found.ml < BOTTLE_ML || size.ml >= BOTTLE_ML,
        })
    };
    let unverified = offers.iter().any(|offer| {
        offer.verified == Some(false)
            && sizes.iter().any(|size| from(size) && size.ml == offer.ml)
            && priced.iter().any(|priced| priced.ml == offer.ml && priced.shop == offer.shop)
    });
    let seen = stored.and_then(|stored| stored.seen_at.or(stored.at)).filter(|seen| *seen != 0);
    let rate_day = table.filter(|_| converted).map(|table| table.day.clone());
    Prices {
        id,
        currency: Some(currency.to_owned()),
        market,
        via: market.map(|_| via),
        verified: unverified.then_some(false),
        as_of: seen.map(|seen| clock::iso(seen.saturating_mul(1000))),
        listed: Some(stored.is_none_or(listed_now)),
        converted: rate_day.as_ref().map(|_| true),
        rate_day,
        estimate: found.map(|found| Estimate { price: cents(found.price), low: found.low.map(cents), high: found.high.map(cents), ..found }),
        sizes: sizes.iter().map(|size| SizePrice { price: cents(size.price), low: cents(size.low), high: cents(size.high), ..*size }).collect(),
        offers: priced.iter().map(|priced| Priced { shop: priced.shop.to_owned(), ml: priced.ml, price: cents(priced.price) }).collect(),
    }
}

#[cfg(test)]
#[path = "prices_test.rs"]
mod tests;
