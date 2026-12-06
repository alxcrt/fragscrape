use serde_json::{Value, json};

use super::*;
use crate::api::validation::{list, number, object, one_of, optional, text, union};
use crate::http::Request;
use crate::js;

/// What is wrong with `input` by `schema`, as the Jest test's `said`.
fn said<R: Rule>(schema: R, input: &Value) -> Vec<String> {
    let mut cx = Cx::default();
    let input = Input::json(input);
    match schema.read(&input, At::ROOT, &mut cx) {
        Some(_) if cx.issues.is_empty() => Vec::new(),
        _ => faults(&cx.issues, &input),
    }
}

/// An object of the fields that have a value.
fn fields<const N: usize>(pairs: [(&str, Option<Value>); N]) -> Value {
    Value::Object(pairs.into_iter().filter_map(|(name, value)| Some((name.to_owned(), value?))).collect())
}

// One text or several, as the match endpoint takes them
fn either() -> impl Rule<Out = Value> {
    let limit = || optional(number().int().min(1));
    union((
        object(move |o| {
            let one = o.field("text", text().min(1));
            let limit = o.field("limit", limit());
            Some(fields([("text", Some(one?.into())), ("limit", limit?.map(Into::into))]))
        }),
        object(move |o| {
            let several = o.field("texts", list(text().min(1)).min(1).max(3));
            let limit = o.field("limit", limit());
            Some(fields([("texts", Some(several?.into())), ("limit", limit?.map(Into::into))]))
        }),
    ))
}

fn inner() -> impl Rule<Out = Value> {
    object(|o| Some(json!({ "inner": o.field("inner", either())? })))
}

/// `z.discriminatedUnion('kind', [{ kind: 'a' }, { kind: 'b' }])`: a rule written out by
/// hand, for an input whose shapes say nothing of their own
struct ByKind;

impl Rule for ByKind {
    type Out = Value;

    fn read(&self, input: &Input<'_>, at: At<'_>, cx: &mut Cx) -> Option<Value> {
        if !input.is_object() {
            cx.hard(at, format!("Invalid input: expected object, received {}", input.kind().name()));
            return None;
        }
        match input.field("kind").as_str() {
            Some(kind @ ("a" | "b")) => Some(json!({ "kind": kind })),
            _ => {
                cx.hard(at.field("kind"), "Invalid discriminator value. Expected 'a' | 'b'");
                None
            }
        }
    }
}

fn starts_with(said: &[String], starts: &[&str]) {
    assert_eq!(said.len(), starts.len(), "{said:?}");
    for (fault, start) in said.iter().zip(starts) {
        let rest = fault.strip_prefix(start).unwrap_or_else(|| panic!("{fault:?} does not start with {start:?}"));
        assert!(rest.chars().next().is_some_and(|first| !js::is_space(first)), "{fault:?}");
    }
}

// --- what is wrong with an input ---

#[test]
fn names_each_field_and_its_fault() {
    let schema = || {
        object(|o| {
            let q = o.field("q", text().max(3));
            let page = o.field("page", number());
            Some((q?, page?))
        })
    };
    starts_with(&said(schema(), &json!({ "q": "abcd", "page": "x" })), &["q: ", "page: "]);
    assert!(said(schema(), &json!({ "q": "abc", "page": 1 })).is_empty());
}

#[test]
fn names_the_fault_of_the_shape_that_was_meant_when_an_input_may_take_several_shapes() {
    // One text with a bad limit: not "texts is missing"
    starts_with(&said(either(), &json!({ "text": "x", "limit": 1.5 })), &["limit: "]);
    // Too many texts: not "text is missing"
    starts_with(&said(either(), &json!({ "texts": ["a", "b", "c", "d"] })), &["texts: "]);
    starts_with(&said(either(), &json!({ "texts": ["a", ""] })), &["texts.1: "]);
    starts_with(&said(either(), &json!({ "text": 5 })), &["text: "]);
    // Both forms sent, both wrong: the one with fewer faults
    starts_with(&said(either(), &json!({ "text": "", "texts": ["", "", ""] })), &["text: "]);
    starts_with(&said(either(), &json!({ "text": "", "limit": 0, "texts": ["a"] })), &["limit: "]);
}

#[test]
fn keeps_the_fault_whole_when_no_shape_is_nearer_than_another() {
    for input in [json!({}), json!(null), json!([]), json!("text")] {
        starts_with(&said(either(), &input), &[": "]);
    }
}

#[test]
fn says_where_a_shape_sits_inside_a_larger_input() {
    starts_with(&said(inner(), &json!({ "inner": { "text": "x", "limit": 1.5 } })), &["inner.limit: "]);
    starts_with(&said(inner(), &json!({ "inner": { "texts": ["a", "b", "c", "d"] } })), &["inner.texts: "]);
    starts_with(&said(inner(), &json!({ "inner": {} })), &["inner: "]);
}

#[test]
fn keeps_the_fault_whole_when_the_shapes_say_nothing_of_their_own() {
    starts_with(&said(ByKind, &json!({ "kind": "c" })), &["kind: "]);
}

// --- the validation middleware ---

