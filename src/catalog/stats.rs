//! How many perfumes there are (stats.ts).
//!
//! The catalog holds the perfumes someone has looked for, a few thousand, so it cannot say
//! how many exist. Both sources count their own listings in public:
//! - the first source's front page gives its perfumes and houses, and its page of release
//!   years gives the perfumes of every year: two page requests;
//! - the second source's search index (name_search.rs) counts its perfumes per year, wearer,
//!   note, perfumer and country of the house in one answer.
//!
//! So the whole picture costs three requests, made once a day as background work. Each
//! source's counts are stored on their own: when one cannot be read, its last counts stay.
//!
//! The two listings overlap and neither is complete, so a figure both give is the larger of
//! the two: at least that many perfumes are listed. Shares (of a note, a wearer, a country)
//! are within the one listing that gives them.

use std::collections::BTreeMap;
use std::fmt;
use std::future::Future;
use std::sync::LazyLock;

use futures::FutureExt;
use futures::future::{self, LocalBoxFuture};
use indexmap::IndexMap;
use regex::Regex;
use serde::de::{self, DeserializeOwned, Unexpected, Visitor};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

use crate::catalog::catalog::raw_db;
use crate::catalog::name_search::ask_index;
use crate::catalog::source::fetch_html;
use crate::catalog::upstream::Urgency;
use crate::errors::{Error, Result};
use crate::html::{Document, selector};
use crate::{clock, config, js, logger, rt};

const HOUR: i64 = 60 * 60;
/// Counts are read again when they are this old
const FRESH: i64 = 24 * HOUR;
/// A reading that failed (a page that changed, an error) is tried again after this long
const RETRY: i64 = 6 * HOUR;
/// How many notes and perfumers are kept, most frequent first
const TOP: usize = 100;
const MAX_NAME: usize = 80;
/// A whole listing has more perfumes than this; fewer means the answer is something else
const MIN_PERFUMES: i64 = 50_000;
const MIN_YEARS: usize = 50;
const FIRST_YEAR: i64 = 1500;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Source {
    First,
    Second,
}

impl Source {
    const fn as_str(self) -> &'static str {
        match self {
            Self::First => "first",
            Self::Second => "second",
        }
    }
}

/// A count as it is read from what is stored: a whole number, however large JSON writes
/// it. JavaScript stored a count beyond 2^63 as it held it ("1e+21", or 20 digits); here it
/// is the largest count there is, as it is when it is read from a page.
#[derive(Debug, Clone, Copy, Default)]
struct Count(i64);

impl<'de> Deserialize<'de> for Count {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> std::result::Result<Self, D::Error> {
        struct Whole;
        impl Visitor<'_> for Whole {
            type Value = Count;

            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("a whole number")
            }

            fn visit_i64<E>(self, number: i64) -> std::result::Result<Count, E> {
                Ok(Count(number))
            }

            fn visit_u64<E>(self, number: u64) -> std::result::Result<Count, E> {
                Ok(Count(i64::try_from(number).unwrap_or(i64::MAX)))
            }

            fn visit_f64<E: de::Error>(self, number: f64) -> std::result::Result<Count, E> {
                if number.fract() == 0.0 { Ok(Count(number as i64)) } else { Err(E::invalid_value(Unexpected::Float(number), &self)) }
            }
        }
        deserializer.deserialize_any(Whole)
    }
}

fn count<'de, D: Deserializer<'de>>(deserializer: D) -> std::result::Result<i64, D::Error> {
    Count::deserialize(deserializer).map(|count| count.0)
}

fn count_if_any<'de, D: Deserializer<'de>>(deserializer: D) -> std::result::Result<Option<i64>, D::Error> {
    Option::<Count>::deserialize(deserializer).map(|count| count.map(|count| count.0))
}

fn counts_of_wearers<'de, D: Deserializer<'de>>(deserializer: D) -> std::result::Result<Wearers<i64>, D::Error> {
    Wearers::<Count>::deserialize(deserializer).map(|counts| Wearers { female: counts.female.0, male: counts.male.0, unisex: counts.unisex.0 })
}

