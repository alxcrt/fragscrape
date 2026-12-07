//! Finding the pages that may sell a perfume: one web search, made by a model through the
//! Vercel AI Gateway, which nominates the search results that are shops' product pages.
//!
//! The TypeScript asked through the gateway's SDK (`ai`, `@ai-sdk/gateway`). There is no
//! such SDK here: this module speaks the gateway's protocol itself, sends what the SDK sent
//! and reads an answer as the SDK read it (tests/golden/web_discovery/ holds what the SDK
//! sent and how it read a corpus of answers, recorded from it by tools/golden/web_discovery.cjs).

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::future::Future;
use std::net::Ipv4Addr;
use std::rc::Rc;

use futures::FutureExt;
use futures::future::LocalBoxFuture;
use indexmap::IndexMap;
use serde_json::{Map, Value, json};
use url::{Position, Url};

use crate::catalog::markets::{Market, market_search};
use crate::catalog::prices::Sold;
use crate::catalog::upstream::{Pace, Urgency};
use crate::config::Environment;
use crate::errors::{Error, ErrorKind, Result};
use crate::{config, js, logger, net, rt};

const MINUTE: i64 = 60;
const HOUR: i64 = 60 * MINUTE;
const DAY: i64 = 24 * HOUR;

/// What a search result says of a page: its title and the words shown with it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchEvidence {
    pub title: String,
    pub snippet: String,
}

/// Pages read of one search at most, and of one retailer: the allowance goes to more shops, not one shop's country pages
const MOST_PAGES: usize = 12;
const PAGES_PER_RETAILER: usize = 2;

// ---------- a host's registrable domain ----------

/// A host's registrable domain ("notino.co.uk" of "www.notino.co.uk") and that domain
/// without its public suffix ("notino").
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Registrable<'a> {
    pub domain: &'a str,
    pub without_suffix: &'a str,
}

/// The registrable domain of `host`, a host as a parsed address writes it (lower case,
/// punycode), by the public suffix list with its private part (github.io, myshopify.com):
/// what tldts answers for `getDomain` and `getDomainWithoutSuffix` with
/// `allowPrivateDomains`. None for an address written as a number, for a host that is
/// itself a public suffix, and for a host that is no valid name.
pub fn registrable(host: &str) -> Option<Registrable<'_>> {
    // An address written as a number has no domain
    if host.starts_with('[') || host.parse::<Ipv4Addr>().is_ok() {
        return None;
    }
    // Dots at the end say nothing ("example.com.")
    let mut name = host;
    while name.len() > 1 && name.ends_with('.') {
        name = &name[..name.len() - 1];
    }
    if !valid_name(name) {
        return None;
    }
    let listed = psl::suffix(name.as_bytes())?.as_bytes().len();
    // tldts takes the name a wildcard rule hangs under ("kawasaki.jp" of "*.kawasaki.jp")
    // for a suffix too: the longest such end of the name counts, where no rule is longer
    let mut suffix = listed;
    let mut end = name;
    while end.len() > listed {
        if under_a_wildcard(end) {
            suffix = end.len();
            break;
        }
        match end.split_once('.') {
            Some((_, rest)) => end = rest,
            None => break,
        }
    }
    if suffix + usize::from(name.starts_with('.')) >= name.len() {
        return None;
    }
    // One label more than the suffix
    let before = name.len() - suffix - 1;
    let domain = &name[name[..before].rfind('.').map_or(0, |dot| dot + 1)..];
    Some(Registrable { domain, without_suffix: &domain[..domain.len() - suffix - 1] })
}

/// Whether the list has a rule for every name one label longer than `name` ("*.kawasaki.jp").
fn under_a_wildcard(name: &str) -> bool {
    // A label no rule of the list names (valid_name guarantees name.len() <= 255)
    const PREFIX: &[u8] = b"zz--zz.";
    let total = PREFIX.len() + name.len();
    if total <= 264 {
        let mut buf = [0u8; 264];
        buf[..PREFIX.len()].copy_from_slice(PREFIX);
        buf[PREFIX.len()..total].copy_from_slice(name.as_bytes());
        psl::suffix(&buf[..total]).is_some_and(|suffix| suffix.as_bytes().len() == total)
    } else {
        let longer = format!("zz--zz.{name}");
        psl::suffix(longer.as_bytes()).is_some_and(|suffix| suffix.as_bytes().len() == longer.len())
    }
}

/// Whether `name` is a host name as tldts takes one: at most 255 characters, labels of at
/// most 63 of letters, digits, `-` and `_` that neither start nor end with a `-`, none
/// empty but for a dot at the very start.
fn valid_name(name: &str) -> bool {
    let bytes = name.as_bytes();
    let Some(&first) = bytes.first() else { return false };
    if bytes.len() > 255 || !(first.is_ascii_lowercase() || first.is_ascii_digit() || first >= 128 || first == b'.' || first == b'_') {
        return false;
    }
    let (mut label, mut last) = (0, 0u8);
    for (i, &c) in bytes.iter().enumerate() {
        if c == b'.' {
            if label > 63 || (i > 0 && (last == b'.' || last == b'-')) {
                return false;
            }
            label = 0;
        } else {
            if !(c.is_ascii_lowercase() || c.is_ascii_digit() || c >= 128 || c == b'-' || c == b'_') || (c == b'-' && last == b'.') {
                return false;
            }
            label += 1;
        }
        last = c;
    }
    label <= 63 && last != b'-'
}

/// The host of an address ("" for what is none): `new URL(at).hostname`.
pub fn hostname(at: &str) -> String {
    Url::parse(at).ok().and_then(|url| url.host_str().map(str::to_owned)).unwrap_or_default()
}

// ---------- which pages are read ----------

/// What [`choose_pages`] kept of the pages nominated.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chosen {
    pub addresses: Vec<String>,
    pub truncated: bool,
}

/// Which nominated pages are read, in the order nominated: at most two of one retailer
/// (its domains by their registrable name: dior.com/de_de and dior.com/fr_fr, notino.de
/// and notino.fr are one), and at most twelve in all. `truncated` says that pages were cut
/// by the second rule only: that is a search not read in full.
pub fn choose_pages(nominated: &[String]) -> Chosen {
    let mut per_retailer: HashMap<String, usize> = HashMap::new();
    let mut kept: Vec<String> = Vec::new();
    for at in nominated {
        let host = hostname(at);
        let retailer = registrable(&host).map_or(host.as_str(), |name| name.without_suffix);
        let seen = per_retailer.entry(retailer.to_owned()).or_insert(0);
        *seen += 1;
        if *seen <= PAGES_PER_RETAILER {
            kept.push(at.clone());
        }
    }
    let truncated = kept.len() > MOST_PAGES;
    kept.truncate(MOST_PAGES);
    Chosen { addresses: kept, truncated }
}

