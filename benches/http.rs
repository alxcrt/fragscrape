//! Timings of the http part, comparable with tools/bench/http.cjs (the TypeScript on the same inputs).
//!
//! Each case is one request taken the whole way through the application without a
//! connection ([`App::handle`]): its body read, the limit of `/api` counted, the key
//! checked, the route found, its input read by its rules, and the answer written in the
//! API's envelope with every header. tools/bench/http.cjs takes the same requests through
//! an Express application with the same middleware (`app.handle`), also without a
//! connection, and names its cases the same.
//!
//! The `changes` group has no counterpart there: the TypeScript has no changes (API 3.0).
//! It times what the triggers of catalog/changes.rs cost a listing that is stored again,
//! and one `GET /api/changes` answered from the store through the service's own routes. No
//! route that answers from the store with records or prices is timed yet: the service
//! functions they call are still to be ported, and until then there is nothing to pair
//! with tools/bench/http.cjs.

use std::hint::black_box;
use std::time::Instant;

use criterion::{Criterion, criterion_group, criterion_main};
use fragscrape::api;
use fragscrape::api::middleware::validate;
use fragscrape::api::validation::{Rule, list, number, object, optional, positive_int_param, text, union};
use fragscrape::catalog::source::ListingItem;
use fragscrape::catalog::{catalog, changes};
use fragscrape::config::Config;
use fragscrape::http::{App, Request, Response};
use fragscrape::{database, rt};
use serde::Serialize;
use serde_json::json;

const KEY: &str = "bench-key-0123456789abcdef";

#[derive(Serialize)]
struct Perfume<'a> {
    id: i64,
    name: &'a str,
    brand: &'a str,
    year: u16,
    rating: f64,
    votes: u32,
    limit: i64,
}

#[derive(Serialize)]
struct Matched {
    texts: Vec<String>,
    limit: i64,
}

/// `matchBody` of simple.ts: one text, or several.
fn match_body() -> impl Rule<Out = Matched> {
    let limit = || optional(number().int().min(1).max(10));
    union((
        object(move |o| {
            let one = o.field("text", text().trim().min(1).max(2000));
            let limit = o.field("limit", limit());
            Some(Matched { texts: vec![one?], limit: limit?.unwrap_or(5) })
        }),
        object(move |o| {
            let several = o.field("texts", list(text().trim().min(1).max(2000)).min(1).max(20));
            let limit = o.field("limit", limit());
            Some(Matched { texts: several?, limit: limit?.unwrap_or(5) })
        }),
    ))
}

/// The application of index.ts (the limit of `/api` set out of reach, one key), with three
/// routes written as the routes of simple.ts are.
fn app() -> App {
    let mut config = Config::defaults();
    config.api.api_keys = vec![KEY.to_owned()];
    config.rate_limit.max_requests = u64::from(u32::MAX);
    let mut app = api::without_routes(&config).expect("the settings are valid");
    app.get("/api/perfumes/:id", |request: Request| async move {
        let limit = validate::query(&request, object(|o| o.field("limit", positive_int_param("limit").max(50).default(8))))?;
        let id = validate::params(&request, object(|o| o.field("id", positive_int_param("id"))))?;
        Ok(Response::success(&Perfume { id, name: "Aventus", brand: "Creed", year: 2010, rating: 4.32, votes: 18234, limit }))
    });
    app.post("/api/match", |request: Request| async move { Ok(Response::success(&validate::body(&request, match_body())?)) });
    app.get_now("/api/stats", |_| Ok(Response::success(&json!({ "world": null })).cache_control("private, max-age=3600")));
    app
}

fn get(uri: &str) -> Request {
    Request::get(uri).with_header("host", "localhost").with_header("x-api-key", KEY)
}

fn post(uri: &str, body: &'static str) -> Request {
    Request::post(uri).with_header("host", "localhost").with_header("x-api-key", KEY).with_header("content-type", "application/json").with_body(body)
}

