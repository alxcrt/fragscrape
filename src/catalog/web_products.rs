//! What a shop's page records of the products on it, and which of those records are offers
//! of the perfume asked for (webProducts.ts).
//!
//! A page is read for its records only: JSON-LD blocks and microdata. What the page says in
//! prose supplies no facts. A record is followed along its own path (an offer, the item it
//! offers, the product and the groups above it), so that a name, a size or a condition is
//! never taken from another product on the page.
//!
//! The TypeScript walked JavaScript values (`JSON.parse`, objects built from microdata) and
//! told them apart by what they are in JavaScript. So the records are kept here as such
//! values ([`Js`]) in one list, a value named by its place in it: two objects that read the
//! same are still two, as they are there.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

use indexmap::IndexMap;
use regex::Regex;
use serde::{Deserialize, Serialize};

use crate::catalog::markets::{Market, market_currency};
use crate::catalog::normalize::{normalize_onto, normalize_text, strength, token_weight, tokenize, tokens_of};
use crate::catalog::prices::{BOTTLE_ML, MAX_PRICE, Offer, OwnCheck, Rates, Sold, convert, link_path_tokens, sizes_in_text};
use crate::catalog::web_offers::{market_offers, storefront};
use crate::html::{Document, Node, selector};
use crate::{clock, js};

/// A price: the amount (above nothing, below [`MAX_PRICE`]) and its currency, three capital letters.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Money {
    pub amount: f64,
    pub currency: String,
}

/// One way a page offers a product: an offer with everything that stands on its path (the
/// item offered, the product, the groups above it).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProductPath {
    /// The names along the path, the offer's own first
    pub names: Vec<String>,
    /// Every brand or maker stated along the path
    pub brands: Vec<String>,
    /// The one price asked, when the record states one and only one
    pub price: Option<Money>,
    /// The one size in millilitres, when the record states one and only one
    pub size: Option<f64>,
    /// The stock as schema.org names it ("InStock"), as stated
    pub availability: Option<String>,
    /// Every condition stated along the path ("NewCondition", "UsedCondition")
    pub conditions: Vec<String>,
    /// Until when the price holds, as stated
    pub valid_until: Vec<String>,
    /// From when the price holds, as stated
    pub valid_from: Vec<String>,
}

/// A product as a shop's page records it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ShopProduct {
    pub name: String,
    pub brand: Option<String>,
    pub offers: Vec<ProductPath>,
}

// ---------- JavaScript's values ----------

/// The place of a value in the [`Heap`]: what makes two objects that read the same two.
type Id = u32;

/// An object's own properties, in JavaScript's order.
type Fields<'a> = IndexMap<Cow<'a, str>, Id>;

/// A value as JavaScript holds it, as far as records are made of them.
#[derive(Debug)]
enum Js<'a> {
    Null,
    Bool(bool),
    Number(f64),
    Text(Cow<'a, str>),
    List(Vec<Id>),
    Node(Fields<'a>),
    /// What is neither of these and no record either: a function, an object made from
    /// something else than objects are
    Other,
}

/// Every value read from a page.
#[derive(Debug, Default)]
struct Heap<'a> {
    values: Vec<Js<'a>>,
}

/// What `array(v)` gives: nothing for a value that is none, a list's items, or the value alone
enum Items<'h> {
    Many(std::slice::Iter<'h, Id>),
    One(Option<Id>),
}

impl Iterator for Items<'_> {
    type Item = Id;

    fn next(&mut self) -> Option<Id> {
        match self {
            Self::Many(items) => items.next().copied(),
            Self::One(item) => item.take(),
        }
    }
}

impl<'a> Heap<'a> {
    fn put(&mut self, value: Js<'a>) -> Id {
        let id = Id::try_from(self.values.len()).unwrap_or(Id::MAX);
        self.values.push(value);
        id
    }

    fn at(&self, id: Id) -> &Js<'a> {
        self.values.get(id as usize).unwrap_or(&Js::Null)
    }

    /// `nodeOf(v)`: the properties of a value that is an object
    fn fields(&self, id: Id) -> Option<&Fields<'a>> {
        match self.at(id) {
            Js::Node(fields) => Some(fields),
            _ => None,
        }
    }

    /// `n[key]`; `None` is JavaScript's `undefined`
    fn field(&self, node: Id, key: &str) -> Option<Id> {
        self.fields(node)?.get(key).copied()
    }

    /// `v == null`
    fn nullish(&self, value: Option<Id>) -> bool {
        value.is_none_or(|id| matches!(self.at(id), Js::Null))
    }

    /// `a ?? b`
    fn or(&self, a: Option<Id>, b: Option<Id>) -> Option<Id> {
        if self.nullish(a) { b } else { a }
    }

    /// `!!v`
    fn truthy(&self, value: Option<Id>) -> bool {
        value.is_some_and(|id| match self.at(id) {
            Js::Null => false,
            Js::Bool(b) => *b,
            Js::Number(n) => *n != 0.0 && !n.is_nan(),
            Js::Text(text) => !text.is_empty(),
            Js::List(_) | Js::Node(_) | Js::Other => true,
        })
    }

    /// `array(v)`
    fn array(&self, value: Option<Id>) -> Items<'_> {
        match value {
            Some(id) => match self.at(id) {
                Js::Null => Items::One(None),
                Js::List(items) => Items::Many(items.iter()),
                _ => Items::One(Some(id)),
            },
            None => Items::One(None),
        }
    }

    /// `typeof v === 'string'`
    fn string(&self, value: Option<Id>) -> Option<&str> {
        match self.at(value?) {
            Js::Text(text) => Some(text),
            _ => None,
        }
    }

    /// What a value says in words: a text in one line, a number as written, an object by
    /// its name or its value.
    fn text(&self, value: Option<Id>) -> Option<String> {
        let mut value = value?;
        loop {
            match self.at(value) {
                Js::Text(text) => return one_line(text),
                Js::Number(number) => return Some(js::number_to_string(*number)),
                Js::Node(fields) => {
                    let named = |key: &str| fields.get(key).copied();
                    value = self.or(self.or(named("name"), named("@value")), named("value"))?;
                }
                _ => return None,
            }
        }
    }

    /// The kinds a record says it is, without schema.org's address
    fn types(&self, node: Id) -> impl Iterator<Item = &str> {
        self.array(self.field(node, "@type")).filter_map(|kind| self.string(Some(kind))).map(term)
    }

    fn is(&self, node: Id, kind: &str) -> bool {
        self.types(node).any(|named| named == kind)
    }
}

/// `v.replace(/\s+/g, ' ').trim() || null`
fn one_line(text: &str) -> Option<String> {
    let mut out = String::with_capacity(text.len());
    for word in js::words(text) {
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(word);
    }
    (!out.is_empty()).then_some(out)
}

