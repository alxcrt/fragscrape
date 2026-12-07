//! The first data source: how it is asked, and what its listings and pages say (source.ts).
//!
//! The ways to the source (this server's own, and one through a proxy for every other
//! market that has one) are made on first use, from the configuration in force then
//! ([`config::get`]), and are this thread's from then on.

use std::cell::OnceCell;
use std::collections::HashSet;
use std::sync::LazyLock;

use futures::FutureExt;
use futures::future::LocalBoxFuture;
use regex::Regex;
use serde::{Deserialize, Serialize};

use crate::catalog::markets::Market;
use crate::catalog::names::{Named, same_brand};
use crate::catalog::upstream::{Asker, Upstream, UpstreamOptions, Urgency, origin_of};
use crate::errors::{Error, Result};
use crate::html::{Document, selector};
use crate::types::Gender;
use crate::{config, js};

/// A perfume as listed on search, brand, ranking or "similar" cards.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ListingItem {
    pub path: Option<String>,
    pub media_key: Option<String>,
    pub image: Option<String>,
    pub name: String,
    pub brand: String,
    pub variant: Option<String>,
    pub year: Option<i64>,
    pub gender: Option<Gender>,
    pub rating: Option<f64>,
    pub votes: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub similarity: Option<f64>,
}

impl Named for ListingItem {
    fn name(&self) -> &str {
        &self.name
    }

    fn variant(&self) -> Option<&str> {
        self.variant.as_deref()
    }

    fn year(&self) -> Option<i64> {
        self.year
    }

    fn gender(&self) -> Option<&str> {
        self.gender.map(Gender::as_str)
    }
}

const MEDIA_HOST: &str = "https://media.parfumo.com/";

const MINUTE: i64 = 60;
const HOUR: i64 = 60 * MINUTE;
const MINUTE_MS: i64 = 60 * 1000;
const HOUR_MS: i64 = 60 * MINUTE_MS;

/// The ways to the source, and the market this server stands in.
struct Ways {
    own: Upstream,
    abroad: Vec<(Market, Upstream)>,
    home: Market,
}

impl Ways {
    fn from(config: &config::Config) -> Self {
        // (The configuration is refused at the start when this is no address)
        let origin = origin_of(&config.scraper_base_url).expect("the first source's address was checked when the configuration was read");
        // Requests to the first source. 61 lookups within one minute (one scanned shelf) got the
        // server's address challenged on every request, while 117 in an hour, spread out, was
        // fine. So the hourly cap stays near that known-good rate, no minute carries more than a
        // fifth of the burst that failed, and requests are at least 1.5 s apart. The smaller
        // share is for work nobody waits on, and for lookups while typing (frequent, and the
        // catalog usually answers anyway), so opening a perfume is never starved.
        let own = Upstream::new(
            "first",
            origin.clone(),
            UpstreamOptions::new(vec![(MINUTE, 12, 6), (10 * MINUTE, 45, 20), (HOUR, 140, 70)], 1500, 30 * MINUTE_MS, 6 * HOUR_MS),
        );
        // The same source asked from another country, through a proxy there (OFFERS_EU_PROXY,
        // OFFERS_US_PROXY): its offers pages then list that country's shops (markets.rs). The
        // proxy only carries the connection; the request is this server's own curl, as accepted
        // by the source.
        //
        // Such requests leave from one address, most likely a datacenter's, so the pace is kept
        // far below what got a single address marked (about 230 pages in under three hours, see
        // service.rs): at most 60 an hour and 300 a day, at least 2.5 s apart. Each way has its
        // own budget and its own pause, so a refusal there stops neither this server's own
        // requests nor the answers: prices are then given from another market.
        let abroad = config
            .offers
            .proxies
            .iter()
            .map(|(market, proxy)| {
                let options =
                    UpstreamOptions::new(vec![(MINUTE, 4, 3), (10 * MINUTE, 20, 15), (HOUR, 60, 45), (24 * HOUR, 300, 250)], 2500, HOUR_MS, 12 * HOUR_MS);
                (*market, Upstream::new(format!("first-{market}"), origin.clone(), options.proxy(proxy.clone())))
            })
            .collect();
        Self { own, abroad, home: config.offers.home_market }
    }
}

thread_local! {
    static WAYS: OnceCell<Ways> = const { OnceCell::new() };
}

fn ways<T>(read: impl FnOnce(&Ways) -> T) -> T {
    WAYS.with(|ways| read(ways.get_or_init(|| Ways::from(&config::get()))))
}

