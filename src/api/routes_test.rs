//! The routes, asked as a client asks them: a request handed to the application of
//! [`crate::api::app`], over a catalogue in memory.
//!
//! The Jest tests of the routes are ported test for test, each file in a module of its
//! own (`batch`, `matching`, `prices`, `stats`, `web_search`), every test under its Jest
//! name in snake case. Those that reach a part of the service that is not ported yet are
//! written in full and ignored, each naming what it waits for. What stands here beside
//! them is what the Jest tests did not ask: the routes' own refusals, the steps before a
//! route, `mapLimit`, `/health`, the images' first steps, and what API 3.0 adds.

use std::cell::{Cell, RefCell};
use std::future;
use std::rc::Rc;

use http::header::{CACHE_CONTROL, RETRY_AFTER};
use rusqlite::params;
use serde_json::{Value, json};

use super::*;
use crate::api;
use crate::catalog::source::ListingItem;
use crate::catalog::upstream::{PageResponse, transport};
use crate::config;
use crate::database::Db;
use crate::logger::Level;

#[path = "routes_batch_test.rs"]
mod batch;
#[path = "routes_golden_test.rs"]
mod golden;
#[path = "routes_match_test.rs"]
mod matching;
#[path = "routes_prices_test.rs"]
mod prices_of_perfumes;
#[path = "routes_stats_test.rs"]
mod stats;
#[path = "routes_web_search_test.rs"]
mod web_search;

// ---------- what every test here starts from ----------

/// Where the tests' clients reach the service: what image links in answers begin with
const HOST: &str = "127.0.0.1:3000";
const BASE: &str = "http://127.0.0.1:3000";

const KEY: &str = "test-key-0123456789abcdef";

/// The settings of these tests: the defaults, with a limit no test reaches (the Jest
/// tests asked the router alone, with no limit in front of it).
fn settings() -> Config {
    let mut settings = Config::defaults();
    settings.rate_limit.max_requests = 1_000_000;
    settings
}

/// The application, and the catalogue in memory it answers from.
struct World {
    app: App,
    db: Rc<Db>,
}

/// A fresh catalogue in memory and the application over it, with `settings` in force.
fn world_with(settings: Config) -> World {
    config::set(settings.clone());
    let db = database::initialize_in_memory();
    catalog::init_catalog().unwrap();
    changes::init().unwrap();
    transport::set_no_gap(true);
    World { app: api::app(&settings).unwrap(), db }
}

fn world() -> World {
    world_with(settings())
}

impl World {
    async fn ask(&self, request: Request) -> Response {
        self.app.handle(request.with_header("host", HOST)).await
    }

    async fn get(&self, path: &str) -> Response {
        self.ask(Request::get(path)).await
    }

    async fn post(&self, path: &str, body: &Value) -> Response {
        self.ask(Request::post(path).with_json(body)).await
    }
}

/// The pages asked of the sources, in the order asked
type Pages = Rc<RefCell<Vec<String>>>;

/// From now on every page asked of a source is noted in `asked` and answered by `answer`
/// (`transport.get = async (url) => { asked.push(url); return ...; }`).
fn answer_pages(asked: &Pages, answer: impl Fn(&str) -> PageResponse + 'static) {
    let asked = Rc::clone(asked);
    transport::stand_in(move |url, _| {
        asked.borrow_mut().push(url.clone());
        future::ready(Ok(answer(&url)))
    });
}

/// What a source answers that has no such page
fn no_page() -> PageResponse {
    PageResponse { status: 404, body: String::new(), redirect: String::new() }
}

/// A page a source has
fn page(body: &str) -> PageResponse {
    PageResponse { status: 200, body: body.to_owned(), redirect: String::new() }
}

/// The image worker of the Jest tests' mock: it has no model and repairs no glass.
fn no_image_worker() {
    service::image_worker_stand_in(|_, _, _| None, |_, _, _, _| None);
}

/// A perfume as a listing of the first source names it
fn listed(path: &str, name: &str, brand: &str, year: i64) -> ListingItem {
    ListingItem { path: Some(path.to_owned()), name: name.to_owned(), brand: brand.to_owned(), year: Some(year), ..ListingItem::default() }
}

/// Where `actual` does not hold what `expected` names, if anywhere.
fn lacks(actual: &Value, expected: &Value, at: &str) -> Option<String> {
    match (actual, expected) {
        (Value::Object(actual), Value::Object(expected)) => expected.iter().find_map(|(key, wanted)| match actual.get(key) {
            Some(found) => lacks(found, wanted, &format!("{at}.{key}")),
            None => Some(format!("{at}.{key} is missing")),
        }),
        (Value::Array(actual), Value::Array(expected)) => {
            if actual.len() != expected.len() {
                return Some(format!("{at} has {} entries, not {}", actual.len(), expected.len()));
            }
            actual.iter().zip(expected).enumerate().find_map(|(index, (found, wanted))| lacks(found, wanted, &format!("{at}[{index}]")))
        }
        (Value::Number(found), Value::Number(wanted)) => (found.as_f64() != wanted.as_f64()).then(|| format!("{at} is {found}, not {wanted}")),
        (found, wanted) => (found != wanted).then(|| format!("{at} is {found}, not {wanted}")),
    }
}