/// A schema.org term without the address before it: `v.replace(/^https?:\/\/schema.org\//, '')`.
/// The dot of that pattern stands for any one character.
fn term(value: &str) -> &str {
    let named = || {
        let rest = value.strip_prefix("http")?;
        let rest = rest.strip_prefix('s').unwrap_or(rest).strip_prefix("://schema")?;
        let mut rest = rest.chars();
        let any = rest.next()?;
        (any.len_utf16() == 1 && !matches!(any, '\n' | '\r' | '\u{2028}' | '\u{2029}')).then_some(rest.as_str())?.strip_prefix("org/")
    };
    named().unwrap_or(value)
}

/// `s.split(/\s+/)`: the parts between runs of white space; a text that starts or ends with
/// white space has an empty part there, and an empty text is one empty part.
fn split_spaces(text: &str) -> impl Iterator<Item = &str> {
    let mut rest = Some(text);
    std::iter::from_fn(move || {
        let text = rest?;
        match text.find(js::is_space) {
            Some(at) => {
                rest = Some(text[at..].trim_start_matches(js::is_space));
                Some(&text[..at])
            }
            None => {
                rest = None;
                Some(text)
            }
        }
    })
}

/// An object's properties in the order JavaScript keeps them: those named by an array
/// index first, by their number, then the others as they came.
fn in_js_order(fields: Fields<'_>) -> Fields<'_> {
    let index = |key: &str| {
        let digits = key.len() <= 10 && key.as_bytes().first().is_some_and(u8::is_ascii_digit) && key.bytes().all(|c| c.is_ascii_digit());
        (digits && (key == "0" || !key.starts_with('0'))).then(|| key.parse::<u64>().ok()).flatten().filter(|n| *n < 4_294_967_295)
    };
    if !fields.keys().any(|key| index(key).is_some()) {
        return fields;
    }
    let (mut numbered, named): (Vec<_>, Vec<_>) = fields.into_iter().partition(|(key, _)| index(key).is_some());
    numbered.sort_by_key(|(key, _)| index(key));
    numbered.into_iter().chain(named).collect()
}

// ---------- JSON.parse ----------

/// `JSON.parse(text)` into the heap: the value's place, or `None` where JavaScript throws.
///
/// Its own reader, not serde_json's: a block may be nested as deep as it likes (the limit
/// is the record reader's, which then reads nothing of the page), and a number too large is
/// infinite, not an error. A property named `__proto__` is left out: the TypeScript read
/// every object through a copy without it.
fn parse_json<'a>(text: &'a str, heap: &mut Heap<'a>) -> Option<Id> {
    enum Open<'a> {
        List(Vec<Id>),
        Node(Fields<'a>, Cow<'a, str>),
    }
    let bytes = text.as_bytes();
    let mut at = 0;
    let space = |at: &mut usize| {
        while matches!(bytes.get(*at), Some(b' ' | b'\t' | b'\n' | b'\r')) {
            *at += 1;
        }
    };
    let mut open: Vec<Open<'a>> = Vec::new();
    loop {
        // A value starts here
        space(&mut at);
        let mut value = match *bytes.get(at)? {
            b'{' => {
                at += 1;
                space(&mut at);
                if bytes.get(at) == Some(&b'}') {
                    at += 1;
                    heap.put(Js::Node(Fields::new()))
                } else {
                    let key = json_string(text, &mut at)?;
                    space(&mut at);
                    if bytes.get(at) != Some(&b':') {
                        return None;
                    }
                    at += 1;
                    open.push(Open::Node(Fields::new(), key));
                    continue;
                }
            }
            b'[' => {
                at += 1;
                space(&mut at);
                if bytes.get(at) == Some(&b']') {
                    at += 1;
                    heap.put(Js::List(Vec::new()))
                } else {
                    open.push(Open::List(Vec::new()));
                    continue;
                }
            }
            b'"' => {
                let words = json_string(text, &mut at)?;
                heap.put(Js::Text(words))
            }
            b't' if text[at..].starts_with("true") => {
                at += 4;
                heap.put(Js::Bool(true))
            }
            b'f' if text[at..].starts_with("false") => {
                at += 5;
                heap.put(Js::Bool(false))
            }
            b'n' if text[at..].starts_with("null") => {
                at += 4;
                heap.put(Js::Null)
            }
            b'-' | b'0'..=b'9' => heap.put(Js::Number(json_number(text, &mut at)?)),
            _ => return None,
        };
        // A value has ended: it goes into what is open around it, which may end with it
        loop {
            space(&mut at);
            match open.last_mut() {
                None => return (at == bytes.len()).then_some(value),
                Some(Open::List(items)) => {
                    items.push(value);
                    match *bytes.get(at)? {
                        b',' => {
                            at += 1;
                            break;
                        }
                        b']' => {
                            at += 1;
                            let Some(Open::List(items)) = open.pop() else { return None };
                            value = heap.put(Js::List(items));
                        }
                        _ => return None,
                    }
                }
                Some(Open::Node(fields, key)) => {
                    if key != "__proto__" {
                        fields.insert(std::mem::take(key), value);
                    }
                    match *bytes.get(at)? {
                        b',' => {
                            at += 1;
                            space(&mut at);
                            *key = json_string(text, &mut at)?;
                            space(&mut at);
                            if bytes.get(at) != Some(&b':') {
                                return None;
                            }
                            at += 1;
                            break;
                        }
                        b'}' => {
                            at += 1;
                            let Some(Open::Node(fields, _)) = open.pop() else { return None };
                            value = heap.put(Js::Node(in_js_order(fields)));
                        }
                        _ => return None,
                    }
                }
            }
        }
    }
}

/// A JSON string that starts at `at`; `at` is moved past it.
fn json_string<'a>(text: &'a str, at: &mut usize) -> Option<Cow<'a, str>> {
    let bytes = text.as_bytes();
    if bytes.get(*at) != Some(&b'"') {
        return None;
    }
    let start = *at + 1;
    let mut i = start;
    // Most strings are written as they are
    loop {
        match *bytes.get(i)? {
            b'"' => {
                *at = i + 1;
                return Some(Cow::Borrowed(&text[start..i]));
            }
            b'\\' => break,
            0..=0x1f => return None,
            _ => i += 1,
        }
    }
    let mut out = String::with_capacity(i - start + 16);
    out.push_str(&text[start..i]);
    let hex = |from: usize| -> Option<u32> {
        let digits = text.get(from..from + 4)?;
        digits.bytes().all(|c| c.is_ascii_hexdigit()).then(|| u32::from_str_radix(digits, 16).ok()).flatten()
    };
    loop {
        match *bytes.get(i)? {
            b'"' => {
                *at = i + 1;
                return Some(Cow::Owned(out));
            }
            b'\\' => {
                let escaped = *bytes.get(i + 1)?;
                i += 2;
                match escaped {
                    b'"' => out.push('"'),
                    b'\\' => out.push('\\'),
                    b'/' => out.push('/'),
                    b'b' => out.push('\u{8}'),
                    b'f' => out.push('\u{c}'),
                    b'n' => out.push('\n'),
                    b'r' => out.push('\r'),
                    b't' => out.push('\t'),
                    b'u' => {
                        let unit = hex(i)?;
                        i += 4;
                        // Two halves make one character; a half alone is none a text here can hold
                        let low = if (0xd800..0xdc00).contains(&unit) && bytes.get(i) == Some(&b'\\') && bytes.get(i + 1) == Some(&b'u') {
                            hex(i + 2).filter(|low| (0xdc00..0xe000).contains(low))
                        } else {
                            None
                        };
                        match low {
                            Some(low) => {
                                i += 6;
                                out.push(char::from_u32(0x10000 + ((unit - 0xd800) << 10) + (low - 0xdc00)).unwrap_or(char::REPLACEMENT_CHARACTER));
                            }
                            None => out.push(char::from_u32(unit).unwrap_or(char::REPLACEMENT_CHARACTER)),
                        }
                    }
                    _ => return None,
                }
            }
            0..=0x1f => return None,
            _ => {
                let from = i;
                i += 1;
                while bytes.get(i).is_some_and(|c| !matches!(c, b'"' | b'\\' | 0..=0x1f)) {
                    i += 1;
                }
                out.push_str(&text[from..i]);
            }
        }
    }
}

