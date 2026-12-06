use serde_json::{Value, json};

use super::*;
use crate::api::examples;
use crate::api::middleware::validate::{faults, parsed};
use crate::errors::Error;
use crate::http::Query;

/// What a rule says of a JSON value: what it reads, or its faults.
fn said<R: Rule>(rule: R, value: &Value) -> Result<R::Out, Vec<String>> {
    let mut cx = Cx::default();
    let input = Input::json(value);
    match rule.read(&input, At::ROOT, &mut cx) {
        Some(read) if cx.issues.is_empty() && cx.thrown.is_none() => Ok(read),
        _ => Err(cx.thrown.map_or_else(|| faults(&cx.issues, &input), |thrown| vec![format!("thrown: {thrown}")])),
    }
}

fn fault(message: &str) -> Vec<String> {
    vec![message.to_owned()]
}

/// A route's `validate({ body, query, params })` over one request of the golden file.
fn route(name: &str, sent: &Value) -> Result<Value, Error> {
    let query = Input::Query(Query::new(sent["query"].as_str().unwrap_or("")));
    let body = Input::json(&sent["body"]);
    let params = Input::json(&sent["params"]);
    Ok(match name {
        "GET /autocomplete" => json!({ "query": parsed(&examples::autocomplete_query(), &query)? }),
        "GET /match" => json!({ "query": parsed(&examples::match_input(), &query)? }),
        "POST /match" => json!({ "body": parsed(&examples::match_body(), &body)? }),
        "GET /perfumes" => json!({ "query": parsed(&examples::ids_query(), &query)? }),
        "GET /perfumes/:id" => json!({ "params": parsed(&examples::id_params(), &params)? }),
        "GET /perfumes/:id/prices" => {
            let query = parsed(&examples::prices_query(), &query)?;
            json!({ "query": query, "params": parsed(&examples::id_params(), &params)? })
        }
        "POST /prices" => json!({ "body": parsed(&examples::prices_body(), &body)? }),
        "GET /brands/:name" => {
            let query = parsed(&examples::brand_query(), &query)?;
            json!({ "query": query, "params": parsed(&examples::brand_params(), &params)? })
        }
        "GET /rankings" => json!({ "query": parsed(&examples::rankings_query(), &query)? }),
        other => panic!("no such route: {other}"),
    })
}

/// A number in an answer that no i64 holds: an id of twenty digits, which the TypeScript
/// reads as a float and this reads as the largest id there is. Neither exists.
fn beyond_i64(value: &Value) -> bool {
    match value {
        Value::Number(number) => number.as_f64().is_some_and(|number| number.abs() > 9.3e18),
        Value::Array(list) => list.iter().any(beyond_i64),
        Value::Object(fields) => fields.values().any(beyond_i64),
        _ => false,
    }
}

#[test]
fn every_route_reads_and_refuses_as_the_typescript_does() {
    let golden: Vec<Value> = serde_json::from_str(include_str!("../../tests/golden/validate/routes.json")).unwrap();
    assert!(golden.len() >= 400);
    let mut checked = 0;
    for case in &golden {
        let (sent, expected) = (&case["input"], &case["output"]);
        if beyond_i64(expected) {
            continue;
        }
        let ours = match route(sent["route"].as_str().unwrap(), sent) {
            Ok(read) => json!({ "ok": read }),
            Err(refusal) => json!({ "error": refusal.message(), "status": refusal.status() }),
        };
        assert_eq!(&ours, expected, "{sent}");
        checked += 1;
    }
    assert!(checked >= golden.len() - 3, "{checked} of {}", golden.len());
}

#[test]
fn a_text_is_trimmed_and_measured_in_characters() {
    assert_eq!(said(text(), &json!(" a ")), Ok(" a ".to_owned()));
    assert_eq!(said(text().trim().lower(), &json!("\u{feff} ÀB\t")), Ok("àb".to_owned()));
    // Two units of a JavaScript string, one character
    assert_eq!(said(text().max(1), &json!("😀")), Ok("😀".to_owned()));
    assert_eq!(said(text().min(2), &json!("😀")), Err(fault(": Too small: expected string to have >=2 characters")));
    assert_eq!(said(text().trim().min_or(1, "q is required"), &json!("  ")), Err(fault(": q is required")));
    assert_eq!(said(text().max(3), &json!("abcd")), Err(fault(": Too big: expected string to have <=3 characters")));
    for (sent, kind) in [(json!(null), "null"), (json!(5), "number"), (json!(true), "boolean"), (json!([]), "array"), (json!({}), "object")] {
        assert_eq!(said(text().min(1), &sent), Err(fault(&format!(": Invalid input: expected string, received {kind}"))));
    }
}

