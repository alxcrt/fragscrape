//! What the tests of the service's search and details are made of: the Jest tests' own
//! helpers (`tests/catalog/service.test.ts`), once, for the test files of `search`, `pages`,
//! `details`, `batch`, `lists` and `start`.
//!
//! A test runs on a thread of its own, so with a database, sources, a pause and a log of
//! its own: what the Jest tests cleared before each test is simply not there.

use std::cell::RefCell;
use std::collections::HashMap;
use std::future::Future;
use std::rc::Rc;

use futures::FutureExt;
use futures::future::{LocalBoxFuture, Shared};

use serde_json::{Value, json};
use unicode_normalization::UnicodeNormalization;
use url::Url;

use super::{second_detail_stand_in, similar_stand_in, stored_perfume_stand_in};
use crate::catalog::catalog::{self, CatalogRow};
pub(in crate::catalog::service) use crate::catalog::index_stage_test::{rows, value};
use crate::catalog::source::ListingItem;
use crate::catalog::upstream::{PageRequest, PageResponse, transport};
use crate::catalog::{index_stage_test, second};
use crate::database::{Db, StoredPerfume};
use crate::errors::Result;
use crate::types::{Gender, Perfume};
use crate::{clock, rt};

pub(in crate::catalog::service) const BASE: &str = "https://h";
pub(in crate::catalog::service) const DAY: i64 = 86_400;

/// A database in memory with the catalog's tables, no pause between requests, and what is
/// logged kept. The store answers for itself: nothing stands in for it.
pub(in crate::catalog::service) fn set_up() -> Rc<Db> {
    index_stage_test::set_up()
}

/// [`set_up`], with the Jest file's mock of the database: every perfume page counts as
/// stored, fresh and empty (`getPerfumeByUrlAnyAge: () => ({ ageSeconds: 0, perfume: {} })`),
/// so that a match starts no background refresh by that alone. What a reading saves is
/// in the `perfumes` table ([`saved`]).
pub(in crate::catalog::service) fn set_up_as_jest() -> Rc<Db> {
    let db = set_up();
    stored_perfume_stand_in(|_| Some(StoredPerfume { perfume: Perfume::default(), age_seconds: 0.0 }));
    db
}

/// `jest.spyOn(secondSource, 'detailFor').mockResolvedValue(null)`
pub(in crate::catalog::service) fn no_second_details() {
    second_detail_stand_in(|_, _| Ok(None));
}

/// `jest.spyOn(catalog, 'getSimilar').mockReturnValue([])`: no background work after a match.
pub(in crate::catalog::service) fn no_similar_perfumes() {
    similar_stand_in(|_| Some(Vec::new()));
}

/// The detail records the service stored (`saved`), oldest first.
pub(in crate::catalog::service) fn saved(db: &Db) -> Vec<Value> {
    rows(db, "SELECT * FROM perfumes ORDER BY rowid").as_array().unwrap().clone()
}

/// `count` requests to a source, made `ago` seconds ago.
pub(in crate::catalog::service) fn spend(db: &Db, source: &str, count: usize, ago: i64) {
    for _ in 0..count {
        db.run("INSERT INTO upstream_requests (source, at) VALUES (?, ?)", (source, clock::now_seconds() - ago)).unwrap();
    }
}

pub(in crate::catalog::service) fn answered(status: u16, body: impl Into<String>) -> Result<PageResponse> {
    Ok(PageResponse { status, body: body.into(), redirect: String::new() })
}

pub(in crate::catalog::service) fn row(id: i64) -> CatalogRow {
    catalog::get_by_id(id).unwrap().unwrap()
}

/// The entries of this name, oldest first.
pub(in crate::catalog::service) fn named(db: &Db, name: &str) -> Vec<Value> {
    let all = rows(db, "SELECT id, name, brand, path FROM catalog ORDER BY id");
    all.as_array().unwrap().iter().filter(|row| row["name"] == name).cloned().collect()
}

/// What a test says of an entry it puts in the catalog beyond its page, name and house.
#[derive(Default, Clone, Copy)]
pub(in crate::catalog::service) struct More<'a> {
    pub variant: Option<&'a str>,
    pub year: Option<i64>,
    pub votes: Option<i64>,
}

