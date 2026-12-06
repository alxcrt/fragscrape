//! Timings of the text part, comparable with tools/bench/text.cjs (the TypeScript on the same inputs).
//!
//! The inputs are made from a seed and the word lists of tools/bench/text-words.json, the
//! same way in both files ([`CHECK`] is a sum over all of them, and the same number
//! there): a catalog of 50,000 made-up perfumes, and 2,000 texts as a label or a shop
//! writes one of them. A call is one text normalised, one perfume scored, one list ranked,
//! one search.

use std::hint::black_box;
use std::time::Duration;

use criterion::{Criterion, criterion_group, criterion_main};
use fragscrape::catalog::catalog;
use fragscrape::catalog::matcher::{Candidate, MatchMode, Ranked, rank, score_detail};
use fragscrape::catalog::normalize::{normalize_text, tokenize};
use fragscrape::{database, js};
use serde::Deserialize;

const SEED: u32 = 20_261_206;
const ROWS: usize = 50_000;
const TEXTS: usize = 2_000;
const CHECK: u32 = 2_818_554_650;
/// What the calls answer on these inputs, as one number: the same in tools/bench/text.cjs,
/// so both files time the same work.
const ANSWERS: i64 = 1_135_431_897;

/// The words everything is made of.
#[derive(Deserialize)]
struct Words {
    houses: Vec<String>,
    names: Vec<String>,
    variants: Vec<String>,
    packaging: Vec<String>,
}

/// mulberry32
struct Rng(u32);

impl Rng {
    fn next(&mut self) -> u32 {
        self.0 = self.0.wrapping_add(0x6d2b_79f5);
        let mut t = self.0;
        t = (t ^ (t >> 15)).wrapping_mul(t | 1);
        t ^= t.wrapping_add((t ^ (t >> 7)).wrapping_mul(t | 61));
        t ^ (t >> 14)
    }

    fn below(&mut self, n: usize) -> usize {
        self.next() as usize % n
    }

    fn pick<'a>(&mut self, list: &'a [String]) -> &'a str {
        &list[self.below(list.len())]
    }
}

/// A made-up perfume.
struct Perfume {
    brand: String,
    name: String,
    variant: Option<String>,
    votes: i64,
}

impl Candidate for Perfume {
    fn brand(&self) -> &str {
        &self.brand
    }

    fn name(&self) -> &str {
        &self.name
    }

    fn variant(&self) -> Option<&str> {
        self.variant.as_deref()
    }

    fn votes(&self) -> Option<i64> {
        Some(self.votes)
    }
}

/// What is timed on.
struct Inputs {
    rows: Vec<Perfume>,
    texts: Vec<String>,
    /// What is typed into a search box: the start of a text in small letters, or its second word
    typed: Vec<String>,
}

fn inputs() -> Inputs {
    let words: Words = serde_json::from_str(include_str!("../tools/bench/text-words.json")).expect("the word lists are read");
    let mut r = Rng(SEED);
    let mut rows = Vec::with_capacity(ROWS);
    for _ in 0..ROWS {
        let brand = r.pick(&words.houses).to_owned();
        let count = 1 + r.below(3);
        let name = (0..count).map(|_| r.pick(&words.names)).collect::<Vec<_>>().join(" ");
        let variant = (r.below(2) == 0).then(|| r.pick(&words.variants).to_owned());
        rows.push(Perfume { brand, name, variant, votes: r.below(100_000) as i64 });
    }
    let mut texts = Vec::with_capacity(TEXTS);
    for _ in 0..TEXTS {
        let row = &rows[r.below(ROWS)];
        let text = format!("{} {} {} {}", row.brand, row.name, row.variant.as_deref().unwrap_or_default(), r.pick(&words.packaging));
        texts.push(if r.below(4) == 0 { text.to_uppercase() } else { text });
    }
    let typed: Vec<String> = texts[..64]
        .iter()
        .enumerate()
        .map(|(i, text)| {
            if i % 2 == 1 {
                text.to_lowercase().chars().take(4 + i % 9).collect()
            } else {
                text.split(' ').nth(1).expect("a text has a second word").to_owned()
            }
        })
        .collect();

    let mut check: u32 = 2_166_136_261;
    let mut add = |text: &str| {
        for c in text.chars() {
            check = (check ^ c as u32).wrapping_mul(16_777_619);
        }
    };
    for row in &rows {
        add(&row.brand);
        add(&row.name);
        add(row.variant.as_deref().unwrap_or("-"));
        add(&row.votes.to_string());
    }
    texts.iter().chain(&typed).for_each(|text| add(text));
    assert_eq!(check, CHECK, "The inputs are not the ones tools/bench/text.cjs has");
    Inputs { rows, texts, typed }
}

