//! Timings of the web price search's readers and judges, comparable with tools/bench/web.cjs
//! (the TypeScript on the same inputs).
//!
//! ```sh
//! cargo bench --bench web
//! ```
//!
//! Before the timings, one line for each input: its size and what was made of it.
//! tools/bench/web.cjs prints the same lines, which is how the two are known to do the same
//! work on the same bytes.
//!
//! The inputs are built here and there by the same rule from the same files (benches/web/,
//! "{n}" replaced by the number of the copy, from 1):
//!  - a shop's page of a perfume, 450 KB: its sizes as the variants of one JSON-LD product
//!    group, 80 other perfumes in a JSON-LD list, 90 more as microdata cards, a menu of 400
//!    houses and the shop's own state in a script. A call reads its product records
//!    (`read_products`), or judges the records read (`judge_products`).
//!  - 40 search results of 40 shops with the pages tried (benches/web/snippets.json, as it
//!    stands): a call judges what they quote (`snippet_offers`).
//!  - a robots.txt of 2400 rules for everyone and 60 groups of other readers, 59 KB: a call
//!    reads it and decides one address (`robots_decision`), as is done of every page read.

use std::hint::black_box;
use std::path::Path;

use criterion::{Criterion, criterion_group, criterion_main};
use fragscrape::catalog::markets::Market;
use fragscrape::catalog::normalize::normalize_text;
use fragscrape::catalog::prices::{Rates, Sold};
use fragscrape::catalog::web_discovery::SearchEvidence;
use fragscrape::catalog::web_pages::robots_decision;
use fragscrape::catalog::web_products::{JudgeAsk, ShopProduct, judge_products, read_products};
use fragscrape::catalog::web_snippets::{SnippetPage, snippet_offers};
use fragscrape::config::{self, Config};
use fragscrape::js;
use indexmap::IndexMap;
use serde::Deserialize;

/// The shop's page, as its address is read
const PAGE: &str = "https://www.parfumerie-lagune.de/p/dior/sauvage-eau-de-toilette";
/// When the records are judged: 6 December 2026, noon
const AT: i64 = 1_796_558_400_000;
/// The addresses the robots.txt is asked of
const ASKED: [&str; 8] = [
    "https://www.parfumerie-lagune.de/p/dior/sauvage-eau-de-toilette",
    "https://www.parfumerie-lagune.de/p/dior/sauvage-eau-de-toilette?sort=399",
    "https://www.parfumerie-lagune.de/p/dior/bewertungen-17",
    "https://www.parfumerie-lagune.de/suche/250/sauvage",
    "https://www.parfumerie-lagune.de/marken/dior/filter-123/",
    "https://www.parfumerie-lagune.de/konto/77",
    "https://www.parfumerie-lagune.de/",
    "https://www.parfumerie-lagune.de/p/dior/sauvage?utm_source=news",
];

fn file(name: &str) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("benches/web").join(name);
    std::fs::read_to_string(&path).unwrap_or_else(|err| panic!("{}: {err}", path.display()))
}

/// `count` copies of a block of benches/web/, "{n}" replaced by the number of the copy.
fn copies(name: &str, count: usize) -> String {
    let block = file(name);
    (1..=count).map(|n| block.replace("{n}", &n.to_string())).collect()
}

fn shop_page() -> String {
    file("shop-page.html")
        .replacen("<!-- related -->", &copies("shop-related.json", 80), 1)
        .replacen("<!-- state -->", &copies("shop-state.json", 500), 1)
        .replacen("<!-- menu -->", &copies("shop-menu.html", 400), 1)
        .replacen("<!-- cards -->", &copies("shop-card.html", 90), 1)
}

fn robots_txt() -> String {
    format!(
        "# robots.txt of www.parfumerie-lagune.de\nUser-agent: *\nCrawl-delay: 3\nAllow: /p/\n{}Disallow: /warenkorb\nDisallow: /*?utm_\n\n{}Sitemap: https://www.parfumerie-lagune.de/sitemap.xml\n",
        copies("robots-rules.txt", 400),
        copies("robots-bot.txt", 60)
    )
}

