//! Tests of web_pages.rs: the Jest tests of tests/catalog/webPages.test.ts (those of "the
//! shop client itself" asked a server on this machine; here the network is stood in for,
//! and what `net` does with a request is `net`'s own tests'), and the golden files recorded
//! from the TypeScript and from the package it asked about robots.txt
//! (tools/golden/web_pages.cjs).

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet, VecDeque};
use std::rc::Rc;

use serde::Deserialize;

use super::*;
use crate::catalog::catalog;
use crate::catalog::text_cases::{check, read};
use crate::database;
use crate::errors::ErrorKind;

/// A database in memory with the catalog's tables, no gap between a host's requests, and a
/// resolver that names a public address.
fn set_up() {
    database::initialize_in_memory();
    catalog::init_catalog().unwrap();
    transport::set_no_gap(true);
    lookup_stand_in(|_host| async { Ok(vec!["93.184.216.34".parse().unwrap()]) });
}

fn response(body: &str, status: u16, redirect: &str) -> Result<PageResponse> {
    Ok(PageResponse { status, body: body.to_owned(), redirect: redirect.to_owned() })
}

type Calls = Rc<RefCell<Vec<String>>>;

/// The shop client stood in for: `answer` is asked for every address, and the addresses asked are kept.
fn shop(answer: impl Fn(&str) -> Result<PageResponse> + 'static) -> Calls {
    let calls = Calls::default();
    let kept = calls.clone();
    get_stand_in(move |url, _seconds| {
        kept.borrow_mut().push(url.clone());
        let answer = answer(&url);
        async move { answer }
    });
    calls
}

fn addresses(list: &[&str]) -> Vec<String> {
    list.iter().map(|&at| at.to_owned()).collect()
}

async fn read_all(list: &[&str]) -> Vec<PageReading> {
    read_pages(&addresses(list)).await.unwrap()
}

fn status(reading: &PageReading) -> &'static str {
    match reading {
        PageReading::Answered { .. } => "answered",
        PageReading::Gone { .. } => "gone",
        PageReading::Unread { .. } => "unread",
    }
}

fn statuses(readings: &[PageReading]) -> Vec<&'static str> {
    readings.iter().map(status).collect()
}

fn robots_row(host: &str) -> Option<String> {
    raw_db().get("SELECT value FROM upstream_state WHERE key = ?", [format!("web-robots:{host}")], |row| row.get(0)).unwrap()
}

// ---------- tests/catalog/webPages.test.ts ----------

#[test]
fn asks_each_page_once_through_the_shop_client_within_15_seconds() {
    set_up();
    rt::run(async {
        let asked: Rc<RefCell<Vec<(String, f64)>>> = Rc::default();
        let kept = asked.clone();
        get_stand_in(move |url, seconds| {
            kept.borrow_mut().push((url, seconds));
            async { response("", 404, "") }
        });
        let pages = read_all(&["https://shop.example/Case?Size=100"]).await;
        assert_eq!(statuses(&pages), ["gone"]);
        let asked = asked.borrow();
        assert_eq!(asked.last().unwrap().0, "https://shop.example/Case?Size=100");
        assert_eq!(asked.iter().filter(|(url, _)| url == "https://shop.example/Case?Size=100").count(), 1);
        assert!(asked.iter().all(|(_, seconds)| *seconds <= 15.0));
    });
}

#[test]
fn honours_robots_for_the_name_it_gives_and_caches_the_file_for_a_day() {
    set_up();
    rt::run(async {
        let calls = shop(|url| {
            response(
                if url.ends_with("/robots.txt") {
                    "User-agent: *\nDisallow: /private\nAllow: /private/open\n\nUser-agent: PriceCheck\nDisallow: /ours"
                } else {
                    "ok"
                },
                200,
                "",
            )
        });
        // The group for its own name is the one that applies: a browser would keep out of /private, this reader out of /ours
        let pages = read_all(&["https://shop.example/private", "https://shop.example/private/open", "https://shop.example/ours"]).await;
        assert_eq!(statuses(&pages), ["answered", "answered", "unread"]);
        assert_eq!(*calls.borrow(), ["https://shop.example/robots.txt", "https://shop.example/private", "https://shop.example/private/open"]);
    });
}

#[test]
fn rests_a_refusing_host_for_a_day_after_http_403_or_429_including_its_robots_file() {
    for refusal in [403, 429] {
        set_up();
        rt::run_paused(async move {
            let calls = shop(move |_| response("", refusal, ""));
            read_all(&["https://shop.example/a", "https://shop.example/b"]).await;
            assert_eq!(*calls.borrow(), ["https://shop.example/robots.txt"]);
            rt::sleep(86_400_001).await;
            read_all(&["https://shop.example/c"]).await;
            assert_eq!(calls.borrow().len(), 2);
        });
    }
}

