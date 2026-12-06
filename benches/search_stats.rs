//! Timings of the name search and the statistics, comparable with
//! tools/bench/search_stats.cjs (the TypeScript on the same inputs).
//!
//! ```sh
//! cargo bench --bench search_stats
//! ```
//!
//! Before the timings, one line for each input: its size and what was read from it.
//! tools/bench/search_stats.cjs prints the same lines, which is how the two are known to do
//! the same work on the same bytes.
//!
//! The inputs are benches/search_stats/inputs.json, composed by that script (`--inputs`):
//! the index's answer to a name search (8 perfumes), a search's answer as it is stored, the
//! index's answer to the statistics' question (130 years, 120 countries, 100 notes and
//! perfumers), the first source's page of release years (130 boxes), and that source's
//! counts as they are stored. What a request to the service costs is the stored search
//! answer and the summary; the readers of answers and pages run once per search that is not
//! stored, and once a day.

use std::hint::black_box;
use std::path::Path;

use criterion::{Criterion, criterion_group, criterion_main};
use fragscrape::catalog::catalog;
use fragscrape::catalog::name_search::{parse_hits, search};
use fragscrape::catalog::stats::{parse_index_counts, parse_years, summary};
use fragscrape::catalog::upstream::Urgency;
use fragscrape::config::{self, Config};
use fragscrape::{clock, database, js};
use serde::Deserialize;

#[derive(Deserialize)]
struct Inputs {
    answer: String,
    counts: String,
    years: String,
    first: String,
    hits: String,
}

/// The sum of the numbers a text's runs of digits make (`text.match(/\d+/g)`, summed).
fn numbers(text: &str) -> u64 {
    text.split(|c: char| !c.is_ascii_digit()).filter_map(|digits| digits.parse::<u64>().ok()).sum()
}

fn search_stats(c: &mut Criterion) {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("benches/search_stats/inputs.json");
    let text = std::fs::read_to_string(&path).unwrap_or_else(|err| panic!("{}: {err}", path.display()));
    let inputs: Inputs = serde_json::from_str(&text).expect("the inputs are read");

    // What is stored: a search's answer, and both sources' counts
    config::set(Config::defaults());
    let db = database::initialize_in_memory();
    catalog::init_catalog().expect("the catalog's tables are made");
    let now = clock::now_seconds();
    let second = js::json(&parse_index_counts(&inputs.counts).expect("counts"));
    db.run("INSERT INTO name_search (query, hits) VALUES (?, ?)", ("loren", &inputs.hits)).expect("stored");
    db.run("INSERT INTO source_counts (source, data, fetched_at) VALUES (?, ?, ?)", ("first", &inputs.first, now)).expect("stored");
    db.run("INSERT INTO source_counts (source, data, fetched_at) VALUES (?, ?, ?)", ("second", &second, now)).expect("stored");

    // The same work on the same bytes? (JavaScript's lengths are in UTF-16 code units)
    let found = parse_hits(&inputs.answer).expect("an answer");
    let read: usize = found.iter().map(|hit| js::len(&hit.brand) + js::len(&hit.name) + js::len(hit.slug.as_deref().unwrap_or(""))).sum();
    let in_numbers: i64 = found.iter().map(|hit| hit.sid.unwrap_or(0) + hit.year.unwrap_or(0)).sum();
    eprintln!("index answer: {} bytes; {} perfumes, {read} code units, {in_numbers} in numbers", inputs.answer.len(), found.len());
    let kept = search("loren", Urgency::Waiting).peek().flatten().expect("a stored answer");
    let same = if js::json(&*kept) == inputs.hits { "read back as it was stored" } else { "READ BACK DIFFERENTLY" };
    eprintln!("stored answer: {} bytes; {same}", inputs.hits.len());
    eprintln!("index counts: {} bytes; {} code units stored, {} in numbers", inputs.counts.len(), js::len(&second), numbers(&second));
    let per_year = parse_years(&inputs.years).expect("a page of years");
    eprintln!("page of years: {} bytes; {} years, {} perfumes", inputs.years.len(), per_year.len(), per_year.iter().map(|(_, perfumes)| perfumes).sum::<i64>());
    let whole = js::json(&summary().expect("a summary"));
    let dated = whole.find("\"asOf\":\"").expect("a day");
    let undated = format!("{}{}", &whole[..dated], &whole[dated + 19..]);
    eprintln!("summary: {} code units, {} in numbers", js::len(&whole), numbers(&undated));

    c.bench_function("index answer of 8 perfumes: read", |b| b.iter(|| parse_hits(black_box(&inputs.answer))));
    c.bench_function("stored search answer: found", |b| b.iter(|| search(black_box("loren"), Urgency::Waiting).peek()));
    c.bench_function("index counts: read", |b| b.iter(|| parse_index_counts(black_box(&inputs.counts))));
    c.bench_function("page of release years: read", |b| b.iter(|| parse_years(black_box(&inputs.years))));
    c.bench_function("summary: made from the store", |b| b.iter(summary));
}

criterion_group!(benches, search_stats);
criterion_main!(benches);
