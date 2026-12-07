//! Name search on the second source: which perfumes a text could mean (nameSearch.ts).
//!
//! The first source's search lists the most popular results first and mixes houses with
//! names, so a perfume called "Loren" is buried under 13 pages of Lorenzo Villoresi and
//! Lorenzo Pazzaglia, and it matches whole phrases only, so one misread word ("Al Anbar
//! Loren") finds nothing. The second source's search ranks names first and forgives typos.
//!
//! An answer names each perfume in full: house, name, year, who it is for, and its page
//! on that source. That is enough to put it in the catalog at once, with no request to
//! either site (service.rs); its page at the first source is looked for when it is opened.
//!
//! The search is a hosted index that the source's own pages query from the browser, with
//! a key published on its search page and valid for a few weeks. The key is read from that
//! page when it is missing or about to expire, and kept in the database. Requests are
//! paced like every other request (upstream.rs); answers are stored, so a text is asked once.
//!
//! As in the TypeScript, everything up to the first wait is done when [`search`] or
//! [`ask_index`] is called: what is stored is looked at, the pace is checked, and a search
//! page that must be read takes its place in the second source's line. The module's state
//! (the index's line, the reading of the key, the searches under way) is this thread's.

use std::cell::RefCell;
use std::collections::HashMap;
use std::fmt;
use std::future::Future;
use std::marker::PhantomData;
use std::rc::Rc;
use std::sync::LazyLock;

use futures::FutureExt;
use futures::future::{self, LocalBoxFuture};
use regex::Regex;
use serde::de::{DeserializeSeed, IgnoredAny, MapAccess, SeqAccess, Visitor};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

use crate::catalog::catalog::raw_db;
use crate::catalog::matcher::Candidate;
use crate::catalog::normalize::search_phrase;
use crate::catalog::second;
use crate::catalog::upstream::{Page, PageRequest, Upstream, UpstreamOptions, Urgency};
use crate::errors::{Error, Result};
use crate::types::Gender;
use crate::{clock, config, js, logger, rt};

const SEARCH_PAGE: &str = "https://www.fragrantica.com/search/";
const APP: &str = "FGVI612DFZ";
const ORIGIN: &str = "https://fgvi612dfz-dsn.algolia.net";
/// Where the index takes its questions
const QUERIES: &str = "https://fgvi612dfz-dsn.algolia.net/1/indexes/*/queries";
const INDEX: &str = "fragrantica_perfumes";

const HITS: usize = 8;
const DAY: i64 = 24 * 60 * 60;
const HOUR: i64 = 60 * 60;
/// A key is replaced when it has less than this left
const KEY_MARGIN: i64 = DAY;
/// The search page is read again this long after a read that gave no key
const KEY_RETRY: i64 = HOUR;
/// ...and this long after the source refused the page: each refusal pauses the whole source
const KEY_REFUSED_RETRY: i64 = 12 * HOUR;
/// A key refused within this time of being read is the page's current one: the search has changed
const KEY_FRESH: i64 = HOUR;
/// After a current key is refused, the search is left alone for this long
const OFF: i64 = 6 * HOUR;
/// After the index fails or does not answer in time, so callers stop waiting on it
const FAILURE_PAUSE: i64 = 5 * 60;
const INDEX_TIMEOUT_SECONDS: u64 = 8;
const MAX_QUERY: usize = 200;
const MAX_KEY: usize = 600;

/// A perfume the search answered with.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Hit {
    pub brand: String,
    pub name: String,
    pub year: Option<i64>,
    /// The perfume's number at the source, and the "House/Name" part of its page address
    pub sid: Option<i64>,
    pub slug: Option<String>,
    pub gender: Option<Gender>,
}

/// An answer is scored against the text it was asked for as an entry of the catalog is
/// (`matcher::Scorer`): by its house and its name. It says nothing beside the name, and
/// nothing of how many rated it.
impl Candidate for Hit {
    fn brand(&self) -> &str {
        &self.brand
    }

    fn name(&self) -> &str {
        &self.name
    }
}