#[test]
fn tells_a_page_the_shop_says_is_gone_404_410_from_one_it_would_not_show() {
    set_up();
    rt::run(async {
        shop(|url| {
            let status = if url.ends_with("/robots.txt") || url.contains("/gone") {
                404
            } else if url.contains("/removed") {
                410
            } else if url.contains("/busy") {
                503
            } else {
                200
            };
            response("", status, "")
        });
        let pages = read_all(&["https://a.example/gone", "https://b.example/removed", "https://c.example/busy"]).await;
        assert_eq!(statuses(&pages), ["gone", "gone", "unread"]);
    });
}

#[test]
fn stops_after_a_refusal_of_the_product_page_without_another_endpoint() {
    set_up();
    rt::run(async {
        let calls = shop(|url| response("", if url.ends_with("/robots.txt") { 404 } else { 403 }, ""));
        read_all(&["https://shop.example/a", "https://shop.example/b"]).await;
        assert_eq!(*calls.borrow(), ["https://shop.example/robots.txt", "https://shop.example/a"]);
    });
}

#[test]
fn checks_every_redirect_and_its_robots_preserving_the_final_address() {
    set_up();
    rt::run(async {
        let calls = shop(|url| {
            if url.ends_with("/robots.txt") {
                response("", 404, "")
            } else if url.contains("shop.example") {
                response("", 302, "https://next.example/Case?Size=50#top")
            } else {
                response("ok", 200, "")
            }
        });
        let pages = read_all(&["https://shop.example/a"]).await;
        assert_eq!(pages, [PageReading::Answered { address: "https://next.example/Case?Size=50".to_owned(), html: "ok".to_owned() }]);
        assert_eq!(
            *calls.borrow(),
            ["https://shop.example/robots.txt", "https://shop.example/a", "https://next.example/robots.txt", "https://next.example/Case?Size=50"]
        );
    });
}

#[test]
fn does_not_request_a_forbidden_address_also_as_a_redirect() {
    for forbidden in [
        "http://shop.example/a",
        "https://localhost/a",
        "https://127.0.0.1/a",
        "https://www.parfumo.de/a",
        "https://www.fragrantica.com/a",
        "https://www.ebay.de/a",
    ] {
        set_up();
        rt::run(async move {
            let calls = shop(|url| if url.ends_with("/robots.txt") { response("", 404, "") } else { response("<html>hello</html>", 200, "") });
            read_all(&[forbidden]).await;
            assert!(calls.borrow().is_empty(), "{forbidden}");
            let calls = shop(move |at| if at.ends_with("/robots.txt") { response("", 404, "") } else { response("", 302, forbidden) });
            let pages = read_all(&["https://shop.example/a"]).await;
            assert_eq!(statuses(&pages), ["unread"], "{forbidden}");
            assert_eq!(calls.borrow().len(), 2, "{forbidden}");
        });
    }
}

#[test]
fn follows_at_most_three_redirects() {
    set_up();
    rt::run(async {
        let calls = shop(|url| if url.ends_with("/robots.txt") { response("", 404, "") } else { response("", 302, "/again") });
        let pages = read_all(&["https://shop.example/a"]).await;
        assert_eq!(statuses(&pages), ["unread"]);
        assert_eq!(calls.borrow().len(), 5);
    });
}

#[test]
fn a_timeout_or_body_cap_failure_is_unread_with_no_second_try() {
    set_up();
    rt::run(async {
        let calls = shop(|url| if url.ends_with("/robots.txt") { response("", 404, "") } else { Err(Error::new("answer too large")) });
        let pages = read_all(&["https://shop.example/a"]).await;
        assert_eq!(statuses(&pages), ["unread"]);
        assert_eq!(calls.borrow().len(), 2);
    });
}

#[test]
fn keeps_at_most_three_pages_active_and_one_request_per_host() {
    set_up();
    rt::run_paused(async {
        let active = Rc::new(Cell::new(0));
        let most = Rc::new(Cell::new(0));
        let hosts: Rc<RefCell<HashSet<String>>> = Rc::default();
        let (now, highest, busy) = (active.clone(), most.clone(), hosts.clone());
        get_stand_in(move |url, _seconds| {
            let (active, most, hosts) = (now.clone(), highest.clone(), busy.clone());
            async move {
                let host = hostname(&url);
                assert!(hosts.borrow_mut().insert(host.clone()), "two requests at once to {host}");
                active.set(active.get() + 1);
                most.set(most.get().max(active.get()));
                rt::sleep(5).await;
                active.set(active.get() - 1);
                hosts.borrow_mut().remove(&host);
                response("", if url.ends_with("/robots.txt") { 404 } else { 200 }, "")
            }
        });
        let pages = read_all(&["https://a.example/1", "https://a.example/2", "https://b.example/1", "https://c.example/1", "https://d.example/1"]).await;
        assert_eq!(statuses(&pages), ["answered"; 5]);
        assert!(most.get() <= 3, "{} at once", most.get());
        assert!(most.get() > 1);
    });
}

