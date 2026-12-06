//! Timings of the prices, comparable with tools/bench/prices.cjs (the TypeScript on the same inputs).
//!
//! The inputs are made from a seed, the same way in both files ([`CHECK`] is a sum over all
//! of them, and the same number there): 512 texts as a label or a shop writes a perfume
//! with its size, 4 offers pages of 120 offers each, 64 perfumes with 40 offers each, and
//! a shelf of 50 perfumes whose offers are in the store. A call is one text's sizes, one
//! page read, one list of offers told apart, priced or answered, one list stored, and the
//! whole shelf answered from the store.

use std::hint::black_box;
use std::time::Duration;

use criterion::{Criterion, criterion_group, criterion_main};
use fragscrape::catalog::catalog;
use fragscrape::catalog::markets::Market;
use fragscrape::catalog::prices::{
    AnswerOptions, Held, Offer, Rates, Sold, Via, answer, by_size, estimate, held, own_offers, parse_offers, size_in_text, sizes_in_text, store, usual_size,
};
use fragscrape::{database, js};

const SEED: u32 = 20_261_206;
const TEXTS: usize = 512;
const PAGES: usize = 4;
const CARDS: usize = 120;
const LISTS: usize = 64;
const OFFERS: usize = 40;
const SHELF: usize = 50;
const CHECK: u32 = 3_939_966_943;
/// What the calls answer on these inputs, as one number: the same in tools/bench/prices.cjs,
/// so both files time the same work.
const ANSWERS: i64 = 36_559_046;

const HOUSES: [&str; 10] =
    ["Dior", "Chanel", "Creed", "Mancera", "Armaf", "Jean Paul Gaultier", "Yves Saint Laurent", "Parfums de Marly", "Tom Ford", "Lattafa"];
const NAMES: [&str; 10] = ["Sauvage", "Aventus", "Cedrat Boise", "Club de Nuit Intense Man", "Le Male", "Y", "Layton", "Oud Wood", "Khamrah", "Bleu de Chanel"];
const VERSIONS: [&str; 5] = ["Eau de Parfum", "Eau de Toilette", "Parfum", "Extrait de Parfum", "Elixir"];
const SHOPS: [&str; 16] = [
    "notino.de",
    "flaconi.de",
    "douglas.de",
    "parfumdreams.de",
    "easycosmetic.de",
    "brasty.de",
    "beautycos.de",
    "essenza-nobile.de",
    "jomashop.com",
    "fragrancenet.com",
    "fragrancex.com",
    "sephora.com",
    "macys.com",
    "maxaroma.com",
    "breuninger.com",
    "ulta.com",
];
const SIZES: [u32; 11] = [2, 8, 10, 30, 50, 60, 75, 100, 125, 150, 200];
/// What each size costs about, in cents
const ABOUT: [u32; 11] = [900, 2400, 2800, 6500, 9000, 10000, 11500, 13500, 15500, 17500, 21000];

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

    fn pick<T: Copy>(&mut self, list: &[T]) -> T {
        list[self.below(list.len())]
    }

    /// A price about what the size costs, in cents
    fn cents(&mut self, at: usize) -> u32 {
        ABOUT[at] * (850 + self.below(301) as u32) / 1000
    }
}

fn slug(text: &str) -> String {
    text.to_lowercase().replace(' ', "-")
}

/// A size in ounces as a label prints it: one decimal
fn ounces(ml: u32) -> String {
    let tenths = js::round(f64::from(ml * 10) / 29.5735) as u32;
    format!("{}.{}", tenths / 10, tenths % 10)
}