/// A JSON number that starts at `at`; `at` is moved past it.
fn json_number(text: &str, at: &mut usize) -> Option<f64> {
    let bytes = text.as_bytes();
    let start = *at;
    let mut i = start;
    let digits = |i: &mut usize| {
        let from = *i;
        while bytes.get(*i).is_some_and(u8::is_ascii_digit) {
            *i += 1;
        }
        *i - from
    };
    if bytes.get(i) == Some(&b'-') {
        i += 1;
    }
    if bytes.get(i) == Some(&b'0') {
        i += 1;
    } else if digits(&mut i) == 0 {
        return None;
    }
    if bytes.get(i) == Some(&b'.') {
        i += 1;
        if digits(&mut i) == 0 {
            return None;
        }
    }
    if matches!(bytes.get(i), Some(b'e' | b'E')) {
        i += 1;
        if matches!(bytes.get(i), Some(b'+' | b'-')) {
            i += 1;
        }
        if digits(&mut i) == 0 {
            return None;
        }
    }
    *at = i;
    text[start..i].parse().ok()
}

// ---------- what a record states ----------

/// The names every JavaScript object answers to without having them: a microdata property
/// of such a name was found there before it was first set.
const OF_EVERY_OBJECT: [&str; 11] = [
    "constructor",
    "__defineGetter__",
    "__defineSetter__",
    "hasOwnProperty",
    "__lookupGetter__",
    "__lookupSetter__",
    "isPrototypeOf",
    "propertyIsEnumerable",
    "toString",
    "valueOf",
    "toLocaleString",
];

/// The names every JavaScript list answers to besides: an object made from a list (a
/// microdata property named `__proto__` makes it so) has them too.
const OF_EVERY_LIST: [&str; 38] = [
    "at",
    "concat",
    "copyWithin",
    "fill",
    "find",
    "findIndex",
    "findLast",
    "findLastIndex",
    "lastIndexOf",
    "pop",
    "push",
    "reverse",
    "shift",
    "unshift",
    "slice",
    "sort",
    "splice",
    "includes",
    "indexOf",
    "join",
    "keys",
    "entries",
    "values",
    "forEach",
    "filter",
    "flat",
    "flatMap",
    "map",
    "every",
    "some",
    "reduce",
    "reduceRight",
    "toReversed",
    "toSorted",
    "toSpliced",
    "with",
    "toLocaleString",
    "toString",
];

fn is_product(kind: &str) -> bool {
    matches!(kind, "Product" | "ProductGroup" | "ProductModel" | "IndividualProduct" | "SomeProducts")
}

fn is_list(kind: &str) -> bool {
    matches!(kind, "ItemList" | "ListItem" | "OfferCatalog" | "CollectionPage" | "SearchResultsPage")
}

/// A price as a record writes it: a number, or one in a text.
/// Schema prices are decimal scalars. A comma decimal is accepted, never currency prose.
fn amount_in(text: &str) -> Option<f64> {
    let s = js::trim(text);
    let bytes = s.as_bytes();
    let digits = |from: usize| bytes[from.min(bytes.len())..].iter().take_while(|c| c.is_ascii_digit()).count();
    let separator = |at: usize, which: u8| bytes.get(at) == Some(&which);
    let cents = |from: usize| (1..=2).contains(&digits(from)) && from + digits(from) == bytes.len();
    let whole = digits(0);
    if whole == 0 {
        return None;
    }
    // 89 · 89.9 · 89,90
    if whole == bytes.len() {
        return s.parse::<f64>().ok();
    }
    if separator(whole, b'.') && cents(whole + 1) {
        return s.parse::<f64>().ok();
    }
    if separator(whole, b',') && cents(whole + 1) {
        if bytes.len() <= 64 {
            let mut buf = [0u8; 64];
            buf[..bytes.len()].copy_from_slice(bytes);
            buf[whole] = b'.';
            return std::str::from_utf8(&buf[..bytes.len()]).ok()?.parse::<f64>().ok();
        }
        return s.replacen(',', ".", 1).parse::<f64>().ok();
    }
    // 1.029,90 · 1,029.90
    if whole > 3 {
        return None;
    }
    for (group, decimal) in [(b'.', b','), (b',', b'.')] {
        let mut at = whole;
        while separator(at, group) && digits(at + 1) == 3 {
            at += 4;
        }
        if at > whole && separator(at, decimal) && cents(at + 1) {
            if bytes.len() <= 64 {
                let mut buf = [0u8; 64];
                let mut len = 0;
                for &b in bytes {
                    if b != group {
                        buf[len] = if b == decimal { b'.' } else { b };
                        len += 1;
                    }
                }
                return std::str::from_utf8(&buf[..len]).ok()?.parse::<f64>().ok();
            }
            return s
                .chars()
                .filter(|c| *c != char::from(group))
                .map(|c| if c == char::from(decimal) { '.' } else { c })
                .collect::<String>()
                .parse::<f64>()
                .ok();
        }
    }
    None
}

static SIZE_PROPERTY: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new("size|inhalt|volum|conten|gr(?:ö|oe)(?:ß|ss)e|capaci|f(?:ü|ue)llmenge|menge|taille|format|quantit|inhoud|tama(?:ñ|n)o|dimension")
        .expect("a pattern that is written here")
});

/// Whether a property's name says it is a size, whatever its case. As the TypeScript's
/// pattern compared them: a letter with its other case, and nothing else with it.
fn names_a_size(name: &str) -> bool {
    let lower: String = name
        .chars()
        .map(|c| match c {
            'Ö' => 'ö',
            'Ü' => 'ü',
            'Ñ' => 'ñ',
            other => other.to_ascii_lowercase(),
        })
        .collect();
    SIZE_PROPERTY.is_match(&lower)
}