/// This server's own way to the first source (`upstream` in the TypeScript): its pace, and
/// the line its requests are made in. Clones are the same source.
pub fn upstream() -> Upstream {
    ways(|ways| ways.own.clone())
}

/// The market this server sees by itself, where it stands (`HOME_MARKET`)
pub fn home_market() -> Market {
    ways(|ways| ways.home)
}

/// The way a market's offers pages are asked: this server's own for its home market, a proxy's for another; `None` when there is none
pub fn route_to(market: Market) -> Option<Upstream> {
    ways(|ways| if market == ways.home { Some(ways.own.clone()) } else { ways.abroad.iter().find(|(abroad, _)| *abroad == market).map(|(_, way)| way.clone()) })
}

/// Fetch a page as HTML ("" when it does not exist). Fails as source-busy when the
/// source cannot be asked now, and with a failure of its own when the page is not what was
/// asked for (`needs` is text every such page contains). No headless browser: it was a
/// request outside the pace limit, and it never got past a refusal anyway. `from` is the way
/// the request takes: this server's own (`None`), or one through another country ([`route_to`]).
///
/// The request takes its place in the source's line when this is called, not when the
/// answer is first waited for.
pub fn fetch_html(url: &str, needs: Option<&str>, asker: impl Into<Asker>, from: Option<&Upstream>) -> LocalBoxFuture<'static, Result<String>> {
    let page = match from {
        Some(way) => way.page(url, asker, |_| true, None),
        None => upstream().page(url, asker, |_| true, None),
    };
    let needs = needs.filter(|needs| !needs.is_empty()).map(str::to_owned);
    let url = url.to_owned();
    async move {
        let res = page.await?;
        if res.status == 404 {
            return Ok(String::new());
        }
        if res.status != 200 {
            return Err(Error::new(format!("HTTP {}", res.status)));
        }
        if let Some(needs) = needs
            && !res.body.contains(&needs)
        {
            return Err(Error::new(format!("unexpected page (no {needs}) at {url}")));
        }
        Ok(res.body)
    }
    .boxed_local()
}

fn pattern(source: &str) -> Regex {
    Regex::new(&source.replace("{S}", js::SPACE)).expect("a pattern")
}

/// A pattern in which `{S}` stands for the body of JavaScript's `\s` class.
macro_rules! pattern {
    ($name:ident, $source:expr) => {
        static $name: LazyLock<Regex> = LazyLock::new(|| pattern($source));
    };
}

/// Stable identity of a perfume from its image file name, e.g. "66dd48".
pub fn media_key_from_src(src: Option<&str>) -> Option<String> {
    let bytes = src?.as_bytes();
    let needle = b"/perfumes/";
    let mut pos = 0;
    while pos + needle.len() + 10 <= bytes.len() {
        if bytes[pos] == b'/' && bytes[pos..pos + needle.len()].eq_ignore_ascii_case(needle) {
            let p = pos + needle.len();
            if bytes[p].is_ascii_hexdigit()
                && bytes[p + 1].is_ascii_hexdigit()
                && bytes[p + 2] == b'/'
                && bytes[p + 3..p + 9].iter().all(u8::is_ascii_hexdigit)
                && matches!(bytes[p + 9], b'-' | b'_')
            {
                let mut key = String::with_capacity(6);
                for &b in &bytes[p + 3..p + 9] {
                    key.push(b.to_ascii_lowercase() as char);
                }
                return Some(key);
            }
        }
        pos += 1;
    }
    None
}

/// Image path without host or resize query, for the image proxy.
pub fn image_path_from_src(src: Option<&str>) -> Option<&str> {
    let path = src?.strip_prefix(MEDIA_HOST)?;
    // Without a query the whole of it
    path.split('?').next()
}

/// The address a photo is asked at, in a square of `width` pixels.
pub fn image_url(path: &str, width: u32) -> String {
    format!("{MEDIA_HOST}{path}?width={width}&aspect_ratio=1:1")
}

/// Path after /Perfumes/, e.g. "Creed/aventus".
pub fn path_from_href(href: Option<&str>) -> Option<&str> {
    let href = href?;
    let prefix = "/Perfumes/";
    let mut from = 0;
    while let Some(found) = href[from..].find(prefix) {
        let start = from + found + prefix.len();
        let bytes = href.as_bytes();
        let mut i = start;
        while i < bytes.len() && !matches!(bytes[i], b'/' | b'?' | b'#') {
            i += 1;
        }
        if i > start && bytes.get(i) == Some(&b'/') {
            let seg2 = i + 1;
            let mut j = seg2;
            while j < bytes.len() && !matches!(bytes[j], b'/' | b'?' | b'#') {
                j += 1;
            }
            if j > seg2 {
                return Some(&href[start..j]);
            }
        }
        from = from + found + 1;
    }
    None
}

