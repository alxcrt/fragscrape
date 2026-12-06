//! Timings of what a perfume costs as the service answers it, comparable with
//! tools/bench/service_prices.cjs (the TypeScript on the same store).
//!
//! benches/prices.rs times the price book alone: one market's stored offers made into an
//! answer. Here the whole answer is timed, as a route asks for it, with everything it needs
//! in the store and nothing to read: the catalog asked for the perfume, the markets gone
//! through in their order, what is stored of each looked at, the exchange rates read, and
//! the answer made.
//!
//! The store is the same in both files, made by the same sums: 100 perfumes, a server in
//! the US with a way to the EU's shops, 40 offers of each perfume in each market read just
//! now, except that the EU's shops list none of perfumes 51 to 100. A call is a shelf of 50
//! perfumes answered from the market asked first, a shelf of 50 answered from the other
//! market (the first lists none), and one perfume's prices for a size no shop lists.

use std::hint::black_box;
use std::time::Duration;

use criterion::{Criterion, criterion_group, criterion_main};
use fragscrape::catalog::catalog;
use fragscrape::catalog::markets::Market;
use fragscrape::catalog::prices::{Offer, Prices, Via, store};
use fragscrape::catalog::service::{PriceOptions, ShelfItem, prices, shelf};
use fragscrape::catalog::source::ListingItem;
use fragscrape::catalog::upstream::transport;
use fragscrape::config::{self, Config, Offers};
use fragscrape::errors::Error;
use fragscrape::types::Gender;
use fragscrape::{clock, database, js};

const PERFUMES: usize = 100;
const SHELF: usize = 50;
const OFFERS: usize = 40;
/// What the calls answer on this store, as one number: the same in
/// tools/bench/service_prices.cjs, so both files time the same work.
const ANSWERS: i64 = 3_507_055;

const SHOPS_EU: [&str; 8] = ["notino.de", "flaconi.de", "douglas.de", "parfumdreams.de", "easycosmetic.de", "brasty.de", "beautycos.de", "essenza-nobile.de"];
const SHOPS_US: [&str; 8] = ["jomashop.com", "fragrancenet.com", "fragrancex.com", "sephora.com", "macys.com", "maxaroma.com", "breuninger.com", "ulta.com"];
const SIZES: [u32; 11] = [2, 8, 10, 30, 50, 60, 75, 100, 125, 150, 200];
/// What each size costs about, in cents
const ABOUT: [usize; 11] = [900, 2400, 2800, 6500, 9000, 10000, 11500, 13500, 15500, 17500, 21000];

/// A perfume's offers in a market: 40 of them, over every size, at prices about what the
/// size costs (a tenth more in dollars).
fn offers_of(id: usize, market: Market) -> Vec<Offer> {
    let (shops, currency, tenths) = match market {
        Market::Eu => (SHOPS_EU, "EUR", 10),
        Market::Us => (SHOPS_US, "USD", 11),
    };
    (0..OFFERS)
        .map(|k| {
            let at = (id + k * 3) % SIZES.len();
            let cents = ABOUT[at] * (900 + (id * 31 + k * 17) % 201) / 1000 * tenths / 10;
            let shop = shops[(id * 7 + k) % shops.len()];
            Offer {
                shop: shop.to_owned(),
                ml: f64::from(SIZES[at]),
                price: cents as f64 / 100.0,
                currency: currency.to_owned(),
                link: Some(format!("https://www.{shop}/p{id}-{k}.html")),
                title: None,
                verified: None,
            }
        })
        .collect()
}

/// What an answer says, as one number.
fn told(answered: &Prices) -> i64 {
    js::round(answered.estimate.as_ref().map_or(0.0, |found| found.price) * 100.0) as i64 + (answered.sizes.len() + answered.offers.len()) as i64
}

/// A shelf of 50 perfumes, from `first` on.
fn shelf_from(first: usize) -> Vec<ShelfItem> {
    (first..first + SHELF).map(|id| ShelfItem { id: id as i64, ml: None }).collect()
}

/// The shelf's prices in euros, the EU's shops asked first, as one number; a perfume still
/// to be read would show in it.
async fn answer_shelf(items: &[ShelfItem]) -> i64 {
    let answered = shelf(items, Some("EUR"), Some(Market::Eu)).await.expect("the shelf is answered");
    answered.prices.iter().map(|item| told(&item.prices) + if item.pending.is_some() { 1_000_000_000 } else { 0 }).sum()
}

/// One perfume's price in lei for a size no shop lists, as one number.
async fn answer_one(id: usize) -> i64 {
    let options = PriceOptions { ml: Some(45.0), currency: Some("RON".to_owned()), market: None };
    let answered = prices(id as i64, &options, true).await.expect("the prices are answered");
    told(&answered.prices) + if answered.complete { 0 } else { 1_000_000_000 }
}

fn service_prices(c: &mut Criterion) {
    // A server in the US with a way to the EU's shops; nothing is asked of either (a request would be an error)
    let defaults = Config::defaults();
    config::set(Config { offers: Offers { home_market: Market::Us, proxies: [(Market::Eu, "http://127.0.0.1:9".to_owned())].into() }, ..defaults });
    transport::stand_in(|url, _| async move { Err(Error::new(format!("the timing asked for {url}"))) });
    let db = database::initialize_in_memory();
    catalog::init_catalog().expect("the catalog's tables are made");
    for id in 1..=PERFUMES {
        let listed = ListingItem {
            path: Some(format!("House_{}/Perfume_{id}", id % 10)),
            name: format!("Perfume {id}"),
            brand: format!("House {}", id % 10),
            year: Some(2015),
            gender: Some(Gender::Male),
            rating: Some(8.0),
            votes: Some(100),
            ..ListingItem::default()
        };
        assert_eq!(catalog::upsert_item(&listed).expect("the perfume is listed"), id as i64);
        let eu = if id <= SHELF { offers_of(id, Market::Eu) } else { Vec::new() };
        store(id as i64, &eu, Market::Eu, Via::List).expect("the EU's offers are stored");
        store(id as i64, &offers_of(id, Market::Us), Market::Us, Via::List).expect("the US offers are stored");
    }
    db.run(
        "INSERT INTO exchange_rates (base, day, rates, fetched_at) VALUES ('EUR', '2026-12-01', ?, ?)",
        (r#"{"EUR":1,"USD":1.16,"RON":5.09,"GBP":0.875}"#, clock::now_seconds()),
    )
    .expect("the rates are stored");

    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().expect("the runtime starts");
    let local = tokio::task::LocalSet::new();
    let (near, far) = (shelf_from(1), shelf_from(SHELF + 1));
    let answers = local.block_on(&runtime, async {
        let mut answers = answer_shelf(&near).await + answer_shelf(&far).await;
        for id in 1..=SHELF {
            answers += answer_one(id).await;
        }
        answers
    });
    assert_eq!(answers, ANSWERS, "The answers are not the ones tools/bench/service_prices.cjs has");

    c.bench_function("shelf_50", |b| b.iter(|| local.block_on(&runtime, answer_shelf(black_box(&near)))));
    c.bench_function("shelf_50_other_market", |b| b.iter(|| local.block_on(&runtime, answer_shelf(black_box(&far)))));
    let mut calls = 0;
    c.bench_function("prices_one", |b| {
        b.iter(|| {
            calls += 1;
            local.block_on(&runtime, answer_one(black_box(1 + calls % SHELF)))
        })
    });
}

criterion_group! {
    name = benches;
    config = Criterion::default().warm_up_time(Duration::from_secs(1)).measurement_time(Duration::from_secs(4));
    targets = service_prices
}
criterion_main!(benches);