/// One offer as the first source's offers page has it
fn card(r: &mut Rng) -> String {
    let shop = r.pick(&SHOPS);
    let at = r.below(SIZES.len());
    let kind = r.below(10);
    let price = r.cents(at);
    let ml = SIZES[at];
    let label = match kind {
        0 => String::new(),
        1 => "1 piece".to_owned(),
        2..5 => format!("{} oz", ounces(ml)),
        _ => format!("{ml} ml"),
    };
    let sign = if kind == 9 {
        ""
    } else if shop.ends_with(".de") {
        "€"
    } else {
        "$"
    };
    let href = format!(
        "https://www.dpbolvw.net/click-7518701-14472060?sid={}&url={}",
        r.below(100_000),
        js::encode_uri_component(&format!("https://www.{shop}/christian-dior-mens-sauvage-edt-spray-{ml}-ml-3348901520195.html"))
    )
    .replace('&', "&amp;");
    let alt = if kind == 8 { format!("{shop} (US)") } else { shop.to_owned() };
    let (whole, part, each) = (price / 100, price % 100, ounces(ml));
    let label = if label.is_empty() { label } else { format!(" <span class=\"label_a small ml-0-5\">{label}</span>") };
    format!(
        "<div class=\"col\">
 <a href=\"{href}\" class=\"card\" target=\"_blank\">
 <img src=\"https://img.parfumo.de/programs/20.png\" class=\"prog_img\" alt=\"{alt}\">
 <div class=\"prod_img\"><img src=\"https://media.parfumo.com/products/b0/b0_34530a_200.jpg\" loading=\"lazy\"></div>
 <div class=\"price pblue bold\">
 <span class=\"price-split\"><span class=\"price-int\">{whole}</span><span class=\"price-sup\">{part:02}<span class=\"price-cur\">{sign}</span></span></span>{label}
 </div>
 <div class=\"shipping mt-0-5 mb-0-5\"><span class=\"nowrap\">{each} {sign} / oz,</span> <span class=\"nowrap\">0.00 {sign} Shipping</span></div>
 </a>
 </div>"
    )
}

/// A perfume as the catalog names it.
fn sold(r: &mut Rng) -> Sold {
    let house = r.pick(&HOUSES);
    let name = r.pick(&NAMES);
    Sold { house: house.to_owned(), name: name.to_owned(), version: Some(r.pick(&VERSIONS).to_owned()) }
}

/// `count` offers filed under a perfume: some of another edition, some testers, some without a page
fn offers_of(r: &mut Rng, perfume: &Sold, count: usize) -> Vec<Offer> {
    (0..count)
        .map(|_| {
            let shop = r.pick(&SHOPS);
            let at = r.below(SIZES.len());
            let kind = r.below(12);
            let price = r.cents(at);
            let page = format!(
                "{}-{}{}-{}{}-{}-ml",
                slug(&perfume.house),
                slug(&perfume.name),
                if kind == 0 { "-intense" } else { "" },
                slug(perfume.version.as_deref().unwrap_or_default()),
                if kind == 1 { "-tester" } else { "" },
                SIZES[at]
            );
            Offer {
                shop: shop.to_owned(),
                ml: f64::from(SIZES[at]),
                price: f64::from(price) / 100.0,
                currency: if shop.ends_with(".de") { "EUR" } else { "USD" }.to_owned(),
                link: (kind != 2).then(|| format!("https://www.{shop}/{page}")),
                title: None,
                verified: None,
            }
        })
        .collect()
}

/// A perfume and the offers filed under it.
struct Listed {
    sold: Sold,
    offers: Vec<Offer>,
}

/// What is timed on.
struct Inputs {
    texts: Vec<String>,
    pages: Vec<String>,
    lists: Vec<Listed>,
    shelf: Vec<Vec<Offer>>,
}