/// What a search found: the pages to read, in the order nominated, and what the search
/// results said of every page found (also of those not nominated).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Searched {
    pub addresses: Vec<String>,
    /// By address, in the order first found
    pub pages: IndexMap<String, Vec<SearchEvidence>>,
    /// How many searches the model made
    pub searches: Option<i64>,
    /// What the model read and wrote, in tokens
    pub tokens: Option<f64>,
    /// Whether pages nominated were left out because there were more than are read
    pub truncated: Option<bool>,
}

/// What is searched for: a perfume as shops sell it, in a market.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WebAsk {
    pub sold: Sold,
    pub market: Market,
}

/// Whether prices are looked for on the web at all: only with a key for the gateway
pub fn open() -> bool {
    config::get().price_search.key.is_some()
}

/// How often a search is made. Each costs money and is only ever background work, so the
/// windows are small and the same for both shares: a shelf of perfumes no list carries is
/// worked off over hours.
pub const PER_TEN_MINUTES: i64 = 6;

/// The searches' budget and rest.
pub fn pace() -> Pace {
    Pace::new("price-search", vec![(10 * MINUTE, PER_TEN_MINUTES, PER_TEN_MINUTES), (HOUR, 20, 20), (DAY, 60, 60)])
}

/// After the gateway or the search tool refused or could not be reached: no search for ten minutes, doubling up to six hours
const REST_MS: i64 = 10 * MINUTE * 1000;
const REST_MAX_MS: i64 = 6 * HOUR * 1000;

/// For how many more seconds no search can be made: it rests, or its budget is used up (0: one can be made now)
pub fn wait_for() -> Result<i64> {
    let pace = pace();
    Ok(pace.paused_for()?.max(pace.free_in(Urgency::Background)?))
}

// ---------- the search ----------

const RESULTS: u32 = 10;
const TOKENS_PER_PAGE: u32 = 600;
/// A bound on the requests one search may take. As tried (the contract test runs the SDK's
/// recorded answers), the gateway makes the model's searches inside one request, and no
/// second request follows for a tool the provider runs; the bound is for the day that changes.
const STEPS: usize = 4;
const TIME_LIMIT_MS: u64 = 90 * 1000;

/// What is asked of the model.
pub fn question(sold: &Sold, shops: &str) -> String {
    let named: Vec<&str> =
        [Some(sold.house.as_str()), Some(sold.name.as_str()), sold.version.as_deref()].into_iter().flatten().filter(|part| !part.is_empty()).collect();
    format!(
        "Find product pages where {shops} sell a new bottle of the perfume \"{}\".\n\
         Make at most two searches. Then nominate the exact addresses of search results that are shops' or the house's own product pages, the most likely first. At most twelve pages.\n\
         Exclude listings of many products, marketplaces, price comparisons, reviews, forums, articles, gift sets, testers, refills, samples, decants and other editions. Leave pages empty when no result is such a product page.",
        named.join(" ")
    )
}

const NOT_SHOPS: [&str; 22] = [
    "ebay",
    "etsy",
    "vinted",
    "amazon",
    "idealo",
    "guenstiger",
    "billiger",
    "geizhals",
    "geizkragen",
    "klarna",
    "testberichte",
    "kaufland",
    "rakuten",
    "kleinanzeigen",
    "willhaben",
    "shpock",
    "catawiki",
    "vestiairecollective",
    "mercari",
    "poshmark",
    "pricerunner",
    "kelkoo",
];
const NOT_PAGES: [&str; 8] = ["parfumo", "fragrantica", "localhost", "local", "internal", "lan", "home", "onion"];

/// An address as Node writes it. The `url` crate follows the URL standard as it is now,
/// which writes a `^` in a path as "%5E"; Node 22, which the addresses stored were written
/// by, leaves it as it is. Everything else the two write alike
/// (tests/golden/web_discovery/address.json).
fn as_node_writes(text: &str, target: &Url) -> String {
    if !text.contains('^') {
        return target.as_str().to_owned();
    }
    format!("{}{}{}", &target[..Position::BeforePath], path_as_node_writes(text, target), &target[Position::AfterPath..])
}

/// The path of an address as Node writes it (`new URL(text).pathname`, `target` being
/// `text` read): with every `^` left as it is.
pub(crate) fn path_as_node_writes(text: &str, target: &Url) -> String {
    if !text.contains('^') {
        return target.path().to_owned();
    }
    // Which "%5E" of the path was a `^` and which was written so: read with a `~` for every
    // `^` (a path keeps it as it is, and it changes nothing else), only those written so are left
    match Url::parse(&text.replace('^', "~")) {
        Ok(other) => with_carets(target.path(), other.path()),
        Err(_) => target.path().to_owned(),
    }
}

/// A path with each `^` left as it is: `written` holds "%5E" for it, `other` is the same
/// path read from a text with a `~` in the place of every `^`.
fn with_carets(mut written: &str, mut rest: &str) -> String {
    let mut path = String::with_capacity(written.len());
    while let Some(c) = written.chars().next() {
        let caret = written.starts_with("%5E") && !rest.starts_with("%5E");
        path.push(if caret { '^' } else { c });
        written = &written[if caret { 3 } else { c.len_utf8() }..];
        rest = rest.get(c.len_utf8()..).unwrap_or("");
    }
    path
}

/// The address `reference` names when it is read at the page `base` (where a redirect
/// leads), as Node writes it (`new URL(reference, base).href`); None where that is none.
pub(crate) fn joined(base: &str, reference: &str) -> Option<String> {
    let target = joined_url(base, reference)?;
    if !base.contains('^') && !reference.contains('^') {
        return Some(target.into());
    }
    let path = match joined_url(&base.replace('^', "~"), &reference.replace('^', "~")) {
        Some(other) => with_carets(target.path(), other.path()),
        None => target.path().to_owned(),
    };
    Some(format!("{}{}{}", &target[..Position::BeforePath], path, &target[Position::AfterPath..]))
}