fn ranked<'de, D: Deserializer<'de>>(deserializer: D) -> std::result::Result<Ranked, D::Error> {
    Vec::<(String, Count)>::deserialize(deserializer).map(|ranked| ranked.into_iter().map(|(name, count)| (name, count.0)).collect())
}

/// A number for each wearer: of perfumes as a source counts them, or their shares.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Wearers<T> {
    #[serde(default)]
    pub female: T,
    #[serde(default)]
    pub male: T,
    #[serde(default)]
    pub unisex: T,
}

/// Name and number of perfumes, most first
pub type Ranked = Vec<(String, i64)>;

/// Perfumes per release year, by the year as it is written ("2025").
///
/// It is stored as an object of the TypeScript's, and written as JavaScript writes one:
/// the years that are whole numbers first, in ascending order ([`js::property_order`]).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(transparent)]
pub struct Years(IndexMap<String, i64>);

impl Years {
    /// The years in an object's order, whatever order they were found in.
    fn ordered(mut years: IndexMap<String, i64>) -> Self {
        let mut sorted = true;
        let mut prev: Option<&str> = None;
        for key in years.keys() {
            if let Some(p) = prev
                && js::property_order(p, key) == std::cmp::Ordering::Greater
            {
                sorted = false;
                break;
            }
            prev = Some(key.as_str());
        }
        if !sorted {
            years.sort_by(|a, _, b, _| js::property_order(a, b));
        }
        Self(years)
    }

    /// How many perfumes the year has, if it is listed.
    pub fn get(&self, year: &str) -> Option<i64> {
        self.0.get(year).copied()
    }

    /// How many years are listed.
    pub fn len(&self) -> usize {
        self.0.len()
    }

    /// Whether no year is listed.
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Each year and its perfumes, in the order they are stored in.
    pub fn iter(&self) -> impl Iterator<Item = (&str, i64)> {
        self.0.iter().map(|(year, perfumes)| (year.as_str(), *perfumes))
    }
}

impl<'de> Deserialize<'de> for Years {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> std::result::Result<Self, D::Error> {
        IndexMap::<String, Count>::deserialize(deserializer).map(|years| Self::ordered(years.into_iter().map(|(year, count)| (year, count.0)).collect()))
    }
}

/// What the first source's front page counts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Totals {
    pub perfumes: i64,
    pub brands: i64,
}

/// The first source's counts, as they are stored.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
struct FirstCounts {
    #[serde(default, deserialize_with = "count")]
    perfumes: i64,
    #[serde(default, deserialize_with = "count_if_any")]
    brands: Option<i64>,
    #[serde(default)]
    years: Years,
}

/// The second source's counts, as they are stored.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SecondCounts {
    #[serde(default, deserialize_with = "count")]
    pub perfumes: i64,
    #[serde(default)]
    pub years: Years,
    #[serde(default, deserialize_with = "counts_of_wearers")]
    pub gender: Wearers<i64>,
    #[serde(default, deserialize_with = "ranked")]
    pub notes: Ranked,
    #[serde(default, deserialize_with = "ranked")]
    pub perfumers: Ranked,
    #[serde(default, deserialize_with = "ranked")]
    pub countries: Ranked,
}

// ---------- reading the sources ----------

/// The number a text's digits make, whatever stands between them ("240,056").
fn digits(text: &str) -> i64 {
    text.bytes().filter(u8::is_ascii_digit).fold(0i64, |number, digit| number.saturating_mul(10).saturating_add(i64::from(digit - b'0')))
}

const fn whole_listing(perfumes: i64) -> bool {
    perfumes >= MIN_PERFUMES && perfumes < 5_000_000
}

fn pattern(source: &str) -> Regex {
    Regex::new(&source.replace("{S}", js::SPACE)).expect("the pattern is valid")
}

/// "240,056 Perfumes by 15,071 Brands" on the first source's front page.
pub fn parse_totals(html: &str) -> Option<Totals> {
    static TOTALS: LazyLock<Regex> = LazyLock::new(|| pattern(r"([0-9][0-9.,]*)[{S}]*Perfumes[{S}]*by[{S}]*([0-9][0-9.,]*)[{S}]*Brands"));
    let doc = Document::parse(html);
    for link in doc.select(selector!("a[href$=\"/Brands\"]")).iter() {
        let Some(found) = link.parent().and_then(|around| TOTALS.captures(around.text())) else { continue };
        let (perfumes, brands) = (digits(&found[1]), digits(&found[2]));
        if whole_listing(perfumes) && brands >= 1000 && brands < perfumes {
            return Some(Totals { perfumes, brands });
        }
    }
    None
}