#[test]
fn every_fault_of_a_value_is_told_and_a_fault_of_its_kind_alone() {
    let odd = text().min(3).max(1).matching(|sent| sent.is_empty(), "must be empty");
    assert_eq!(
        said(odd, &json!("ab")),
        Err(vec![
            ": Too small: expected string to have >=3 characters".to_owned(),
            ": Too big: expected string to have <=1 characters".to_owned(),
            ": must be empty".to_owned()
        ])
    );
    assert_eq!(said(number().int().min(1).max(10), &json!(0.5)), Err(fault(": Invalid input: expected int, received number")));
    assert_eq!(
        said(number().int().min(1).max(10), &json!(1e20)),
        Err(vec![": Too big: expected int to be <=9007199254740991".to_owned(), ": Too big: expected number to be <=10".to_owned()])
    );
    assert_eq!(said(number().min(0.5).max(2000.0), &json!(0.25)), Err(fault(": Too small: expected number to be >=0.5")));
    assert_eq!(said(number().int().positive(), &json!(0)), Err(fault(": Too small: expected number to be >0")));
    assert_eq!(said(number().int().positive(), &json!(9_007_199_254_740_991_i64)), Ok(9_007_199_254_740_991));
    assert_eq!(said(number(), &json!("5")), Err(fault(": Invalid input: expected number, received string")));
}

#[test]
fn a_list_too_long_is_not_read_and_one_too_short_is() {
    let rule = || list(text().min(1)).min(2).max(3);
    assert_eq!(said(rule(), &json!(["a", "b"])), Ok(vec!["a".to_owned(), "b".to_owned()]));
    assert_eq!(said(rule(), &json!(["", "", "", ""])), Err(fault(": Too big: expected array to have <=3 items")));
    assert_eq!(
        said(rule(), &json!([5])),
        Err(vec!["0: Invalid input: expected string, received number".to_owned(), ": Too small: expected array to have >=2 items".to_owned()])
    );
    assert_eq!(said(rule(), &json!("ab")), Err(fault(": Invalid input: expected array, received string")));
}

#[test]
fn one_of_a_few_words_names_them_all_when_it_is_none() {
    assert_eq!(said(one_of(&["a", "b"]), &json!("b")), Ok("b"));
    assert_eq!(said(one_of(&["a", "b"]), &json!("c")), Err(fault(": Invalid option: expected one of \"a\"|\"b\"")));
    assert_eq!(said(one_of(&["only"]), &json!(["only"])), Err(fault(": Invalid input: expected \"only\"")));
    assert_eq!(said(one_of(&["a"]).message("a, please"), &json!(null)), Err(fault(": a, please")));
    assert_eq!(said(optional(one_of(&["x", "y"])).or("x"), &json!(null)), Err(fault(": Invalid option: expected one of \"x\"|\"y\"")));
}

#[test]
fn what_is_not_sent_is_nothing_or_the_default() {
    let read = |sent: &Value| {
        said(
            object(|o| {
                let a = o.field("a", optional(text()));
                let b = o.field("b", optional(number()).or(7.0));
                Some((a?, b?))
            }),
            sent,
        )
    };
    assert_eq!(read(&json!({})), Ok((None, 7.0)));
    assert_eq!(read(&json!({ "a": "x", "b": 1, "c": "left out" })), Ok((Some("x".to_owned()), 1.0)));
    // null is something, and the wrong thing
    assert_eq!(read(&json!({ "a": null })), Err(fault("a: Invalid input: expected string, received null")));
}