fn bench(c: &mut Criterion) {
    let cases: [(&str, u16, fn() -> Request); 6] = [
        ("get_validated", 200, || get("/api/perfumes/9828?limit=5")),
        ("get_refused", 400, || get("/api/perfumes/abc?limit=5")),
        ("get_plain", 200, || get("/api/stats")),
        ("post_json", 200, || post("/api/match", r#"{"text":"CREED AVENTUS eau de parfum 100ml","limit":3}"#)),
        ("post_json_list", 200, || post("/api/match", r#"{"texts":["Creed Aventus","Dior Sauvage EDT 100 ml","Tom Ford Oud Wood","Chanel No 5"]}"#)),
        ("not_found", 404, || get("/nowhere")),
    ];
    let mut group = c.benchmark_group("http");
    for (name, status, request) in cases {
        group.bench_function(name, |b| {
            b.iter_custom(|iterations| {
                // One application per measurement, as one server has one: its routes and
                // the clients its limit has counted outlive the requests
                let app = app();
                rt::run(async {
                    assert_eq!(app.handle(request()).await.status.as_u16(), status, "{name}");
                    let start = Instant::now();
                    for _ in 0..iterations {
                        black_box(app.handle(black_box(request())).await);
                    }
                    start.elapsed()
                })
            });
        });
    }
    group.finish();
}

/// How many perfumes the catalogue of the `changes` group holds
const PERFUMES: usize = 2000;

fn listed(n: usize, year: i64) -> ListingItem {
    ListingItem {
        path: Some(format!("House-{}/Perfume-{n}", n % 97)),
        image: Some(format!("https://media.example.com/{n}.jpg")),
        name: format!("Perfume {n}"),
        brand: format!("House {}", n % 97),
        variant: Some("Eau de Parfum".to_owned()),
        year: Some(year),
        rating: Some(7.5 + (n % 20) as f64 / 10.0),
        votes: Some(100 + n as i64),
        ..ListingItem::default()
    }
}

/// A catalogue of [`PERFUMES`] perfumes on a database of this thread's own, with the
/// triggers that note changes or without them.
fn catalogue(with_triggers: bool) {
    database::initialize_in_memory();
    catalog::init_catalog().expect("the catalogue's tables");
    if with_triggers {
        changes::init().expect("the triggers");
    }
    for n in 0..PERFUMES {
        catalog::upsert_item(&listed(n, 2020)).expect("a perfume is stored");
    }
}

fn changes(c: &mut Criterion) {
    let mut group = c.benchmark_group("changes");
    for (triggers, with_triggers) in [("without_triggers", false), ("with_triggers", true)] {
        // A listing read again that says what it said: the usual case by far. With the
        // triggers, SQLite compares the columns a record shows and writes nothing more
        group.bench_function(format!("upsert_item_unchanged/{triggers}"), |b| {
            catalogue(with_triggers);
            let again: Vec<ListingItem> = (0..PERFUMES).map(|n| listed(n, 2020)).collect();
            // The votes a listing shows move, and are no change of the record
            let moved: Vec<ListingItem> = again.iter().map(|item| ListingItem { votes: item.votes.map(|votes| votes + 1), ..item.clone() }).collect();
            let mut calls = 0;
            b.iter_custom(|iterations| {
                let start = Instant::now();
                for _ in 0..iterations {
                    let items = if (calls / PERFUMES).is_multiple_of(2) { &moved } else { &again };
                    black_box(catalog::upsert_item(black_box(&items[calls % PERFUMES])).expect("stored"));
                    calls += 1;
                }
                start.elapsed()
            });
            if with_triggers {
                assert_eq!(changes::cursor().expect("a cursor"), 0, "a listing that says the same is no change");
            }
        });
        // A listing whose year is another each time: every call is a change of the record,
        // which the triggers note (one row taken out, one put in)
        group.bench_function(format!("upsert_item_changed/{triggers}"), |b| {
            catalogue(with_triggers);
            let (even, odd): (Vec<ListingItem>, Vec<ListingItem>) = (0..PERFUMES).map(|n| (listed(n, 2020), listed(n, 2021))).unzip();
            let mut calls = 0;
            b.iter_custom(|iterations| {
                let start = Instant::now();
                for _ in 0..iterations {
                    let items = if (calls / PERFUMES).is_multiple_of(2) { &odd } else { &even };
                    black_box(catalog::upsert_item(black_box(&items[calls % PERFUMES])).expect("stored"));
                    calls += 1;
                }
                start.elapsed()
            });
            if with_triggers {
                assert_eq!(changes::cursor().expect("a cursor"), i64::try_from(calls).expect("a count"), "every call is a change");
            }
        });
    }
    // One stretch of 200 changes, asked for as a client asks: counted by the limit of
    // `/api`, its key checked, read from the store and written in the envelope
    group.bench_function("get_changes_200", |b| {
        catalogue(true);
        for n in 0..PERFUMES {
            catalog::upsert_item(&listed(n, 2021)).expect("a perfume changes");
        }
        let mut config = Config::defaults();
        config.api.api_keys = vec![KEY.to_owned()];
        config.rate_limit.max_requests = u64::from(u32::MAX);
        fragscrape::config::set(config.clone());
        let app = api::app(&config).expect("the settings are valid");
        b.iter_custom(|iterations| {
            rt::run(async {
                let first = app.handle(get("/api/changes?since=0&limit=200")).await;
                assert_eq!((first.status.as_u16(), first.text().matches("\"id\":").count()), (200, 200));
                let start = Instant::now();
                for i in 0..iterations {
                    let since = (i % 9) * 200;
                    black_box(app.handle(black_box(get(&format!("/api/changes?since={since}&limit=200")))).await);
                }
                start.elapsed()
            })
        });
    });
    group.finish();
}

criterion_group!(benches, bench, changes);
criterion_main!(benches);
