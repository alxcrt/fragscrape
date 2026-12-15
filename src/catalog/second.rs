//! The second data source: a cross-check and a second photo for each perfume (second.ts).
//!
//! A catalog perfume is linked to its page on the second source through that source's
//! brand listing (one request per brand, stored). Linking is strict: the names must be
//! equal once concentration and punctuation are set aside, so a wrong link is unlikely;
//! perfumes without an exact counterpart simply stay single-source.
//!
//! Every page request goes through a paced, budgeted queue (upstream.rs), with a share of
//! the budget kept for requests someone is waiting on. Everything fetched is stored: the
//! API never depends on this source being reachable.
//!
//! As in the TypeScript, whatever asks the source takes its place in the source's line at
//! the moment the function is called, and what was begun is finished whether or not anyone
//! waits for the answer: [`link`], [`fetch_detail`] and [`enrich_step`] give a
//! [`rt::Promise`]. The module's state (the source, the loads under way) is this thread's.

use std::borrow::Cow;
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::rc::Rc;
use std::sync::LazyLock;
use std::task::Poll;

use futures::FutureExt;
use futures::future::{self, LocalBoxFuture};
use serde::{Deserialize, Serialize};
use url::form_urlencoded;

use crate::catalog::catalog::{self, CatalogRow, raw_db};
use crate::catalog::names::brand_key;
use crate::catalog::names::match_entry_written_otherwise;
pub use crate::catalog::names::{Entry, match_entry, name_key, same_brand};
use crate::catalog::upstream::{PageRequest, Upstream, UpstreamOptions, Urgency};
use crate::errors::{Error, Result};
use crate::html::{self, Document, Selector, selector};
use crate::types::{Gender, NotePyramid};
use crate::{clock, js, logger, rt};

const HOST: &str = "https://www.fragrantica.com";
const PHOTO_HOST: &str = "https://fimgs.net/mdimg/perfume";

const BRAND_FRESH_DAYS: u32 = 14;
const DETAIL_FRESH_DAYS: u32 = 30;
/// A page that could not be read is tried again after this
const EMPTY_DETAIL_DAYS: u32 = 3;
const MAX_BRAND_ENTRIES: usize = 5000;
/// A brand listing is one page with every perfume of the house, 6 to 8 KB each: measured on
/// 5 December 2026, Zara (1,337 perfumes) 10.0 MB and The Dua Brand (3,490, the largest) 21.8 MB.
/// Room for `MAX_BRAND_ENTRIES`.
const LISTING_MAX_BYTES: usize = 48 * 1024 * 1024;
/// Perfumes without a counterpart are looked up again after this
pub(crate) const RECHECK_DAYS: u32 = 14;
/// A listing that could not be fetched is tried again after this
const BRAND_RETRY_DAYS: u32 = 1;
/// After this long a "coming soon" graphic is looked at again: the source may have a photo by then.
pub(crate) const PHOTO_NONE_DAYS: u32 = 7;
const PHOTO_RETRY_DAYS: u32 = 1;

/// One accord of a perfume, and how strong the source says it is (0 to 100).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Accord {
    pub name: String,
    pub strength: f64,
}

/// What the second source's page says of a perfume, as it is stored (`second_detail.data`).
///
/// The fields are in the order the page reader writes them, which is the order of a stored
/// record: `accords` and `perfumers` are always there, the others only when the page had them.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SecondDetail {
    #[serde(default)]
    pub accords: Vec<Accord>,
    #[serde(default)]
    pub perfumers: Vec<String>,
    /// 0 to 5
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rating: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub votes: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes: Option<NotePyramid>,
    /// Notes listed without a pyramid
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flat_notes: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gender: Option<Gender>,
    /// Nothing could be read (page missing or unreadable): looked up again sooner
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub empty: bool,
}

// ---------- this thread's state ----------

/// A brand's perfumes, as everyone who waited for one listing is given them.
type Entries = Rc<Vec<Entry>>;

struct DetailLoad {
    urgency: Urgency,
    /// Which load it is, of all that were started: a later one of the same perfume is another
    serial: u64,
    load: rt::Promise<Result<Option<SecondDetail>>>,
}

struct Module {
    upstream: Upstream,
    /// The brand listings being fetched, by the brand's key: whoever needs one joins it
    brand_loads: RefCell<HashMap<String, rt::Promise<Result<Entries>>>>,
    /// The details being fetched, by the perfume's id: one load per perfume at a time
    detail_loads: RefCell<HashMap<i64, DetailLoad>>,
    /// How many loads of details were started
    details_started: Cell<u64>,
    /// A step of the background enrichment is under way
    enriching: Cell<bool>,
}

thread_local! {
    static MODULE: Module = Module {
        // About 60 pages in ten minutes got a 12-minute block, so stay far below: a few per ten
        // minutes, a few dozen per hour.
        upstream: Upstream::new(
            "second",
            HOST,
            UpstreamOptions::new(vec![(10 * 60, 8, 4), (60 * 60, 40, 28), (24 * 60 * 60, 400, 320)], 3000, 60 * 60 * 1000, 12 * 60 * 60 * 1000),
        ),
        brand_loads: RefCell::new(HashMap::new()),
        detail_loads: RefCell::new(HashMap::new()),
        details_started: Cell::new(0),
        enriching: Cell::new(false),
    };
}

/// The second source (`upstream` in the TypeScript): its pace, and the line its requests
/// are made in. Clones are the same source.
pub fn upstream() -> Upstream {
    MODULE.with(|module| module.upstream.clone())
}

/// One turn of everything else that is ready to run, as an `await` of the TypeScript's gave
/// even when the answer was there: the task goes on behind what was begun before it.
fn turn() -> impl Future<Output = ()> {
    let mut given = false;
    future::poll_fn(move |cx| {
        if given {
            return Poll::Ready(());
        }
        given = true;
        cx.waker().wake_by_ref();
        Poll::Pending
    })
}

// ---------- requests ----------

struct Fetched {
    html: String,
    /// The address of the page read: where a redirect led, if there was one
    url: String,
}

/// Fetch one page; `None` when it does not exist. The source redirects brand names to their
/// current spelling, and unknown names to its front page (which is "not found").
///
/// The request takes its place in the source's line when this is called.
fn fetch_page(url: &str, urgency: Urgency, request: Option<PageRequest>) -> impl Future<Output = Result<Option<Fetched>>> + use<> {
    let asked = upstream().page(url, urgency, |next| next.path() != "/", request);
    async move {
        let res = asked.await?;
        match res.status {
            404 => Ok(None),
            200 => Ok(Some(Fetched { html: res.body, url: res.url })),
            status => Err(Error::new(format!("second source HTTP {status}"))),
        }
    }
}

