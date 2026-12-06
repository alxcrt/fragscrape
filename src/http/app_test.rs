use std::cell::{Cell, RefCell};

use http::header::{CACHE_CONTROL, CONTENT_TYPE, ETAG, LOCATION, RETRY_AFTER, VARY};
use serde_json::{Value, json};

use super::*;
use crate::http::rate_limit::{Options, RateLimit};
use crate::http::security::CROSS_ORIGIN_RESOURCE_POLICY;
use crate::{clock, logger, rt};

const KEY: &str = "test-key-0123456789abcdef";

/// The answer of `app` to `request`.
fn ask(app: &App, request: Request) -> Response {
    rt::run(async { app.handle(request).await })
}

/// A small application laid out as index.ts lays out the real one: a front page and a
/// health check open to all, and under `/api` a limit of `max` requests and then, when
/// `closed`, a key to show. (The real key check and routes that read their input by
/// rules are tried in src/api/examples_test.rs.)
fn small(max: u32, closed: bool) -> App {
    let mut app = App::new(Trust::None);
    app.get_now("/", |_| Ok(Response::redirect("/docs")));
    app.get_now("/health", |_| Ok(Response::json(503, &json!({ "status": "error", "catalog": { "perfumes": 0 } }))));
    let limit = RateLimit::new(Options { window_ms: 900_000, max, legacy_headers: true, message: "Too many requests, please slow down and retry shortly" });
    app.scope("/api", limit.middleware());
    app.scope(
        "/api",
        Rc::new(move |request: &mut Request| {
            if !closed || request.header("x-api-key") == Some(KEY) {
                Ok(Flow::Next)
            } else {
                Ok(Flow::Answer(Response::failure("Missing or invalid API key", 401)))
            }
        }),
    );
    app.get("/api/match", |request: Request| async move {
        let text = request.query().text("text").ok_or_else(|| Error::validation("text is required"))?;
        Ok(Response::success(&*text))
    });
    app.post("/api/match", |request: Request| async move { Ok(Response::success(request.body())) });
    app.post("/api/prices", |request: Request| async move { Ok(Response::success(request.body())) });
    app.get_now("/api/stats", |_| {
        // The counts are read once a day
        Ok(Response::success(&json!({ "world": null })).cache_control("private, max-age=3600"))
    });
    app
}

fn open() -> App {
    small(100, false)
}

/// What a refused request is told: its status and the envelope.
fn refused(app: &App, request: Request) -> (u16, Value) {
    let response = ask(app, request);
    (response.status.as_u16(), response.body_json())
}

// --- the steps of a request ---

#[test]
fn a_request_goes_through_the_steps_in_the_order_of_index_ts() {
    let seen: Rc<RefCell<Vec<&'static str>>> = Rc::default();
    let step = |what: &'static str| -> Middleware {
        let seen = Rc::clone(&seen);
        Rc::new(move |_: &mut Request| {
            seen.borrow_mut().push(what);
            Ok(Flow::Next)
        })
    };
    let mut app = App::new(Trust::None);
    app.scope("/", step("everything"));
    app.scope("/api", step("limit"));
    app.scope("/api/", step("auth"));
    let answered = Rc::clone(&seen);
    app.get("/api/thing", move |_| {
        let answered = Rc::clone(&answered);
        async move {
            answered.borrow_mut().push("handler");
            Ok(Response::success(&1))
        }
    })
    .with(step("first of the route"))
    .with(step("second of the route"));
    app.get_now("/docs", |_| Ok(Response::success(&2)));
    let steps = |request: Request| {
        seen.borrow_mut().clear();
        let status = ask(&app, request).status.as_u16();
        (status, seen.borrow().clone())
    };
    assert_eq!(steps(Request::get("/api/thing")), (200, vec!["everything", "limit", "auth", "first of the route", "second of the route", "handler"]));
    assert_eq!(steps(Request::get("/docs")), (200, vec!["everything"]));
    // What a prefix has runs whether or not a route is found under it ...
    assert_eq!(steps(Request::get("/api/nothing")), (404, vec!["everything", "limit", "auth"]));
    assert_eq!(steps(Request::get("/api")), (404, vec!["everything", "limit", "auth"]));
    assert_eq!(steps(Request::post("/api/thing")), (405, vec!["everything", "limit", "auth"]));
    // ... and a path that merely begins with the same letters is not under it
    assert_eq!(steps(Request::get("/apiary")), (404, vec!["everything"]));
}