/// `expect(actual).toMatchObject(expected)`: everything `expected` names is in `actual`
/// with the same value; a list has the same number of entries, each holding its counterpart.
#[track_caller]
fn assert_holds(actual: &Value, expected: &Value) {
    if let Some(fault) = lacks(actual, expected, "") {
        panic!("{fault}\n  in {actual}");
    }
}

/// The ids of the records of a list
fn ids_of(records: &Value) -> Vec<i64> {
    records.as_array().expect("a list of records").iter().map(|record| record["id"].as_i64().expect("a record's id")).collect()
}

/// What a refused request is told: its status and the envelope.
async fn refused(world: &World, request: Request) -> (u16, Value) {
    let response = world.ask(request).await;
    (response.status.as_u16(), response.body_json())
}

// ---------- what a route refuses by itself ----------

#[test]
fn every_route_refuses_what_its_rules_refuse_before_the_service_is_asked() {
    rt::run(async {
        let world = world();
        let gets = [
            ("/api/autocomplete", "q: "),
            ("/api/autocomplete?q=%20", "q: q is required"),
            ("/api/autocomplete?q=cre&limit=51", "limit must be between 1 and 50"),
            ("/api/autocomplete?q=cre&brand=", "brand: "),
            ("/api/match", "text: "),
            ("/api/match?text=%20", "text: text is required"),
            ("/api/match?text=aventus&limit=11", "limit must be between 1 and 10"),
            ("/api/perfumes", "ids: "),
            ("/api/perfumes?ids=1,,2", "ids: ids must be comma-separated numbers"),
            ("/api/perfumes?ids=1,x", "ids: ids must be comma-separated numbers"),
            ("/api/perfumes?ids=1&include=notes,prices", "include.1: include must be one of notes"),
            ("/api/perfumes/0", "Invalid id"),
            ("/api/perfumes/abc", "Invalid id"),
            ("/api/perfumes/7/prices?ml=abc", "ml must be between 0.5 and 2000"),
            ("/api/perfumes/7/prices?ml=0", "ml must be between 0.5 and 2000"),
            ("/api/perfumes/7/prices?ml=5000", "ml must be between 0.5 and 2000"),
            ("/api/perfumes/7/prices?ml=-3", "ml must be between 0.5 and 2000"),
            ("/api/perfumes/7/prices?currency=EURO", "currency: a three-letter currency code, e.g. EUR"),
            ("/api/perfumes/7/prices?currency=E1", "currency: a three-letter currency code, e.g. EUR"),
            ("/api/perfumes/7/prices?market=asia", "market: market must be one of eu, us"),
            ("/api/perfumes/0/prices", "Invalid id"),
            // The query is read before the path, as the TypeScript reads them
            ("/api/perfumes/0/prices?ml=0", "ml must be between 0.5 and 2000"),
            ("/api/brands/Dior?page=501", "page must be between 1 and 500"),
            ("/api/brands/Dior?page=0", "page must be between 1 and 500"),
            ("/api/rankings", "category: "),
            ("/api/rankings?category=kids", "category: "),
            ("/api/rankings?category=mens&page=101", "page must be between 1 and 100"),
            ("/api/rankings?category=mens&limit=0", "limit must be between 1 and 100"),
            ("/api/rankings?category=mens&production=soon", "production: "),
            ("/api/rankings?category=mens&edition=rare", "edition: "),
            ("/api/changes?since=abc", "since: since must be the cursor of an earlier answer, or 0 for every change"),
            ("/api/changes?since=-1", "since: since must be the cursor of an earlier answer, or 0 for every change"),
            ("/api/changes?since=", "since: since must be the cursor of an earlier answer, or 0 for every change"),
            ("/api/changes?limit=0", "limit must be between 1 and 500"),
            ("/api/changes?limit=501", "limit must be between 1 and 500"),
        ];
        for (path, fault) in gets {
            let (status, body) = refused(&world, Request::get(path)).await;
            assert_eq!((status, &body["success"], &body["code"]), (400, &json!(false), &json!("invalid_request")), "{path}: {body}");
            assert!(body["error"].as_str().unwrap().starts_with(fault), "{path}: {body}");
        }
        // More ids than one answer holds
        let many = (1..=51).map(|id| id.to_string()).collect::<Vec<_>>().join(",");
        let (status, body) = refused(&world, Request::get(&format!("/api/perfumes?ids={many}"))).await;
        assert_eq!((status, &body["error"]), (400, &json!("ids: at most 50 ids")));
        // A body that is none, or of another kind, is refused by the kit before any rule reads it
        let (status, body) = refused(&world, Request::post("/api/prices").with_header("content-type", "application/json").with_body("{")).await;
        assert_eq!((status, &body["code"]), (400, &json!("invalid_request")), "{body}");
    });
}