/// Brand page address: the source redirects close spellings ("Kilian" to "By Kilian") itself.
fn brand_url(brand: &str) -> String {
    let mut url = format!("{HOST}/designers/");
    let start = url.len();
    let mut between = false;
    // Letters without their accents, and digits; whatever stands between two runs of them is one "-"
    for c in js::nfkd(brand).chars().filter(|c| !('\u{300}'..='\u{36f}').contains(c)) {
        if c.is_ascii_alphanumeric() {
            if between && url.len() > start {
                url.push('-');
            }
            url.push(c);
            between = false;
        } else {
            between = true;
        }
    }
    url.push_str(".html");
    url
}

/// How many words of a house's name in a title may add nothing to its key ("&", "-")
const SILENT_WORDS: usize = 8;

/// The house whose perfumes a page's links are, and how its name stands at the front of
/// their titles: found once, it is the same for the next link.
#[derive(Default)]
struct Front {
    /// The house as the links' addresses write it ("Le-Labo")
    house: String,
    /// Its key
    brand: String,
    /// The words at the front of the last title that were the house's name
    words: Vec<String>,
}

impl Front {
    /// Drops the house's name from the front of `before` (the fewest leading words that make
    /// the house's key, leaving at least one for the perfume's) and writes the remaining
    /// space-joined words into `out`. Returns `false` if no such prefix matched.
    fn strip_into(&mut self, house: &str, before: &str, out: &mut String) -> bool {
        if self.house != house {
            house.clone_into(&mut self.house);
            self.brand = brand_key(&house.replace('-', " "));
            self.words.clear();
        }
        let known = self.words.len();
        // (The same words: fewer of them were not the name the last time either)
        if known > 0 {
            let mut iter = js::words(before);
            if self.words.iter().all(|w| iter.next() == Some(w.as_str()))
                && let Some(first_rest) = iter.next()
            {
                out.clear();
                out.push_str(first_rest);
                for w in iter {
                    out.push(' ');
                    out.push_str(w);
                }
                return true;
            }
        }
        let words: Vec<&str> = js::words(before).collect();
        let mut front = String::new();
        // A name's key has a letter or digit of every word that adds to it, so a front of
        // more words than the key has letters is not the name; a few may add nothing ("&").
        // (A title may have any number of words: each front costs its length to try.)
        let most = self.brand.len() + SILENT_WORDS;
        for count in 1..words.len().min(most + 1) {
            if count > 1 {
                front.push(' ');
            }
            front.push_str(words[count - 1]);
            if brand_key(&front) == self.brand {
                self.words = words[..count].iter().map(|word| (*word).to_owned()).collect();
                out.clear();
                for (i, w) in words[count..].iter().enumerate() {
                    if i > 0 {
                        out.push(' ');
                    }
                    out.push_str(w);
                }
                return true;
            }
        }
        false
    }
}

/// The parts of a perfume's address, "/perfume/<house>/<name>-<number>.html".
fn perfume_address(href: &str) -> Option<(&str, &str, i64)> {
    let written = |part: &str| !part.is_empty() && part.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'%' | b'_' | b'.' | b'~' | b'-'));
    let (house, rest) = href.strip_prefix("/perfume/")?.split_once('/')?;
    let (name, number) = rest.strip_suffix(".html")?.rsplit_once('-')?;
    let numbered = (1..=9).contains(&number.len()) && number.bytes().all(|b| b.is_ascii_digit());
    if !written(house) || !written(name) || !numbered {
        return None;
    }
    Some((house, name, number.parse().ok()?))
}

/// The parts of a link's title, "<brand> <name> <unisex|female|male> <year>": what stands
/// before the wearer, the wearer, and the year if there is one. The title is trimmed.
fn title_parts(title: &str) -> Option<(&str, &'static str, Option<i64>)> {
    let (rest, year) = match title.as_bytes() {
        [.., b'1', b'9', tens, ones] | [.., b'2', b'0', tens, ones] if tens.is_ascii_digit() && ones.is_ascii_digit() => {
            let (rest, year) = title.split_at(title.len() - 4);
            (js::trim_end(rest), year.parse().ok())
        }
        _ => (title, None),
    };
    let (before, wearer) = ["unisex", "female", "male"].into_iter().find_map(|wearer| Some((rest.strip_suffix(wearer)?, wearer)))?;
    let told = js::trim_end(before);
    // White space parts the wearer from what is before; that is written on one line
    if told.len() == before.len() || told.contains(['\n', '\r', '\u{2028}', '\u{2029}']) {
        return None;
    }
    Some((told, wearer, year))
}

/// Perfumes on a brand page. With `slug` (the brand's name in the page address), links to
/// other brands' perfumes on the same page (side bars, "popular" strips) are left out.
///
/// The page is read as a stream of tags, never built as a document: the largest houses'
/// pages are over 20 MB (`LISTING_MAX_BYTES`).
pub fn parse_brand_page(html: &str, slug: Option<&str>) -> Vec<Entry> {
    let slug = slug.filter(|slug| !slug.is_empty()).map(str::to_lowercase);
    let mut entries: Vec<Entry> = Vec::new();
    let mut seen: HashSet<i64> = HashSet::new();
    let mut front = Front::default();
    let mut name_buf = String::with_capacity(64);
    html::open_tags_while(html, |tag| {
        if entries.len() == MAX_BRAND_ENTRIES {
            return false;
        }
        if !tag.is("a") {
            return true;
        }
        // Validate href, brand slug, and duplicate sid before decoding the title attribute
        let Some(href) = tag.attr("href").filter(|href| href.starts_with("/perfume/")) else { return true };
        let Some((house, name_in_address, sid)) = perfume_address(&href) else { return true };
        if slug.as_ref().is_some_and(|slug| !house.bytes().map(|b| b.to_ascii_lowercase()).eq(slug.bytes())) || seen.contains(&sid) {
            return true;
        }
        let Some(title) = tag.attr("title") else { return true };
        seen.insert(sid);
        let told = title_parts(js::trim(&title));
        // Drop the brand from the front of the title
        let name = if let Some((before, _, _)) = told
            && front.strip_into(house, before, &mut name_buf)
        {
            js::prefix(&name_buf, 200).to_owned()
        } else {
            let fallback = name_in_address.replace('-', " ");
            js::prefix(&fallback, 200).to_owned()
        };
        entries.push(Entry {
            sid,
            name,
            year: told.and_then(|(_, _, year)| year),
            gender: told.map(|(_, wearer, _)| wearer.to_owned()),
            path: href.into_owned(),
        });
        entries.len() < MAX_BRAND_ENTRIES
    });
    entries
}

/// How many days ago a moment was that SQLite wrote ("2026-12-05 22:28:14"); not a number
/// for what is no such moment.
pub(crate) fn age_days(at: &str) -> f64 {
    let parsed = {
        let bytes = at.as_bytes();
        if bytes.len() <= 63 {
            let mut buf = [0u8; 64];
            buf[..bytes.len()].copy_from_slice(bytes);
            if let Some(pos) = buf[..bytes.len()].iter().position(|&b| b == b' ') {
                buf[pos] = b'T';
            }
            buf[bytes.len()] = b'Z';
            std::str::from_utf8(&buf[..=bytes.len()]).ok().and_then(clock::parse)
        } else {
            clock::parse(&format!("{}Z", at.replacen(' ', "T", 1)))
        }
    };
    match parsed {
        Some(then) => (clock::now_ms() - then) as f64 / 86_400_000.0,
        None => f64::NAN,
    }
}

