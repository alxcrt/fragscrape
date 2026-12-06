use std::collections::BTreeMap;

use serde_json::Value;

use super::*;
use crate::http::Trust;

/// A request of the client `key`, as the limiters of the golden file tell clients apart.
fn request_of(key: &str) -> Request {
    Request::get("/").with_header("x-key", key)
}

fn by_header(request: &Request) -> Key {
    Key::of(request.header("x-key").unwrap_or("unknown"))
}

fn headers_of(request: &mut Request) -> BTreeMap<String, String> {
    request.take_answer_headers().iter().map(|(name, value)| (name.as_str().to_owned(), value.to_str().unwrap().to_owned())).collect()
}

#[test]
fn requests_are_counted_and_answered_as_express_rate_limit_does() {
    let golden: Vec<Value> = serde_json::from_str(include_str!("../../tests/golden/http/rate_limit.json")).unwrap();
    assert!(golden.len() >= 40);
    let mut limiters: BTreeMap<String, RateLimit> = BTreeMap::new();
    for case in &golden {
        let (sent, expected) = (&case["input"], &case["output"]);
        let limiter = limiters.entry(sent["limiter"].as_str().unwrap().to_owned()).or_insert_with(|| {
            RateLimit::new(Options {
                window_ms: sent["windowMs"].as_u64().unwrap(),
                max: u32::try_from(sent["max"].as_u64().unwrap()).unwrap(),
                legacy_headers: sent["legacyHeaders"].as_bool().unwrap(),
                message: "Too many requests, please slow down and retry shortly",
            })
            .key(by_header)
        });
        clock::mock(sent["startMs"].as_i64().unwrap() + sent["atMs"].as_i64().unwrap());
        let mut request = request_of(sent["key"].as_str().unwrap());
        let passed = match limiter.check(&mut request).unwrap() {
            Flow::Next => true,
            Flow::Answer(refusal) => {
                assert_eq!(refusal.status, 429);
                assert_eq!(refusal.body_json()["code"], "rate_limited");
                assert_eq!(refusal.body_json()["error"], "Too many requests, please slow down and retry shortly");
                false
            }
        };
        assert_eq!(passed, expected["passed"].as_bool().unwrap(), "{sent}");
        let theirs: BTreeMap<String, String> =
            expected["headers"].as_object().unwrap().iter().map(|(name, value)| (name.clone(), value.as_str().unwrap().to_owned())).collect();
        assert_eq!(headers_of(&mut request), theirs, "{sent}");
    }
}

#[test]
fn every_refusal_says_when_to_come_back() {
    clock::mock(1_796_500_000_000);
    let limiter = RateLimit::new(Options { window_ms: 60_000, max: 1, legacy_headers: false, message: "Too many" }).key(by_header);
    assert!(matches!(limiter.check(&mut request_of("a")).unwrap(), Flow::Next));
    for later in [1, 30_000, 59_999] {
        clock::mock(1_796_500_000_000 + later);
        let mut request = request_of("a");
        assert!(matches!(limiter.check(&mut request).unwrap(), Flow::Answer(_)));
        let seconds: i64 = headers_of(&mut request)["retry-after"].parse().unwrap();
        assert_eq!(seconds, (60_000 - later + 999) / 1000);
    }
}

#[test]
fn a_skipped_request_is_neither_counted_nor_told_anything() {
    clock::mock(1_796_500_000_000);
    let limiter = RateLimit::new(Options { window_ms: 60_000, max: 1, legacy_headers: true, message: "Too many" })
        .key(by_header)
        .skip(|request| Ok(request.path() == "/stored"));
    for _ in 0..5 {
        let mut stored = Request::get("/stored").with_header("x-key", "a");
        assert!(matches!(limiter.check(&mut stored).unwrap(), Flow::Next));
        assert!(headers_of(&mut stored).is_empty());
    }
    assert!(matches!(limiter.check(&mut request_of("a")).unwrap(), Flow::Next));
    assert!(matches!(limiter.check(&mut request_of("a")).unwrap(), Flow::Answer(_)));
}