/// An entry the catalog holds (`held` of the Jest tests): ten votes unless `more` says.
pub(in crate::catalog::service) fn held(path: &str, name: &str, brand: &str, more: More<'_>) -> i64 {
    catalog::upsert_item(&ListingItem {
        path: Some(path.to_owned()),
        name: name.to_owned(),
        brand: brand.to_owned(),
        variant: more.variant.map(str::to_owned),
        year: more.year,
        votes: Some(more.votes.unwrap_or(10)),
        ..ListingItem::default()
    })
    .unwrap()
}

/// A text as base64, with its padding.
pub(in crate::catalog::service) fn base64(text: &str) -> String {
    const LETTERS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for group in text.as_bytes().chunks(3) {
        let bits = group.iter().fold(0u32, |bits, byte| bits << 8 | u32::from(*byte)) << (8 * (3 - group.len()));
        for place in 0..4 {
            out.push(if place <= group.len() { char::from(LETTERS[(bits >> (18 - 6 * place) & 63) as usize]) } else { '=' });
        }
    }
    out
}

/// A key of the name search good for twenty days, as its page carries one.
pub(in crate::catalog::service) fn search_key(seed: char) -> String {
    base64(&format!("{}validUntil={}", seed.to_string().repeat(64), clock::now_seconds() + 20 * DAY))
}

/// The name search's page with a key.
pub(in crate::catalog::service) fn search_page() -> String {
    format!("<script>let toAbby = \"{}\"; window.fragranticaRuntime = {{\"algoliaAppId\":\"FGVI612DFZ\"}};</script>", search_key('k'))
}

/// `text.normalize('NFKD').replace(/[^A-Za-z0-9]+/g, '-').replace(/^-|-$/g, '')`
pub(in crate::catalog::service) fn slug_of(text: &str) -> String {
    let mut slug = String::new();
    for c in text.nfkd() {
        if c.is_ascii_alphanumeric() {
            slug.push(c);
        } else if !slug.ends_with('-') {
            slug.push('-');
        }
    }
    let slug = slug.strip_prefix('-').unwrap_or(&slug);
    slug.strip_suffix('-').unwrap_or(slug).to_owned()
}

/// The address of a photo as the first source names photos.
fn photo(name: &str, brand: &str, media: &str) -> String {
    format!("https://media.parfumo.com/perfumes/{}/{media}_{}_1200.jpg", &media[..2], slug_of(&format!("{name} {brand}")).to_lowercase())
}

/// A result card of the first source, with the photo named as that source names photos.
pub(in crate::catalog::service) fn card(path: &str, name: &str, brand: &str, media: &str) -> String {
    card_of(path, name, brand, media, 2022, "")
}

pub(in crate::catalog::service) fn card_of(path: &str, name: &str, brand: &str, media: &str, year: i64, variant: &str) -> String {
    let label = if variant.is_empty() { String::new() } else { format!(" <span class=\"label_a\">{variant}</span>") };
    let house = path.split('/').next().unwrap();
    format!(
        r#"<div class="pgrid"><div class="col">
    <div class="image"><a href="https://www.parfumo.com/Perfumes/{path}"><img src="{}" alt=""></a></div>
    <div class="name"><a href="https://www.parfumo.com/Perfumes/{path}">{name}{label}</a>
      <span class="brand"> - <a href="https://www.parfumo.com/Perfumes/{house}">{brand}</a> <span class="release_year"><a>({year})</a></span></span></div>
    <div class="av av_scent"> 7.8<span class="tv"><i class="fa fa-user"></i> 48</span></div></div></div>"#,
        photo(name, brand, media)
    )
}

/// A perfume's page at the first source, with its own photo.
pub(in crate::catalog::service) fn perfume_page(name: &str, brand: &str, media: &str) -> String {
    format!(
        r#"<html><head><title>{name} by {brand}</title></head><body><div itemscope itemtype="https://schema.org/Product">
    <h1 class="p_name_h1" itemprop="name">{name} <span itemprop="brand"><span itemprop="name">{brand}</span></span></h1>
    <a class="p_img"><img class="p-main-img" itemprop="image" src="{}?width=720&aspect_ratio=1:1"></a>
    </div></body></html>"#,
        photo(name, brand, media)
    )
}

/// An answer of the name search, as the index gives it.
pub(in crate::catalog::service) fn hit(id: i64, naslov: &str, dizajner: &str, godina: Option<i64>) -> Value {
    let mut hit = json!({ "naslov": naslov, "dizajner": dizajner });
    if let Some(godina) = godina {
        hit["godina"] = json!(godina);
    }
    hit["id"] = json!(id);
    hit["slug"] = json!(format!("{}/{}", slug_of(dizajner), slug_of(naslov)));
    hit["spol"] = json!("unisex");
    hit
}