// ---------- the steps before a route, with the real routes behind them ----------

#[test]
fn a_request_is_counted_then_asked_for_its_key_then_read_by_the_rules_of_its_route() {
    rt::run(async {
        clock::mock(1_796_500_000_000);
        let mut settings = settings();
        settings.api.api_keys = vec![KEY.to_owned()];
        settings.rate_limit.max_requests = 3;
        let world = world_with(settings);
        let with_key = |request: Request| request.with_header("x-api-key", KEY);
        // No key: refused before the route has read anything, and counted all the same
        let (status, body) = refused(&world, Request::get("/api/match")).await;
        assert_eq!((status, &body["code"]), (401, &json!("unauthorized")));
        // A key, and an input that will not do: the route's rules say why
        let response = world.ask(with_key(Request::get("/api/match?text=%20"))).await;
        assert_eq!((response.status.as_u16(), response.header("ratelimit-remaining")), (400, Some("1")));
        assert_eq!(response.body_json()["error"], "text: text is required");
        let response = world.ask(with_key(Request::get("/api/changes?since=0"))).await;
        assert_eq!((response.status.as_u16(), response.header("ratelimit-remaining")), (200, Some("0")));
        assert_eq!(response.body_json()["data"], json!({ "changes": [], "cursor": 0, "more": false }));
        // Over the limit, nothing is read at all, and the client is told when to come back
        let response = world.ask(with_key(Request::get("/api/match"))).await;
        assert_eq!((response.status.as_u16(), response.body_json()["code"].as_str()), (429, Some("rate_limited")));
        assert_eq!(response.header(RETRY_AFTER), Some("900"));
        // What is not under /api is neither counted nor asked for a key
        let health = world.get("/health").await;
        assert_eq!((health.header("ratelimit-limit"), health.header("www-authenticate")), (None, None));
    });
}

#[test]
fn what_no_route_answers_is_not_found_in_the_envelope_of_the_api() {
    rt::run(async {
        clock::stand_still(1_796_500_000_000);
        let world = world();
        for (request, named) in [
            (Request::get("/api/nothing?x=1"), "/api/nothing?x=1"),
            (Request::get("/api/perfumes/7/prices/history"), "/api/perfumes/7/prices/history"),
            (Request::post("/api/changes/1"), "/api/changes/1"),
            // An image of a kind that is not made, and one with no kind or no id
            (Request::get("/images/7.gif"), "/images/7.gif"),
            (Request::get("/images/7"), "/images/7"),
            (Request::get("/images/.jpg"), "/images/.jpg"),
        ] {
            let (status, body) = refused(&world, request).await;
            assert_eq!(status, 404, "{named}");
            assert_eq!(
                body,
                json!({ "success": false, "code": "not_found", "error": format!("Route {named} not found"), "timestamp": "2026-12-05T19:46:40.000Z" }),
                "{named}"
            );
        }
        // A path that has a route, asked with another method: the kit names the methods it
        // takes (the TypeScript answered 404 here too; src/http/mod.rs says why not)
        for (request, allowed) in [
            (Request::post("/api/perfumes"), "GET, HEAD, OPTIONS"),
            (Request::get("/api/prices"), "POST, OPTIONS"),
            (Request::post("/health"), "GET, HEAD, OPTIONS"),
        ] {
            let response = world.ask(request).await;
            assert_eq!((response.status.as_u16(), response.header("allow")), (405, Some(allowed)));
        }
    });
}

// ---------- mapLimit ----------

/// What `map_limit` was seen doing: how many items were in work at once at most, and the
/// order in which they were begun.
#[derive(Default)]
struct Seen {
    at_once: Cell<usize>,
    most: Cell<usize>,
    begun: RefCell<Vec<u64>>,
}

impl Seen {
    fn begin(&self, item: u64) {
        self.begun.borrow_mut().push(item);
        self.at_once.set(self.at_once.get() + 1);
        self.most.set(self.most.get().max(self.at_once.get()));
    }

    fn end(&self) {
        self.at_once.set(self.at_once.get() - 1);
    }
}