/// benches/web/snippets.json
#[derive(Deserialize)]
struct Snippets {
    results: Vec<(String, Vec<Said>)>,
    pages: Vec<SnippetPage>,
}

#[derive(Deserialize)]
struct Said {
    title: String,
    snippet: String,
}

/// Whether a text has the word, as the catalog compares texts
fn has(text: &str, word: &str) -> bool {
    text.contains(&format!(" {word} "))
}

fn web(c: &mut Criterion) {
    config::set(Config::defaults());
    let (page, robots) = (shop_page(), robots_txt());
    let snippets: Snippets = serde_json::from_str(&file("snippets.json")).expect("benches/web/snippets.json is read");
    let results: IndexMap<String, Vec<SearchEvidence>> = snippets
        .results
        .into_iter()
        .map(|(url, said)| (url, said.into_iter().map(|said| SearchEvidence { title: said.title, snippet: said.snippet }).collect()))
        .collect();
    let tried = snippets.pages;

    // What is asked: Dior's Sauvage Eau de Toilette in the euro's market, by a catalog that
    // knows the perfume from its other editions and four houses
    let sold = Sold { house: "Dior".to_owned(), name: "Sauvage".to_owned(), version: Some("Eau de Toilette".to_owned()) };
    let names = |said: &str| {
        let text = format!(" {} ", normalize_text(said));
        has(&text, "sauvage") && !has(&text, "elixir") && !has(&text, "parfum")
    };
    let knows_house = |brand: &str| ["dior", "chanel", "creed", "maison lagune"].contains(&normalize_text(brand).as_str());
    let table: Rates = serde_json::from_str(r#"{"day":"2026-12-01","perEuro":{"EUR":1,"USD":1.16,"GBP":0.875}}"#).expect("the rates are read");
    let ask = JudgeAsk { sold: &sold, market: Market::Eu, names: &names, knows_house: &knows_house, at: AT, table: Some(&table) };

    // The same work on the same bytes? (JavaScript's lengths are in UTF-16 code units)
    let products: Vec<ShopProduct> = read_products(&page);
    let paths: usize = products.iter().map(|product| product.offers.len()).sum();
    let cents: f64 =
        products.iter().flat_map(|product| &product.offers).filter_map(|path| path.price.as_ref()).map(|price| js::round(price.amount * 100.0)).sum();
    let named: usize = products.iter().map(|product| js::len(&product.name)).sum();
    eprintln!("shop page: {} bytes; {} products, {paths} offers, {cents} cents, {named} code units", page.len(), products.len());
    let judged = judge_products(&products, PAGE, &ask);
    eprintln!("shop page judged: {}; {} refused, unresolved {}", js::json(&judged.offers), judged.refused.len(), judged.unresolved);
    eprintln!("snippets: {} results, {} pages; {}", results.len(), tried.len(), js::json(&snippet_offers(&results, &tried, &ask)));
    let decided: Vec<String> = ASKED.iter().map(|url| robots_decision(&robots, url).0.to_string()).collect();
    let delay = robots_decision(&robots, ASKED[0]).1.map_or_else(|| "none".to_owned(), js::number_to_string);
    eprintln!("robots.txt: {} bytes; {}; a rest of {delay} s", robots.len(), decided.join(" "));

    c.bench_function("shop page: read products", |b| b.iter(|| read_products(black_box(&page))));
    c.bench_function("shop page: judge products", |b| b.iter(|| judge_products(black_box(&products), PAGE, &ask)));
    c.bench_function("search results: judge 40 snippets", |b| b.iter(|| snippet_offers(black_box(&results), &tried, &ask)));
    let mut calls = 0;
    c.bench_function("robots.txt: read and decide", |b| {
        b.iter(|| {
            calls += 1;
            robots_decision(black_box(&robots), ASKED[calls % ASKED.len()])
        })
    });
}

criterion_group!(benches, web);
criterion_main!(benches);