fn joined_url(base: &str, reference: &str) -> Option<Url> {
    let base = Url::parse(base).ok()?;
    // A reference that starts with slashes names a host after them, however many they are
    // ("///shop.example/x"); the `url` crate takes the third for the start of an empty host.
    // Read as the standard reads it: without the spaces around it and the tabs and line ends in it
    let slashes = |c: char| c == '/' || c == '\\';
    let mut written = reference.trim_matches(|c: char| c <= ' ').chars().filter(|c| !matches!(c, '\t' | '\n' | '\r'));
    if base.cannot_be_a_base()
        || !matches!(base.scheme(), "https" | "http" | "ws" | "wss" | "ftp")
        || !(written.next().is_some_and(slashes) && written.next().is_some_and(slashes) && written.next().is_some_and(slashes))
    {
        return base.join(reference).ok();
    }
    let host_on: String = reference.trim_matches(|c: char| c <= ' ').chars().filter(|c| !matches!(c, '\t' | '\n' | '\r')).skip_while(|c| slashes(*c)).collect();
    Url::parse(&format!("{}://{host_on}", base.scheme())).ok()
}

fn label(label: &str) -> bool {
    let bytes = label.as_bytes();
    let plain = |c: &u8| c.is_ascii_lowercase() || c.is_ascii_digit();
    bytes.first().is_some_and(plain) && bytes.last().is_some_and(plain) && bytes.iter().all(|c| plain(c) || *c == b'-')
}

/// The address of a page a shop may be read at, as it is written from then on, or None:
/// only https, no user, password or port, a host that is a name with a dot in it, not a
/// marketplace or a price comparison, not the catalog's own sources, not this machine or
/// its network. What follows a `#` is left out.
pub fn address(raw: &str) -> Option<String> {
    let text = js::trim(raw);
    let mut u = Url::parse(text).ok()?;
    let host = u.host_str()?.to_owned();
    if u.scheme() != "https"
        || !u.username().is_empty()
        || u.password().is_some_and(|password| !password.is_empty())
        || u.port().is_some()
        || !host.contains('.')
        || host.len() > 253
    {
        return None;
    }
    let labels: Vec<&str> = host.split('.').collect();
    if !labels.iter().all(|l| label(l)) || labels.last().is_some_and(|last| last.bytes().all(|c| c.is_ascii_digit())) {
        return None;
    }
    if labels.iter().any(|l| NOT_SHOPS.contains(l) || NOT_PAGES.contains(l)) {
        return None;
    }
    let source = hostname(&config::get().scraper_base_url);
    if host == source || host.ends_with(&format!(".{}", source.strip_prefix("www.").unwrap_or(&source))) {
        return None;
    }
    u.set_fragment(None);
    let href = as_node_writes(text, &u);
    (href.len() <= 500).then_some(href)
}

/// What went wrong with a search, as far as the rules here look at it: the kind of error
/// (the name the SDK gave it), its HTTP status and code where it has them, and the errors
/// it carries inside (what caused it).
#[derive(Debug, Clone, PartialEq)]
pub struct Failure {
    pub name: String,
    pub message: String,
    pub status_code: Option<f64>,
    pub code: Option<Box<str>>,
    /// The kind the search tool named, of a failure of the tool ([`Failure::search_failed`]) only
    pub kind: Option<Box<str>>,
    pub inside: Vec<Self>,
}

impl Failure {
    pub fn named(name: &str, message: impl Into<String>) -> Self {
        Self { name: name.to_owned(), message: message.into(), status_code: None, code: None, kind: None, inside: Vec::new() }
    }

    /// The search tool said it failed, or handed back something that is no result (`SearchFailed`).
    pub fn search_failed(kind: &str, status_code: Option<f64>) -> Self {
        let status = status_code.map(|status| format!(", HTTP {}", js::number_to_string(status))).unwrap_or_default();
        Self { status_code, kind: Some(kind.into()), ..Self::named("SearchFailed", format!("the search tool failed ({kind}{status})")) }
    }

    /// An answer from what the model remembers is no search.
    pub fn no_search_made() -> Self {
        Self::named("NoSearchMade", "the model answered without searching")
    }

    #[must_use]
    pub fn status(mut self, status_code: impl Into<f64>) -> Self {
        self.status_code = Some(status_code.into());
        self
    }

    #[must_use]
    pub fn code(mut self, code: &str) -> Self {
        self.code = Some(code.into());
        self
    }

    /// With an error inside: what caused this one.
    #[must_use]
    pub fn holding(mut self, inner: Self) -> Self {
        self.inside.push(inner);
        self
    }
}

/// What the search tool said when it failed, as a failure: its kind and status where it names them
fn failed(said: Option<&Value>) -> Failure {
    let kind = said.and_then(|given| given.get("error")).and_then(Value::as_str).unwrap_or("unreadable");
    Failure::search_failed(kind, said.and_then(|given| given.get("statusCode")).and_then(Value::as_f64))
}

/// Take what one search gave into `pages`: every result with an address a shop may be read at.
pub fn read_result(output: Option<&Value>, pages: &mut IndexMap<String, Vec<SearchEvidence>>) -> Result<(), Failure> {
    let results = match output {
        Some(given) if !given.get("error").is_some_and(Value::is_string) => given.get("results").and_then(Value::as_array),
        _ => None,
    };
    let Some(results) = results else { return Err(failed(output)) };
    for result in results {
        let Some(result) = result.as_object() else { continue };
        let Some(at) = result.get("url").and_then(Value::as_str).and_then(address) else { continue };
        let words = |key: &str| result.get(key).and_then(Value::as_str).unwrap_or("").to_owned();
        pages.entry(at).or_default().push(SearchEvidence { title: words("title"), snippet: words("snippet") });
    }
    Ok(())
}

// ---------- the gateway ----------

/// Where the gateway is asked.
const GATEWAY: &str = "https://ai-gateway.vercel.sh/v4/ai/language-model";
/// What the SDK said of itself, kept as it was recorded (`ai` 7.0.183 with
/// `@ai-sdk/provider-utils` 5.0.85 on Node 22): the gateway may read an answer's form off these.
const SDK_AGENT: &str = "ai/7.0.183";
const SDK_USER_AGENT: &str = "ai/7.0.183 ai-sdk-provider-utils/5.0.85 node.js/22";
const PROTOCOL_VERSION: &str = "0.0.1";
const SPECIFICATION_VERSION: &str = "4";

