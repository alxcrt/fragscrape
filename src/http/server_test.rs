//! The server on real connections of this machine: what only a connection can show.
//! (Everything else is tested without one, through `App::handle`.)

use std::cell::Cell;
use std::net::Ipv4Addr;

use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

use super::*;
use crate::http::Trust;

/// Any free port of this machine
const LOCAL: SocketAddr = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0);
/// How long a test waits for the server before it calls it stuck
const WAIT: u64 = 5000;
/// The body of `GET /large`: more than the buffers of a connection hold
const LARGE: usize = 32 << 20;

/// Limits short enough to wait out.
fn limits() -> Limits {
    Limits { connections: 1024, head_bytes: 8192, head_ms: 250, body_bytes: 1024, body_ms: 250, write_ms: 250, grace_ms: 3000 }
}

/// What the handlers of `GET /wait/:ms` have done
#[derive(Default)]
struct Seen {
    started: Cell<u32>,
    finished: Cell<u32>,
}

fn app(seen: &Rc<Seen>) -> Rc<App> {
    let mut app = App::new(Trust::None);
    app.get_now("/hello", |_| Ok(Response::success("hello")));
    app.get_now("/who", |request| Ok(Response::json(200, &json!({ "ip": request.ip().to_string() }))));
    app.get_now("/tagged", |_| Ok(Response::success("hello").etag("\"a\"")));
    app.get_now("/large", |_| Ok(Response::bytes(HeaderValue::from_static("application/octet-stream"), vec![0u8; LARGE])));
    app.post("/echo", |request: Request| async move { Ok(Response::json(200, request.body())) });
    let seen = Rc::clone(seen);
    app.get("/wait/:ms", move |request: Request| {
        let seen = Rc::clone(&seen);
        async move {
            let ms = request.param("ms").and_then(|ms| ms.parse().ok()).unwrap_or(0);
            seen.started.set(seen.started.get() + 1);
            rt::sleep(ms).await;
            seen.finished.set(seen.finished.get() + 1);
            Ok(Response::success(&ms))
        }
    });
    Rc::new(app)
}

/// Run `test` against a listening server.
fn serving<F, Fut>(limits: Limits, test: F)
where
    F: FnOnce(Server, Rc<Seen>) -> Fut,
    Fut: Future<Output = ()>,
{
    rt::run(async {
        let seen = Rc::new(Seen::default());
        let server = Server::bind(LOCAL, app(&seen), limits).await.unwrap();
        rt::timeout(30_000, test(server, seen)).await.expect("the test comes to an end");
    });
}

/// Wait until `holds`.
async fn until(what: &str, mut holds: impl FnMut() -> bool) {
    for _ in 0..(WAIT / 5) {
        if holds() {
            return;
        }
        rt::sleep(5).await;
    }
    panic!("it never came about: {what}");
}

fn get(path: &str) -> String {
    format!("GET {path} HTTP/1.1\r\nHost: localhost\r\n\r\n")
}

/// An answer as it came over a connection
#[derive(Debug)]
struct Answer {
    status: u16,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

impl Answer {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(known, _)| known == name).map(|(_, value)| value.as_str())
    }

    fn json(&self) -> Value {
        serde_json::from_slice(&self.body).unwrap_or(Value::Null)
    }
}

/// A client that says exactly what the test tells it to
struct Client {
    stream: TcpStream,
    /// What has come and was not read as an answer yet
    unread: Vec<u8>,
}

impl Client {
    async fn of(server: &Server) -> Self {
        Self::to(server.local_addr()).await
    }

    async fn to(address: SocketAddr) -> Self {
        Self { stream: TcpStream::connect(address).await.unwrap(), unread: Vec::new() }
    }

    async fn send(&mut self, bytes: impl AsRef<[u8]>) {
        self.stream.write_all(bytes.as_ref()).await.unwrap();
    }

