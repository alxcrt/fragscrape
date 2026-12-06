//! tests/api/prices.test.ts, test for test: `GET /api/perfumes/{id}/prices` and
//! `POST /api/prices`.

use indexmap::IndexMap;
use rusqlite::params;
use serde_json::{Value, json};

use super::{Pages, World, answer_pages, assert_holds, entry, first_source_spent, no_image_worker, no_page, offers, world};
use crate::catalog::markets::Market;
use crate::catalog::prices::{self, Via};
use crate::catalog::service::{self, Asked, MarketState, PriceOptions, ShelfItem};
use crate::catalog::upstream::PageResponse;
use crate::{clock, rt};

/// What every test of this file starts from (the file's `beforeAll` and `beforeEach`).
struct Shop {
    world: World,
    /// The pages asked of the sources
    asked: Pages,
}

fn set_up() -> Shop {
    let world = world();
    no_image_worker();
    let asked = Pages::default();
    // No source answers in these tests: what is stored is all there is
    answer_pages(&asked, |_| no_page());
    Shop { world, asked }
}

impl Shop {
    async fn get(&self, path: &str) -> (u16, Value) {
        let response = self.world.get(path).await;
        (response.status.as_u16(), response.body_json())
    }

    async fn post(&self, body: Value) -> (u16, Value) {
        let response = self.world.post("/api/prices", &body).await;
        (response.status.as_u16(), response.body_json())
    }

    fn asked(&self) -> Vec<String> {
        self.asked.borrow().clone()
    }

    /// No reading of one test lands in the next (the file's `afterEach`)
    async fn done(self) {
        service::offers_idle().await;
    }
}

fn store(id: i64, sized: &[(f64, f64)]) {
    prices::store(id, &offers(sized), Market::Us, Via::List).unwrap();
}

// ---------- GET /api/perfumes/{id}/prices ----------

#[test]
fn answers_from_the_stored_offers_for_the_usual_bottle_or_the_size_asked_for() {
    rt::run(async {
        let shop = set_up();
        let id = entry("Stored");
        store(id, &[(100.0, 140.0), (100.0, 120.0), (50.0, 90.0)]);
        let (status, usual) = shop.get(&format!("/api/perfumes/{id}/prices")).await;
        assert_eq!(status, 200);
        assert_holds(
            &usual,
            &json!({ "success": true, "data": { "id": id, "currency": "USD", "estimate": { "ml": 100, "price": 130, "basis": "shops", "shops": 2 }, "sizes": [{ "ml": 50 }, { "ml": 100 }] } }),
        );
        assert!(usual.get("incomplete").is_none(), "{usual}");
        assert_holds(&shop.get(&format!("/api/perfumes/{id}/prices?ml=50")).await.1["data"]["estimate"], &json!({ "ml": 50, "price": 90 }));
        assert_holds(&shop.get(&format!("/api/perfumes/{id}/prices?ml=7.5")).await.1["data"]["estimate"], &json!({ "ml": 7.5, "basis": "scaled" }));
        assert_eq!(shop.asked(), Vec::<String>::new());
        shop.done().await;
    });
}

#[test]
fn takes_the_currency_in_either_case_and_refuses_one_it_cannot_convert_to() {
    rt::run(async {
        let shop = set_up();
        let id = entry("Converted");
        store(id, &[(100.0, 116.0)]);
        let rates = json!({ "EUR": 1, "USD": 1.16, "RON": 5.09 });
        shop.world
            .db
            .run(
                "INSERT INTO exchange_rates (base, day, rates, fetched_at) VALUES ('EUR', '2026-12-01', ?, ?)",
                params![rates.to_string(), clock::now_seconds()],
            )
            .unwrap();
        let (_, converted) = shop.get(&format!("/api/perfumes/{id}/prices?currency=eur")).await;
        assert_holds(&converted["data"], &json!({ "currency": "EUR", "rateDay": "2026-12-01", "estimate": { "price": 100 } }));
        let (status, refused) = shop.get(&format!("/api/perfumes/{id}/prices?currency=XXX")).await;
        assert_eq!(status, 400);
        assert_holds(&refused, &json!({ "success": false, "code": "invalid_request" }));
        assert!(refused["error"].as_str().unwrap().contains("EUR, RON, USD"), "{refused}");
        shop.done().await;
    });
}

#[test]
fn takes_the_market_in_either_case_says_whose_shops_answered_and_refuses_one_that_is_none() {
    rt::run(async {
        let shop = set_up();
        let id = entry("Market");
        store(id, &[(100.0, 116.0)]);
        let (_, own) = shop.get(&format!("/api/perfumes/{id}/prices?market=US")).await;
        assert_holds(&own["data"], &json!({ "market": "us", "listed": true, "estimate": { "price": 116 } }));
        // No way to the EU's shops is set on this server: its own view answers, and says whose it is
        let (_, other) = shop.get(&format!("/api/perfumes/{id}/prices?market=eu")).await;
        assert_holds(&other["data"], &json!({ "market": "us", "estimate": { "price": 116 } }));
        let (status, refused) = shop.get(&format!("/api/perfumes/{id}/prices?market=asia")).await;
        assert_eq!(status, 400);
        assert_holds(&refused, &json!({ "success": false, "code": "invalid_request" }));
        assert!(refused["error"].as_str().unwrap().contains("market"), "{refused}");
        assert_eq!(shop.asked(), Vec::<String>::new());
        shop.done().await;
    });
}