/// The perfumes of one answer, best first: the same list for everyone who asked for it.
pub type Hits = Rc<[Hit]>;

// ---------- this thread's state ----------

struct Module {
    /// Light JSON requests, a few per search a person would type. A refused key (403) is this
    /// module's business; only "too many requests" pauses the queue.
    upstream: Upstream,
    /// The search page being read for its key: whoever needs the key joins it
    reading: RefCell<Option<rt::Promise<Result<Option<String>>>>>,
    /// The searches under way, by what the index is asked: the same text asked again joins
    running: RefCell<HashMap<String, rt::Promise<Option<Hits>>>>,
}

thread_local! {
    static MODULE: Module = Module {
        upstream: Upstream::new(
            "search",
            ORIGIN,
            // Someone typing asks a few times per name (answers are stored, so each text is asked once)
            UpstreamOptions::new(vec![(60, 30, 8), (HOUR, 300, 60), (DAY, 1500, 300)], 40, 30 * 60 * 1000, 6 * 60 * 60 * 1000).refused(|res| res.status == 429),
        ),
        reading: RefCell::new(None),
        running: RefCell::new(HashMap::new()),
    };
}

/// The index: its pace, and the line its requests are made in.
fn upstream() -> Upstream {
    MODULE.with(|module| module.upstream.clone())
}

fn now() -> i64 {
    clock::now_seconds()
}

// What is kept of the search between restarts, in `upstream_state`
const KEY: &str = "search:key";
const KEY_UNTIL: &str = "search:key_until";
const KEY_READ_AT: &str = "search:key_read_at";
const KEY_RETRY_AT: &str = "search:key_retry_at";
const OFF_UNTIL: &str = "search:off_until";

fn state(key: &str) -> Result<Option<String>> {
    raw_db().get("SELECT value FROM upstream_state WHERE key = ?", [key], |row| row.get(0))
}

fn set_state(key: &str, value: impl ToString) -> Result<()> {
    raw_db().run("INSERT OR REPLACE INTO upstream_state (key, value) VALUES (?, ?)", (key, value.to_string())).map(drop)
}

fn state_number(key: &str) -> Result<i64> {
    Ok(state(key)?.and_then(|value| js::parse_int(&value)).unwrap_or(0))
}

// ---------- the key ----------

/// The search key on the source's search page, and when it expires (seconds since 1970).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchKey {
    pub key: String,
    pub until: i64,
}

/// The bytes a base64 text stands for, as Node reads one: as far as its first character
/// that is none of the alphabet's (the "=" that fills its end), and of a last group that is
/// short, the bytes it holds in full.
fn base64_bytes(text: &str) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(text.len() / 4 * 3 + 2);
    let (mut bits, mut held) = (0u32, 0u32);
    for c in text.bytes() {
        let six = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => break,
        };
        bits = (bits << 6 | u32::from(six)) & 0x3fff;
        held += 6;
        if held >= 8 {
            held -= 8;
            bytes.push((bits >> held) as u8);
        }
    }
    bytes
}

