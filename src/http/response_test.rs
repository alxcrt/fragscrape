use http::header::{HeaderName, VARY};
use serde_json::{Value, json};

use super::*;
use crate::utils::api_response;

#[test]
fn the_envelope_is_the_one_the_api_has_always_answered_in() {
    clock::mock(1_796_500_000_000);
    let data = json!({ "id": 7, "name": "Aventus", "rating": 8.0, "tags": [] });
    for incomplete in [None, Some(Incomplete { retry_after: None }), Some(Incomplete { retry_after: Some(30) })] {
        let response = Response::success_so_far(&data, incomplete);
        assert_eq!(response.status, 200);
        assert_eq!(response.header(CONTENT_TYPE), Some("application/json; charset=utf-8"));
        assert_eq!(response.text(), js::json(&api_response::success(&data, incomplete)));
    }
    assert_eq!(Response::success(&[1, 2]).text(), r#"{"success":true,"data":[1,2],"timestamp":"2026-12-05T19:46:40.000Z"}"#);
    for (status, code) in [
        (400, "invalid_request"),
        (401, "unauthorized"),
        (404, "not_found"),
        (429, "rate_limited"),
        (503, "unavailable"),
        (500, "internal_error"),
        (405, "method_not_allowed"),
        (418, "error"),
    ] {
        let response = Response::failure("No \"such\" thing", status);
        assert_eq!(response.status.as_u16(), status);
        assert_eq!(response.text(), js::json(&api_response::failure("No \"such\" thing", status, None)));
        assert_eq!(response.body_json()["code"], code);
    }
}

#[test]
fn what_the_envelope_says_beside_the_data_stands_in_one_order() {
    clock::mock(1_796_500_000_000);
    let data = json!({ "id": 7 });
    // Everything at once
    let response = Response::answer(&data).incomplete(Some(Incomplete { retry_after: Some(45) })).missing(&[9.0, 1e21, 3.0]).pricing_revision(4).send();
    assert_eq!(response.status, 200);
    assert_eq!(
        response.text(),
        r#"{"success":true,"data":{"id":7},"incomplete":true,"retryAfter":45,"missing":[9,1e+21,3],"pricingRevision":4,"timestamp":"2026-12-05T19:46:40.000Z"}"#
    );
    // The seconds of the envelope are the seconds of the header
    assert_eq!(response.header(RETRY_AFTER), Some("45"));
    // What there is nothing to say of is left out: no missing ids, no wait
    let response = Response::answer(&data).incomplete(Some(Incomplete { retry_after: None })).missing(&[]).send();
    assert_eq!(response.text(), r#"{"success":true,"data":{"id":7},"incomplete":true,"timestamp":"2026-12-05T19:46:40.000Z"}"#);
    assert_eq!(response.header(RETRY_AFTER), None);
    let response = Response::answer(&data).missing(&[12.0]).send();
    assert_eq!(response.text(), r#"{"success":true,"data":{"id":7},"missing":[12],"timestamp":"2026-12-05T19:46:40.000Z"}"#);
    let response = Response::answer(&data).pricing_revision(4).send();
    assert_eq!(response.text(), r#"{"success":true,"data":{"id":7},"pricingRevision":4,"timestamp":"2026-12-05T19:46:40.000Z"}"#);
    // The answers of API 2.12 are what they were, and say when to come back in a header too
    assert_eq!(Response::answer(&data).send().text(), Response::success(&data).text());
    assert_eq!(Response::success(&data).header(RETRY_AFTER), None);
    assert_eq!(Response::success_so_far(&data, Some(Incomplete { retry_after: Some(30) })).header(RETRY_AFTER), Some("30"));
}

#[test]
fn an_answer_is_written_as_javascript_writes_json() {
    // 8 for 8.0, as JSON.stringify
    assert_eq!(Response::json(503, &json!({ "status": "error", "n": 8.0 })).text(), r#"{"status":"error","n":8}"#);
    assert_eq!(Response::json(503, &json!({})).status, 503);
    assert_eq!(Response::json(1000, &json!({})).status, 500);
}

#[test]
fn a_redirect_names_where_to_go() {
    let response = Response::redirect("/docs");
    assert_eq!((response.status.as_u16(), response.header(LOCATION)), (302, Some("/docs")));
    assert_eq!(response.text(), "Found. Redirecting to /docs");
    assert_eq!(response.header(CONTENT_TYPE), Some("text/plain; charset=utf-8"));
    let response = Response::moved("/docs/?a=1");
    assert_eq!((response.status.as_u16(), response.header(LOCATION)), (301, Some("/docs/?a=1")));
    assert_eq!(response.text(), "Moved Permanently. Redirecting to /docs/?a=1");
}

#[test]
fn headers_are_set_in_place_of_those_there() {
    crate::logger::capture();
    let response = Response::bytes(HeaderValue::from_static("image/webp"), vec![1u8, 2, 3])
        .cache_control("no-cache")
        .cache_control("public, max-age=300")
        .etag("\"12-final-small-7\"")
        .status(203);
    assert_eq!(response.header(CACHE_CONTROL), Some("public, max-age=300"));
    assert_eq!(response.header(ETAG), Some("\"12-final-small-7\""));
    assert_eq!((response.status.as_u16(), &response.body[..]), (203, &[1u8, 2, 3][..]));
    assert!(crate::logger::captured().is_empty());
    // A value no header can hold is a fault of the code, said in the log
    let response = Response::new(StatusCode::OK).with(VARY, "a\nb");
    assert!(response.headers.is_empty());
    assert_eq!(crate::logger::captured_at(crate::logger::Level::Error).len(), 1);
}

#[test]
fn a_copy_is_still_good_when_express_says_it_is() {
    let golden: Vec<Value> = serde_json::from_str(include_str!("../../tests/golden/http/fresh.json")).unwrap();
    assert!(golden.len() >= 130);
    for case in &golden {
        let sent = &case["input"];
        let mut request = HeaderMap::new();
        for (name, value) in sent["headers"].as_object().unwrap() {
            request.insert(HeaderName::from_bytes(name.as_bytes()).unwrap(), HeaderValue::from_str(value.as_str().unwrap()).unwrap());
        }
        let mut answer = HeaderMap::new();
        if let Some(etag) = sent["etag"].as_str() {
            answer.insert(ETAG, HeaderValue::from_str(etag).unwrap());
        }
        let method = Method::from_bytes(sent["method"].as_str().unwrap().as_bytes()).unwrap();
        let status = StatusCode::from_u16(u16::try_from(sent["status"].as_u64().unwrap()).unwrap()).unwrap();
        let fresh = Conditions::of(&method, &request).is_some_and(|conditions| conditions.fresh(status, &answer));
        assert_eq!(fresh, case["output"].as_bool().unwrap(), "{sent}");
    }
}

#[test]
fn a_header_in_several_lines_is_read_as_node_hands_it_to_express() {
    let golden: Vec<Value> = serde_json::from_str(include_str!("../../tests/golden/http/fresh_lines.json")).unwrap();
    assert!(golden.len() >= 40);
    // A header is bytes, which Node reads one byte a character
    let bytes = |text: &str| HeaderValue::from_bytes(&text.chars().map(|char| u8::try_from(u32::from(char)).unwrap()).collect::<Vec<u8>>()).unwrap();
    for case in &golden {
        let sent = &case["input"];
        let mut request = HeaderMap::new();
        for line in sent["lines"].as_array().unwrap() {
            request.append(HeaderName::from_bytes(line[0].as_str().unwrap().as_bytes()).unwrap(), bytes(line[1].as_str().unwrap()));
        }
        let mut answer = HeaderMap::new();
        answer.insert(ETAG, bytes(sent["etag"].as_str().unwrap()));
        answer.insert(LAST_MODIFIED, bytes(sent["lastModified"].as_str().unwrap()));
        let fresh = Conditions::of(&Method::GET, &request).is_some_and(|conditions| conditions.fresh(StatusCode::OK, &answer));
        assert_eq!(fresh, case["output"].as_bool().unwrap(), "{sent}");
    }
}

#[test]
fn a_copy_is_judged_by_its_date_when_that_is_all_there_is() {
    let fresh = |since: &'static str, modified: Option<&'static str>, tag: Option<&'static str>| {
        let mut request = HeaderMap::new();
        request.insert(IF_MODIFIED_SINCE, HeaderValue::from_static(since));
        if let Some(tag) = tag {
            request.insert(IF_NONE_MATCH, HeaderValue::from_static(tag));
        }
        let mut answer = HeaderMap::new();
        answer.insert(ETAG, HeaderValue::from_static("\"a\""));
        if let Some(modified) = modified {
            answer.insert(LAST_MODIFIED, HeaderValue::from_static(modified));
        }
        Conditions::of(&Method::GET, &request).is_some_and(|conditions| conditions.fresh(StatusCode::OK, &answer))
    };
    let (monday, tuesday) = ("Mon, 30 Nov 2026 10:00:00 GMT", "Tue, 01 Dec 2026 10:00:00 GMT");
    assert!(fresh(tuesday, Some(monday), None));
    assert!(fresh(monday, Some(monday), None));
    assert!(!fresh(monday, Some(tuesday), None));
    assert!(!fresh(monday, None, None));
    assert!(!fresh("yesterday", Some(monday), None));
    // Both conditions have to hold
    assert!(fresh(tuesday, Some(monday), Some("\"a\"")));
    assert!(!fresh(tuesday, Some(monday), Some("\"b\"")));
    assert!(!fresh(monday, Some(tuesday), Some("\"a\"")));
}

#[test]
fn a_304_carries_no_body_and_says_nothing_of_one() {
    let mut response = Response::success(&1).etag("\"a\"").cache_control("no-cache");
    response.headers.insert(CONTENT_LENGTH, HeaderValue::from(5));
    response.not_modified();
    assert_eq!(response.status, 304);
    assert!(response.body.is_empty());
    let mut names: Vec<&str> = response.headers.keys().map(HeaderName::as_str).collect();
    names.sort_unstable();
    assert_eq!(names, ["cache-control", "etag"]);
}