#[test]
fn separates_requests_by_the_host_gap_and_honours_a_longer_robots_crawl_delay() {
    set_up();
    transport::set_no_gap(false);
    rt::run_paused(async {
        let calls = shop(|url| if url.ends_with("/robots.txt") { response("User-agent: *\nCrawl-delay: 4", 200, "") } else { response("ok", 200, "") });
        let pending = read_pages(&addresses(&["https://gap.example/a"]));
        rt::advance(0).await;
        assert_eq!(*calls.borrow(), ["https://gap.example/robots.txt"]);
        rt::advance(3999).await;
        assert_eq!(calls.borrow().len(), 1);
        rt::advance(1).await;
        assert_eq!(statuses(&pending.await.unwrap()), ["answered"]);
        assert_eq!(calls.borrow().len(), 2);
    });
}

// ---------- the shop client itself ----------

/// The network stood in for: every request made is kept, and `answer` is what comes back.
fn network(answer: impl Fn(&net::Request) -> Result<net::Response> + 'static) -> Rc<RefCell<Vec<net::Request>>> {
    let seen: Rc<RefCell<Vec<net::Request>>> = Rc::default();
    let kept = seen.clone();
    net::stand_in(move |request| {
        let answer = answer(&request);
        kept.borrow_mut().push(request);
        async move { answer }
    });
    seen
}

#[test]
fn gives_its_own_name_not_a_browsers_and_reads_the_page() {
    set_up();
    rt::run(async {
        let seen = network(|_| Ok(net::Response::new(200, "<html>ok</html>").with_header("Content-Type", "text/html")));
        assert_eq!(
            fetch_page("https://shop.example/page", 5.0).await.unwrap(),
            PageResponse { status: 200, body: "<html>ok</html>".to_owned(), redirect: String::new() }
        );
        let seen = seen.borrow();
        assert_eq!(seen.len(), 1);
        assert_eq!(seen[0].url, "https://shop.example/page");
        assert_eq!(seen[0].header_value("user-agent"), Some(PAGE_AGENT));
        assert_eq!(PAGE_AGENT, "PriceCheck/1.0");
        // What the TypeScript's client sent besides
        assert_eq!(seen[0].header_value("accept"), Some("text/html,application/xhtml+xml"));
        assert_eq!(seen[0].header_value("accept-language"), Some("en-US,en;q=0.9,de;q=0.8"));
        assert_eq!(seen[0].headers.len(), 3);
    });
}

#[test]
fn does_not_follow_a_redirect_itself_the_reader_checks_each_hop() {
    set_up();
    rt::run(async {
        let seen = network(|_| Ok(net::Response::new(302, "").with_header("Location", "https://next.example/page")));
        let answer = fetch_page("https://shop.example/moved", 5.0).await.unwrap();
        assert_eq!((answer.status, answer.redirect.as_str()), (302, "https://next.example/page"));
        assert!(!seen.borrow()[0].follow_redirects);
    });
}

#[test]
fn aborts_a_server_that_never_answers_within_the_specified_limit() {
    set_up();
    rt::run(async {
        // The limit is the network's to keep (src/net_test.rs has it kept): it is given the limit, and its failure is the client's
        let seen = network(|request| Err(Error::new(format!("timed out after {} s", request.timeout_ms as f64 / 1000.0))));
        let failed = fetch_page("https://shop.example/stall", 0.1).await.unwrap_err();
        assert_eq!(failed.message(), "timed out after 0.1 s");
        assert_eq!(seen.borrow()[0].timeout_ms, 100);
        network(|_| Ok(net::Response::new(200, "")));
        fetch_page("https://shop.example/page", 15.0).await.unwrap();
    });
}

#[test]
fn decodes_the_declared_charset_in_the_header_and_in_a_meta_tag() {
    set_up();
    rt::run(async {
        // "Größe" in Latin-1
        let latin = |before: &str, after: &str| [before.as_bytes(), &[b'G', b'r', 0xF6, 0xDF, b'e'], after.as_bytes()].concat();
        let page = latin("<html>", "</html>");
        network(move |_| Ok(net::Response::new(200, page.clone()).with_header("Content-Type", "text/html; charset=iso-8859-1")));
        assert!(fetch_page("https://shop.example/latin-header", 5.0).await.unwrap().body.contains("Größe"));
        let page = latin("<meta charset=windows-1252>", "");
        network(move |_| Ok(net::Response::new(200, page.clone())));
        assert!(fetch_page("https://shop.example/latin-meta", 5.0).await.unwrap().body.contains("Größe"));
    });
}