/// Perfumes per release year on the first source's page of years: a box per year, "2025" over "13239 Perfumes".
pub fn parse_years(html: &str) -> Option<Years> {
    static PERFUMES: LazyLock<Regex> = LazyLock::new(|| pattern(r"([0-9][0-9.,]*)[{S}]*Perfumes?(?-u:\b)"));
    let doc = Document::parse(html);
    let mut years = IndexMap::new();
    for link in doc.select(selector!("a[href*=\"/Release_Years/\"]")).iter() {
        // The address ends in the year, ".../Release_Years/2025"
        let year = link.attr("href").and_then(|href| {
            let (before, year) = href.split_at_checked(href.len().checked_sub(4)?)?;
            (before.ends_with("/Release_Years/") && year.bytes().all(|b| b.is_ascii_digit())).then_some(year)
        });
        if let Some(year) = year
            && let Some(count) = PERFUMES.captures(link.text())
        {
            years.insert(year.to_owned(), digits(&count[1]));
        }
    }
    (years.len() >= MIN_YEARS).then(|| Years::ordered(years))
}

/// What the index is asked for its counts.
#[derive(Debug, Clone, Copy, Serialize)]
#[serde(rename_all = "camelCase")]
struct Question {
    query: &'static str,
    hits_per_page: usize,
    facets: &'static [&'static str],
    max_values_per_facet: usize,
}

/// What the index is asked: every perfume, none of them returned, counted per release year,
/// wearer and country of the house; and the most frequent notes and perfumers. (The index
/// names its fields in Serbian.)
const QUESTIONS: [Question; 2] = [
    Question { query: "", hits_per_page: 0, facets: &["godina", "spol", "designer_meta.country"], max_values_per_facet: 1000 },
    Question { query: "", hits_per_page: 0, facets: &["ingredients.EN", "nosevi"], max_values_per_facet: TOP },
];

/// A count of an answer: a whole number, as far as one is held.
fn whole(value: &Value) -> Option<i64> {
    value.as_i64().or_else(|| value.as_f64().filter(|number| number.fract() == 0.0).map(|number| number as i64))
}

/// What one of the index's answers counts under `name`: each value's name and its number
/// of perfumes, most first, the same number by name.
fn counted(result: &Value, name: &str) -> Ranked {
    let mut ranked = Ranked::new();
    let keep = |ranked: &mut Ranked, key: &str, count: &Value| {
        let name = js::trim(key);
        if name.is_empty() || js::len(name) > MAX_NAME {
            return;
        }
        if let Some(count) = whole(count).filter(|count| *count > 0) {
            ranked.push((name.to_owned(), count));
        }
    };
    match result.get("facets").and_then(|facets| facets.get(name)) {
        Some(Value::Object(values)) => {
            ranked.reserve(values.len());
            // In the order JavaScript goes through an object: values equal in number and name keep it
            if values.keys().any(|k| js::array_index(k).is_some()) {
                let mut values: Vec<(&String, &Value)> = values.iter().collect();
                values.sort_by(|a, b| js::property_order(a.0, b.0));
                for (key, count) in values {
                    keep(&mut ranked, key, count);
                }
            } else {
                for (key, count) in values {
                    keep(&mut ranked, key, count);
                }
            }
        }
        // (A list is an object to JavaScript, its values named by their places)
        Some(Value::Array(values)) => {
            for (at, count) in values.iter().enumerate() {
                keep(&mut ranked, &at.to_string(), count);
            }
        }
        _ => {}
    }
    ranked.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| js::locale_compare(&a.0, &b.0)));
    ranked
}