static PACK: LazyLock<Regex> = LazyLock::new(|| {
    let s = js::SPACE;
    Regex::new(&format!(r"(?i)[0-9]+[{s}]*[x×][{s}]*[0-9]+(?:[.,][0-9]+)?[{s}]*(?:ml|cl|(?:fl\.?[{s}]*)?oz)(?-u:\b)")).expect("a pattern that is written here")
});

/// What a text says of a size: whether it states one at all, and the size when it states
/// one and only one (a pack, "3 x 20 ml", states several).
#[derive(Debug, Clone, Copy, PartialEq)]
struct SizeStated {
    stated: bool,
    size: Option<f64>,
}

fn size_text(value: &str) -> SizeStated {
    if value.is_empty() {
        return SizeStated { stated: false, size: None };
    }
    let found = sizes_in_text(value, true);
    let mut sizes: Vec<f64> = Vec::new();
    for ml in found.metric.into_iter().chain(found.ounces) {
        if !sizes.contains(&ml) {
            sizes.push(ml);
        }
    }
    let pack = value.contains(['x', 'X', '×']) && PACK.is_match(value);
    SizeStated { stated: pack || !sizes.is_empty(), size: if !pack && sizes.len() == 1 { sizes.first().copied() } else { None } }
}

/// A record on the path of an offer: a value read from the page, or an item with the offer
/// that offers it put in the place of its own (`{ ...item, offers: n }`).
#[derive(Debug, Clone, Copy)]
struct Level {
    node: Id,
    offers: Option<Id>,
}

impl Level {
    const fn of(node: Id) -> Self {
        Self { node, offers: None }
    }
}

/// More paths than any page that means well records, and more steps than reading them
/// takes: a page whose records point at each other in circles is read as one too large.
const MOST_PATHS: usize = 250_000;
const MOST_STEPS: usize = 1_000_000;

/// The records of one page, read and ready to be walked.
struct Records<'h, 'a> {
    heap: &'h Heap<'a>,
    /// The records that others point to by their `@id`
    ids: HashMap<&'h str, Id>,
    /// The `@id`s and the values that are no products of the page's own: items of a list,
    /// variants of a group
    excluded_ids: HashSet<&'h str>,
    excluded: HashSet<Id>,
    steps: usize,
    paths: usize,
}

impl<'h> Records<'h, '_> {
    fn field(&self, level: Level, key: &str) -> Option<Id> {
        match level.offers {
            Some(offers) if key == "offers" => Some(offers),
            _ => self.heap.field(level.node, key),
        }
    }

    fn id_of(&self, node: Id) -> Option<&'h str> {
        self.heap.string(self.heap.field(node, "@id"))
    }

    /// The record a value is: itself, or the one its `@id` points to when it is nothing but that
    fn resolve(&self, value: Option<Id>) -> Option<Id> {
        let value = value?;
        let fields = self.heap.fields(value)?;
        if fields.len() == 1
            && let Some(id) = self.id_of(value)
        {
            return Some(self.ids.get(id).copied().unwrap_or(value));
        }
        Some(value)
    }

    fn price_of(&self, node: Id) -> (Option<Money>, Option<Id>) {
        let heap = self.heap;
        let stated = |node: Id, key: &str| !heap.nullish(heap.field(node, key));
        if heap.is(node, "AggregateOffer")
            || stated(node, "referenceQuantity")
            || stated(node, "eligibleQuantity")
            || stated(node, "validForMemberTier")
            || stated(node, "eligibleCustomerType")
        {
            return (None, None);
        }
        let mut spec = None;
        let (mut value, mut currency) = (heap.field(node, "price"), heap.field(node, "priceCurrency"));
        if heap.nullish(value) {
            let sale = |spec: Id| {
                !stated(spec, "priceType")
                    || matches!(
                        heap.text(heap.field(spec, "priceType")).as_deref(),
                        Some("SalePrice" | "https://schema.org/SalePrice" | "http://schema.org/SalePrice")
                    )
            };
            let mut specs = heap.array(heap.field(node, "priceSpecification")).filter(|spec| heap.fields(*spec).is_some()).filter(|spec| {
                !stated(*spec, "referenceQuantity") && !stated(*spec, "validForMemberTier") && !stated(*spec, "eligibleCustomerType") && sale(*spec)
            });
            let (Some(only), None) = (specs.next(), specs.next()) else { return (None, None) };
            spec = Some(only);
            value = heap.field(only, "price");
            currency = heap.or(heap.field(only, "priceCurrency"), currency);
        }
        let amount = match value.map(|value| heap.at(value)) {
            Some(Js::Number(number)) => number.is_finite().then_some(*number),
            Some(Js::Text(text)) => amount_in(text),
            _ => None,
        };
        let currency = heap.text(currency).map(|currency| currency.to_uppercase());
        let price = match (amount, currency) {
            (Some(amount), Some(currency)) if amount > 0.0 && amount < MAX_PRICE && currency.len() == 3 && currency.bytes().all(|c| c.is_ascii_uppercase()) => {
                Some(Money { amount, currency })
            }
            _ => None,
        };
        (price, spec)
    }

    /// A quantity as a text the size reader reads
    fn quantity(&self, value: Id) -> Cow<'h, str> {
        let heap = self.heap;
        if let Js::Text(text) = heap.at(value) {
            if !text.as_bytes().contains(&b'_') {
                return Cow::Borrowed(text);
            }
            // "50_00_ml" is 50.00 ml: `v.replace(/(\d)_(\d)/g, '$1.$2').replace(/_/g, ' ')`
            let bytes = text.as_bytes();
            let mut out = String::with_capacity(text.len());
            let mut at = 0;
            while at < bytes.len() {
                if bytes[at].is_ascii_digit() && bytes.get(at + 1) == Some(&b'_') && bytes.get(at + 2).is_some_and(u8::is_ascii_digit) {
                    out.push(char::from(bytes[at]));
                    out.push('.');
                    out.push(char::from(bytes[at + 2]));
                    at += 3;
                } else {
                    let end = (at + 1..=bytes.len()).find(|end| text.is_char_boundary(*end)).unwrap_or(bytes.len());
                    out.push_str(if bytes[at] == b'_' { " " } else { &text[at..end] });
                    at = end;
                }
            }
            return Cow::Owned(out);
        }
        if heap.fields(value).is_none() {
            return Cow::Borrowed("");
        }
        let said = |key: &str| heap.text(heap.field(value, key));
        let code = heap.text(heap.or(heap.field(value, "unitCode"), heap.field(value, "unitText"))).unwrap_or_default().to_lowercase();
        let unit = match code.as_str() {
            "mlt" | "ml" => Some("ml"),
            "clt" | "cl" => Some("cl"),
            "oza" | "oz" | "fl oz" | "floz" => Some("oz"),
            // What the TypeScript's table of units answered for these two, being a JavaScript object
            "constructor" => Some("function Object() { [native code] }"),
            "__proto__" => Some("[object Object]"),
            _ => None,
        };
        Cow::Owned(match unit {
            Some(unit) => format!("{} {unit}", said("value").unwrap_or_default()),
            None => [said("name"), said("value"), said("description")].into_iter().flatten().collect::<Vec<_>>().join(" "),
        })
    }

    fn size_at(&self, level: Level) -> SizeStated {
        let heap = self.heap;
        let mut fields = String::new();
        let mut push_field = |part: &str| {
            if !part.is_empty() {
                if !fields.is_empty() {
                    fields.push(' ');
                }
                fields.push_str(part);
            }
        };
        for key in ["size", "netContent", "hasMeasurement", "weight"] {
            for value in heap.array(self.field(level, key)) {
                push_field(&self.quantity(value));
            }
        }
        for property in heap.array(self.field(level, "additionalProperty")) {
            if heap.fields(property).is_none() {
                continue;
            }
            let name = heap.text(heap.or(heap.field(property, "name"), heap.field(property, "propertyID"))).unwrap_or_default();
            if names_a_size(&name) || size_text(&heap.text(heap.field(property, "value")).unwrap_or_default()).stated {
                push_field(&self.quantity(property));
            }
        }
        if !fields.is_empty() {
            let field = size_text(&fields);
            if field.stated {
                return field;
            }
        }
        match heap.text(self.field(level, "name")) {
            Some(name) => size_text(&name),
            None => SizeStated { stated: false, size: None },
        }
    }

    /// Every offer below a product, each with its path. `None` when there is no end to them.
    fn offers(&mut self, n: Level, parents: &[Level], depth: usize) -> Option<Vec<ProductPath>> {
        if depth > 12 {
            return Some(Vec::new());
        }
        self.steps += 1;
        if self.steps > MOST_STEPS {
            return None;
        }
        let heap = self.heap;
        let mut chain = Vec::with_capacity(parents.len() + 1);
        chain.push(n);
        chain.extend_from_slice(parents);
        let mut direct: Vec<Id> = Vec::new();
        for offer in heap.array(self.field(n, "offers")).filter_map(|offer| self.resolve(Some(offer))) {
            if heap.is(offer, "AggregateOffer") && heap.truthy(heap.field(offer, "offers")) {
                direct.extend(heap.array(heap.field(offer, "offers")).filter_map(|inner| self.resolve(Some(inner))));
            } else {
                direct.push(offer);
            }
        }
        let variants: Vec<Id> =
            ["hasVariant", "model"].into_iter().flat_map(|key| heap.array(self.field(n, key))).filter_map(|variant| self.resolve(Some(variant))).collect();
        self.paths += direct.len();
        if self.paths > MOST_PATHS {
            return None;
        }
        // A shared product name is not a size label for several prices or variants.
        let names_the_size = variants.is_empty() && direct.len() == 1 && !heap.is(n.node, "ProductGroup");
        let mut paths: Vec<ProductPath> = direct
            .iter()
            .map(|&offer| {
                let item = self.resolve(heap.field(offer, "itemOffered"));
                let own_arr = [Level::of(offer), Level::of(item.unwrap_or(offer))];
                let own = &own_arr[..1 + usize::from(item.is_some())];
                let stated = own.iter().chain(names_the_size.then_some(&n)).map(|level| self.size_at(*level)).find(|size| size.stated);
                let (price, spec) = self.price_of(offer);
                let along = || own.iter().chain(&chain).copied();
                let constraints = || along().chain(spec.map(Level::of));
                ProductPath {
                    names: along().filter_map(|level| heap.text(self.field(level, "name"))).collect(),
                    brands: along()
                        .flat_map(|level| heap.array(heap.or(self.field(level, "brand"), self.field(level, "manufacturer"))))
                        .filter_map(|brand| heap.text(Some(brand)))
                        .collect(),
                    price,
                    size: stated.and_then(|size| size.size),
                    availability: heap.text(heap.field(offer, "availability")).map(|stock| term(&stock).to_owned()),
                    conditions: constraints()
                        .flat_map(|level| heap.array(self.field(level, "itemCondition")))
                        .filter_map(|condition| heap.text(Some(condition)))
                        .map(|condition| term(&condition).to_owned())
                        .collect(),
                    valid_until: constraints()
                        .flat_map(|level| [heap.text(self.field(level, "priceValidUntil")), heap.text(self.field(level, "validThrough"))])
                        .flatten()
                        .collect(),
                    valid_from: constraints().filter_map(|level| heap.text(self.field(level, "validFrom"))).collect(),
                }
            })
            .collect();
        for variant in variants {
            paths.append(&mut self.offers(Level::of(variant), &chain, depth + 1)?);
        }
        Some(paths)
    }
}