/// The search key on the source's search page and when it expires. The key is the one
/// long base64 text that carries its own expiry ("validUntil=..."), whatever the page calls it.
pub fn parse_search_page(html: &str) -> Option<SearchKey> {
    static APP_ID: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(&format!(r#""algoliaAppId"[{S}]*:[{S}]*"{APP}""#, S = js::SPACE)).expect("the pattern is valid"));
    static LONG_TEXT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#""([A-Za-z0-9+/]{60,}={0,2})""#).expect("the pattern is valid"));
    static VALID_UNTIL: LazyLock<regex::bytes::Regex> =
        LazyLock::new(|| regex::bytes::Regex::new(r"(?-u)validUntil=([0-9]{9,11})").expect("the pattern is valid"));
    if !APP_ID.is_match(html) {
        return None;
    }
    for found in LONG_TEXT.captures_iter(html) {
        let text = &found[1];
        if text.len() > MAX_KEY {
            continue;
        }
        let said = base64_bytes(text);
        let until = VALID_UNTIL.captures(&said).and_then(|until| std::str::from_utf8(&until[1]).ok()?.parse().ok());
        if let Some(until) = until {
            return Some(SearchKey { key: text.to_owned(), until });
        }
    }
    None
}

/// The key to ask the index with: the one stored, or the one a reading of the search page
/// that is under way will give.
enum Key {
    Known(Option<String>),
    Reading(rt::Promise<Result<Option<String>>>),
}

impl Key {
    async fn get(self) -> Result<Option<String>> {
        match self {
            Self::Known(key) => Ok(key),
            Self::Reading(reading) => reading.await,
        }
    }
}

/// A usable key, read from the search page when needed; none when there is none right now.
/// The page is one request in about three weeks, so it always takes the share kept for
/// waiting requests: background work that has used up its own share must not leave the
/// search without a key.
///
/// What is stored is looked at, and a page that must be read takes its place in the second
/// source's line, when this is called.
fn search_key() -> Result<Key> {
    let key = state(KEY)?.filter(|key| !key.is_empty());
    let until = state_number(KEY_UNTIL)?;
    if key.is_some() && until.saturating_sub(now()) > KEY_MARGIN {
        return Ok(Key::Known(key));
    }
    let usable = key.filter(|_| until > now());
    if now() < state_number(KEY_RETRY_AT)? || !second::upstream().budget_left(Urgency::Waiting)? {
        return Ok(Key::Known(usable));
    }
    if let Some(reading) = MODULE.with(|module| module.reading.borrow().clone()) {
        return Ok(Key::Reading(reading));
    }
    let page = second::upstream().page(SEARCH_PAGE, Urgency::Waiting, |_| true, None);
    let reading = rt::Promise::new(async move {
        let key = read_key(page, usable).await;
        MODULE.with(|module| module.reading.take());
        key
    });
    MODULE.with(|module| module.reading.replace(Some(reading.clone())));
    Ok(Key::Reading(reading))
}

/// The key on the search page that is being fetched, stored; `usable` when the page gives none.
async fn read_key(page: impl Future<Output = Result<Page>>, usable: Option<String>) -> Result<Option<String>> {
    match key_on_page(page).await {
        Ok(Some(key)) => Ok(Some(key)),
        Ok(None) => Ok(usable),
        Err(err) => {
            // Refused (the source is now paused): its other pages may be fine, so do not ask for this
            // one again soon. Not sent at all (the share went to another request meanwhile): no wait
            if !err.is_source_busy() {
                set_state(KEY_RETRY_AT, now() + KEY_RETRY)?;
                logger::warn(format!("Name search: the search page could not be read: {}", err.message()));
            } else if second::upstream().paused()? {
                set_state(KEY_RETRY_AT, now() + KEY_REFUSED_RETRY)?;
                logger::warn("Name search: the search page was refused; next try in 12 h");
            }
            Ok(usable)
        }
    }
}

/// The key on the page, stored with its expiry; `None` when the page has no usable one.
async fn key_on_page(page: impl Future<Output = Result<Page>>) -> Result<Option<String>> {
    let page = page.await?;
    set_state(KEY_RETRY_AT, now() + KEY_RETRY)?;
    let found = if page.status == 200 { parse_search_page(&page.body) } else { None };
    let Some(found) = found.filter(|found| found.until > now()) else {
        logger::warn("Name search: no usable key on the search page");
        return Ok(None);
    };
    set_state(KEY, &found.key)?;
    set_state(KEY_UNTIL, found.until)?;
    set_state(KEY_READ_AT, now())?;
    Ok(Some(found.key))
}

// ---------- answers ----------

/// "House/Name" as the source writes it in a page address
fn is_slug(slug: &str) -> bool {
    let written = |part: &str, longest: usize| {
        (1..=longest).contains(&part.len()) && part.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'%' | b'_' | b'.' | b'~' | b'-'))
    };
    slug.split_once('/').is_some_and(|(house, name)| written(house, 120) && written(name, 160))
}

