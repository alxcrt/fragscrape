//! The search and the details against the TypeScript: the scenarios that
//! tools/golden/service_search.cjs played against `service.ts`
//! (tests/golden/service_search/scenarios.json), played here step by step, with what each
//! step answered, every request made (address, headers, body), what was logged and the rows
//! left in the store compared. Answers are compared as text, so the order of their keys
//! counts.
//!
//! A step that changes the stage or looks at the store comes after what is under way has
//! gone as far as it can, there and here: how far a reading nobody waits for got at the very
//! moment a call answered is the order of microtasks there and of polls here.
//!
//! The two keys this API adds to a perfume's record (`label` and `picture`, which the
//! TypeScript played does not write yet) are taken out of the records here before they are
//! compared; nothing else is.
//!
//! A scenario runs on a thread of its own, on the stage of the name search's scenarios
//! (index_stage_test.rs): its clock stands at [`T0`], and nothing in these scenarios waits.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use futures::FutureExt;
use futures::future::{LocalBoxFuture, join_all};
use serde::Deserialize;
use serde_json::{Value, json};

use super::kit::{BASE, rows, set_up, value};
use crate::catalog::catalog::{self, CatalogRow};
use crate::catalog::index_stage_test::{T0, tick};
use crate::catalog::matcher::Ranked;
use crate::catalog::service::{self, Batch};
use crate::catalog::source::ListingItem;
use crate::catalog::upstream::{PageResponse, Urgency, transport};
use crate::config::{self, Config};
use crate::database::Db;
use crate::errors::{Error, Result};
use crate::logger::{self, Level};
use crate::{clock, js, rt};

const INDEX: &str = "https://fgvi612dfz-dsn.algolia.net/";

/// The golden file: the pages the sources answer with, by name, and the scenarios.
#[derive(Deserialize)]
struct Golden {
    pages: HashMap<String, String>,
    scenarios: Vec<Scenario>,
}

/// One scenario, and what the TypeScript made of it.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Scenario {
    name: String,
    /// Several calls with requests of their own are under way at once: which of them asks
    /// next is the order of microtasks in the TypeScript and of polls here, so the requests
    /// and the log are compared whatever their order
    #[serde(default)]
    any_order: bool,
    steps: Vec<Value>,
    output: Value,
}

/// What the sources answer from here on, and what they were asked.
#[derive(Default)]
struct Sources {
    routes: Vec<Value>,
    asked: Vec<Value>,
}

impl Sources {
    /// The route a request takes: a page by its address, a question to the index by what it
    /// asks. A route marked `once` answers one request.
    fn route(&mut self, url: &str, body: Option<&str>) -> Value {
        let at = if url.starts_with(INDEX) {
            let asked: Option<Value> = body.and_then(|body| serde_json::from_str(body).ok());
            let query = asked.as_ref().and_then(|asked| asked.get("requests")?.get(0)?.get("query"));
            self.routes.iter().position(|route| route["index"] == true && route.get("query").is_none_or(|only| Some(only) == query))
        } else {
            self.routes.iter().position(|route| route["url"] == url)
        };
        match at {
            Some(at) if self.routes[at]["once"] == true => self.routes.remove(at),
            Some(at) => self.routes[at].clone(),
            None => Value::Null,
        }
    }
}

/// What a route answers with: its text, a page by name, or the index's answer with these perfumes.
fn body_of(route: &Value, pages: &HashMap<String, String>) -> String {
    if let Some(body) = route["body"].as_str() {
        body.to_owned()
    } else if let Some(page) = route["page"].as_str() {
        pages[page].clone()
    } else if let Some(hits) = route.get("hits") {
        js::json(&json!({ "results": [{ "hits": hits }] }))
    } else {
        String::new()
    }
}

/// The same queries as in tools/golden/service_search.cjs.
const DUMP: [(&str, &str); 11] = [
    (
        "catalog",
        "SELECT id, path, media_key, image, name, brand, variant, year, gender, rating, votes, similar, notes_estimated, barcode, search_text FROM catalog ORDER BY id",
    ),
    ("missing", "SELECT id FROM first_missing ORDER BY id"),
    (
        "perfumes",
        "SELECT url, brand, name, year, image_url, concentration, gender, description, notes_top, notes_heart, notes_base, accords, rating, total_ratings,
           longevity, sillage, bottle, price_value, rank, rank_category, perfumer, production_status, similar_fragrances FROM perfumes ORDER BY url",
    ),
    ("queries", "SELECT query, result_count FROM live_queries ORDER BY query"),
    ("lists", "SELECT key, ids FROM list_cache ORDER BY key"),
    ("links", "SELECT id, sid, path FROM second_link ORDER BY id"),
    ("details", "SELECT id, data FROM second_detail ORDER BY id"),
    ("brands", "SELECT key, entries, failed FROM second_brand ORDER BY key"),
    ("searches", "SELECT query, hits FROM name_search ORDER BY query"),
    ("requests", "SELECT source, COUNT(*) AS n FROM upstream_requests GROUP BY source ORDER BY source"),
    ("state", "SELECT key, value FROM upstream_state ORDER BY key"),
];