/// Lightweight status of a stored brand listing without reading `entries` when `failed == 0`.
struct BrandStanding {
    entries: Option<String>,
    failed: bool,
    fresh: bool,
}

impl BrandStanding {
    fn backed_off(&self) -> Result<bool> {
        if !self.failed || !self.fresh {
            return Ok(false);
        }
        let entries: Vec<Entry> = serde_json::from_str(self.entries.as_deref().unwrap_or_default())?;
        Ok(entries.is_empty())
    }

    fn usable(&self) -> Result<bool> {
        Ok(self.fresh && !self.backed_off()?)
    }
}

fn stored_brand_standing(key: &str) -> Result<Option<BrandStanding>> {
    raw_db().get("SELECT CASE WHEN failed = 1 THEN entries ELSE NULL END, failed, fetched_at FROM second_brand WHERE key = ?", [key], |row| {
        let entries: Option<String> = row.get(0)?;
        let failed = row.get::<_, i64>(1)? == 1;
        let fetched_at: String = row.get(2)?;
        let fresh = age_days(&fetched_at) < f64::from(if failed { BRAND_RETRY_DAYS } else { BRAND_FRESH_DAYS });
        Ok(BrandStanding { entries, failed, fresh })
    })
}

/// A brand's listing as it is stored. Its entries are read only when they are needed.
struct StoredBrand {
    /// The entries, as JSON
    entries: String,
    /// The last request for it failed
    failed: bool,
    /// Not due for a request yet
    fresh: bool,
}

impl StoredBrand {
    /// A listing whose refresh failed keeps its stored entries in use and is tried again a
    /// day later; with nothing stored, the brand is "backed off" for that day.
    fn new(entries: String, failed: i64, fetched_at: &str) -> Self {
        let failed = failed == 1;
        Self { entries, failed, fresh: age_days(fetched_at) < f64::from(if failed { BRAND_RETRY_DAYS } else { BRAND_FRESH_DAYS }) }
    }

    fn entries(&self) -> Result<Vec<Entry>> {
        Ok(serde_json::from_str(&self.entries)?)
    }
}

fn stored_brand(key: &str) -> Result<Option<StoredBrand>> {
    raw_db().get("SELECT entries, failed, fetched_at FROM second_brand WHERE key = ?", [key], |row| {
        Ok(StoredBrand::new(row.get(0)?, row.get(1)?, &row.get::<_, String>(2)?))
    })
}

/// A brand's perfumes, or the fetching of them and what to fall back on when that fails.
enum Listing {
    Stored(Entries),
    Loading(rt::Promise<Result<Entries>>, Option<StoredBrand>),
}

/// A brand's perfumes on the second source (stored; an unknown brand is stored as empty).
/// A listing that cannot be fetched (timeout, server error) is remembered for a day, so
/// the brand's other perfumes do not ask for the same page again. Until then an older
/// stored list stays in use; with nothing stored this fails as source-busy and those
/// perfumes stay unlinked.
///
/// What is stored is looked at, and a listing that must be fetched takes its place in the
/// source's line, when this is called.
fn brand_entries(brand: &str, urgency: Urgency) -> LocalBoxFuture<'static, Result<Entries>> {
    match listing(brand, urgency) {
        Ok(Listing::Stored(entries)) => future::ready(Ok(entries)).boxed_local(),
        Ok(Listing::Loading(load, older)) => async move {
            match load.await {
                Ok(entries) => Ok(entries),
                Err(err) => match older.map(|older| older.entries()).transpose()? {
                    // An older stored list is still better than none
                    Some(entries) if !entries.is_empty() => Ok(Rc::new(entries)),
                    _ => Err(err),
                },
            }
        }
        .boxed_local(),
        Err(err) => future::ready(Err(err)).boxed_local(),
    }
}

fn listing(brand: &str, urgency: Urgency) -> Result<Listing> {
    let key = brand_key(brand);
    if key.is_empty() {
        return Ok(Listing::Stored(Rc::default()));
    }
    let hit = stored_brand(&key)?;
    if let Some(hit) = hit.as_ref().filter(|hit| hit.fresh) {
        let entries = hit.entries()?;
        if hit.failed && entries.is_empty() {
            return Err(Error::source_busy());
        }
        return Ok(Listing::Stored(Rc::new(entries)));
    }
    let under_way = MODULE.with(|module| module.brand_loads.borrow().get(&key).cloned());
    let load = under_way.unwrap_or_else(|| {
        let page = fetch_page(&brand_url(brand), urgency, Some(PageRequest::new().max_bytes(LISTING_MAX_BYTES)));
        let (brand, loaded) = (brand.to_owned(), key.clone());
        let load = rt::Promise::new(async move {
            // However the load ends (also in a panic), it is no longer the one under way
            let _under_way = BrandUnderWay(loaded.clone());
            load_brand(&brand, &loaded, page).await
        });
        MODULE.with(|module| module.brand_loads.borrow_mut().insert(key, load.clone()));
        load
    });
    Ok(Listing::Loading(load, hit))
}

async fn load_brand(brand: &str, key: &str, page: impl Future<Output = Result<Option<Fetched>>>) -> Result<Entries> {
    let db = raw_db();
    let page = match page.await {
        Ok(page) => page,
        Err(err) if err.is_source_busy() => return Err(err),
        Err(err) => {
            logger::warn(format!("Second source listing for \"{brand}\" failed: {}", err.message()));
            // Keep a stored list in use; only the time and the failure are recorded
            db.run(
                "INSERT INTO second_brand (key, entries, failed, fetched_at) VALUES (?, '[]', 1, datetime('now'))
                 ON CONFLICT(key) DO UPDATE SET failed = 1, fetched_at = excluded.fetched_at",
                [key],
            )?;
            return Err(Error::source_busy());
        }
    };
    let mut entries = Vec::new();
    // A redirect must still land on this brand ("Rabanne" for "Paco Rabanne"), not a lookalike
    if let Some(page) = &page
        && let Some(resolved) = designer_of(&page.url)
        && same_brand(brand, &safe_decode(resolved).replace('-', " "))
    {
        entries = parse_brand_page(&page.html, Some(resolved));
    }
    db.run("INSERT OR REPLACE INTO second_brand (key, entries, failed, fetched_at) VALUES (?, ?, 0, datetime('now'))", (key, js::json(&entries)))?;
    Ok(Rc::new(entries))
}