/// The address of a perfume's page.
pub fn perfume_url(path: &str) -> String {
    format!("{}/Perfumes/{path}", config::get().scraper_base_url)
}

/// The number in a text: its digits and dots, read as far as they are a number ("8.4",
/// "(2010)", " 8,900"); `None` when they are none.
fn number(text: &str) -> Option<f64> {
    if text.is_empty() {
        return None;
    }
    let mut buf = [0u8; 64];
    let mut len = 0;
    let mut overflow: Option<String> = None;
    for b in text.bytes() {
        if b.is_ascii_digit() || b == b'.' {
            if let Some(s) = overflow.as_mut() {
                s.push(b as char);
            } else if len < buf.len() {
                buf[len] = b;
                len += 1;
            } else {
                let mut s = String::with_capacity(text.len());
                s.push_str(std::str::from_utf8(&buf[..len]).unwrap_or_default());
                s.push(b as char);
                overflow = Some(s);
            }
        }
    }
    let kept = match overflow.as_deref() {
        Some(s) => s,
        None => std::str::from_utf8(&buf[..len]).unwrap_or_default(),
    };
    Some(js::parse_float(kept)).filter(|n| n.is_finite())
}

/// A year or a count as a listing keeps it: the whole number in what the card says.
/// (JavaScript kept a fraction when a card wrote a dot between digits; a row it stored so is
/// read back as its whole part too, see catalog.rs.)
fn whole(number: Option<f64>) -> Option<i64> {
    number.map(|n| n as i64)
}

pattern!(TITLED, r"^[{S}]*([^\n\r\u{2028}\u{2029}]+?)[{S}]+»");

/// Whether `haystack` contains ASCII `needle` followed by an ASCII word boundary (`(?-u:\b)`).
fn has_word_end(haystack: &str, needle: &str) -> bool {
    let bytes = haystack.as_bytes();
    let mut from = 0;
    while let Some(found) = haystack[from..].find(needle) {
        let after = from + found + needle.len();
        if bytes.get(after).is_none_or(|b| !b.is_ascii_alphanumeric() && *b != b'_') {
            return true;
        }
        from = from + found + 1;
    }
    false
}

/// The house of the cards being read, as the address of their pages writes it.
struct House<'a> {
    /// As it stands in the address ("maison-tahite", "Paco_Rabanne")
    slug: &'a str,
    /// The same, its escapes read
    in_path: String,
    /// Whether it is the house the page's title names; asked once
    titled: Option<bool>,
}

/// Parse the result cards on search, brand and ranking pages.
///
/// Fails, as `decodeURIComponent` throws, on a card whose address has a broken `%` escape
/// in its house.
pub fn parse_listing(html: &str) -> Result<Vec<ListingItem>> {
    let doc = Document::parse(html);
    // On a house's own page the cards do not repeat its name; the page's title has it
    // ("Maison Tahité » Fragrances, Reviews and Information")
    let title = doc.select_first(selector!("title")).text();
    let titled = TITLED.captures(&title).and_then(|found| found.get(1)).map(|found| found.as_str());
    let mut items: Vec<ListingItem> = Vec::new();
    let mut seen: HashSet<&str> = HashSet::new();
    // The cards of a page are mostly of one house: what was found out about it is kept
    let mut house: Option<House<'_>> = None;
    for el in doc.select(selector!(".pgrid .col, .pgrid-small .col")).iter() {
        let link = el.find_first(selector!(".name > a[href*=\"/Perfumes/\"]"));
        let Some(path) = path_from_href(link.attr("href")) else { continue };
        if !seen.insert(path) {
            continue;
        }
        let variant = link.find(selector!(".label_a")).text();
        let variant = js::trim(&variant);
        let name = link.text_without(selector!("span"));
        let name = js::trim(&name);
        // Brand pages omit the brand link on each card: the house as the page's title writes it,
        // if that is the house in the link's path; else read from the path ("Paco_Rabanne").
        // A path alone does not give the name: "maison-tahite" is the address of Maison Tahité
        let slug = path.split('/').next().unwrap_or_default();
        if house.as_ref().is_none_or(|house| house.slug != slug) {
            let in_path = js::decode_uri_component(slug).ok_or_else(|| Error::new("URI malformed"))?;
            house = Some(House { slug, in_path, titled: None });
        }
        let house = house.as_mut().expect("the house was set just above");
        let linked = el.find_first(selector!(".brand a[href*=\"/Perfumes/\"]")).text();
        let linked = js::trim(&linked);
        let brand = if !linked.is_empty() {
            linked.to_owned()
        } else {
            match titled {
                Some(titled) if *house.titled.get_or_insert_with(|| same_brand(titled, &house.in_path.replace(['_', '-'], " "))) => titled.to_owned(),
                _ => house.in_path.replace('_', " "),
            }
        };
        if name.is_empty() || brand.is_empty() {
            continue;
        }
        let src = el.find_first(selector!(".image img")).attr("src");
        let icons = el.find(selector!(".name i.fa"));
        let mut both = false;
        let mut male = false;
        let mut female = false;
        for i in icons.iter() {
            let cls = i.attr("class").unwrap_or_default();
            if cls.contains("fa-venus-mars") || cls.contains("fa-transgender") {
                both = true;
                break;
            }
            if !male && has_word_end(cls, "fa-mars") {
                male = true;
            }
            if !female && has_word_end(cls, "fa-venus") {
                female = true;
            }
        }
        let gender = if both || (male && female) {
            Some(Gender::Unisex)
        } else if male {
            Some(Gender::Male)
        } else if female {
            Some(Gender::Female)
        } else {
            None
        };
        let score = el.find_first(selector!(".av_scent"));
        items.push(ListingItem {
            path: Some(path.to_owned()),
            media_key: media_key_from_src(src),
            image: image_path_from_src(src).map(str::to_owned),
            name: name.to_owned(),
            brand,
            variant: Some(variant).filter(|variant| !variant.is_empty()).map(str::to_owned),
            year: whole(number(&el.find(selector!(".release_year")).text())),
            gender,
            rating: number(&score.text_without(selector!(".tv"))),
            votes: whole(number(&score.find(selector!(".tv")).text())),
            similarity: None,
        });
    }
    Ok(items)
}