#[test]
fn refuses_a_private_dns_address_at_the_connection_lookup() {
    for private in ["127.0.0.1", "10.0.0.1", "100.64.0.1", "169.254.169.254", "192.168.1.1", "::1", "fc00::1", "::ffff:127.0.0.1", "2002:5db8:d822::1"] {
        set_up();
        rt::run(async move {
            let asked = Rc::new(Cell::new(0));
            let counted = asked.clone();
            lookup_stand_in(move |_host| {
                counted.set(counted.get() + 1);
                async move { Ok(vec![private.parse().unwrap()]) }
            });
            let refused = public_lookup("shop.example", Wanted::All).await.unwrap_err();
            assert_eq!(refused.message(), "host is not public", "{private}");
            assert_eq!(asked.get(), 1);
            // And no request is made of such a host
            let seen = network(|_| Ok(net::Response::new(200, "<html>ok</html>")));
            assert_eq!(fetch_page("https://shop.example/page", 5.0).await.unwrap_err().message(), "host is not public", "{private}");
            assert!(seen.borrow().is_empty());
        });
    }
}

#[test]
fn refuses_a_mixed_dns_answer_even_when_its_first_address_is_public() {
    set_up();
    rt::run(async {
        lookup_stand_in(|_host| async { Ok(vec!["93.184.216.34".parse().unwrap(), "127.0.0.1".parse().unwrap()]) });
        for wanted in [Wanted::All, Wanted::First, Wanted::FirstV4, Wanted::FirstV6] {
            assert_eq!(public_lookup("shop.example", wanted).await.unwrap_err().message(), "host is not public");
        }
    });
}

#[test]
fn connects_to_exactly_the_checked_resolution_without_resolving_twice() {
    set_up();
    rt::run(async {
        // The connection is the network's (`net` resolves a name once, checks every address and
        // connects to what it checked). What is this module's: the resolver is asked once for a
        // page, with the page's host, and what it names is what is checked and handed on
        let asked: Rc<RefCell<Vec<String>>> = Rc::default();
        let kept = asked.clone();
        lookup_stand_in(move |host| {
            kept.borrow_mut().push(host);
            async { Ok(vec!["93.184.216.34".parse().unwrap(), "2606:4700:4700::1111".parse().unwrap()]) }
        });
        let seen = network(|_| Ok(net::Response::new(200, "<html>ok</html>")));
        assert_eq!(fetch_page("https://shop.example/page", 1.0).await.unwrap().body, "<html>ok</html>");
        assert_eq!(*asked.borrow(), ["shop.example"]);
        assert!(seen.borrow()[0].public_only);
        assert_eq!(
            public_lookup("shop.example", Wanted::All).await.unwrap(),
            ["93.184.216.34".parse::<IpAddr>().unwrap(), "2606:4700:4700::1111".parse().unwrap()]
        );
        assert_eq!(public_lookup("shop.example", Wanted::First).await.unwrap(), ["93.184.216.34".parse::<IpAddr>().unwrap()]);
        assert_eq!(public_lookup("shop.example", Wanted::FirstV6).await.unwrap(), ["2606:4700:4700::1111".parse::<IpAddr>().unwrap()]);
        // A resolver that fails is the failure
        lookup_stand_in(|_host| async { Err(Error::new("getaddrinfo ENOTFOUND shop.example")) });
        assert_eq!(public_lookup("shop.example", Wanted::All).await.unwrap_err().message(), "getaddrinfo ENOTFOUND shop.example");
    });
}

#[test]
fn refuses_a_page_larger_than_six_megabytes() {
    set_up();
    rt::run(async {
        // As the network refuses it, told how much it may read
        let seen = network(|request| if request.max_bytes == 6 * 1024 * 1024 { Err(Error::new("answer too large")) } else { Ok(net::Response::new(200, "")) });
        assert_eq!(fetch_page("https://shop.example/huge", 5.0).await.unwrap_err().message(), "page too large");
        assert_eq!(seen.borrow().len(), 1);
        // And whatever is handed over
        network(|_| Ok(net::Response::new(200, vec![b'x'; 6 * 1024 * 1024 + 1])));
        assert_eq!(fetch_page("https://shop.example/huge", 5.0).await.unwrap_err().message(), "page too large");
        network(|_| Ok(net::Response::new(200, vec![b'x'; 6 * 1024 * 1024])));
        assert_eq!(fetch_page("https://shop.example/huge", 5.0).await.unwrap().body.len(), 6 * 1024 * 1024);
    });
}

// ---------- tests/catalog/webPages.test.ts, the rest ----------