/// What was asked of the sources: the first source's searched phrases, houses' pages
/// (`house:..`) and perfume pages (`page:..`), and the name search's questions.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(in crate::catalog::service) struct Asked {
    pub first: Vec<String>,
    pub search: Vec<String>,
}

/// The two sources as the tests of "perfumes found through the second source's search"
/// stand them in (its `beforeEach`).
pub(in crate::catalog::service) struct Sources {
    pub db: Rc<Db>,
    /// What the first source shows: for a searched phrase, on a house's own page, and as a perfume's page
    pub listings: Rc<RefCell<HashMap<String, String>>>,
    pub houses: Rc<RefCell<HashMap<String, String>>>,
    pub pages: Rc<RefCell<HashMap<String, String>>>,
    /// What the name search answers for a text
    pub hits: Rc<RefCell<HashMap<String, Vec<Value>>>>,
    pub asked: Rc<RefCell<Asked>>,
}

impl Sources {
    pub fn lists(&self, phrase: &str, html: String) {
        self.listings.borrow_mut().insert(phrase.to_owned(), html);
    }

    pub fn house(&self, house: &str, html: String) {
        self.houses.borrow_mut().insert(house.to_owned(), html);
    }

    pub fn page(&self, path: &str, html: String) {
        self.pages.borrow_mut().insert(path.to_owned(), html);
    }

    pub fn answers(&self, text: &str, hits: Vec<Value>) {
        self.hits.borrow_mut().insert(text.to_owned(), hits);
    }

    pub fn asked(&self) -> Asked {
        self.asked.borrow().clone()
    }

    pub fn forget_asked(&self) {
        *self.asked.borrow_mut() = Asked::default();
    }
}

fn asked(first: &[&str], search: &[&str]) -> Asked {
    Asked { first: first.iter().map(|&s| s.to_owned()).collect(), search: search.iter().map(|&s| s.to_owned()).collect() }
}

impl Asked {
    pub fn of(first: &[&str], search: &[&str]) -> Self {
        asked(first, search)
    }
}

/// What every test of "perfumes found through the second source's search" starts from: the
/// Jest file's database, no similar perfumes and no second-source details unless a test
/// says, and both sources answering from what the test put there.
pub(in crate::catalog::service) fn sources() -> Sources {
    let db = set_up_as_jest();
    // No background work after a match: these tests count requests
    no_similar_perfumes();
    no_second_details();
    let sources = Sources { db, listings: Rc::default(), houses: Rc::default(), pages: Rc::default(), hits: Rc::default(), asked: Rc::default() };
    let (listings, houses, pages, hits, asked) =
        (sources.listings.clone(), sources.houses.clone(), sources.pages.clone(), sources.hits.clone(), sources.asked.clone());
    let search_page = search_page();
    transport::stand_in(move |url: String, request: PageRequest| {
        let at = Url::parse(&url).unwrap();
        let host = at.host_str().unwrap_or_default();
        let phrase = at.query_pairs().find(|(name, _)| name == "filter").map(|(_, phrase)| phrase.into_owned());
        let mut parts = at.path().strip_prefix("/Perfumes/").map(|rest| rest.split('/').collect::<Vec<&str>>()).unwrap_or_default();
        parts.retain(|part| !part.is_empty());
        let res = if host.ends_with("algolia.net") {
            let question: Value = serde_json::from_str(request.body.as_deref().unwrap()).unwrap();
            let query = question["requests"][0]["query"].as_str().unwrap().to_owned();
            let found = hits.borrow().get(&query).cloned().unwrap_or_default();
            asked.borrow_mut().search.push(query);
            answered(200, json!({ "results": [{ "hits": found }] }).to_string())
        } else if host == "www.fragrantica.com" {
            answered(200, search_page.clone())
        } else if let Some(phrase) = phrase {
            let listing = listings.borrow().get(&phrase).cloned().unwrap_or_else(|| "<html></html>".to_owned());
            asked.borrow_mut().first.push(phrase);
            answered(200, listing)
        } else if let [house] = parts[..] {
            asked.borrow_mut().first.push(format!("house:{house}"));
            answered(200, houses.borrow().get(house).cloned().unwrap_or_else(|| "<html></html>".to_owned()))
        } else if let [house, perfume] = parts[..] {
            let path = format!("{house}/{perfume}");
            asked.borrow_mut().first.push(format!("page:{path}"));
            match pages.borrow().get(&path) {
                Some(body) => answered(200, body.clone()),
                None => answered(404, ""),
            }
        } else {
            answered(404, "")
        };
        async move { res }
    });
    sources
}