pattern!(BRACKETS_AT_END, r"[{S}]*\([^)]*\)[{S}]*$");

/// Parse the "similar perfumes" strip of a detail page (cards have no links, only images).
pub fn parse_similar(html: &str) -> Vec<ListingItem> {
    parse_similar_doc(&Document::parse(html))
}

/// [`parse_similar`] on an already-parsed [`Document`].
pub fn parse_similar_doc(doc: &Document) -> Vec<ListingItem> {
    let mut items = Vec::new();
    for el in doc.select(selector!(".sim_item")).iter() {
        let img = el.find_first(selector!("img"));
        let src = img.attr("src");
        let alt = img.attr("alt").unwrap_or_default();
        let Some(by) = alt.rfind(" by ") else { continue };
        let brand = js::trim(&alt[by + 4..]);
        let variant = el.find(selector!(".text-xs span")).text();
        let variant = js::trim(&variant);
        let label = el.find_first(selector!(".text-xs")).text_without(selector!("span"));
        let label = js::trim(&label);
        let from_alt = BRACKETS_AT_END.replace(&alt[..by], "");
        let name = if label.is_empty() { js::trim(&from_alt) } else { label };
        let pct = el.find_first(selector!("[data-percentage]")).attr("data-percentage").and_then(number);
        if name.is_empty() || brand.is_empty() {
            continue;
        }
        items.push(ListingItem {
            path: None,
            media_key: media_key_from_src(src),
            image: image_path_from_src(src).map(str::to_owned),
            name: name.to_owned(),
            brand: brand.to_owned(),
            variant: Some(variant).filter(|variant| !variant.is_empty()).map(str::to_owned),
            year: None,
            gender: None,
            rating: None,
            votes: None,
            similarity: pct.map(|pct| js::round(pct) / 100.0),
        });
    }
    items
}

/// The cards of a page that is being fetched.
fn listing(page: LocalBoxFuture<'static, Result<String>>) -> LocalBoxFuture<'static, Result<Vec<ListingItem>>> {
    async move { parse_listing(&page.await?) }.boxed_local()
}

/// The address the source is searched at.
fn search_url(query: &str) -> String {
    format!("{}/s_perfumes_x.php?in=1&order=&filter={}", config::get().scraper_base_url, js::encode_uri_component(query))
}

/// What the source's search lists for `query`. The request takes its place in the source's
/// line when this is called.
pub fn search_source(query: &str, asker: impl Into<Asker>) -> LocalBoxFuture<'static, Result<Vec<ListingItem>>> {
    listing(fetch_html(&search_url(query), None, asker, None))
}