/// The counts in the index's answer to [`QUESTIONS`]; `None` when it is not such an answer.
pub fn parse_index_counts(body: &str) -> Option<SecondCounts> {
    let answer: Value = serde_json::from_str(body).ok()?;
    let Value::Array(results) = answer.get("results")? else { return None };
    let [all, top, ..] = results.as_slice() else { return None };
    let perfumes = all.get("nbHits").and_then(whole).filter(|perfumes| whole_listing(*perfumes))?;
    let mut years = IndexMap::new();
    for (year, count) in counted(all, "godina") {
        if year.len() == 4 && year.bytes().all(|b| b.is_ascii_digit()) {
            years.insert(year, count);
        }
    }
    if years.len() < MIN_YEARS {
        return None;
    }
    let mut gender = Wearers::default();
    for (wearer, count) in counted(all, "spol") {
        match wearer.as_str() {
            "female" => gender.female = count,
            "male" => gender.male = count,
            "unisex" => gender.unisex = count,
            _ => {}
        }
    }
    let top_of = |name: &str| {
        let mut ranked = counted(top, name);
        ranked.truncate(TOP);
        ranked
    };
    Some(SecondCounts {
        perfumes,
        years: Years::ordered(years),
        gender,
        notes: top_of("ingredients.EN"),
        perfumers: top_of("nosevi"),
        countries: counted(all, "designer_meta.country"),
    })
}

/// Read the first source's counts. The front page takes its place in the source's line when
/// this is called.
fn read_first() -> LocalBoxFuture<'static, Result<FirstCounts>> {
    let base = config::get().scraper_base_url.clone();
    let front = fetch_html(&format!("{base}/"), None, Urgency::Background, None);
    async move {
        let totals = parse_totals(&front.await?).ok_or_else(|| Error::new("no totals on the front page"))?;
        let years = match parse_years(&fetch_html(&format!("{base}/Release_Years"), None, Urgency::Background, None).await?) {
            Some(years) => years,
            None => {
                logger::warn("World counts: the page of release years could not be read; keeping the last ones");
                stored::<FirstCounts>(Source::First)?.map(|last| last.counts.years).unwrap_or_default()
            }
        };
        Ok(FirstCounts { perfumes: totals.perfumes, brands: Some(totals.brands), years })
    }
    .boxed_local()
}

/// Read the second source's counts. Whether its index can be asked is looked at when this
/// is called ([`ask_index`]).
fn read_second() -> LocalBoxFuture<'static, Result<SecondCounts>> {
    let answer = ask_index(&QUESTIONS, Urgency::Background);
    async move {
        let Some(body) = answer.await? else { return Err(Error::source_busy()) };
        parse_index_counts(&body).ok_or_else(|| Error::new("the index did not answer with counts"))
    }
    .boxed_local()
}

// ---------- storage ----------

fn now() -> i64 {
    clock::now_seconds()
}

/// A source's counts as they were last read, and when (seconds since 1970).
struct Stored<T> {
    counts: T,
    at: i64,
}

fn stored<T: DeserializeOwned>(source: Source) -> Result<Option<Stored<T>>> {
    let row = raw_db().get("SELECT data, fetched_at FROM source_counts WHERE source = ? AND data IS NOT NULL", [source.as_str()], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, Option<i64>>(1)?))
    })?;
    let Some((data, at)) = row else { return Ok(None) };
    Ok(Some(Stored { counts: serde_json::from_str(&data)?, at: at.unwrap_or(0) }))
}

fn due(source: Source) -> Result<bool> {
    let row = raw_db().get("SELECT fetched_at, tried_at FROM source_counts WHERE source = ?", [source.as_str()], |row| {
        Ok((row.get::<_, Option<i64>>(0)?, row.get::<_, i64>(1)?))
    })?;
    Ok(row.is_none_or(|(fetched_at, tried_at)| now() - fetched_at.unwrap_or(0) >= FRESH && now() - tried_at >= RETRY))
}

/// Counts that say how many perfumes they are of.
trait Counts: Serialize {
    fn perfumes(&self) -> i64;
}

impl Counts for FirstCounts {
    fn perfumes(&self) -> i64 {
        self.perfumes
    }
}

impl Counts for SecondCounts {
    fn perfumes(&self) -> i64 {
        self.perfumes
    }
}

