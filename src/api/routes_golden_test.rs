//! The answers of API 2.12, as the TypeScript's own routes gave them
//! (tests/golden/routes/answers.json, written by tools/golden/routes.cjs), beside what
//! these routes answer to the same requests over the same catalogue: an API 2.12 answer is
//! exactly an API 3.0 answer without what 3.0 adds, key for key and in the same order.

use std::collections::HashSet;

use http::header::RETRY_AFTER;
use serde_json::{Map, Value, json};

use super::{Pages, World, answer_pages, listed, no_image_worker, no_page, offers, world};
use crate::catalog::markets::Market;
use crate::catalog::prices::{self, Via};
use crate::catalog::source::{ListingItem, perfume_url};
use crate::catalog::{catalog, service};
use crate::database::StoredPerfume;
use crate::http::Request;
use crate::types::{Gender, NotePyramid, Perfume};
use crate::{clock, js, rt};

/// The moment the generator's clock stands at
const NOW: i64 = 1_796_500_000_000;

fn cases() -> Vec<Value> {
    let file = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/golden/routes/answers.json");
    serde_json::from_str(&std::fs::read_to_string(file).expect("the golden answers are there")).expect("the golden answers are JSON")
}

/// The catalogue the generator writes, in its order.
fn catalogue() -> World {
    clock::stand_still(NOW);
    let world = world();
    let aventus = catalog::upsert_item(&ListingItem {
        gender: Some(Gender::Male),
        rating: Some(8.4),
        votes: Some(9000),
        ..listed("Creed/Aventus", "Aventus", "Creed", 2010)
    })
    .unwrap();
    let sauvage = catalog::upsert_item(&ListingItem {
        variant: Some("Eau de Parfum".to_owned()),
        rating: Some(8.0),
        votes: Some(500),
        ..listed("Dior/Sauvage-Eau-de-Parfum", "Sauvage", "Dior", 2018)
    })
    .unwrap();
    let homme = catalog::upsert_item(&ListingItem { year: None, ..listed("Dior/Homme-Intense-2011", "Homme Intense (2011)", "Dior", 0) }).unwrap();
    let fahrenheit = catalog::upsert_item(&listed("Dior/Fahrenheit", "Fahrenheit", "Dior", 1988)).unwrap();
    assert_eq!([aventus, sauvage, homme, fahrenheit], [1, 2, 3, 4]);
    catalog::set_similar(aventus, &[]).unwrap();
    prices::store(aventus, &offers(&[(100.0, 140.0), (100.0, 120.0), (50.0, 90.0)]), Market::Us, Via::List).unwrap();
    prices::store(sauvage, &offers(&[(60.0, 95.0)]), Market::Us, Via::List).unwrap();
    world
}

/// What stands in for the sources, the stored pages and the image worker, as in the generator
fn stand_ins() {
    let page = perfume_url("Creed/Aventus");
    service::stored_perfume_stand_in(move |url| {
        let level = |names: &[&str]| names.iter().map(|name| (*name).to_owned()).collect();
        let notes = NotePyramid { top: level(&["Pineapple", "Bergamot"]), heart: level(&["Birch"]), base: level(&["Musk", "Oakmoss"]) };
        let perfume = Perfume { name: "Aventus".to_owned(), brand: "Creed".to_owned(), url: page.clone(), notes: Some(notes), ..Perfume::default() };
        (url == page).then_some(StoredPerfume { perfume, age_seconds: 0.0 })
    });
    no_image_worker();
    answer_pages(&Pages::default(), |_| no_page());
}

fn request_of(case: &Value) -> Request {
    let asked = &case["request"];
    let path = asked["path"].as_str().expect("a path");
    match asked["method"].as_str() {
        Some("POST") => Request::post(path).with_json(&asked["body"]),
        _ => Request::get(path),
    }
}

/// Take what API 3.0 adds to a record out of every record of `value`, each of which has it.
fn without_record_additions(value: &mut Value) {
    match value {
        Value::Object(object) => {
            if object.contains_key("imageStatus") {
                let label = object.shift_remove("label");
                let picture = object.shift_remove("picture");
                assert!(matches!(label, Some(Value::String(_))), "a record without its label: {object:?}");
                assert!(matches!(picture, Some(Value::Object(_))), "a record without its picture: {object:?}");
            }
            object.values_mut().for_each(without_record_additions);
        }
        Value::Array(list) => list.iter_mut().for_each(without_record_additions),
        _ => {}
    }
}