/// The body of a request: the search tool the gateway runs, the form of the answer, and
/// what was said so far.
fn request_body(prompt: &[Value], country: &str) -> Value {
    json!({
        "tools": [{ "type": "provider", "name": "search", "id": "gateway.perplexity_search", "args": { "maxResults": RESULTS, "country": country, "maxTokensPerPage": TOKENS_PER_PAGE } }],
        "toolChoice": { "type": "auto" },
        "responseFormat": {
            "type": "json",
            "schema": {
                "$schema": "http://json-schema.org/draft-07/schema#",
                "type": "object",
                "properties": { "pages": { "type": "array", "items": { "type": "string", "description": "An exact search-result address of a shop or house product page" } } },
                "required": ["pages"],
                "additionalProperties": false,
            },
        },
        "prompt": prompt,
        "headers": { "user-agent": SDK_AGENT },
    })
}

/// A value as JavaScript writes it into a text (`String(value)`); None is `undefined`.
fn js_string(value: Option<&Value>) -> String {
    match value {
        None => "undefined".to_owned(),
        Some(Value::Null) => "null".to_owned(),
        Some(Value::Bool(b)) => b.to_string(),
        Some(Value::Number(n)) => js::number_to_string(n.as_f64().unwrap_or(f64::NAN)),
        Some(Value::String(s)) => s.clone(),
        Some(Value::Array(items)) => items.iter().map(|item| if item.is_null() { String::new() } else { js_string(Some(item)) }).collect::<Vec<_>>().join(","),
        Some(Value::Object(_)) => "[object Object]".to_owned(),
    }
}

/// Whether JavaScript takes a value for true in a condition; None is `undefined`.
fn truthy(value: Option<&Value>) -> bool {
    match value {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_f64().is_some_and(|n| n != 0.0 && !n.is_nan()),
        Some(Value::String(s)) => !s.is_empty(),
        Some(Value::Array(_) | Value::Object(_)) => true,
    }
}

/// An object's keys in the order JavaScript keeps them: those that are array indices
/// first, by their number, then the others as they came. All the way down.
fn js_order(value: Value) -> Value {
    match value {
        Value::Array(items) => Value::Array(items.into_iter().map(js_order).collect()),
        Value::Object(entries) => {
            let index = |key: &str| {
                (key == "0" || (!key.starts_with('0') && key.len() <= 10 && key.bytes().all(|c| c.is_ascii_digit())))
                    .then(|| key.parse::<u64>().ok())
                    .flatten()
                    .filter(|n| *n < 4_294_967_295)
            };
            let (mut numbered, named): (Vec<_>, Vec<_>) =
                entries.into_iter().map(|(key, value)| (key, js_order(value))).partition(|(key, _)| index(key).is_some());
            numbered.sort_by_key(|(key, _)| index(key));
            Value::Object(numbered.into_iter().chain(named).collect())
        }
        other => other,
    }
}

/// Whether a parsed text holds a key the SDK refuses to read (`__proto__`, or a
/// `constructor` with a `prototype`): its guard against a text that changes what an
/// object is.
fn forbidden_key(value: &Value) -> bool {
    match value {
        Value::Array(items) => items.iter().any(forbidden_key),
        Value::Object(entries) => {
            entries.contains_key("__proto__")
                || entries.get("constructor").and_then(Value::as_object).is_some_and(|made| made.contains_key("prototype"))
                || entries.values().any(forbidden_key)
        }
        _ => false,
    }
}

/// A JSON text with every escape of half a character pair (`\ud83d` alone, which
/// JavaScript reads and Rust's strings cannot hold) written as U+FFFD, which is what such
/// a half becomes wherever JavaScript writes it as UTF-8.
fn without_lone_halves(text: &str) -> std::borrow::Cow<'_, str> {
    if !text.contains("\\u") {
        return text.into();
    }
    let bytes = text.as_bytes();
    let half = |at: usize| -> Option<u32> {
        let digits = bytes.get(at + 2..at + 6)?;
        (bytes.get(at) == Some(&b'\\') && bytes.get(at + 1) == Some(&b'u'))
            .then(|| std::str::from_utf8(digits).ok().and_then(|hex| u32::from_str_radix(hex, 16).ok()))
            .flatten()
    };
    let (mut out, mut copied, mut i) = (String::new(), 0, 0);
    while i < bytes.len() {
        if bytes[i] != b'\\' {
            i += 1;
            continue;
        }
        match half(i) {
            Some(0xD800..=0xDBFF) if matches!(half(i + 6), Some(0xDC00..=0xDFFF)) => i += 12,
            Some(0xD800..=0xDFFF) => {
                out.push_str(&text[copied..i]);
                out.push_str("\\ufffd");
                i += 6;
                copied = i;
            }
            // Any other escape: the character after the backslash belongs to it
            _ => i += 2,
        }
    }
    if copied == 0 {
        return text.into();
    }
    out.push_str(&text[copied..]);
    out.into()
}

/// A JSON text as the SDK reads one (`JSON.parse`, and its guard against forbidden keys).
fn parse_json(text: &str) -> Option<Value> {
    serde_json::from_str::<Value>(&without_lone_halves(text)).ok().filter(|value| !forbidden_key(value))
}

/// Whether what a model gave a call of the search tool is what the tool takes, and that
/// as the SDK hands it on: the fields the tool knows, in the tool's order.
fn search_input(given: &Value) -> Option<Value> {
    let given = given.as_object()?;
    let strings = |value: &Value| value.as_array().is_some_and(|items| items.iter().all(Value::is_string));
    let mut taken = Map::new();
    let query = given.get("query")?;
    if !(query.is_string() || strings(query)) {
        return None;
    }
    taken.insert("query".to_owned(), query.clone());
    for (key, fits) in [
        ("max_results", &Value::is_number as &dyn Fn(&Value) -> bool),
        ("max_tokens_per_page", &Value::is_number),
        ("max_tokens", &Value::is_number),
        ("country", &Value::is_string),
        ("search_domain_filter", &strings),
        ("search_language_filter", &strings),
        ("search_after_date", &Value::is_string),
        ("search_before_date", &Value::is_string),
        ("last_updated_after_filter", &Value::is_string),
        ("last_updated_before_filter", &Value::is_string),
        ("search_recency_filter", &|value: &Value| matches!(value.as_str(), Some("day" | "week" | "month" | "year"))),
    ] {
        if let Some(value) = given.get(key) {
            if !fits(value) {
                return None;
            }
            taken.insert(key.to_owned(), value.clone());
        }
    }
    Some(Value::Object(taken))
}