/// Visit every `[itemprop]` descendant of `node` whose nearest `[itemscope]` ancestor is `node`,
/// in document order, without descending past nested `[itemscope]` boundaries.
fn walk_itemprops<'a>(node: Node<'a>, visit: &mut impl FnMut(Node<'a>)) {
    for child in node.children() {
        if child.attr("itemprop").is_some() {
            visit(child);
        }
        if child.attr("itemscope").is_none() {
            walk_itemprops(child, visit);
        }
    }
}

/// A microdata item as the object the TypeScript made of it: its `itemtype`s as `@type`,
/// and every `itemprop` that is its own (not of an item inside it), an item inside as an
/// object in turn.
fn micro<'a>(heap: &mut Heap<'a>, el: Node<'a>, depth: usize) -> Id {
    let kinds = split_spaces(el.attr("itemtype").unwrap_or("")).map(|kind| heap.put(Js::Text(Cow::Borrowed(kind)))).collect();
    let mut fields = Fields::new();
    fields.insert(Cow::Borrowed("@type"), heap.put(Js::List(kinds)));
    if depth > 12 {
        return heap.put(Js::Node(fields));
    }
    // What the object is made from, once a property named `__proto__` was set (see below)
    let mut made_from: Option<Vec<Id>> = None;
    walk_itemprops(el, &mut |child| {
        let value = if child.attr("itemscope").is_some() {
            micro(heap, child, depth + 1)
        } else {
            let stated = ["content", "href", "src", "datetime", "value"].into_iter().find_map(|name| child.attr(name)).unwrap_or_else(|| child.text());
            heap.put(Js::Text(Cow::Borrowed(stated)))
        };
        for key in split_spaces(child.attr("itemprop").unwrap_or("")) {
            // In JavaScript this one names what an object is made from, and sets no property:
            // from then on the object is made from a list, of what it was made from before
            // and this value
            if key == "__proto__" {
                let mut list = made_from.take().unwrap_or_else(|| vec![heap.put(Js::Other)]);
                list.push(value);
                made_from = Some(list);
                continue;
            }
            // What the object answers for the name before it is set: its own property, or
            // what it is made from has (a list's items, its length and its functions; the
            // functions of every object)
            let held = match (fields.get(key), &made_from) {
                (Some(&held), _) => Some(held),
                (None, Some(list)) if key == "length" => Some(heap.put(Js::Number(list.len() as f64))),
                (None, Some(list)) if key.parse::<usize>().is_ok_and(|at| at < list.len() && at.to_string() == key) => {
                    key.parse::<usize>().ok().and_then(|at| list.get(at).copied())
                }
                (None, Some(_)) if OF_EVERY_LIST.contains(&key) => Some(heap.put(Js::Other)),
                (None, _) if OF_EVERY_OBJECT.contains(&key) => Some(heap.put(Js::Other)),
                (None, _) => None,
            };
            let before: Option<Vec<Id>> = held.map(|held| heap.array(Some(held)).collect());
            let set = match before {
                Some(mut items) => {
                    items.push(value);
                    heap.put(Js::List(items))
                }
                None => value,
            };
            fields.insert(Cow::Borrowed(key), set);
        }
    });
    // An object made from a list is no record to the TypeScript's reader of objects, unless
    // it has a property `constructor` of its own
    if made_from.is_some() && !fields.contains_key("constructor") {
        return heap.put(Js::Other);
    }
    heap.put(Js::Node(in_js_order(fields)))
}

