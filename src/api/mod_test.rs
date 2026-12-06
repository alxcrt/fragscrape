use http::header::LOCATION;
use serde_json::json;

use super::*;
use crate::config::TrustProxy;
use crate::http::Request;
use crate::{clock, rt};

const KEY: &str = "test-key-0123456789abcdef";

fn config(change: impl FnOnce(&mut Config)) -> Config {
    let mut config = Config::defaults();
    change(&mut config);
    config
}

fn ask(app: &App, request: Request) -> Response {
    rt::run(async { app.handle(request).await })
}

#[test]
fn the_front_page_leads_to_the_documentation_which_is_open_to_all() {
    let app = app(&config(|config| config.api.api_keys = vec![KEY.to_owned()])).unwrap();
    let front = ask(&app, Request::get("/"));
    assert_eq!((front.status.as_u16(), front.header(LOCATION)), (302, Some("/docs")));
    assert_eq!(ask(&app, Request::get("/docs")).header(LOCATION), Some("/docs/"));
    assert_eq!(ask(&app, Request::get("/docs/")).status, 200);
    assert_eq!(ask(&app, Request::get("/openapi.json")).body_json()["info"]["title"], "Fragrance API");
    // No limit is counted for it
    assert_eq!(ask(&app, Request::get("/openapi.json")).header("ratelimit-limit"), None);
}

#[test]
fn the_api_is_limited_as_the_settings_say_and_closed_without_a_key() {
    clock::mock(1_796_500_000_000);
    let settings = config(|config| {
        config.api.api_keys = vec![KEY.to_owned()];
        config.rate_limit.window_ms = 60_000;
        config.rate_limit.max_requests = 2;
    });
    let mut app = without_routes(&settings).unwrap();
    app.get_now("/api/stats", |_| Ok(Response::success(&json!({ "world": null }))));
    let refused = ask(&app, Request::get("/API/Stats"));
    assert_eq!((refused.status.as_u16(), refused.header("www-authenticate")), (401, Some("Bearer realm=\"fragscrape\"")));
    assert_eq!(
        (refused.header("ratelimit-policy"), refused.header("ratelimit-remaining"), refused.header("x-ratelimit-limit")),
        (Some("2;w=60"), Some("1"), Some("2"))
    );
    assert_eq!(ask(&app, Request::get("/API/Stats").with_header("authorization", &format!("Bearer {KEY}"))).status, 200);
    let over = ask(&app, Request::get("/api/stats").with_header("x-api-key", KEY));
    assert_eq!((over.status.as_u16(), over.header("retry-after")), (429, Some("60")));
    assert_eq!(over.body_json()["error"], "Too many requests, please slow down and retry shortly");
    // Without keys in the settings, the API is open
    let mut open = without_routes(&config(|_| {})).unwrap();
    open.get_now("/api/stats", |_| Ok(Response::success(&1)));
    assert_eq!(ask(&open, Request::get("/api/stats")).status, 200);
}

#[test]
fn clients_are_told_apart_behind_the_proxies_the_settings_trust() {
    clock::mock(1_796_500_000_000);
    let settings = config(|config| {
        config.api.trust_proxy = TrustProxy::Hops(1);
        config.rate_limit.max_requests = 1;
    });
    let mut app = without_routes(&settings).unwrap();
    app.get_now("/api/stats", |_| Ok(Response::success(&1)));
    let from = |client: &str| Request::get("/api/stats").with_header("x-forwarded-for", client);
    assert_eq!(ask(&app, from("198.51.100.7")).status, 200);
    assert_eq!(ask(&app, from("198.51.100.8")).status, 200);
    assert_eq!(ask(&app, from("198.51.100.7")).status, 429);
    // A list that names what is no address is a fault of the settings, said at the start
    let wrong = super::app(&config(|config| config.api.trust_proxy = TrustProxy::List("loopback, proxy.internal".into())));
    assert_eq!(wrong.err().map(|err| err.to_string()), Some("TRUST_PROXY: invalid IP address: proxy.internal".to_owned()));
}