/// The brand's name in the address of its page, ".../designers/<name>.html".
fn designer_of(url: &str) -> Option<&str> {
    let (before, page) = url.rsplit_once('/')?;
    let name = page.strip_suffix(".html")?;
    (before.ends_with("/designers") && !name.is_empty()).then_some(name)
}

fn safe_decode(text: &str) -> Cow<'_, str> {
    js::decode_uri_component(text).map_or(Cow::Borrowed(text), Cow::Owned)
}

// ---------- links ----------

/// A perfume's page at the second source.
///
/// `no_photo`: the source's page has no photo yet (it served its "image coming soon" graphic,
/// not long ago; see `PHOTO_NONE_DAYS`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Link {
    pub sid: i64,
    pub path: String,
    /// Which photo to use: the second source's (`true`), the first one's, or not decided yet
    pub photo: Option<bool>,
    pub no_photo: bool,
}

/// What is stored of a perfume's page at the second source (in the TypeScript a link,
/// `null` or `undefined`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Linked {
    /// Its page
    To(Link),
    /// The source has no counterpart of it
    Nowhere,
    /// Not looked up yet, or due to be looked up again
    Unknown,
}

impl Linked {
    /// The link, if there is one.
    pub const fn link(&self) -> Option<&Link> {
        match self {
            Self::To(link) => Some(link),
            Self::Nowhere | Self::Unknown => None,
        }
    }

    /// The link, if there is one.
    pub fn into_link(self) -> Option<Link> {
        match self {
            Self::To(link) => Some(link),
            Self::Nowhere | Self::Unknown => None,
        }
    }

    /// Whether the perfume was looked up, and need not be again yet.
    pub const fn is_known(&self) -> bool {
        !matches!(self, Self::Unknown)
    }
}

/// Stored link: a link, no counterpart, or not looked up yet (or due again).
pub fn linked(id: i64) -> Result<Linked> {
    static SQL: LazyLock<String> = LazyLock::new(|| {
        format!(
            "SELECT sid, path, photo, checked_at,
               (photo_none_at IS NOT NULL AND photo_none_at >= datetime('now', '-{PHOTO_NONE_DAYS} days')) AS no_photo
             FROM second_link WHERE id = ?"
        )
    });
    let row = raw_db().get(&SQL, [id], |row| {
        Ok((row.get::<_, Option<i64>>(0)?, row.get::<_, Option<String>>(1)?, row.get::<_, Option<i64>>(2)?, row.get::<_, String>(3)?, row.get::<_, i64>(4)?))
    })?;
    Ok(match row {
        None => Linked::Unknown,
        Some((Some(sid), Some(path), photo, _, no_photo)) if sid != 0 && !path.is_empty() => {
            Linked::To(Link { sid, path, photo: photo.map(|photo| photo == 1), no_photo: no_photo == 1 })
        }
        Some((_, _, _, checked_at, _)) if age_days(&checked_at) < f64::from(RECHECK_DAYS) => Linked::Nowhere,
        Some(_) => Linked::Unknown,
    })
}

/// The catalog entry linked to this page of the second source, if any (one with a first-source page first).
pub fn by_sid(sid: i64) -> Result<Option<i64>> {
    raw_db().get(
        "SELECT l.id FROM second_link l JOIN catalog c ON c.id = l.id
         WHERE l.sid = ? ORDER BY (c.path IS NULL), c.votes DESC, l.id LIMIT 1",
        [sid],
        |row| row.get(0),
    )
}

/// Store a link the source's own search gave (it names the perfume's page). An existing
/// link is kept; "no counterpart" from an earlier look at the brand listing is replaced.
pub fn set_link(id: i64, sid: i64, path: &str) -> Result<()> {
    raw_db().run(
        "INSERT INTO second_link (id, sid, path, photo, checked_at) VALUES (?, ?, ?, NULL, datetime('now'))
         ON CONFLICT(id) DO UPDATE SET sid = excluded.sid, path = excluded.path, photo = NULL, checked_at = excluded.checked_at
         WHERE second_link.sid IS NULL",
        (id, sid, path),
    )?;
    Ok(())
}

/// Find and store the counterpart of a catalog perfume. Fails as source-busy when the
/// source cannot be asked now.
///
/// What is stored is looked at, and a brand listing that must be fetched takes its place in
/// the source's line, when this is called.
pub fn link(row: &CatalogRow, urgency: Urgency) -> rt::Promise<Result<Option<Link>>> {
    match linking(row, urgency) {
        // (Answered when the caller next waits, as a promise of the TypeScript's was)
        Linking::Known(known) => rt::Promise::new(future::ready(known)),
        Linking::Finding(found) => found,
    }
}

/// A perfume's counterpart: what is stored of it, or the finding of it, begun.
enum Linking {
    Known(Result<Option<Link>>),
    Finding(rt::Promise<Result<Option<Link>>>),
}

fn linking(row: &CatalogRow, urgency: Urgency) -> Linking {
    let entries = match linked(row.id) {
        Ok(Linked::Unknown) => brand_entries(&row.brand, urgency),
        known => return Linking::Known(known.map(Linked::into_link)),
    };
    let row = row.clone();
    Linking::Finding(rt::Promise::new(async move {
        let entries = entries.await?;
        let entry = counterpart_of(&row, &entries)?;
        raw_db().run(
            "INSERT OR REPLACE INTO second_link (id, sid, path, photo, checked_at) VALUES (?, ?, ?, NULL, datetime('now'))",
            (row.id, entry.map(|entry| entry.sid), entry.map(|entry| entry.path.as_str())),
        )?;
        Ok(entry.map(|entry| Link { sid: entry.sid, path: entry.path.clone(), photo: None, no_photo: false }))
    }))
}

/// The entry of its house's listing that is this perfume, if one is.
///
/// One that only the second look finds (`names::match_entry_written_otherwise`) is taken
/// only when nothing else in the catalog could be it: no perfume linked to that page, and
/// no other perfume of the house with that name.
fn counterpart_of<'e>(row: &CatalogRow, entries: &'e [Entry]) -> Result<Option<&'e Entry>> {
    if let Some(entry) = match_entry(row, entries) {
        return Ok(Some(entry));
    }
    let Some(entry) = match_entry_written_otherwise(row, &row.brand, entries) else { return Ok(None) };
    if by_sid(entry.sid)?.is_some_and(|id| id != row.id) {
        return Ok(None);
    }
    let key = name_key(&entry.name, false).key;
    let others = raw_db().all("SELECT name, variant FROM catalog WHERE brand = ? AND id <> ?", (&row.brand, row.id), |other| {
        Ok((other.get::<_, String>(0)?, other.get::<_, Option<String>>(1)?))
    })?;
    let namesake = others.iter().any(|(name, variant)| name_key(&format!("{name} {}", variant.as_deref().unwrap_or_default()), false).key == key);
    Ok((!namesake).then_some(entry))
}