#[test]
fn does_not_cache_a_failed_robots_read_so_the_next_attempt_can_succeed() {
    set_up();
    rt::run(async {
        let failed = Rc::new(Cell::new(false));
        let calls = shop(move |url| {
            if url.ends_with("/robots.txt") && !failed.replace(true) {
                return Err(Error::new("timeout"));
            }
            response("", 200, "")
        });
        assert_eq!(statuses(&read_all(&["https://retry.example/a"]).await), ["unread"]);
        assert_eq!(robots_row("retry.example"), None);
        assert_eq!(statuses(&read_all(&["https://retry.example/a"]).await), ["answered"]);
        assert_eq!(calls.borrow().iter().filter(|url| url.ends_with("/robots.txt")).count(), 2);
    });
}

#[test]
fn does_not_cache_an_in_flight_robots_read_as_a_failed_answer() {
    set_up();
    rt::run(async {
        let (release, gate) = rt::deferred::<()>();
        let gate = Promise::new(gate);
        get_stand_in(move |url, _seconds| {
            let gate = gate.clone();
            async move {
                if url.ends_with("/robots.txt") {
                    gate.await;
                }
                response("", 200, "")
            }
        });
        let pending = read_pages(&addresses(&["https://pending.example/a"]));
        rt::settle().await;
        assert_eq!(robots_row("pending.example"), None);
        release.resolve(());
        assert_eq!(statuses(&pending.await.unwrap()), ["answered"]);
        assert!(robots_row("pending.example").is_some());
    });
}

#[test]
fn treats_a_robots_http_401_500_or_503_answer_as_a_refusal_rather_than_an_absent_file() {
    for failure in [401, 500, 503] {
        set_up();
        rt::run(async move {
            let calls = shop(move |_| response("", failure, ""));
            assert_eq!(statuses(&read_all(&["https://robots-error.example/a"]).await), ["unread"]);
            assert_eq!(*calls.borrow(), ["https://robots-error.example/robots.txt"]);
        });
    }
}

#[test]
fn treats_a_successful_http_response_containing_the_akamai_interstitial_as_unread() {
    set_up();
    rt::run(async {
        let wall = r#"<html><meta http-equiv="refresh" content="5; URL=?bm-verify=challenge"><iframe src="/interstitial/ic.html"></iframe><script>xhr.open("POST", "/_sec/verify?provider=interstitial", false)</script></html>"#;
        let calls = shop(move |url| if url.ends_with("/robots.txt") { response("", 404, "") } else { response(wall, 200, "") });
        assert_eq!(read_all(&["https://house.example/perfume"]).await, [PageReading::Unread { address: "https://house.example/perfume".to_owned() }]);
        assert_eq!(*calls.borrow(), ["https://house.example/robots.txt", "https://house.example/perfume"]);
    });
}

// ---------- beyond the Jest tests ----------

#[test]
fn a_database_that_is_busy_is_the_failure_of_the_whole_reading_and_the_other_pages_are_read_on() {
    set_up();
    rt::run_paused(async {
        let calls = shop(|url| {
            if url.ends_with("/robots.txt") {
                response("", 404, "")
            } else if url.contains("busy.example") {
                Err(Error::of(ErrorKind::DatabaseBusy, "database is locked"))
            } else {
                response("ok", 200, "")
            }
        });
        let failed = read_pages(&addresses(&["https://busy.example/a", "https://calm.example/a", "https://calm.example/b"])).await.unwrap_err();
        assert!(failed.is_database_busy());
        rt::settle().await;
        assert!(calls.borrow().contains(&"https://calm.example/b".to_owned()));
    });
}

#[test]
fn a_reading_stood_in_for_is_the_reading() {
    set_up();
    rt::run(async {
        read_pages_stand_in(|addresses| async move { Ok(addresses.into_iter().map(|address| PageReading::Gone { address }).collect()) });
        assert_eq!(read_all(&["https://shop.example/a"]).await, [PageReading::Gone { address: "https://shop.example/a".to_owned() }]);
        no_read_pages_stand_in();
        let calls = shop(|_| response("", 404, ""));
        assert_eq!(read_all(&[]).await, []);
        assert!(calls.borrow().is_empty());
    });
}

#[test]
fn a_remembered_robots_file_that_cannot_be_read_leaves_the_page_unread() {
    set_up();
    rt::run(async {
        raw_db().run("INSERT INTO upstream_state (key, value) VALUES ('web-robots:shop.example', 'not json')", ()).unwrap();
        let calls = shop(|_| response("ok", 200, ""));
        assert_eq!(statuses(&read_all(&["https://shop.example/a"]).await), ["unread"]);
        assert!(calls.borrow().is_empty());
    });
}

// ---------- golden files ----------

#[derive(Deserialize, Debug)]
struct RobotsAsk {
    text: String,
    urls: Vec<String>,
}

