//! The stage the scenarios of the name search (name_search_test.rs) and of the statistics
//! (stats_test.rs) are played on: the same steps that tools/golden/index-stage.cjs played
//! against the TypeScript, with what each step answered, every request made, what was
//! logged and the rows left in the tables compared.
//!
//! A scenario runs on a thread of its own, so with a database, sources and a log of its own.
//! Its clock starts at [`T0`] and moves only when a step moves it; what SQLite itself dates
//! (`datetime('now')`) follows the real clock, and is told in whole hours.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use futures::FutureExt;
use futures::future::{self, LocalBoxFuture, join_all};
use rusqlite::types::ValueRef;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::catalog::source::ListingItem;
use crate::catalog::upstream::{PageResponse, Urgency, transport};
use crate::catalog::{catalog, name_search, stats};
use crate::config::{self, Config};
use crate::database::{self, Db};
use crate::errors::{Error, Result};
use crate::logger::{self, Level};
use crate::{clock, js, rt};

/// The moment every scenario starts at: 6 December 2026, noon (UTC), in milliseconds.
pub(crate) const T0: i64 = 1_796_558_400_000;

/// A database in memory with the catalog's tables, no pause between requests, and what is
/// logged kept: what every test of the two modules starts from.
pub(crate) fn set_up() -> Rc<Db> {
    config::set(Config::defaults());
    let db = database::initialize_in_memory();
    catalog::init_catalog().unwrap();
    transport::set_no_gap(true);
    logger::capture();
    db
}

/// A value as the JSON JavaScript writes of it.
pub(crate) fn value(of: &(impl Serialize + ?Sized)) -> Value {
    serde_json::from_str(&js::json(of)).unwrap()
}

/// The rows of a query, each as an object of its columns.
pub(crate) fn rows(db: &Db, sql: &str) -> Value {
    let mut statement = db.conn().prepare(sql).unwrap();
    let names: Vec<String> = statement.column_names().map(str::to_owned).collect();
    let rows = statement
        .query_map([], |row| {
            let mut object = serde_json::Map::new();
            for (at, name) in names.iter().enumerate() {
                let value = match row.get_ref(at)? {
                    ValueRef::Null => Value::Null,
                    ValueRef::Integer(n) => json!(n),
                    ValueRef::Real(x) => json!(x),
                    ValueRef::Text(text) => json!(String::from_utf8_lossy(text)),
                    ValueRef::Blob(_) => json!("a blob"),
                };
                object.insert(name.clone(), value);
            }
            Ok(Value::Object(object))
        })
        .unwrap();
    Value::Array(rows.map(|row| row.unwrap()).collect())
}

/// What is stored of the two modules: the same queries as in tools/golden/index-stage.cjs.
/// The age of a stored answer is told in whole hours.
pub(crate) fn dump(db: &Db) -> Value {
    json!({
        "state": rows(db, "SELECT key, value FROM upstream_state ORDER BY key"),
        "searches": rows(
            db,
            "SELECT query, hits, CASE WHEN fetched_at IS NULL THEN NULL ELSE CAST(ROUND((julianday('now') - julianday(fetched_at)) * 24) AS INTEGER) END AS fetched
             FROM name_search ORDER BY query",
        ),
        "counts": rows(db, "SELECT source, data, fetched_at, tried_at FROM source_counts ORDER BY source"),
        "requests": rows(db, "SELECT source, at, COUNT(*) AS n FROM upstream_requests GROUP BY source, at ORDER BY source, at"),
    })
}

/// One scenario of a golden file, and what the TypeScript made of it.
#[derive(Deserialize)]
pub(crate) struct Scenario {
    pub name: String,
    pages: HashMap<String, String>,
    pub steps: Vec<Value>,
    pub output: Value,
}

/// What the sources answer from here on, and what they were asked.
#[derive(Default)]
struct Sources {
    routes: Vec<Value>,
    pages: HashMap<String, String>,
    asked: Vec<Value>,
}

impl Sources {
    /// The route a request takes: a page by its address, a question to the index by what it asks.
    fn route(&self, url: &str, body: Option<&str>) -> Value {
        let found = if url.starts_with("https://fgvi612dfz-dsn.algolia.net/") {
            let asked: Option<Value> = body.and_then(|body| serde_json::from_str(body).ok());
            let query = asked.as_ref().and_then(|asked| asked.get("requests")?.get(0)?.get("query"));
            self.routes.iter().find(|route| route["index"] == true && route.get("query").is_none_or(|only| Some(only) == query))
        } else {
            self.routes.iter().find(|route| route["url"] == url)
        };
        found.cloned().unwrap_or(Value::Null)
    }

