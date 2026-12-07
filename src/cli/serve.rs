//! The service, from its start to its end (`startServer` and `gracefulShutdown` of
//! src/index.ts).
//!
//! What a fault of the code (a panic) does, wherever it happens:
//!
//! - **while a request is answered**: that request is answered 500 and the service goes on
//!   ([`crate::http::App`] catches it where the handler runs; a transaction it was inside
//!   is undone, `Db::transaction`);
//! - **in background work** (a reading nobody waits for, a timer's tick, a queue): that
//!   piece of work ends there, everything else goes on, and a timer ticks again next time
//!   (`rt::set_interval`). Whoever waits for a promise whose work panicked panics with it,
//!   which is then one of the two cases here;
//! - **while the service starts**: it does not start. The process ends with 1.
//!
//! Every panic is one line in the log ([`log_panics`]), with where in the code it happened.

use std::any::Any;
use std::future::Future;
use std::panic::AssertUnwindSafe;
use std::process::ExitCode;
use std::rc::Rc;

use futures::FutureExt;
use tokio::signal::unix::{SignalKind, signal};

use crate::api;
use crate::api_docs::guide::API_VERSION;
use crate::catalog::{catalog, changes, image_worker_client, prices, service, stats};
use crate::config::{self, Config, Environment};
use crate::errors::{Error, Result};
use crate::http::{Limits, Server};
use crate::logger::{self, Level};
use crate::{database, rt};

/// What the service refuses to start with, when the settings ask for a key and name none.
pub const NO_KEY: &str = "REQUIRE_API_KEY=true but API_KEYS is empty; refusing to start an open API";

/// What is logged at the start of a service anyone may ask.
pub const OPEN_TO_ALL: &str = "API_KEYS is not set - /api endpoints are open to anyone who can reach this server";

/// Why the service must not start with these settings, if it must not: it is asked to
/// insist on a key, and has none to ask for.
pub fn refusal(config: &Config) -> Option<&'static str> {
    (config.api.require_api_key && config.api.api_keys.is_empty()).then_some(NO_KEY)
}

/// Where the log goes, as the settings say (src/utils/logger.ts): everything on the
/// console with colours in development, and in production the console's own level.
pub fn log_settings(config: &Config) -> logger::Settings {
    let production = config.api.environment == Environment::Production;
    logger::Settings {
        level: config.logging.level,
        console_level: if production { config.logging.console_level } else { Level::Debug },
        pretty: !production,
        directory: Some(config.logging.directory.clone().into()),
        file_max_bytes: ((config.logging.file_max_size_mb * 1024.0 * 1024.0) as u64).max(1024),
        file_max_files: config.logging.file_max_files,
        environment: config.api.environment.as_str().to_owned(),
    }
}

/// What a panic said.
fn said(panic: &(dyn Any + Send)) -> &str {
    panic.downcast_ref::<&str>().copied().or_else(|| panic.downcast_ref::<String>().map(String::as_str)).unwrap_or("(nothing it could say)")
}

/// From now on every panic of this process is a line in the log, on whichever thread it
/// happens, with where in the code it happened.
pub fn log_panics() {
    std::panic::set_hook(Box::new(|panic| {
        let place = panic.location().map_or_else(|| "an unknown place".to_owned(), |at| format!("{}:{}", at.file(), at.line()));
        logger::error(format!("Panic at {place}: {}", said(panic.payload())));
    }));
}

/// Everything that is done before the first request can be answered, in the order of
/// index.ts.
async fn start(config: &Config) -> Result<Server> {
    if let Some(refused) = refusal(config) {
        return Err(Error::new(refused));
    }
    if config.api.api_keys.is_empty() {
        logger::warn(OPEN_TO_ALL);
    }
    let app = api::app(config)?;

    database::initialize(&config.database_path)?;
    catalog::init_catalog()?;
    // What is written from here on is noted for `GET /api/changes`
    changes::init()?;
    service::take_over_old_offers()?;
    // Not waited for: the service answers while its catalog is seeded, and goes on when
    // that fails (its first part, the one-time repairs, is done here and now)
    let seeding = service::seed();
    rt::spawn(async move {
        if let Err(err) = seeding.await {
            logger::error(format!("The catalog could not be seeded: {err}"));
        }
    });
    stats::start();
    prices::start_rates();

    let port = config.api.port;
    let server = Server::bind(Server::everywhere(port), Rc::new(app), Limits::default())
        .await
        .map_err(|err| Error::new(format!("Port {port} cannot be listened on: {err}")))?;
    logger::info(format!("Fragrance API {API_VERSION} listening on port {port}"));
    Ok(server)
}

/// Wait for the signal that ends the service; its name.
async fn asked_to_stop() -> Result<&'static str> {
    let mut terminate = signal(SignalKind::terminate())?;
    let mut interrupt = signal(SignalKind::interrupt())?;
    Ok(tokio::select! {
        _ = terminate.recv() => "SIGTERM",
        _ = interrupt.recv() => "SIGINT",
    })
}

/// The service's life around its start: `starting` until the service has started (or has
/// not), then until `stop` names the signal that ends it, then the open requests' time to
/// finish. The code the process ends with: 0 after a stop in good order, 1 when the service
/// did not start or its requests did not finish in time.
async fn life(starting: impl Future<Output = Result<Server>>, stop: impl Future<Output = Result<&'static str>>) -> u8 {
    // Listened for from the first moment: a signal that comes while the service starts ends it too
    tokio::pin!(stop);
    let starting = AssertUnwindSafe(starting).catch_unwind();
    let started = tokio::select! {
        started = starting => started.unwrap_or_else(|panic| Err(Error::new(format!("a fault of the code: {}", said(&*panic))))),
        stopped = &mut stop => Err(Error::new(match stopped {
            Ok(signal) => format!("received {signal} while starting"),
            Err(err) => format!("signals cannot be listened for: {err}"),
        })),
    };
    let server = match started {
        Ok(server) => server,
        Err(err) => {
            logger::error(format!("Failed to start server: {err}"));
            return 1;
        }
    };

    match stop.await {
        Ok(signal) => logger::info(format!("Received {signal}, shutting down gracefully...")),
        Err(err) => logger::error(format!("Signals cannot be listened for ({err}), shutting down")),
    }
    // Stop accepting new requests, and let the open ones finish
    let finished = server.shutdown().await;
    image_worker_client::stop_image_worker();
    if !finished {
        logger::error("Could not close connections in time, forcefully shutting down");
        return 1;
    }
    database::close();
    logger::info("Graceful shutdown complete");
    0
}

/// Run the service until it is told to stop.
pub fn main(config: Config) -> ExitCode {
    logger::init(log_settings(&config));
    log_panics();
    config::set(config.clone());
    let code = rt::run_to_exit(life(start(&config), asked_to_stop()));
    logger::flush();
    ExitCode::from(code)
}

#[cfg(test)]
#[path = "serve_test.rs"]
mod tests;