#[test]
fn puts_the_read_values_in_place_of_what_was_sent() {
    let mut app = crate::http::App::new(crate::http::Trust::None);
    app.post("/things/:id", |req: Request| async move {
        let sent = body(&req, object(|o| o.field("text", text().trim())))?;
        let page = query(&req, object(|o| o.field("page", text().map(|page| js::to_number(&page)))))?;
        let id = params(&req, object(|o| o.field("id", text().map(|id| js::to_number(&id)))))?;
        Ok(crate::http::Response::json(200, &json!({ "body": { "text": sent }, "query": { "page": page }, "params": { "id": id } })))
    });
    let answer = crate::rt::run(async { app.handle(Request::post("/things/7?page=2").with_json(&json!({ "text": " x " }))).await });
    assert_eq!(answer.status, 200);
    assert_eq!(answer.body_json(), json!({ "body": { "text": "x" }, "query": { "page": 2 }, "params": { "id": 7 } }));
}

#[test]
fn refuses_with_every_fault_in_one_message() {
    let schema = object(|o| {
        let a = o.field("a", text());
        let b = o.field("b", number());
        Some((a?, b?))
    });
    let refusal = body(&Request::post("/").with_json(&json!({})), schema).unwrap_err();
    assert_eq!(refusal.status(), Some(400));
    let (a, b) = refusal.message().split_once(", b: ").unwrap();
    assert!(a.starts_with("a: ") && a.len() > 3 && !b.is_empty(), "{refusal}");
}

#[test]
fn refuses_with_the_words_of_a_schema_that_refuses_by_itself() {
    let schema = object(|o| o.field("limit", text().try_map(|_| Err::<i64, _>("limit must be between 1 and 10".to_owned()))));
    let refusal = query(&Request::get("/?limit=abc"), schema).unwrap_err();
    assert_eq!(refusal.status(), Some(400));
    assert_eq!(refusal.message(), "limit must be between 1 and 10");
}

// --- the same, against what zod says ---

/// The schemas of tools/golden/validate.cjs, by name.
fn named(schema: &str, value: &Value) -> Result<Value, Vec<String>> {
    let mut cx = Cx::default();
    let input = Input::json(value);
    let at = At::ROOT;
    let read = match schema {
        "flat" => object(|o| {
            let q = o.field("q", text().max(3));
            let page = o.field("page", number());
            Some(json!({ "q": q?, "page": js::num(page?) }))
        })
        .read(&input, at, &mut cx),
        "either" => either().read(&input, at, &mut cx),
        "inner" => inner().read(&input, at, &mut cx),
        "byKind" => ByKind.read(&input, at, &mut cx),
        "pair" => object(|o| {
            let a = o.field("a", text());
            let b = o.field("b", number());
            Some(json!({ "a": a?, "b": js::num(b?) }))
        })
        .read(&input, at, &mut cx),
        "numbers" => object(|o| {
            let n = o.field("n", number().int().min(1).max(10));
            let f = o.field("f", optional(number().min(0.5).max(2000.0)));
            let p = o.field("p", number().int().positive());
            Some(fields([("n", Some(n?.into())), ("f", f?.map(js::num)), ("p", Some(p?.into()))]))
        })
        .read(&input, at, &mut cx),
        "lists" => object(|o| {
            let items = o.field("items", list(text().trim().min(1)).min(2).max(3));
            let rows = o.field("rows", optional(list(object(|o| Some(json!({ "id": o.field("id", number().int().positive())? })))).max(2)));
            Some(fields([("items", Some(items?.into())), ("rows", rows?.map(Into::into))]))
        })
        .read(&input, at, &mut cx),
        "texts" => object(|o| {
            let s = o.field("s", text().trim().min(2).max(4));
            let e = o.field("e", one_of(&["a", "b"]));
            let chosen = o.field("o", optional(one_of(&["x", "y"])).or("x"));
            let one = o.field("one", optional(one_of(&["only"])));
            Some(fields([("s", Some(s?.into())), ("e", Some(e?.into())), ("o", Some(chosen?.into())), ("one", one?.map(Into::into))]))
        })
        .read(&input, at, &mut cx),
        "three" => union((
            object(|o| Some(json!({ "a": o.field("a", text().min(1))? }))),
            object(|o| Some(json!({ "b": o.field("b", text().min(1))? }))),
            object(|o| {
                let c = o.field("c", number().min(1.0));
                let d = o.field("d", number().min(1.0));
                Some(json!({ "c": js::num(c?), "d": js::num(d?) }))
            }),
        ))
        .read(&input, at, &mut cx),
        other => panic!("no such schema: {other}"),
    };
    match read {
        Some(read) if cx.issues.is_empty() => Ok(read),
        _ => Err(faults(&cx.issues, &input)),
    }
}

#[test]
fn the_faults_are_those_zod_tells() {
    let golden: Vec<Value> = serde_json::from_str(include_str!("../../../tests/golden/validate/faults.json")).unwrap();
    assert!(golden.len() >= 120);
    for case in &golden {
        let (schema, value) = (case["input"]["schema"].as_str().unwrap(), &case["input"]["value"]);
        let ours = match named(schema, value) {
            Ok(read) => json!({ "ok": read }),
            Err(faults) => json!({ "faults": faults }),
        };
        // zod measures a value of the wrong kind all the same when it has a length: a
        // text where a list belongs is "too short" as well. Not here: it is no list.
        if schema == "lists" && value["items"].is_string() {
            assert_eq!(ours, json!({ "faults": ["items: Invalid input: expected array, received string"] }));
            continue;
        }
        assert_eq!(ours, case["output"], "{schema} {value}");
    }
}