/// A value of an answer, read for what this module takes of it and nothing more.
///
/// The TypeScript had the whole answer parsed and then asked each value what it was
/// (`typeof`, `Array.isArray`), passing over whatever was something else. Here a value is
/// read as a [`Taken<T>`]: the `T` it gives when it is of `T`'s kind, nothing when it is
/// of another. What is passed over is checked to be JSON, and nothing is built of it.
trait Kind: Sized {
    /// What an object gives; nothing unless this kind is read from objects.
    fn of_object<'de, A: MapAccess<'de>>(mut object: A) -> std::result::Result<Option<Self>, A::Error> {
        while object.next_key::<IgnoredAny>()?.is_some() {
            object.next_value::<IgnoredAny>()?;
        }
        Ok(None)
    }

    /// What a list gives; nothing unless this kind is read from lists.
    fn of_list<'de, A: SeqAccess<'de>>(mut list: A) -> std::result::Result<Option<Self>, A::Error> {
        while list.next_element::<IgnoredAny>()?.is_some() {}
        Ok(None)
    }

    /// What a text gives.
    fn of_text(_text: &str) -> Option<Self> {
        None
    }

    /// What a number gives.
    fn of_number(_number: f64) -> Option<Self> {
        None
    }
}

/// A value read for a `T`: see [`Kind`].
struct Taken<T>(Option<T>);

impl<'de, T: Kind> Deserialize<'de> for Taken<T> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> std::result::Result<Self, D::Error> {
        struct Asked<T>(PhantomData<T>);
        impl<'de, T: Kind> Visitor<'de> for Asked<T> {
            type Value = Taken<T>;

            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("any value")
            }

            fn visit_bool<E>(self, _: bool) -> std::result::Result<Taken<T>, E> {
                Ok(Taken(None))
            }

            fn visit_unit<E>(self) -> std::result::Result<Taken<T>, E> {
                Ok(Taken(None))
            }

            fn visit_i64<E>(self, number: i64) -> std::result::Result<Taken<T>, E> {
                Ok(Taken(T::of_number(number as f64)))
            }

            fn visit_u64<E>(self, number: u64) -> std::result::Result<Taken<T>, E> {
                Ok(Taken(T::of_number(number as f64)))
            }

            fn visit_f64<E>(self, number: f64) -> std::result::Result<Taken<T>, E> {
                Ok(Taken(T::of_number(number)))
            }

            fn visit_str<E>(self, text: &str) -> std::result::Result<Taken<T>, E> {
                Ok(Taken(T::of_text(text)))
            }

            fn visit_seq<A: SeqAccess<'de>>(self, list: A) -> std::result::Result<Taken<T>, A::Error> {
                T::of_list(list).map(Taken)
            }

            fn visit_map<A: MapAccess<'de>>(self, object: A) -> std::result::Result<Taken<T>, A::Error> {
                T::of_object(object).map(Taken)
            }
        }
        deserializer.deserialize_any(Asked(PhantomData))
    }
}

/// `typeof value === 'string'`
impl Kind for String {
    fn of_text(text: &str) -> Option<Self> {
        Some(text.to_owned())
    }
}

/// `typeof value === 'number'`
impl Kind for f64 {
    fn of_number(number: f64) -> Option<Self> {
        Some(number)
    }
}

/// Whether the field an object comes to next has this name.
struct Named(&'static str);

impl<'de> DeserializeSeed<'de> for Named {
    type Value = bool;

    fn deserialize<D: Deserializer<'de>>(self, deserializer: D) -> std::result::Result<bool, D::Error> {
        deserializer.deserialize_identifier(self)
    }
}

impl Visitor<'_> for Named {
    type Value = bool;

    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("a field's name")
    }

    fn visit_str<E>(self, name: &str) -> std::result::Result<bool, E> {
        Ok(name == self.0)
    }
}