/// Whether linking this perfume now needs a page request (its brand listing is not stored).
pub fn link_needs_request(row: &CatalogRow) -> Result<bool> {
    if linked(row.id)?.is_known() {
        return Ok(false);
    }
    Ok(match stored_brand_standing(&brand_key(&row.brand))? {
        Some(brand) => !brand.usable()?,
        None => true,
    })
}

/// Record which photo to use for a linked perfume, or (`None`) that it could not be decided
/// now because a photo did not download: it stays undecided and is tried again in a day.
/// A choice made by hand is left as it is.
pub fn set_photo_choice(id: i64, use_second: Option<bool>) -> Result<()> {
    raw_db().run("UPDATE second_link SET photo = ?, photo_tried_at = datetime('now') WHERE id = ? AND photo_by_hand = 0", (use_second.map(i64::from), id))?;
    Ok(())
}

/// Choose the photo of a linked perfume by hand, after looking at both (cli/pin.rs): kept
/// whatever the rules would choose, and used whenever it downloads. `None` hands the choice
/// back to the rules, which make it again soon. False when the perfume has no linked page.
pub fn choose_photo_by_hand(id: i64, use_second: Option<bool>) -> Result<bool> {
    let changed = raw_db().run(
        "UPDATE second_link SET photo = ?, photo_by_hand = ?, photo_tried_at = NULL WHERE id = ? AND sid IS NOT NULL",
        (use_second.map(i64::from), i64::from(use_second.is_some()), id),
    )?;
    Ok(changed > 0)
}

/// Forget of every perfume that the source was found to have no counterpart of it, so each is
/// looked for again (in the listings that are stored, most popular first). Links stay. How
/// many there were.
pub fn forget_missing_counterparts() -> Result<usize> {
    raw_db().run("DELETE FROM second_link WHERE sid IS NULL", [])
}

/// Make the rules choose again between the photos of every linked perfume they had given the
/// second photo (choices made by hand stay). Until a choice is made again, the cut-out
/// stays as it is. The number of choices reopened.
pub fn reopen_second_photo_choices() -> Result<usize> {
    raw_db().run("UPDATE second_link SET photo = NULL, photo_tried_at = NULL WHERE photo = 1 AND photo_by_hand = 0", [])
}

/// Record whether the source's photo of a linked perfume is its "coming soon" graphic (no
/// photo yet). While it is, a perfume with no other photo has no image.
pub fn set_no_photo(id: i64, none: bool) -> Result<()> {
    let db = raw_db();
    if none {
        db.run("UPDATE second_link SET photo_none_at = datetime('now') WHERE id = ?", [id])?;
    } else {
        db.run("UPDATE second_link SET photo_none_at = NULL WHERE id = ? AND photo_none_at IS NOT NULL", [id])?;
    }
    Ok(())
}

/// The address of the second source's photo of a perfume.
pub fn photo_url(sid: i64) -> String {
    format!("{PHOTO_HOST}/o.{sid}.jpg")
}

/// The second source's own cut-out of that photo: the same picture with its background
/// removed, for most perfumes. Not used by the pipeline: measured against the pipeline's
/// cut-outs (30 November 2026) it is whole on some bottles the model notches, but leaves
/// holes in clear glass on more of them, and can show an older bottle than the photo
/// beside it. It serves as a cut-out put in by hand where it was looked at (pinned.rs).
pub fn cutout_url(sid: i64) -> String {
    format!("{PHOTO_HOST}/o.{sid}.png")
}

// ---------- details ----------

/// An accord's name as the page shows it: every word with a capital.
fn title_case(text: &str) -> String {
    let trimmed = js::trim(text);
    let mut out = String::with_capacity(trimmed.len());
    let mut pending_space = false;
    let mut starts = true;
    for c in trimmed.chars() {
        if js::is_space(c) {
            pending_space = true;
        } else {
            if pending_space {
                out.push(' ');
                starts = true;
                pending_space = false;
            }
            out.push(if starts { c.to_ascii_uppercase() } else { c });
            starts = c == '-';
        }
    }
    out
}

fn clean(text: &str) -> String {
    let trimmed = js::trim(text);
    let mut out = String::with_capacity(trimmed.len().min(80));
    let mut pending_space = false;
    let mut units = 0usize;
    for c in trimmed.chars() {
        if js::is_space(c) {
            pending_space = true;
            continue;
        }
        if pending_space {
            if units + 1 > 80 {
                break;
            }
            out.push(' ');
            units += 1;
            pending_space = false;
        }
        let w = c.len_utf16();
        if units + w > 80 {
            break;
        }
        out.push(c);
        units += w;
    }
    out
}

/// What the address of the page's "search by accords" link names an accord: letters, with
/// spaces and hyphens after the first, 2 to 31 characters.
fn names_an_accord(name: &str) -> bool {
    let bytes = name.as_bytes();
    (2..=31).contains(&bytes.len()) && bytes[0].is_ascii_alphabetic() && bytes[1..].iter().all(|b| b.is_ascii_alphabetic() || matches!(b, b' ' | b'-'))
}

/// The texts a selector finds, cleaned, each once, the first 40.
fn labels(doc: &Document, selector: &Selector) -> Vec<String> {
    let mut found: Vec<String> = Vec::new();
    for label in doc.select(selector).iter() {
        let text = clean(label.text());
        if !text.is_empty() && !found.contains(&text) {
            found.push(text);
            if found.len() == 40 {
                break;
            }
        }
    }
    found
}

/// What a perfume's page at the second source says of it.
pub fn parse_detail_page(html: &str) -> SecondDetail {
    let doc = Document::parse(html);
    let mut out = SecondDetail::default();
    let rating = js::parse_float(&doc.select_first(selector!("[itemprop=\"ratingValue\"]")).text());
    let votes = doc.select_first(selector!("[itemprop=\"ratingCount\"]")).attr("content").and_then(js::parse_int);
    if rating > 0.0
        && rating <= 5.0
        && let Some(votes) = votes.filter(|votes| *votes > 0)
    {
        out.rating = Some(rating);
        out.votes = Some(votes);
    }
    // The "search by accords" link lists every accord with its strength (0-100)
    if let Some(link) = doc.select_first(selector!("a[href*=\"/accords-search/?\"]")).attr("href") {
        for (name, value) in form_urlencoded::parse(link.split('?').nth(1).unwrap_or_default().as_bytes()) {
            if let Some(strength) = js::parse_int(&value).filter(|strength| (0..=100).contains(strength))
                && !name.starts_with("f_")
                && names_an_accord(&name)
            {
                out.accords.push(Accord { name: title_case(&name), strength: strength as f64 });
            }
        }
        out.accords.sort_by(|a, b| b.strength.total_cmp(&a.strength));
        out.accords.truncate(20);
    }
    let mut notes = NotePyramid::default();
    for level in doc.select(selector!("pyramid-level-new")).iter() {
        let target = match level.attr("notes") {
            Some("top") => &mut notes.top,
            Some("middle") => &mut notes.heart,
            Some("base") => &mut notes.base,
            _ => continue,
        };
        if target.len() >= 40 {
            continue;
        }
        for label in level.find(selector!(".pyramid-note-label")).iter() {
            let text = clean(label.text());
            if !text.is_empty() && !target.contains(&text) {
                target.push(text);
                if target.len() == 40 {
                    break;
                }
            }
        }
    }
    if notes.top.is_empty() && notes.heart.is_empty() && notes.base.is_empty() {
        let flat = labels(&doc, selector!(".pyramid-note-label"));
        out.flat_notes = (!flat.is_empty()).then_some(flat);
    } else {
        out.notes = Some(notes);
    }
    for nose in doc.select(selector!("a[href^=\"/noses/\"][href$=\".html\"]")).iter() {
        if out.perfumers.len() >= 6 {
            break;
        }
        let written = nose.attr("href").unwrap_or_default();
        let written = written.strip_prefix("/noses/").unwrap_or(written);
        let written = written.strip_suffix(".html").unwrap_or(written);
        // (A name that cannot be decoded is kept as written)
        let name = clean(&safe_decode(written).replace('_', " "));
        if !name.is_empty() && !out.perfumers.contains(&name) {
            out.perfumers.push(name);
        }
    }
    let who = doc.select_first(selector!("h1")).find(selector!("span")).text().to_lowercase();
    out.gender = if who.contains("women and men") {
        Some(Gender::Unisex)
    } else if who.contains("women") {
        Some(Gender::Female)
    } else if who.contains("men") {
        Some(Gender::Male)
    } else {
        None
    };
    out
}