fn dump(db: &Db) -> Value {
    let mut tables = serde_json::Map::new();
    for (name, query) in DUMP {
        tables.insert(name.to_owned(), rows(db, query));
    }
    Value::Object(tables)
}

/// An answer as the scenarios write one: its value, or that the source could not be asked,
/// or the failure and the status it answers a request with.
fn settled(answer: Result<Value>) -> Value {
    match answer {
        Ok(value) => json!({ "value": value }),
        Err(err) if err.is_source_busy() => json!({ "busy": true }),
        Err(err) => failed(&err),
    }
}

fn failed(err: &Error) -> Value {
    json!({ "error": err.message(), "status": err.status() })
}

fn ranked(list: &[Ranked<CatalogRow>]) -> Value {
    list.iter().map(|found| json!({ "id": found.row.id, "name": found.row.name, "score": found.score, "houseOnly": found.house_only })).collect()
}

fn listed(list: &[CatalogRow]) -> Value {
    list.iter().map(|row| json!({ "id": row.id, "name": row.name })).collect()
}

/// A perfume's record as the TypeScript writes it: without the two keys this API adds, in
/// the record itself and in each of its similar perfumes.
fn as_the_typescript_writes(mut record: Value) -> Value {
    fn without_new_keys(record: &mut Value) {
        if let Some(record) = record.as_object_mut() {
            record.shift_remove("label");
            record.shift_remove("picture");
        }
    }
    without_new_keys(&mut record);
    for similar in record.get_mut("similar").and_then(Value::as_array_mut).into_iter().flatten() {
        without_new_keys(similar);
    }
    record
}

/// The perfume a step names: by the key it was put in the catalog under (`row`), or by its number (`id`).
fn id_of(call: &Value, ids: &HashMap<String, i64>) -> i64 {
    match call["row"].as_str() {
        Some(key) => ids[key],
        None => call["id"].as_i64().unwrap(),
    }
}