/// The ids a request asked for, in its order: of a batch (`?ids=`) or of a shelf (`items`).
fn ids_asked(case: &Value) -> Option<Vec<f64>> {
    let asked = &case["request"];
    let path = asked["path"].as_str()?;
    if let Some(query) = path.strip_prefix("/api/perfumes?ids=") {
        let ids = query.split('&').next()?;
        return Some(ids.split(',').map(js::to_number).collect());
    }
    let items = (path == "/api/prices").then(|| asked["body"]["items"].as_array()).flatten()?;
    Some(items.iter().filter_map(|item| item["id"].as_f64()).collect())
}

/// What API 3.0 says beside `answer`, checked and taken out: what is left is to be the
/// answer of API 2.12.
fn without_additions(case: &Value, mut answer: Map<String, Value>) -> Value {
    let path = case["request"]["path"].as_str().unwrap_or_default();
    let one_price = path.starts_with("/api/perfumes/") && path.split('?').next().is_some_and(|path| path.ends_with("/prices"));
    let answered = answer.get("success") == Some(&json!(true));

    // `missing`: the ids asked that the answer has nothing for, once each, in the order asked
    let missing = answer.shift_remove("missing");
    match ids_asked(case).filter(|_| answered) {
        Some(asked) => {
            let found: HashSet<u64> = answer["data"].as_array().expect("a list").iter().filter_map(|one| one["id"].as_f64()).map(f64::to_bits).collect();
            let mut lacking: Vec<f64> = Vec::new();
            for id in asked {
                if !found.contains(&id.to_bits()) && !lacking.contains(&id) {
                    lacking.push(id);
                }
            }
            let expected = (!lacking.is_empty()).then(|| serde_json::from_str::<Value>(&js::json(&lacking)).expect("a list of numbers"));
            assert_eq!(missing, expected, "{path}");
        }
        None => assert_eq!(missing, None, "{path}"),
    }

    // `pricingRevision`: on both price answers, and nowhere else
    let revision = answer.shift_remove("pricingRevision");
    let priced = answered && (one_price || path == "/api/prices");
    assert_eq!(revision, priced.then(|| json!(prices::REVISION)), "{path}");

    // `pending` of one perfume's prices: whenever, and only when, the envelope says `incomplete`
    if one_price && answered {
        let incomplete = answer.contains_key("incomplete");
        let data = answer["data"].as_object_mut().expect("one perfume's prices");
        assert_eq!(data.keys().next_back().map(String::as_str) == Some("pending"), incomplete, "{path}");
        assert_eq!(data.shift_remove("pending"), incomplete.then(|| json!(true)), "{path}");
    }

    let mut rest = Value::Object(answer);
    without_record_additions(&mut rest);
    rest
}

/// Ask one case of `world`, and hold the answer against the TypeScript's.
async fn compare(world: &World, case: &Value) {
    let path = case["request"]["path"].as_str().unwrap_or_default();
    let response = world.ask(request_of(case)).await;
    assert_eq!(json!(response.status.as_u16()), case["status"], "{path}: {}", response.text());
    let Value::Object(answer) = response.body_json() else { panic!("{path}: no envelope: {}", response.text()) };
    // `Retry-After` says what the envelope's `retryAfter` says, in the same seconds
    assert_eq!(response.header(RETRY_AFTER).map(str::to_owned), answer.get("retryAfter").map(Value::to_string), "{path}");
    assert_eq!(js::json(&without_additions(case, answer)), js::json(&case["body"]), "{path}");
}

/// The requests a route refuses by itself are refused in the TypeScript's words, to the letter.
#[test]
fn what_a_route_refuses_by_itself_is_refused_word_for_word_as_api_2_12_refused_it() {
    rt::run(async {
        let world = catalogue();
        let mut compared = 0;
        for case in cases().iter().filter(|case| case.get("request").is_some() && case["needs"].is_null()) {
            compare(&world, case).await;
            compared += 1;
        }
        assert_eq!(compared, 32);
    });
}

#[test]
fn an_answer_of_api_2_12_is_the_answer_of_api_3_0_without_what_3_0_adds() {
    rt::run(async {
        let world = catalogue();
        stand_ins();
        let mut compared = 0;
        for case in &cases() {
            if let Some(sql) = case["step"]["sql"].as_str() {
                world.db.exec(sql).unwrap();
                continue;
            }
            compare(&world, case).await;
            compared += 1;
            // What an answer left to the background ends before the next request is made
            service::details_idle().await;
            service::offers_idle().await;
        }
        assert_eq!(compared, 54);
    });
}