/// Stored details from the second source, and whether they are due to be read again.
#[derive(Debug, Clone, PartialEq)]
pub struct StoredDetail {
    pub detail: SecondDetail,
    pub fresh: bool,
}

/// Stored details from the second source, with their age.
pub fn stored_detail(id: i64) -> Result<Option<StoredDetail>> {
    let Some((data, fetched_at)) =
        raw_db().get("SELECT data, fetched_at FROM second_detail WHERE id = ?", [id], |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)))?
    else {
        return Ok(None);
    };
    let detail: SecondDetail = serde_json::from_str(&data)?;
    let fresh = age_days(&fetched_at) < f64::from(if detail.empty { EMPTY_DETAIL_DAYS } else { DETAIL_FRESH_DAYS });
    Ok(Some(StoredDetail { detail, fresh }))
}

fn store_detail(id: i64, detail: &SecondDetail) -> Result<()> {
    raw_db().run("INSERT OR REPLACE INTO second_detail (id, data, fetched_at) VALUES (?, ?, datetime('now'))", (id, js::json(detail)))?;
    Ok(())
}

/// The page could not be read. Good stored details are kept (only their time is renewed);
/// otherwise an empty record is stored. Either way the page is not asked for again until
/// the record is due, so it can never be fetched in a loop.
fn store_unreadable(id: i64) -> Result<()> {
    match stored_detail(id)? {
        Some(stored) if !stored.detail.empty => {
            raw_db().run("UPDATE second_detail SET fetched_at = datetime('now') WHERE id = ?", [id])?;
            Ok(())
        }
        _ => store_detail(id, &SecondDetail { empty: true, ..SecondDetail::default() }),
    }
}

/// Link the perfume and fetch its details from the second source (stored for a month). One
/// load per perfume at a time. Someone waiting who joins a background load the background
/// share then stops (source-busy) asks for themselves, from the share kept for people waiting.
pub fn fetch_detail(row: &CatalogRow, urgency: Urgency) -> rt::Promise<Result<Option<SecondDetail>>> {
    let under_way = |id: i64| MODULE.with(|module| module.detail_loads.borrow().get(&id).map(|under| (under.urgency, under.load.clone())));
    let Some((of, load)) = under_way(row.id) else { return start_detail(row, urgency) };
    if urgency == Urgency::Background || of == Urgency::Waiting {
        return load;
    }
    let row = row.clone();
    rt::Promise::new(async move {
        match load.await {
            Err(err) if err.is_source_busy() => match under_way(row.id) {
                Some((Urgency::Waiting, again)) => again.await,
                _ => start_detail(&row, Urgency::Waiting).await,
            },
            other => other,
        }
    })
}

/// The load of a brand's listing, from its start to its end: at the end it is no longer
/// under way for its brand, so the next who needs the listing has it fetched again.
struct BrandUnderWay(String);

impl Drop for BrandUnderWay {
    fn drop(&mut self) {
        // (Nothing to do when the thread itself is ending)
        let _ = MODULE.try_with(|module| module.brand_loads.borrow_mut().remove(&self.0));
    }
}

/// A load of details, from its start to its end: at the end it is no longer the one under
/// way for its perfume. A later load of the same perfume (someone waiting, after this one
/// was stopped) stays registered.
struct UnderWay {
    id: i64,
    serial: u64,
}

impl Drop for UnderWay {
    fn drop(&mut self) {
        // (Nothing to do when the thread itself is ending)
        let _ = MODULE.try_with(|module| {
            let mut loads = module.detail_loads.borrow_mut();
            if loads.get(&self.id).is_some_and(|under| under.serial == self.serial) {
                loads.remove(&self.id);
            }
        });
    }
}

fn start_detail(row: &CatalogRow, urgency: Urgency) -> rt::Promise<Result<Option<SecondDetail>>> {
    let (id, serial) = (row.id, MODULE.with(|module| module.details_started.replace(module.details_started.get() + 1)));
    let row = row.clone();
    // (The work begins when this task next waits: the load is registered by then)
    let load = rt::Promise::new(async move {
        let _under_way = UnderWay { id, serial };
        load_detail(&row, urgency).await
    });
    MODULE.with(|module| module.detail_loads.borrow_mut().insert(id, DetailLoad { urgency, serial, load: load.clone() }));
    load
}

async fn load_detail(row: &CatalogRow, urgency: Urgency) -> Result<Option<SecondDetail>> {
    let target = match linking(row, urgency) {
        // (The page is asked for a turn later, as after the TypeScript's `await`: behind the
        // requests of whatever was begun at the same moment and is a step ahead)
        Linking::Known(known) => {
            turn().await;
            known
        }
        Linking::Finding(found) => found.await,
    };
    let Some(target) = target? else { return Ok(None) };
    let page = match fetch_page(&format!("{HOST}{}", target.path), urgency, None).await {
        Ok(page) => page,
        Err(err) => {
            // Not a budget problem (a timeout, a server error)
            if !err.is_source_busy() {
                store_unreadable(row.id)?;
            }
            return Err(err);
        }
    };
    let Some(page) = page.filter(|page| page.html.contains("itemprop=\"ratingValue\"") || page.html.contains("pyramid-note-label")) else {
        store_unreadable(row.id)?;
        return Ok(None);
    };
    let detail = parse_detail_page(&page.html);
    store_detail(row.id, &detail)?;
    Ok(Some(detail))
}