/// Page records only. Offer paths retain their ancestry; page prose supplies no facts.
pub fn read_products(html: &str) -> Vec<ShopProduct> {
    let doc = Document::parse(html);
    let mut heap = Heap::default();
    let mut roots: Vec<Id> = Vec::new();
    for script in doc.select(selector!(r#"script[type="application/ld+json"]"#)).iter().take(100) {
        // Invalid blocks are unsupported.
        roots.extend(parse_json(script.text(), &mut heap));
    }
    let scoped = |node: &Node<'_>| node.attr("itemscope").is_some();
    let in_a_list = |above: Node<'_>| split_spaces(above.attr("itemtype").unwrap_or("")).any(|kind| is_list(term(kind)));
    let items: Vec<Node<'_>> = doc
        .select(selector!("[itemscope]"))
        .iter()
        .filter(|el| el.parents().find(scoped).is_none() || (el.attr("itemprop").is_none() && !el.parents().filter(scoped).any(in_a_list)))
        .take(100)
        .collect();
    for el in items {
        roots.push(micro(&mut heap, el, 0));
    }
    let heap = &heap;

    // Every record of the page, and those others point to
    struct Indexed<'h> {
        nodes: Vec<Id>,
        ids: HashMap<&'h str, Id>,
        limited: bool,
    }
    fn index<'h>(heap: &'h Heap<'_>, value: Id, depth: usize, found: &mut Indexed<'h>) {
        if depth > 12 || found.nodes.len() >= 2000 {
            found.limited = true;
            return;
        }
        match heap.at(value) {
            Js::List(items) => items.iter().for_each(|item| index(heap, *item, depth + 1, found)),
            Js::Node(fields) => {
                found.nodes.push(value);
                if let Some(id) = heap.string(fields.get("@id").copied())
                    && fields.len() > 1
                {
                    found.ids.insert(id, value);
                }
                fields.values().for_each(|inner| index(heap, *inner, depth + 1, found));
            }
            _ => {}
        }
    }
    let mut found = Indexed { nodes: Vec::new(), ids: HashMap::new(), limited: false };
    for root in &roots {
        index(heap, *root, 0, &mut found);
        if found.limited {
            return Vec::new();
        }
    }
    let mut records = Records { heap, ids: found.ids, excluded_ids: HashSet::new(), excluded: HashSet::new(), steps: 0, paths: 0 };

    // What stands in a list, and the variants of a group, are no products of the page's own.
    // A value marked from nearer the top is marked with all a later marking would add.
    fn mark<'h>(records: &mut Records<'h, '_>, value: Id, depth: usize, marked: &mut HashMap<Id, usize>) {
        if depth > 12 {
            return;
        }
        if let Js::List(items) = records.heap.at(value) {
            items.iter().for_each(|item| mark(records, *item, depth + 1, marked));
            return;
        }
        let Some(node) = records.resolve(Some(value)) else { return };
        if marked.get(&value).is_some_and(|before| *before <= depth) {
            return;
        }
        marked.insert(value, depth);
        if let Some(id) = records.id_of(node) {
            records.excluded_ids.insert(id);
        }
        // Embedded objects keep their own identity even when they have no @id.
        records.excluded.insert(value);
        let heap = records.heap;
        heap.fields(node).into_iter().flat_map(|fields| fields.values()).for_each(|inner| mark(records, *inner, depth + 1, marked));
    }
    let mut marked = HashMap::new();
    for &node in &found.nodes {
        if heap.types(node).any(is_list) {
            heap.fields(node).into_iter().flat_map(|fields| fields.values()).for_each(|inner| mark(&mut records, *inner, 0, &mut marked));
        }
        for raw in heap.array(heap.field(node, "hasVariant")).chain(heap.array(heap.field(node, "model"))) {
            if let Some(variant) = records.resolve(Some(raw))
                && heap.fields(raw).is_some_and(|fields| fields.len() == 1)
                && let Some(id) = records.id_of(variant)
            {
                records.excluded_ids.insert(id);
            }
            if matches!(heap.at(raw), Js::List(_) | Js::Node(_)) {
                records.excluded.insert(raw);
            }
        }
    }

    /// The products below a value. `None` when there is no end to their offers.
    fn visit(records: &mut Records<'_, '_>, value: Id, depth: usize, visited: &mut HashSet<Id>, result: &mut Vec<ShopProduct>) -> Option<()> {
        let heap = records.heap;
        // A text or a number seen twice is the same to JavaScript; it holds no record either time
        if depth > 12 || !matches!(heap.at(value), Js::List(_) | Js::Node(_)) || !visited.insert(value) {
            return Some(());
        }
        if let Js::List(items) = heap.at(value) {
            for item in items {
                visit(records, *item, depth + 1, visited, result)?;
            }
            return Some(());
        }
        let Some(node) = records.resolve(Some(value)) else { return Some(()) };
        if records.excluded.contains(&value) || records.id_of(node).is_some_and(|id| records.excluded_ids.contains(id)) {
            return Some(());
        }
        if heap.types(node).any(is_list) {
            return Some(());
        }
        if heap.types(node).any(is_product) {
            let offers = records.offers(Level::of(node), &[], 0)?;
            result.push(ShopProduct {
                name: heap.text(heap.field(node, "name")).unwrap_or_default(),
                brand: heap.text(heap.or(heap.field(node, "brand"), heap.field(node, "manufacturer"))),
                offers,
            });
            return Some(());
        }
        // A standalone Offer must identify its item rather than borrow a page title.
        if heap.is(node, "Offer") && heap.truthy(heap.field(node, "itemOffered")) {
            if let Some(item) = records.resolve(heap.field(node, "itemOffered")) {
                let offers = records.offers(Level { node: item, offers: Some(node) }, &[], 0)?;
                result.push(ShopProduct { name: heap.text(heap.field(item, "name")).unwrap_or_default(), brand: heap.text(heap.field(item, "brand")), offers });
            }
            return Some(());
        }
        for inner in heap.fields(node).into_iter().flat_map(|fields| fields.values()) {
            visit(records, *inner, depth + 1, visited, result)?;
        }
        Some(())
    }
    let mut result = Vec::new();
    let mut visited = HashSet::new();
    for root in &roots {
        if visit(&mut records, *root, 0, &mut visited, &mut result).is_none() {
            return Vec::new();
        }
    }
    result
}