#[test]
fn a_skip_that_cannot_say_fails_the_request_uncounted() {
    clock::mock(1_796_500_000_000);
    let limiter = RateLimit::new(Options { window_ms: 60_000, max: 1, legacy_headers: true, message: "Too many" })
        .key(by_header)
        .skip(|request| if request.path() == "/broken" { Err(crate::errors::Error::new("the store is gone")) } else { Ok(false) });
    for _ in 0..3 {
        let mut broken = Request::get("/broken").with_header("x-key", "a");
        assert_eq!(limiter.check(&mut broken).err().map(|error| error.message().to_owned()).as_deref(), Some("the store is gone"));
        assert!(headers_of(&mut broken).is_empty());
    }
    assert!(matches!(limiter.check(&mut request_of("a")).unwrap(), Flow::Next));
}

#[test]
fn clients_are_told_apart_by_their_address_however_it_is_written() {
    assert_eq!(Key::of("::ffff:10.0.0.1"), Key::of("10.0.0.1"));
    assert_eq!(Key::of("2001:DB8::A"), Key::of("2001:db8::a"));
    assert_eq!(Key::of("unknown"), Key::Text("unknown".into()));
    // By default: the client's address, behind the proxies that are trusted
    clock::mock(1_796_500_000_000);
    let limiter = RateLimit::new(Options { window_ms: 60_000, max: 1, legacy_headers: false, message: "Too many" });
    let from = |forwarded: &str| {
        let mut request = Request::get("/").with_header("x-forwarded-for", forwarded);
        request.set_trust(Rc::new(Trust::All));
        request
    };
    assert!(matches!(limiter.check(&mut from("198.51.100.7")).unwrap(), Flow::Next));
    assert!(matches!(limiter.check(&mut from("198.51.100.8")).unwrap(), Flow::Next));
    assert!(matches!(limiter.check(&mut from("198.51.100.7, 10.0.0.1")).unwrap(), Flow::Answer(_)));
    assert!(matches!(limiter.check(&mut from("::ffff:198.51.100.8")).unwrap(), Flow::Answer(_)));
}

#[test]
fn clients_not_heard_of_for_two_windows_are_forgotten() {
    let limiter = RateLimit::new(Options { window_ms: 1000, max: 5, legacy_headers: false, message: "Too many" }).key(by_header);
    let start = 1_796_500_000_000;
    let known = |limiter: &RateLimit| {
        let clients = limiter.clients.borrow();
        clients.current.len() + clients.previous.len()
    };
    clock::mock(start);
    for client in 0..1000 {
        limiter.check(&mut request_of(&format!("client-{client}"))).unwrap();
    }
    assert_eq!(known(&limiter), 1000);
    // One window on they are still known (their windows may not have closed yet) ...
    clock::mock(start + 1000);
    limiter.check(&mut request_of("another")).unwrap();
    assert_eq!(known(&limiter), 1001);
    // ... and one more on, they are gone, without anyone having walked the map
    clock::mock(start + 2000);
    limiter.check(&mut request_of("another")).unwrap();
    assert_eq!(known(&limiter), 1);
    clock::mock(start + 60_000);
    limiter.check(&mut request_of("a last one")).unwrap();
    assert_eq!(known(&limiter), 1);
}

#[test]
fn the_second_limit_of_a_route_says_the_last_word_in_the_headers() {
    clock::mock(1_796_500_000_000);
    let work = RateLimit::new(Options { window_ms: 60_000, max: 300, legacy_headers: false, message: "Too many new images requested at once; retry shortly" })
        .key(by_header);
    let variants =
        RateLimit::new(Options { window_ms: 60_000, max: 600, legacy_headers: false, message: "Too many different images requested at once; retry shortly" })
            .key(by_header);
    let mut request = request_of("a");
    assert!(matches!(work.check(&mut request).unwrap(), Flow::Next));
    assert!(matches!(variants.check(&mut request).unwrap(), Flow::Next));
    let headers = headers_of(&mut request);
    assert_eq!(headers["ratelimit-limit"], "600");
    assert_eq!(headers["ratelimit-remaining"], "599");
    assert_eq!(headers["ratelimit-policy"], "600;w=60");
    assert_eq!(headers.len(), 4);
}
