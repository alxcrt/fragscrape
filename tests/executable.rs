//! The built executable, from outside: what it does not start with, its `pin` command on a
//! database file, and its life from the start to the signal that ends it.
//!
//! Each run gets a directory of its own to work in (its `.env`, its database, its log) and
//! no environment but what the test gives it.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::Path;
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

use fragscrape::catalog::source::ListingItem;
use fragscrape::catalog::{catalog, changes};
use fragscrape::database;

const NO_KEY: &str = "REQUIRE_API_KEY=true but API_KEYS is empty; refusing to start an open API";
const PIN_USAGE: &str = "Usage: fragscrape pin second <id>... | file <id> [origin] < cutout.png | unpin <id>... | list | photo <id> first|second|auto\n";

/// The executable, to be run in `home` with nothing in its environment but where its
/// database and its log are.
fn fragscrape(home: &Path, arguments: &[&str]) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_fragscrape"));
    command.args(arguments).current_dir(home).env_clear().env("DATABASE_PATH", home.join("data/fragscrape.db")).env("LOG_DIR", home.join("logs"));
    command
}

/// What a run ended with: its code, and what it wrote to the standard output and error.
fn ended(output: &Output) -> (Option<i32>, String, String) {
    (output.status.code(), String::from_utf8_lossy(&output.stdout).into_owned(), String::from_utf8_lossy(&output.stderr).into_owned())
}

fn run(home: &Path, arguments: &[&str], environment: &[(&str, &str)]) -> (Option<i32>, String, String) {
    ended(&fragscrape(home, arguments).envs(environment.iter().copied()).stdin(Stdio::null()).output().expect("the executable runs"))
}

/// Run with `picture` as the whole of the standard input.
fn run_with_input(home: &Path, arguments: &[&str], picture: &[u8]) -> (Option<i32>, String, String) {
    let mut child = fragscrape(home, arguments).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().expect("the executable runs");
    child.stdin.take().expect("a standard input").write_all(picture).expect("the picture is handed over");
    ended(&child.wait_with_output().expect("the executable ends"))
}

fn home() -> tempfile::TempDir {
    tempfile::tempdir().expect("a directory for the run")
}

#[test]
fn a_service_told_to_insist_on_a_key_does_not_start_without_one() {
    let home = home();
    let (code, out, err) = run(home.path(), &[], &[("REQUIRE_API_KEY", "true")]);
    assert_eq!((code, out.as_str()), (Some(1), ""));
    assert!(err.contains(&format!("Failed to start server: {NO_KEY}")), "{err}");
    // Refused before anything was opened, and written down where the log is kept
    assert!(!home.path().join("data").exists());
    let logged = std::fs::read_to_string(home.path().join("logs/error.log")).expect("the log of errors");
    assert!(logged.contains(NO_KEY), "{logged}");
}

#[test]
fn the_settings_file_beside_the_service_is_read_and_the_environment_s_word_stands_before_it() {
    // The file alone asks for a key and names none
    let home = home();
    std::fs::write(home.path().join(".env"), "# the service's settings\nREQUIRE_API_KEY=true\nPORT=1\n").unwrap();
    let (code, _, err) = run(home.path(), &[], &[]);
    assert_eq!(code, Some(1));
    assert!(err.contains(NO_KEY), "{err}");
    // The environment's setting is the one that counts: here one the service cannot be run with
    let (code, _, err) = run(home.path(), &[], &[("PORT", "http")]);
    assert_eq!((code, err.as_str()), (Some(1), "Invalid configuration: PORT must be a number\n"));
    // And the file's is read when the environment has none
    std::fs::write(home.path().join(".env"), "LOG_LEVEL=verbose\n").unwrap();
    let (code, _, err) = run(home.path(), &[], &[]);
    assert_eq!((code, err.as_str()), (Some(1), "Invalid configuration: LOG_LEVEL must be one of error, warn, info, debug\n"));
    // None of these runs came as far as its database
    assert!(!home.path().join("data").exists());
}