fn inputs() -> Inputs {
    let mut r = Rng(SEED);
    let mut texts = Vec::with_capacity(TEXTS);
    for _ in 0..TEXTS {
        let ml = r.pick(&SIZES);
        let size = match r.below(5) {
            0 => format!("{ml} ml"),
            1 => format!("{ml}ML / {} FL.OZ.", ounces(ml)),
            2 => format!("{} fl oz", ounces(ml)),
            3 => format!("{ml} ml e {} US FL. OZ.", ounces(ml)),
            _ => format!("{ml} ml + {} ml", r.pick(&SIZES)),
        };
        let house = r.pick(&HOUSES);
        let name = r.pick(&NAMES);
        texts.push(format!("{house} {name} {} {size} Natural Spray Vaporisateur", r.pick(&VERSIONS)));
    }
    let mut pages = Vec::with_capacity(PAGES);
    for _ in 0..PAGES {
        let cards: Vec<String> = (0..CARDS).map(|_| card(&mut r)).collect();
        let others: Vec<String> = (0..60)
            .map(|_| {
                let house = slug(r.pick(&HOUSES));
                let name = slug(r.pick(&NAMES));
                format!("<a href=\"https://www.parfumo.com/Perfumes/{house}/{name}/prices?ref=b3RoZXI=\" class=\"sim_item\">{}</a>", r.pick(&NAMES))
            })
            .collect();
        pages.push(format!(
            "<html><head><title>Sauvage by Dior (Eau de Toilette) Preise</title></head><body>
 <div class=\"prices-header-actions flex items-center ml-1\"></div>
 <h3 class=\"text-xl mt-2 mb-0-5\">Offers<span class=\"label_a dark ml-0-5\">Sponsored</span></h3>
 <div class=\"prices-grid mt-0-5 mb-4\">{}</div>
 <div class=\"ebay_wrapper\"><div class=\"prices-grid products-grid-ebay mt-0-5 hide\"></div></div>
 <div class=\"sim_grid\">{}</div>
 </body></html>",
            cards.join("\n"),
            others.join("\n")
        ));
    }
    let mut lists = Vec::with_capacity(LISTS);
    for _ in 0..LISTS {
        let perfume = sold(&mut r);
        let offers = offers_of(&mut r, &perfume, OFFERS);
        lists.push(Listed { sold: perfume, offers });
    }
    let mut shelf = Vec::with_capacity(SHELF);
    for _ in 0..SHELF {
        let perfume = sold(&mut r);
        let count = 8 + r.below(33);
        shelf.push(offers_of(&mut r, &perfume, count));
    }

    let mut check: u32 = 2_166_136_261;
    let mut add = |text: &str| {
        for c in text.chars() {
            check = (check ^ c as u32).wrapping_mul(16_777_619);
        }
    };
    fn add_offers(add: &mut impl FnMut(&str), offers: &[Offer]) {
        for offer in offers {
            add(&offer.shop);
            add(&js::number_to_string(offer.ml));
            add(&cent(Some(offer.price)).to_string());
            add(&offer.currency);
            add(offer.link.as_deref().unwrap_or("-"));
        }
    }
    texts.iter().chain(&pages).for_each(|text| add(text));
    for list in &lists {
        add(&list.sold.house);
        add(&list.sold.name);
        add(list.sold.version.as_deref().unwrap_or_default());
        add_offers(&mut add, &list.offers);
    }
    shelf.iter().for_each(|offers| add_offers(&mut add, offers));
    assert_eq!(check, CHECK, "The inputs are not the ones tools/bench/prices.cjs has");
    Inputs { texts, pages, lists, shelf }
}

/// A price in whole cents; none is nothing.
fn cent(price: Option<f64>) -> i64 {
    js::round(price.unwrap_or(0.0) * 100.0) as i64
}

/// What an answer says, as one number.
fn told(answered: &fragscrape::catalog::prices::Prices) -> i64 {
    cent(answered.estimate.as_ref().map(|found| found.price)) + (answered.sizes.len() + answered.offers.len()) as i64
}

/// A size no shop lists, in lei: what the answers are asked for.
fn asked(ml: Option<f64>) -> AnswerOptions<'static> {
    AnswerOptions { ml, currency: Some("RON") }
}

/// The whole shelf, each perfume's price in lei.
fn answer_shelf(table: &Rates) -> i64 {
    (1..=SHELF as i64)
        .map(|id| {
            let stored = held(id, Market::Eu, Via::List).expect("the store answers");
            told(&answer(id, stored.as_ref(), asked(None), Some(table), Some(Market::Eu), Via::List))
        })
        .sum()
}

