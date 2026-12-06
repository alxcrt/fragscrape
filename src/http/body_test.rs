use http::HeaderValue;
use serde_json::{Value, json};

use super::parse as parse_limited;
use super::*;
use crate::js;

fn parse(headers: &HeaderMap, raw: &[u8]) -> Result<Option<Value>, BodyError> {
    parse_limited(headers, raw, BODY_LIMIT)
}

/// The body of a golden case: written out, or made to a length.
fn sent(case: &Value) -> Vec<u8> {
    let filled = |length: &Value, before: &str, after: &str| {
        let length = usize::try_from(length.as_u64().unwrap()).unwrap();
        format!("{before}{}{after}", "x".repeat(length - before.len() - after.len())).into_bytes()
    };
    match (case["body"].as_str(), &case["jsonOfBytes"], &case["formOfBytes"]) {
        (Some(body), _, _) => body.as_bytes().to_vec(),
        (None, length, _) if length.is_number() => filled(length, "{\"a\":\"", "\"}"),
        (None, _, length) => filled(length, "a=", ""),
    }
}

fn headers(case: &Value) -> HeaderMap {
    let mut headers = HeaderMap::new();
    if let Some(kind) = case["type"].as_str() {
        headers.insert(CONTENT_TYPE, HeaderValue::from_str(kind).unwrap());
    }
    if let Some(encoding) = case["encoding"].as_str() {
        headers.insert(CONTENT_ENCODING, HeaderValue::from_str(encoding).unwrap());
    }
    headers
}

#[test]
fn bodies_are_read_and_refused_as_body_parser_does() {
    let golden: Vec<Value> = serde_json::from_str(include_str!("../../tests/golden/http/bodies.json")).unwrap();
    assert!(golden.len() >= 60);
    let mut differing = Vec::new();
    for case in &golden {
        let (input, expected) = (&case["input"], &case["output"]);
        let raw = sent(input);
        let ours = parse(&headers(input), &raw);
        // Where this refuses what body-parser reads (each named in the documentation of `parse`)
        let theirs_reads_ours_does_not = input["body"] == "{\"a\":1e999}";
        if theirs_reads_ours_does_not {
            differing.push(ours.clone().map(|_| ()));
            continue;
        }
        match (&ours, expected.get("refused")) {
            (Err(refusal), Some(status)) => assert_eq!(Some(u64::from(refusal.status())), status.as_u64(), "{input}"),
            (Ok(read), None) => {
                let read = read.clone().unwrap_or_else(|| json!({}));
                match expected.get("bodyBytes") {
                    Some(_) => assert!(read.is_object(), "{input}"),
                    // Numbers as JavaScript writes them: 100 for 1e2
                    None => assert!(read == expected["body"] || js::json(&read) == js::json(&expected["body"]), "{input}: {read}"),
                }
            }
            _ => panic!("{input}: {ours:?} for {expected}"),
        }
    }
    assert_eq!(differing, [Err(BodyError::Malformed)]);
}

#[test]
fn a_request_without_a_body_has_none() {
    let mut headers = HeaderMap::new();
    headers.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
    assert_eq!(parse(&headers, b""), Ok(None));
    // An empty body that says it is there is an empty object
    headers.insert(CONTENT_LENGTH, HeaderValue::from_static("0"));
    assert_eq!(parse(&headers, b""), Ok(Some(json!({}))));
    assert_eq!(parse(&HeaderMap::new(), b"{\"a\":1}"), Ok(None));
}

#[test]
fn every_refusal_has_the_status_http_gives_it() {
    let statuses: Vec<(u16, String)> = [BodyError::Malformed, BodyError::TooLarge, BodyError::TooManyParameters, BodyError::Charset, BodyError::Encoding]
        .iter()
        .map(|refusal| (refusal.status(), refusal.to_string()))
        .collect();
    assert_eq!(statuses.iter().map(|(status, _)| *status).collect::<Vec<_>>(), [400, 413, 413, 415, 415]);
    assert!(statuses.iter().all(|(_, said)| !said.is_empty()));
}

#[test]
fn a_form_is_read_into_texts_lists_and_objects() {
    let mut headers = HeaderMap::new();
    headers.insert(CONTENT_TYPE, HeaderValue::from_static("application/x-www-form-urlencoded; charset=\"UTF-8\""));
    assert_eq!(
        parse(&headers, b"text=Creed+Aventus&texts[]=a&texts[]=b&o[k]=v"),
        Ok(Some(json!({ "text": "Creed Aventus", "texts": ["a", "b"], "o": { "k": "v" } })))
    );
    // Bytes that are no text are read as far as they are
    assert_eq!(parse(&headers, b"a=\xff"), Ok(Some(json!({ "a": "\u{fffd}" }))));
    let thousand: Vec<String> = (0..1000).map(|i| format!("k{i}=1")).collect();
    assert!(parse(&headers, thousand.join("&").as_bytes()).is_ok());
    assert_eq!(parse(&headers, format!("{}&one=more", thousand.join("&")).as_bytes()), Err(BodyError::TooManyParameters));
}

/// `a[]` under a name that has fields takes the first place no field has. (qs agrees
/// where the places come in order, as here; where they do not it makes lists of what
/// meets at a place: a corner not copied, see the head of input.rs.)
#[test]
fn one_more_of_an_object_takes_the_first_place_that_is_free() {
    let mut headers = HeaderMap::new();
    headers.insert(CONTENT_TYPE, HeaderValue::from_static("application/x-www-form-urlencoded"));
    let read = |form: &str| parse(&headers, form.as_bytes()).expect("a form").expect("a body");
    assert_eq!(read("a[x]=1&a[]=p&a[]=q"), json!({ "a": { "x": "1", "0": "p", "1": "q" } }));
    assert_eq!(read("a[x]=1&a[]=p&a[0]=q"), json!({ "a": { "x": "1", "0": ["p", "q"] } }));
    // A place taken by its number is not given again, whether it was taken before or since
    assert_eq!(read("a[x]=1&a[1]=p&a[]=q&a[]=r&a[3]=s&a[]=t&a[]=u"), json!({ "a": { "x": "1", "1": "p", "0": "q", "2": "r", "3": "s", "4": "t", "5": "u" } }));
    // As many as a form may have, each in its place and in the order they came
    let many: String = (0..999).map(|place| format!("&a[]=v{place}")).collect();
    let Value::Object(fields) = read(&format!("a[x]=1{many}"))["a"].take() else { panic!("an object") };
    assert_eq!(fields.len(), 1000);
    assert!(fields.iter().skip(1).enumerate().all(|(place, (name, value))| *name == place.to_string() && *value == json!(format!("v{place}"))));
}