#[test]
fn a_settings_file_that_cannot_be_read_stops_the_start_and_nothing_of_it_is_repeated() {
    let home = home();
    std::fs::write(home.path().join(".env"), "PORT=3000\nAPI_KEYS=a-key-that-must-not-be-printed and more\n").unwrap();
    for arguments in [&[][..], &["pin", "list"]] {
        let (code, out, err) = run(home.path(), arguments, &[]);
        assert_eq!(
            (code, out.as_str(), err.as_str()),
            (Some(1), "", ".env, line 2: not a setting as NAME=value (nothing of the line is repeated here)\n"),
            "{arguments:?}"
        );
    }
    // A key that is too short is refused without being shown
    std::fs::write(home.path().join(".env"), "API_KEYS=short-secret\n").unwrap();
    let (code, _, err) = run(home.path(), &[], &[]);
    assert_eq!((code, err.as_str()), (Some(1), "Invalid configuration: API keys must be at least 16 characters\n"));
}

#[test]
fn a_command_it_does_not_know_is_answered_with_how_it_is_used() {
    let home = home();
    for unknown in [&["serve"][..], &["--help"], &["unpin", "5"]] {
        let (code, out, err) = run(home.path(), unknown, &[]);
        assert_eq!((code, out.as_str()), (Some(2), ""), "{unknown:?}");
        assert!(err.starts_with("Usage: fragscrape ") && err.contains("fragscrape pin"), "{err}");
    }
    assert!(!home.path().join("data").exists());
}

#[test]
fn the_pin_command_says_what_pin_ts_says_and_ends_with_its_codes() {
    let home = home();
    // No command, or none of them: the usage on the standard output, and 2
    assert_eq!(run(home.path(), &["pin"], &[]), (Some(2), PIN_USAGE.to_owned(), String::new()));
    assert_eq!(run(home.path(), &["pin", "pinned"], &[]), (Some(2), PIN_USAGE.to_owned(), String::new()));
    // Done: 0, on a database it made for itself
    assert_eq!(run(home.path(), &["pin", "unpin", "5", "6"], &[]), (Some(0), "5: was not pinned\n6: was not pinned\n".to_owned(), String::new()));
    assert!(home.path().join("data/fragscrape.db").exists());
    assert_eq!(run(home.path(), &["pin", "list"], &[]), (Some(0), String::new(), String::new()));
    // Not done: 1, and why on the standard error
    assert_eq!(run(home.path(), &["pin", "second"], &[]), (Some(1), String::new(), "Give one or more perfume ids\n".to_owned()));
    assert_eq!(run(home.path(), &["pin", "unpin", "1.5"], &[]), (Some(1), String::new(), "Give one or more perfume ids\n".to_owned()));
    assert_eq!(run(home.path(), &["pin", "photo", "5", "both"], &[]), (Some(1), String::new(), "Say first, second or auto\n".to_owned()));
    assert_eq!(
        run(home.path(), &["pin", "photo", "5", "second"], &[]),
        (Some(1), String::new(), "5: no page at the second source is linked, so there is no choice to make\n".to_owned())
    );
    // One of several not done: each has its line on the standard output, and 1
    assert_eq!(run(home.path(), &["pin", "second", "5"], &[]), (Some(1), "5: not pinned, no page at the second source is linked\n".to_owned(), String::new()));
}

#[test]
fn a_picture_on_the_standard_input_is_pinned_in_the_service_s_database() {
    let home = home();
    let path = home.path().join("data/fragscrape.db");
    let path = path.to_str().expect("a path that is text");
    // A catalogue of one perfume, as the service leaves it
    database::initialize(path).unwrap();
    catalog::init_catalog().unwrap();
    let id = catalog::upsert_item(&ListingItem {
        path: Some("Pinned/By-Hand".to_owned()),
        name: "By Hand".to_owned(),
        brand: "Pinned".to_owned(),
        year: Some(2020),
        ..ListingItem::default()
    })
    .unwrap();
    database::close();

    let picture =
        std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/golden/pinned/files/jest-cutout-254.png")).expect("the cut-out of the pinning tests");
    let (code, out, err) = run_with_input(home.path(), &["pin", "file", &id.to_string(), "the maker's press kit"], &picture);
    assert_eq!((code, err.as_str()), (Some(0), ""), "{out}");
    assert!(out.starts_with(&format!("{id}: pinned, 200x300, ")) && out.ends_with(" bytes at the largest size\n"), "{out}");
    let (code, listed, _) = run(home.path(), &["pin", "list"], &[]);
    assert_eq!(code, Some(0));
    assert!(listed.starts_with(&format!("{id}\tthe maker's press kit\t")) && listed.ends_with("\tPinned By Hand\n"), "{listed}");

    // What is not a picture is refused, and the perfume keeps the one it has
    let (code, out, err) = run_with_input(home.path(), &["pin", "file", &id.to_string()], b"not a picture");
    assert_eq!((code, out.as_str(), err.is_empty()), (Some(1), "", false));
    assert_eq!(run_with_input(home.path(), &["pin", "file", "424242"], &picture), (Some(1), String::new(), "No perfume 424242\n".to_owned()));
    assert_eq!(run(home.path(), &["pin", "list"], &[]).1, listed);

    // The service that opens the database next finds the perfume's picture among the changes
    database::initialize(path).unwrap();
    catalog::init_catalog().unwrap();
    changes::init().unwrap();
    let noted = changes::since(Some(0), 10).unwrap();
    assert_eq!(noted.changes.iter().map(|change| (change.id, change.kinds.names().collect::<Vec<_>>())).collect::<Vec<_>>(), [(id, vec!["picture"])]);
    database::close();
}