/// What an object holds under `name`, when that is of `T`'s kind. A name written twice
/// holds what was written last, as it does once JavaScript has parsed the object.
fn held<'de, T: Kind, A: MapAccess<'de>>(mut object: A, name: &'static str) -> std::result::Result<Option<T>, A::Error> {
    let mut found = None;
    while let Some(named) = object.next_key_seed(Named(name))? {
        if named {
            found = object.next_value::<Taken<T>>()?.0;
        } else {
            object.next_value::<IgnoredAny>()?;
        }
    }
    Ok(found)
}

/// The fields of a perfume in an answer that are read. (The index names them in Serbian.)
#[derive(Deserialize)]
#[serde(field_identifier)]
enum PerfumeField {
    #[serde(rename = "naslov")]
    Name,
    #[serde(rename = "dizajner")]
    Brand,
    #[serde(rename = "godina")]
    Year,
    #[serde(rename = "id")]
    Sid,
    #[serde(rename = "slug")]
    Slug,
    #[serde(rename = "spol")]
    Gender,
    #[serde(other)]
    Other,
}

/// A perfume as an answer gives it: each field when it is of the type expected.
#[derive(Default)]
struct Perfume {
    name: Option<String>,
    brand: Option<String>,
    year: Option<f64>,
    sid: Option<f64>,
    slug: Option<String>,
    gender: Option<String>,
}

impl Kind for Perfume {
    fn of_object<'de, A: MapAccess<'de>>(mut object: A) -> std::result::Result<Option<Self>, A::Error> {
        let mut perfume = Self::default();
        while let Some(field) = object.next_key()? {
            match field {
                PerfumeField::Name => perfume.name = object.next_value::<Taken<_>>()?.0,
                PerfumeField::Brand => perfume.brand = object.next_value::<Taken<_>>()?.0,
                PerfumeField::Year => perfume.year = object.next_value::<Taken<_>>()?.0,
                PerfumeField::Sid => perfume.sid = object.next_value::<Taken<_>>()?.0,
                PerfumeField::Slug => perfume.slug = object.next_value::<Taken<_>>()?.0,
                PerfumeField::Gender => perfume.gender = object.next_value::<Taken<_>>()?.0,
                PerfumeField::Other => drop(object.next_value::<IgnoredAny>()?),
            }
        }
        Ok(Some(perfume))
    }
}

impl Perfume {
    /// The hit this is, when it names a perfume and its house.
    fn hit(self) -> Option<Hit> {
        let raw_name = self.name?;
        let raw_brand = self.brand?;
        let name_trimmed = js::trim(&raw_name);
        let brand_trimmed = js::trim(&raw_brand);
        if name_trimmed.is_empty() || brand_trimmed.is_empty() || js::len(name_trimmed) > 120 || js::len(brand_trimmed) > 80 {
            return None;
        }
        let name = if name_trimmed.len() == raw_name.len() { raw_name } else { name_trimmed.to_owned() };
        let brand = if brand_trimmed.len() == raw_brand.len() { raw_brand } else { brand_trimmed.to_owned() };
        let whole = |number: Option<f64>| number.filter(|number| number.fract() == 0.0);
        Some(Hit {
            brand,
            name,
            year: whole(self.year).filter(|year| *year > 1700.0 && *year < 2100.0).map(|year| year as i64),
            sid: whole(self.sid).filter(|id| *id > 0.0 && *id < 1e9).map(|id| id as i64),
            slug: self.slug.filter(|slug| is_slug(slug)),
            gender: self.gender.as_deref().and_then(Gender::named),
        })
    }
}

/// The perfumes of a list of hits: the first [`HITS`] that name a perfume and its house.
struct Perfumes(Vec<Hit>);

impl Kind for Perfumes {
    fn of_list<'de, A: SeqAccess<'de>>(mut list: A) -> std::result::Result<Option<Self>, A::Error> {
        let mut hits = Vec::with_capacity(HITS);
        while hits.len() < HITS {
            let Some(Taken(perfume)) = list.next_element::<Taken<Perfume>>()? else { break };
            if let Some(hit) = perfume.and_then(Perfume::hit) {
                hits.push(hit);
            }
        }
        while list.next_element::<IgnoredAny>()?.is_some() {}
        Ok(Some(Self(hits)))
    }
}