// ---------- which records are offers of the perfume ----------

/// What is asked of a page's records: the perfume as shops sell it, the market, what the
/// catalog knows (whether a text names this perfume before any other, whether a brand is
/// a house it knows), the moment, and the rates of the day.
#[derive(Clone, Copy)]
pub struct JudgeAsk<'a> {
    pub sold: &'a Sold,
    pub market: Market,
    pub names: &'a dyn Fn(&str) -> bool,
    pub knows_house: &'a dyn Fn(&str) -> bool,
    /// The moment asked at, in milliseconds
    pub at: i64,
    pub table: Option<&'a Rates>,
}

/// Why a record is no offer of the perfume.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Refusal {
    #[serde(rename = "another house")]
    AnotherHouse,
    #[serde(rename = "house not named")]
    HouseNotNamed,
    #[serde(rename = "not named first")]
    NotNamedFirst,
    #[serde(rename = "not own bottle")]
    NotOwnBottle,
    #[serde(rename = "not a fragrance")]
    NotAFragrance,
    #[serde(rename = "no single price")]
    NoSinglePrice,
    #[serde(rename = "another currency")]
    AnotherCurrency,
    #[serde(rename = "no single size")]
    NoSingleSize,
    #[serde(rename = "below bottle size")]
    BelowBottleSize,
    #[serde(rename = "stock unstated")]
    StockUnstated,
    #[serde(rename = "not orderable")]
    NotOrderable,
    #[serde(rename = "not new")]
    NotNew,
    #[serde(rename = "expired")]
    Expired,
    #[serde(rename = "invalid expiry")]
    InvalidExpiry,
    #[serde(rename = "not yet valid")]
    NotYetValid,
    #[serde(rename = "two prices for one size")]
    TwoPricesForOneSize,
    #[serde(rename = "no product records")]
    NoProductRecords,
}

impl Refusal {
    /// A refusal that says the page could not be read for certain, not that it offers nothing
    const fn unresolved(self) -> bool {
        matches!(
            self,
            Self::NoProductRecords | Self::NoSinglePrice | Self::NoSingleSize | Self::StockUnstated | Self::InvalidExpiry | Self::TwoPricesForOneSize
        )
    }
}

/// What a page's records come to: the offers of the perfume, why the others are none, and
/// whether some could not be read for certain.
#[derive(Debug, Clone, PartialEq)]
pub struct Judgement {
    pub offers: Vec<Offer>,
    pub refused: Vec<Refusal>,
    pub unresolved: bool,
}

fn digits_only(word: &str) -> bool {
    !word.is_empty() && word.bytes().all(|c| c.is_ascii_digit())
}

fn compact_normalized(text: &str) -> String {
    let mut out = normalize_text(text);
    out.retain(|c| c != ' ');
    out
}

/// Whether `format!(" {haystack} ").contains(&format!(" {needle} "))` for normalized strings.
fn has_whole_phrase(haystack: &str, needle: &str) -> bool {
    if needle.is_empty() {
        return haystack.is_empty();
    }
    let bytes = haystack.as_bytes();
    let mut from = 0;
    while let Some(found) = haystack[from..].find(needle) {
        let start = from + found;
        let end = start + needle.len();
        if (start == 0 || bytes[start - 1] == b' ') && (end == bytes.len() || bytes[end] == b' ') {
            return true;
        }
        from = start + 1;
    }
    false
}

/// Precomputed identity state for one [`Sold`] perfume, reused across every product offer
/// of a page or every search snippet.
pub(crate) struct PreparedSold {
    house_compact: String,
    house_norm: String,
    known: HashSet<String>,
    own_check: OwnCheck,
}

impl PreparedSold {
    pub(crate) fn new(sold: &Sold) -> Self {
        let house_norm = normalize_text(&sold.house);
        let mut house_compact = house_norm.clone();
        house_compact.retain(|c| c != ' ');
        let known: HashSet<String> = tokenize(&format!("{} {} {}", sold.house, sold.name, sold.version.as_deref().unwrap_or(""))).into_iter().collect();
        let own_check = OwnCheck::new(sold);
        Self { house_compact, house_norm, known, own_check }
    }

    pub(crate) fn identity(&self, names: &[String], brands: &[String], link_tokens: Option<&str>, ask: &JudgeAsk<'_>) -> Option<Refusal> {
        let mut own_brand = false;
        for brand in brands {
            let b = compact_normalized(brand);
            if !b.is_empty() && !self.house_compact.is_empty() && (b.contains(&self.house_compact) || self.house_compact.contains(&b)) {
                own_brand = true;
            } else if (ask.knows_house)(brand) {
                return Some(Refusal::AnotherHouse);
            }
        }
        let mut norm_buf = String::new();
        let mut joined_buf = String::new();
        let mut any_meaningful = false;
        for name in names {
            norm_buf.clear();
            normalize_onto(name, &mut norm_buf);
            if !tokens_of(&norm_buf).any(|word| token_weight(word) >= 1.0 && !digits_only(word)) {
                continue;
            }
            any_meaningful = true;
            let has_house = has_whole_phrase(&norm_buf, &self.house_norm);
            if !own_brand && !has_house {
                return Some(Refusal::HouseNotNamed);
            }
            let named = if own_brand && !has_house { (ask.names)(&format!("{} {name}", ask.sold.house)) } else { (ask.names)(name) };
            if !named {
                return Some(Refusal::NotNamedFirst);
            }
            if !self.own_check.accepts(link_tokens, name) {
                return Some(Refusal::NotOwnBottle);
            }
            joined_buf.clear();
            let mut all_known = true;
            for word in tokens_of(&norm_buf) {
                if !joined_buf.is_empty() {
                    joined_buf.push(' ');
                }
                joined_buf.push_str(word);
                if all_known && !self.known.contains(word) && token_weight(word) >= 1.0 && !digits_only(word) {
                    all_known = false;
                }
            }
            if !all_known && strength(&joined_buf, true).is_none() {
                return Some(Refusal::NotAFragrance);
            }
        }
        if !any_meaningful {
            return Some(Refusal::NotNamedFirst);
        }
        None
    }
}

/// Whether what a record is named and branded says it is the perfume asked for: `None`
/// when it does, or why not.
pub fn identity(names: &[String], brands: &[String], link: &str, ask: &JudgeAsk<'_>) -> Option<Refusal> {
    let prepared = PreparedSold::new(ask.sold);
    let link_tokens = link_path_tokens(link);
    prepared.identity(names, brands, link_tokens.as_deref(), ask)
}