#[test]
fn a_middleware_that_answers_or_fails_ends_the_request_there() {
    let ran = Rc::new(Cell::new(0));
    let mut app = App::new(Trust::None);
    app.scope(
        "/closed",
        Rc::new(
            |request: &mut Request| if request.query().text("key").is_some() { Ok(Flow::Next) } else { Ok(Flow::Answer(Response::failure("Closed", 401))) },
        ),
    );
    app.scope("/broken", Rc::new(|_: &mut Request| Err(Error::source_busy())));
    for path in ["/closed/thing", "/broken/thing"] {
        let ran = Rc::clone(&ran);
        app.get(path, move |_| {
            let ran = Rc::clone(&ran);
            async move {
                ran.set(ran.get() + 1);
                Ok(Response::success(&1))
            }
        });
    }
    assert_eq!(refused(&app, Request::get("/closed/thing")).0, 401);
    assert_eq!(refused(&app, Request::get("/broken/thing")).0, 503);
    assert_eq!(ran.get(), 0);
    assert_eq!(ask(&app, Request::get("/closed/thing?key=1")).status, 200);
    assert_eq!(ran.get(), 1);
}

#[test]
fn the_api_is_limited_then_closed_to_those_without_a_key() {
    clock::mock(1_796_500_000_000);
    let app = small(2, true);
    // No key: refused, and counted all the same (the limit comes first, as in index.ts)
    let response = ask(&app, Request::get("/api/stats"));
    assert_eq!(response.status, 401);
    assert_eq!((response.header("ratelimit-limit"), response.header("ratelimit-remaining")), (Some("2"), Some("1")));
    assert_eq!(response.header("x-ratelimit-remaining"), Some("1"));
    let response = ask(&app, Request::get("/api/stats").with_header("x-api-key", KEY));
    assert_eq!((response.status.as_u16(), response.header("ratelimit-remaining")), (200, Some("0")));
    // Over the limit: with or without a key, a route or none
    for request in [Request::get("/api/stats").with_header("x-api-key", KEY), Request::get("/api/stats"), Request::get("/api/nothing")] {
        let response = ask(&app, request);
        assert_eq!(response.status, 429);
        assert_eq!(response.header(RETRY_AFTER), Some("900"));
        assert_eq!(response.body_json()["code"], "rate_limited");
        assert_eq!(response.body_json()["error"], "Too many requests, please slow down and retry shortly");
    }
    // What is not under /api is neither limited nor closed
    let response = ask(&app, Request::get("/health"));
    assert_eq!(response.status, 503);
    assert_eq!(response.header("ratelimit-limit"), None);
    assert_eq!(response.text(), r#"{"status":"error","catalog":{"perfumes":0}}"#);
    // Another client has a count of its own
    let other = Request::get("/api/stats").with_header("x-api-key", KEY).with_peer("198.51.100.7".parse().unwrap());
    assert_eq!(ask(&app, other).status, 200);
}

#[test]
fn every_answer_has_the_security_headers() {
    clock::mock(1_796_500_000_000);
    logger::capture();
    let golden: serde_json::Map<String, Value> = serde_json::from_str(include_str!("../../tests/golden/http/security_headers.json")).unwrap();
    // Three requests under /api pass (the one whose body cannot be read never reaches the limit)
    let mut app = small(3, true);
    app.get("/panics", |_| async { panic!("a fault of the code") });
    app.get("/fails", |_| async { Err(Error::new("the disk is full")) });
    app.get_now("/tagged", |_| Ok(Response::success(&1).etag("\"a\"")));
    let with_key = |request: Request| request.with_header("x-api-key", KEY);
    let requests = [
        (200, with_key(Request::get("/api/stats"))),
        (302, Request::get("/")),
        (503, Request::get("/health")),
        (404, Request::get("/nothing")),
        (405, Request::post("/health")),
        (204, Request::new(Method::OPTIONS, "/health")),
        (400, with_key(Request::get("/api/match"))),
        (401, Request::get("/api/stats")),
        (500, Request::get("/fails")),
        (500, Request::get("/panics")),
        (400, Request::post("/api/match").with_header("content-type", "application/json").with_body("{")),
        (304, Request::get("/tagged").with_header("if-none-match", "\"a\"")),
        (200, Request::new(Method::HEAD, "/tagged")),
        (429, with_key(Request::get("/api/stats"))),
    ];
    for (status, request) in requests {
        let asked = format!("{} {}", request.method(), request.original_url());
        let response = ask(&app, request);
        assert_eq!(response.status.as_u16(), status, "{asked}");
        for (name, value) in &golden {
            assert_eq!(response.header(name.as_str()), value.as_str(), "{asked}: {name}");
        }
        assert!(!response.headers.contains_key("x-powered-by"));
    }
}

#[test]
fn what_a_middleware_sets_for_the_answer_is_on_it_whoever_answers() {
    let mut app = App::new(Trust::None);
    app.scope(
        "/",
        Rc::new(|request: &mut Request| {
            let headers = request.answer_headers_mut();
            headers.insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
            headers.append(VARY, HeaderValue::from_static("Origin"));
            headers.append(VARY, HeaderValue::from_static("Accept"));
            headers.insert(CROSS_ORIGIN_RESOURCE_POLICY.clone(), HeaderValue::from_static("cross-origin"));
            Ok(Flow::Next)
        }),
    );
    app.get_now("/plain", |_| Ok(Response::success(&1)));
    app.get_now("/own", |_| Ok(Response::success(&1).cache_control("public, max-age=300")));
    app.get("/later", |_| async { Err(Error::validation("no")) });
    for (path, status, cache) in [("/plain", 200, "no-store"), ("/own", 200, "public, max-age=300"), ("/later", 400, "no-store"), ("/nothing", 404, "no-store")]
    {
        let response = ask(&app, Request::get(path));
        assert_eq!(response.status.as_u16(), status, "{path}");
        // The answer's own header stands
        assert_eq!(response.headers.get_all(CACHE_CONTROL).iter().collect::<Vec<_>>(), [cache], "{path}");
        assert_eq!(response.headers.get_all(VARY).iter().collect::<Vec<_>>(), ["Origin", "Accept"], "{path}");
        // ... and what was set stands before the security headers' own
        assert_eq!(response.header(&CROSS_ORIGIN_RESOURCE_POLICY), Some("cross-origin"), "{path}");
    }
}

#[test]
fn a_failure_is_answered_by_the_error_handler() {
    clock::mock(1_796_500_000_000);
    logger::capture();
    let mut app = App::new(Trust::None);
    app.get("/refused", |_| async { Err(Error::validation("q is required")) });
    app.get("/missing", |_| async { Err(Error::not_found("Perfume 7")) });
    app.get("/busy", |_| async { Err(Error::source_busy()) });
    app.get_now("/broken", |_| Err(Error::new("the disk is full")));
    app.get("/panics", |_| async { panic!("a fault of the code") });
    let timestamp = "2026-12-05T19:46:40.000Z";
    assert_eq!(
        refused(&app, Request::get("/refused")),
        (400, json!({ "success": false, "code": "invalid_request", "error": "q is required", "timestamp": timestamp }))
    );
    assert_eq!(refused(&app, Request::get("/missing")).0, 404);
    assert_eq!(refused(&app, Request::get("/busy")).0, 503);
    assert_eq!(
        refused(&app, Request::get("/nope?x=1")),
        (404, json!({ "success": false, "code": "not_found", "error": "Route /nope?x=1 not found", "timestamp": timestamp }))
    );
    assert!(logger::captured().is_empty());
    // What is no word to the caller is not given to the caller
    let unknown = json!({ "success": false, "code": "internal_error", "error": "Internal Server Error", "timestamp": timestamp });
    assert_eq!(refused(&app, Request::get("/broken")), (500, unknown.clone()));
    assert_eq!(logger::captured_at(logger::Level::Error), ["Unhandled error: the disk is full"]);
    // A handler that panics takes nothing with it but its own request
    assert_eq!(refused(&app, Request::get("/panics")), (500, unknown));
    assert_eq!(refused(&app, Request::get("/refused")).0, 400);
    rt::run(app.idle());
}

#[test]
fn a_panic_is_the_failure_of_its_own_request_wherever_it_happens() {
    clock::mock(1_796_500_000_000);
    logger::capture();
    let mut app = App::new(Trust::None);
    // Something for the answer, set before anything can go wrong
    app.scope(
        "/",
        Rc::new(|request: &mut Request| {
            request.answer_headers_mut().insert(VARY, HeaderValue::from_static("Origin"));
            Ok(Flow::Next)
        }),
    );
    app.scope("/before", Rc::new(|_: &mut Request| panic!("the middleware is at fault")));
    app.get_now("/before/thing", |_| Ok(Response::success(&1)));
    app.get_now("/now", |_| panic!("the handler is at fault"));
    app.get("/later", |request: Request| async move {
        tokio::task::yield_now().await;
        assert!(request.path() != "/later", "the task is at fault");
        Ok(Response::success(&1))
    });
    // A handler that panics before it has made its future
    app.route(Method::GET, "/starting", |request: Request| {
        assert!(request.path() != "/starting", "the start is at fault: {}", request.path());
        async { Ok(Response::success(&1)) }
    });
    app.get_now("/well", |_| Ok(Response::success(&1)));
    let unknown = json!({ "success": false, "code": "internal_error", "error": "Internal Server Error", "timestamp": "2026-12-05T19:46:40.000Z" });
    for (path, said) in [
        ("/before/thing", "the middleware is at fault"),
        ("/now", "the handler is at fault"),
        ("/later", "the task is at fault"),
        ("/starting", "the start is at fault: /starting"),
    ] {
        let response = ask(&app, Request::get(path));
        assert_eq!((response.status.as_u16(), response.body_json()), (500, unknown.clone()), "{path}");
        // The answer is one like any other: what the middleware left for it, the security headers
        assert_eq!(response.header(VARY), Some("Origin"), "{path}");
        assert_eq!(response.header("x-content-type-options"), Some("nosniff"), "{path}");
        // ... and what went wrong is in the log, not in the answer
        assert_eq!(logger::captured_at(logger::Level::Error), [format!("Unhandled error: a handler panicked: {said}")], "{path}");
        logger::capture();
        // The next request finds everything as it was
        assert_eq!(ask(&app, Request::get("/well")).status, 200, "{path}");
    }
    // A HEAD of a handler that panics is still a HEAD
    let response = ask(&app, Request::new(Method::HEAD, "/later"));
    let length = unknown.to_string().len().to_string();
    assert_eq!((response.status.as_u16(), response.body.len(), response.header(CONTENT_LENGTH)), (500, 0, Some(length.as_str())));
    // Nothing is left running
    assert_eq!(app.running.count(), 0);
    rt::run(app.idle());
}

#[test]
fn whoever_is_told_to_come_back_later_is_told_when() {
    clock::mock(1_796_500_000_000);
    logger::capture();
    let mut app = App::new(Trust::None);
    // A limit of one request in 15 minutes ...
    app.scope("/limited", RateLimit::new(Options { window_ms: 900_000, max: 1, legacy_headers: false, message: "Too many" }).middleware());
    app.get_now("/limited/soon", |_| Ok(Response::success_so_far(&1, Some(crate::utils::api_response::Incomplete { retry_after: Some(30) }))));
    // ... and a middleware that knows of a longer and of a shorter wait than the answer's
    app.scope(
        "/told",
        Rc::new(|request: &mut Request| {
            let seconds = if request.path().ends_with("longer") { 120 } else { 10 };
            request.answer_headers_mut().insert(RETRY_AFTER, HeaderValue::from(seconds));
            Ok(Flow::Next)
        }),
    );
    app.get_now("/told/longer", |_| Ok(Response::success_so_far(&1, Some(crate::utils::api_response::Incomplete { retry_after: Some(30) }))));
    app.get_now("/told/shorter", |_| Ok(Response::success_so_far(&1, Some(crate::utils::api_response::Incomplete { retry_after: Some(30) }))));
    app.get_now("/told/nothing", |_| Ok(Response::success(&1)));
    app.get("/busy", |_| async { Err(Error::source_busy()) });
    app.get_now("/health", |_| Ok(Response::json(503, &json!({ "status": "error" }))));
    app.get_now("/own", |_| Ok(Response::failure("Come back tomorrow", 503).with(RETRY_AFTER, HeaderValue::from(86_400))));
    app.get_now("/dated", |_| Ok(Response::failure("Come back in the new year", 503).with(RETRY_AFTER, "Fri, 01 Jan 2027 00:00:00 GMT")));
    app.get_now("/slow", |_| Ok(Response::failure("Slow down", 429)));
    app.get_now("/fine", |_| Ok(Response::success(&1)));
    app.get("/missing", |_| async { Err(Error::not_found("Perfume 7")) });
    let wait = |path: &str| {
        let response = ask(&app, Request::get(path));
        (response.status.as_u16(), response.headers.get_all(RETRY_AFTER).iter().map(|value| value.to_str().unwrap().to_owned()).collect::<Vec<_>>().join(" | "))
    };
    // An answer that says when to ask again says it in the header, in the same seconds
    assert_eq!(wait("/limited/soon"), (200, "30".to_owned()));
    // The limit's own refusal: until its window closes, as express-rate-limit says it
    assert_eq!(wait("/limited/soon"), (429, "900".to_owned()));
    // Of two waits the longer stands
    assert_eq!(wait("/told/longer"), (200, "120".to_owned()));
    assert_eq!(wait("/told/shorter"), (200, "30".to_owned()));
    assert_eq!(wait("/told/nothing"), (200, "10".to_owned()));
    // 503 and 429 from anywhere say when, and keep what they said themselves
    assert_eq!(wait("/busy"), (503, "60".to_owned()));
    assert_eq!(wait("/health"), (503, "60".to_owned()));
    assert_eq!(wait("/slow"), (429, "60".to_owned()));
    assert_eq!(wait("/own"), (503, "86400".to_owned()));
    assert_eq!(wait("/dated"), (503, "Fri, 01 Jan 2027 00:00:00 GMT".to_owned()));
    // Nobody else is told to wait
    assert_eq!(wait("/fine"), (200, String::new()));
    assert_eq!(wait("/missing"), (404, String::new()));
    assert_eq!(wait("/nothing"), (404, String::new()));
}

#[test]
fn a_path_asked_another_way_is_told_which_ways_there_are() {
    clock::mock(1_796_500_000_000);
    let app = open();
    let response = ask(&app, Request::new(Method::DELETE, "/api/match"));
    assert_eq!(response.status, 405);
    assert_eq!(response.header(ALLOW), Some("GET, HEAD, POST, OPTIONS"));
    assert_eq!(
        response.body_json(),
        json!({ "success": false, "code": "method_not_allowed", "error": "DELETE is not allowed for /api/match", "timestamp": "2026-12-05T19:46:40.000Z" })
    );
    let response = ask(&app, Request::new(Method::OPTIONS, "/api/prices"));
    assert_eq!((response.status.as_u16(), response.header(ALLOW), response.body.len()), (204, Some("POST, OPTIONS"), 0));
    assert_eq!(response.header(CONTENT_TYPE), None);
    // A part of the path that cannot be decoded is the caller's fault, and said to be
    let mut app = open();
    app.get_now("/api/brands/:name", |request| Ok(Response::success(&request.param("name"))));
    assert_eq!(ask(&app, Request::get("/api/brands/Tom%20Ford")).body_json()["data"], "Tom Ford");
    let (status, body) = refused(&app, Request::get("/api/brands/100%"));
    assert_eq!((status, &body["code"], &body["error"]), (400, &json!("invalid_request"), &json!("Failed to decode the path /api/brands/100%")));
}

#[test]
fn a_redirect_leads_to_the_documentation() {
    let response = ask(&open(), Request::get("/"));
    assert_eq!((response.status.as_u16(), response.header(LOCATION)), (302, Some("/docs")));
}

// --- bodies ---

#[test]
fn a_body_is_read_before_anything_else_runs() {
    let mut app = App::new(Trust::None);
    app.scope(
        "/",
        Rc::new(|request: &mut Request| if request.body()["stop"] == true { Ok(Flow::Answer(Response::failure("Stopped", 400))) } else { Ok(Flow::Next) }),
    );
    app.post("/echo", |request: Request| async move { Ok(Response::json(200, request.body())) });
    assert_eq!(ask(&app, Request::post("/echo").with_json(&json!({ "a": [1, "two", null] }))).text(), r#"{"a":[1,"two",null]}"#);
    assert_eq!(ask(&app, Request::post("/echo").with_json(&json!({ "stop": true }))).status, 400);
    // A form is read into the same shape
    let form = Request::post("/echo").with_header("content-type", "application/x-www-form-urlencoded").with_body("text=Creed+Aventus&texts[]=a&texts[]=b");
    assert_eq!(ask(&app, form).body_json(), json!({ "text": "Creed Aventus", "texts": ["a", "b"] }));
    // What says nothing of its kind is not read, and neither is a kind unknown here
    assert_eq!(ask(&app, Request::post("/echo").with_body("{\"a\":1}")).text(), "{}");
    assert_eq!(ask(&app, Request::post("/echo").with_header("content-type", "text/plain").with_body("{\"a\":1}")).text(), "{}");
    assert_eq!(ask(&app, Request::post("/echo")).text(), "{}");
}

#[test]
fn a_body_that_cannot_be_read_is_answered_as_the_express_app_answers_it() {
    clock::mock(1_796_500_000_000);
    let seen = Rc::new(Cell::new(0));
    let mut app = App::new(Trust::None);
    let counted = Rc::clone(&seen);
    app.scope(
        "/",
        Rc::new(move |_: &mut Request| {
            counted.set(counted.get() + 1);
            Ok(Flow::Next)
        }),
    );
    app.post("/api/match", |request: Request| async move { Ok(Response::json(200, request.body())) });
    let json = |body: &'static str| Request::post("/api/match").with_header("content-type", "application/json").with_body(body);
    let many: Vec<String> = (0..1001).map(|i| format!("k{i}=1")).collect();
    let unread = [
        (400, "invalid_request", "the request's body is not JSON", json("{\"text\": ")),
        (400, "invalid_request", "the request's body is not JSON", json("not json")),
        (400, "invalid_request", "the request's body is not JSON", json("\"a text\"")),
        (400, "invalid_request", "the request's body is not JSON", json("7")),
        (
            415,
            "unsupported_media_type",
            "unsupported charset",
            Request::post("/api/match").with_header("content-type", "application/json; charset=latin1").with_body("{}"),
        ),
        (
            415,
            "unsupported_media_type",
            "unsupported content encoding",
            Request::post("/api/match").with_header("content-type", "application/json").with_header("content-encoding", "br").with_body("{}"),
        ),
        (
            413,
            "payload_too_large",
            "too many parameters",
            Request::post("/api/match").with_header("content-type", "application/x-www-form-urlencoded").with_body(many.join("&")),
        ),
    ];
    for (expected, code, message, request) in unread {
        logger::capture();
        let sent = String::from_utf8_lossy(request.body_bytes()).chars().take(20).collect::<String>();
        let (status, body) = refused(&app, request);
        // The caller is told what is wrong with what it sent, and nothing is logged as a
        // failure of the service
        assert_eq!((status, &body["code"], &body["error"]), (expected, &json!(code), &json!(message)), "{sent}");
        assert!(logger::captured_at(logger::Level::Error).is_empty(), "{sent}");
    }
    // Nothing else ran for them
    assert_eq!(seen.get(), 0);
    assert_eq!(ask(&app, json("{\"text\":\"x\"}")).text(), r#"{"text":"x"}"#);
    assert_eq!(seen.get(), 1);
}

// --- what a client holds already, and HEAD ---

#[test]
fn a_client_that_holds_the_answer_is_told_so_and_sent_nothing() {
    let mut app = App::new(Trust::None);
    app.get("/images/:id.:ext(webp|png)", |request: Request| async move {
        let tag = format!("\"{}-final-small-7\"", request.param("id").unwrap_or_default());
        Ok(Response::bytes(HeaderValue::from_static("image/webp"), vec![7u8; 500]).cache_control("public, max-age=300").etag(&tag))
    });
    app.post("/made", |_| async { Ok(Response::success(&1).etag("\"a\"")) });
    app.get("/gone", |_| async { Ok(Response::failure("Image not found", 404).etag("\"a\"")) });
    let fresh = ask(&app, Request::get("/images/12.webp"));
    assert_eq!((fresh.status.as_u16(), fresh.body.len(), fresh.header(ETAG)), (200, 500, Some("\"12-final-small-7\"")));
    for held in ["\"12-final-small-7\"", "W/\"12-final-small-7\"", "\"other\", \"12-final-small-7\"", "*"] {
        let response = ask(&app, Request::get("/images/12.webp").with_header("if-none-match", held));
        assert_eq!((response.status.as_u16(), response.body.len()), (304, 0), "{held}");
        // What tells the copy's worth stays; what describes a body goes
        assert_eq!((response.header(ETAG), response.header(CACHE_CONTROL)), (Some("\"12-final-small-7\""), Some("public, max-age=300")));
        assert_eq!((response.header(CONTENT_TYPE), response.header(CONTENT_LENGTH)), (None, None));
    }
    // Another render, another image, or a client that asks for the thing itself
    assert_eq!(ask(&app, Request::get("/images/12.webp").with_header("if-none-match", "\"12-plain-small-\"")).status, 200);
    assert_eq!(ask(&app, Request::get("/images/13.webp").with_header("if-none-match", "\"12-final-small-7\"")).status, 200);
    assert_eq!(
        ask(&app, Request::get("/images/12.webp").with_header("if-none-match", "\"12-final-small-7\"").with_header("cache-control", "no-cache")).status,
        200
    );
    // Only what was asked for with GET or HEAD, and was found
    assert_eq!(ask(&app, Request::post("/made").with_header("if-none-match", "\"a\"")).status, 200);
    assert_eq!(ask(&app, Request::get("/gone").with_header("if-none-match", "\"a\"")).status, 404);
    let head = ask(&app, Request::new(Method::HEAD, "/images/12.webp").with_header("if-none-match", "\"12-final-small-7\""));
    assert_eq!((head.status.as_u16(), head.header(CONTENT_LENGTH)), (304, None));
}

#[test]
fn a_head_request_is_answered_as_the_get_without_its_body() {
    let app = open();
    let get = ask(&app, Request::get("/api/stats"));
    let head = ask(&app, Request::new(Method::HEAD, "/api/stats"));
    assert_eq!(head.status, 200);
    assert!(head.body.is_empty());
    assert_eq!(head.header(CONTENT_LENGTH), Some(get.body.len().to_string().as_str()));
    assert_eq!(head.header(CONTENT_TYPE), get.header(CONTENT_TYPE));
    assert_eq!(head.header(CACHE_CONTROL), Some("private, max-age=3600"));
    // A refusal too
    let head = ask(&app, Request::new(Method::HEAD, "/nothing"));
    assert_eq!((head.status.as_u16(), head.body.len()), (404, 0));
    assert!(head.header(CONTENT_LENGTH).is_some_and(|length| length != "0"));
}

// --- handlers as tasks ---

#[test]
fn a_handler_runs_to_its_end_when_nobody_waits_for_its_answer() {
    let done = Rc::new(Cell::new(0));
    let mut app = App::new(Trust::None);
    let counted = Rc::clone(&done);
    app.get("/slow", move |_| {
        let counted = Rc::clone(&counted);
        async move {
            rt::sleep(5000).await;
            counted.set(counted.get() + 1);
            Ok(Response::success(&1))
        }
    });
    rt::run_paused(async {
        // The client goes away: its connection drops what it was waiting for
        drop(app.handle(Request::get("/slow")));
        let waited = app.handle(Request::get("/slow"));
        rt::advance(1000).await;
        assert_eq!(done.get(), 0);
        assert!(rt::timeout(1, app.idle()).await.is_none());
        assert_eq!(waited.await.status, 200);
        app.idle().await;
        assert_eq!(done.get(), 2);
    });
}

#[test]
fn requests_are_answered_side_by_side() {
    let mut app = App::new(Trust::None);
    app.get("/wait/:ms", |request: Request| async move {
        let ms = request.param("ms").and_then(|ms| ms.parse().ok()).unwrap_or(0);
        rt::sleep(ms).await;
        Ok(Response::success(&ms))
    });
    let order = rt::run_paused(async {
        let order: Rc<RefCell<Vec<u64>>> = Rc::default();
        let asked: Vec<_> = [300u64, 100, 200].into_iter().map(|ms| (ms, app.handle(Request::get(&format!("/wait/{ms}"))))).collect();
        for (ms, answering) in asked {
            let order = Rc::clone(&order);
            rt::spawn(async move {
                assert_eq!(answering.await.body_json()["data"], ms);
                order.borrow_mut().push(ms);
            });
        }
        rt::advance(300).await;
        rt::settle().await;
        order.take()
    });
    assert_eq!(order, [100, 200, 300]);
}

#[test]
fn the_client_of_a_request_is_who_the_trusted_proxies_say() {
    let who = |trust: Trust| {
        let mut app = App::new(trust);
        app.get_now("/who", |request| Ok(Response::json(200, &json!({ "ip": request.ip().to_string(), "origin": request.origin() }))));
        let request = Request::get("/who")
            .with_peer("10.0.0.1".parse().unwrap())
            .with_header("host", "fragrance.example.com")
            .with_header("x-forwarded-for", "198.51.100.7, 203.0.113.9")
            .with_header("x-forwarded-proto", "https");
        ask(&app, request).body_json()
    };
    assert_eq!(who(Trust::None), json!({ "ip": "10.0.0.1", "origin": "http://fragrance.example.com" }));
    assert_eq!(who(Trust::Hops(1)), json!({ "ip": "203.0.113.9", "origin": "https://fragrance.example.com" }));
    assert_eq!(who(Trust::All), json!({ "ip": "198.51.100.7", "origin": "https://fragrance.example.com" }));
}