/// Begin one of the service's functions: at once, as its caller would. What it answers.
fn begin(call: &Value, ids: &HashMap<String, i64>) -> LocalBoxFuture<'static, Value> {
    let text = |key: &str| call[key].as_str().map(str::to_owned);
    let limit = call["limit"].as_u64().unwrap_or_default() as usize;
    let page = call["page"].as_i64().unwrap_or_default();
    match call["fn"].as_str().unwrap() {
        "suggest" => {
            let (q, brand) = (text("q").unwrap(), text("brand"));
            async move {
                settled(service::suggest(&q, limit, brand.as_deref()).await.map(|found| json!({ "ranked": ranked(&found.ranked), "complete": found.complete })))
            }
            .boxed_local()
        }
        "autocomplete" => {
            let (q, brand) = (text("q").unwrap(), text("brand"));
            async move { settled(service::autocomplete(&q, limit, brand.as_deref()).await.map(|found| ranked(&found))) }.boxed_local()
        }
        "match" => {
            let label = text("text").unwrap();
            async move { settled(service::r#match(&label, limit).await.map(|found| ranked(&found))) }.boxed_local()
        }
        "detail" => {
            let opened = service::detail(id_of(call, ids), BASE);
            async move { settled(opened.await.map(|detail| as_the_typescript_writes(value(&detail)))) }.boxed_local()
        }
        "brand" => {
            let asked = service::brand(&text("name").unwrap(), page);
            async move { settled(asked.await.map(|rows| listed(&rows))) }.boxed_local()
        }
        "rankings" => {
            let urgency = if call["urgency"] == "waiting" { Urgency::Waiting } else { Urgency::Background };
            let asked = service::rankings(&text("category").unwrap(), page, &text("production").unwrap(), &text("edition").unwrap(), urgency);
            async move { settled(asked.await.map(|rows| listed(&rows))) }.boxed_local()
        }
        other => panic!("no function {other}"),
    }
}

/// The steps that ask the service something. Every other step changes the stage or looks at the store.
const ASKS: [&str; 8] = ["suggest", "autocomplete", "match", "detail", "brand", "rankings", "batch", "together"];

async fn run_step(step: &Value, db: &Db, sources: &RefCell<Sources>, ids: &mut HashMap<String, i64>) -> Value {
    let op = step["op"].as_str().unwrap();
    // What is under way goes as far as it can before the stage changes or the store is looked
    // at: a request that was begun has been counted and answered, as it has between two calls
    // of people. (How far it got at the very moment a call answered is the order of
    // microtasks in the TypeScript and of polls here, and no behaviour of either.)
    if !ASKS.contains(&op) {
        tick().await;
    }
    match op {
        "serve" => sources.borrow_mut().routes.clone_from(step["routes"].as_array().unwrap()),
        "sql" => {
            let params: Vec<rusqlite::types::Value> = step["params"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|param| match param {
                    Value::Null => rusqlite::types::Value::Null,
                    Value::Number(n) => rusqlite::types::Value::Integer(n.as_i64().unwrap()),
                    Value::String(text) => rusqlite::types::Value::Text(text.clone()),
                    Value::Object(named) => rusqlite::types::Value::Integer(ids[named["id"].as_str().unwrap()]),
                    other => panic!("no parameter {other}"),
                })
                .collect();
            db.run(step["sql"].as_str().unwrap(), rusqlite::params_from_iter(params)).unwrap();
        }
        "spend" => {
            for _ in 0..step["count"].as_i64().unwrap() {
                db.run(
                    "INSERT INTO upstream_requests (source, at) VALUES (?, ?)",
                    (step["source"].as_str().unwrap(), clock::now_seconds() - step["ago"].as_i64().unwrap_or(0)),
                )
                .unwrap();
            }
        }
        "forget" => db.exec("DELETE FROM upstream_requests").unwrap(),
        "settle" => tick().await,
        "switch" => {
            let off = |name: &str| step["off"].as_array().unwrap().iter().any(|switched| switched == name);
            config::set(Config { second_source: !off("SECOND_SOURCE"), name_search: !off("NAME_SEARCH"), ..Config::defaults() });
        }
        "item" => {
            let id = catalog::upsert_item(&serde_json::from_value::<ListingItem>(step["item"].clone()).unwrap()).unwrap();
            ids.insert(step["key"].as_str().unwrap().to_owned(), id);
            return json!(id);
        }
        "batch" => {
            let asked: Vec<i64> = step["rows"].as_array().unwrap().iter().map(|row| row.as_i64().unwrap_or_else(|| ids[row.as_str().unwrap()])).collect();
            return match service::batch(&asked, BASE, step["withNotes"] == true) {
                Ok(Batch { items, pending }) => {
                    let items: Vec<Value> = items.iter().map(|item| as_the_typescript_writes(value(item))).collect();
                    json!({ "value": { "items": items, "pending": pending } })
                }
                Err(err) => failed(&err),
            };
        }
        "together" => {
            let calls: Vec<_> = step["calls"].as_array().unwrap().iter().map(|call| begin(call, ids)).collect();
            return Value::Array(join_all(calls).await);
        }
        "idle" => {
            tick().await;
            service::details_idle().await;
            tick().await;
        }
        "forgetFakePages" => service::forget_fake_pages(),
        "forgetReadAhead" => service::forget_read_ahead(),
        "dump" => return dump(db),
        "suggest" | "autocomplete" | "match" | "detail" | "brand" | "rankings" => {
            let mut call = step.clone();
            call["fn"] = step["op"].clone();
            return begin(&call, ids).await;
        }
        other => panic!("no step {other}"),
    }
    Value::Null
}

/// One scenario, on a thread of its own: a database, sources and a log of its own.
fn replay(scenario: &Scenario, pages: &Arc<HashMap<String, String>>) -> Value {
    std::thread::scope(|scope| {
        let replayed = scope.spawn(|| {
            let db = set_up();
            let sources = Rc::new(RefCell::new(Sources::default()));
            let asked = sources.clone();
            let pages = pages.clone();
            transport::stand_in(move |url, request| {
                let mut sources = asked.borrow_mut();
                let headers = request.headers.as_ref().map(|headers| headers.iter().map(|(name, value)| json!([name, value])).collect::<Vec<_>>());
                sources.asked.push(
                    json!({ "url": url, "headers": headers, "body": request.body, "timeoutSeconds": request.timeout_seconds, "keptOpen": request.kept_open }),
                );
                let route = sources.route(&url, request.body.as_deref());
                let body = body_of(&route, &pages);
                async move {
                    Ok(PageResponse {
                        status: route["status"].as_u64().map_or(404, |status| status as u16),
                        body,
                        redirect: route["redirect"].as_str().unwrap_or_default().to_owned(),
                    })
                }
            });
            rt::run_paused(async {
                clock::mock(T0);
                let mut ids = HashMap::new();
                let mut answers = Vec::new();
                for step in &scenario.steps {
                    answers.push(run_step(step, &db, &sources, &mut ids).await);
                }
                // Whatever was left running comes to its end
                tick().await;
                service::details_idle().await;
                rt::sleep(150).await;
                tick().await;
                let logged: Vec<Value> =
                    logger::captured().into_iter().filter(|(level, _)| *level != Level::Debug).map(|(level, message)| json!([level.name(), message])).collect();
                json!({ "steps": answers, "asked": sources.borrow().asked, "logged": logged, "rows": dump(&db) })
            })
        });
        replayed.join().unwrap_or_else(|panic| std::panic::resume_unwind(panic))
    })
}

/// Where two texts first differ, with a little of both around that place.
fn differs(what: &str, got: &Value, expected: &Value) -> Option<String> {
    let (got, expected) = (js::json(got), js::json(expected));
    if got == expected {
        return None;
    }
    let at = got.bytes().zip(expected.bytes()).position(|(here, there)| here != there).unwrap_or_else(|| got.len().min(expected.len()));
    let around = |text: &str| {
        let mut from = at.saturating_sub(160);
        while !text.is_char_boundary(from) {
            from -= 1;
        }
        let mut to = (at + 240).min(text.len());
        while !text.is_char_boundary(to) {
            to += 1;
        }
        text[from..to].to_owned()
    };
    Some(format!("{what} (from letter {at}):\n   here       …{}\n   TypeScript …{}", around(&got), around(&expected)))
}

/// A list with its entries in the order of their texts.
fn in_one_order(list: &Value) -> Value {
    let mut entries = list.as_array().cloned().unwrap_or_default();
    entries.sort_by_cached_key(js::json);
    Value::Array(entries)
}

/// Play the scenarios whose names begin with `part`, and tell every difference from what
/// the TypeScript made of them at once (the first few in full). `at_least`: how many
/// scenarios and steps there must be, so that an emptied file does not pass for a kept
/// promise.
fn play(part: &str, at_least: usize, steps_at_least: usize) {
    let golden: Golden =
        serde_json::from_str(&std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/golden/service_search/scenarios.json")).unwrap()).unwrap();
    let pages = Arc::new(golden.pages);
    let scenarios: Vec<&Scenario> = golden.scenarios.iter().filter(|scenario| scenario.name.starts_with(part)).collect();
    let mut differences = Vec::new();
    let mut steps = 0;
    for scenario in &scenarios {
        let got = replay(scenario, &pages);
        let expected = &scenario.output;
        steps += scenario.steps.len();
        for (at, step) in scenario.steps.iter().enumerate() {
            differences.extend(differs(&format!("{}, step {at} {step}", scenario.name), &got["steps"][at], &expected["steps"][at]));
        }
        for what in ["asked", "logged"] {
            let (here, there) =
                if scenario.any_order { (in_one_order(&got[what]), in_one_order(&expected[what])) } else { (got[what].clone(), expected[what].clone()) };
            differences.extend(differs(&format!("{}: {what}", scenario.name), &here, &there));
        }
        for (table, _) in DUMP {
            differences.extend(differs(&format!("{}: rows of {table}", scenario.name), &got["rows"][table], &expected["rows"][table]));
        }
    }
    assert!(scenarios.len() >= at_least, "only {} scenarios were played, not the {at_least} there should be", scenarios.len());
    assert!(steps >= steps_at_least, "only {steps} steps were played, not the {steps_at_least} there should be");
    assert!(
        differences.is_empty(),
        "{} differences from the TypeScript in {} scenarios:\n{}",
        differences.len(),
        scenarios.len(),
        differences[..differences.len().min(6)].join("\n")
    );
}

#[test]
fn what_is_suggested_while_typing_is_what_the_typescript_suggests() {
    play("typing: ", 6, 50);
}

#[test]
fn a_label_is_matched_as_the_typescript_matches_it() {
    play("a label ", 5, 40);
}

#[test]
fn labels_read_at_the_same_moment_are_matched_as_the_typescript_matches_them() {
    play("a scanned shelf", 1, 8);
}

#[test]
fn a_perfume_opened_is_answered_as_the_typescript_answers() {
    play("opened", 7, 90);
}

#[test]
fn records_for_several_perfumes_are_the_typescripts() {
    play("records for several perfumes", 2, 30);
}

#[test]
fn lists_are_asked_kept_and_refreshed_as_the_typescript_does() {
    play("a house's perfumes and a ranking", 1, 18);
}
