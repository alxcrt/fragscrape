//! Timings of the suggestions and the batch records answered from the store, comparable
//! with tools/bench/service_search.cjs (the TypeScript on the same catalogue).
//!
//! ```sh
//! cargo bench --bench service_search
//! ```
//!
//! Before the timings, one line for each case: what it answers.
//! tools/bench/service_search.cjs prints the same lines, which is how the two are known to
//! do the same work on the same catalogue.
//!
//! The catalogue is made up here and there in the same way: 6,000 perfumes of 40 houses,
//! each with a photo, a year, a wearer, a rating and votes as a listing gives them, and the
//! pages of the first 200 stored with their notes. Every case is answered by the store
//! alone: a suggestion that would wait for a source ends the run.

use std::hint::black_box;

use criterion::{Criterion, criterion_group, criterion_main};
use fragscrape::catalog::catalog;
use fragscrape::catalog::service::{self, Batch, Ranked};
use fragscrape::catalog::source::ListingItem;
use fragscrape::config::{self, Config};
use fragscrape::types::Gender;
use fragscrape::{database, js};
use futures::FutureExt;

const FIRST: &str = "https://www.parfumo.com";
const BASE: &str = "https://h";
const ROWS: usize = 6000;
const STORED: usize = 200;
const HOUSE_FIRST: [&str; 8] = ["Maison", "Atelier", "Casa", "Nordlys", "Officine", "Parfums", "Studio", "Villa"];
const HOUSE_SECOND: [&str; 5] = ["Lagune", "Brumes", "Verano", "Kyoto", "Santal"];
const FIRST_WORD: [&str; 25] = [
    "Ambre",
    "Bois",
    "Cuir",
    "Datura",
    "Encens",
    "Figue",
    "Gardenia",
    "Herbe",
    "Iris",
    "Jasmin",
    "Khol",
    "Lavande",
    "Musc",
    "Neroli",
    "Oud",
    "Patchouli",
    "Quinquina",
    "Rose",
    "Safran",
    "Tabac",
    "Ume",
    "Vetiver",
    "Wasabi",
    "Ylang",
    "Zeste",
];
const SECOND_WORD: [&str; 20] = [
    "Nocturne", "Solaire", "Sauvage", "Imperial", "Royal", "Intense", "Absolu", "Noir", "Blanc", "Rouge", "Secret", "Eternel", "Fatal", "Precieux", "Sacre",
    "Divin", "Lunaire", "Boreal", "Marin", "Fauve",
];
const THIRD_WORD: [&str; 12] = ["", "Extrait", "Elixir", "Legere", "Sport", "Collector", "Privee", "Vintage", "Cologne", "Fraiche", "Nuit", "Aube"];
const NOTES: [&str; 30] = [
    "Bergamot",
    "Lemon",
    "Pink Pepper",
    "Cardamom",
    "Lavender",
    "Neroli",
    "Jasmine",
    "Rose",
    "Iris",
    "Violet",
    "Geranium",
    "Nutmeg",
    "Cinnamon",
    "Saffron",
    "Vetiver",
    "Cedar",
    "Sandalwood",
    "Patchouli",
    "Amber",
    "Vanilla",
    "Tonka Bean",
    "Musk",
    "Oud",
    "Leather",
    "Incense",
    "Benzoin",
    "Labdanum",
    "Oakmoss",
    "Tobacco",
    "Myrrh",
];

/// The made-up perfume number `i`, as a listing gives one.
fn perfume(i: usize) -> ListingItem {
    let house = (i * 7) % 40;
    let brand = format!("{} {}", HOUSE_FIRST[house % 8], HOUSE_SECOND[house / 8]);
    let third = THIRD_WORD[i / 500];
    let name = format!("{} {}{}{third}", FIRST_WORD[i % 25], SECOND_WORD[(i / 25) % 20], if third.is_empty() { "" } else { " " });
    let media_key = format!("{i:06x}");
    let slug = |text: &str| text.replace(' ', "-");
    ListingItem {
        path: Some(format!("{}/{}", slug(&brand), slug(&name))),
        image: Some(format!("perfumes/{}/{media_key}_{}_1200.jpg", &media_key[..2], slug(&name).to_lowercase())),
        media_key: Some(media_key),
        name,
        brand,
        variant: None,
        year: Some(1990 + (i % 35) as i64),
        gender: Some([Gender::Male, Gender::Female, Gender::Unisex][i % 3]),
        rating: Some(6.0 + (i % 30) as f64 / 10.0),
        votes: Some(10 + ((i * 37) % 5000) as i64),
        similarity: None,
    }
}