/// (All but its last line runs today: `every_route_refuses_what_its_rules_refuse_before_the_service_is_asked`.)
#[test]
fn refuses_a_size_or_a_currency_that_is_not_one() {
    rt::run(async {
        let shop = set_up();
        let id = entry("Checked");
        for query in ["ml=abc", "ml=0", "ml=5000", "ml=-3", "currency=EURO", "currency=E1"] {
            assert_eq!(shop.get(&format!("/api/perfumes/{id}/prices?{query}")).await.0, 400, "{query}");
        }
        assert_eq!(shop.get("/api/perfumes/0/prices").await.0, 400);
        assert_eq!(shop.get("/api/perfumes/99999999/prices").await.0, 404);
        shop.done().await;
    });
}

#[test]
fn says_when_the_offers_could_not_be_read_yet_so_that_no_price_is_not_taken_for_final() {
    rt::run(async {
        let shop = set_up();
        let id = entry("Waiting");
        first_source_spent(&shop.world);
        let (status, body) = shop.get(&format!("/api/perfumes/{id}/prices")).await;
        assert_eq!(status, 200);
        assert_holds(&body, &json!({ "success": true, "data": { "id": id, "estimate": null }, "incomplete": true, "retryAfter": 30 }));
        shop.done().await;
    });
}

// ---------- a reading that failed ----------

#[test]
fn is_answered_as_not_final_with_the_time_until_it_is_tried_again() {
    rt::run(async {
        let shop = set_up();
        let id = entry("Failed Reading");
        prices::store_unread(id, Market::Us, Via::List).unwrap();
        let (_, body) = shop.get(&format!("/api/perfumes/{id}/prices")).await;
        assert_holds(&body, &json!({ "success": true, "incomplete": true, "data": { "id": id, "estimate": null } }));
        let retry_after = body["retryAfter"].as_i64().unwrap();
        assert!(retry_after > 6 * 3600 - 10, "{retry_after}");
        assert!(retry_after <= 6 * 3600, "{retry_after}");
        assert_eq!(shop.asked(), Vec::<String>::new());
        shop.done().await;
    });
}

// ---------- a source that rests ----------

#[test]
fn is_answered_as_not_final_with_the_time_until_it_can_be_asked_again() {
    rt::run(async {
        let shop = set_up();
        let id = entry("Resting Source");
        // The source refused a moment ago: nothing is asked of it for half an hour
        answer_pages(&shop.asked, |_| PageResponse { status: 429, body: String::new(), redirect: String::new() });
        assert_holds(&shop.get(&format!("/api/perfumes/{id}/prices")).await.1, &json!({ "incomplete": true, "retryAfter": 30 * 60 }));
        let (_, again) = shop.get(&format!("/api/perfumes/{id}/prices")).await;
        assert_eq!(again["incomplete"], json!(true));
        assert!(again["retryAfter"].as_i64().unwrap() > 29 * 60, "{again}");
        assert_eq!(shop.asked().iter().filter(|url| url.contains("/prices?")).count(), 1);
        // A shelf says the same: nothing of it can be there before the source is asked again
        let (_, shelf) = shop.post(json!({ "items": [{ "id": id }] })).await;
        assert_holds(&shelf, &json!({ "incomplete": true, "data": [{ "id": id, "pending": true }] }));
        assert!(shelf["retryAfter"].as_i64().unwrap() > 29 * 60, "{shelf}");
        // ...unless something else on it is merely being read: then soon
        let other = entry("Resting Source Other");
        shop.world.db.run("UPDATE upstream_state SET value = '0' WHERE key = 'first:paused_until'", []).unwrap();
        first_source_spent(&shop.world);
        assert_holds(&shop.post(json!({ "items": [{ "id": id }, { "id": other }] })).await.1, &json!({ "incomplete": true, "retryAfter": 60 }));
        shop.done().await;
    });
}

// ---------- the market named in a request ----------