/// What the calls answer on these inputs, as one number.
fn answers(Inputs { texts, pages, lists, .. }: &Inputs, stored: &[Held], table: &Rates) -> i64 {
    let mut answers = 0;
    for text in texts {
        let found = sizes_in_text(text, false);
        answers += found.metric.iter().chain(&found.ounces).map(|ml| (ml * 10.0) as i64).sum::<i64>();
        answers += (size_in_text(text).unwrap_or(0.0) * 10.0) as i64;
    }
    for page in pages {
        for market in [Market::Us, Market::Eu] {
            for offer in parse_offers(page, market) {
                let texts = offer.link.as_deref().map_or(0, str::len) + offer.shop.len() + usize::from(offer.currency == "EUR");
                answers += 1 + cent(Some(offer.price)) + (offer.ml * 10.0) as i64 + texts as i64;
            }
        }
    }
    for (i, (list, stored)) in lists.iter().zip(stored).enumerate() {
        answers += own_offers(&list.offers, &list.sold, false).len() as i64;
        let sizes = by_size(&list.offers);
        for size in &sizes {
            answers += cent(Some(size.price)) + cent(Some(size.low)) + cent(Some(size.high)) + i64::from(size.shops);
        }
        let scaled = |ml: f64| cent(estimate(&sizes, ml).map(|found| found.price));
        answers += scaled(75.0) + scaled(45.0) + usual_size(&sizes, None).unwrap_or(0.0) as i64;
        answers += told(&answer(i as i64, Some(stored), asked(Some(45.0)), Some(table), Some(Market::Eu), Via::List));
    }
    answers + answer_shelf(table)
}

/// Each call's number, one after another: which input it takes.
fn counted<T>(mut call: impl FnMut(usize) -> T) -> impl FnMut() -> T {
    let mut calls = 0;
    move || {
        calls += 1;
        call(black_box(calls - 1))
    }
}

fn prices(c: &mut Criterion) {
    let inputs = inputs();
    // The store, holding the shelf: perfume 1 to 50, each one's offers read just now
    let _db = database::initialize_in_memory();
    catalog::init_catalog().expect("the catalog's tables are made");
    for (i, offers) in inputs.shelf.iter().enumerate() {
        store(i as i64 + 1, offers, Market::Eu, Via::List).expect("the shelf is stored");
    }
    let table: Rates = serde_json::from_str(r#"{"day":"2026-12-01","perEuro":{"EUR":1,"USD":1.16,"RON":5.09,"GBP":0.875}}"#).expect("the rates are read");
    // A list of offers as the store hands it out
    let stored: Vec<Held> = inputs
        .lists
        .iter()
        .map(|list| Held {
            offers: Some(list.offers.clone()),
            at: Some(1_796_126_400),
            seen_at: Some(1_796_126_400),
            fresh: true,
            due: false,
            failures: 0,
            retry_in: 0,
        })
        .collect();
    assert_eq!(answers(&inputs, &stored, &table), ANSWERS, "The answers are not the ones tools/bench/prices.cjs has");
    let Inputs { texts, pages, lists, .. } = inputs;

    c.bench_function("sizes_in_text", |b| {
        b.iter(counted(|i| {
            let found = sizes_in_text(&texts[i % TEXTS], false);
            found.metric.len() + found.ounces.len()
        }))
    });
    c.bench_function("size_in_text", |b| b.iter(counted(|i| size_in_text(&texts[i % TEXTS]))));
    c.bench_function("parse_offers_120", |b| b.iter(counted(|i| parse_offers(&pages[i % PAGES], Market::Us).len())));
    c.bench_function("own_offers_40", |b| b.iter(counted(|i| own_offers(&lists[i % LISTS].offers, &lists[i % LISTS].sold, false).len())));
    c.bench_function("estimate_40", |b| {
        b.iter(counted(|i| {
            let sizes = by_size(&lists[i % LISTS].offers);
            (estimate(&sizes, 45.0).map(|found| found.price), usual_size(&sizes, None))
        }))
    });
    c.bench_function("answer_40", |b| {
        b.iter(counted(|i| answer(i as i64, Some(&stored[i % LISTS]), asked(Some(45.0)), Some(&table), Some(Market::Eu), Via::List).offers.len()))
    });
    c.bench_function("store_40", |b| {
        b.iter(counted(|i| store(1000 + (i % LISTS) as i64, &lists[i % LISTS].offers, Market::Eu, Via::List).expect("the offers are stored")))
    });
    c.bench_function("shelf_50", |b| b.iter(|| answer_shelf(&table)));
}

criterion_group! {
    name = benches;
    config = Criterion::default().warm_up_time(Duration::from_secs(1)).measurement_time(Duration::from_secs(4));
    targets = prices
}
criterion_main!(benches);
