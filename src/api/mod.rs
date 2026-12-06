//! The API: what src/index.ts sets up around the routes ([`app`]), the middleware, and
//! the rules a route reads its input by.

use crate::api_docs::swagger;
use crate::config::Config;
use crate::errors::{Error, Result};
use crate::http::rate_limit::Options;
use crate::http::{App, RateLimit, Response, Trust};

#[cfg(test)]
pub(crate) mod examples;
pub mod middleware;
pub mod routes;
pub mod validation;

/// What a client over the limit of `/api` is told
const TOO_MANY_REQUESTS: &str = "Too many requests, please slow down and retry shortly";

/// The application as index.ts sets it up, in its order: whose word is taken for a
/// client's address; the documentation (public; requests made from it still need an API
/// key); the front page; the images; for everything under `/api`, the rate limit and then
/// the key; `/health`; and the routes under `/api`. The security headers, the reading of
/// bodies, the 404 and the error handler are the [`App`]'s own.
///
/// Fails when `TRUST_PROXY` names what is no address (as `app.set('trust proxy', ...)` throws).
pub fn app(config: &Config) -> Result<App> {
    assemble(config, true)
}

/// [`app`] without the images, `/health` and the routes under `/api`: what stands around
/// them, for a test or a measurement that puts routes of its own there.
pub fn without_routes(config: &Config) -> Result<App> {
    assemble(config, false)
}

fn assemble(config: &Config, with_routes: bool) -> Result<App> {
    // Behind a reverse proxy (Caddy/Traefik), use the forwarded client IP for rate limiting
    let trust = Trust::new(&config.api.trust_proxy).map_err(|err| Error::new(format!("TRUST_PROXY: {err}")))?;
    let mut app = App::new(trust);

    // API documentation (public; requests made from it still need an API key)
    swagger::routes(&mut app);
    app.get_now("/", |_| Ok(Response::redirect("/docs")));
    if with_routes {
        routes::images(&mut app);
    }

    // Rate limiting
    let limiter = RateLimit::new(Options {
        window_ms: config.rate_limit.window_ms,
        max: u32::try_from(config.rate_limit.max_requests).unwrap_or(u32::MAX),
        legacy_headers: true,
        message: TOO_MANY_REQUESTS,
    });
    app.scope("/api", limiter.middleware());
    app.scope("/api", middleware::api_key_auth::api_key_auth(&config.api.api_keys));

    if with_routes {
        routes::health_route(&mut app, config);
        // The API (autocomplete, match, perfume details, prices, brands, rankings, stats, changes)
        routes::api(&mut app, config);
    }
    Ok(app)
}

#[cfg(test)]
#[path = "mod_test.rs"]
mod tests;