    /// Take what comes next off the connection; `false` when it has ended.
    async fn more(&mut self) -> bool {
        let mut chunk = vec![0u8; 64 * 1024];
        match rt::timeout(WAIT, self.stream.read(&mut chunk)).await {
            Some(Ok(length)) if length > 0 => {
                self.unread.extend_from_slice(&chunk[..length]);
                true
            }
            Some(_) => false,
            None => panic!("the server neither answered nor ended the connection"),
        }
    }

    /// The next answer; `None` when the connection ended without one. The answer to a
    /// `HEAD` has no body, whatever length it tells.
    async fn answer_to(&mut self, head: bool) -> Option<Answer> {
        let end = loop {
            if let Some(at) = self.unread.windows(4).position(|window| window == b"\r\n\r\n") {
                break at;
            }
            if !self.more().await {
                return None;
            }
        };
        let told = String::from_utf8(self.unread.drain(..end + 4).collect()).unwrap();
        let mut lines = told.trim_end().split("\r\n");
        let status = lines.next()?.split(' ').nth(1)?.parse().ok()?;
        let headers: Vec<(String, String)> =
            lines.filter_map(|line| line.split_once(": ")).map(|(name, value)| (name.to_ascii_lowercase(), value.to_owned())).collect();
        let length = headers.iter().find(|(name, _)| name == "content-length").and_then(|(_, value)| value.parse().ok()).filter(|_| !head).unwrap_or(0);
        while self.unread.len() < length {
            if !self.more().await {
                return None;
            }
        }
        let body = self.unread.drain(..length).collect();
        Some(Answer { status, headers, body })
    }

    async fn answer(&mut self) -> Option<Answer> {
        self.answer_to(false).await
    }

    /// Whether the server ends the connection, having sent nothing more.
    async fn ended(&mut self) -> bool {
        !self.more().await && self.unread.is_empty()
    }
}