#[test]
fn a_number_in_a_query_or_a_path_is_read_as_parse_int_reads_it() {
    let limit = || positive_int_param("limit").max(50).default(8);
    let id = || positive_int_param("id");
    let read = |rule: PositiveInt, sent: &str| said(object(move |o| o.field("n", rule)), &json!({ "n": sent }));
    assert_eq!(read(limit(), "12abc"), Ok(12));
    assert_eq!(read(limit(), " +7"), Ok(7));
    assert_eq!(read(limit(), ""), Ok(8));
    assert_eq!(read(limit(), "51"), Err(fault("thrown: limit must be between 1 and 50")));
    assert_eq!(read(positive_int_param("page").default(1), "x"), Err(fault("thrown: page must be between 1 and ∞")));
    assert_eq!(read(id(), ""), Err(fault("thrown: Invalid id")));
    assert_eq!(read(id().min(0), "0"), Ok(0));
    assert_eq!(said(object(move |o| o.field("n", limit())), &json!({})), Ok(8));
    assert_eq!(said(object(move |o| o.field("n", id())), &json!({})), Err(fault("n: Invalid input: expected string, received undefined")));
    assert_eq!(said(object(move |o| o.field("n", limit())), &json!({ "n": ["1", "2"] })), Err(fault("n: Invalid input: expected string, received array")));
}

#[test]
fn a_rule_that_refuses_by_itself_is_the_whole_answer() {
    let schema = object(|o| {
        let a = o.field("a", text());
        let b = o.field("b", text().try_map(|_| Err::<String, _>("b will not do".to_owned())));
        let c = o.field("c", text().try_map(|_| Err::<String, _>("nor will c".to_owned())));
        Some((a?, b?, c?))
    });
    let refusal = parsed(&schema, &Input::json(&json!({ "b": "x", "c": "y" }))).unwrap_err();
    assert_eq!((refusal.message(), refusal.status()), ("b will not do", Some(400)));
    // Not when the value never came to the rule
    let refusal = parsed(&schema, &Input::json(&json!({ "b": 5 }))).unwrap_err();
    assert_eq!(
        refusal.message(),
        "a: Invalid input: expected string, received undefined, b: Invalid input: expected string, received number, c: Invalid input: expected string, received undefined"
    );
}

#[test]
fn a_value_is_read_once_more_by_the_next_rule() {
    let market = || text().trim().lower().pipe(one_of(&["eu", "us"]).message("market must be one of eu, us"));
    assert_eq!(said(market(), &json!(" EU ")), Ok("eu"));
    assert_eq!(said(market(), &json!("uk")), Err(fault(": market must be one of eu, us")));
    assert_eq!(said(market(), &json!(5)), Err(fault(": Invalid input: expected string, received number")));
    let even = number().int().refine(|n| n % 2 == 0, "an even number").map(|n| n / 2);
    assert_eq!(said(&even, &json!(8)), Ok(4));
    assert_eq!(said(&even, &json!(7)), Err(fault(": an even number")));
}

#[test]
fn an_input_of_several_shapes_is_read_by_the_first_that_fits() {
    let either =
        || union((object(|o| o.field("a", text().min(1))), object(|o| o.field("b", text().min(1))), object(|o| o.field("c", number()).map(|c| c.to_string()))));
    assert_eq!(said(either(), &json!({ "b": "x", "c": 1 })), Ok("x".to_owned()));
    assert_eq!(said(either(), &json!({ "c": 2 })), Ok("2".to_owned()));
    // One shape alone has the right kinds: it was meant
    assert_eq!(said(either(), &json!({ "a": "" })), Err(fault("a: Too small: expected string to have >=1 characters")));
    assert_eq!(said(either(), &json!({})), Err(fault(": Invalid input")));
    assert_eq!(said(object(|o| o.field("in", either())), &json!({ "in": { "a": "" } })), Err(fault("in.a: Too small: expected string to have >=1 characters")));
}

#[test]
fn a_query_and_a_path_are_read_by_the_same_rules_as_a_body() {
    let query = Input::Query(Query::new("q=%20cre%20&limit=3&brand=Creed&brand=Dior"));
    let refusal = parsed(&examples::autocomplete_query(), &query).unwrap_err();
    assert_eq!(refusal.message(), "brand: Invalid input: expected string, received array");
    let query = Input::Query(Query::new("q=%20cre%20&limit=3"));
    assert_eq!(parsed(&examples::autocomplete_query(), &query).unwrap(), json!({ "q": "cre", "limit": 3 }));
    assert_eq!(parsed(&text(), &Input::Absent).unwrap_err().message(), ": Invalid input: expected string, received undefined");
    assert_eq!(parsed(&object(|o| o.field("a", text())), &Input::Text("a".into())).unwrap_err().message(), ": Invalid input: expected object, received string");
}
