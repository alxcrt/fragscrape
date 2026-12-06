use std::cell::RefCell;
use std::rc::Rc;

use tokio::io::{AsyncReadExt, AsyncWriteExt};

use super::*;
use crate::rt;

/// A server on this machine that answers every connection's requests with what `answer`
/// gives for the request's first line. Its address ("http://127.0.0.1:port").
async fn serve(answer: impl Fn(&str) -> Vec<u8> + 'static) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    let answer = Rc::new(answer);
    rt::spawn(async move {
        loop {
            let (mut socket, _) = listener.accept().await.unwrap();
            let answer = answer.clone();
            rt::spawn(async move {
                let mut read = Vec::new();
                let mut buffer = [0u8; 4096];
                loop {
                    let Ok(count) = socket.read(&mut buffer).await else { return };
                    if count == 0 {
                        return;
                    }
                    read.extend_from_slice(&buffer[..count]);
                    while let Some(end) = read.windows(4).position(|window| window == b"\r\n\r\n") {
                        let head = String::from_utf8_lossy(&read[..end]).into_owned();
                        let length = head
                            .lines()
                            .find_map(|line| line.to_ascii_lowercase().strip_prefix("content-length:").map(|value| value.trim().parse::<usize>().unwrap()))
                            .unwrap_or(0);
                        if read.len() < end + 4 + length {
                            break;
                        }
                        let body = String::from_utf8_lossy(&read[end + 4..end + 4 + length]).into_owned();
                        read.drain(..end + 4 + length);
                        let out = answer(&format!("{head}\r\n\r\n{body}"));
                        if socket.write_all(&out).await.is_err() {
                            return;
                        }
                    }
                }
            });
        }
    });
    address
}

fn http(status: &str, headers: &str, body: &str) -> Vec<u8> {
    format!("HTTP/1.1 {status}\r\nContent-Length: {}\r\n{headers}\r\n{body}", body.len()).into_bytes()
}

#[test]
fn a_request_carries_its_headers_and_body_and_gets_its_answer() {
    rt::run(async {
        let seen = Rc::new(RefCell::new(Vec::new()));
        let log = seen.clone();
        let server = serve(move |request| {
            log.borrow_mut().push(request.to_owned());
            http("201 Created", "Content-Type: text/plain\r\nX-Said: yes\r\n", "héllo")
        })
        .await;
        let answer = send(
            Request::post(format!("{server}/things?a=1"), "{\"q\":1}").header("Content-Type", "application/json").header("X-One", "1").header("x-one", "2"),
        )
        .await
        .unwrap();
        assert_eq!((answer.status, answer.text().as_str(), answer.ok()), (201, "héllo", true));
        assert_eq!(answer.header("X-Said"), Some("yes"));
        assert_eq!(answer.header("content-type"), Some("text/plain"));
        assert_eq!(answer.url, format!("{server}/things?a=1"));
        let request = seen.borrow()[0].to_ascii_lowercase();
        assert!(request.starts_with("post /things?a=1 http/1.1\r\n"), "{request}");
        assert!(request.contains("\r\nx-one: 2\r\n") && !request.contains("x-one: 1"), "{request}");
        assert!(request.contains("\r\ncontent-type: application/json\r\n"), "{request}");
        assert!(request.ends_with("\r\n\r\n{\"q\":1}"), "{request}");
    });
}

#[test]
fn a_redirect_is_followed_or_handed_back() {
    rt::run(async {
        let server =
            serve(|request| if request.starts_with("GET /old ") { http("302 Found", "Location: /new\r\n", "") } else { http("200 OK", "", "arrived") }).await;
        let followed = send(Request::get(format!("{server}/old"))).await.unwrap();
        assert_eq!((followed.status, followed.text().as_str(), followed.url.as_str()), (200, "arrived", format!("{server}/new").as_str()));
        let handed_back = send(Request::get(format!("{server}/old")).no_redirects()).await.unwrap();
        assert_eq!((handed_back.status, handed_back.header("location")), (302, Some("/new")));
        assert!(!handed_back.ok());
    });
}

#[test]
fn an_answer_that_is_too_long_or_too_late_is_an_error() {
    rt::run(async {
        let server = serve(|request| {
            if request.starts_with("GET /long ") {
                http("200 OK", "", &"x".repeat(5000))
            } else if request.starts_with("GET /chunked ") {
                let mut out = b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n".to_vec();
                for _ in 0..5 {
                    out.extend_from_slice(format!("3e8\r\n{}\r\n", "y".repeat(1000)).as_bytes());
                }
                out.extend_from_slice(b"0\r\n\r\n");
                out
            } else {
                // Says more is coming, and sends none of it
                b"HTTP/1.1 200 OK\r\nContent-Length: 10\r\n\r\nhalf".to_vec()
            }
        })
        .await;
        assert_eq!(send(Request::get(format!("{server}/long")).max_bytes(4999)).await.unwrap_err().to_string(), "answer too large");
        assert_eq!(send(Request::get(format!("{server}/long")).max_bytes(5000)).await.unwrap().body.len(), 5000);
        assert_eq!(send(Request::get(format!("{server}/chunked")).max_bytes(4999)).await.unwrap_err().to_string(), "answer too large");
        assert_eq!(send(Request::get(format!("{server}/chunked")).max_bytes(5000)).await.unwrap().body.len(), 5000);
        assert_eq!(send(Request::get(format!("{server}/stalls")).timeout_ms(150)).await.unwrap_err().to_string(), "timed out after 1 s");
    });
}