/// Why a call of a tool is none the SDK can hand on.
#[derive(Debug, Clone, PartialEq)]
enum Invalid {
    /// The tool is not the search: the model is told so, in these words
    NoSuchTool(String),
    /// What the model gave the search tool is not what it takes. The SDK tells the model
    /// in V8's and zod's own words, which are not written here
    Input,
}

/// A call of a tool in an answer, as the SDK reads it.
#[derive(Debug, Clone, PartialEq)]
struct Call {
    id: Option<Value>,
    name: Option<Value>,
    /// What the tool was given: read, where it can be; None is `undefined`
    input: Option<Value>,
    /// As the answer marks a call the gateway made itself; None is `undefined`
    provider_executed: Option<Value>,
    metadata: Option<Value>,
    invalid: Option<Invalid>,
}

impl Call {
    fn read(part: &Map<String, Value>) -> Self {
        let name = part.get("toolName");
        let raw = part.get("input");
        let text = raw.and_then(Value::as_str);
        let by_provider = truthy(part.get("providerExecuted"));
        let mut call = Self {
            id: part.get("toolCallId").cloned(),
            name: name.cloned(),
            input: None,
            provider_executed: part.get("providerExecuted").cloned(),
            metadata: part.get("providerMetadata").cloned(),
            invalid: None,
        };
        // What the tool was given, read without the tool's own rules: what an invalid call keeps
        let read = || match text {
            Some(text) => Some(parse_json(text).unwrap_or_else(|| Value::String(text.to_owned()))),
            None => parse_json(&js_string(raw)).or_else(|| raw.cloned()),
        };
        if js_string(name) != "search" {
            if by_provider && truthy(part.get("dynamic")) {
                // A tool of the gateway's own that is not known here: taken as it is
                match text.map(|text| if js::trim(text).is_empty() { Some(json!({})) } else { parse_json(text) }) {
                    Some(Some(input)) => {
                        call.input = Some(input);
                        call.provider_executed = Some(Value::Bool(true));
                    }
                    _ => (call.input, call.invalid) = (read(), Some(Invalid::Input)),
                }
            } else {
                (call.input, call.invalid) = (
                    read(),
                    Some(Invalid::NoSuchTool(format!(
                        "AI_NoSuchToolError: Model tried to call unavailable tool '{}'. Available tools: search.",
                        js_string(name)
                    ))),
                );
            }
            return call;
        }
        let taken = text.and_then(|text| if js::trim(text).is_empty() { Some(json!({})) } else { parse_json(text) }).as_ref().and_then(search_input);
        match taken {
            Some(input) => call.input = Some(input),
            None => (call.input, call.invalid) = (read(), Some(Invalid::Input)),
        }
        call
    }

    fn by_provider(&self) -> bool {
        truthy(self.provider_executed.as_ref())
    }
}

/// One part of an answer, as the SDK reads it.
#[derive(Debug, Clone, PartialEq)]
enum Part {
    /// The model's words; `text` is None where the part carries none
    Text {
        text: Option<Value>,
        metadata: Option<Value>,
    },
    Reasoning {
        text: Option<Value>,
        metadata: Option<Value>,
    },
    Custom {
        kind: Option<Value>,
        metadata: Option<Value>,
    },
    /// A file the model made: nothing to a search, and not handed back to the model here
    File,
    /// A call of a tool: which of the answer's calls
    Call(usize),
    /// What a tool the gateway ran gave, or (`failed`) said when it failed
    Result {
        id: Option<Value>,
        name: Option<Value>,
        result: Option<Value>,
        failed: bool,
        metadata: Option<Value>,
    },
}

/// One answer of the gateway, read.
#[derive(Debug, Clone, PartialEq)]
struct Step {
    parts: Vec<Part>,
    calls: Vec<Call>,
    finish: Option<String>,
    /// The answer in the form asked for, where the gateway gives it apart from the text
    structured: Option<Value>,
}

/// A failure of the SDK's own code on an answer that is not in the protocol's form: it
/// reads a field of something that has none.
fn type_error() -> Failure {
    Failure::named("TypeError", "the answer is not in the form of the protocol")
}

/// What a search counted so far: its searches and its tokens (None: no answer was read yet).
#[derive(Debug, Clone, Copy, Default)]
struct Counted {
    searches: Option<i64>,
    tokens: Option<f64>,
}