/// The store, holding the same catalog.
fn fill_the_store(rows: &[Perfume]) {
    let db = database::initialize_in_memory();
    catalog::init_catalog().expect("the catalog's tables are made");
    db.transaction(|| {
        for (i, row) in rows.iter().enumerate() {
            let search_text = format!(" {} ", normalize_text(&format!("{} {} {}", row.brand, row.name, row.variant.as_deref().unwrap_or_default())));
            db.run(
                "INSERT INTO catalog (path, name, brand, variant, votes, search_text) VALUES (?, ?, ?, ?, ?, ?)",
                (format!("p/{i}"), &row.name, &row.brand, &row.variant, row.votes, search_text),
            )?;
        }
        Ok(())
    })
    .expect("the catalog is stored");
}

/// What the calls answer on these inputs, as one number.
fn answers(Inputs { rows, texts, typed }: &Inputs) -> i64 {
    fn count<T: Candidate>(found: &[Ranked<T>]) -> i64 {
        found.iter().map(|r| js::round(r.score * 1e6) as i64 + r.row.votes().unwrap_or(0)).sum::<i64>() + found.len() as i64
    }
    let found = |text: &str| catalog::candidates(text, catalog::CANDIDATES).expect("the store answers");
    let mut answers = 0;
    for i in 0..64 {
        answers += (found(&texts[i]).len() + found(&typed[i]).len()) as i64;
        answers += count(&rank(&texts[i], found(&texts[i]), MatchMode::Match, 10));
        answers += count(&rank(&typed[i], found(&typed[i]), MatchMode::Autocomplete, 10));
    }
    for i in 0..8 {
        answers += count(&rank(&texts[i], rows, MatchMode::Match, 10)) + count(&rank(&typed[i], rows, MatchMode::Autocomplete, 10));
    }
    answers
}

/// Each call's number, one after another: which input it takes.
fn counted<T>(mut call: impl FnMut(usize) -> T) -> impl FnMut() -> T {
    let mut calls = 0;
    move || {
        calls += 1;
        call(black_box(calls - 1))
    }
}

fn text(c: &mut Criterion) {
    let inputs = inputs();
    fill_the_store(&inputs.rows);
    assert_eq!(answers(&inputs), ANSWERS, "The answers are not the ones tools/bench/text.cjs has");
    let Inputs { rows, texts, typed } = inputs;

    c.bench_function("normalize", |b| b.iter(counted(|i| normalize_text(&texts[i % TEXTS]).len())));
    c.bench_function("tokenize", |b| b.iter(counted(|i| tokenize(&texts[i % TEXTS]).len())));
    c.bench_function("score_match", |b| b.iter(counted(|i| score_detail(&texts[i % 64], &rows[(i * 7919) % ROWS], MatchMode::Match).score)));
    c.bench_function("score_autocomplete", |b| b.iter(counted(|i| score_detail(&typed[i % 64], &rows[(i * 7919) % ROWS], MatchMode::Autocomplete).score)));

    let mut slow = c.benchmark_group("slow");
    slow.sample_size(20);
    slow.bench_function("rank_match_50k", |b| b.iter(counted(|i| rank(&texts[i % 8], &rows, MatchMode::Match, 10).len())));
    slow.bench_function("rank_autocomplete_50k", |b| b.iter(counted(|i| rank(&typed[i % 8], &rows, MatchMode::Autocomplete, 10).len())));
    slow.finish();

    let found = |text: &str| catalog::candidates(text, catalog::CANDIDATES).expect("the store answers");
    c.bench_function("candidates_label", |b| b.iter(counted(|i| found(&texts[i % 64]).len())));
    c.bench_function("candidates_typed", |b| b.iter(counted(|i| found(&typed[i % 64]).len())));
    c.bench_function("search_label", |b| b.iter(counted(|i| rank(&texts[i % 64], found(&texts[i % 64]), MatchMode::Match, 10).len())));
    c.bench_function("search_typed", |b| b.iter(counted(|i| rank(&typed[i % 64], found(&typed[i % 64]), MatchMode::Autocomplete, 10).len())));
}

criterion_group! {
    name = benches;
    config = Criterion::default().warm_up_time(Duration::from_secs(1)).measurement_time(Duration::from_secs(4));
    targets = text
}
criterion_main!(benches);