/// Read one source's counts again when they are due, and store them. Whether they are due
/// is looked at, and the reading begun, when this is called; it goes on to its end whether
/// or not anyone waits for it.
fn refresh_one<C: Counts, R>(source: Source, read: impl FnOnce() -> R) -> rt::Promise<Result<()>>
where
    R: Future<Output = Result<C>> + 'static,
{
    match due(source) {
        Ok(true) => {}
        Ok(false) => return rt::Promise::resolved(Ok(())),
        Err(err) => return rt::Promise::resolved(Err(err)),
    }
    let reading = read();
    rt::Promise::new(async move {
        let read = async {
            let counts = reading.await?;
            raw_db().run(
                "INSERT INTO source_counts (source, data, fetched_at) VALUES (?, ?, ?)
                 ON CONFLICT(source) DO UPDATE SET data = excluded.data, fetched_at = excluded.fetched_at",
                (source.as_str(), js::json(&counts), now()),
            )?;
            logger::info(format!("World counts: the {} source lists {} perfumes", source.as_str(), counts.perfumes()));
            Ok::<(), Error>(())
        };
        match read.await {
            // Not asked at all (pace limit reached, or the source is resting): looking again costs nothing
            Err(err) if err.is_source_busy() => Ok(()),
            Err(err) => {
                raw_db().run(
                    "INSERT INTO source_counts (source, tried_at) VALUES (?, ?)
                     ON CONFLICT(source) DO UPDATE SET tried_at = excluded.tried_at",
                    (source.as_str(), now()),
                )?;
                logger::warn(format!("World counts: the {} source could not be read: {}", source.as_str(), err.message()));
                Ok(())
            }
            Ok(()) => Ok(()),
        }
    })
}

/// Read each source's counts again when they are a day old. A source that cannot be read is
/// no failure; only the database's own failures are, and the first of them is the answer
/// (`Promise.all`).
///
/// Which counts are due is looked at, and their readings begun (the requests take their
/// places in the sources' lines), when this is called; each source's reading is work of its
/// own and goes on to its end whether or not anyone waits for it, and whatever becomes of
/// the other's.
pub fn refresh() -> rt::Promise<Result<()>> {
    let first = refresh_one(Source::First, read_first);
    let second = refresh_one(Source::Second, read_second);
    rt::Promise::new(async move { future::try_join(first, second).await.map(|_| ()) })
}

/// One look at the counts, not waited for.
fn look() {
    let looked = refresh();
    rt::spawn(async move {
        if let Err(err) = looked.await {
            logger::warn(format!("World counts failed: {}", err.message()));
        }
    });
}

/// Keep the counts fresh: a look shortly after the start, then every hour.
pub fn start() {
    rt::set_timeout(60 * 1000, look);
    rt::set_interval(HOUR.unsigned_abs() * 1000, look);
}

// ---------- the answer ----------

/// The last complete year: how many perfumes came out, and the same per day.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Growth {
    pub year: i64,
    pub perfumes: i64,
    pub per_day: f64,
}

/// The perfumes of one release year.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct YearCount {
    pub year: i64,
    pub perfumes: i64,
}

/// The share of a note or a country, between 0 and 1.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Share {
    pub name: String,
    pub share: f64,
}

/// A perfumer and the number of their perfumes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Perfumer {
    pub name: String,
    pub perfumes: i64,
}

/// Both sources' counts as one picture.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct World {
    /// The day the number of perfumes was read
    pub as_of: String,
    pub perfumes: i64,
    pub brands: Option<i64>,
    /// The last complete year: how many perfumes came out, and the same per day
    pub growth: Option<Growth>,
    /// Newest first
    pub years: Vec<YearCount>,
    pub gender: Option<Wearers<f64>>,
    pub notes: Vec<Share>,
    pub perfumers: Vec<Perfumer>,
    pub countries: Vec<Share>,
}

fn share(part: i64, whole: i64) -> f64 {
    js::round(part as f64 / whole as f64 * 10000.0) / 10000.0
}

const fn days_in(year: i64) -> i64 {
    if (year % 4 == 0 && year % 100 != 0) || year % 400 == 0 { 366 } else { 365 }
}

