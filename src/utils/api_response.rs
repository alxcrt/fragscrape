//! The envelope every JSON answer of the API comes in: `{ success, data | code + error, timestamp }`.

use serde::Serialize;
use serde_json::{Map, Value};

use crate::clock;
pub use crate::errors::error_code;

/// What a successful answer carries beside its data when it is not the last word:
/// the answer may lack entries that could not be looked up just now, and is worth asking
/// for again after `retry_after` seconds.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Incomplete {
    pub retry_after: Option<i64>,
}

/// The body of a successful answer: `{ success: true, data, [incomplete, retryAfter,] timestamp }`.
pub fn success<T: Serialize>(data: &T, incomplete: Option<Incomplete>) -> Value {
    let mut body = Map::with_capacity(5);
    body.insert("success".into(), Value::Bool(true));
    body.insert("data".into(), serde_json::to_value(data).expect("an answer is always JSON"));
    if let Some(incomplete) = incomplete {
        body.insert("incomplete".into(), Value::Bool(true));
        if let Some(seconds) = incomplete.retry_after {
            body.insert("retryAfter".into(), Value::from(seconds));
        }
    }
    body.insert("timestamp".into(), Value::String(clock::now_iso()));
    Value::Object(body)
}

/// The body of a refusal: `{ success: false, code, error, timestamp }`. Without a `code`
/// of its own it is the status's ([`error_code`]).
pub fn failure(error: &str, status: u16, code: Option<&str>) -> Value {
    let mut body = Map::with_capacity(4);
    body.insert("success".into(), Value::Bool(false));
    body.insert("code".into(), Value::String(code.unwrap_or_else(|| error_code(status)).to_owned()));
    body.insert("error".into(), Value::String(error.to_owned()));
    body.insert("timestamp".into(), Value::String(clock::now_iso()));
    Value::Object(body)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_success_carries_its_data_and_when_it_was_given() {
        clock::mock(1_796_509_694_494);
        let body = success(&serde_json::json!({ "id": 1 }), None);
        assert_eq!(body.to_string(), r#"{"success":true,"data":{"id":1},"timestamp":"2026-12-05T22:28:14.494Z"}"#);
        clock::unmock();
    }

    #[test]
    fn an_answer_that_is_not_the_last_word_says_so_and_when_to_ask_again() {
        let body = success(&Vec::<i64>::new(), Some(Incomplete { retry_after: Some(30) }));
        assert_eq!(body["incomplete"], true);
        assert_eq!(body["retryAfter"], 30);
        let keys: Vec<_> = body.as_object().unwrap().keys().cloned().collect();
        assert_eq!(keys, ["success", "data", "incomplete", "retryAfter", "timestamp"]);
        assert!(success(&0, Some(Incomplete::default())).get("retryAfter").is_none());
    }

    #[test]
    fn a_refusal_carries_a_code_for_its_status_or_its_own() {
        let body = failure("Perfume 7 not found", 404, None);
        assert_eq!(body["success"], false);
        assert_eq!(body["code"], "not_found");
        assert_eq!(body["error"], "Perfume 7 not found");
        assert!(body["timestamp"].as_str().unwrap().ends_with('Z'));
        assert_eq!(failure("no", 400, Some("special"))["code"], "special");
    }
}