/// A day as zod's `iso.date()` takes it: "2026-12-01", a day the calendar has.
fn iso_date(text: &str) -> bool {
    let bytes = text.as_bytes();
    if bytes.len() != 10 || bytes[4] != b'-' || bytes[7] != b'-' {
        return false;
    }
    let number = |from: usize, to: usize| bytes[from..to].iter().try_fold(0u32, |n, c| c.is_ascii_digit().then(|| n * 10 + u32::from(c - b'0')));
    let (Some(year), Some(month), Some(day)) = (number(0, 4), number(5, 7), number(8, 10)) else { return false };
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let days = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if leap => 29,
        2 => 28,
        _ => return false,
    };
    (1..=days).contains(&day)
}

/// A moment as zod's `iso.datetime({ offset: true })` takes it: a day, "T", the time to the
/// second or finer, and "Z" or an offset ("2026-12-01T10:00:00+01:00").
fn iso_datetime(text: &str) -> bool {
    let bytes = text.as_bytes();
    if bytes.len() < 20 || !text.is_char_boundary(10) || !iso_date(&text[..10]) || bytes[10] != b'T' {
        return false;
    }
    let digit = |at: usize| bytes.get(at).is_some_and(u8::is_ascii_digit);
    let below = |at: usize, most: u8| bytes.get(at).is_some_and(|c| (b'0'..=most).contains(c));
    let hours = |at: usize| (below(at, b'1') && digit(at + 1)) || (bytes.get(at) == Some(&b'2') && below(at + 1, b'3'));
    let sixty = |at: usize| below(at, b'5') && digit(at + 1);
    if !(hours(11) && bytes[13] == b':' && sixty(14) && bytes[16] == b':' && sixty(17)) {
        return false;
    }
    let mut at = 19;
    if bytes.get(at) == Some(&b'.') {
        at += 1;
        if !digit(at) {
            return false;
        }
        while digit(at) {
            at += 1;
        }
    }
    match bytes.get(at) {
        Some(b'Z') => at + 1 == bytes.len(),
        Some(b'+' | b'-') => at + 6 == bytes.len() && hours(at + 1) && bytes[at + 3] == b':' && sixty(at + 4),
        _ => false,
    }
}

fn offer_refusal(path: &ProductPath, currency: &str, at: i64, table: Option<&Rates>) -> Option<Refusal> {
    let Some(price) = &path.price else { return Some(Refusal::NoSinglePrice) };
    if convert(price.amount, &price.currency, currency, table).is_none() {
        return Some(Refusal::AnotherCurrency);
    }
    let Some(size) = path.size else { return Some(Refusal::NoSingleSize) };
    if size < BOTTLE_ML {
        return Some(Refusal::BelowBottleSize);
    }
    match path.availability.as_deref() {
        None | Some("") => return Some(Refusal::StockUnstated),
        Some("InStock" | "LimitedAvailability" | "OnlineOnly" | "PreOrder" | "PreSale" | "BackOrder") => {}
        Some("OutOfStock" | "SoldOut" | "Discontinued" | "InStoreOnly" | "Reserved" | "MadeToOrder") => return Some(Refusal::NotOrderable),
        Some(_) => return Some(Refusal::StockUnstated),
    }
    if path.conditions.iter().any(|condition| condition != "NewCondition") {
        return Some(Refusal::NotNew);
    }
    for until in &path.valid_until {
        let day = iso_date(until);
        if !day && !iso_datetime(until) {
            return Some(Refusal::InvalidExpiry);
        }
        // An offer holds through the end of its stated day
        let Some(end) = (if day { clock::parse(until).map(|start| start + 86_399_999) } else { clock::parse(until) }) else {
            return Some(Refusal::InvalidExpiry);
        };
        if end < at {
            return Some(Refusal::Expired);
        }
    }
    for from in &path.valid_from {
        if !iso_date(from) && !iso_datetime(from) {
            return Some(Refusal::InvalidExpiry);
        }
        if clock::parse(from).is_some_and(|start| start > at) {
            return Some(Refusal::NotYetValid);
        }
    }
    None
}

/// Offers from shop records only.
pub fn judge_products(products: &[ShopProduct], link: &str, ask: &JudgeAsk<'_>) -> Judgement {
    let mut refused: Vec<Refusal> = if products.is_empty() { vec![Refusal::NoProductRecords] } else { Vec::new() };
    let currency = market_currency(ask.market);
    let mut matching: Vec<&ProductPath> = Vec::new();
    let prepared = PreparedSold::new(ask.sold);
    let link_tokens = link_path_tokens(link);
    for path in products.iter().flat_map(|product| &product.offers) {
        match prepared.identity(&path.names, &path.brands, link_tokens.as_deref(), ask).or_else(|| offer_refusal(path, currency, ask.at, ask.table)) {
            Some(invalid) => refused.push(invalid),
            None => matching.push(path),
        }
    }
    if products.iter().any(|product| product.offers.is_empty()) {
        refused.push(Refusal::NoSinglePrice);
    }
    // Every path left has its one price and its one size
    fn priced(path: &ProductPath) -> Option<(&Money, f64)> {
        path.price.as_ref().zip(path.size)
    }
    let preferred = market_offers(matching, |path| path.price.as_ref().map_or("", |price| price.currency.as_str()), ask.market, ask.table);
    let cents = |price: &Money| js::round(convert(price.amount, &price.currency, currency, ask.table).unwrap_or(0.0) * 100.0);
    let mut prices: Vec<(f64, Vec<f64>)> = Vec::new();
    for (price, size) in preferred.iter().filter_map(|path| priced(path)) {
        let value = cents(price);
        let at = prices.iter().position(|(of, _)| *of == size).unwrap_or_else(|| {
            prices.push((size, Vec::new()));
            prices.len() - 1
        });
        if !prices[at].1.contains(&value) {
            prices[at].1.push(value);
        }
    }
    let shop = if preferred.is_empty() { String::new() } else { storefront(link) };
    let mut offers: Vec<Offer> = Vec::new();
    for path in preferred {
        let Some((price, size)) = priced(path) else { continue };
        if prices.iter().any(|(of, values)| *of == size && values.len() > 1) {
            refused.push(Refusal::TwoPricesForOneSize);
            continue;
        }
        let title = path.names.iter().find(|name| !normalize_text(name).is_empty()).map_or_else(String::new, |name| js::take(name, 200));
        let offer = Offer {
            shop: shop.clone(),
            ml: size,
            price: price.amount,
            currency: price.currency.clone(),
            link: Some(link.to_owned()),
            title: Some(title),
            verified: None,
        };
        // The last path of a size is the one kept, where the first of that size stood
        match offers.iter_mut().find(|kept| kept.ml == size) {
            Some(kept) => *kept = offer,
            None => offers.push(offer),
        }
    }
    offers.sort_by(|a, b| a.ml.total_cmp(&b.ml));
    let unresolved = refused.iter().any(|refusal| refusal.unresolved());
    Judgement { offers, refused, unresolved }
}

#[cfg(test)]
#[path = "web_products_test.rs"]
mod tests;