#[derive(Deserialize, Debug, PartialEq)]
struct RobotsSay {
    allowed: Vec<bool>,
    delay: Option<String>,
}

#[test]
fn golden_robots_decisions_are_the_packages() {
    check(include_str!("../../tests/golden/web_pages/robots.json"), 2400, |ask: &RobotsAsk| {
        let rules = RobotRules::parse(&ask.text, ROBOTS_TOKEN);
        RobotsSay { allowed: ask.urls.iter().map(|url| rules.allowed(url)).collect(), delay: rules.crawl_delay().map(js::number_to_string) }
    });
}

#[test]
fn golden_names_of_character_sets_are_taken_as_node_takes_them() {
    check(include_str!("../../tests/golden/web_pages/labels.json"), 900, |label: &String| {
        // A name is read off a header or a page a byte a character
        let bytes: Vec<u8> = label.chars().map(|c| u8::try_from(u32::from(c)).expect("the names of the file are Latin-1")).collect();
        encoding(&bytes).map(|found| found.name().to_ascii_lowercase())
    });
}

fn unhex(text: &str) -> Vec<u8> {
    (0..text.len()).step_by(2).map(|at| u8::from_str_radix(&text[at..at + 2], 16).unwrap()).collect()
}

#[derive(Deserialize, Debug)]
struct Sent {
    status: u16,
    headers: Vec<(String, String)>,
    body: String,
}

#[derive(Deserialize, Debug, PartialEq)]
#[serde(untagged)]
enum Fetched {
    Page { status: u16, body: String, redirect: String },
    Failed { error: String },
}

/// What the shop client makes of an answer of the golden file.
fn fetched(sent: &Sent) -> Fetched {
    let mut answer = net::Response::new(sent.status, unhex(&sent.body));
    for (name, value) in &sent.headers {
        // As `net` hands headers over
        answer = answer.with_header(name, String::from_utf8_lossy(&unhex(value)));
    }
    net::stand_in(move |_| {
        let answer = answer.clone();
        async move { Ok(answer) }
    });
    match rt::run(fetch_page("https://shop.example/page", 5.0)) {
        Ok(page) => Fetched::Page { status: page.status, body: page.body, redirect: page.redirect },
        Err(err) if err.message().ends_with("encoding is not supported") => Fetched::Failed { error: "character set".to_owned() },
        Err(err) => Fetched::Failed { error: err.message().to_owned() },
    }
}

#[test]
fn golden_answers_are_read_as_the_typescripts_client_read_them() {
    set_up();
    check(include_str!("../../tests/golden/web_pages/fetched.json"), 3200, fetched);
}

#[derive(Deserialize, Debug)]
struct Resolved {
    addresses: Vec<String>,
    all: bool,
    family: u8,
}

#[derive(Deserialize, Debug, PartialEq)]
#[serde(untagged)]
enum Looked {
    Found { addresses: Vec<String> },
    Failed { error: String },
}

#[test]
fn golden_only_hosts_whose_every_address_is_public_are_connected_to() {
    check(include_str!("../../tests/golden/web_pages/public.json"), 1700, |resolved: &Resolved| {
        let addresses: Vec<IpAddr> = resolved.addresses.iter().map(|address| address.parse().unwrap()).collect();
        lookup_stand_in(move |_host| {
            let addresses = addresses.clone();
            async move { Ok(addresses) }
        });
        let wanted = match (resolved.all, resolved.family) {
            (true, _) => Wanted::All,
            (false, 4) => Wanted::FirstV4,
            (false, 6) => Wanted::FirstV6,
            (false, _) => Wanted::First,
        };
        match rt::run(public_lookup("shop.example", wanted)) {
            Ok(found) => Looked::Found { addresses: found.iter().map(ToString::to_string).collect() },
            Err(err) => Looked::Failed { error: err.message().to_owned() },
        }
    });
}

#[derive(Deserialize, Debug)]
struct Redirected {
    at: String,
    redirect: String,
}

#[derive(Deserialize, Debug, PartialEq)]
struct Leads {
    href: Option<String>,
    address: Option<String>,
}

#[test]
fn golden_redirects_lead_where_node_says() {
    check(include_str!("../../tests/golden/web_pages/redirects.json"), 3700, |from: &Redirected| {
        let href = joined(&from.at, &from.redirect);
        Leads { address: href.as_deref().and_then(address), href }
    });
}

#[derive(Deserialize, Debug)]
struct Answered {
    status: u16,
    body: String,
}

#[test]
fn golden_the_wall_is_told_from_a_page() {
    check(include_str!("../../tests/golden/web_pages/interstitial.json"), 1500, |answer: &Answered| answer.status == 200 && interstitial(&answer.body));
}

// ---------- whole readings, replayed ----------

/// When the clock of every replay starts (tools/golden/web-clock.cjs)
const T0: i64 = 1_800_000_000_000;

