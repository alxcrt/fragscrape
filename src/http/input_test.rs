use serde_json::{Value, json};

use super::*;

fn golden() -> Vec<Value> {
    serde_json::from_str(include_str!("../../tests/golden/http/query.json")).unwrap()
}

/// Queries qs reads in a way no caller could mean, which are read otherwise here (see
/// [`Query::get`]): what qs makes of each is in the golden file, what this makes is below.
const NOT_FOLLOWED: [(&str, &str); 2] = [
    // A name that starts with a bracket is no name
    ("[a]=1", "{}"),
    ("[]=1", "{}"),
];

#[test]
fn a_query_is_read_as_express_reads_it() {
    let golden = golden();
    assert!(golden.len() >= 80);
    for case in &golden {
        let raw = case["input"].as_str().unwrap();
        let ours = Query::new(raw).to_value();
        if let Some((_, instead)) = NOT_FOLLOWED.iter().find(|(query, _)| *query == raw) {
            assert_eq!(ours.to_string(), *instead, "{raw}");
            continue;
        }
        assert_eq!(ours, case["output"], "{raw}");
    }
}

#[test]
fn one_name_asked_for_is_what_the_whole_query_has_under_it() {
    for case in &golden() {
        let raw = case["input"].as_str().unwrap();
        let query = Query::new(raw);
        let whole = query.to_value();
        for (name, value) in whole.as_object().unwrap() {
            match query.get(name) {
                Input::Text(text) => assert_eq!(Some(&*text), value.as_str(), "{raw}"),
                Input::Json(found) => assert_eq!(&*found, value, "{raw}"),
                other => panic!("{raw}: {name} is {other:?}"),
            }
            assert_eq!(query.text(name).is_some(), value.is_string(), "{raw}");
        }
        assert!(query.get("nothing-of-that-name").is_absent(), "{raw}");
    }
}

#[test]
fn a_plain_value_is_read_where_it_lies() {
    let query = Query::new("q=cre&limit=8&brand=Tom%20Ford&note=a+b");
    assert!(matches!(query.get("q"), Input::Text(Cow::Borrowed("cre"))));
    assert!(matches!(query.get("limit"), Input::Text(Cow::Borrowed("8"))));
    // Only what has to be decoded is copied
    assert!(matches!(query.get("brand"), Input::Text(Cow::Owned(brand)) if brand == "Tom Ford"));
    assert_eq!(query.text("note").as_deref(), Some("a b"));
    assert_eq!(query.raw(), "q=cre&limit=8&brand=Tom%20Ford&note=a+b");
    // A name is not found inside a longer one
    assert!(Query::new("limits=1&unlimit=2").get("limit").is_absent());
    let pairs: Vec<(String, String)> = Query::new("a=1&b[]=x+y&c").pairs().map(|(name, value)| (name.into_owned(), value.into_owned())).collect();
    assert_eq!(pairs, [("a".to_owned(), "1".to_owned()), ("b[]".to_owned(), "x y".to_owned()), ("c".to_owned(), String::new())]);
}

#[test]
fn no_more_pairs_are_read_than_qs_reads() {
    let long: Vec<String> = (0..1001).map(|i| format!("k{i}=1")).collect();
    let query = long.join("&");
    let read = Query::new(&query);
    assert_eq!(read.get("k999").as_str(), Some("1"));
    assert!(read.get("k1000").is_absent());
    assert_eq!(read.to_value().as_object().unwrap().len(), 1000);
}

#[test]
fn a_list_too_long_for_a_query_is_an_object_and_a_form_takes_more() {
    let twenty = vec!["a=1"; 20].join("&");
    let more = vec!["a=1"; 21].join("&");
    assert_eq!(Query::new(&twenty).get("a").kind(), Kind::Array);
    assert_eq!(Query::new(&more).get("a").kind(), Kind::Object);
    assert_eq!(Query::new(&more).to_value()["a"]["20"], "1");
    assert_eq!(Query::new(&more).form()["a"].as_array().map(Vec::len), Some(21));
    assert_eq!(Query::new("a[20]=x").form(), json!({ "a": ["x"] }));
    assert_eq!(Query::new("a[20]=x").to_value(), json!({ "a": { "20": "x" } }));
}

#[test]
fn an_input_says_what_it_is_and_what_it_holds() {
    let body = json!({ "text": "x", "limit": 5, "list": [1, "two"], "none": null, "yes": true });
    let input = Input::json(&body);
    assert_eq!(input.kind().name(), "object");
    assert!(input.is_object());
    assert_eq!(input.field("text").as_str(), Some("x"));
    assert_eq!(input.field("limit").as_f64(), Some(5.0));
    assert_eq!(input.field("limit").as_str(), None);
    assert_eq!(input.field("none").kind().name(), "null");
    assert_eq!(input.field("yes").kind().name(), "boolean");
    assert_eq!(input.field("missing").kind().name(), "undefined");
    assert_eq!(input.field("list").kind().name(), "array");
    assert_eq!(
        input.field("list").elements().map(|elements| elements.map(|element| element.kind().name()).collect::<Vec<_>>()),
        Some(vec!["number", "string"])
    );
    assert_eq!(input.field("list").element(1).as_str(), Some("two"));
    assert!(input.field("list").element(2).is_absent());
    assert!(input.field("text").field("length").is_absent());
    // A text of a query is no number, whatever it reads as
    let query = Input::Query(Query::new("limit=5&tags=a&tags=b"));
    assert_eq!(query.kind().name(), "object");
    assert_eq!(query.field("limit").as_f64(), None);
    assert_eq!(query.field("limit").kind().name(), "string");
    assert_eq!(query.field("tags").element(1).as_str(), Some("b"));
}
