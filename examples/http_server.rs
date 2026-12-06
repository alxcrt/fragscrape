//! A small server made with the kit of `src/http`, to look at and to time: the
//! documentation (`/docs/`), and one route under `/api` that reads its input by a rule and
//! answers in the API's envelope, behind the rate limit and the key as index.ts has them.
//!
//!     cargo run --release --example http_server -- 3900
//!
//! It listens on every interface, and takes four of the service's settings from the
//! environment: `API_KEYS`, `TRUST_PROXY`, `RATE_LIMIT_WINDOW_MS` and
//! `RATE_LIMIT_MAX_REQUESTS` (which, unset, is far above what a timing sends, so that
//! every request is answered by the route).

use std::rc::Rc;

use fragscrape::api::middleware::validate;
use fragscrape::api::validation::{object, positive_int_param};
use fragscrape::config::Config;
use fragscrape::http::{Limits, Request, Response, Server};
use fragscrape::{api, rt};
use serde_json::json;

fn main() {
    let port: u16 = std::env::args().nth(1).and_then(|port| port.parse().ok()).unwrap_or(3900);
    let taken = |name: &str| {
        if matches!(name, "API_KEYS" | "TRUST_PROXY" | "RATE_LIMIT_WINDOW_MS" | "RATE_LIMIT_MAX_REQUESTS") { std::env::var(name).ok() } else { None }
    };
    let mut config = match Config::load(taken) {
        Ok(config) => config,
        Err(err) => return eprintln!("{err}"),
    };
    if std::env::var_os("RATE_LIMIT_MAX_REQUESTS").is_none() {
        config.rate_limit.max_requests = u64::from(u32::MAX);
    }
    rt::run(async move {
        let mut app = match api::app(&config) {
            Ok(app) => app,
            Err(err) => return eprintln!("{err}"),
        };
        app.get("/api/perfumes/:id", |request: Request| async move {
            let id = validate::params(&request, object(|o| o.field("id", positive_int_param("id"))))?;
            let limit = validate::query(&request, object(|o| o.field("limit", positive_int_param("limit").max(50).default(8))))?;
            Ok(Response::success(&json!({ "id": id, "name": "Aventus", "brand": "Creed", "year": 2010, "rating": 4.32, "votes": 18234, "limit": limit })))
        });
        let server = match Server::bind(Server::everywhere(port), Rc::new(app), Limits::default()).await {
            Ok(server) => server,
            Err(err) => return eprintln!("Could not listen on port {port}: {err}"),
        };
        println!("listening on {}", server.local_addr());
        if tokio::signal::ctrl_c().await.is_ok() {
            println!("closing");
        }
        if !server.shutdown().await {
            eprintln!("some requests were still open");
        }
    });
}