/// The address of a page of a ranking.
fn ranking_url(category: &str, page: i64, production: &str, edition: &str) -> String {
    let mut params = String::from("in=1");
    let mut set = |name: &str| {
        params.push('&');
        params.push_str(name);
        params.push_str("=1");
    };
    set(match category {
        "mens" => "g_m",
        "womens" => "g_f",
        "unisex" => "g_u",
        // What JavaScript made of a category that is none (the API takes only the three)
        _ => "undefined",
    });
    match production {
        "in-production" => set("s_0"),
        "discontinued" => set("s_1"),
        _ => {}
    }
    match edition {
        "regular" => set("e_0"),
        "limited" => set("e_1"),
        "collectors" => set("e_2"),
        _ => {}
    }
    params.push_str("&o=nr_desc");
    if page > 1 {
        params.push_str(&format!("&current_page={page}"));
    }
    format!("{}/s_perfumes_x.php?{params}", config::get().scraper_base_url)
}

/// A page of the ranking of a `category` ("mens", "womens", "unisex"), of all perfumes or
/// only those of a `production` ("in-production", "discontinued") and an `edition`
/// ("regular", "limited", "collectors"); any other word (the TypeScript's default: "all")
/// leaves that out. The request takes its place in the source's line when this is called.
pub fn ranking_source(category: &str, page: i64, production: &str, edition: &str, urgency: Urgency) -> LocalBoxFuture<'static, Result<Vec<ListingItem>>> {
    listing(fetch_html(&ranking_url(category, page, production, edition), None, urgency, None))
}

pattern!(SLUG, r"^[^/?#{S}]+$");
pattern!(SPACES, r"[{S}]+");

/// The address of a page of a house's perfumes.
fn brand_url(brand: &str, page: i64, slug: Option<&str>) -> String {
    let base = &config::get().scraper_base_url;
    match slug.filter(|slug| SLUG.is_match(slug)) {
        Some(slug) => format!("{base}/Perfumes/{slug}?page={page}"),
        None => format!("{base}/Perfumes/{}?page={page}", js::encode_uri_component(&SPACES.replace_all(js::trim(brand), "_"))),
    }
}

/// A house's perfumes. `slug` is the house's part of its page address, when known; else it is made from the name.
/// The request takes its place in the source's line when this is called.
pub fn brand_source(brand: &str, page: i64, asker: impl Into<Asker>, slug: Option<&str>) -> LocalBoxFuture<'static, Result<Vec<ListingItem>>> {
    listing(fetch_html(&brand_url(brand, page, slug), None, asker, None))
}

pattern!(GTIN13, r#"itemprop="gtin13"[{S}]+content="([0-9]{13})""#);

/// The barcode a perfume page gives (an EAN-13, the number on the box of one of its sizes);
/// `None` when there is none or its check digit is wrong.
pub fn parse_barcode(html: &str) -> Option<&str> {
    let code = GTIN13.captures(html)?.get(1)?.as_str();
    let digits = code.as_bytes();
    let sum: u32 = digits[..12].iter().enumerate().map(|(i, digit)| u32::from(digit - b'0') * if i % 2 == 1 { 3 } else { 1 }).sum();
    ((10 - sum % 10) % 10 == u32::from(digits[12] - b'0')).then_some(code)
}

/// What [`parse_detail_extras`] reads off a detail page.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct DetailExtras {
    /// The perfumers' names, each once, with ", " between them
    #[serde(skip_serializing_if = "Option::is_none")]
    pub perfumer: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

pattern!(PERFUMER_HEADING, r"^[{S}]*(?i-u:perfumers?)[{S}]*$");

/// Perfumer names and the short description from a detail page.
pub fn parse_detail_extras(html: &str) -> DetailExtras {
    parse_detail_extras_doc(&Document::parse(html))
}

/// [`parse_detail_extras`] on an already-parsed [`Document`].
pub fn parse_detail_extras_doc(doc: &Document) -> DetailExtras {
    let heading = doc.select(selector!("h2")).iter().find(|h2| PERFUMER_HEADING.is_match(h2.text()));
    let mut names: Vec<&str> = Vec::new();
    if let Some(list) = heading.and_then(|heading| heading.next()) {
        for a in list.find(selector!("a[href*=\"/Perfumers/\"]")).iter() {
            let name = js::trim(a.text());
            if !name.is_empty() && !names.contains(&name) {
                names.push(name);
            }
        }
    }
    let description = doc.select_first(selector!("[itemprop=\"description\"]")).text_without(selector!("span, script, style"));
    let description = js::collapse_spaces(&description);
    let description = js::trim(&description);
    DetailExtras { perfumer: (!names.is_empty()).then(|| names.join(", ")), description: (!description.is_empty()).then(|| description.to_owned()) }
}

#[cfg(test)]
#[path = "source_test.rs"]
mod tests;