#[test]
fn reaches_the_single_price_and_the_shelf_in_lower_case_none_named_is_none() {
    rt::run(async {
        let shop = set_up();
        let id = entry("Passed On");
        store(id, &[(100.0, 116.0)]);
        service::capture_asked();
        shop.get(&format!("/api/perfumes/{id}/prices?market=EU&ml=50")).await;
        let options = PriceOptions { ml: Some(50.0), currency: None, market: Some(Market::Eu) };
        assert_eq!(service::asked().last(), Some(&Asked::Prices { id, options, wait: true }));
        shop.get(&format!("/api/perfumes/{id}/prices?currency=eur")).await;
        let options = PriceOptions { ml: None, currency: Some("EUR".to_owned()), market: None };
        assert_eq!(service::asked().last(), Some(&Asked::Prices { id, options, wait: true }));
        shop.post(json!({ "items": [{ "id": id }], "currency": "EUR", "market": "Us" })).await;
        let items = vec![ShelfItem { id, ml: None }];
        assert_eq!(service::asked().last(), Some(&Asked::Shelf { items: items.clone(), currency: Some("EUR".to_owned()), market: Some(Market::Us) }));
        shop.post(json!({ "items": [{ "id": id }] })).await;
        assert_eq!(service::asked().last(), Some(&Asked::Shelf { items, currency: None, market: None }));
        shop.done().await;
    });
}

// ---------- the readings that wait ----------

#[test]
fn are_at_most_a_thousand_a_shelf_beyond_that_is_asked_for_again_later() {
    rt::run(async {
        let shop = set_up();
        // Nothing can be read: every reading asked for stays queued
        first_source_spent(&shop.world);
        let before = service::offers_queued();
        let ids: Vec<i64> = (0..1040).map(|index| entry(&format!("Queued {index}"))).collect();
        for fifty in ids.chunks(50) {
            shop.post(json!({ "items": fifty.iter().map(|id| json!({ "id": id })).collect::<Vec<_>>() })).await;
        }
        assert!(before < 1000, "{before}");
        assert_eq!(service::offers_queued(), 1000);
        shop.done().await;
    });
}

// ---------- the markets that can be asked ----------

#[test]
fn are_only_this_server_s_own_when_no_proxy_to_another_is_set() {
    rt::run(async {
        let shop = set_up();
        assert_eq!(service::price_markets().unwrap(), IndexMap::from([(Market::Us, MarketState::Open)]));
        shop.done().await;
    });
}

// ---------- POST /api/prices ----------

#[test]
fn answers_a_shelf_in_one_call_in_the_order_given() {
    rt::run(async {
        let shop = set_up();
        let (a, b) = (entry("Shelf A"), entry("Shelf B"));
        store(a, &[(100.0, 140.0)]);
        store(b, &[(50.0, 80.0)]);
        let (status, body) = shop.post(json!({ "items": [{ "id": b, "ml": 50 }, { "id": a }, { "id": 99_999_999 }] })).await;
        assert_eq!(status, 200);
        assert_holds(&body["data"], &json!([{ "id": b, "estimate": { "ml": 50, "price": 80 } }, { "id": a, "estimate": { "ml": 100, "price": 140 } }]));
        assert!(body.get("incomplete").is_none(), "{body}");
        assert_eq!(shop.asked(), Vec::<String>::new());
        shop.done().await;
    });
}

#[test]
fn marks_what_is_still_to_be_read_and_when_to_ask_again() {
    rt::run(async {
        let shop = set_up();
        let (stored, fresh) = (entry("Shelf C"), entry("Shelf D"));
        store(stored, &[(100.0, 140.0)]);
        // The source cannot be asked: the new perfume stays to be read
        first_source_spent(&shop.world);
        let (_, body) = shop.post(json!({ "items": [{ "id": stored }, { "id": fresh }] })).await;
        assert_holds(
            &body,
            &json!({ "incomplete": true, "retryAfter": 60, "data": [{ "id": stored, "estimate": { "price": 140 } }, { "id": fresh, "estimate": null, "pending": true }] }),
        );
        assert!(body["data"][0].get("pending").is_none(), "{body}");
        shop.done().await;
    });
}

/// (Refused before anything is asked of the service: this one needs none of the set-up's stand-ins.)
#[test]
fn refuses_a_list_that_is_empty_too_long_or_misshapen() {
    rt::run(async {
        let world = world();
        let post = async |body: Value| world.post("/api/prices", &body).await.status.as_u16();
        assert_eq!(post(json!({})).await, 400);
        assert_eq!(post(json!({ "items": [] })).await, 400);
        assert_eq!(post(json!({ "items": (1..=51).map(|id| json!({ "id": id })).collect::<Vec<_>>() })).await, 400);
        assert_eq!(post(json!({ "items": [{ "id": "x" }] })).await, 400);
        assert_eq!(post(json!({ "items": [{ "id": 1, "ml": 0 }] })).await, 400);
        assert_eq!(post(json!({ "items": [{ "id": 1 }], "currency": "euros" })).await, 400);
        assert_eq!(post(json!({ "items": [{ "id": 1 }], "market": "moon" })).await, 400);
    });
}

#[test]
fn takes_the_market_for_the_whole_shelf() {
    rt::run(async {
        let shop = set_up();
        let a = entry("Shelf Market");
        store(a, &[(100.0, 140.0)]);
        let (status, body) = shop.post(json!({ "items": [{ "id": a }], "market": "US" })).await;
        assert_eq!(status, 200);
        assert_holds(&body["data"], &json!([{ "id": a, "market": "us", "estimate": { "price": 140 } }]));
        shop.done().await;
    });
}