    /// What a route answers with: its text, a page by name, or the index's answer with these perfumes.
    fn body(&self, route: &Value) -> String {
        if let Some(body) = route["body"].as_str() {
            body.to_owned()
        } else if let Some(page) = route["page"].as_str() {
            self.pages[page].clone()
        } else if let Some(hits) = route.get("hits") {
            js::json(&json!({ "results": [{ "hits": hits }] }))
        } else {
            String::new()
        }
    }
}

fn urgency_of(call: &Value) -> Urgency {
    if call["urgency"] == "waiting" { Urgency::Waiting } else { Urgency::Background }
}

/// An answer as the scenarios write one: its value, or that the source could not be asked, or the failure.
fn settled(answer: Result<Value>) -> Value {
    match answer {
        Ok(value) => json!({ "value": value }),
        Err(err) if err.is_source_busy() => json!({ "busy": true }),
        Err(err) => json!({ "error": err.message() }),
    }
}

/// `count` requests of a source, made `ago` seconds ago.
fn spend(db: &Db, step: &Value) {
    for _ in 0..step["count"].as_i64().unwrap() {
        db.run(
            "INSERT INTO upstream_requests (source, at) VALUES (?, ?)",
            (step["source"].as_str().unwrap(), clock::now_seconds() - step["ago"].as_i64().unwrap_or(0)),
        )
        .unwrap();
    }
}

/// Begin one of the functions that ask a source: at once, as its caller would. What it answers.
fn begin(call: &Value, db: &Db) -> LocalBoxFuture<'static, Value> {
    match call["fn"].as_str().unwrap() {
        "search" => {
            let found = name_search::search(call["text"].as_str().unwrap(), urgency_of(call));
            async move { json!({ "value": value(&found.await.as_deref()) }) }.boxed_local()
        }
        "askIndex" => {
            let answered = name_search::ask_index(call["questions"].as_array().unwrap(), urgency_of(call));
            async move { settled(answered.await.map(|body| json!(body.as_deref()))) }.boxed_local()
        }
        "refresh" => {
            let looked = stats::refresh();
            async move { settled(looked.await.map(|()| Value::Null)) }.boxed_local()
        }
        "spend" => {
            spend(db, call);
            future::ready(Value::Null).boxed_local()
        }
        other => panic!("no function {other}"),
    }
}

/// Let everything run that can without the clock moving, requests after requests.
pub(crate) async fn tick() {
    for _ in 0..6 {
        rt::settle().await;
    }
}

/// What a function that reads the store answers, or how it failed.
fn told<T: Serialize>(answer: Result<T>) -> Value {
    match answer {
        Ok(answer) => value(&answer),
        Err(err) => json!({ "error": err.message() }),
    }
}

async fn run_step(step: &Value, db: &Db, sources: &Rc<RefCell<Sources>>, begun: &mut HashMap<String, LocalBoxFuture<'static, Value>>) -> Value {
    match step["op"].as_str().unwrap() {
        "serve" => sources.borrow_mut().routes.clone_from(step["routes"].as_array().unwrap()),
        "sql" => {
            let params: Vec<rusqlite::types::Value> = step["params"]
                .as_array()
                .unwrap()
                .iter()
                .map(|param| match param {
                    Value::Null => rusqlite::types::Value::Null,
                    Value::Number(n) => rusqlite::types::Value::Integer(n.as_i64().unwrap()),
                    Value::String(text) => rusqlite::types::Value::Text(text.clone()),
                    other => panic!("no parameter {other}"),
                })
                .collect();
            db.run(step["sql"].as_str().unwrap(), rusqlite::params_from_iter(params)).unwrap();
        }
        "spend" => spend(db, step),
        "forget" => db.exec("DELETE FROM upstream_requests").unwrap(),
        // The time of day moves on, and nothing is waited for
        "advance" => {
            clock::mock(clock::now_ms() + step["seconds"].as_i64().unwrap() * 1000);
            tick().await;
        }
        "wait" => {
            rt::sleep(step["ms"].as_u64().unwrap()).await;
            tick().await;
        }
        "settle" => tick().await,
        "switch" => {
            let off = |name: &str| step["off"].as_array().unwrap().iter().any(|switched| switched == name);
            config::set(Config { second_source: !off("SECOND_SOURCE"), name_search: !off("NAME_SEARCH"), ..Config::defaults() });
        }
        "item" => return json!(catalog::upsert_item(&serde_json::from_value::<ListingItem>(step["item"].clone()).unwrap()).unwrap()),
        "search" | "askIndex" | "refresh" => {
            let mut call = step.clone();
            call["fn"] = step["op"].clone();
            return begin(&call, db).await;
        }
        "together" => {
            let calls: Vec<_> = step["calls"].as_array().unwrap().iter().map(|call| begin(call, db)).collect();
            return Value::Array(join_all(calls).await);
        }
        "start" => {
            begun.insert(step["as"].as_str().unwrap().to_owned(), begin(step, db));
        }
        "await" => return begun.remove(step["of"].as_str().unwrap()).unwrap().await,
        "world" => return told(stats::world()),
        "summary" => return told(stats::summary()),
        "dump" => return dump(db),
        other => panic!("no step {other}"),
    }
    Value::Null
}

