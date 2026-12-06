//! Timings of the two sources' page readers, comparable with tools/bench/sources.cjs (the
//! TypeScript on the same inputs).
//!
//! ```sh
//! cargo bench --bench sources
//! ```
//!
//! Before the timings, one line for each input: its size and what was read from it.
//! tools/bench/sources.cjs prints the same lines, which is how the two are known to do the
//! same work on the same bytes.
//!
//! The inputs are built here and there by the same rule from the same files
//! (benches/sources/*.html, "{n}" replaced by the number of the copy, from 1): a house's
//! listing of 1500 perfumes at the first source, a house's listing of 480 perfumes at the
//! second (3 MB: a card there is about 6 KB and names its perfume twice), and a perfume's
//! page at the second with 260 reviews.

use std::hint::black_box;
use std::path::Path;

use criterion::{Criterion, criterion_group, criterion_main};
use fragscrape::catalog::second::{parse_brand_page, parse_detail_page};
use fragscrape::catalog::source::parse_listing;
use fragscrape::config::{self, Config};
use fragscrape::js;

/// `count` copies of a block of benches/sources/, "{n}" replaced by the number of the copy.
fn copies(name: &str, count: usize) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("benches/sources/{name}.html"));
    let block = std::fs::read_to_string(&path).unwrap_or_else(|err| panic!("{}: {err}", path.display()));
    (1..=count).map(|n| block.replace("{n}", &n.to_string())).collect()
}

fn first_listing() -> String {
    let cards = copies("listing-card", 1500);
    format!(
        "<!DOCTYPE html><html><head><title>Maison Lagune » Fragrances, Reviews and Information</title></head><body><div class=\"pgrid\">{cards}</div></body></html>"
    )
}

fn second_listing() -> String {
    let cards = copies("brand-card", 480);
    format!("<!DOCTYPE html><html><head><title>Maison Lagune perfumes and colognes</title></head><body><div class=\"tw-gridlist\">{cards}</div></body></html>")
}

fn second_detail() -> String {
    copies("detail", 1).replacen("<!-- reviews -->", &copies("detail-review", 260), 1)
}

fn sources(c: &mut Criterion) {
    config::set(Config::defaults());
    let (first_listing, second_listing, second_detail) = (first_listing(), second_listing(), second_detail());

    // The same work on the same bytes? (JavaScript's lengths are in UTF-16 code units)
    let items = parse_listing(&first_listing).expect("a listing");
    let read: usize =
        items.iter().map(|item| js::len(&item.name) + js::len(item.path.as_deref().unwrap_or("")) + js::len(item.image.as_deref().unwrap_or(""))).sum();
    let votes: i64 = items.iter().filter_map(|item| item.votes).sum();
    eprintln!("first source listing: {} bytes; {} perfumes, {read} code units, {votes} votes", first_listing.len(), items.len());
    let entries = parse_brand_page(&second_listing, Some("Maison-Lagune"));
    let read: usize = entries.iter().map(|entry| js::len(&entry.name) + js::len(&entry.path)).sum();
    let sids: i64 = entries.iter().map(|entry| entry.sid).sum();
    eprintln!("second source listing: {} bytes; {} perfumes, {read} code units, {sids} in numbers", second_listing.len(), entries.len());
    eprintln!("second source page: {} bytes; {}", second_detail.len(), js::json(&parse_detail_page(&second_detail)));

    c.bench_function("first source listing: read", |b| b.iter(|| parse_listing(black_box(&first_listing))));
    c.bench_function("second source listing: read", |b| b.iter(|| parse_brand_page(black_box(&second_listing), Some("Maison-Lagune"))));
    c.bench_function("second source page: read", |b| b.iter(|| parse_detail_page(black_box(&second_detail))));
}

criterion_group!(benches, sources);
criterion_main!(benches);