impl Step {
    /// An answer's body, read as the SDK reads it; what it counts goes into `counted`.
    fn read(body: &Value, counted: &Cell<Counted>) -> Result<Self, Failure> {
        // The SDK's gateway part: an answer that is nothing, or whose warnings are no list
        let broken = Failure::named("GatewayResponseError", "Invalid error response format: Gateway request failed").status(500);
        if body.is_null() || body.get("warnings").is_some_and(|warnings| !(warnings.is_null() || warnings.is_array() || warnings.is_string())) {
            return Err(broken);
        }
        let body = body.as_object().ok_or_else(type_error)?;
        // What was used, in tokens
        let usage = body.get("usage").and_then(Value::as_object).ok_or_else(type_error)?;
        let total = |key: &str| match usage.get(key) {
            None | Some(Value::Null) => Err(type_error()),
            Some(tokens) => Ok(tokens.as_object().and_then(|tokens| tokens.get("total")).filter(|total| !total.is_null())),
        };
        let (read, written) = (total("inputTokens")?, total("outputTokens")?);
        let tokens = match (read, written) {
            (None, None) => None,
            (read, written) => read.map_or(Some(0.0), Value::as_f64).zip(written.map_or(Some(0.0), Value::as_f64)).map(|(read, written)| read + written),
        };
        let content = body.get("content").and_then(Value::as_array).ok_or_else(type_error)?;
        if content.iter().any(Value::is_null) {
            return Err(type_error());
        }
        let kind = |part: &Value| part.get("type").and_then(Value::as_str).map(str::to_owned);
        let calls: Vec<Call> = content.iter().filter(|part| kind(part).as_deref() == Some("tool-call")).filter_map(Value::as_object).map(Call::read).collect();
        let call_of = |id: Option<&Value>| calls.iter().position(|call| call.id.as_ref() == id);
        let mut parts = Vec::with_capacity(content.len());
        for part in content {
            let Some(fields) = part.as_object() else { continue };
            let metadata = fields.get("providerMetadata").cloned();
            match kind(part).as_deref() {
                Some("text") => parts.push(Part::Text { text: fields.get("text").cloned(), metadata }),
                Some("reasoning") => parts.push(Part::Reasoning { text: fields.get("text").cloned(), metadata }),
                Some("custom") => parts.push(Part::Custom { kind: fields.get("kind").cloned(), metadata }),
                Some("file" | "reasoning-file") => parts.push(Part::File),
                Some("tool-call") => parts.push(Part::Call(call_of(fields.get("toolCallId")).ok_or_else(type_error)?)),
                Some("tool-result") => {
                    let id = fields.get("toolCallId");
                    if call_of(id).is_none() {
                        return Err(Failure::named("Error", format!("Tool call {} not found.", js_string(id))));
                    }
                    parts.push(Part::Result {
                        id: id.cloned(),
                        name: fields.get("toolName").cloned(),
                        result: fields.get("result").cloned(),
                        failed: truthy(fields.get("isError")),
                        metadata,
                    });
                }
                _ => {}
            }
        }
        let finish = match body.get("finishReason") {
            None | Some(Value::Null) => return Err(type_error()),
            Some(reason) => reason.get("unified").and_then(Value::as_str).map(str::to_owned),
        };
        // The answer is read: its searches and tokens count, whatever follows
        let searches =
            parts.iter().filter(|part| matches!(part, Part::Call(call) if calls[*call].name.as_ref().and_then(Value::as_str) == Some("search"))).count();
        let so_far = counted.get();
        counted.set(Counted {
            searches: Some(so_far.searches.unwrap_or(0) + i64::try_from(searches).unwrap_or(i64::MAX)),
            tokens: tokens.map_or(so_far.tokens, |tokens| Some(so_far.tokens.unwrap_or(0.0) + tokens)),
        });
        // Words that are none
        if parts.iter().any(|part| matches!(part, Part::Text { text: None | Some(Value::Null), .. })) {
            return Err(type_error());
        }
        Ok(Self { parts, calls, finish, structured: body.get("structuredOutputText").filter(|text| !text.is_null()).cloned() })
    }

    /// The model's words, all of the answer's in one.
    fn text(&self) -> String {
        self.parts.iter().filter_map(|part| if let Part::Text { text, .. } = part { Some(js_string(text.as_ref())) } else { None }).collect()
    }

    /// The calls of tools the gateway did not make itself.
    fn own_calls(&self) -> impl Iterator<Item = &Call> {
        self.calls.iter().filter(|call| !call.by_provider())
    }

    /// Whether the model is asked again: when every call that is not the gateway's own
    /// is one that cannot be made, which the model is told.
    fn asks_again(&self) -> bool {
        self.finish.as_deref() != Some("interrupted") && self.own_calls().next().is_some() && self.own_calls().all(|call| call.invalid.is_some())
    }

    /// What is said to the model after this answer, when it is asked again: its own
    /// answer, and for every call that could not be made why not. None where that
    /// cannot be said as the SDK says it.
    fn messages(&self) -> Option<Vec<Value>> {
        let with = |mut part: Map<String, Value>, metadata: &Option<Value>| {
            if let Some(metadata) = metadata {
                part.insert("providerOptions".to_owned(), metadata.clone());
            }
            Value::Object(part)
        };
        let fields = |entries: Vec<(&str, Option<Value>)>| {
            entries.into_iter().filter_map(|(key, value)| value.map(|value| (key.to_owned(), value))).collect::<Map<String, Value>>()
        };
        let mut said = Vec::new();
        for part in &self.parts {
            match part {
                Part::Text { text, metadata } => {
                    if !(text.as_ref().and_then(Value::as_str) == Some("") && metadata.as_ref().is_none_or(Value::is_null)) {
                        said.push(with(fields(vec![("type", Some(json!("text"))), ("text", text.clone())]), metadata));
                    }
                }
                Part::Reasoning { text, metadata } => said.push(with(fields(vec![("type", Some(json!("reasoning"))), ("text", text.clone())]), metadata)),
                Part::Custom { kind, metadata } => said.push(with(fields(vec![("type", Some(json!("custom"))), ("kind", kind.clone())]), metadata)),
                Part::File => return None,
                Part::Call(call) => {
                    let call = &self.calls[*call];
                    let input = match &call.input {
                        Some(input @ (Value::Object(_) | Value::Array(_) | Value::Null)) => input.clone(),
                        Some(_) | None if call.invalid.is_some() => json!({}),
                        other => other.clone()?,
                    };
                    said.push(with(
                        fields(vec![
                            ("type", Some(json!("tool-call"))),
                            ("toolCallId", call.id.clone()),
                            ("toolName", call.name.clone()),
                            ("input", Some(js_order(input))),
                            ("providerExecuted", call.provider_executed.clone()),
                        ]),
                        &call.metadata,
                    ));
                }
                Part::Result { id, name, result, failed, metadata } => {
                    let output = match result {
                        Some(Value::String(words)) if !failed => json!({ "type": "text", "value": words }),
                        result => json!({ "type": if *failed { "error-json" } else { "json" }, "value": js_order(result.clone().unwrap_or(Value::Null)) }),
                    };
                    said.push(with(
                        fields(vec![("type", Some(json!("tool-result"))), ("toolCallId", id.clone()), ("toolName", name.clone()), ("output", Some(output))]),
                        metadata,
                    ));
                }
            }
        }
        let mut refused = Vec::new();
        for call in self.own_calls() {
            let Some(Invalid::NoSuchTool(why)) = &call.invalid else { return None };
            refused.push(Value::Object(fields(vec![
                ("type", Some(json!("tool-result"))),
                ("toolCallId", call.id.clone()),
                ("toolName", call.name.clone()),
                ("output", Some(json!({ "type": "error-text", "value": why }))),
            ])));
        }
        let mut messages = Vec::new();
        if !said.is_empty() {
            messages.push(json!({ "role": "assistant", "content": said }));
        }
        messages.push(json!({ "role": "tool", "content": refused }));
        Some(messages)
    }
}