#[derive(Deserialize, Debug)]
struct Scenario {
    no_gap: bool,
    routes: HashMap<String, VecDeque<Answer>>,
    steps: Vec<Step>,
}

/// What a shop answers one time: after `ms`, a status with a body and where a redirect
/// points, or a failure; or nothing until the time allowed is over.
#[derive(Deserialize, Debug, Clone, Default)]
struct Answer {
    #[serde(default)]
    ms: u64,
    status: Option<u16>,
    body: Option<String>,
    redirect: Option<String>,
    error: Option<String>,
    #[serde(default)]
    hangs: bool,
}

#[derive(Deserialize, Debug)]
struct Step {
    wait: u64,
    read: Vec<String>,
}

#[derive(Deserialize, Debug, PartialEq)]
struct Read {
    readings: Vec<Reading>,
    /// When (since the clock's start), what address, how many seconds allowed
    requests: Vec<(i64, String, f64)>,
    /// upstream_state, by key
    rows: Vec<(String, String)>,
    took: i64,
}

#[derive(Deserialize, Debug, PartialEq)]
struct Reading {
    status: String,
    address: String,
    html: Option<String>,
}

fn replay(scenario: &Scenario) -> Vec<Read> {
    rt::run_paused(async {
        clock::mock(T0);
        raw_db().run("DELETE FROM upstream_state", ()).unwrap();
        transport::set_no_gap(scenario.no_gap);
        let left = Rc::new(RefCell::new(scenario.routes.clone()));
        let requests: Rc<RefCell<Vec<(i64, String, f64)>>> = Rc::default();
        let asked = requests.clone();
        get_stand_in(move |url, seconds| {
            asked.borrow_mut().push((clock::now_ms() - T0, url.clone(), seconds));
            let answer = match left.borrow_mut().get_mut(&url) {
                None => Answer { ms: 11, status: Some(404), ..Answer::default() },
                Some(answers) if answers.len() > 1 => answers.pop_front().unwrap_or_default(),
                Some(answers) => answers.front().cloned().unwrap_or_default(),
            };
            async move {
                if answer.hangs {
                    rt::sleep((seconds * 1000.0) as u64).await;
                    return Err(Error::new(format!("timed out after {seconds} s")));
                }
                rt::sleep(answer.ms).await;
                match answer.error {
                    Some(error) => Err(Error::new(error)),
                    None => Ok(PageResponse {
                        status: answer.status.unwrap_or(0),
                        body: answer.body.unwrap_or_default(),
                        redirect: answer.redirect.unwrap_or_default(),
                    }),
                }
            }
        });
        let mut out = Vec::new();
        for step in &scenario.steps {
            rt::sleep(step.wait).await;
            requests.borrow_mut().clear();
            let began = clock::now_ms();
            let readings = read_pages(&step.read).await.unwrap();
            let readings = readings
                .into_iter()
                .map(|reading| match reading {
                    PageReading::Answered { address, html } => Reading { status: "answered".to_owned(), address, html: Some(html) },
                    PageReading::Gone { address } => Reading { status: "gone".to_owned(), address, html: None },
                    PageReading::Unread { address } => Reading { status: "unread".to_owned(), address, html: None },
                })
                .collect();
            let rows = raw_db().all("SELECT key, CAST(value AS TEXT) FROM upstream_state ORDER BY key", (), |row| Ok((row.get(0)?, row.get(1)?))).unwrap();
            out.push(Read { readings, requests: requests.borrow().clone(), rows, took: clock::now_ms() - began });
        }
        out
    })
}

/// The requests of each moment by host. Which of two hosts is asked first at one and the
/// same millisecond is the one thing a replay does not promise: there the TypeScript's
/// order was that of its promises' turns in the queue, and here it is that of the tasks.
/// What is asked of one host is in its order, always.
fn by_moment(mut reads: Vec<Read>) -> Vec<Read> {
    for read in &mut reads {
        read.requests.sort_by_cached_key(|(at, url, _)| (*at, hostname(url)));
    }
    reads
}

#[test]
fn golden_whole_readings_replayed_ask_answer_and_remember_as_the_typescript() {
    set_up();
    let cases = read::<Scenario, Vec<Read>>(include_str!("../../tests/golden/web_pages/scenarios.json"));
    let total = cases.len();
    assert!(total >= 900);
    let (mut same_order, mut several) = (0, 0);
    let mut kinds: HashMap<String, usize> = HashMap::new();
    for (n, case) in cases.into_iter().enumerate() {
        let here = replay(&case.input);
        same_order += usize::from(here == case.output);
        several += usize::from(case.output.len() > 1);
        for reading in case.output.iter().flat_map(|read| &read.readings) {
            *kinds.entry(reading.status.clone()).or_default() += 1;
        }
        assert_eq!(by_moment(here), by_moment(case.output), "replay {n}: {:?}", case.input);
    }
    transport::set_no_gap(false);
    assert!(ROBOT_LOADS.with_borrow(HashMap::is_empty));
    // Nearly all are the same to the order of the requests of one moment too
    assert!(same_order * 100 >= total * 95, "{same_order} of {total}");
    // The file's replays are of all kinds
    for status in ["answered", "gone", "unread"] {
        assert!(kinds.get(status).is_some_and(|count| *count >= 200), "{status}");
    }
    assert!(several >= 300);
}