/// A port nobody listens on at this moment.
fn free_port() -> u16 {
    TcpListener::bind("127.0.0.1:0").and_then(|listener| listener.local_addr()).expect("a free port").port()
}

/// `GET path` of the service on `port`: the status line and the body, when it answers.
fn get(port: u16, path: &str) -> Option<(String, String)> {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).ok()?;
    stream.set_read_timeout(Some(Duration::from_secs(10))).ok()?;
    stream.write_all(format!("GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n").as_bytes()).ok()?;
    let mut answer = String::new();
    stream.read_to_string(&mut answer).ok()?;
    let (head, body) = answer.split_once("\r\n\r\n")?;
    Some((head.lines().next()?.to_owned(), body.to_owned()))
}

/// Keep a failed assertion from leaving a test server running.
struct TestServer(std::process::Child);

impl Drop for TestServer {
    fn drop(&mut self) {
        if self.0.try_wait().is_ok_and(|status| status.is_none()) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
}

#[test]
fn the_service_starts_answers_for_its_health_and_ends_with_0_when_told_to_stop() {
    let home = home();
    let port = free_port();
    // Nothing the service reads on its own account leaves this machine: the sources are at an address nobody answers
    let mut service = TestServer(
        fragscrape(home.path(), &[])
            .envs([
                ("PORT", port.to_string().as_str()),
                ("NODE_ENV", "production"),
                ("SCRAPER_BASE_URL", "http://127.0.0.1:9"),
                ("SECOND_SOURCE", "false"),
                ("NAME_SEARCH", "false"),
            ])
            .stdin(Stdio::null())
            .spawn()
            .expect("the service starts"),
    );
    let begun = Instant::now();
    let health = loop {
        if let Some(answer) = get(port, "/health") {
            break answer;
        }
        assert!(service.0.try_wait().expect("the service's state").is_none(), "the service ended before it answered");
        assert!(begun.elapsed() < Duration::from_secs(30), "the service did not answer in 30 seconds");
        std::thread::sleep(Duration::from_millis(50));
    };
    assert_eq!(health.0, "HTTP/1.1 200 OK");
    let body: serde_json::Value = serde_json::from_str(&health.1).expect("an answer in JSON");
    assert_eq!((body["status"].as_str(), body["database"]["status"].as_str()), (Some("healthy"), Some("ok")), "{body}");
    assert!(get(port, "/api/changes?since=0").is_some_and(|(status, body)| status == "HTTP/1.1 200 OK" && body.contains("\"cursor\"")));

    rustix::process::kill_process(rustix::process::Pid::from_child(&service.0), rustix::process::Signal::TERM).expect("the signal is sent");
    let told = Instant::now();
    let status = loop {
        if let Some(status) = service.0.try_wait().expect("the service's state") {
            break status;
        }
        assert!(told.elapsed() < Duration::from_secs(15), "the service did not end in 15 seconds");
        std::thread::sleep(Duration::from_millis(20));
    };
    assert_eq!(status.code(), Some(0));
    assert!(get(port, "/health").is_none());
    let logged = std::fs::read_to_string(home.path().join("logs/combined.log")).expect("the log");
    for line in [format!("listening on port {port}"), "Received SIGTERM, shutting down gracefully...".to_owned(), "Graceful shutdown complete".to_owned()] {
        assert!(logged.contains(&line), "{line}: {logged}");
    }
}