/// An error answer of the gateway, as the SDK names it by the kind the gateway gives.
fn refusal(status: u16, body: &str) -> Failure {
    let unreadable = || Failure::named("GatewayResponseError", "Invalid error response format: Gateway request failed").status(status);
    let Some(given) = parse_json(body) else { return unreadable() };
    let nullish_text = |value: Option<&Value>| value.is_none_or(|value| value.is_null() || value.is_string());
    let Some(error) = given.as_object().and_then(|given| given.get("error")).and_then(Value::as_object) else { return unreadable() };
    let code_fits = error.get("code").is_none_or(|code| code.is_null() || code.is_string() || code.is_number());
    if !error.get("message").is_some_and(Value::is_string) || !nullish_text(error.get("type")) || !code_fits || !nullish_text(given.get("generationId")) {
        return unreadable();
    }
    let name = match error.get("type").and_then(Value::as_str) {
        // The SDK says this one in its own words, and without the status
        Some("authentication_error") => return not_authenticated(),
        Some("invalid_request_error") => "GatewayInvalidRequestError",
        Some("rate_limit_exceeded") => "GatewayRateLimitError",
        Some("model_not_found") => "GatewayModelNotFoundError",
        Some("not_found") => "GatewayNotFoundError",
        Some("failed_dependency") => "GatewayFailedDependencyError",
        Some("forbidden") => "GatewayForbiddenError",
        Some("access_policy_denied") => "GatewayAccessPolicyDeniedError",
        _ => "GatewayInternalServerError",
    };
    Failure::named(name, "the gateway refused").status(status)
}

/// The gateway does not accept the key. The SDK names this differently in production.
fn not_authenticated() -> Failure {
    let production = config::get().api.environment == Environment::Production;
    Failure::named(if production { "GatewayError" } else { "GatewayAuthenticationError" }, "Unauthenticated request to AI Gateway.")
}

/// One request to the gateway, and its answer's body, read.
async fn post(key: &str, model: &str, body: &Value) -> Result<Value, Failure> {
    let request = net::Request::post(GATEWAY, js::json_bytes(body))
        .header("ai-gateway-auth-method", "api-key")
        .header("ai-gateway-protocol-version", PROTOCOL_VERSION)
        .header("ai-language-model-id", model)
        .header("ai-language-model-specification-version", SPECIFICATION_VERSION)
        .header("ai-language-model-streaming", "false")
        .header("authorization", format!("Bearer {key}"))
        .header("content-type", "application/json")
        .header("user-agent", SDK_USER_AGENT)
        // The search's own time limit ends it before this one does
        .timeout_ms(TIME_LIMIT_MS + 30_000);
    let answer = match net::send(request).await {
        Ok(answer) => answer,
        // No connection in the time the network gives one
        Err(err) if err.message().starts_with("timed out") => return Err(Failure::named("GatewayTimeoutError", "Gateway request timed out").status(408)),
        Err(_) => return Err(Failure::named("GatewayResponseError", "Invalid error response format: Gateway request failed").status(500)),
    };
    let text = answer.text();
    let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
    if !answer.ok() {
        return Err(refusal(answer.status, text));
    }
    parse_json(text).ok_or_else(|| Failure::named("GatewayResponseError", "Invalid error response format: Gateway request failed").status(answer.status))
}

/// The answer in the form asked for: the pages the model nominates.
fn nominated(text: &str) -> Result<Vec<String>, Failure> {
    let unread = || Failure::named("AI_NoObjectGeneratedError", "No object generated: could not parse the response.");
    let given = parse_json(text).ok_or_else(unread)?;
    let pages = given.as_object().and_then(|given| given.get("pages")).and_then(Value::as_array).ok_or_else(unread)?;
    pages.iter().map(|page| page.as_str().map(str::to_owned).ok_or_else(unread)).collect()
}

/// What the answers of one search come to.
fn conclude(steps: &[Step], cut_short: bool, counted: &Cell<Counted>) -> Result<Searched, Failure> {
    let last = steps.last().ok_or_else(type_error)?;
    let text = last.text();
    // The SDK reads the answer's form first, where the model ended with one
    let output = if !cut_short && (last.finish.as_deref() == Some("stop") || (last.finish.as_deref() != Some("tool-calls") && !text.is_empty())) {
        Some(nominated(&match &last.structured {
            Some(Value::String(structured)) => structured.clone(),
            Some(other) => js_string(Some(other)),
            None => text,
        })?)
    } else {
        None
    };
    let mut pages = IndexMap::new();
    for step in steps {
        for part in &step.parts {
            // A search the gateway marks as failed is no result at all: the SDK hands it on as an error of the tool
            match part {
                Part::Result { result, failed: true, .. } => return Err(failed(result.as_ref())),
                Part::Result { result, .. } => read_result(result.as_ref(), &mut pages)?,
                _ => {}
            }
        }
        // A call that cannot be made is an error of the tool as well
        if step.own_calls().any(|call| call.invalid.is_some()) {
            return Err(failed(None));
        }
    }
    let counted = counted.get();
    // An answer from what the model remembers is no search
    let searches = counted.searches.filter(|searches| *searches > 0).ok_or_else(Failure::no_search_made)?;
    let output = output.ok_or_else(|| Failure::named("AI_NoOutputGeneratedError", "No output generated."))?;
    let mut unique: Vec<String> = Vec::new();
    for at in output.iter().filter_map(|page| address(page)).filter(|at| pages.contains_key(at)) {
        if !unique.contains(&at) {
            unique.push(at);
        }
    }
    let chosen = choose_pages(&unique);
    Ok(Searched { addresses: chosen.addresses, truncated: Some(chosen.truncated), pages, searches: Some(searches), tokens: counted.tokens })
}

/// The requests of one search and what their answers come to.
async fn exchange(ask: &WebAsk, key: &str, model: &str, counted: &Cell<Counted>) -> Result<Searched, Failure> {
    let search = market_search(ask.market);
    let mut prompt = vec![json!({ "role": "user", "content": [{ "type": "text", "text": question(&ask.sold, search.shops) }] })];
    let mut steps: Vec<Step> = Vec::new();
    loop {
        let answer = post(key, model, &request_body(&prompt, search.country)).await?;
        let step = Step::read(&answer, counted)?;
        let again = step.asks_again() && steps.len() + 1 < STEPS;
        let next = if again { step.messages() } else { None };
        steps.push(step);
        match next {
            Some(messages) => prompt.extend(messages),
            // Asked again, but not in words that can be written here: the search ends as the tool's failure it is
            None => return conclude(&steps, again, counted),
        }
    }
}