#[derive(Deserialize, Debug)]
struct Decoded {
    /// What each byte is, alone
    single: Vec<String>,
    /// Where characters have two bytes: of each first byte from 0x81, what it is with each second from 0x40 (a line each)
    pairs: Option<Vec<String>>,
}

/// Whether Node read no proper character there: a replacement, a private-use code, a
/// control of the upper half, or one of the three controls its IBM tables swap.
fn no_proper_character(text: &str) -> bool {
    text.chars().any(|c| matches!(c, '\u{fffd}' | '\u{e000}'..='\u{f8ff}' | '\u{80}'..='\u{9f}' | '\u{1a}' | '\u{1c}' | '\u{7f}'))
}

/// Node's decoders are ICU's, which part from the encoding standard in some places; browsers
/// follow the standard, and so does this port (`encoding_rs`). Every byte of every character
/// set, and every pair of bytes of those with two-byte characters, is asked here: wherever
/// Node read a proper character the port reads the same one, but for seven: KOI8-U's 0xAE
/// and 0xBE (the standard has the Belarusian letters there, ICU box drawings), windows-1253's
/// 0xAA and EUC-JP's 0x8E with 0xE0 to 0xE2 (which the standard does not have), and Big5's
/// 0xF9FE. Where Node read a private-use code, a replacement or a swapped control, the port
/// reads what the standard says: the Hong Kong characters of Big5, the extension of EUC-KR
/// (windows-949), and broken sequences, of which the standard keeps a following ASCII
/// character where ICU swallowed it.
#[test]
fn golden_pages_are_decoded_as_node_decoded_them_wherever_it_read_a_proper_character() {
    let cases = read::<String, Decoded>(include_str!("../../tests/golden/web_pages/decoded.json"));
    assert_eq!(cases.len(), 37);
    let mut differ: Vec<(String, usize)> = Vec::new();
    let mut proper: Vec<String> = Vec::new();
    for case in cases {
        let found = encoding(case.input.as_bytes()).unwrap_or_else(|| panic!("{} is a character set of Node's", case.input));
        assert_eq!(found.name().to_ascii_lowercase(), case.input);
        let mut count = 0;
        let mut ask = |bytes: &[u8], there: &str| {
            let here = found.decode_without_bom_handling(bytes).0;
            if here != there {
                count += 1;
                if !no_proper_character(there) {
                    proper.push(format!("{} {bytes:02X?}: {here:?}, not {there:?}", case.input));
                }
            }
        };
        assert_eq!(case.output.single.len(), 256);
        for (byte, there) in (0..=u8::MAX).zip(&case.output.single) {
            ask(&[byte], there);
        }
        for (lead, line) in (0x81..=0xFE).zip(case.output.pairs.iter().flatten()) {
            assert_eq!(line.split('\n').count(), 0xFE - 0x40 + 1);
            for (trail, there) in (0x40..=0xFE).zip(line.split('\n')) {
                ask(&[lead, trail], there);
            }
        }
        if count > 0 {
            differ.push((case.input, count));
        }
    }
    let differ: Vec<(&str, usize)> = differ.iter().map(|(name, count)| (name.as_str(), *count)).collect();
    assert_eq!(
        proper,
        [
            r#"koi8-u [AE]: "ў", not "╝""#,
            r#"koi8-u [BE]: "Ў", not "╬""#,
            r#"windows-1253 [AA]: "�", not "ª""#,
            r#"big5 [F9, FE]: "￭", not "▓""#,
            r#"euc-jp [8E, E0]: "�", not "¢""#,
            r#"euc-jp [8E, E1]: "�", not "£""#,
            r#"euc-jp [8E, E2]: "�", not "¬""#,
        ]
    );
    // How many bytes and pairs of bytes each character set reads otherwise, all told (of 256, and of 24,066 pairs)
    assert_eq!(
        differ,
        [
            ("ibm866", 3),
            ("koi8-u", 2),
            ("windows-874", 8),
            ("windows-1253", 1),
            ("windows-1255", 1),
            ("big5", 6253),
            ("euc-jp", 8700),
            ("shift_jis", 808),
            ("euc-kr", 11283)
        ]
    );
}