/// One scenario, on a thread of its own: a database, sources and a log of its own.
pub(crate) fn replay(scenario: &Scenario) -> Value {
    std::thread::scope(|scope| {
        let replayed = scope.spawn(|| {
            let db = set_up();
            let sources = Rc::new(RefCell::new(Sources { pages: scenario.pages.clone(), ..Sources::default() }));
            let asked = sources.clone();
            transport::stand_in(move |url, request| {
                let mut sources = asked.borrow_mut();
                let headers = request.headers.as_ref().map(|headers| headers.iter().map(|(name, value)| json!([name, value])).collect::<Vec<_>>());
                let route = sources.route(&url, request.body.as_deref());
                sources.asked.push(
                    json!({ "url": url, "headers": headers, "body": request.body, "timeoutSeconds": request.timeout_seconds, "keptOpen": request.kept_open }),
                );
                let body = sources.body(&route);
                async move {
                    if let Some(delay) = route["delayMs"].as_u64() {
                        rt::sleep(delay).await;
                    }
                    match route["fail"].as_str() {
                        Some(failure) => Err(Error::new(failure)),
                        None => Ok(PageResponse {
                            status: route["status"].as_u64().map_or(404, |status| status as u16),
                            body,
                            redirect: route["redirect"].as_str().unwrap_or_default().to_owned(),
                        }),
                    }
                }
            });
            rt::run_paused(async {
                clock::mock(T0);
                let mut begun = HashMap::new();
                let mut answers = Vec::new();
                for step in &scenario.steps {
                    answers.push(run_step(step, &db, &sources, &mut begun).await);
                }
                // Whatever was left running comes to its end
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

/// What is logged of a stored answer that cannot be read ends in the reason, which is the
/// JSON reader's own and so another one here: without it.
fn without_readers_words(logged: &Value) -> Value {
    const UNREADABLE: &str = "Name search: stored answer unreadable: ";
    let mut logged = logged.clone();
    for line in logged.as_array_mut().into_iter().flatten() {
        if line[1].as_str().is_some_and(|message| message.starts_with(UNREADABLE)) {
            line[1] = json!(UNREADABLE);
        }
    }
    logged
}

fn differs(what: &str, got: &Value, expected: &Value) -> Option<String> {
    (got != expected).then(|| format!("{what}:\n   here       {got}\n   TypeScript {expected}"))
}

/// Play every scenario of a golden file, and tell every difference from what the TypeScript
/// made of it at once (the first few in full). `at_least`: how many scenarios and steps the
/// file must hold, so that an emptied file does not pass for a kept promise.
pub(crate) fn play(golden: &str, at_least: usize, steps_at_least: usize) {
    let scenarios: Vec<Scenario> = serde_json::from_str(golden).unwrap();
    let mut differences = Vec::new();
    let mut steps = 0;
    for scenario in &scenarios {
        let got = replay(scenario);
        let expected = &scenario.output;
        steps += scenario.steps.len();
        for (at, step) in scenario.steps.iter().enumerate() {
            differences.extend(differs(&format!("{}, step {at} {step}", scenario.name), &got["steps"][at], &expected["steps"][at]));
        }
        differences.extend(differs(&format!("{}: asked", scenario.name), &got["asked"], &expected["asked"]));
        differences.extend(differs(&format!("{}: logged", scenario.name), &without_readers_words(&got["logged"]), &without_readers_words(&expected["logged"])));
        differences.extend(differs(&format!("{}: rows", scenario.name), &got["rows"], &expected["rows"]));
    }
    assert!(scenarios.len() >= at_least, "only {} scenarios were played, not the {at_least} there should be", scenarios.len());
    assert!(steps >= steps_at_least, "only {steps} steps were played, not the {steps_at_least} there should be");
    assert!(
        differences.is_empty(),
        "{} differences from the TypeScript in {} scenarios:\n{}",
        differences.len(),
        scenarios.len(),
        differences[..differences.len().min(8)].join("\n")
    );
}