/// One of the index's answers: its `hits`, when they are a list.
struct Found(Perfumes);

impl Kind for Found {
    fn of_object<'de, A: MapAccess<'de>>(object: A) -> std::result::Result<Option<Self>, A::Error> {
        Ok(held(object, "hits")?.map(Self))
    }
}

/// The first of the index's answers (`results[0]`): a list's first, or what an object holds as "0".
struct First(Found);

impl Kind for First {
    fn of_list<'de, A: SeqAccess<'de>>(mut list: A) -> std::result::Result<Option<Self>, A::Error> {
        let first = list.next_element::<Taken<Found>>()?.and_then(|first| first.0);
        while list.next_element::<IgnoredAny>()?.is_some() {}
        Ok(first.map(Self))
    }

    fn of_object<'de, A: MapAccess<'de>>(object: A) -> std::result::Result<Option<Self>, A::Error> {
        Ok(held(object, "0")?.map(Self))
    }
}

/// What the index sends: its answers to the questions asked, as `results`.
struct Answer(First);

impl Kind for Answer {
    fn of_object<'de, A: MapAccess<'de>>(object: A) -> std::result::Result<Option<Self>, A::Error> {
        Ok(held(object, "results")?.map(Self))
    }
}

/// The perfumes in an answer; `None` when it is not an answer of the expected shape.
pub fn parse_hits(body: &str) -> Option<Vec<Hit>> {
    let Taken(answer) = serde_json::from_str::<Taken<Answer>>(body).ok()?;
    let Answer(First(Found(Perfumes(hits)))) = answer?;
    Some(hits)
}

/// A perfume of a stored answer: a [`Hit`], and whether its number was stored at all.
#[derive(Deserialize)]
struct StoredHit {
    brand: String,
    name: String,
    #[serde(default)]
    year: Option<i64>,
    /// `None`: stored before answers kept the perfume's number and page
    #[serde(default, deserialize_with = "as_stored")]
    sid: Option<Option<i64>>,
    #[serde(default)]
    slug: Option<String>,
    #[serde(default)]
    gender: Option<Gender>,
}

/// A field that is there, whatever it holds (`null` too).
fn as_stored<'de, D: Deserializer<'de>>(deserializer: D) -> std::result::Result<Option<Option<i64>>, D::Error> {
    Option::<i64>::deserialize(deserializer).map(Some)
}

/// The answer stored for a text, while it is fresh: a week, or a day when nothing was found.
fn stored(query: &str) -> Result<Option<Hits>> {
    let found = raw_db().get(
        "SELECT hits FROM name_search WHERE query = ?
         AND fetched_at > datetime('now', CASE WHEN hits = '[]' THEN '-1 day' ELSE '-7 days' END)",
        [query],
        |row| row.get::<_, String>(0),
    )?;
    let Some(found) = found else { return Ok(None) };
    let hits: Vec<StoredHit> = serde_json::from_str(&found)?;
    // Stored before answers kept the perfume's number and page: asked again, once
    Ok(hits
        .into_iter()
        .map(|hit| Some(Hit { brand: hit.brand, name: hit.name, year: hit.year, sid: hit.sid?, slug: hit.slug, gender: hit.gender }))
        .collect::<Option<Hits>>())
}

// ---------- searching ----------

fn switched_off() -> bool {
    let config = config::get();
    !config.second_source || !config.name_search
}

/// What the index is asked for a text. Without sizes and concentration, and without "&" or
/// "and": the index wants every word, and finds "Oud & Roses" for "oud roses" but nothing
/// useful for "oud and roses". At most 200 characters, cut between words.
fn query_of(text: &str) -> String {
    let phrase = if text.contains('&') { search_phrase(&text.replace('&', " ")) } else { search_phrase(text) };
    let mut query = String::with_capacity(phrase.len());
    let mut words = phrase.split(' ').filter(|word| *word != "and");
    if let Some(first) = words.next() {
        query.push_str(first);
        for word in words {
            query.push(' ');
            query.push_str(word);
        }
    }
    if js::len(&query) > MAX_QUERY {
        // The last space within the first 200 characters and the one after them (a space is one of either count)
        let within = js::prefix(&query, MAX_QUERY + 1);
        let cut = within.rfind(' ').filter(|at| *at > 0).unwrap_or_else(|| js::prefix(&query, MAX_QUERY).len());
        query.truncate(cut);
    }
    query
}