/// From now on the first source answers every request with what `answer` gives for its
/// address. The addresses asked, in order.
pub(in crate::catalog::service) fn serves(answer: impl Fn(&str) -> PageResponse + 'static) -> Rc<RefCell<Vec<String>>> {
    let calls = Rc::new(RefCell::new(Vec::new()));
    let seen = calls.clone();
    transport::stand_in(move |url, _| {
        seen.borrow_mut().push(url.clone());
        let res = answer(&url);
        async move { Ok(res) }
    });
    calls
}

pub(in crate::catalog::service) fn page_response(status: u16, body: impl Into<String>) -> PageResponse {
    PageResponse { status, body: body.into(), redirect: String::new() }
}

/// An entry with a page and a photo of its own at the first source, of the house Creed
/// (`entry(name, key)` of the Jest tests): entries are found again by the key in the
/// photo's file name.
pub(in crate::catalog::service) fn creed(name: &str, key: &str) -> i64 {
    catalog::upsert_item(&ListingItem {
        path: Some(format!("Creed/{name}")),
        media_key: Some(key.to_owned()),
        image: Some(format!("perfumes/{}/{key}_{}-creed_1200.jpg", &key[..2], name.to_lowercase())),
        name: name.to_owned(),
        brand: "Creed".to_owned(),
        year: Some(2010),
        gender: Some(Gender::Male),
        rating: Some(8.4),
        votes: Some(8903),
        ..ListingItem::default()
    })
    .unwrap()
}

/// The page of a perfume of the house Creed with this photo (`perfumes/{photo}`).
pub(in crate::catalog::service) fn creed_page_with(name: &str, photo: &str) -> String {
    format!(
        r#"<html><head><title>{name} by Creed</title></head><body><div itemscope itemtype="https://schema.org/Product">
    <h1 class="p_name_h1" itemprop="name">{name} <span itemprop="brand"><span itemprop="name">Creed</span></span></h1>
    <a class="p_img"><img class="p-main-img" itemprop="image" src="https://media.parfumo.com/perfumes/{photo}?width=720&aspect_ratio=1:1"></a>
    </div></body></html>"#
    )
}

/// The page of a perfume of the house Creed with its own photo (`page(name, key)`).
pub(in crate::catalog::service) fn creed_page(name: &str, key: &str) -> String {
    creed_page_with(name, &format!("{}/{key}_{}-creed_1200.jpg", &key[..2], name.to_lowercase()))
}

/// Whether the second source's link of an entry is to this page.
pub(in crate::catalog::service) fn linked_to(id: i64) -> Option<(i64, String)> {
    second::linked(id).unwrap().into_link().map(|link| (link.sid, link.path))
}

/// Something a test opens later: whoever waits at it goes on once it is open.
#[derive(Clone)]
pub(in crate::catalog::service) struct Gate {
    open: Rc<RefCell<Option<rt::Resolve<()>>>>,
    passed: Shared<LocalBoxFuture<'static, ()>>,
}

impl Gate {
    pub fn new() -> Self {
        let (open, passed) = rt::deferred();
        Self { open: Rc::new(RefCell::new(Some(open))), passed: passed.boxed_local().shared() }
    }

    pub fn open(&self) {
        if let Some(open) = self.open.take() {
            open.resolve(());
        }
    }

    pub fn passed(&self) -> impl Future<Output = ()> + use<> {
        self.passed.clone()
    }
}

/// From now on the first source answers every request with what `answer` gives for its
/// address, when that is ready. The addresses asked, in order.
pub(in crate::catalog::service) fn asks<F: Future<Output = PageResponse> + 'static>(answer: impl Fn(String) -> F + 'static) -> Rc<RefCell<Vec<String>>> {
    let calls = Rc::new(RefCell::new(Vec::new()));
    let seen = calls.clone();
    transport::stand_in(move |url, _| {
        seen.borrow_mut().push(url.clone());
        let answering = answer(url);
        async move { Ok(answering.await) }
    });
    calls
}

/// How many of the addresses asked are of the page of this perfume of the house Creed.
pub(in crate::catalog::service) fn pages_of(asked: &RefCell<Vec<String>>, name: &str) -> usize {
    asked.borrow().iter().filter(|url| url.contains(&format!("Creed/{name}"))).count()
}