#[test]
fn a_connection_is_kept_for_the_requests_that_follow() {
    serving(limits(), |server, _| async move {
        let mut client = Client::of(&server).await;
        for _ in 0..3 {
            client.send(get("/hello")).await;
            let answer = client.answer().await.unwrap();
            assert_eq!((answer.status, &answer.json()["data"]), (200, &json!("hello")));
            assert_eq!(answer.header("content-type"), Some("application/json; charset=utf-8"));
            assert_eq!(answer.header("content-length"), Some(answer.body.len().to_string().as_str()));
            assert_eq!(answer.header("x-content-type-options"), Some("nosniff"));
            assert!(answer.header("date").is_some());
            assert_eq!(answer.header("connection"), None);
        }
        // Requests sent one behind the other are answered in their order, whichever is done first
        client.send([get("/wait/60"), get("/hello"), get("/who")].concat()).await;
        assert_eq!(client.answer().await.unwrap().json()["data"], 60);
        assert_eq!(client.answer().await.unwrap().json()["data"], "hello");
        assert_eq!(client.answer().await.unwrap().json(), json!({ "ip": "127.0.0.1" }));
        // A body is read off the same connection
        let body = r#"{"text":"Creed Aventus"}"#;
        client.send(format!("POST /echo HTTP/1.1\r\nHost: localhost\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}", body.len())).await;
        assert_eq!(client.answer().await.unwrap().body, body.as_bytes());
        // ... also when it comes in pieces
        client.send("POST /echo HTTP/1.1\r\nHost: localhost\r\nContent-Type: application/json\r\nTransfer-Encoding: chunked\r\n\r\n8\r\n{\"text\":\r\n").await;
        rt::sleep(20).await;
        client.send("4\r\n\"x\"}\r\n0\r\n\r\n").await;
        assert_eq!(client.answer().await.unwrap().body, br#"{"text":"x"}"#);
        // A client that says it is done is not kept
        client.send("GET /hello HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n").await;
        let last = client.answer().await.unwrap();
        assert_eq!((last.status, last.header("connection")), (200, Some("close")));
        assert!(client.ended().await);
        assert!(server.shutdown().await);
    });
}

#[test]
fn a_head_or_a_304_carries_no_body_and_the_connection_goes_on() {
    serving(limits(), |server, _| async move {
        let mut client = Client::of(&server).await;
        client.send(get("/tagged")).await;
        let whole = client.answer().await.unwrap();
        assert_eq!((whole.status, whole.header("etag")), (200, Some("\"a\"")));
        client.send("HEAD /tagged HTTP/1.1\r\nHost: localhost\r\n\r\n").await;
        let head = client.answer_to(true).await.unwrap();
        assert_eq!((head.status, head.header("content-length")), (200, whole.header("content-length")));
        client.send("GET /tagged HTTP/1.1\r\nHost: localhost\r\nIf-None-Match: \"a\"\r\n\r\n").await;
        let held = client.answer().await.unwrap();
        assert_eq!((held.status, held.header("content-length"), held.header("etag")), (304, None, Some("\"a\"")));
        client.send("OPTIONS /tagged HTTP/1.1\r\nHost: localhost\r\n\r\n").await;
        let options = client.answer().await.unwrap();
        assert_eq!((options.status, options.header("allow"), options.header("content-length")), (204, Some("GET, HEAD, OPTIONS"), None));
        // Had any of them sent a body, this answer would not be where it is
        client.send(get("/hello")).await;
        let after = client.answer().await.unwrap();
        assert_eq!((after.status, &after.json()["data"]), (200, &json!("hello")));
        assert!(client.unread.is_empty());
    });
}

#[test]
fn a_client_too_slow_with_its_request_is_let_go() {
    serving(limits(), |server, _| async move {
        // Half a head, and then nothing
        let mut slow = Client::of(&server).await;
        slow.send("GET /hello HTTP/1.1\r\nHost: loc").await;
        // A connection that asks nothing at all
        let mut silent = Client::of(&server).await;
        // A connection kept after an answer, and not used again
        let mut kept = Client::of(&server).await;
        kept.send(get("/hello")).await;
        assert_eq!(kept.answer().await.unwrap().status, 200);
        // A body that stops half way
        let mut stalled = Client::of(&server).await;
        stalled.send("POST /echo HTTP/1.1\r\nHost: localhost\r\nContent-Type: application/json\r\nContent-Length: 20\r\n\r\n{\"text\":").await;
        let answer = stalled.answer().await.unwrap();
        assert_eq!((answer.status, answer.header("connection")), (408, Some("close")));
        assert_eq!(answer.json()["error"], "The request took too long to arrive");
        assert!(stalled.ended().await);
        assert!(slow.ended().await);
        assert!(silent.ended().await);
        assert!(kept.ended().await);
        assert!(server.shutdown().await);
    });
}

#[test]
fn a_handler_runs_to_its_end_when_its_client_has_gone() {
    serving(limits(), |server, seen| async move {
        let connections = Rc::clone(&server.connections);
        let mut client = Client::of(&server).await;
        client.send(get("/wait/400")).await;
        until("the handler runs", || seen.started.get() == 1).await;
        drop(client);
        // The connection is gone long before the handler is done ...
        until("the connection is closed", || connections.count() == 0).await;
        assert_eq!(seen.finished.get(), 0);
        // ... and the handler goes on as if nothing had happened
        rt::timeout(WAIT, server.app.idle()).await.unwrap();
        assert_eq!((seen.started.get(), seen.finished.get()), (1, 1));
        // Nothing of it is left behind
        let mut next = Client::of(&server).await;
        next.send(get("/hello")).await;
        assert_eq!(next.answer().await.unwrap().status, 200);
        drop(next);
        assert!(server.shutdown().await);
    });
}

#[test]
fn the_server_reads_gzip_deflate_and_utf16_json() {
    use std::io::Write;

    serving(limits(), |server, _| async move {
        let json = r#"{"note":"Été"}"#;
        let mut gzip = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        gzip.write_all(json.as_bytes()).unwrap();
        let mut deflate = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
        deflate.write_all(json.as_bytes()).unwrap();
        let utf16le = json.encode_utf16().flat_map(u16::to_le_bytes).collect();
        let utf16be = json.encode_utf16().flat_map(u16::to_be_bytes).collect();
        let utf32be = json.chars().flat_map(|ch| u32::from(ch).to_be_bytes()).collect();
        let bodies = [
            ("gzip", "utf-8", gzip.finish().unwrap()),
            ("deflate", "utf-8", deflate.finish().unwrap()),
            ("identity", "utf-16", utf16le),
            ("identity", "utf-16be", utf16be),
            ("identity", "utf-32be", utf32be),
        ];

        let mut client = Client::of(&server).await;
        for (encoding, charset, body) in bodies {
            client
                .send(format!(
                    "POST /Echo HTTP/1.1\r\nHost: localhost\r\nContent-Type: application/json; charset={charset}\r\nContent-Encoding: {encoding}\r\nContent-Length: {}\r\n\r\n",
                    body.len()
                ))
                .await;
            client.send(body).await;
            let response = client.answer().await.unwrap();
            assert_eq!(response.status, 200, "{encoding} {charset}");
            assert_eq!(response.json(), json!({ "note": "Été" }));
        }
        assert!(server.shutdown().await);
    });
}

#[test]
fn the_body_limit_applies_to_the_decoded_size() {
    use std::io::Write;

    serving(limits(), |server, _| async move {
        let text = json!({ "note": "x".repeat(limits().body_bytes) }).to_string();
        let mut gzip = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        gzip.write_all(text.as_bytes()).unwrap();
        let zipped = gzip.finish().unwrap();

        let mut client = Client::of(&server).await;
        client
            .send(format!(
                "POST /echo HTTP/1.1\r\nHost: localhost\r\nContent-Type: application/json\r\nContent-Encoding: gzip\r\nContent-Length: {}\r\n\r\n",
                zipped.len()
            ))
            .await;
        client.send(zipped).await;
        assert_eq!(client.answer().await.unwrap().status, 413);
        assert!(server.shutdown().await);
    });
}

#[test]
fn a_body_over_the_limit_is_refused_without_being_read() {
    crate::logger::capture();
    serving(limits(), |server, _| async move {
        let post = |length: usize| format!("POST /echo HTTP/1.1\r\nHost: localhost\r\nContent-Type: application/json\r\nContent-Length: {length}\r\n\r\n");
        let json_of = |length: usize| format!("{{\"a\":\"{}\"}}", "x".repeat(length - 8));
        // As much as is allowed
        let mut client = Client::of(&server).await;
        client.send(post(1024) + &json_of(1024)).await;
        let answer = client.answer().await.unwrap();
        assert_eq!((answer.status, answer.body.len(), answer.header("connection")), (200, 1024, None));
        // One byte more, by the length it tells: answered before any of it has come
        client.send(post(1025)).await;
        let answer = client.answer().await.unwrap();
        assert_eq!((answer.status, answer.header("connection")), (413, Some("close")));
        assert_eq!(
            (&answer.json()["code"], &answer.json()["error"]),
            (&serde_json::json!("payload_too_large"), &serde_json::json!("request entity too large"))
        );
        assert_eq!(answer.header("x-frame-options"), Some("SAMEORIGIN"));
        assert!(client.ended().await);
        // A body that tells no length is cut off where the limit is
        let mut client = Client::of(&server).await;
        client.send("POST /echo HTTP/1.1\r\nHost: localhost\r\nContent-Type: application/json\r\nTransfer-Encoding: chunked\r\n\r\n").await;
        let piece = format!("200\r\n{}\r\n", "x".repeat(512));
        client.send([piece.as_str(), piece.as_str(), "1\r\nx\r\n"].concat()).await;
        let answer = client.answer().await.unwrap();
        assert_eq!((answer.status, answer.header("connection")), (413, Some("close")));
        assert!(server.shutdown().await);
    });
    // A caller's mistake, not a failure of the service: nothing is logged as an error
    let logged = crate::logger::captured_at(crate::logger::Level::Error);
    assert!(logged.is_empty(), "{logged:?}");
}

#[test]
fn a_request_that_is_no_request_is_refused() {
    serving(limits(), |server, _| async move {
        // A head larger than a head may be
        let mut client = Client::of(&server).await;
        client.send(format!("GET /hello HTTP/1.1\r\nHost: localhost\r\nX-Long: {}\r\n\r\n", "x".repeat(9000))).await;
        assert_eq!(client.answer().await.unwrap().status, 431);
        assert!(client.ended().await);
        // Not HTTP
        let mut client = Client::of(&server).await;
        client.send("hello there\r\n\r\n").await;
        assert_eq!(client.answer().await.unwrap().status, 400);
        assert!(client.ended().await);
        assert!(server.shutdown().await);
    });
}

#[test]
fn a_client_that_takes_nothing_of_its_answer_is_let_go() {
    serving(limits(), |server, _| async move {
        let connections = Rc::clone(&server.connections);
        // A client with little room of its own, so that what it does not take stays with
        // the server (a connection of this machine would hold tens of megabytes otherwise)
        let socket = tokio::net::TcpSocket::new_v4().unwrap();
        socket.set_recv_buffer_size(8192).unwrap();
        let mut client = Client { stream: socket.connect(server.local_addr()).await.unwrap(), unread: Vec::new() };
        client.send(get("/large")).await;
        until("the connection is taken", || connections.count() == 1).await;
        until("the connection is given up", || connections.count() == 0).await;
        let mut taken = 0;
        let mut chunk = vec![0u8; 1 << 20];
        while let Some(Ok(length)) = rt::timeout(WAIT, client.stream.read(&mut chunk)).await {
            if length == 0 {
                break;
            }
            taken += length;
        }
        assert!(taken < LARGE, "{taken}");
        // One that does take it gets all of it
        let mut client = Client::of(&server).await;
        client.send(get("/large")).await;
        assert_eq!(client.answer().await.unwrap().body.len(), LARGE);
        assert!(server.shutdown().await);
    });
}

#[test]
fn shutdown_waits_for_the_requests_under_way_and_takes_no_new_ones() {
    serving(limits(), |server, seen| async move {
        let address = server.local_addr();
        let mut busy = Client::of(&server).await;
        busy.send(get("/wait/300")).await;
        let mut gone = Client::of(&server).await;
        gone.send(get("/wait/300")).await;
        let mut silent = Client::of(&server).await;
        let mut kept = Client::of(&server).await;
        kept.send(get("/hello")).await;
        assert_eq!(kept.answer().await.unwrap().status, 200);
        until("both handlers run", || seen.started.get() == 2).await;
        drop(gone);
        let done = Rc::new(Cell::new(None));
        let told = Rc::clone(&done);
        rt::spawn(async move { told.set(Some(server.shutdown().await)) });
        // Connections nobody is waiting on are closed at once ...
        assert!(silent.ended().await);
        assert!(kept.ended().await);
        // ... and none is taken any more
        let mut refused = false;
        for _ in 0..200 {
            if TcpStream::connect(address).await.is_err() {
                refused = true;
                break;
            }
            rt::sleep(5).await;
        }
        assert!(refused);
        assert_eq!((seen.finished.get(), done.get()), (0, None));
        // The request under way is answered, and told that this was the last
        let answer = busy.answer().await.unwrap();
        assert_eq!((answer.status, &answer.json()["data"], answer.header("connection")), (200, &json!(300), Some("close")));
        assert!(busy.ended().await);
        // The handler whose client went away was waited for as well
        until("the server is down", || done.get().is_some()).await;
        assert_eq!((seen.finished.get(), done.get()), (2, Some(true)));
    });
}

#[test]
fn shutdown_gives_up_on_what_takes_too_long() {
    serving(Limits { grace_ms: 100, ..limits() }, |server, seen| async move {
        let mut client = Client::of(&server).await;
        client.send(get("/wait/2000")).await;
        until("the handler runs", || seen.started.get() == 1).await;
        let began = std::time::Instant::now();
        assert!(!server.shutdown().await);
        assert!(began.elapsed() < Duration::from_millis(1500));
        assert_eq!(seen.finished.get(), 0);
    });
}

#[test]
fn a_port_for_everywhere_takes_both_kinds_of_address() {
    rt::run(async {
        let seen = Rc::new(Seen::default());
        let server = match Server::bind(Server::everywhere(0), app(&seen), limits()).await {
            Ok(server) => server,
            // A machine without IPv6 has no such address to listen on
            Err(err) if err.kind() == io::ErrorKind::AddrNotAvailable || err.kind() == io::ErrorKind::Unsupported => return,
            Err(err) => panic!("{err}"),
        };
        let port = server.local_addr().port();
        // The same client is the same address, whichever way it came
        let mut client = Client::to(SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), port)).await;
        client.send(get("/who")).await;
        assert_eq!(client.answer().await.unwrap().json(), json!({ "ip": "127.0.0.1" }));
        if let Ok(stream) = TcpStream::connect(SocketAddr::new(IpAddr::V6(Ipv6Addr::LOCALHOST), port)).await {
            let mut client = Client { stream, unread: Vec::new() };
            client.send(get("/who")).await;
            assert_eq!(client.answer().await.unwrap().json(), json!({ "ip": "::1" }));
        }
        assert!(server.shutdown().await);
    });
}