#[test]
fn a_connection_that_cannot_be_made_is_an_error_that_says_so() {
    rt::run(async {
        // A port nothing listens on
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        drop(listener);
        let err = send(Request::get(address)).await.unwrap_err().to_string();
        assert!(err.starts_with("request failed: ") && err.len() <= 180, "{err}");
    });
}

#[test]
fn a_stand_in_answers_in_the_networks_place() {
    rt::run(async {
        let asked = Rc::new(RefCell::new(Vec::new()));
        let log = asked.clone();
        stand_in(move |request| {
            log.borrow_mut().push(request.url.clone());
            async move {
                if request.url.ends_with("/down") {
                    Err(Error::new("network down"))
                } else {
                    Ok(Response::new(200, "stood in").with_header("Content-Type", "image/jpeg").at(request.url))
                }
            }
        });
        let answer = send(Request::get("https://shop.example/photo.jpg").public_only()).await.unwrap();
        assert_eq!(
            (answer.text().as_str(), answer.header("content-type"), answer.url.as_str()),
            ("stood in", Some("image/jpeg"), "https://shop.example/photo.jpg")
        );
        assert_eq!(send(Request::get("https://shop.example/down")).await.unwrap_err().to_string(), "network down");
        assert_eq!(*asked.borrow(), ["https://shop.example/photo.jpg", "https://shop.example/down"]);
        no_stand_in();
    });
}

#[test]
fn a_test_without_a_stand_in_reaches_nothing_but_this_machine() {
    let outcome = std::panic::catch_unwind(|| {
        rt::run(async {
            // The code under test may swallow the refusal: the test still fails at its end
            let refusal = send(Request::get("https://elsewhere.example/page")).await.unwrap_err();
            assert_eq!(refusal.to_string(), "no network in tests: https://elsewhere.example/page");
        });
    });
    let message = *outcome.unwrap_err().downcast::<String>().unwrap();
    assert_eq!(message, "The test tried to reach the network (https://elsewhere.example/page). Give it a stand-in for that request.");
    assert!(is_here("http://127.0.0.1:8080/x") && is_here("http://localhost/x") && is_here("http://[::1]:1/x"));
    assert!(!is_here("https://localhost.example/") && !is_here("not an address"));
}

#[test]
fn only_addresses_on_the_public_internet_are_public() {
    for public in [
        "8.8.8.8",
        "1.1.1.1",
        "172.15.255.255",
        "172.32.0.0",
        "100.63.255.255",
        "100.128.0.0",
        "192.0.1.0",
        "198.17.255.255",
        "198.20.0.0",
        "223.255.255.255",
        "2606:4700::1111",
        "2a00:1450:4001:81b::200e",
        "2001:200::1",
        "2003::1",
        "3fff:ffff::1",
    ] {
        assert!(is_public(public.parse().unwrap()), "{public}");
    }
    for private in [
        "0.1.2.3",
        "10.0.0.1",
        "100.64.0.1",
        "100.127.255.255",
        "127.0.0.1",
        "169.254.169.254",
        "172.16.0.1",
        "172.31.255.255",
        "192.0.0.1",
        "192.0.2.1",
        "192.168.1.1",
        "198.18.0.1",
        "198.19.255.255",
        "198.51.100.7",
        "203.0.113.7",
        "224.0.0.1",
        "239.255.255.255",
        "240.0.0.1",
        "255.255.255.255",
        "::1",
        "::",
        "::ffff:8.8.8.8",
        "fe80::1",
        "fc00::1",
        "fd12:3456::1",
        "ff02::1",
        "2001::1",
        "2001:1ff:ffff::1",
        "2001:db8::1",
        "2002:808:808::1",
        "4000::1",
        "1fff::1",
    ] {
        assert!(!is_public(private.parse().unwrap()), "{private}");
    }
}

#[test]
fn a_public_only_request_to_a_private_address_is_refused_before_it_is_sent() {
    rt::run(async {
        let server = serve(|_| http("200 OK", "", "inside")).await;
        assert_eq!(send(Request::get(format!("{server}/")).public_only()).await.unwrap_err().to_string(), "request failed: host is not public");
        // A name that resolves to this machine is refused when it is resolved
        let port = server.rsplit(':').next().unwrap();
        let err = send(Request::get(format!("http://localhost:{port}/")).public_only()).await.unwrap_err().to_string();
        assert!(err.contains("host is not public"), "{err}");
        assert_eq!(send(Request::get(format!("{server}/"))).await.unwrap().text(), "inside");
    });
}