/// Details from the second source for a response: stored ones at once (refreshed in the
/// background when old), otherwise fetched, waiting at most `wait_ms`. Fails only when what
/// is stored cannot be read.
///
/// All of it but the waiting is done when this is called. A fetch that is begun and not
/// waited for has looked at what is stored by the time the answer is given, as it had for
/// whoever awaited the TypeScript's.
pub fn detail_for(row: &CatalogRow, wait_ms: u64) -> LocalBoxFuture<'static, Result<Option<SecondDetail>>> {
    let load = match detail_load(row, wait_ms) {
        Ok(DetailFor::Known(detail)) => return future::ready(Ok(detail)).boxed_local(),
        Ok(DetailFor::Refreshing(detail)) => return turn().map(|()| Ok(detail)).boxed_local(),
        Ok(DetailFor::Awaited(load)) => load,
        Err(err) => return future::ready(Err(err)).boxed_local(),
    };
    let asked_at = clock::now_ms();
    async move {
        let waited = u64::try_from(clock::now_ms() - asked_at).unwrap_or(0);
        Ok(rt::timeout(wait_ms.saturating_sub(waited), load).await.flatten())
    }
    .boxed_local()
}

enum DetailFor {
    /// What is stored, and nothing is fetched
    Known(Option<SecondDetail>),
    /// What is stored, while it is fetched anew
    Refreshing(Option<SecondDetail>),
    /// Nothing is stored: the fetch is waited for
    Awaited(rt::Promise<Option<SecondDetail>>),
}

fn detail_load(row: &CatalogRow, wait_ms: u64) -> Result<DetailFor> {
    let stored = stored_detail(row.id)?;
    let fresh = stored.as_ref().is_some_and(|stored| stored.fresh);
    let usable = stored.map(|stored| stored.detail).filter(|detail| !detail.empty);
    if fresh {
        return Ok(DetailFor::Known(usable));
    }
    // The response waits only when it has nothing yet and one request is enough: two (brand
    // listing, then the page) never fit in the wait. Everything else is background work
    // and must not use the share of the budget kept for someone waiting.
    let awaited = usable.is_none() && wait_ms > 0 && !link_needs_request(row)?;
    let urgency = if awaited { Urgency::Waiting } else { Urgency::Background };
    if linked(row.id)? == Linked::Nowhere || !upstream().budget_left(urgency)? {
        return Ok(DetailFor::Known(usable));
    }
    let (id, load) = (row.id, fetch_detail(row, urgency));
    let load = rt::Promise::new(async move {
        load.await.unwrap_or_else(|err| {
            if !err.is_source_busy() {
                logger::warn(format!("Second source for {id} failed: {}", err.message()));
            }
            None
        })
    });
    Ok(if awaited { DetailFor::Awaited(load) } else { DetailFor::Refreshing(usable) })
}

/// Stored, readable details only (no request).
pub fn known_detail(id: i64) -> Result<Option<SecondDetail>> {
    Ok(stored_detail(id)?.map(|stored| stored.detail).filter(|detail| !detail.empty))
}

/// Only the rating fields of `second_detail.data`, avoiding allocating accords/notes/perfumers
/// when building list items.
#[derive(Deserialize)]
struct SecondRatingOnly {
    #[serde(default)]
    rating: Option<f64>,
    #[serde(default)]
    votes: Option<i64>,
    #[serde(default)]
    empty: bool,
}

/// Parse only `(rating, votes)` from a stored `second_detail.data` JSON blob (`None` when `empty`).
pub(crate) fn parse_rating_only(data: &str) -> Result<Option<(Option<f64>, Option<i64>)>> {
    let parsed: SecondRatingOnly = serde_json::from_str(data)?;
    Ok((!parsed.empty).then_some((parsed.rating, parsed.votes)))
}

/// Stored, readable `(rating, votes)` from the second source without deserializing full details.
pub(crate) fn known_rating(id: i64) -> Result<Option<(Option<f64>, Option<i64>)>> {
    let Some(data) = raw_db().get("SELECT data FROM second_detail WHERE id = ?", [id], |row| row.get::<_, String>(0))? else {
        return Ok(None);
    };
    parse_rating_only(&data)
}

// ---------- background enrichment ----------

/// What a step of the background enrichment did ([`enrich_step`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    /// A photo was chosen, or looked at again: call again soon
    Chose,
    /// A perfume was linked, or a page fetched: call again soon
    Worked,
    /// Nothing is left to do
    Idle,
    /// The budget is used up, the source is paused, or a step is under way already
    Waiting,
}

impl Step {
    /// The step as the TypeScript named it.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Chose => "chose",
            Self::Worked => "worked",
            Self::Idle => "idle",
            Self::Waiting => "waiting",
        }
    }
}

/// A step of the enrichment, from its start to its end: no other is begun meanwhile.
struct Enriching;

impl Drop for Enriching {
    fn drop(&mut self) {
        let _ = MODULE.try_with(|module| module.enriching.set(false));
    }
}

