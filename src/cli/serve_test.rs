use std::cell::Cell;
use std::future::pending;

use super::*;
use crate::http::{App, Request, Response, Trust};
use crate::net;

fn config(change: impl FnOnce(&mut Config)) -> Config {
    let mut config = Config::defaults();
    change(&mut config);
    config
}

thread_local! {
    /// How many requests the slow route has begun to answer
    static BEGUN: Cell<u32> = const { Cell::new(0) };
}

/// A service of one route that takes `ms` to answer, on a free port, whose requests get
/// `grace_ms` to finish when it stops.
async fn slow_service(ms: u64, grace_ms: u64) -> Result<Server> {
    BEGUN.set(0);
    let mut app = App::new(Trust::None);
    app.get("/slow", move |_: Request| async move {
        BEGUN.set(BEGUN.get() + 1);
        rt::sleep(ms).await;
        Ok(Response::success(&"done"))
    });
    Ok(Server::bind("127.0.0.1:0".parse().expect("an address"), Rc::new(app), Limits { grace_ms, ..Limits::default() }).await?)
}

/// Until the slow route has begun to answer a request.
async fn a_request_is_open() {
    while BEGUN.get() == 0 {
        rt::sleep(5).await;
    }
}

/// What was logged since the last look, each line with its level before it.
fn logged() -> Vec<String> {
    logger::captured().into_iter().map(|(level, line)| format!("{}: {line}", level.name())).collect()
}

#[test]
fn a_service_told_to_insist_on_a_key_does_not_start_without_one() {
    assert_eq!(refusal(&config(|config| config.api.require_api_key = true)), Some(NO_KEY));
    assert_eq!(refusal(&config(|_| {})), None);
    let with_key = config(|config| {
        config.api.require_api_key = true;
        config.api.api_keys = vec!["test-key-0123456789abcdef".to_owned()];
    });
    assert_eq!(refusal(&with_key), None);
    // Refused before anything is opened: no database, no port
    rt::run(async {
        logger::capture();
        let refused = start(&config(|config| config.api.require_api_key = true)).await;
        assert_eq!(refused.err().map(|err| err.to_string()).as_deref(), Some(NO_KEY));
        assert!(!database::health_check());
        assert!(logged().is_empty());
    });
}

#[test]
fn the_log_goes_where_the_settings_say() {
    let development = log_settings(&config(|config| config.logging.file_max_size_mb = 1.5));
    assert_eq!((development.level, development.console_level, development.pretty), (Level::Info, Level::Debug, true));
    assert_eq!(
        (development.directory.as_deref().and_then(|path| path.to_str()), development.file_max_bytes, development.file_max_files),
        (Some("logs"), 1_572_864, 5)
    );
    assert_eq!(development.environment, "development");
    let production = log_settings(&config(|config| {
        config.api.environment = Environment::Production;
        config.logging.directory = "/var/log/fragscrape".to_owned();
    }));
    assert_eq!((production.console_level, production.pretty, production.environment.as_str()), (Level::Warn, false, "production"));
    assert_eq!(production.directory.as_deref().and_then(|path| path.to_str()), Some("/var/log/fragscrape"));
}

#[test]
fn a_service_told_to_stop_lets_its_open_requests_finish_and_ends_with_0() {
    rt::run(async {
        let _db = database::initialize_in_memory();
        logger::capture();
        let (stop_now, stop) = rt::deferred::<Result<&'static str>>();
        let (started, address) = rt::deferred();
        let starting = async move {
            let server = slow_service(300, 5000).await?;
            started.resolve(server.local_addr());
            Ok(server)
        };
        let life = tokio::task::spawn_local(life(starting, stop));
        let address = address.await;
        let asked = tokio::task::spawn_local(net::send(net::Request::get(format!("http://{address}/slow"))));
        a_request_is_open().await;
        stop_now.resolve(Ok("SIGTERM"));
        assert_eq!(life.await.unwrap(), 0);
        // The request that was open was answered, and nobody is listened to any more
        let answer = asked.await.unwrap().unwrap();
        assert_eq!((answer.status, answer.text().contains("\"done\"")), (200, true));
        assert!(net::send(net::Request::get(format!("http://{address}/slow")).timeout_ms(2000)).await.is_err());
        assert!(!database::health_check());
        assert_eq!(logged(), ["info: Received SIGTERM, shutting down gracefully...", "info: Graceful shutdown complete"]);
    });
}

#[test]
fn a_service_whose_requests_do_not_finish_in_time_ends_with_1() {
    rt::run(async {
        let _db = database::initialize_in_memory();
        logger::capture();
        let (stop_now, stop) = rt::deferred::<Result<&'static str>>();
        let (started, address) = rt::deferred();
        let starting = async move {
            let server = slow_service(3000, 150).await?;
            started.resolve(server.local_addr());
            Ok(server)
        };
        let life = tokio::task::spawn_local(life(starting, stop));
        let address = address.await;
        let asked = tokio::task::spawn_local(net::send(net::Request::get(format!("http://{address}/slow"))));
        a_request_is_open().await;
        stop_now.resolve(Ok("SIGINT"));
        assert_eq!(life.await.unwrap(), 1);
        assert_eq!(logged(), ["info: Received SIGINT, shutting down gracefully...", "error: Could not close connections in time, forcefully shutting down"]);
        // The database is left as it is: what is still at work may be writing to it
        assert!(database::health_check());
        asked.abort();
    });
}

#[test]
fn a_service_that_cannot_start_ends_with_1_and_says_why() {
    rt::run(async {
        logger::capture();
        // A failure
        assert_eq!(life(async { Err(Error::new(NO_KEY)) }, pending()).await, 1);
        assert_eq!(logged(), [format!("error: Failed to start server: {NO_KEY}")]);
        // A fault of the code
        logger::capture();
        let faulty = async {
            assert!(database::health_check(), "no database was opened");
            slow_service(1, 1).await
        };
        assert_eq!(life(faulty, pending()).await, 1);
        assert_eq!(logged(), ["error: Failed to start server: a fault of the code: no database was opened"]);
        // Told to stop while it starts
        logger::capture();
        assert_eq!(life(pending(), async { Ok("SIGTERM") }).await, 1);
        assert_eq!(logged(), ["error: Failed to start server: received SIGTERM while starting"]);
    });
}