/// The headers the index takes a question with.
fn index_request(key: &str, body: String) -> PageRequest {
    PageRequest::new()
        .header("X-Algolia-Application-Id", APP)
        .header("X-Algolia-API-Key", key)
        .header("Content-Type", "application/json")
        .header("Accept", "application/json")
        .header("Origin", "https://www.fragrantica.com")
        .header("Referer", "https://www.fragrantica.com/")
        .body(body)
        .timeout_seconds(INDEX_TIMEOUT_SECONDS)
}

/// The questions of one request to the index.
#[derive(Serialize)]
struct Requests<T> {
    requests: T,
}

/// A name search, as the index is asked it.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct NameQuestion<'a> {
    index_name: &'a str,
    query: &'a str,
    hits_per_page: usize,
    attributes_to_retrieve: [&'a str; 6],
    attributes_to_highlight: [&'a str; 0],
    remove_words_if_no_results: &'a str,
}

/// Perfumes the text could mean, best first. `None` when the search cannot be asked right
/// now (switched off, no key, pace limit reached, or it failed): nothing is stored then.
/// When no perfume has all the words, the ones with most of them are returned, which is
/// what finds a perfume behind a misread house.
///
/// A text that is being asked is not asked twice: whoever comes meanwhile is given the same
/// promise. The search goes on to its end, and its answer is stored, whether or not anyone
/// waits for it.
pub fn search(text: &str, urgency: Urgency) -> rt::Promise<Option<Hits>> {
    let query = query_of(text);
    if js::len(&query) < 3 || switched_off() {
        return rt::Promise::resolved(None);
    }
    match stored(&query) {
        Ok(Some(known)) => return rt::Promise::resolved(Some(known)),
        Ok(None) => {}
        Err(err) => logger::warn(format!("Name search: stored answer unreadable: {}", err.message())),
    }
    if let Some(active) = MODULE.with(|module| module.running.borrow().get(&query).cloned()) {
        return active;
    }
    let asked = ask(&query, urgency);
    let asking = query.clone();
    let task = rt::Promise::new(async move {
        // Whatever goes wrong here, the caller carries on without the search
        let hits = asked.await.unwrap_or_else(|err| {
            logger::warn(format!("Name search failed: {}", err.message()));
            None
        });
        MODULE.with(|module| module.running.borrow_mut().remove(&asking));
        hits
    });
    MODULE.with(|module| module.running.borrow_mut().insert(query, task.clone()));
    task
}

/// No searching for a while: the index failed, and nobody should wait on it again right away.
fn pause(seconds: i64) -> Result<()> {
    set_state(OFF_UNTIL, now() + seconds)
}

/// The key to ask the index with now, for `urgency`; `None` when it is not to be asked: it
/// is resting, or the pace limit is reached.
fn key_to_ask(urgency: Urgency) -> Result<Option<Key>> {
    if now() < state_number(OFF_UNTIL)? || !upstream().budget_left(urgency)? {
        return Ok(None);
    }
    search_key().map(Some)
}

/// Ask the index what `query` could mean, and store its answer. Whether it may be asked at
/// all is looked at when this is called ([`key_to_ask`]).
fn ask(query: &str, urgency: Urgency) -> LocalBoxFuture<'static, Result<Option<Hits>>> {
    let key = match key_to_ask(urgency) {
        Ok(Some(key)) => key,
        Ok(None) => return future::ready(Ok(None)).boxed_local(),
        Err(err) => return future::ready(Err(err)).boxed_local(),
    };
    let query = query.to_owned();
    async move {
        let Some(key) = key.get().await? else { return Ok(None) };
        let question = NameQuestion {
            index_name: INDEX,
            query: &query,
            hits_per_page: HITS,
            attributes_to_retrieve: ["naslov", "dizajner", "godina", "id", "slug", "spol"],
            attributes_to_highlight: [],
            remove_words_if_no_results: "allOptional",
        };
        let request = index_request(&key, js::json(&Requests { requests: [question] })).kept_open();
        let res = match upstream().get(QUERIES, urgency, Some(request)).await {
            Ok(res) => res,
            Err(err) => {
                if !err.is_source_busy() {
                    pause(FAILURE_PAUSE)?;
                    logger::warn(format!("Name search failed: {}", err.message()));
                }
                return Ok(None);
            }
        };
        if res.status == 403 {
            // Another search already replaced this key: its refusal says nothing about the new one
            if state(KEY)?.as_deref() != Some(key.as_str()) {
                return Ok(None);
            }
            // A key older than an hour is replaced at the next search. One refused fresh from the page
            // means the search has changed: leave it alone for a while
            if now() - state_number(KEY_READ_AT)? < KEY_FRESH {
                pause(OFF)?;
                logger::warn("Name search: a fresh key was refused; not searching for 6 h");
            }
            set_state(KEY_UNTIL, 0)?;
            return Ok(None);
        }
        let hits = if res.status == 200 { parse_hits(&res.body) } else { None };
        let Some(hits) = hits else {
            pause(FAILURE_PAUSE)?;
            logger::warn(format!("Name search: unusable answer (status {})", res.status));
            return Ok(None);
        };
        let db = raw_db();
        db.run(
            "INSERT INTO name_search (query, hits, fetched_at) VALUES (?, ?, datetime('now'))
             ON CONFLICT(query) DO UPDATE SET hits = excluded.hits, fetched_at = excluded.fetched_at",
            (&query, js::json(&hits)),
        )?;
        db.run("DELETE FROM name_search WHERE fetched_at < datetime('now', '-30 days')", [])?;
        Ok(Some(hits.into()))
    }
    .boxed_local()
}