#[test]
fn map_limit_works_on_three_at_a_time_and_answers_in_the_order_asked() {
    rt::run_paused(async {
        let seen = Rc::new(Seen::default());
        // The later an item, the sooner it is done: the answers still come in the order asked
        let work = {
            let seen = Rc::clone(&seen);
            move |item: u64| {
                let seen = Rc::clone(&seen);
                async move {
                    seen.begin(item);
                    rt::sleep(100 - item * 10).await;
                    seen.end();
                    Ok(item * 2)
                }
            }
        };
        let answers = map_limit((1..=8).collect(), MATCHES_AT_A_TIME, work).await.unwrap();
        assert_eq!(answers, [2, 4, 6, 8, 10, 12, 14, 16]);
        assert_eq!(seen.most.get(), 3);
        // Each worker takes the next item when it is done with its own: the third worker
        // (the quickest of the first three) takes the fourth item, and so on
        assert_eq!(*seen.begun.borrow(), [1, 2, 3, 4, 5, 6, 7, 8]);
        // Fewer items than workers, and none at all
        let few = map_limit(vec![5_u64, 6], 3, |item| async move { Ok(item + 1) }).await.unwrap();
        assert_eq!(few, [6, 7]);
        let none: Vec<u64> = map_limit(Vec::<u64>::new(), 3, |item| async move { Ok(item) }).await.unwrap();
        assert!(none.is_empty());
    });
}

#[test]
fn map_limit_fails_with_the_first_failure_and_lets_what_was_begun_come_to_its_end() {
    rt::run_paused(async {
        let seen = Rc::new(Seen::default());
        let ended = Rc::new(RefCell::new(Vec::new()));
        let work = {
            let (seen, ended) = (Rc::clone(&seen), Rc::clone(&ended));
            move |item: u64| {
                let (seen, ended) = (Rc::clone(&seen), Rc::clone(&ended));
                async move {
                    seen.begin(item);
                    rt::sleep(item * 10).await;
                    ended.borrow_mut().push(item);
                    if item == 2 { Err(Error::not_found(format!("Item {item}"))) } else { Ok(item) }
                }
            }
        };
        let failed = map_limit((1..=6).collect(), 3, work).await.unwrap_err();
        assert_eq!(failed.to_string(), "Item 2 not found");
        // The worker that failed takes no more; the others are not cut short, and go on
        // through the rest of the list as `mapLimit`'s do
        rt::advance(1000).await;
        rt::settle().await;
        assert_eq!(*ended.borrow(), [1, 2, 3, 4, 5, 6]);
        assert_eq!(*seen.begun.borrow(), [1, 2, 3, 4, 5, 6]);
    });
}

// ---------- API 3.0: the ids the catalogue lacks ----------

#[test]
fn the_ids_an_answer_has_nothing_for_are_named_once_in_the_order_asked() {
    let lacking = |asked: &[f64], answered: &[i64]| missing(asked.iter().copied(), answered.iter().copied());
    assert_eq!(lacking(&[3.0, 1.0, 2.0], &[3, 1, 2]), Vec::<f64>::new());
    assert_eq!(lacking(&[9.0, 3.0, 8.0, 1.0, 7.0], &[3, 1]), [9.0, 8.0, 7.0]);
    assert_eq!(lacking(&[4.0, 5.0], &[]), [4.0, 5.0]);
    // A shelf may name a perfume twice: one the catalogue lacks is named once
    assert_eq!(lacking(&[9.0, 2.0, 9.0, 2.0], &[2, 2]), [9.0]);
    // A number no perfume can have is asked of nobody, and named as it was read
    assert_eq!(lacking(&[1e20, 2.0], &[2]), [1e20]);
    assert_eq!(js::json(&lacking(&[1e20, 0.0, 12.0], &[])), "[100000000000000000000,0,12]");
    assert_eq!(
        [0.0, 12.0, 9_007_199_254_740_991.0, 1e20, 9_007_199_254_740_992.0].map(catalogue_id),
        [Some(0), Some(12), Some(9_007_199_254_740_991), None, None]
    );
}

// ---------- API 3.0: GET /api/changes ----------