/// Both sources' counts as one picture; `None` until one of them has been read. Fails when
/// what is stored cannot be read.
pub fn world() -> Result<Option<World>> {
    let first = stored::<FirstCounts>(Source::First)?;
    let second = stored::<SecondCounts>(Source::Second)?;
    let (perfumes, at) = match (&first, &second) {
        (None, None) => return Ok(None),
        (Some(first), Some(second)) if first.counts.perfumes < second.counts.perfumes => (second.counts.perfumes, second.at),
        (Some(first), _) => (first.counts.perfumes, first.at),
        (None, Some(second)) => (second.counts.perfumes, second.at),
    };

    // Later years hold announcements, and the few before 1500 are typing mistakes (20, 1070)
    let this_year = clock::parts(clock::now_ms()).year;
    let mut per_year: BTreeMap<i64, i64> = BTreeMap::new();
    for years in [first.as_ref().map(|first| &first.counts.years), second.as_ref().map(|second| &second.counts.years)].into_iter().flatten() {
        for (text, perfumes) in years.iter() {
            let year = js::to_number(text);
            if year >= FIRST_YEAR as f64 && year <= this_year as f64 && year.fract() == 0.0 {
                let most = per_year.entry(year as i64).or_insert(0);
                *most = (*most).max(perfumes);
            }
        }
    }
    let last_year = per_year.get(&(this_year - 1)).copied().filter(|perfumes| *perfumes != 0);

    let (gender, notes, perfumers, countries) = match second.map(|second| second.counts) {
        Some(s) => {
            // (Sums of counts stay counts, however large the counts are)
            let wearers = s.gender.female.saturating_add(s.gender.male).saturating_add(s.gender.unisex);
            let with_country = s.countries.iter().fold(0i64, |sum, (_, perfumes)| sum.saturating_add(*perfumes));
            let total_perfumes = s.perfumes;
            let gender = (wearers > 0).then(|| Wearers {
                female: share(s.gender.female, wearers),
                male: share(s.gender.male, wearers),
                unisex: share(s.gender.unisex, wearers),
            });
            let notes = s.notes.into_iter().map(|(name, perfumes)| Share { name, share: share(perfumes, total_perfumes) }).collect();
            let perfumers = s.perfumers.into_iter().map(|(name, perfumes)| Perfumer { name, perfumes }).collect();
            let countries = s.countries.into_iter().map(|(name, perfumes)| Share { name, share: share(perfumes, with_country) }).collect();
            (gender, notes, perfumers, countries)
        }
        None => (None, Vec::new(), Vec::new(), Vec::new()),
    };
    Ok(Some(World {
        as_of: clock::day(at.saturating_mul(1000)),
        perfumes,
        brands: first.as_ref().and_then(|first| first.counts.brands),
        growth: last_year.map(|perfumes| Growth {
            year: this_year - 1,
            perfumes,
            per_day: js::round(perfumes as f64 / days_in(this_year - 1) as f64 * 10.0) / 10.0,
        }),
        years: per_year.iter().rev().map(|(year, perfumes)| YearCount { year: *year, perfumes: *perfumes }).collect(),
        gender,
        notes,
        perfumers,
        countries,
    }))
}

/// What this service holds itself and answers at once.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Held {
    pub perfumes: i64,
    pub brands: i64,
    pub images: i64,
}

/// What `/api/stats` answers.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Summary {
    pub world: Option<World>,
    /// What this service holds itself and answers at once
    pub catalog: Held,
}

/// The picture of both sources, and what the catalog itself holds. No request is made.
pub fn summary() -> Result<Summary> {
    let catalog = raw_db()
        .get("SELECT (SELECT COUNT(*) FROM catalog), (SELECT COUNT(DISTINCT brand) FROM catalog), (SELECT COUNT(*) FROM image_meta)", [], |row| {
            Ok(Held { perfumes: row.get(0)?, brands: row.get(1)?, images: row.get(2)? })
        })?
        .unwrap_or(Held { perfumes: 0, brands: 0, images: 0 });
    Ok(Summary { world: world()?, catalog })
}

#[cfg(test)]
#[path = "stats_test.rs"]
mod tests;