async fn ask_gateway(ask: WebAsk) -> Result<Searched, Failure> {
    let settings = config::get();
    let counted = Cell::new(Counted::default());
    let answer = match &settings.price_search.key {
        Some(key) => rt::timeout(TIME_LIMIT_MS, exchange(&ask, key, &settings.price_search.model, &counted))
            .await
            .unwrap_or_else(|| Err(Failure::named("TimeoutError", "The operation was aborted due to timeout"))),
        None => Err(not_authenticated()),
    };
    let counted = counted.get();
    logger::info(format!(
        "Price search gateway call {}",
        js::json(
            &json!({ "outcome": if answer.is_ok() { "answered" } else { "failed" }, "searches": counted.searches, "tokens": counted.tokens.map(js::num) })
        )
    ));
    answer
}

type Leads = Rc<dyn Fn(WebAsk) -> LocalBoxFuture<'static, Result<Searched, Failure>>>;

thread_local! {
    static LEADS: RefCell<Option<Leads>> = const { RefCell::new(None) };
}

/// From now on, on this thread, `leads` is asked in place of the whole search. For tests.
/// (Only the network under the search is replaced with [`net::stand_in`].)
pub fn leads_stand_in<F, Fut>(leads: F)
where
    F: Fn(WebAsk) -> Fut + 'static,
    Fut: Future<Output = Result<Searched, Failure>> + 'static,
{
    LEADS.set(Some(Rc::new(move |ask| leads(ask).boxed_local())));
}

/// Back to the search through the gateway.
pub fn no_leads_stand_in() {
    LEADS.set(None);
}

/// One search: the pages found for a perfume in a market, or why there are none.
pub fn leads(ask: WebAsk) -> LocalBoxFuture<'static, Result<Searched, Failure>> {
    match LEADS.with_borrow(Clone::clone) {
        Some(leads) => leads(ask),
        None => ask_gateway(ask).boxed_local(),
    }
}

/// The HTTP status an error of the gateway carries, itself or inside
fn status_of(err: &Failure, depth: usize) -> Option<f64> {
    if err.status_code.is_some() || depth >= 4 {
        return err.status_code;
    }
    err.inside.iter().find_map(|inner| status_of(inner, depth + 1))
}

/// Whether an error is the gateway's own word, or says it was never reached: one of the
/// SDK's gateway errors by its name (the one for a key that is not accepted carries no
/// status), a failed connection by its code, itself or inside.
fn of_the_gateway(err: &Failure, depth: usize) -> bool {
    let connection = |code: &str| {
        let rest = code.strip_prefix("UND_ERR_").or_else(|| code.strip_prefix('E'));
        rest.is_some_and(|rest| !rest.is_empty() && rest.bytes().all(|c| c.is_ascii_uppercase() || c == b'_'))
    };
    err.name.starts_with("Gateway")
        || err.code.as_deref().is_some_and(connection)
        || (err.name == "TypeError" && err.message.to_ascii_lowercase().contains("fetch failed"))
        || (depth < 4 && err.inside.iter().any(|inner| of_the_gateway(inner, depth + 1)))
}

/// Whether a search ran out of its time, itself or inside what the SDK made of it
fn timed_out(err: &Failure, depth: usize) -> bool {
    err.name == "TimeoutError" || (depth < 4 && err.inside.iter().any(|inner| timed_out(inner, depth + 1)))
}

/// Whether a failure says that no search can be made just now, whichever perfume is asked for
fn every_search(err: &Failure) -> bool {
    match err.kind.as_deref() {
        // A question the tool would not take is that search's own; whatever else the tool says, also a kind not known here, is its trouble
        Some(kind) => kind != "invalid_input",
        // An answer of the gateway, whichever (no credit, a key not accepted, too many requests,
        // a model it does not know, its own failure), or not reaching it
        None => status_of(err, 0).is_some() || of_the_gateway(err, 0),
    }
}

/// What went wrong, for the log: the kind of error and its status. Of its message only
/// what this module wrote itself: a gateway may repeat what it was sent in what it
/// answers, and the model's words are a page's.
pub fn said(err: &Failure) -> String {
    let status = status_of(err, 0).map(|status| format!(" (HTTP {})", js::number_to_string(status))).unwrap_or_default();
    let ours = err.kind.is_some() || err.name == "NoSearchMade";
    format!("{}{status}{}", err.name, if ours { format!(": {}", err.message) } else { String::new() })
}

/// A search's own failure as the error that is handed on: its message is what [`said`] says of it.
fn own(failure: &Failure) -> Error {
    Error::of(ErrorKind::SearchFailed, said(failure))
}

/// One search for a perfume's prices in a market. Fails as a busy source
/// ([`Error::source_busy`]) when none can be made now: no key, the budget used up, or the
/// gateway or the search tool refusing or out of reach, after which every search rests.
/// Any other failure is this search's own (the model gave no list or never searched) and is
/// handed on as [`ErrorKind::SearchFailed`], saying what [`said`] says of it; so is a search
/// that ran out of time, after which every search rests as well.
pub fn discover(ask: WebAsk) -> LocalBoxFuture<'static, Result<Searched>> {
    let pace = pace();
    let ready = (|| {
        if !open() || !pace.budget_left(Urgency::Background)? {
            return Err(Error::source_busy());
        }
        pace.spend()
    })();
    if let Err(err) = ready {
        return async move { Err(err) }.boxed_local();
    }
    rt::Promise::new(async move {
        match leads(ask).await {
            Ok(answer) => {
                pace.over("failures")?;
                Ok(answer)
            }
            Err(failure) => {
                let slow = timed_out(&failure, 0);
                if !slow && !every_search(&failure) {
                    return Err(own(&failure));
                }
                let rest = pace.rest("failures", REST_MS, REST_MAX_MS)?;
                #[allow(clippy::cast_precision_loss)]
                let minutes = js::round(rest as f64 / 60000.0);
                logger::warn(format!("The price search cannot be asked ({}); none for {} min", said(&failure), js::number_to_string(minutes)));
                // A search that ran out of time may be the gateway's slowness or this question's own:
                // every search rests, and this one is also handed on as failed, so that one perfume
                // whose search never ends cannot be first in line after every rest
                Err(if slow { own(&failure) } else { Error::source_busy() })
            }
        }
    })
    .boxed_local()
}

#[cfg(test)]
#[path = "web_discovery_test.rs"]
mod tests;