fn notes(i: usize, from: usize) -> String {
    js::json(&[0, 1, 2].map(|k| NOTES[(i * 3 + from + k * 7) % 30]))
}

/// A suggestion the store answers: one that would wait for a source is no case of this file.
fn suggested(q: &str, brand: Option<&str>) -> Vec<Ranked> {
    service::autocomplete(q, 8, brand).now_or_never().expect("the catalogue answers by itself").expect("suggestions")
}

fn service_search(c: &mut Criterion) {
    config::set(Config::defaults());
    let db = database::initialize_in_memory();
    catalog::init_catalog().expect("the catalog's tables are made");
    db.exec("BEGIN").expect("begun");
    for i in 0..ROWS {
        let item = perfume(i);
        catalog::upsert_item(&item).expect("in the catalogue");
        if i < STORED {
            db.run(
                "INSERT INTO perfumes (brand, name, year, url, gender, notes_top, notes_heart, notes_base, accords, rating, total_ratings, scraped_at)
                 VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, datetime('now'))",
                (
                    &item.brand,
                    &item.name,
                    item.year,
                    format!("{FIRST}/Perfumes/{}", item.path.as_deref().unwrap_or_default()),
                    ["male", "female", "unisex"][i % 3],
                    notes(i, 0),
                    notes(i, 10),
                    notes(i, 20),
                    r#"["Woody","Spicy"]"#,
                    item.rating,
                    item.votes,
                ),
            )
            .expect("stored");
        }
    }
    db.exec("COMMIT").expect("kept");
    // Fifty of the perfumes whose pages are stored, as a list on a screen asks for them
    let fifty: Vec<i64> = (0..50).map(|k| 1 + k * 4).collect();

    // The same work on the same catalogue?
    let count = |table: &str| db.get(&format!("SELECT COUNT(*) FROM {table}"), [], |row| row.get::<_, i64>(0)).expect("counted").unwrap_or(0);
    eprintln!("catalogue: {} perfumes, {} with their pages stored", count("catalog"), count("perfumes"));
    let told = |label: &str, q: &str, brand: Option<&str>| {
        let list = suggested(q, brand);
        let ids: Vec<i64> = list.iter().map(|found| found.row.id).collect();
        let scores: Vec<f64> = list.iter().map(|found| found.score).collect();
        eprintln!("{label}: ids {}, scores {}", js::json(&ids), js::json(&scores));
    };
    told("a word of many names", "ambre", None);
    told("a name and its house", "ambre nocturne maison lagune", None);
    told("a word within a house", "ambre", Some("Maison Lagune"));
    let records = |label: &str, with_notes: bool| {
        let Batch { items, pending } = service::batch(&fifty, BASE, with_notes).expect("records");
        let units: usize = items
            .iter()
            .map(|record| {
                let item = &record.item;
                js::len(&item.name) + js::len(&item.brand) + js::len(item.image.as_deref().unwrap_or("")) + js::len(item.image_trimmed.as_deref().unwrap_or(""))
            })
            .sum();
        let listed: usize = items.iter().filter_map(|record| record.notes.as_ref()).map(|notes| notes.top.len() + notes.heart.len() + notes.base.len()).sum();
        eprintln!("{label}: {} records, {units} code units, {listed} notes, {}", items.len(), if pending { "some pending" } else { "none pending" });
    };
    records("fifty records", false);
    records("fifty records with their notes", true);

    c.bench_function("suggestions: a word of many names", |b| b.iter(|| suggested(black_box("ambre"), None)));
    c.bench_function("suggestions: a name and its house", |b| b.iter(|| suggested(black_box("ambre nocturne maison lagune"), None)));
    c.bench_function("suggestions: a word within a house", |b| b.iter(|| suggested(black_box("ambre"), Some("Maison Lagune"))));
    c.bench_function("fifty records", |b| b.iter(|| service::batch(black_box(&fifty), BASE, false)));
    c.bench_function("fifty records with their notes", |b| b.iter(|| service::batch(black_box(&fifty), BASE, true)));
}

criterion_group!(benches, service_search);
criterion_main!(benches);
