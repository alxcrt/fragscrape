//! Timings of the html part, comparable with tools/bench/html.cjs (the TypeScript on the same inputs).
//!
//! ```sh
//! cargo bench --bench html
//! ```
//!
//! Before the timings, one line for each input: its size and what was read from it.
//! tools/bench/html.cjs prints the same lines, which is how the two are known to do the
//! same work on the same bytes.
//!
//! The inputs are built here and there by the same rule from the same files: the corpus's
//! full perfume page with 180 reviews before its `</main>`, a house's listing of 1500
//! cards, a page of the second source with 5000 perfumes (benches/html/*.html, "{n}"
//! replaced by the number of the copy).

use std::hint::black_box;
use std::path::Path;

use criterion::{Criterion, criterion_group, criterion_main};
use fragscrape::config::{self, Config};
use fragscrape::html::{Document, open_tags, selector};
use fragscrape::js;
use fragscrape::scrapers::html_extractor::extract_all_ratings;
use fragscrape::scrapers::parfumo_scraper::parse_details_html;

const PERFUME_URL: &str = "https://www.parfumo.com/Perfumes/Dior/Sauvage_Eau_de_Parfum_2018";

fn file(path: &str) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(path);
    std::fs::read_to_string(&path).unwrap_or_else(|err| panic!("{}: {err}", path.display()))
}

/// `count` copies of a block of benches/html/, "{n}" replaced by the number of the copy.
fn copies(name: &str, count: usize) -> String {
    let block = file(&format!("benches/html/{name}.html"));
    (0..count).map(|n| block.replace("{n}", &n.to_string())).collect()
}

fn perfume_page() -> String {
    let reviews = format!("<section class=\"reviews\">{}</section>\n</main>", copies("review", 180));
    file("tests/golden/scrapers/pages/full-men-pyramid.html").replacen("</main>", &reviews, 1)
}

fn listing() -> String {
    let cards = copies("card", 1500);
    format!(
        "<!DOCTYPE html><html><head><title>Maison Lagune » Fragrances, Reviews and Information</title></head><body><div class=\"pgrid\">{cards}</div></body></html>"
    )
}

fn designer() -> String {
    let cells = copies("designer", 5000);
    format!("<!DOCTYPE html><html><head><title>Dior perfumes and colognes</title></head><body><div class=\"grid-x\">{cells}</div></body></html>")
}

/// The cards of a listing, read with what stands for the cheerio calls src/catalog/source.ts
/// makes: how many, and how long all that was read of them is (as `len` measures).
fn read_listing(doc: &Document, len: impl Fn(&str) -> usize) -> (usize, usize) {
    let (mut cards, mut read) = (0, 0);
    for card in &doc.select(selector!(".pgrid .col, .pgrid-small .col")) {
        let link = card.find_first(selector!(".name > a[href*=\"/Perfumes/\"]"));
        let Some(href) = link.attr("href") else { continue };
        let variant = link.find(selector!(".label_a")).text();
        let name = link.text_without(selector!("span"));
        let brand = card.find_first(selector!(".brand a[href*=\"/Perfumes/\"]")).text();
        let src = card.find(selector!(".image img")).attr("src").unwrap_or("");
        let icons = card.find(selector!(".name i.fa")).iter().map(|icon| icon.attr("class").unwrap_or("")).collect::<Vec<_>>().join(" ");
        let score = card.find_first(selector!(".av_scent"));
        let votes = score.find(selector!(".tv")).text();
        let rating = score.text_without(selector!(".tv"));
        let year = card.find(selector!(".release_year")).text();
        cards += 1;
        read += len(href)
            + len(js::trim(&variant))
            + len(js::trim(&name))
            + len(js::trim(&brand))
            + len(src)
            + len(&icons)
            + len(&votes)
            + len(&rating)
            + len(&year);
    }
    (cards, read)
}

/// The links to perfumes of a page of the second source, read as src/catalog/second.ts
/// reads them.
fn read_designer(html: &str, len: impl Fn(&str) -> usize) -> (usize, usize) {
    let (mut links, mut read) = (0, 0);
    open_tags(html, |tag| {
        if tag.is("a")
            && let Some(title) = tag.attr("title")
            && let Some(href) = tag.attr("href")
            && href.starts_with("/perfume/")
        {
            links += 1;
            read += len(&title) + len(&href);
        }
    });
    (links, read)
}

fn html(c: &mut Criterion) {
    config::set(Config::defaults());
    let (perfume_page, listing, designer) = (perfume_page(), listing(), designer());
    let perfume_doc = Document::parse(&perfume_page);
    let listing_doc = Document::parse(&listing);

    // The same work on the same bytes? (JavaScript's lengths are in UTF-16 code units)
    let perfume = parse_details_html(&perfume_page, PERFUME_URL).expect("a perfume's page");
    eprintln!(
        "perfume page: {} bytes; {} by {}, rated {} by {}, {} similar",
        perfume_page.len(),
        perfume.name,
        perfume.brand,
        perfume.rating.map_or_else(|| "undefined".to_owned(), js::number_to_string),
        perfume.total_ratings.map_or_else(|| "undefined".to_owned(), |votes| votes.to_string()),
        perfume.similar_fragrances.map_or(0, |similar| similar.len())
    );
    let (cards, units) = read_listing(&listing_doc, js::len);
    eprintln!("listing: {} bytes; {cards} cards, {units} code units", listing.len());
    let (links, units) = read_designer(&designer, js::len);
    eprintln!("designer page: {} bytes; {links} links, {units} code units", designer.len());

    c.bench_function("perfume page: parse and read", |b| b.iter(|| parse_details_html(black_box(&perfume_page), PERFUME_URL)));
    c.bench_function("perfume page: parse", |b| b.iter(|| Document::parse(black_box(&perfume_page))));
    c.bench_function("perfume page: read ratings", |b| b.iter(|| extract_all_ratings(black_box(&perfume_doc))));
    c.bench_function("listing: parse", |b| b.iter(|| Document::parse(black_box(&listing))));
    c.bench_function("listing: select and text", |b| b.iter(|| read_listing(black_box(&listing_doc), str::len)));
    c.bench_function("designer page: start tags", |b| b.iter(|| read_designer(black_box(&designer), str::len)));
}

criterion_group!(benches, html);
criterion_main!(benches);