#[test]
fn a_port_that_is_taken_is_said_to_be() {
    rt::run(async {
        let seen = Rc::new(Seen::default());
        let first = Server::bind(LOCAL, app(&seen), limits()).await.unwrap();
        let second = Server::bind(first.local_addr(), app(&seen), limits()).await;
        assert_eq!(second.err().map(|err| err.kind()), Some(io::ErrorKind::AddrInUse));
        assert!(first.shutdown().await);
    });
}

// ---------- found in review ----------

#[test]
fn a_handler_that_panics_at_once_is_answered_500_as_one_that_panics_later_is() {
    rt::run(async {
        let mut app = App::new(Trust::None);
        app.get("/later", |_| async { panic!("a fault of the code") });
        app.get_now("/at-once", |_| panic!("a fault of the code"));
        app.get("/first-part", |request: Request| {
            assert!(request.param("never").is_some(), "a fault of the code");
            async { Ok(Response::success("never")) }
        });
        app.get_now("/hello", |_| Ok(Response::success("hello")));
        let server = Server::bind(LOCAL, Rc::new(app), limits()).await.unwrap();
        let mut statuses = Vec::new();
        for path in ["/later", "/at-once", "/first-part", "/hello"] {
            let mut client = Client::of(&server).await;
            client.send(get(path)).await;
            statuses.push(client.answer().await.map(|answer| answer.status));
        }
        assert_eq!(statuses, [Some(500), Some(500), Some(500), Some(200)]);
        assert!(server.shutdown().await);
    });
}

#[test]
fn shutdown_does_not_wait_for_a_request_whose_head_has_not_arrived() {
    serving(Limits { head_ms: 60_000, grace_ms: 1500, ..limits() }, |server, _| async move {
        // Connections nobody is waiting on: one that has asked nothing, one kept after an answer
        let mut silent = Client::of(&server).await;
        let mut kept = Client::of(&server).await;
        kept.send(get("/hello")).await;
        assert_eq!(kept.answer().await.unwrap().status, 200);
        // ... and one whose request has begun to arrive, and no more of it comes
        let mut slow = Client::of(&server).await;
        slow.send("GET /hello HTTP/1.1\r\nHost: loc").await;
        rt::sleep(50).await;
        let began = std::time::Instant::now();
        let clean = server.shutdown().await;
        let took = began.elapsed();
        assert!(silent.ended().await);
        assert!(kept.ended().await);
        assert!(clean && took < Duration::from_millis(1000), "clean: {clean}, after {took:?}");
        assert!(slow.ended().await);
    });
}