/// What a step found to do, begun.
enum Begun {
    Done(Step),
    Going(LocalBoxFuture<'static, Result<Step>>),
}

/// One small step of background enrichment, most popular perfumes first:
/// 1. choose the photo for a linked perfume that already has a cut-out (`choose_photo`
///    downloads the two photos, not a page): [`Step::Chose`];
/// 2. link a perfume whose brand listing is stored (no request);
/// 3. fetch a brand listing, then 4. a perfume's details, inside the request budget.
///
/// Gives [`Step::Chose`] or [`Step::Worked`] (call again soon), [`Step::Waiting`] (budget
/// used up or the source is paused) or [`Step::Idle`] (nothing left to do).
///
/// What there is to do is found, and begun (`choose_photo` called, a request's place in the
/// source's line taken), when this is called.
pub fn enrich_step<F>(choose_photo: impl FnOnce(CatalogRow) -> F) -> rt::Promise<Step>
where
    F: Future<Output = Result<()>> + 'static,
{
    if MODULE.with(|module| module.enriching.replace(true)) {
        return rt::Promise::resolved(Step::Waiting);
    }
    let enriching = Enriching;
    let failed = |err: Error| {
        if !err.is_source_busy() {
            logger::warn(format!("Second source enrichment failed: {}", err.message()));
        }
        Step::Waiting
    };
    match begin_step(choose_photo) {
        Ok(Begun::Done(step)) => rt::Promise::resolved(step),
        Ok(Begun::Going(rest)) => rt::Promise::new(async move {
            let step = rest.await.unwrap_or_else(failed);
            drop(enriching);
            step
        }),
        Err(err) => rt::Promise::resolved(failed(err)),
    }
}

/// The entry a query names by its id (the query's only column), if it names one.
fn entry_of(sql: &str) -> Result<Option<CatalogRow>> {
    match raw_db().get(sql, [], |row| row.get::<_, i64>(0))? {
        Some(id) => catalog::get_by_id(id),
        None => Ok(None),
    }
}

fn begin_step<F>(choose_photo: impl FnOnce(CatalogRow) -> F) -> Result<Begun>
where
    F: Future<Output = Result<()>> + 'static,
{
    static UNDECIDED: LazyLock<String> = LazyLock::new(|| {
        format!(
            "SELECT c.id FROM catalog c
             JOIN second_link l ON l.id = c.id AND l.sid IS NOT NULL AND l.photo IS NULL
               AND (l.photo_tried_at IS NULL OR l.photo_tried_at < datetime('now', '-{PHOTO_RETRY_DAYS} days'))
             WHERE c.image IS NOT NULL AND c.id IN (SELECT id FROM image_meta)
             ORDER BY c.votes DESC LIMIT 1"
        )
    });
    static COMING_SOON: LazyLock<String> = LazyLock::new(|| {
        format!(
            "SELECT c.id FROM catalog c JOIN second_link l ON l.id = c.id AND l.sid IS NOT NULL
             WHERE c.image IS NULL AND l.photo_none_at < datetime('now', '-{PHOTO_NONE_DAYS} days')
             ORDER BY c.votes DESC LIMIT 1"
        )
    });
    static LOOKED_AGAIN: LazyLock<String> = LazyLock::new(|| {
        format!(
            "UPDATE second_link SET photo_none_at = datetime('now', '-{} days')
             WHERE id = ? AND photo_none_at < datetime('now', '-{PHOTO_NONE_DAYS} days')",
            PHOTO_NONE_DAYS - 1
        )
    });
    static DUE: LazyLock<String> = LazyLock::new(|| {
        format!(
            "SELECT c.id FROM catalog c
             JOIN second_link l ON l.id = c.id AND l.sid IS NOT NULL
             LEFT JOIN second_detail d ON d.id = c.id
             WHERE (c.path IS NOT NULL OR d.id IS NOT NULL) AND (d.id IS NULL OR d.fetched_at < datetime('now', '-{DETAIL_FRESH_DAYS} days')
               OR (d.data LIKE '%\"empty\":true%' AND d.fetched_at < datetime('now', '-{EMPTY_DETAIL_DAYS} days')))
             ORDER BY (d.id IS NULL) DESC, c.votes DESC LIMIT 1"
        )
    });

    if let Some(undecided) = entry_of(&UNDECIDED)? {
        let id = undecided.id;
        let choice = choose_photo(undecided);
        return Ok(Begun::Going(
            async move {
                if let Err(err) = choice.await {
                    logger::warn(format!("Photo choice for {id} failed: {}", err.message()));
                }
                // Still undecided (a photo did not download): note the try, so it comes up again tomorrow, not now
                if linked(id)?.link().is_some_and(|link| link.photo.is_none()) {
                    set_photo_choice(id, None)?;
                }
                Ok(Step::Chose)
            }
            .boxed_local(),
        ));
    }
    // A perfume whose only photo was the "coming soon" graphic a while ago may have one now
    if let Some(coming_soon) = entry_of(&COMING_SOON)? {
        let id = coming_soon.id;
        let look = choose_photo(coming_soon);
        return Ok(Begun::Going(
            async move {
                if let Err(err) = look.await {
                    logger::warn(format!("Photo check for {id} failed: {}", err.message()));
                }
                // A download that failed told nothing: the next look is a day later, not at once
                raw_db().run(&LOOKED_AGAIN, [id])?;
                Ok(Step::Chose)
            }
            .boxed_local(),
        ));
    }
    let Unlinked { free, next } = unlinked()?;
    let linking = |id: i64| -> Result<Begun> {
        let Some(row) = catalog::get_by_id(id)? else { return Ok(Begun::Done(Step::Worked)) };
        let linked = link(&row, Urgency::Background);
        Ok(Begun::Going(async move { linked.await.map(|_| Step::Worked) }.boxed_local()))
    };
    if let Some(free) = free {
        return linking(free);
    }
    if !upstream().budget_left(Urgency::Background)? {
        return Ok(Begun::Done(Step::Waiting));
    }
    if let Some(next) = next {
        return linking(next);
    }
    let Some(due) = entry_of(&DUE)? else { return Ok(Begun::Done(Step::Idle)) };
    let detail = fetch_detail(&due, Urgency::Background);
    Ok(Begun::Going(
        async move {
            match detail.await {
                Err(err) if err.is_source_busy() => return Err(err),
                Err(err) => logger::warn(format!("Second source details for {} failed: {}", due.id, err.message())),
                Ok(_) => {}
            }
            Ok(Step::Worked)
        }
        .boxed_local(),
    ))
}

/// The perfumes to link next, by their ids.
struct Unlinked {
    /// Its brand listing is stored: no request
    free: Option<i64>,
    /// Needs its brand listing, and the brand may be asked
    next: Option<i64>,
}

/// Every unlinked perfume is looked at, most popular first, so brands that cannot be
/// asked now never hide the ones behind them.
///
/// A brand's listing is looked up when the first of its perfumes comes by, and then only
/// how it stands is read: the listings themselves stay where they are.
fn unlinked() -> Result<Unlinked> {
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Standing {
        /// Stored and in use
        Usable,
        /// Its last request failed and nothing is stored: not to be asked yet
        BackedOff,
        /// Not stored, or due again
        ToAsk,
    }
    static SQL: LazyLock<String> = LazyLock::new(|| {
        format!(
            "SELECT c.id, c.brand FROM catalog c
             LEFT JOIN second_link l ON l.id = c.id
             WHERE l.id IS NULL OR (l.sid IS NULL AND l.checked_at < datetime('now', '-{RECHECK_DAYS} days'))
             ORDER BY (c.id IN (SELECT id FROM image_meta)) DESC, c.votes DESC"
        )
    });
    let db = raw_db();
    let mut brands: HashMap<String, Standing> = HashMap::new();
    let mut found = Unlinked { free: None, next: None };
    let mut statement = db.conn().prepare_cached(&SQL)?;
    let mut rows = statement.query([])?;
    while let Some(row) = rows.next()? {
        let brand = row.get_ref(1)?.as_str().map_err(rusqlite::Error::from)?;
        let standing = match brands.get(brand) {
            Some(standing) => *standing,
            None => {
                let standing = match stored_brand_standing(&brand_key(brand))? {
                    Some(stored) if stored.backed_off()? => Standing::BackedOff,
                    Some(stored) if stored.fresh => Standing::Usable,
                    _ => Standing::ToAsk,
                };
                brands.insert(brand.to_owned(), standing);
                standing
            }
        };
        match standing {
            Standing::Usable => {
                found.free = Some(row.get(0)?);
                break;
            }
            Standing::ToAsk if found.next.is_none() => found.next = Some(row.get(0)?),
            Standing::ToAsk | Standing::BackedOff => {}
        }
    }
    Ok(found)
}

#[cfg(test)]
#[path = "second_test.rs"]
mod tests;