/// Questions to the index other than a name search (stats.rs counts the perfumes with it).
/// The answer as text; `None` when the index was not asked (switched off, resting, pace
/// limit reached, or no key). An answer other than "OK" is a failure.
///
/// A question is whatever the index takes as one: its fields come after the index's name
/// and an empty `attributesToHighlight`, and replace them when it names them itself.
///
/// Whether the index may be asked is looked at, and a search page that must be read for
/// the key takes its place in the second source's line, when this is called. The question
/// is asked once the key is there, whether or not anyone waits for the answer.
pub fn ask_index<Q: Serialize>(questions: &[Q], urgency: Urgency) -> rt::Promise<Result<Option<Rc<str>>>> {
    let key = if switched_off() { Ok(None) } else { key_to_ask(urgency) };
    let key = match key {
        Ok(Some(key)) => key,
        Ok(None) => return rt::Promise::resolved(Ok(None)),
        Err(err) => return rt::Promise::resolved(Err(err)),
    };
    let requests: Vec<Value> = questions
        .iter()
        .map(|question| {
            let mut asked = serde_json::Map::new();
            asked.insert("indexName".to_owned(), INDEX.into());
            asked.insert("attributesToHighlight".to_owned(), Value::Array(Vec::new()));
            // (`{ indexName, attributesToHighlight, ...question }`: a field named again keeps its place)
            if let Ok(Value::Object(question)) = serde_json::to_value(question) {
                asked.extend(question);
            }
            Value::Object(asked)
        })
        .collect();
    let body = js::json(&Requests { requests });
    rt::Promise::new(async move {
        let Some(key) = key.get().await? else { return Ok(None) };
        let res = upstream().get(QUERIES, urgency, Some(index_request(&key, body))).await?;
        if res.status != 200 {
            return Err(Error::new(format!("the index answered {}", res.status)));
        }
        Ok(Some(res.body.into()))
    })
}

#[cfg(test)]
#[path = "name_search_test.rs"]
mod tests;