#[test]
fn the_changes_are_read_in_stretches_from_a_cursor_as_a_client_keeps_one() {
    rt::run(async {
        clock::stand_still(1_796_500_000_000);
        let world = world();
        // A client that begins: nothing to fetch, and the cursor of the present
        let begun = world.get("/api/changes").await;
        assert_eq!(begun.status, 200);
        assert_eq!(begun.text(), r#"{"success":true,"data":{"changes":[],"cursor":0,"more":false},"timestamp":"2026-12-05T19:46:40.000Z"}"#);
        // Seven perfumes are listed, and five of them are then named anew
        let ids: Vec<i64> = (1..=7).map(|n| catalog::upsert_item(&listed(&format!("Dior/p{n}"), &format!("Perfume {n}"), "Dior", 2020)).unwrap()).collect();
        for n in 1..=5 {
            catalog::upsert_item(&listed(&format!("Dior/p{n}"), &format!("Perfume {n} Intense"), "Dior", 2020)).unwrap();
        }
        world.db.run("UPDATE catalog SET similar = '[]' WHERE id = ?", params![ids[1]]).unwrap();
        // A perfume new to the catalogue is no change; the five are, oldest first
        let first = world.get("/api/changes?since=0&limit=2").await.body_json();
        assert_holds(&first["data"], &json!({ "changes": [{ "id": ids[0], "kinds": ["record"] }, { "id": ids[1], "kinds": ["record"] }], "more": true }));
        let mut cursor = first["data"]["cursor"].as_i64().unwrap();
        let mut read = ids_of(&first["data"]["changes"]);
        let mut answers = 1;
        while answers < 10 {
            let next = world.get(&format!("/api/changes?since={cursor}&limit=2")).await.body_json();
            read.extend(ids_of(&next["data"]["changes"]));
            cursor = next["data"]["cursor"].as_i64().unwrap();
            answers += 1;
            if next["data"]["more"] == json!(false) {
                break;
            }
        }
        // No change is left out. The second perfume, whose two changes lie apart, is named
        // in the stretch of each
        assert_eq!((read, answers), (vec![ids[0], ids[1], ids[2], ids[3], ids[4], ids[1]], 3));
        // In one stretch that holds both, it is one entry, at the place of its latest change
        let whole = world.get("/api/changes?since=0").await.body_json();
        assert_eq!(ids_of(&whole["data"]["changes"]), [ids[0], ids[2], ids[3], ids[4], ids[1]]);
        assert_holds(&whole["data"]["changes"][4], &json!({ "id": ids[1], "kinds": ["record", "details"], "seq": cursor }));
        assert_holds(&whole["data"], &json!({ "cursor": cursor, "more": false }));
        // Read to the end: nothing more, and the cursor stays
        let rest = world.get(&format!("/api/changes?since={cursor}")).await.body_json();
        assert_eq!(rest["data"], json!({ "changes": [], "cursor": cursor, "more": false }));
        // A cursor this catalogue never gave (another database, or one restored from an
        // older copy): begin again
        let ahead = world.get(&format!("/api/changes?since={}", cursor + 1)).await.body_json();
        assert_eq!(ahead["data"], json!({ "changes": [], "cursor": cursor, "more": false, "reset": true }));
        let far = world.get("/api/changes?since=99999999999999999999999").await.body_json();
        assert_eq!(far["data"], json!({ "changes": [], "cursor": cursor, "more": false, "reset": true }));
        // Nothing here is to be asked again later, and nothing else stands in the envelope
        let keys: Vec<&String> = rest.as_object().unwrap().keys().collect();
        assert_eq!(keys, ["success", "data", "timestamp"]);
    });
}

// ---------- GET /api/stats ----------

/// The TypeScript sets the header before it asks for the counts, so an answer that fails
/// carries it too: a client may keep "Internal Server Error" for an hour. Kept as it is.
#[test]
fn a_stats_answer_that_fails_may_be_kept_for_an_hour_as_well() {
    rt::run(async {
        logger::capture();
        let world = world();
        database::fail_when(|_| Some(Error::new("the database is gone")));
        let failed = world.get("/api/stats").await;
        database::fail_never();
        assert_eq!((failed.status.as_u16(), failed.header(CACHE_CONTROL)), (500, Some("private, max-age=3600")));
        assert_eq!(failed.body_json()["error"], "Internal Server Error");
        assert_eq!(logger::captured_at(Level::Error).len(), 1);
    });
}

// ---------- /health ----------

#[test]
fn health_says_503_in_three_keys_when_it_cannot_be_put_together() {
    rt::run(async {
        clock::stand_still(1_796_500_000_000);
        logger::capture();
        let world = world();
        database::fail_when(|_| Some(Error::new("the database is gone")));
        let unhealthy = world.get("/health").await;
        database::fail_never();
        assert_eq!(unhealthy.status, 503);
        assert_eq!(unhealthy.text(), r#"{"status":"error","timestamp":"2026-12-05T19:46:40.000Z","error":"Health check failed"}"#);
        // A monitor is told when to look again, like everyone who is told to come back later
        assert_eq!(unhealthy.header(RETRY_AFTER), Some("60"));
        let logged = logger::captured_at(Level::Error);
        assert_eq!(logged.len(), 1);
        assert!(logged[0].starts_with("Health check error: "), "{logged:?}");
        // The service goes on answering
        assert_eq!(world.get("/api/changes").await.status, 200);
    });
}

#[test]
fn health_names_what_a_monitor_needs_in_the_order_of_the_typescript() {
    rt::run(async {
        clock::stand_still(1_796_500_000_000);
        let mut settings = settings();
        settings.api.api_keys = vec![KEY.to_owned()];
        let world = world_with(settings);
        // Public: no key is asked for
        let healthy = world.get("/health").await;
        assert_eq!(healthy.status, 200);
        let body = healthy.body_json();
        let keys: Vec<&String> = body.as_object().unwrap().keys().collect();
        // No web search is set up here: `priceSearch` is left out, as `undefined` is
        assert_eq!(keys, ["status", "timestamp", "uptime", "database", "apiKeyRequired", "imageQueue", "priceMarkets", "priceQueue", "apiVersion"]);
        assert_holds(
            &body,
            &json!({
                "status": "healthy",
                "timestamp": "2026-12-05T19:46:40.000Z",
                "database": { "status": "ok" },
                "apiKeyRequired": true,
                "imageQueue": 0,
                "priceMarkets": { "us": "open" },
                "priceQueue": 0,
                "apiVersion": API_VERSION,
            }),
        );
        let uptime = &body["uptime"];
        let seconds = uptime["seconds"].as_u64().unwrap();
        assert_eq!(uptime["readable"], json!(format!("{}h {}m", seconds / 3600, seconds % 3600 / 60)));
        // With a key for the search set, its state is said between the markets and the queue
        let mut searching = settings_with_search();
        searching.api.api_keys.clear();
        let world = world_with(searching);
        let body = world.get("/health").await.body_json();
        let keys: Vec<&String> = body.as_object().unwrap().keys().collect();
        assert_eq!(keys[6..9], ["priceMarkets", "priceSearch", "priceQueue"]);
        assert_holds(&body, &json!({ "apiKeyRequired": false, "priceSearch": "open" }));
    });
}

/// The settings with a way to the EU's shops and a key for the web search
/// (`OFFERS_EU_PROXY`, `AI_GATEWAY_API_KEY` of tests/catalog/webSearch.test.ts).
fn settings_with_search() -> Config {
    let mut settings = settings();
    settings.offers.proxies.insert(Market::Eu, "http://100.64.0.9:8888".to_owned());
    settings.price_search.key = Some("test-key-that-is-long-enough-0123456789".to_owned());
    settings
}

// ---------- the images ----------

#[test]
fn an_image_whose_id_is_no_number_is_refused_and_counted_by_no_limit() {
    rt::run(async {
        let world = world();
        for path in ["/images/abc.webp", "/images/x1.png?w=200", "/images/-.jpg", "/images/NaN.avif"] {
            let response = world.get(path).await;
            assert_eq!((response.status.as_u16(), response.body_json()["error"].as_str()), (400, Some("Invalid image id")), "{path}");
            assert_eq!(response.header("ratelimit-limit"), None, "{path}");
        }
    });
}

#[test]
fn the_image_limits_count_the_visitor_cloudflare_names_or_else_the_client() {
    let request = Request::get("/images/1.webp").with_header("cf-connecting-ip", "203.0.113.9");
    assert_eq!(visitor(&request), Key::of("127.0.0.1"));

    let from = |lines: &[&str]| {
        let mut request = lines.iter().fold(Request::get("/images/1.webp"), |request, line| request.with_header("cf-connecting-ip", line));
        request.set_trust(Rc::new(crate::http::Trust::Hops(1)));
        request
    };
    assert_eq!(visitor(&from(&[])), Key::of("127.0.0.1"));
    assert_eq!(visitor(&from(&["203.0.113.9"])), Key::of("203.0.113.9"));
    assert_eq!(visitor(&from(&["2001:DB8::1"])), visitor(&from(&["2001:db8::2"])));
    assert_eq!(visitor(&from(&[""])), Key::of("127.0.0.1"));
    assert_eq!(visitor(&from(&["203.0.113.9", "198.51.100.7"])), Key::of("127.0.0.1"));
}

#[test]
fn a_link_names_the_picture_it_is_given_when_its_t_is_the_render_time_written_out() {
    let names = |query: &str, version: &str| names_version(&Request::get(&format!("/images/1.webp{query}")), version);
    assert!(names("?t=1796500000", "1796500000"));
    assert!(!names("?t=1796400000", "1796500000"));
    assert!(!names("", "1796500000"));
    assert!(!names("?t=", "1796500000"));
    // `String(req.query.t ?? '')` of what Express reads: a list is joined with commas
    assert!(!names("?t=1796500000&t=1796500000", "1796500000"));
    assert!(names("?t=1&t=2", "1,2"));
    assert!(names("?t[a]=1", "[object Object]"));
    // A picture without a render time is never "current" (the route asks for one first);
    // only then would no `t` be the same as its empty version
    assert!(names("", ""));
    assert_eq!(
        [image_size(&Request::get("/images/1.webp?size=xl")), image_size(&Request::get("/images/1.webp?size=large"))],
        [ImageSize::Xl, ImageSize::Large]
    );
    assert_eq!([image_size(&Request::get("/images/1.webp?size=huge")), image_size(&Request::get("/images/1.webp"))], [ImageSize::Small, ImageSize::Small]);
    assert_eq!(content_type("image/webp").unwrap(), "image/webp");
    assert_eq!(content_type("image/x-new").unwrap(), "image/x-new");
    assert!(content_type("image/\n").is_err());
}

#[test]
fn a_stored_cut_out_is_served_for_other_sites_and_not_again_to_who_holds_it() {
    rt::run(async {
        let world = world();
        no_image_worker();
        let id = catalog::upsert_item(&listed("Creed/aventus", "Aventus", "Creed", 2010)).unwrap();
        catalog::set_image(id, 240, "image/webp", b"a cut-out").unwrap();
        catalog::set_image_meta(id, None, Some("pinned"), None, None).unwrap();
        catalog::set_image_pinned(id, Some("fixture")).unwrap();
        world.db.run("UPDATE image_meta SET rendered_at = '2026-12-01 10:00:00' WHERE id = ?", params![id]).unwrap();
        let rendered = clock::parse("2026-12-01T10:00:00Z").unwrap() / 1000;

        let first = world.get(&format!("/images/{id}.webp")).await;
        assert_eq!((first.status.as_u16(), &first.body[..]), (200, &b"a cut-out"[..]));
        assert_eq!(first.header("content-type"), Some("image/webp"));
        assert_eq!(first.header("cross-origin-resource-policy"), Some("cross-origin"));
        // A saved link without the render time is kept briefly; one that names it, for a day
        assert_eq!(first.header(CACHE_CONTROL), Some("public, max-age=300"));
        let tag = format!("\"{id}-final-small-{rendered}\"");
        assert_eq!(first.header("etag"), Some(tag.as_str()));
        let current = world.get(&format!("/images/{id}.webp?t={rendered}")).await;
        assert_eq!(current.header(CACHE_CONTROL), Some("public, max-age=86400"));
        // Stored images are served without limit: none is counted
        assert_eq!(first.header("ratelimit-limit"), None);

        // Who holds this very picture is told so, wherever Express's `req.fresh` says it
        let held = world.ask(Request::get(&format!("/images/{id}.webp")).with_header("if-none-match", &tag)).await;
        assert_eq!((held.status.as_u16(), held.body.len(), held.header("etag")), (304, 0, Some(tag.as_str())));
        assert_eq!(held.header(CACHE_CONTROL), Some("public, max-age=300"));
        let weak = world.ask(Request::get(&format!("/images/{id}.webp")).with_header("if-none-match", &format!("W/{tag}, \"other\""))).await;
        assert_eq!(weak.status, 304);
        // ... and not when the client asks for it anew, or holds another
        let anew = Request::get(&format!("/images/{id}.webp")).with_header("if-none-match", &tag).with_header("cache-control", "no-cache");
        assert_eq!(world.ask(anew).await.status, 200);
        let other = world.ask(Request::get(&format!("/images/{id}.webp")).with_header("if-none-match", "\"1-final-small-1\"")).await;
        assert_eq!(other.status, 200);

        // No such perfume, and an id that is none
        assert_eq!(world.get("/images/999999.webp").await.status, 404);
        assert_eq!(world.get("/images/0.webp").await.body_json()["error"], "Invalid image id");
        let misshapen = world.get(&format!("/images/{id}.webp?w=wide")).await;
        assert_eq!((misshapen.status.as_u16(), misshapen.body_json()["error"].as_str()), (400, Some("w must be a width in pixels")));
    });
}

// ---------- API 3.0, where it goes through the service ----------

/// A perfume of the house Dior, as the price tests of the TypeScript list theirs
fn entry(name: &str) -> i64 {
    catalog::upsert_item(&listed(&format!("Dior/{name}"), name, "Dior", 2015)).unwrap()
}

/// Offers of American shops: a bottle size and what is asked for it, each at a shop of its own
fn offers(sized: &[(f64, f64)]) -> Vec<prices::Offer> {
    sized
        .iter()
        .enumerate()
        .map(|(index, (ml, price))| prices::Offer {
            shop: format!("shop{index}.com"),
            ml: *ml,
            price: *price,
            currency: "USD".to_owned(),
            link: None,
            title: None,
            verified: None,
        })
        .collect()
}

/// The first source's share of the minute is used up: nothing can be read of it now
fn first_source_spent(world: &World) {
    for _ in 0..12 {
        world.db.run("INSERT INTO upstream_requests (source, at) VALUES (?, ?)", params!["first", clock::now_seconds()]).unwrap();
    }
}

#[test]
fn the_ids_the_catalogue_lacks_are_named_beside_the_answer_in_the_order_asked() {
    rt::run(async {
        let world = world();
        no_image_worker();
        answer_pages(&Pages::default(), |_| no_page());
        let (a, b) = (entry("Missing A"), entry("Missing B"));
        prices::store(a, &offers(&[(100.0, 140.0)]), Market::Us, prices::Via::List).unwrap();
        prices::store(b, &offers(&[(50.0, 80.0)]), Market::Us, prices::Via::List).unwrap();

        let batch = world.get(&format!("/api/perfumes?ids=99999998,{b},99999999,{a},99999998,99999999999999999999")).await.body_json();
        assert_eq!(ids_of(&batch["data"]), [b, a]);
        assert_eq!(js::json(&batch["missing"]), "[99999998,99999999,100000000000000000000]");
        let keys: Vec<&String> = batch.as_object().unwrap().keys().collect();
        assert_eq!(keys, ["success", "data", "missing", "timestamp"]);
        // Nothing lacking: nothing said, as in API 2.12
        let whole = world.get(&format!("/api/perfumes?ids={a},{b}")).await.body_json();
        assert!(whole.get("missing").is_none(), "{whole}");

        let shelf = world
            .post("/api/prices", &json!({ "items": [{ "id": 99_999_999 }, { "id": b, "ml": 50 }, { "id": 99_999_998 }, { "id": a }, { "id": 99_999_999 }] }))
            .await
            .body_json();
        assert_eq!(ids_of(&shelf["data"]), [b, a]);
        assert_eq!(shelf["missing"], json!([99_999_999, 99_999_998]));
        let keys: Vec<&String> = shelf.as_object().unwrap().keys().collect();
        assert_eq!(keys, ["success", "data", "missing", "pricingRevision", "timestamp"]);
        let whole = world.post("/api/prices", &json!({ "items": [{ "id": a }, { "id": b }, { "id": a }] })).await.body_json();
        assert!(whole.get("missing").is_none(), "{whole}");
        service::offers_idle().await;
    });
}

#[test]
fn a_price_answer_says_which_pricing_made_it_and_when_to_ask_again_in_the_header_too() {
    rt::run(async {
        let world = world();
        no_image_worker();
        answer_pages(&Pages::default(), |_| no_page());
        let (stored, waiting) = (entry("Revision Stored"), entry("Revision Waiting"));
        prices::store(stored, &offers(&[(100.0, 140.0)]), Market::Us, prices::Via::List).unwrap();
        first_source_spent(&world);

        // Final: the revision, no word of asking again, and so no header
        let one = world.get(&format!("/api/perfumes/{stored}/prices")).await;
        let body = one.body_json();
        assert_eq!(body["pricingRevision"], json!(prices::REVISION));
        let keys: Vec<&String> = body.as_object().unwrap().keys().collect();
        assert_eq!(keys, ["success", "data", "pricingRevision", "timestamp"]);
        assert!(body["data"].get("pending").is_none(), "{body}");
        assert_eq!(one.header(RETRY_AFTER), None);

        // Not final: the perfume says so itself, and the header says the envelope's seconds
        let one = world.get(&format!("/api/perfumes/{waiting}/prices")).await;
        let body = one.body_json();
        assert_holds(
            &body,
            &json!({ "incomplete": true, "retryAfter": 30, "pricingRevision": prices::REVISION, "data": { "id": waiting, "estimate": null, "pending": true } }),
        );
        let keys: Vec<&String> = body.as_object().unwrap().keys().collect();
        assert_eq!(keys, ["success", "data", "incomplete", "retryAfter", "pricingRevision", "timestamp"]);
        // `pending` is the last key of the data: everything before it is the 2.12 answer
        assert_eq!(body["data"].as_object().unwrap().keys().next_back().map(String::as_str), Some("pending"));
        assert_eq!(one.header(RETRY_AFTER), Some("30"));

        let shelf = world.post("/api/prices", &json!({ "items": [{ "id": stored }, { "id": waiting }] })).await;
        let body = shelf.body_json();
        assert_holds(&body, &json!({ "incomplete": true, "retryAfter": 60, "pricingRevision": prices::REVISION }));
        assert_eq!(shelf.header(RETRY_AFTER), Some("60"));
        let shelf = world.post("/api/prices", &json!({ "items": [{ "id": stored }] })).await;
        assert_eq!((shelf.body_json()["pricingRevision"].as_i64(), shelf.header(RETRY_AFTER)), (Some(prices::REVISION), None));
        service::offers_idle().await;
    });
}

#[test]
fn a_source_that_cannot_be_asked_now_says_when_to_come_back() {
    rt::run(async {
        let world = world();
        no_image_worker();
        answer_pages(&Pages::default(), |_| no_page());
        let id = catalog::upsert_item(&listed("Dior/busy", "Busy", "Dior", 2015)).unwrap();
        first_source_spent(&world);
        // The page cannot be read while the source's share is used up: 503, and when to ask again
        let busy = world.get(&format!("/api/perfumes/{id}")).await;
        assert_eq!((busy.status.as_u16(), busy.body_json()["code"].as_str()), (503, Some("unavailable")));
        assert_eq!(busy.header(RETRY_AFTER), Some("60"));
    });
}
