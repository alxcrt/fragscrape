use std::cell::{Cell, RefCell};
use std::rc::Rc;

use serde_json::Value;
use tokio::io::AsyncWriteExt;

use super::*;
use crate::catalog::catalog;
use crate::database::{self, Db};
use crate::logger::Level;

const ORIGIN: &str = "https://source.example";
/// The mark the golden cases were made with (tools/golden/upstream.cjs)
const MARK: &str = "0123456789abcdef";
const WAITING: Urgency = Urgency::Waiting;
const BACKGROUND: Urgency = Urgency::Background;

/// A database in memory with the catalog's tables, and no pause between requests: what
/// every test of a source starts from.
fn set_up() -> Rc<Db> {
    let db = database::initialize_in_memory();
    catalog::init_catalog().unwrap();
    transport::set_no_gap(true);
    db
}

fn make(name: &str) -> Upstream {
    Upstream::new(name, ORIGIN, UpstreamOptions::new(vec![(60, 4, 2), (3600, 6, 3)], 1000, 60_000, 180_000))
}

/// A source with room for every request of a test, asked through `proxy` if one is given.
fn roomy(name: &str, pause_ms: i64, proxy: Option<&str>) -> Upstream {
    let options = UpstreamOptions::new(vec![(60, 99, 99)], 0, pause_ms, pause_ms);
    Upstream::new(
        name,
        ORIGIN,
        match proxy {
            Some(proxy) => options.proxy(proxy),
            None => options,
        },
    )
}

fn at(path: &str) -> String {
    format!("{ORIGIN}{path}")
}

fn answer(status: u16) -> PageResponse {
    PageResponse { status, body: String::new(), redirect: String::new() }
}

fn ok() -> PageResponse {
    PageResponse { status: 200, body: "page".to_owned(), redirect: String::new() }
}

/// From now on the source answers every request with `res`. How often it was asked.
fn answers(res: PageResponse) -> Rc<Cell<usize>> {
    let calls = Rc::new(Cell::new(0));
    let counted = calls.clone();
    transport::stand_in(move |_, _| {
        counted.set(counted.get() + 1);
        let res = res.clone();
        async move { Ok(res) }
    });
    calls
}

/// From now on every request fails with `err`. How often one was made.
fn fails(err: Error) -> Rc<Cell<usize>> {
    let calls = Rc::new(Cell::new(0));
    let counted = calls.clone();
    transport::stand_in(move |_, _| {
        counted.set(counted.get() + 1);
        let err = err.clone();
        async move { Err(err) }
    });
    calls
}

/// From now on the source answers every request with what `answer` gives for its address
/// (without the origin). The addresses asked, in order.
fn serves(answer: impl Fn(&str) -> PageResponse + 'static) -> Rc<RefCell<Vec<String>>> {
    let asked = Rc::new(RefCell::new(Vec::new()));
    let seen = asked.clone();
    transport::stand_in(move |url, _| {
        seen.borrow_mut().push(url.clone());
        let res = answer(url.strip_prefix(ORIGIN).unwrap_or(&url));
        async move { Ok(res) }
    });
    asked
}

/// The source answers each request when the gate is opened, and notes the order it was
/// asked in.
fn gated() -> (Rc<RefCell<Vec<String>>>, impl FnOnce()) {
    let order = Rc::new(RefCell::new(Vec::new()));
    let (open, opened) = rt::deferred::<()>();
    let gate = rt::Promise::new(opened);
    let asked = order.clone();
    transport::stand_in(move |url, _| {
        asked.borrow_mut().push(url[ORIGIN.len()..].to_owned());
        let gate = gate.clone();
        async move {
            gate.await;
            Ok(ok())
        }
    });
    (order, move || open.resolve(()))
}

fn busy<T: fmt::Debug>(result: Result<T>) -> bool {
    result.unwrap_err().is_source_busy()
}

fn stored(db: &Db, key: &str) -> Option<String> {
    db.get("SELECT value FROM upstream_state WHERE key = ?", [key], |row| row.get(0)).unwrap()
}

fn store(db: &Db, key: &str, value: &str) {
    db.run("INSERT OR REPLACE INTO upstream_state (key, value) VALUES (?, ?)", [key, value]).unwrap();
}

/// For how many more milliseconds the source named `name` rests, as stored.
fn rests_for(db: &Db, name: &str) -> i64 {
    stored(db, &format!("{name}:paused_until")).unwrap().parse::<i64>().unwrap() - clock::now_ms()
}

fn end_pause(db: &Db, name: &str) {
    db.run("UPDATE upstream_state SET value = '0' WHERE key = ?", [format!("{name}:paused_until")]).unwrap();
}

/// A request of `name`, made `seconds_ago`.
fn made(db: &Db, name: &str, seconds_ago: i64) {
    db.run("INSERT INTO upstream_requests (source, at) VALUES (?, ?)", (name, clock::now_seconds() - seconds_ago)).unwrap();
}

fn requests(db: &Db, name: &str) -> i64 {
    db.get("SELECT COUNT(*) FROM upstream_requests WHERE source = ?", [name], |row| row.get(0)).unwrap().unwrap()
}

fn forget_requests(db: &Db) {
    db.run("DELETE FROM upstream_requests", []).unwrap();
}

// ---------- Upstream budget ----------

#[test]
fn keeps_part_of_each_window_for_requests_someone_is_waiting_on() {
    rt::run_paused(async {
        set_up();
        answers(ok());
        let source = make("a");
        source.get(&at("/1"), BACKGROUND, None).await.unwrap();
        source.get(&at("/2"), BACKGROUND, None).await.unwrap();
        assert!(!source.budget_left(BACKGROUND).unwrap());
        assert!(busy(source.get(&at("/3"), BACKGROUND, None).await));
        assert!(source.budget_left(WAITING).unwrap());
        source.get(&at("/3"), WAITING, None).await.unwrap();
        source.get(&at("/4"), WAITING, None).await.unwrap();
        assert!(busy(source.get(&at("/5"), WAITING, None).await));
    });
}

#[test]
fn applies_the_longer_window_too_and_counts_each_source_separately() {
    rt::run_paused(async {
        let db = set_up();
        answers(ok());
        let source = make("b");
        for _ in 0..6 {
            made(&db, "b", 600);
        }
        assert!(!source.budget_left(WAITING).unwrap());
        assert!(make("c").budget_left(WAITING).unwrap());
    });
}

#[test]
fn survives_a_restart_a_new_instance_sees_the_stored_requests_and_pause() {
    rt::run_paused(async {
        let db = set_up();
        answers(answer(403));
        assert!(busy(make("d").get(&at("/1"), WAITING, None).await));
        assert!(make("d").paused().unwrap());
        // ...and the request that was made
        assert_eq!(requests(&db, "d"), 1);
        end_pause(&db, "d");
        for _ in 0..3 {
            made(&db, "d", 5);
        }
        assert!(!make("d").budget_left(WAITING).unwrap());
    });
}

// ---------- a pace by itself (for what is asked otherwise than by a page request) ----------

#[test]
fn counts_what_is_spent_against_each_window_and_says_when_the_next_request_can_be_made() {
    rt::run_paused(async {
        set_up();
        let pace = Pace::new("p", vec![(60, 3, 2), (3600, 5, 4)]);
        assert_eq!(pace.free_in(BACKGROUND).unwrap(), 0);
        pace.spend().unwrap();
        assert!(pace.budget_left(BACKGROUND).unwrap());
        assert_eq!(pace.free_in(BACKGROUND).unwrap(), 0);
        pace.spend().unwrap();
        // Two in this minute: background work has to wait until the first of them is a minute old; a waiting caller need not
        assert!(!pace.budget_left(BACKGROUND).unwrap());
        assert!(pace.free_in(BACKGROUND).unwrap() > 58);
        assert!(pace.free_in(BACKGROUND).unwrap() <= 60);
        assert_eq!(pace.free_in(BACKGROUND).unwrap(), 60);
        assert!(pace.budget_left(WAITING).unwrap());
        assert_eq!(pace.free_in(WAITING).unwrap(), 0);
    });
}

#[test]
fn waits_for_the_request_that_fills_a_window_to_leave_it_the_longest_such_wait_of_all_windows() {
    rt::run_paused(async {
        let db = set_up();
        let pace = Pace::new("q", vec![(60, 3, 2), (3600, 5, 4)]);
        // Four in the last hour, none in the last minute: the hour is full for background work
        for ago in [3000, 2400, 1800, 1200] {
            made(&db, "q", ago);
        }
        assert!(!pace.budget_left(BACKGROUND).unwrap());
        // ...until the oldest of the four is an hour old: in 600 seconds
        assert!(pace.free_in(BACKGROUND).unwrap() > 597);
        assert!(pace.free_in(BACKGROUND).unwrap() <= 600);
        assert_eq!(pace.free_in(BACKGROUND).unwrap(), 600);
        assert_eq!(pace.free_in(WAITING).unwrap(), 0);
        // A fifth: also the hour's total is reached, and a waiting caller waits as long
        made(&db, "q", 30);
        assert!(pace.free_in(WAITING).unwrap() > 597);
        assert_eq!(pace.free_in(WAITING).unwrap(), 600);
        // Another pace's requests do not count
        assert_eq!(Pace::new("r", vec![(60, 3, 2)]).free_in(BACKGROUND).unwrap(), 0);
    });
}

#[test]
fn whichever_window_that_is_a_short_one_that_is_full_makes_one_wait_longer_than_a_long_one_that_is_nearly_free_again() {
    rt::run_paused(async {
        let db = set_up();
        let pace = Pace::new("t", vec![(60, 3, 2), (3600, 5, 4)]);
        // Two a few seconds ago fill the minute for background work (free in about 55 s); with two
        // from nearly an hour ago the hour is full as well, but that is free again in about 10 s
        for ago in [5, 5, 3590, 3590] {
            made(&db, "t", ago);
        }
        assert!(pace.free_in(BACKGROUND).unwrap() > 50);
        assert!(pace.free_in(BACKGROUND).unwrap() <= 55);
        assert_eq!(pace.free_in(BACKGROUND).unwrap(), 55);
    });
}

#[test]
fn rests_for_a_cause_twice_as_long_with_each_repeat_up_to_the_longest_and_from_the_start_again_once_the_cause_is_over() {
    rt::run_paused(async {
        set_up();
        let pace = Pace::new("s", vec![(60, 3, 2)]);
        assert_eq!(pace.rest("trouble", 60_000, 200_000).unwrap(), 60_000);
        assert!(pace.paused().unwrap());
        assert!(!pace.budget_left(WAITING).unwrap());
        assert!(pace.paused_for().unwrap() > 58);
        assert_eq!(pace.paused_for().unwrap(), 60);
        assert_eq!(pace.rest("trouble", 60_000, 200_000).unwrap(), 120_000);
        assert_eq!(pace.rest("trouble", 60_000, 200_000).unwrap(), 200_000);
        // Another cause has its own count
        assert_eq!(pace.rest("other", 60_000, 200_000).unwrap(), 60_000);
        pace.over("trouble").unwrap();
        assert_eq!(pace.rest("trouble", 60_000, 200_000).unwrap(), 60_000);
        assert_eq!(pace.rest("other", 60_000, 200_000).unwrap(), 120_000);
    });
}

// ---------- Upstream circuit breaker ----------

#[test]
fn pauses_after_a_refusal_longer_after_each_repeat_and_resets_on_success() {
    rt::run_paused(async {
        let db = set_up();
        let source = make("e");
        let paused_for = || rests_for(&db, "e");
        let calls = answers(answer(429));
        assert!(busy(source.get(&at("/1"), WAITING, None).await));
        assert!(paused_for() > 50_000);
        assert!(paused_for() <= 60_000);
        assert_eq!(paused_for(), 60_000);
        // While paused nothing is sent
        assert!(busy(source.get(&at("/1"), WAITING, None).await));
        assert_eq!(calls.get(), 1);
        end_pause(&db, "e");
        assert!(busy(source.get(&at("/1"), WAITING, None).await));
        assert!(paused_for() > 110_000);
        assert_eq!(paused_for(), 120_000);
        end_pause(&db, "e");
        assert!(busy(source.get(&at("/1"), WAITING, None).await));
        // capped
        assert!(paused_for() <= 180_000);
        assert_eq!(paused_for(), 180_000);
        end_pause(&db, "e");
        answers(ok());
        source.get(&at("/1"), WAITING, None).await.unwrap();
        answers(answer(403));
        forget_requests(&db);
        assert!(busy(source.get(&at("/1"), WAITING, None).await));
        // back to the first pause
        assert!(paused_for() <= 60_000);
        assert_eq!(paused_for(), 60_000);
    });
}

// ---------- a bot-check page served with status 200 ----------

#[test]
fn a_bot_check_page_served_with_status_200_counts_as_a_refusal_not_as_an_answer_or_a_recovery() {
    rt::run_paused(async {
        set_up();
        let source = make("i");
        answers(PageResponse {
            status: 200,
            body: "<html><head><title>Just a moment...</title></head><script src=\"/cdn-cgi/challenge-platform/h/b/orchestrate.js\"></script></html>"
                .to_owned(),
            redirect: String::new(),
        });
        assert!(busy(source.get(&at("/1"), WAITING, None).await));
        assert!(source.paused().unwrap());
    });
}

#[test]
fn a_bot_check_page_is_not_confused_with_a_normal_page_which_carries_the_same_protection_script() {
    rt::run_paused(async {
        set_up();
        let source = make("j");
        answers(PageResponse {
            status: 200,
            body: "<html><head><title>Aventus by Creed</title></head><body>page<script src=\"/cdn-cgi/challenge-platform/scripts/jsd/main.js\"></script></body></html>"
                .to_owned(),
            redirect: String::new(),
        });
        assert_eq!(source.get(&at("/1"), WAITING, None).await.unwrap().status, 200);
        assert!(!source.paused().unwrap());
    });
}

// ---------- Upstream requests ----------

#[test]
fn refuses_urls_outside_the_source() {
    rt::run_paused(async {
        let db = set_up();
        let calls = answers(ok());
        let err = make("f").get("https://elsewhere.example/x", WAITING, None).await.unwrap_err();
        assert!(err.to_string().contains("outside"), "{err}");
        assert_eq!(err.to_string(), "request outside the source");
        assert_eq!(calls.get(), 0);
        // Nor is anything counted for it
        assert_eq!(requests(&db, "f"), 0);
        // What is no address at all is refused as well
        assert_eq!(make("f").get("not an address", WAITING, None).await.unwrap_err().to_string(), "Invalid URL");
        assert_eq!(calls.get(), 0);
    });
}

#[test]
fn follows_one_redirect_on_the_same_host_only() {
    rt::run_paused(async {
        let db = set_up();
        let source = make("g");
        let seen = serves(|path| match path {
            "/old" => PageResponse { status: 301, body: String::new(), redirect: "/new".to_owned() },
            "/away" => PageResponse { status: 302, body: String::new(), redirect: "https://elsewhere.example/x".to_owned() },
            "/loop" => PageResponse { status: 302, body: String::new(), redirect: "/loop".to_owned() },
            _ => ok(),
        });
        let page = source.page(&at("/old"), WAITING, |_| true, None).await.unwrap();
        assert_eq!((page.status, page.url.as_str()), (200, at("/new").as_str()));
        assert_eq!(source.page(&at("/away"), WAITING, |_| true, None).await.unwrap().status, 404);
        assert!(!seen.borrow().iter().any(|url| url == "https://elsewhere.example/x"));
        forget_requests(&db);
        assert_eq!(source.page(&at("/loop"), WAITING, |_| true, None).await.unwrap().status, 404);
        assert_eq!(source.page(&at("/old"), WAITING, |_| false, None).await.unwrap().status, 404);
        assert_eq!(*seen.borrow(), [at("/old"), at("/new"), at("/away"), at("/loop"), at("/loop"), at("/old")]);
    });
}

#[test]
fn runs_one_request_at_a_time() {
    rt::run_paused(async {
        set_up();
        let source = make("h");
        let active = Rc::new(Cell::new(0));
        let peak = Rc::new(Cell::new(0));
        let (now, most) = (active.clone(), peak.clone());
        transport::stand_in(move |_, _| {
            let (now, most) = (now.clone(), most.clone());
            async move {
                now.set(now.get() + 1);
                most.set(most.get().max(now.get()));
                rt::sleep(20).await;
                now.set(now.get() - 1);
                Ok(ok())
            }
        });
        let started = clock::now_ms();
        let all = futures::future::join_all((1..=3).map(|i| source.get(&at(&format!("/{i}")), WAITING, None))).await;
        assert!(all.iter().all(Result::is_ok));
        assert_eq!(peak.get(), 1);
        assert_eq!(clock::now_ms() - started, 60);
    });
}

// ---------- a place held in the line ----------

#[test]
fn a_place_held_in_the_line_is_where_a_request_made_with_it_goes_ahead_of_requests_that_came_after_the_place_was_held() {
    rt::run_paused(async {
        set_up();
        let source = make("i");
        let (order, open) = gated();
        let first = source.get(&at("/first"), WAITING, None);
        let place = source.hold();
        let later = source.get(&at("/later"), WAITING, None);
        let reading = Reading::new(WAITING, Some(place));
        let held = source.get(&at("/held"), reading.clone(), None);
        open();
        let (first, later, held) = futures::join!(first, later, held);
        assert!(first.is_ok() && later.is_ok() && held.is_ok());
        assert_eq!(*order.borrow(), ["/first", "/held", "/later"]);
        // The place is used once: the reading's next request goes to the end of the line
        assert!(reading.place().is_none());
    });
}

#[test]
fn a_place_held_in_the_line_keeps_the_line_waiting_until_it_is_used_and_lets_it_go_on_once_it_is_given_up() {
    rt::run_paused(async {
        set_up();
        let source = make("j");
        let (order, open) = gated();
        open();
        let place = source.hold();
        let later = source.get(&at("/later"), WAITING, None);
        rt::sleep(20).await;
        assert!(order.borrow().is_empty());
        source.release(&place);
        later.await.unwrap();
        assert_eq!(*order.borrow(), ["/later"]);
        // A place given up is not used afterwards: a request made with it goes to the end of the line
        source.get(&at("/after"), Reading::new(WAITING, Some(place)), None).await.unwrap();
        assert_eq!(*order.borrow(), ["/later", "/after"]);
    });
}

#[test]
fn a_place_held_in_the_line_never_stops_the_line_for_good_one_neither_used_nor_given_up_is_passed_after_ten_seconds() {
    rt::run_paused(async {
        set_up();
        logger::capture();
        let source = make("k");
        answers(ok());
        source.hold();
        let later = rt::Promise::new(source.get(&at("/later"), WAITING, None));
        rt::advance(9_000).await;
        assert!(!later.is_settled());
        rt::advance(999).await;
        assert!(!later.is_settled());
        assert!(logger::captured().is_empty());
        rt::advance(1).await;
        assert!(later.is_settled());
        later.await.unwrap();
        assert_eq!(
            logger::captured(),
            [(Level::Warn, "Source \"k\": a place held in its line was neither used nor given up within 10 s; the line goes on".to_owned())]
        );
    });
}

// ---------- a source asked through a proxy ----------

/// From now on the source answers every request with a plain page. The requests it was asked with.
fn notes_requests(res: PageResponse) -> Rc<RefCell<Vec<PageRequest>>> {
    let seen = Rc::new(RefCell::new(Vec::new()));
    let noted = seen.clone();
    transport::stand_in(move |_, request| {
        noted.borrow_mut().push(request);
        let res = res.clone();
        async move { Ok(res) }
    });
    seen
}

#[test]
fn a_source_asked_through_a_proxy_sends_every_request_through_it_with_whatever_else_the_request_carries() {
    rt::run_paused(async {
        set_up();
        let source = Upstream::new("viaproxy", ORIGIN, UpstreamOptions::new(vec![(60, 9, 9)], 0, 60_000, 60_000).proxy("http://10.0.0.9:8888"));
        let seen = notes_requests(ok());
        source.get(&at("/a"), WAITING, None).await.unwrap();
        source.get(&at("/b"), WAITING, Some(PageRequest::new().timeout_seconds(5))).await.unwrap();
        assert_eq!(*seen.borrow(), [PageRequest::new().proxy("http://10.0.0.9:8888"), PageRequest::new().timeout_seconds(5).proxy("http://10.0.0.9:8888")]);
    });
}

#[test]
fn a_way_rests_when_the_way_itself_fails_briefly_and_longer_with_each_repeat_and_takes_it_up_again_by_itself() {
    rt::run_paused(async {
        let db = set_up();
        logger::capture();
        let source = roomy("wayfails", 60 * 60_000, Some("http://10.0.0.9:8888"));
        let calls = fails(Error::way("request failed: curl: (7) Failed to connect to 10.0.0.9 port 8888"));
        let paused = || rests_for(&db, "wayfails");
        // Nothing was asked of the source: not a refusal, and not this page's fault. The caller hears "not now"
        let err = source.get(&at("/a"), WAITING, None).await.unwrap_err();
        assert!(err.is_source_busy());
        assert_eq!(err.to_string(), crate::errors::SOURCE_BUSY);
        assert!(source.paused().unwrap());
        assert!(paused() as f64 > 1.9 * 60_000.0);
        assert!(paused() <= 2 * 60_000);
        assert_eq!(paused(), 2 * 60_000);
        assert_eq!(
            logger::captured(),
            [(
                Level::Warn,
                "The way to source \"wayfails\" failed (request failed: curl: (7) Failed to connect to 10.0.0.9 port 8888); no requests on it for 2 min"
                    .to_owned()
            )]
        );
        // While it rests nothing is sent
        assert!(busy(source.get(&at("/a"), WAITING, None).await));
        assert_eq!(calls.get(), 1);
        // The rest over and the way still down: twice as long, and never more than half an hour
        for minutes in [4, 8, 16, 30, 30] {
            end_pause(&db, "wayfails");
            assert!(busy(source.get(&at("/a"), WAITING, None).await));
            assert_eq!(js::round(paused() as f64 / 60_000.0), f64::from(minutes));
            assert_eq!(paused(), i64::from(minutes) * 60_000);
        }
        // Back: the request goes through, and the next failure starts at two minutes again
        end_pause(&db, "wayfails");
        answers(ok());
        assert_eq!(source.get(&at("/a"), WAITING, None).await.unwrap(), ok());
        fails(Error::way("request failed: curl: (56) CONNECT tunnel failed, response 403"));
        assert!(busy(source.get(&at("/a"), WAITING, None).await));
        assert_eq!(paused(), 2 * 60_000);
        assert!(source.paused_for().unwrap() > 110);
        assert!(source.paused_for().unwrap() <= 120);
        assert_eq!(source.paused_for().unwrap(), 120);
    });
}

#[test]
fn only_the_ways_own_failures_rest_it_a_request_that_fails_once_the_source_is_reached_fails_as_on_any_way() {
    rt::run_paused(async {
        set_up();
        let source = roomy("wayother", 60 * 60_000, Some("http://10.0.0.9:8888"));
        // The same words curl has for a way that failed: what tells is where it failed (the curl tests), not the words
        for message in [
            "curl: (28) Connection timed out after 25001 milliseconds",
            "curl: (35) Recv failure: Connection reset by peer",
            "curl: (63) Exceeded the maximum allowed file size",
        ] {
            fails(Error::new(format!("request failed: {message}")));
            let err = source.get(&at("/a"), WAITING, None).await.unwrap_err();
            assert_eq!(err.to_string(), format!("request failed: {message}"));
            assert!(!err.is_source_busy());
            assert!(!source.paused().unwrap());
            assert_eq!(source.paused_for().unwrap(), 0);
        }
        fails(Error::way("request failed: curl: (56) Recv failure: Connection reset by peer"));
        assert!(busy(source.get(&at("/a"), WAITING, None).await));
        assert!(source.paused().unwrap());
    });
}

#[test]
fn a_refusal_by_the_source_through_the_proxy_is_still_a_refusal_with_the_sources_own_long_pause() {
    rt::run_paused(async {
        let db = set_up();
        let source = roomy("wayrefused", 60 * 60_000, Some("http://10.0.0.9:8888"));
        answers(answer(403));
        assert!(busy(source.get(&at("/a"), WAITING, None).await));
        assert_eq!(rests_for(&db, "wayrefused"), 60 * 60_000);
    });
}

#[test]
fn a_source_asked_directly_keeps_failing_loudly_the_failure_is_the_requests_and_nothing_rests() {
    rt::run_paused(async {
        set_up();
        let source = roomy("direct", 60_000, None);
        fails(Error::new("request failed: curl: (28) Operation timed out"));
        assert!(source.get(&at("/a"), WAITING, None).await.unwrap_err().to_string().contains("Operation timed out"));
        assert!(!busy(source.get(&at("/a"), WAITING, None).await));
        assert!(!source.paused().unwrap());
    });
}

#[test]
fn a_source_without_a_proxy_leaves_its_requests_as_they_are() {
    rt::run_paused(async {
        set_up();
        let source = Upstream::new("noproxy", ORIGIN, UpstreamOptions::new(vec![(60, 9, 9)], 0, 60_000, 60_000));
        let seen = notes_requests(ok());
        source.get(&at("/a"), WAITING, None).await.unwrap();
        // The plain request: nothing was added to it
        assert_eq!(*seen.borrow(), [PageRequest::default()]);
        // Nor does a proxy that is no address count as one
        let source = Upstream::new("emptyproxy", ORIGIN, UpstreamOptions::new(vec![(60, 9, 9)], 0, 60_000, 60_000).proxy(""));
        source.get(&at("/a"), WAITING, Some(PageRequest::new().max_bytes(7))).await.unwrap();
        assert_eq!(seen.borrow()[1], PageRequest::new().max_bytes(7));
    });
}

// ---------- requests that are not plain page fetches ----------

#[test]
fn passes_headers_and_a_body_on_and_applies_the_sources_own_refusal_rule() {
    rt::run_paused(async {
        set_up();
        let source = Upstream::new("k", ORIGIN, UpstreamOptions::new(vec![(60, 9, 9)], 0, 60_000, 60_000).refused(|res| res.status == 429));
        let seen = notes_requests(PageResponse { status: 403, body: "key refused".to_owned(), redirect: String::new() });
        let request = PageRequest::new().header("X-Key", "k").body("{\"q\":1}");
        // 403 is this source's own business: it is handed back, and nothing is paused
        assert_eq!(source.get(&at("/q"), WAITING, Some(request.clone())).await.unwrap().status, 403);
        assert_eq!(*seen.borrow(), std::slice::from_ref(&request));
        assert!(!source.paused().unwrap());
        answers(answer(429));
        assert!(busy(source.get(&at("/q"), WAITING, Some(request)).await));
        assert!(source.paused().unwrap());
    });
}

// ---------- the pace, at the edges of its windows ----------

#[test]
fn a_request_counts_until_it_is_a_whole_window_old() {
    rt::run_paused(async {
        let db = set_up();
        // At the start of a second: requests are counted by the second they were made in
        clock::mock(1_800_000_000_000);
        let pace = Pace::new("edge", vec![(60, 1, 1)]);
        made(&db, "edge", 60);
        // Exactly a minute old: out of the minute
        assert!(pace.budget_left(WAITING).unwrap());
        assert_eq!(pace.free_in(WAITING).unwrap(), 0);
        made(&db, "edge", 59);
        assert!(!pace.budget_left(WAITING).unwrap());
        assert_eq!(pace.free_in(WAITING).unwrap(), 1);
        rt::advance(999).await;
        assert!(!pace.budget_left(WAITING).unwrap());
        assert_eq!(pace.free_in(WAITING).unwrap(), 1);
        rt::advance(1).await;
        assert!(pace.budget_left(WAITING).unwrap());
        assert_eq!(pace.free_in(WAITING).unwrap(), 0);
        // One made in the last millisecond of a second is a second old a millisecond later
        clock::mock(1_800_000_000_999);
        pace.spend().unwrap();
        assert_eq!(pace.free_in(WAITING).unwrap(), 60);
        rt::advance(1).await;
        assert_eq!(pace.free_in(WAITING).unwrap(), 59);
    });
}

#[test]
fn a_window_is_full_at_its_number_and_each_urgency_has_its_own() {
    rt::run_paused(async {
        let db = set_up();
        let pace = Pace::new("full", vec![(60, 3, 1), (600, 4, 4)]);
        assert!(pace.budget_left(BACKGROUND).unwrap() && pace.budget_left(WAITING).unwrap());
        made(&db, "full", 10);
        assert!(!pace.budget_left(BACKGROUND).unwrap());
        assert!(pace.budget_left(WAITING).unwrap());
        made(&db, "full", 20);
        assert!(pace.budget_left(WAITING).unwrap());
        made(&db, "full", 30);
        assert!(!pace.budget_left(WAITING).unwrap());
        // The one that fills the minute for someone waiting is the oldest of the three; for background work the newest
        assert_eq!(pace.free_in(WAITING).unwrap(), 30);
        assert_eq!(pace.free_in(BACKGROUND).unwrap(), 50);
        // Out of the minute, the three still count in the ten minutes: one more, and those are full for everyone
        rt::advance(60_000).await;
        assert!(pace.budget_left(BACKGROUND).unwrap());
        pace.spend().unwrap();
        assert!(!pace.budget_left(WAITING).unwrap());
        assert_eq!(pace.free_in(WAITING).unwrap(), 600 - 90);
        assert_eq!(pace.free_in(BACKGROUND).unwrap(), 600 - 90);
    });
}

#[test]
fn a_pace_without_windows_is_held_back_by_its_rests_alone() {
    rt::run_paused(async {
        let db = set_up();
        let pace = Pace::new("web-page:shop.example", Vec::new());
        for _ in 0..50 {
            made(&db, "web-page:shop.example", 1);
        }
        assert!(pace.budget_left(BACKGROUND).unwrap());
        assert_eq!(pace.free_in(BACKGROUND).unwrap(), 0);
        assert_eq!(pace.rest("refusal", 86_400_000, 86_400_000).unwrap(), 86_400_000);
        assert!(!pace.budget_left(WAITING).unwrap());
        assert_eq!(pace.paused_for().unwrap(), 86_400);
        // A rest says nothing of the budget
        assert_eq!(pace.free_in(WAITING).unwrap(), 0);
        assert_eq!(pace.name(), "web-page:shop.example");
    });
}

#[test]
fn a_share_of_none_is_never_free_whatever_the_wait_says() {
    rt::run_paused(async {
        let db = set_up();
        let pace = Pace::new("none", vec![(60, 2, 0)]);
        assert!(!pace.budget_left(BACKGROUND).unwrap());
        assert_eq!(pace.free_in(BACKGROUND).unwrap(), 0);
        made(&db, "none", 20);
        assert!(!pace.budget_left(BACKGROUND).unwrap());
        assert_eq!(pace.free_in(BACKGROUND).unwrap(), 40);
        assert!(pace.budget_left(WAITING).unwrap());
    });
}

#[test]
fn a_rest_ends_at_its_millisecond_and_is_said_in_whole_seconds_a_begun_one_counted() {
    rt::run_paused(async {
        let db = set_up();
        let pace = Pace::new("rests", Vec::new());
        assert!(!pace.paused().unwrap());
        assert_eq!(pace.paused_for().unwrap(), 0);
        store(&db, "rests:paused_until", &(clock::now_ms() + 1500).to_string());
        assert!(pace.paused().unwrap());
        assert_eq!(pace.paused_for().unwrap(), 2);
        rt::advance(499).await;
        assert_eq!(pace.paused_for().unwrap(), 2);
        rt::advance(1).await;
        assert_eq!(pace.paused_for().unwrap(), 1);
        rt::advance(999).await;
        assert!(pace.paused().unwrap());
        assert_eq!(pace.paused_for().unwrap(), 1);
        rt::advance(1).await;
        // At the very millisecond it is over
        assert!(!pace.paused().unwrap());
        assert_eq!(pace.paused_for().unwrap(), 0);
        rt::advance(5000).await;
        assert_eq!(pace.paused_for().unwrap(), 0);
    });
}

#[test]
fn spending_forgets_the_requests_of_every_source_that_are_older_than_two_days() {
    rt::run_paused(async {
        let db = set_up();
        let two_days = 2 * 24 * 60 * 60;
        made(&db, "old", two_days + 1);
        made(&db, "old", two_days);
        made(&db, "spender", two_days + 500);
        made(&db, "spender", 5);
        Pace::new("spender", Vec::new()).spend().unwrap();
        assert_eq!(requests(&db, "old"), 1);
        assert_eq!(requests(&db, "spender"), 2);
        let newest: i64 = db.get("SELECT MAX(at) FROM upstream_requests WHERE source = 'spender'", [], |row| row.get(0)).unwrap().unwrap();
        assert_eq!(newest, clock::now_seconds());
    });
}

#[test]
fn the_pauses_double_exactly_and_never_pass_the_longest_however_often_the_cause_repeats() {
    rt::run_paused(async {
        let db = set_up();
        let pace = Pace::new("doubling", Vec::new());
        let lengths: Vec<i64> = (0..9).map(|_| pace.rest("refusals", 30 * 60_000, 6 * 60 * 60_000).unwrap()).collect();
        assert_eq!(lengths, [30, 60, 120, 240, 360, 360, 360, 360, 360].map(|minutes| minutes * 60_000));
        assert_eq!(stored(&db, "doubling:refusals").as_deref(), Some("9"));
        assert_eq!(rests_for(&db, "doubling"), 360 * 60_000);
        // A count no number of doublings can hold still rests the longest, and counts on
        for count in ["61", "62", "63", "64", "1000", "9223372036854775806"] {
            store(&db, "doubling:refusals", count);
            assert_eq!(pace.rest("refusals", 30 * 60_000, 6 * 60 * 60_000).unwrap(), 6 * 60 * 60_000, "{count}");
        }
        assert_eq!(stored(&db, "doubling:refusals").as_deref(), Some("9223372036854775807"));
        // A first rest of nothing stays nothing; the longest is a limit, not a length
        assert_eq!(pace.rest("nothing", 0, 60_000).unwrap(), 0);
        assert_eq!(pace.rest("short", 1000, 0).unwrap(), 0);
        assert!(!pace.paused().unwrap());
    });
}

#[test]
fn a_cause_that_is_over_is_written_only_when_it_was_counted() {
    rt::run_paused(async {
        let db = set_up();
        let pace = Pace::new("over", Vec::new());
        pace.over("refusals").unwrap();
        assert_eq!(stored(&db, "over:refusals"), None);
        pace.rest("refusals", 1000, 5000).unwrap();
        pace.rest("refusals", 1000, 5000).unwrap();
        assert_eq!(stored(&db, "over:refusals").as_deref(), Some("2"));
        pace.over("refusals").unwrap();
        assert_eq!(stored(&db, "over:refusals").as_deref(), Some("0"));
        // The rest that was set stays: only the count starts over
        assert!(pace.paused().unwrap());
        assert_eq!(pace.rest("refusals", 1000, 5000).unwrap(), 1000);
    });
}

#[test]
fn what_is_stored_is_read_as_the_number_it_starts_with_and_as_none_when_it_starts_with_none() {
    rt::run_paused(async {
        let db = set_up();
        let pace = Pace::new("odd", Vec::new());
        store(&db, "odd:paused_until", &format!(" {}.75 and more", clock::now_ms() + 3000));
        assert!(pace.paused().unwrap());
        assert_eq!(pace.paused_for().unwrap(), 3);
        for nothing in ["", "soon", "NaN", "-", "e5"] {
            store(&db, "odd:paused_until", nothing);
            store(&db, "odd:refusals", nothing);
            assert!(!pace.paused().unwrap(), "{nothing:?}");
            assert_eq!(pace.paused_for().unwrap(), 0, "{nothing:?}");
            assert_eq!(pace.rest("refusals", 1000, 5000).unwrap(), 1000, "{nothing:?}");
            assert_eq!(stored(&db, "odd:refusals").as_deref(), Some("1"));
        }
        // A count below nothing is no count
        store(&db, "odd:refusals", "-3");
        pace.over("refusals").unwrap();
        assert_eq!(stored(&db, "odd:refusals").as_deref(), Some("-3"));
        assert_eq!(pace.rest("refusals", 1000, 5000).unwrap(), 1000);
    });
}

// ---------- the pace against the TypeScript's answers ----------

fn golden(file: &str) -> Vec<Value> {
    serde_json::from_str(file).unwrap()
}

fn urgency_named(name: &Value) -> Urgency {
    match name.as_str() {
        Some("waiting") => WAITING,
        Some("background") => BACKGROUND,
        other => panic!("no urgency: {other:?}"),
    }
}

#[test]
fn the_pace_answers_as_the_typescript_does() {
    rt::run_paused(async {
        let db = set_up();
        let cases = golden(include_str!("../../tests/golden/upstream/pace.json"));
        assert!(cases.len() >= 400);
        for (n, case) in cases.iter().enumerate() {
            let (input, output) = (&case["input"], &case["output"]);
            db.exec("DELETE FROM upstream_requests; DELETE FROM upstream_state").unwrap();
            clock::mock(input["now"].as_i64().unwrap());
            for request in input["requests"].as_array().unwrap() {
                db.run("INSERT INTO upstream_requests (source, at) VALUES (?, ?)", (request[0].as_str().unwrap(), request[1].as_i64().unwrap())).unwrap();
            }
            for state in input["state"].as_array().unwrap() {
                store(&db, state[0].as_str().unwrap(), state[1].as_str().unwrap());
            }
            let budget: Budget =
                input["budget"].as_array().unwrap().iter().map(|w| (w[0].as_i64().unwrap(), w[1].as_i64().unwrap(), w[2].as_i64().unwrap())).collect();
            let pace = Pace::new("p", budget);
            let mut results = Vec::new();
            for step in input["steps"].as_array().unwrap() {
                results.push(match step["op"].as_str().unwrap() {
                    "budgetLeft" => Value::from(pace.budget_left(urgency_named(&step["urgency"])).unwrap()),
                    "freeIn" => Value::from(pace.free_in(urgency_named(&step["urgency"])).unwrap()),
                    "paused" => Value::from(pace.paused().unwrap()),
                    "pausedFor" => Value::from(pace.paused_for().unwrap()),
                    "spend" => {
                        pace.spend().unwrap();
                        Value::Null
                    }
                    "rest" => {
                        Value::from(pace.rest(step["cause"].as_str().unwrap(), step["first"].as_i64().unwrap(), step["longest"].as_i64().unwrap()).unwrap())
                    }
                    "over" => {
                        pace.over(step["cause"].as_str().unwrap()).unwrap();
                        Value::Null
                    }
                    "tick" => {
                        rt::advance(step["ms"].as_u64().unwrap()).await;
                        Value::Null
                    }
                    other => panic!("no step: {other}"),
                });
            }
            assert_eq!(Value::from(results), output["results"], "case {n}: {input}");
            let requests = db
                .all("SELECT source, at FROM upstream_requests ORDER BY source, at, rowid", [], |row| {
                    Ok(Value::from(vec![Value::from(row.get::<_, String>(0)?), Value::from(row.get::<_, i64>(1)?)]))
                })
                .unwrap();
            assert_eq!(Value::from(requests), output["requests"], "case {n}: {input}");
            let state = db
                .all("SELECT key, value FROM upstream_state ORDER BY key", [], |row| {
                    Ok(Value::from(vec![Value::from(row.get::<_, String>(0)?), Value::from(row.get::<_, String>(1)?)]))
                })
                .unwrap();
            assert_eq!(Value::from(state), output["state"], "case {n}: {input}");
        }
    });
}

// ---------- which answers are a refusal ----------

#[test]
fn a_source_without_a_rule_of_its_own_refuses_as_the_typescript_says() {
    rt::run_paused(async {
        let db = set_up();
        let cases = golden(include_str!("../../tests/golden/upstream/refused.json"));
        assert!(cases.len() >= 70);
        let source = Upstream::new("refusals", ORIGIN, UpstreamOptions::new(Vec::new(), 0, 60_000, 60_000));
        for (n, case) in cases.iter().enumerate() {
            let (input, output) = (&case["input"], &case["output"]);
            db.exec("DELETE FROM upstream_requests; DELETE FROM upstream_state").unwrap();
            let status = u16::try_from(input["status"].as_u64().unwrap()).unwrap();
            answers(PageResponse { status, body: input["body"].as_str().unwrap().to_owned(), redirect: String::new() });
            let said = match source.get(&at("/a"), WAITING, None).await {
                Ok(res) => serde_json::json!({ "refused": false, "status": res.status, "paused": source.paused().unwrap() }),
                Err(err) => {
                    assert!(err.is_source_busy(), "case {n}: {err}");
                    serde_json::json!({ "refused": true, "paused": source.paused().unwrap() })
                }
            };
            assert_eq!(&said, output, "case {n}: {input}");
        }
    });
}

#[test]
fn only_a_page_that_arrived_whole_ends_the_count_of_refusals() {
    rt::run_paused(async {
        let db = set_up();
        logger::capture();
        let source = Upstream::new("counted", ORIGIN, UpstreamOptions::new(vec![(60, 99, 99)], 0, 60_000, 600_000));
        answers(answer(403));
        assert!(busy(source.get(&at("/a"), WAITING, None).await));
        assert_eq!(logger::captured(), [(Level::Warn, "Source \"counted\" refused a request (403); no requests for 1 min".to_owned())]);
        // An answer that is neither a refusal nor a page (not found, a server's error, a redirect) leaves the count
        for status in [404, 500, 302, 204] {
            end_pause(&db, "counted");
            answers(answer(status));
            assert_eq!(source.get(&at("/a"), WAITING, None).await.unwrap().status, status);
        }
        answers(answer(429));
        assert!(busy(source.get(&at("/a"), WAITING, None).await));
        assert_eq!(rests_for(&db, "counted"), 120_000);
        assert_eq!(logger::captured(), [(Level::Warn, "Source \"counted\" refused a request (429); no requests for 2 min".to_owned())]);
        // A page does
        end_pause(&db, "counted");
        answers(ok());
        source.get(&at("/a"), WAITING, None).await.unwrap();
        assert_eq!(stored(&db, "counted:refusals").as_deref(), Some("0"));
        answers(answer(429));
        assert!(busy(source.get(&at("/a"), WAITING, None).await));
        assert_eq!(rests_for(&db, "counted"), 60_000);
    });
}

#[test]
fn a_way_that_failed_on_a_source_asked_directly_rests_it_too_and_only_a_proxys_success_ends_that_count() {
    rt::run_paused(async {
        let db = set_up();
        let direct = roomy("directway", 60_000, None);
        fails(Error::way("request failed: the way"));
        assert!(busy(direct.get(&at("/a"), WAITING, None).await));
        assert_eq!(rests_for(&db, "directway"), 2 * 60_000);
        end_pause(&db, "directway");
        answers(ok());
        direct.get(&at("/a"), WAITING, None).await.unwrap();
        // No proxy, so nothing says the way is back: the count stays
        assert_eq!(stored(&db, "directway:way_failures").as_deref(), Some("1"));
        let through = roomy("throughway", 60_000, Some("http://10.0.0.9:8888"));
        fails(Error::way("request failed: the way"));
        assert!(busy(through.get(&at("/a"), WAITING, None).await));
        end_pause(&db, "throughway");
        // Reached through the proxy, whatever the source then says: the way is back
        answers(answer(500));
        assert_eq!(through.get(&at("/a"), WAITING, None).await.unwrap().status, 500);
        assert_eq!(stored(&db, "throughway:way_failures").as_deref(), Some("0"));
    });
}

// ---------- the pause between requests ----------

#[test]
fn requests_start_at_least_the_gap_apart_and_each_is_counted_when_it_is_made() {
    rt::run_paused(async {
        let db = set_up();
        transport::set_no_gap(false);
        let source = Upstream::new("gap", ORIGIN, UpstreamOptions::new(vec![(60, 9, 9)], 1500, 60_000, 60_000));
        let started = clock::now_ms();
        let times = Rc::new(RefCell::new(Vec::new()));
        let noted = times.clone();
        transport::stand_in(move |_, _| {
            noted.borrow_mut().push(clock::now_ms() - started);
            async move {
                rt::sleep(400).await;
                Ok(ok())
            }
        });
        let first = rt::Promise::new(source.get(&at("/1"), WAITING, None));
        let second = rt::Promise::new(source.get(&at("/2"), WAITING, None));
        let third = rt::Promise::new(source.get(&at("/3"), WAITING, None));
        rt::advance(400).await;
        assert!(first.is_settled() && !second.is_settled());
        // The second waits out the gap before it is counted
        rt::advance(1099).await;
        assert_eq!((times.borrow().len(), requests(&db, "gap")), (1, 1));
        rt::advance(1).await;
        assert_eq!((times.borrow().len(), requests(&db, "gap")), (2, 2));
        assert!(second.await.is_ok() && third.await.is_ok());
        // The gap is counted from the start of a request, not from its end
        assert_eq!(*times.borrow(), [0, 1500, 3000]);
        // After a longer silence the next one starts at once
        rt::advance(5000).await;
        source.get(&at("/4"), WAITING, None).await.unwrap();
        assert_eq!(times.borrow()[3], 3400 + 5000);
    });
}

#[test]
fn without_the_gap_requests_follow_each_other_at_once() {
    rt::run_paused(async {
        set_up();
        let source = Upstream::new("nogap", ORIGIN, UpstreamOptions::new(vec![(60, 9, 9)], 1500, 60_000, 60_000));
        assert!(transport::no_gap());
        answers(ok());
        let started = clock::now_ms();
        for path in ["/1", "/2", "/3"] {
            source.get(&at(path), WAITING, None).await.unwrap();
        }
        assert_eq!(clock::now_ms(), started);
    });
}

#[test]
fn a_source_that_has_no_budget_left_when_a_requests_turn_comes_is_not_waited_for() {
    rt::run_paused(async {
        let db = set_up();
        transport::set_no_gap(false);
        let source = Upstream::new("turn", ORIGIN, UpstreamOptions::new(vec![(60, 2, 2)], 1500, 60_000, 60_000));
        let calls = answers(ok());
        let started = clock::now_ms();
        let all = futures::future::join_all(["/1", "/2", "/3"].map(|path| source.get(&at(path), WAITING, None))).await;
        // The budget is looked at when the turn comes, and before the gap is waited out: the third hears at once
        assert_eq!(all.iter().map(|res| res.as_ref().map(|res| res.status).map_err(Error::is_source_busy)).collect::<Vec<_>>(), [Ok(200), Ok(200), Err(true)]);
        assert_eq!((calls.get(), requests(&db, "turn")), (2, 2));
        assert_eq!(clock::now_ms() - started, 1500);
    });
}

// ---------- the line ----------

#[test]
fn requests_are_made_in_the_order_they_came_whoever_they_are_for() {
    rt::run_paused(async {
        set_up();
        let source = roomy("order", 60_000, None);
        let (order, open) = gated();
        let all = [
            source.get(&at("/background-1"), BACKGROUND, None),
            source.get(&at("/waiting-1"), WAITING, None),
            source.get(&at("/background-2"), Reading::new(BACKGROUND, None), None),
            source.get(&at("/waiting-2"), Reading::new(WAITING, None), None),
        ];
        open();
        assert!(futures::future::join_all(all).await.iter().all(Result::is_ok));
        // Someone waiting does not jump the line: what is kept for them is a share of the budget
        assert_eq!(*order.borrow(), ["/background-1", "/waiting-1", "/background-2", "/waiting-2"]);
    });
}

#[test]
fn background_work_in_the_line_is_turned_away_at_its_turn_when_its_share_is_used_up_and_those_waiting_behind_it_are_served() {
    rt::run_paused(async {
        set_up();
        let source = Upstream::new("shares", ORIGIN, UpstreamOptions::new(vec![(60, 3, 1)], 0, 60_000, 60_000));
        let asked = serves(|_| ok());
        let all = futures::future::join_all([
            source.get(&at("/background-1"), BACKGROUND, None),
            source.get(&at("/background-2"), BACKGROUND, None),
            source.get(&at("/waiting-1"), WAITING, None),
            source.get(&at("/background-3"), BACKGROUND, None),
            source.get(&at("/waiting-2"), WAITING, None),
            source.get(&at("/waiting-3"), WAITING, None),
        ])
        .await;
        assert_eq!(all.iter().map(Result::is_ok).collect::<Vec<_>>(), [true, false, true, false, true, false]);
        assert!(all.iter().filter_map(|res| res.as_ref().err()).all(Error::is_source_busy));
        assert_eq!(*asked.borrow(), [at("/background-1"), at("/waiting-1"), at("/waiting-2")]);
    });
}

#[test]
fn a_readings_urgency_is_read_when_its_turn_comes_so_one_that_rose_while_it_waited_counts() {
    rt::run_paused(async {
        set_up();
        let source = Upstream::new("rises", ORIGIN, UpstreamOptions::new(vec![(60, 4, 1)], 0, 60_000, 60_000));
        let (order, open) = gated();
        let first = source.get(&at("/first"), BACKGROUND, None);
        // Two readings in the background behind it: the background share is used up by the first
        let stays = Reading::new(BACKGROUND, None);
        let rises = Reading::new(BACKGROUND, None);
        let stayed = source.get(&at("/stays"), stays.clone(), None);
        let rose = source.get(&at("/rises"), rises.clone(), None);
        rt::settle().await;
        assert_eq!(*order.borrow(), ["/first"]);
        // Someone comes to wait for one of them while it is in the line
        rises.set_urgency(WAITING);
        assert_eq!((stays.urgency(), rises.urgency(), Asker::from(rises.clone()).urgency()), (BACKGROUND, WAITING, WAITING));
        open();
        let (first, stayed, rose) = futures::join!(first, stayed, rose);
        assert!(first.is_ok() && rose.is_ok());
        assert!(busy(stayed));
        assert_eq!(*order.borrow(), ["/first", "/rises"]);
    });
}

#[test]
fn a_request_is_made_whether_or_not_anyone_waits_for_its_answer() {
    rt::run_paused(async {
        let db = set_up();
        let source = roomy("unawaited", 60_000, None);
        let calls = answers(ok());
        drop(source.get(&at("/a"), BACKGROUND, None));
        assert_eq!(calls.get(), 0);
        rt::settle().await;
        assert_eq!((calls.get(), requests(&db, "unawaited")), (1, 1));
        // ...and the line goes on behind it
        source.get(&at("/b"), WAITING, None).await.unwrap();
        assert_eq!(calls.get(), 2);
    });
}

#[test]
fn a_request_takes_its_place_when_it_is_asked_for_not_when_its_answer_is_waited_for() {
    rt::run_paused(async {
        set_up();
        let source = roomy("places", 60_000, None);
        let asked = serves(|_| ok());
        let first = source.get(&at("/first"), WAITING, None);
        let second = source.get(&at("/second"), WAITING, None);
        // Waited for the other way round
        second.await.unwrap();
        first.await.unwrap();
        assert_eq!(*asked.borrow(), [at("/first"), at("/second")]);
        // A page takes its first request's place at once as well
        let page = source.page(&at("/page"), WAITING, |_| true, None);
        let after = source.get(&at("/after"), WAITING, None);
        after.await.unwrap();
        page.await.unwrap();
        assert_eq!(asked.borrow()[2..], [at("/page"), at("/after")]);
    });
}

#[test]
fn whoever_waited_for_an_answer_goes_on_before_the_next_request_starts() {
    rt::run_paused(async {
        set_up();
        let source = roomy("handover", 60_000, None);
        let log = Rc::new(RefCell::new(Vec::new()));
        let noted = log.clone();
        transport::stand_in(move |url, _| {
            noted.borrow_mut().push(format!("asked {}", &url[ORIGIN.len()..]));
            async move { Ok(ok()) }
        });
        let first = source.get(&at("/first"), WAITING, None);
        let second = source.get(&at("/second"), WAITING, None);
        let (heard, asker) = (log.clone(), source.clone());
        let waiter = rt::Promise::new(async move {
            first.await.unwrap();
            heard.borrow_mut().push("heard /first".to_owned());
            // What it asks for now is behind what was in the line already
            asker.get(&at("/third"), WAITING, None).await.unwrap();
        });
        second.await.unwrap();
        waiter.await;
        assert_eq!(*log.borrow(), ["asked /first", "heard /first", "asked /second", "asked /third"]);
    });
}

#[test]
fn a_failed_request_fails_alone_it_is_counted_and_the_line_goes_on() {
    rt::run_paused(async {
        let db = set_up();
        let source = roomy("failing", 60_000, None);
        transport::stand_in(|url, _| async move { if url.ends_with("/broken") { Err(Error::new("request failed: exit unknown")) } else { Ok(ok()) } });
        let all = futures::future::join_all(["/a", "/broken", "/b"].map(|path| source.get(&at(path), WAITING, None))).await;
        assert_eq!(all.iter().map(Result::is_ok).collect::<Vec<_>>(), [true, false, true]);
        let err = all[1].as_ref().unwrap_err();
        assert_eq!((err.kind, err.to_string().as_str()), (ErrorKind::Other, "request failed: exit unknown"));
        // It was made: it counts against the budget, and nothing rests
        assert_eq!(requests(&db, "failing"), 3);
        assert!(!source.paused().unwrap());
        assert_eq!(stored(&db, "failing:paused_until"), None);
    });
}

// ---------- held places ----------

#[test]
fn a_place_is_given_up_once_and_one_that_was_used_cannot_be_given_up() {
    rt::run_paused(async {
        set_up();
        let source = roomy("giving", 60_000, None);
        let asked = serves(|_| ok());
        let place = source.hold();
        let other = source.hold();
        assert_eq!((place.at(), other.at()), (0, 1));
        assert_eq!(format!("{place:?}"), "Place { at: 0 }");
        let used = source.get(&at("/used"), Reading::new(WAITING, Some(place.clone())), None);
        // Used: giving it up changes nothing, the request is made in its place
        source.release(&place);
        source.release(&other);
        source.release(&other);
        used.await.unwrap();
        source.release(&place);
        source.get(&at("/next"), WAITING, None).await.unwrap();
        assert_eq!(*asked.borrow(), [at("/used"), at("/next")]);
        // A place that was used is used up: a request made with it again goes to the end of the line
        let later = source.hold();
        let again = source.get(&at("/again"), Reading::new(WAITING, Some(place)), None);
        let held = source.get(&at("/held"), Reading::new(WAITING, Some(later)), None);
        let (again, held) = futures::join!(again, held);
        assert!(again.is_ok() && held.is_ok());
        assert_eq!(asked.borrow()[2..], [at("/held"), at("/again")]);
    });
}

#[test]
fn places_are_used_in_the_order_they_were_held_whatever_order_their_requests_come_in() {
    rt::run_paused(async {
        set_up();
        let source = roomy("held", 60_000, None);
        let (order, open) = gated();
        let first = source.hold();
        let between = source.get(&at("/between"), WAITING, None);
        let second = source.hold();
        let last = source.get(&at("/last"), BACKGROUND, None);
        // The requests come later, the second place's first
        rt::advance(3_000).await;
        assert!(order.borrow().is_empty());
        let for_second = source.get(&at("/second"), Reading::new(BACKGROUND, Some(second)), None);
        rt::advance(3_000).await;
        assert!(order.borrow().is_empty());
        let for_first = source.get(&at("/first"), Reading::new(WAITING, Some(first)), None);
        open();
        let all = futures::future::join_all([between, last, for_second, for_first]).await;
        assert!(all.iter().all(Result::is_ok));
        assert_eq!(*order.borrow(), ["/first", "/between", "/second", "/last"]);
    });
}

#[test]
fn a_place_that_is_used_in_time_is_not_passed_and_the_ten_seconds_count_from_when_the_line_came_to_it() {
    rt::run_paused(async {
        set_up();
        logger::capture();
        let source = roomy("intime", 60_000, None);
        let asked = serves(|_| ok());
        // Held while nothing else is asked: nobody waits at it, so nothing runs out
        let place = source.hold();
        rt::advance(60_000).await;
        // The line comes to it now
        let later = rt::Promise::new(source.get(&at("/later"), WAITING, None));
        rt::advance(9_999).await;
        assert!(!later.is_settled());
        let held = source.get(&at("/held"), Reading::new(WAITING, Some(place)), None);
        held.await.unwrap();
        later.await.unwrap();
        assert_eq!(*asked.borrow(), [at("/held"), at("/later")]);
        rt::advance(60_000).await;
        assert!(logger::captured().is_empty());
        // Given up in time, likewise
        let place = source.hold();
        let later = rt::Promise::new(source.get(&at("/later-2"), WAITING, None));
        rt::advance(5_000).await;
        source.release(&place);
        later.await.unwrap();
        rt::advance(60_000).await;
        assert!(logger::captured().is_empty());
    });
}

#[test]
fn a_place_that_ran_out_is_no_place_any_more() {
    rt::run_paused(async {
        set_up();
        logger::capture();
        let source = roomy("ranout", 60_000, None);
        let asked = serves(|_| ok());
        let place = source.hold();
        let later = rt::Promise::new(source.get(&at("/later"), WAITING, None));
        rt::advance(10_000).await;
        assert!(later.is_settled());
        assert_eq!(logger::captured_at(Level::Warn).len(), 1);
        let front = source.get(&at("/front"), WAITING, None);
        let late = source.get(&at("/late"), Reading::new(WAITING, Some(place)), None);
        let (front, late) = futures::join!(front, late);
        assert!(front.is_ok() && late.is_ok());
        assert_eq!(*asked.borrow(), [at("/later"), at("/front"), at("/late")]);
    });
}

#[test]
fn a_place_in_another_sources_line_is_none_in_this_one() {
    rt::run_paused(async {
        set_up();
        let (here, there) = (roomy("here", 60_000, None), roomy("there", 60_000, None));
        let asked = serves(|_| ok());
        let elsewhere = there.hold();
        let own = here.hold();
        let behind = here.get(&at("/behind"), WAITING, None);
        // With the other source's place it goes to the end of this one's line, and the other line still waits at the place
        let reading = Reading::new(WAITING, Some(elsewhere.clone()));
        let wrong = here.get(&at("/wrong"), reading.clone(), None);
        assert!(reading.place().is_none());
        let there_waits = rt::Promise::new(there.get(&at("/there"), WAITING, None));
        here.release(&own);
        let (behind, wrong) = futures::join!(behind, wrong);
        assert!(behind.is_ok() && wrong.is_ok());
        assert_eq!(*asked.borrow(), [at("/behind"), at("/wrong")]);
        assert!(!there_waits.is_settled());
        there.release(&elsewhere);
        there_waits.await.unwrap();
    });
}

#[test]
fn a_reading_carries_a_place_until_a_request_takes_it() {
    rt::run_paused(async {
        set_up();
        let source = roomy("carried", 60_000, None);
        answers(ok());
        let reading = Reading::new(BACKGROUND, None);
        assert!(reading.place().is_none());
        assert_eq!(reading.urgency(), BACKGROUND);
        let place = source.hold();
        reading.set_place(Some(place.clone()));
        assert_eq!(reading.place().map(|place| place.at()), Some(place.at()));
        let page = source.page(&at("/a"), reading.clone(), |_| true, None);
        assert!(reading.place().is_none());
        page.await.unwrap();
        reading.set_place(Some(source.hold()));
        reading.set_place(None);
        assert!(reading.place().is_none());
    });
}

// ---------- a locked database ----------

/// The database as a file, another connection to it, and no long wait for a lock.
fn file_database() -> (tempfile::TempDir, Rc<Db>, rusqlite::Connection) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("fragscrape.db");
    let db = database::initialize(path.to_str().unwrap()).unwrap();
    catalog::init_catalog().unwrap();
    transport::set_no_gap(true);
    db.conn().busy_timeout(std::time::Duration::from_millis(1)).unwrap();
    let other = rusqlite::Connection::open(&path).unwrap();
    (dir, db, other)
}

#[test]
fn a_database_another_connection_holds_is_told_as_such_by_everything_that_writes_and_the_write_goes_through_once_it_is_free() {
    rt::run(async {
        let (_dir, db, other) = file_database();
        let pace = Pace::new("locked", vec![(60, 2, 1)]);
        pace.spend().unwrap();
        other.execute_batch("BEGIN IMMEDIATE").unwrap();
        // What only reads still answers
        assert!(pace.budget_left(WAITING).unwrap());
        assert!(!pace.budget_left(BACKGROUND).unwrap());
        assert!(!pace.paused().unwrap());
        assert_eq!(pace.paused_for().unwrap(), 0);
        assert!(pace.free_in(BACKGROUND).unwrap() > 0);
        pace.over("refusals").unwrap();
        // What writes says that the database is held, which is no failure of its own
        let err = pace.spend().unwrap_err();
        assert!(err.is_database_busy() && !err.is_source_busy(), "{err}");
        assert!(pace.rest("refusals", 1000, 5000).unwrap_err().is_database_busy());
        other.execute_batch("ROLLBACK").unwrap();
        // The lock gone, the same writes go through, and nothing was half written meanwhile
        assert_eq!(requests(&db, "locked"), 1);
        assert_eq!(stored(&db, "locked:refusals"), None);
        pace.spend().unwrap();
        assert_eq!(pace.rest("refusals", 1000, 5000).unwrap(), 1000);
        assert!(!pace.budget_left(WAITING).unwrap());
    });
}

#[test]
fn a_request_whose_turn_comes_while_the_database_is_held_fails_as_not_now_for_the_database_and_is_not_sent() {
    rt::run(async {
        let (_dir, db, other) = file_database();
        let source = roomy("heldturn", 60_000, None);
        let calls = answers(ok());
        other.execute_batch("BEGIN IMMEDIATE").unwrap();
        let err = source.get(&at("/a"), WAITING, None).await.unwrap_err();
        assert!(err.is_database_busy() && !err.is_source_busy(), "{err}");
        assert_eq!(calls.get(), 0);
        // The line is not stuck on it
        let second = source.get(&at("/b"), BACKGROUND, None).await.unwrap_err();
        assert!(second.is_database_busy());
        other.execute_batch("ROLLBACK").unwrap();
        source.get(&at("/c"), WAITING, None).await.unwrap();
        assert_eq!((calls.get(), requests(&db, "heldturn")), (1, 1));
    });
}

#[test]
fn a_refusal_that_cannot_be_written_down_fails_as_the_databases_not_as_the_sources() {
    rt::run(async {
        let (_dir, db, other) = file_database();
        let other = Rc::new(other);
        let source = roomy("heldrest", 60_000, Some("http://10.0.0.9:8888"));
        // The database is taken while the request is under way
        let holder = other.clone();
        transport::stand_in(move |url, _| {
            holder.execute_batch("BEGIN IMMEDIATE").unwrap();
            async move {
                match url.rsplit('/').next() {
                    Some("refused") => Ok(answer(403)),
                    Some("way") => Err(Error::way("request failed: the way")),
                    _ => Ok(ok()),
                }
            }
        });
        for path in ["/refused", "/way"] {
            let err = source.get(&at(path), WAITING, None).await.unwrap_err();
            assert!(err.is_database_busy() && !err.is_source_busy(), "{path}: {err}");
            other.execute_batch("ROLLBACK").unwrap();
        }
        assert!(!source.paused().unwrap());
        assert_eq!((stored(&db, "heldrest:refusals"), stored(&db, "heldrest:way_failures")), (None, None));
        // A page that came needs nothing written down: it is handed on all the same
        assert_eq!(source.get(&at("/fine"), WAITING, None).await.unwrap(), ok());
        other.execute_batch("ROLLBACK").unwrap();
        assert_eq!(requests(&db, "heldrest"), 3);
        // ...unless there is a count to end: that the way is back cannot be written
        store(&db, "heldrest:way_failures", "2");
        assert!(source.get(&at("/fine"), WAITING, None).await.unwrap_err().is_database_busy());
        other.execute_batch("ROLLBACK").unwrap();
        assert_eq!(stored(&db, "heldrest:way_failures").as_deref(), Some("2"));
        store(&db, "heldrest:way_failures", "0");
        store(&db, "heldrest:refusals", "2");
        assert!(source.get(&at("/fine"), WAITING, None).await.unwrap_err().is_database_busy());
        other.execute_batch("ROLLBACK").unwrap();
        assert_eq!(stored(&db, "heldrest:refusals").as_deref(), Some("2"));
    });
}

#[test]
fn a_failure_of_the_database_that_is_no_lock_is_a_failure_of_its_own_and_not_one_to_wait_out() {
    rt::run_paused(async {
        let db = set_up();
        let source = roomy("broken", 60_000, None);
        let calls = answers(ok());
        db.exec("DROP TABLE upstream_requests").unwrap();
        let err = source.spend().unwrap_err();
        assert_eq!(err.kind, ErrorKind::Database);
        assert!(!err.is_database_busy() && !err.is_source_busy(), "{err}");
        // A request fails with it before anything is sent, alone: the line goes on to the next
        let all = futures::future::join_all(["/a", "/b"].map(|path| source.get(&at(path), WAITING, None))).await;
        assert_eq!(all.iter().map(|res| res.as_ref().map_err(|err| err.kind).map(|res| res.status)).collect::<Vec<_>>(), [Err(ErrorKind::Database); 2]);
        assert_eq!(calls.get(), 0);
        // What is stored of rests is still read and written
        assert_eq!(source.rest("refusals", 1000, 5000).unwrap(), 1000);
        assert!(source.paused().unwrap());
    });
}

// ---------- a page and its redirect ----------

#[test]
fn a_page_follows_its_one_redirect_as_the_typescript_does() {
    rt::run_paused(async {
        let db = set_up();
        let cases = golden(include_str!("../../tests/golden/upstream/page.json"));
        assert!(cases.len() >= 600);
        let mut refused = 0;
        for (n, case) in cases.iter().enumerate() {
            let (input, output) = (&case["input"], &case["output"]);
            db.exec("DELETE FROM upstream_requests; DELETE FROM upstream_state").unwrap();
            let source = Upstream::new("pages", input["origin"].as_str().unwrap(), UpstreamOptions::new(Vec::new(), 0, 60_000, 60_000).refused(|_| false));
            let asked = Rc::new(RefCell::new(Vec::new()));
            let (seen, first, second) = (asked.clone(), input["first"].clone(), input["second"].clone());
            transport::stand_in(move |url, _| {
                seen.borrow_mut().push(Value::from(url));
                let res = if seen.borrow().len() == 1 { &first } else { &second };
                let res = PageResponse {
                    status: u16::try_from(res["status"].as_u64().unwrap()).unwrap(),
                    body: res["body"].as_str().unwrap_or_default().to_owned(),
                    redirect: res["redirect"].as_str().unwrap_or_default().to_owned(),
                };
                async move { Ok(res) }
            });
            let followed = Rc::new(RefCell::new(Vec::new()));
            let (noted, follow) = (followed.clone(), input["follow"].as_bool().unwrap());
            let page = source
                .page(
                    input["url"].as_str().unwrap(),
                    WAITING,
                    move |next| {
                        noted.borrow_mut().push(Value::from(next.as_str()));
                        follow
                    },
                    None,
                )
                .await;
            let said = match page {
                Ok(page) => serde_json::json!({
                    "page": { "status": page.status, "body": page.body, "redirect": page.redirect, "url": page.url },
                    "asked": *asked.borrow(), "followed": *followed.borrow(),
                }),
                Err(err) => serde_json::json!({ "error": err.to_string(), "asked": *asked.borrow(), "followed": *followed.borrow() }),
            };
            // An address that is the source's by the URL standard and that curl may read as
            // another host's (a user name before the host, a backslash, a blank) was asked for
            // by the TypeScript. Here it is refused before anything is sent
            let theirs: Vec<&str> = output["asked"].as_array().unwrap().iter().map(|url| url.as_str().unwrap()).collect();
            let origin = input["origin"].as_str().unwrap();
            let expected = match theirs.iter().position(|url| !plainly_at(url, origin)) {
                Some(at) => {
                    refused += 1;
                    let followed = if at == 0 { serde_json::json!([]) } else { output["followed"].clone() };
                    serde_json::json!({ "error": "request outside the source", "asked": theirs[..at], "followed": followed })
                }
                None => output.clone(),
            };
            assert_eq!(said, expected, "case {n}: {input}");
        }
        assert_eq!(refused, REFUSED_FOR_HOW_THEY_ARE_WRITTEN, "of {} cases", cases.len());
    });
}

/// How many requests of the golden cases are to addresses that are refused here for how
/// they are written, and asked for by the TypeScript.
const REFUSED_FOR_HOW_THEY_ARE_WRITTEN: usize = 8;

#[test]
fn an_address_is_the_sources_only_when_curl_reads_it_as_the_check_does() {
    let origin = "https://source.example";
    for plain in [
        "https://source.example",
        "https://source.example/",
        "https://source.example/a/b.html?q=l'artisan%20x&y=1#top",
        "https://source.example?x",
        "HTTPS://Source.Example/x",
        // A blank after the host moves nothing: curl refuses it, or asks for it as written
        "https://source.example/a b",
    ] {
        assert!(plainly_at(plain, origin), "{plain}");
        assert_eq!(origin_of(plain).unwrap(), origin, "{plain}");
    }
    // Each of these is the source's by the URL standard (`origin_of`), and not to every reader
    for odd in [
        "https://source.example\\@127.0.0.1:1/x",
        "https://source.example\\.other.example/",
        "https://user:pw@source.example/x",
        "https://source.example:443/x",
        "https://source.example/a\tb",
        "https:\\\\source.example/x",
        "https:source.example/x",
        " https://source.example/x",
    ] {
        assert_eq!(origin_of(odd).unwrap(), origin, "{odd}");
        assert!(!plainly_at(odd, origin), "{odd}");
    }
    // And what is another host's to everyone stays that
    for other in [
        "https://source.example.other.example/",
        "https://source.example@other.example/",
        "https://other.example/https://source.example/",
        "https://source.exampl",
    ] {
        assert!(!plainly_at(other, origin), "{other}");
    }
    // A request for one is not sent
    rt::run_paused(async {
        let _db = set_up();
        let calls = answers(ok());
        let source = Upstream::new("plain", origin, UpstreamOptions::new(Vec::new(), 0, 60_000, 60_000));
        let refused = source.get("https://source.example\\@127.0.0.1:1/x", WAITING, None).await.unwrap_err();
        assert_eq!(refused.to_string(), "request outside the source");
        assert_eq!(calls.get(), 0);
    });
}

#[test]
fn both_requests_of_a_redirected_page_are_the_askers_own_each_in_its_turn_and_each_counted() {
    rt::run_paused(async {
        let db = set_up();
        let source = Upstream::new("twice", ORIGIN, UpstreamOptions::new(vec![(60, 9, 9)], 0, 60_000, 60_000));
        let requests_seen = Rc::new(RefCell::new(Vec::new()));
        let noted = requests_seen.clone();
        transport::stand_in(move |url, request| {
            noted.borrow_mut().push((url[ORIGIN.len()..].to_owned(), request));
            async move { Ok(if url.ends_with("/old") { PageResponse { status: 301, body: String::new(), redirect: "/new".to_owned() } } else { ok() }) }
        });
        let request = PageRequest::new().max_bytes(48 * MB).header("X-Key", "k");
        let place = source.hold();
        let reading = Reading::new(BACKGROUND, Some(place));
        // Behind the place that is held for the reading; the reading's second request is behind this in turn
        let between = source.get(&at("/between"), WAITING, None);
        let page = source.page(&at("/old"), reading.clone(), |next| next.path() == "/new", Some(request.clone()));
        let (page, between) = futures::join!(page, between);
        let page = page.unwrap();
        assert!(between.is_ok());
        assert_eq!(page, Page { status: 200, body: "page".to_owned(), redirect: String::new(), url: at("/new") });
        assert_eq!(
            *requests_seen.borrow(),
            [("/old".to_owned(), request.clone()), ("/between".to_owned(), PageRequest::default()), ("/new".to_owned(), request)]
        );
        assert_eq!(requests(&db, "twice"), 3);
    });
}

#[test]
fn a_redirected_page_whose_second_request_cannot_be_made_fails_as_that_request_does() {
    rt::run_paused(async {
        set_up();
        // Room for one request in the background: the redirect's target is one too many
        let source = Upstream::new("short", ORIGIN, UpstreamOptions::new(vec![(60, 5, 1)], 0, 60_000, 60_000));
        let asked = serves(|path| if path == "/old" { PageResponse { status: 302, body: String::new(), redirect: "/new".to_owned() } } else { ok() });
        assert!(busy(source.page(&at("/old"), BACKGROUND, |_| true, None).await));
        assert_eq!(*asked.borrow(), [at("/old")]);
        // Someone waiting has the room
        assert_eq!(source.page(&at("/old"), WAITING, |_| true, None).await.unwrap().url, at("/new"));
        // A reading that came to be waited for between its two requests has it too
        let rising = Reading::new(BACKGROUND, None);
        let source = Upstream::new("rising", ORIGIN, UpstreamOptions::new(vec![(60, 5, 1)], 0, 60_000, 60_000));
        let reading = rising.clone();
        transport::stand_in(move |url, _| {
            let reading = reading.clone();
            async move {
                if url.ends_with("/old") {
                    reading.set_urgency(WAITING);
                    Ok(PageResponse { status: 302, body: String::new(), redirect: "/new".to_owned() })
                } else {
                    Ok(ok())
                }
            }
        });
        assert_eq!(source.page(&at("/old"), rising, |_| true, None).await.unwrap().status, 200);
    });
}

#[test]
fn the_origin_of_an_address_is_what_a_source_is_made_with() {
    for (url, origin) in [
        ("https://www.source.example/Perfumes/Creed?x=1#y", "https://www.source.example"),
        ("https://source.example:443/", "https://source.example"),
        ("https://source.example:8443/a", "https://source.example:8443"),
        ("HTTP://Source.Example:80", "http://source.example"),
        ("https://user:pw@source.example/a", "https://source.example"),
        ("https://münchen.example/", "https://xn--mnchen-3ya.example"),
        ("mailto:someone@source.example", "null"),
        ("file:///etc/passwd", "null"),
    ] {
        assert_eq!(origin_of(url).unwrap(), origin, "{url}");
    }
    assert_eq!(origin_of("source.example").unwrap_err().to_string(), "Invalid URL");
    assert_eq!(origin_of("").unwrap_err().to_string(), "Invalid URL");
}

// ---------- curl: a page request ----------

/// The word this request's curl was told to start its last line with
fn mark_of(args: &[String]) -> String {
    arg_after(args, "--write-out")[1..].split(' ').next().unwrap().to_owned()
}

fn arg_after<'a>(args: &'a [String], name: &str) -> &'a str {
    &args[args.iter().position(|arg| arg == name).unwrap_or_else(|| panic!("no {name} in {args:?}")) + 1]
}

fn has(args: &[String], arg: &str) -> bool {
    args.iter().any(|existing| existing == arg)
}

/// What curl wrote: the page, then (when it got that far) its own last line, which starts with the request's mark
fn written_out(args: &[String], page: &str, last: Option<&str>) -> String {
    match last {
        None => page.to_owned(),
        Some(last) => format!("{page}\n{} {last}", mark_of(args)),
    }
}

/// From now on curl ends as `exit` says, having written `page`, its last line (`None`: it
/// wrote none) and `stderr`. What it was started with, each time.
fn curl_ends(exit: Exit, page: &'static str, last: Option<&'static str>, stderr: &'static str) -> Rc<RefCell<Vec<CurlStart>>> {
    let starts = Rc::new(RefCell::new(Vec::new()));
    let seen = starts.clone();
    curl_stand_in(move |start| {
        let stdout = written_out(&start.args, page, last);
        seen.borrow_mut().push(start);
        let exit = exit.clone();
        async move { CurlEnd { exit, stdout, stderr: stderr.to_owned() } }
    });
    starts
}

/// curl ending well: the page, and its last line
fn answered(page: &'static str, last: Option<&'static str>) -> Rc<RefCell<Vec<CurlStart>>> {
    curl_ends(Exit::Code(0), page, last, "")
}

/// curl ending with an error: its exit code (`None`: it was stopped), what it still wrote out, and its message
fn failed(code: Option<i32>, page: &'static str, last: Option<&'static str>, stderr: &'static str) -> Rc<RefCell<Vec<CurlStart>>> {
    curl_ends(code.map_or(Exit::Stopped, Exit::Code), page, last, stderr)
}

fn via() -> PageRequest {
    PageRequest::new().proxy("http://100.64.0.9:13128")
}

const A: &str = "https://source.example/a";

#[test]
fn a_page_request_is_one_curl_https_only_without_redirects_followed_and_reads_status_and_body() {
    rt::run(async {
        let starts = answered("<html>page</html>", Some("200 000 "));
        assert_eq!(
            transport::get(A, PageRequest::default()).await.unwrap(),
            PageResponse { status: 200, body: "<html>page</html>".to_owned(), redirect: String::new() }
        );
        let CurlStart { command, args, .. } = starts.borrow()[0].clone();
        assert_eq!(command, "curl");
        assert!(has(&args, "--disable") && has(&args, "--globoff"));
        assert_eq!(arg_after(&args, "--proto"), "=https");
        assert!(!has(&args, "--location") && !has(&args, "-L"));
        assert_eq!(args.last().map(String::as_str), Some(A));
        assert!(!has(&args, "--proxy"));
        assert_eq!(starts.borrow().len(), 1);
    });
}

#[test]
fn a_page_request_goes_through_the_proxy_it_is_given_and_through_none_otherwise() {
    rt::run(async {
        let starts = answered("page", Some("200 200 "));
        transport::get(A, via()).await.unwrap();
        let args = starts.borrow()[0].args.clone();
        assert_eq!(arg_after(&args, "--proxy"), "http://100.64.0.9:13128");
        // The proxy only carries the connection: the page is still asked for over https, by this curl
        assert_eq!(arg_after(&args, "--proto"), "=https");
        assert_eq!(args.last().map(String::as_str), Some(A));
    });
}

#[test]
fn a_page_request_gives_up_reaching_the_other_end_after_ten_seconds_or_sooner_when_the_whole_request_has_less() {
    rt::run(async {
        let starts = answered("page", Some("200 200 "));
        transport::get(A, PageRequest::default()).await.unwrap();
        let usual = starts.borrow()[0].clone();
        assert_eq!(arg_after(&usual.args, "--connect-timeout"), "10");
        assert_eq!(arg_after(&usual.args, "--max-time"), "25");
        transport::get(A, PageRequest::new().timeout_seconds(4)).await.unwrap();
        let short = starts.borrow()[1].clone();
        assert_eq!(arg_after(&short.args, "--connect-timeout"), "4");
        assert_eq!(arg_after(&short.args, "--max-time"), "4");
        // The process itself is given five seconds more than curl gives the request
        assert_eq!((usual.timeout_ms, short.timeout_ms), (30_000, 9_000));
    });
}

#[test]
fn a_page_request_hands_on_a_redirects_target_instead_of_following_it_and_says_why_curl_failed() {
    rt::run(async {
        answered("", Some("301 000 https://source.example/b"));
        assert_eq!(
            transport::get(A, PageRequest::default()).await.unwrap(),
            PageResponse { status: 301, body: String::new(), redirect: "https://source.example/b".to_owned() }
        );
        failed(Some(7), "", Some("000 000 "), "curl: (7) Failed to connect to source.example port 443");
        let err = transport::get(A, PageRequest::default()).await.unwrap_err();
        assert!(err.to_string().contains("curl: (7) Failed to connect"));
        assert_eq!(err.to_string(), "request failed: curl: (7) Failed to connect to source.example port 443");
    });
}

#[test]
fn through_a_proxy_a_failure_before_the_source_is_reached_is_the_ways_told_by_the_proxys_answer_to_connect_and_not_by_curls_words() {
    rt::run(async {
        // As curl 8.14 reports each (2 December 2026): the proxy closed, not found, silent, resetting, refusing
        for (code, last, message) in [
            (7, "000 000 ", "curl: (7) Failed to connect to 100.64.0.9 port 13128 after 0 ms: Could not connect to server"),
            (5, "000 000 ", "curl: (5) Could not resolve proxy: no-such-proxy.invalid"),
            (28, "000 000 ", "curl: (28) Connection timed out after 3002 milliseconds"),
            (56, "000 000 ", "curl: (56) Recv failure: Connection reset by peer"),
            (56, "000 403 ", "curl: (56) CONNECT tunnel failed, response 403"),
        ] {
            failed(Some(code), "", Some(last), message);
            let error = transport::get(A, via()).await.unwrap_err();
            assert!(error.is(ErrorKind::Way), "{message}");
            assert!(error.to_string().contains(&message[..40]));
            assert_eq!(error.to_string(), format!("request failed: {message}"));
        }
        // The connection to the source stood (the proxy answered 200): the same words are now the page's failure
        for (code, message) in [
            (35, "curl: (35) Recv failure: Connection reset by peer"),
            (28, "curl: (28) Connection timed out after 3003 milliseconds"),
            (63, "curl: (63) Exceeded the maximum allowed file size"),
        ] {
            failed(Some(code), "", Some("000 200 "), message);
            let error = transport::get(A, via()).await.unwrap_err();
            assert!(!error.is(ErrorKind::Way), "{message}");
            assert!(error.to_string().contains(&message[..30]));
        }
        // Without a proxy there is no way to fail but the request's own; and when curl said nothing at all, nothing is concluded
        failed(Some(7), "", Some("000 000 "), "curl: (7) Failed to connect to source.example port 443");
        assert!(!transport::get(A, PageRequest::default()).await.unwrap_err().is(ErrorKind::Way));
        failed(None, "", None, "");
        let stopped = transport::get(A, via()).await.unwrap_err();
        assert!(!stopped.is(ErrorKind::Way));
        assert_eq!(stopped.to_string(), "request failed: exit unknown");
        // ...nor from a page cut off before curl could write its last line (stopped from outside: too large, or out
        // of time), whatever the piece of the page ends in: only a line with this request's mark is curl's
        for cut_off in [
            "<html>\n  <div class=\"x\">",
            "<html>\n<div>404 000 ",
            "x\n000  ",
            "<html>\n12 000 ",
            "<html>\n000 000 ",
            "page\n200 403 ",
            "page\n0123456789abcdef 000 000 ",
        ] {
            failed(None, cut_off, None, "");
            let error = transport::get(A, via()).await.unwrap_err();
            assert_eq!((error.kind, error.to_string().as_str()), (ErrorKind::Other, "request failed: exit unknown"), "{cut_off}");
        }
    });
}

#[test]
fn a_page_request_takes_a_page_up_to_the_size_the_request_allows_counted_unpacked_and_says_when_one_is_larger() {
    rt::run(async {
        let starts = answered("page", Some("200 000 "));
        transport::get(A, PageRequest::default()).await.unwrap();
        transport::get(A, PageRequest::new().max_bytes(48 * MB)).await.unwrap();
        let (usual, large) = (starts.borrow()[0].clone(), starts.borrow()[1].clone());
        assert_eq!(arg_after(&usual.args, "--max-filesize"), (6 * MB).to_string());
        // curl counts the packed bytes that arrive; the page it writes out is held to the limit by the buffer
        assert!(usual.max_buffer >= 6 * MB && usual.max_buffer < 7 * MB);
        assert_eq!(usual.max_buffer, 6 * MB + 4096);
        assert_eq!(arg_after(&large.args, "--max-filesize"), (48 * MB).to_string());
        assert!(large.max_buffer >= 48 * MB && large.max_buffer < 49 * MB);
        // curl is stopped when the page outgrows the buffer: curl itself says nothing, and the page is cut off
        curl_ends(Exit::TooMuch, "<html>\n<div class=\"card\">", None, "");
        assert_eq!(transport::get(A, PageRequest::new().max_bytes(48 * MB)).await.unwrap_err().to_string(), "request failed: the page is larger than 48 MB");
        assert_eq!(transport::get(A, PageRequest::default()).await.unwrap_err().to_string(), "request failed: the page is larger than 6 MB");
    });
}

#[test]
fn a_page_request_marks_its_last_line_with_a_word_made_for_the_one_request() {
    rt::run(async {
        let starts = answered("page", Some("200 000 "));
        transport::get(A, PageRequest::default()).await.unwrap();
        transport::get(A, PageRequest::default()).await.unwrap();
        let marks: Vec<String> = starts.borrow().iter().map(|start| mark_of(&start.args)).collect();
        for mark in &marks {
            assert!(mark.len() == 16 && mark.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)), "{mark}");
        }
        assert_ne!(marks[0], marks[1]);
        // A page that itself holds a line like curl's, in the middle, is read whole
        answered("<html>\n200 000 \n</html>", Some("200 000 "));
        assert_eq!(transport::get(A, PageRequest::default()).await.unwrap().body, "<html>\n200 000 \n</html>");
    });
}

#[test]
fn a_page_request_is_a_failure_when_curl_ends_well_without_saying_a_status() {
    rt::run(async {
        answered("<html>page</html>", None);
        assert!(transport::get(A, PageRequest::default()).await.unwrap_err().to_string().contains("without a status"));
        answered("<html>page</html>", Some("200"));
        assert_eq!(transport::get(A, PageRequest::default()).await.unwrap_err().to_string(), "request failed: curl ended without a status");
        // A page that ends in what looks like curl's line is not curl's line
        answered("<html>page</html>\n200 000 ", None);
        assert!(transport::get(A, PageRequest::default()).await.unwrap_err().to_string().contains("without a status"));
        // A redirect's target is read whole
        answered("", Some("302 200 https://source.example/b?c=d%20e"));
        assert_eq!(
            transport::get(A, via()).await.unwrap(),
            PageResponse { status: 302, body: String::new(), redirect: "https://source.example/b?c=d%20e".to_owned() }
        );
    });
}

// ---------- curl: beyond the Jest tests ----------

fn pin_mark() {
    random_stand_in(|bytes| {
        for (n, byte) in bytes.iter_mut().enumerate() {
            *byte = u8::from_str_radix(&MARK[n * 2 % 16..n * 2 % 16 + 2], 16).unwrap();
        }
    });
}

fn request_of(input: &Value) -> PageRequest {
    PageRequest {
        headers: input
            .get("headers")
            .map(|headers| headers.as_object().unwrap().iter().map(|(name, value)| (name.clone(), value.as_str().unwrap().to_owned())).collect()),
        body: input.get("body").map(|body| body.as_str().unwrap().to_owned()),
        timeout_seconds: input.get("timeoutSeconds").map(|seconds| seconds.as_u64().unwrap()),
        kept_open: false,
        proxy: input.get("proxy").map(|proxy| proxy.as_str().unwrap().to_owned()),
        max_bytes: input.get("maxBytes").map(|bytes| usize::try_from(bytes.as_u64().unwrap()).unwrap()),
    }
}

#[test]
fn curl_is_started_and_read_as_the_typescript_does() {
    rt::run(async {
        pin_mark();
        let cases = golden(include_str!("../../tests/golden/upstream/curl.json"));
        assert!(cases.len() >= 1500);
        let mut started_checked = 0;
        for (n, case) in cases.iter().enumerate() {
            let (input, output) = (&case["input"], &case["output"]);
            let ended = &input["ended"];
            let exit = match &ended["exit"] {
                Value::Null => Exit::Stopped,
                Value::Number(code) => Exit::Code(i32::try_from(code.as_i64().unwrap()).unwrap()),
                Value::String(name) if name == "ERR_CHILD_PROCESS_STDIO_MAXBUFFER" => Exit::TooMuch,
                Value::String(name) => Exit::NotStarted(name.clone()),
                other => panic!("no exit: {other}"),
            };
            let end = CurlEnd { exit, stdout: ended["stdout"].as_str().unwrap().to_owned(), stderr: ended["stderr"].as_str().unwrap().to_owned() };
            let start = Rc::new(RefCell::new(None));
            let seen = start.clone();
            curl_stand_in(move |start| {
                *seen.borrow_mut() = Some(start);
                let end = end.clone();
                async move { end }
            });
            let said = match transport::get(input["url"].as_str().unwrap(), request_of(&input["request"])).await {
                Ok(res) => serde_json::json!({ "answer": { "status": res.status, "body": res.body, "redirect": res.redirect } }),
                Err(err) => {
                    assert!(matches!(err.kind, ErrorKind::Way | ErrorKind::Other), "case {n}");
                    serde_json::json!({ "error": { "message": err.to_string(), "way": err.is(ErrorKind::Way) } })
                }
            };
            let mut expected = output.clone();
            if let Some(started) = expected.as_object_mut().unwrap().remove("started") {
                let start = start.borrow().clone().unwrap();
                let was = serde_json::json!({ "command": start.command, "args": start.args, "maxBuffer": start.max_buffer, "timeout": start.timeout_ms });
                assert_eq!(was, started, "case {n}: {input}");
                started_checked += 1;
            }
            assert_eq!(said, expected, "case {n}: {input}");
        }
        assert!(started_checked >= 16);
    });
}

#[test]
fn curl_is_started_with_exactly_these_words() {
    rt::run(async {
        pin_mark();
        let starts = answered("page", Some("200 000 "));
        transport::get("https://source.example/a?b=[1-3]", PageRequest::default()).await.unwrap();
        let request = PageRequest::new()
            .header("X-Key", "k")
            .header("Accept", "application/json")
            .body("{\"q\":1}")
            .timeout_seconds(7)
            .proxy("http://p.example:8080")
            .max_bytes(MB);
        transport::get(A, request).await.unwrap();
        let words = |start: &CurlStart| start.args.iter().map(String::as_str).map(str::to_owned).collect::<Vec<_>>();
        assert_eq!(
            words(&starts.borrow()[0]),
            [
                "--disable",
                "--globoff",
                "--silent",
                "--show-error",
                "--compressed",
                "--proto",
                "=https",
                "--max-time",
                "25",
                "--connect-timeout",
                "10",
                "--happy-eyeballs-timeout-ms",
                "2000",
                "--max-filesize",
                "6291456",
                "--user-agent",
                DEFAULT_USER_AGENT,
                "--header",
                "Accept-Language: en-US,en;q=0.9",
                "--header",
                "Accept: text/html,application/xhtml+xml,application/xml;q=0.9,image/webp,*/*;q=0.8",
                "--write-out",
                "\n0123456789abcdef %{http_code} %{http_connect} %{redirect_url}",
                "https://source.example/a?b=[1-3]",
            ]
        );
        assert_eq!(
            words(&starts.borrow()[1])[7..],
            [
                "--max-time",
                "7",
                "--connect-timeout",
                "7",
                "--happy-eyeballs-timeout-ms",
                "2000",
                "--max-filesize",
                "1048576",
                "--user-agent",
                DEFAULT_USER_AGENT,
                "--header",
                "X-Key: k",
                "--header",
                "Accept: application/json",
                "--data-raw",
                "{\"q\":1}",
                "--proxy",
                "http://p.example:8080",
                "--write-out",
                "\n0123456789abcdef %{http_code} %{http_connect} %{redirect_url}",
                A,
            ]
        );
        assert_eq!((starts.borrow()[1].max_buffer, starts.borrow()[1].timeout_ms), (MB + 4096, 12_000));
    });
}

#[test]
fn a_request_built_step_by_step_is_the_request_written_out() {
    let built = PageRequest::new()
        .header("X-Key", "k")
        .header("Accept", "a")
        .header("x-key", "again")
        .body("b")
        .timeout_seconds(3)
        .kept_open()
        .proxy("http://p")
        .max_bytes(9);
    assert_eq!(
        built,
        PageRequest {
            headers: Some(vec![("Accept".to_owned(), "a".to_owned()), ("x-key".to_owned(), "again".to_owned())]),
            body: Some("b".to_owned()),
            timeout_seconds: Some(3),
            kept_open: true,
            proxy: Some("http://p".to_owned()),
            max_bytes: Some(9),
        }
    );
    assert_eq!(PageRequest::new(), PageRequest::default());
    assert_eq!(PageRequest::default().headers, None);
}

#[test]
fn why_curl_failed_is_its_last_word_or_how_it_ended_when_it_said_nothing() {
    rt::run(async {
        for (exit, stderr, message) in [
            (Exit::Code(7), "", "request failed: exit 7"),
            (Exit::Code(2), " \n\t\n", "request failed: exit 2"),
            (Exit::Stopped, "", "request failed: exit unknown"),
            (Exit::NotStarted("ENOENT".to_owned()), "", "request failed: exit ENOENT"),
            (
                Exit::Code(6),
                "Warning: one\ncurl: (6) Could not resolve host: source.example\n",
                "request failed: curl: (6) Could not resolve host: source.example",
            ),
            (Exit::Stopped, "curl: (28) Operation timed out", "request failed: curl: (28) Operation timed out"),
            (Exit::TooMuch, "curl: (23) Failure writing output to destination", "request failed: the page is larger than 6 MB"),
        ] {
            curl_ends(exit.clone(), "", Some("000 000 "), stderr);
            assert_eq!(transport::get(A, PageRequest::default()).await.unwrap_err().to_string(), message, "{exit:?}");
        }
        // What curl says is kept to 160 characters
        let long: &'static str = Box::leak(format!("curl: (63) {}", "é".repeat(300)).into_boxed_str());
        curl_ends(Exit::Code(63), "", None, long);
        let message = transport::get(A, PageRequest::default()).await.unwrap_err().to_string();
        assert_eq!(message, format!("request failed: curl: (63) {}", "é".repeat(149)));
    });
}

#[test]
fn a_page_that_came_without_any_line_break_is_no_page() {
    rt::run(async {
        pin_mark();
        // curl writes a line break before its own line: without one, what came is not its line after a page
        curl_ends(Exit::Code(0), "", None, "");
        assert_eq!(transport::get(A, PageRequest::default()).await.unwrap_err().to_string(), "request failed: curl ended without a status");
        let line: &'static str = "0123456789abcdef 200 000 ";
        curl_ends(Exit::Code(0), line, None, "");
        assert_eq!(transport::get(A, PageRequest::default()).await.unwrap(), PageResponse { status: 200, body: String::new(), redirect: String::new() });
    });
}

#[test]
fn the_mark_is_random_and_a_test_can_pin_it() {
    let first = random_hex(8).unwrap();
    assert_eq!(first.len(), 16);
    assert!(first.bytes().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()));
    assert_ne!(first, random_hex(8).unwrap());
    assert_eq!(random_hex(0).unwrap(), "");
    assert_eq!(random_hex(3).unwrap().len(), 6);
    random_stand_in(|bytes| bytes.copy_from_slice(&[0x00, 0x0f, 0xa0, 0xff][..bytes.len()]));
    assert_eq!(random_hex(4).unwrap(), "000fa0ff");
    assert_eq!(random_hex(2).unwrap(), "000f");
    no_random_stand_in();
    assert_ne!(random_hex(4).unwrap(), "000fa0ff");
}

#[test]
fn a_test_that_starts_curl_for_another_machine_gets_none_and_fails_with_the_address() {
    let outcome = std::panic::catch_unwind(|| {
        rt::run(async {
            // The code under test may take the refusal for a request that failed: the test still fails at its end
            let refusal = transport::get("https://shop.invalid/page", PageRequest::new().proxy("http://way.invalid:8080")).await.unwrap_err();
            assert_eq!(refusal.to_string(), "no network in tests: curl http://way.invalid:8080 https://shop.invalid/page");
        });
    });
    let message = *outcome.unwrap_err().downcast::<String>().unwrap();
    assert_eq!(message, "The test tried to reach the network (curl http://way.invalid:8080 https://shop.invalid/page). Give it a stand-in for that request.");
    // An address on this machine is none elsewhere, whatever else the process is handed
    let start =
        |args: &[&str]| CurlStart { command: "curl".to_owned(), args: args.iter().map(|arg| (*arg).to_owned()).collect(), max_buffer: 0, timeout_ms: 0 };
    assert!(
        addresses_elsewhere(&start(&[
            "--proxy",
            "http://127.0.0.1:8080",
            "--header",
            "Referer: https://shop.invalid/",
            "https://localhost/a",
            "https://[::1]:8443/"
        ]))
        .is_empty()
    );
    assert_eq!(
        addresses_elsewhere(&start(&["HTTPS://Shop.invalid/", "http://127.0.0.1.example/", "ftp://shop.invalid/"])),
        ["HTTPS://Shop.invalid/", "http://127.0.0.1.example/"]
    );
}

#[test]
fn a_stand_in_for_curl_can_be_taken_back() {
    let outcome = std::panic::catch_unwind(|| {
        rt::run(async {
            answered("page", Some("200 000 "));
            assert_eq!(transport::get("https://shop.invalid/page", PageRequest::default()).await.unwrap().body, "page");
            no_curl_stand_in();
            assert!(transport::get("https://shop.invalid/page", PageRequest::default()).await.is_err());
        });
    });
    assert!(outcome.unwrap_err().downcast::<String>().unwrap().contains("curl https://shop.invalid/page"));
}

// ---------- the process itself ----------

fn process(command: &str, args: &[&str], max_buffer: usize, timeout_ms: u64) -> CurlStart {
    CurlStart { command: command.to_owned(), args: args.iter().map(|arg| (*arg).to_owned()).collect(), max_buffer, timeout_ms }
}

#[test]
fn a_process_is_run_to_its_end_and_what_it_wrote_and_how_it_ended_are_told() {
    rt::run(async {
        let ended = run_process(&process("sh", &["-c", "printf 'out\\nput'; printf 'said\\n' >&2; exit 3"], 1000, 10_000)).await;
        assert_eq!(ended, CurlEnd { exit: Exit::Code(3), stdout: "out\nput".to_owned(), stderr: "said\n".to_owned() });
        let ended = run_process(&process("sh", &["-c", "printf 'fine'"], 4, 10_000)).await;
        assert_eq!(ended, CurlEnd { exit: Exit::Code(0), stdout: "fine".to_owned(), stderr: String::new() });
        // No shell is involved in starting it: an argument is one argument, whatever it holds
        let ended = run_process(&process("printf", &["%s|%s", "a b; exit 9", "$HOME `id` 'x'"], 1000, 10_000)).await;
        assert_eq!((ended.exit, ended.stdout.as_str()), (Exit::Code(0), "a b; exit 9|$HOME `id` 'x'"));
        // What is not UTF-8 is read as the mark for that
        let ended = run_process(&process("printf", &["a\\377b"], 1000, 10_000)).await;
        assert_eq!(ended.stdout, "a\u{fffd}b");
    });
}

#[test]
fn a_process_that_writes_more_than_it_may_is_stopped_and_what_fits_is_kept() {
    rt::run(async {
        let started = clock::now_ms();
        let ended = run_process(&process("sh", &["-c", "printf 12345; exec sleep 30"], 4, 60_000)).await;
        assert_eq!(ended, CurlEnd { exit: Exit::TooMuch, stdout: "1234".to_owned(), stderr: String::new() });
        let ended = run_process(&process("sh", &["-c", "printf 12345 >&2; exec sleep 30"], 4, 60_000)).await;
        assert_eq!(ended, CurlEnd { exit: Exit::TooMuch, stdout: String::new(), stderr: "1234".to_owned() });
        // Much more than a buffer of the pipe holds, and exactly as much as it may
        let ended = run_process(&process("sh", &["-c", "head -c 3000000 /dev/zero; exec sleep 30"], 2_999_999, 60_000)).await;
        assert_eq!((ended.exit, ended.stdout.len()), (Exit::TooMuch, 2_999_999));
        let ended = run_process(&process("sh", &["-c", "head -c 3000000 /dev/zero"], 3_000_000, 60_000)).await;
        assert_eq!((ended.exit, ended.stdout.len()), (Exit::Code(0), 3_000_000));
        assert!(clock::now_ms() - started < 20_000, "the processes were not stopped");
    });
}

#[test]
fn a_process_that_does_not_end_in_time_is_stopped_and_one_that_cannot_be_started_says_why() {
    rt::run(async {
        let started = clock::now_ms();
        let ended = run_process(&process("sh", &["-c", "printf begun; exec sleep 30"], 1000, 200)).await;
        assert_eq!((&ended.exit, ended.stderr.as_str()), (&Exit::Stopped, ""));
        // What it wrote until then is kept (on a machine too busy to have let it write, nothing)
        assert!(ended.stdout == "begun" || ended.stdout.is_empty(), "{:?}", ended.stdout);
        assert!(clock::now_ms() - started < 20_000, "the process was not stopped");
        // Stopped from outside (here: by itself), it has no exit code either
        let ended = run_process(&process("sh", &["-c", "kill -9 $$"], 1000, 10_000)).await;
        assert_eq!(ended.exit, Exit::Stopped);
        let ended = run_process(&process("/nowhere/fragscrape-test-curl", &[], 1000, 10_000)).await;
        assert_eq!(ended, CurlEnd { exit: Exit::NotStarted("ENOENT".to_owned()), stdout: String::new(), stderr: String::new() });
    });
}

/// Whether this machine's own curl can be asked: it is there, and nothing in the
/// environment sends its requests through a proxy of the machine's own.
fn curl_is_here() -> bool {
    let through_proxy = ["https_proxy", "HTTPS_PROXY", "all_proxy", "ALL_PROXY"].iter().any(|name| std::env::var_os(name).is_some());
    !through_proxy && std::process::Command::new("curl").arg("--version").output().is_ok_and(|output| output.status.success())
}

/// A proxy on this machine that answers every CONNECT with `answer` and hangs up. Its address.
async fn proxy(answer: &'static str) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    rt::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            rt::spawn(async move {
                let mut head = Vec::new();
                let mut buffer = [0u8; 1024];
                while !head.windows(4).any(|window| window == b"\r\n\r\n") {
                    match socket.read(&mut buffer).await {
                        Ok(count) if count > 0 => head.extend_from_slice(&buffer[..count]),
                        _ => return,
                    }
                }
                assert!(head.starts_with(b"CONNECT 127.0.0.1:"), "{}", String::from_utf8_lossy(&head));
                drop(socket.write_all(answer.as_bytes()).await);
            });
        }
    });
    address
}

/// The address of a port on this machine that nothing listens on.
async fn closed_port() -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    listener.local_addr().unwrap().to_string()
}

#[test]
fn this_machines_curl_takes_the_words_it_is_started_with_and_its_failure_is_read() {
    if !curl_is_here() {
        eprintln!("no curl here: not tried");
        return;
    }
    rt::run(async {
        let nowhere = closed_port().await;
        let request = PageRequest::new().timeout_seconds(5).header("X-Key", "k").body("{\"q\":1}");
        let err = transport::get(&format!("https://{nowhere}/a?b=[1-3]"), request).await.unwrap_err();
        // curl's own word for a connection that was refused: it understood every option
        assert!(err.to_string().starts_with("request failed: curl: (7) "), "{err}");
        assert_eq!(err.kind, ErrorKind::Other);
        // Only https is asked for, whatever the address says
        let err = transport::get(&format!("http://{nowhere}/a"), PageRequest::new().timeout_seconds(5)).await.unwrap_err();
        assert!(err.to_string().starts_with("request failed: curl: (1) "), "{err}");
    });
}

#[test]
fn this_machines_curl_tells_a_way_that_failed_from_a_source_that_did() {
    if !curl_is_here() {
        eprintln!("no curl here: not tried");
        return;
    }
    rt::run(async {
        let source = format!("https://{}/a", closed_port().await);
        // The proxy will not carry the connection
        let refusing = proxy("HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\n\r\n").await;
        let err = transport::get(&source, PageRequest::new().timeout_seconds(5).proxy(refusing)).await.unwrap_err();
        assert!(err.is(ErrorKind::Way), "{err}");
        // (curl's number for this has changed between its versions: 56, then 7)
        assert!(err.to_string().starts_with("request failed: curl: (") && err.to_string().ends_with("CONNECT tunnel failed, response 403"), "{err}");
        // The proxy is not there
        let err = transport::get(&source, PageRequest::new().timeout_seconds(5).proxy(format!("http://{}", closed_port().await))).await.unwrap_err();
        assert!(err.is(ErrorKind::Way), "{err}");
        assert!(err.to_string().starts_with("request failed: curl: (7) "), "{err}");
        // The proxy carried it, and the connection broke after that: the request's own failure
        let carrying = proxy("HTTP/1.1 200 Connection established\r\n\r\n").await;
        let err = transport::get(&source, PageRequest::new().timeout_seconds(5).proxy(carrying)).await.unwrap_err();
        assert!(!err.is(ErrorKind::Way), "{err}");
        assert!(err.to_string().starts_with("request failed: curl: ("), "{err}");
    });
}

// ---------- the kept-open connection ----------

/// From now on the network answers every request with `answer`. The requests it was asked with.
fn network(answer: Result<net::Response>) -> Rc<RefCell<Vec<net::Request>>> {
    let seen = Rc::new(RefCell::new(Vec::new()));
    let noted = seen.clone();
    net::stand_in(move |request| {
        noted.borrow_mut().push(request);
        let answer = answer.clone();
        async move { answer }
    });
    seen
}

const API: &str = "https://index.example/1/indexes/*/queries?x=1";

#[test]
fn a_kept_open_request_is_sent_over_the_kept_connections_without_redirects_followed_and_within_its_limits() {
    rt::run(async {
        let sent = network(Ok(net::Response::new(200, "{\"hits\":[]}")));
        let curls = answered("from curl", Some("200 000 "));
        let res = transport::get(API, PageRequest::new().kept_open()).await.unwrap();
        assert_eq!(res, PageResponse { status: 200, body: "{\"hits\":[]}".to_owned(), redirect: String::new() });
        let request =
            PageRequest::new().kept_open().timeout_seconds(8).max_bytes(1000).header("X-Key", "k").header("user-agent", "its own").body("{\"q\":\"é\"}");
        transport::get(API, request).await.unwrap();
        let sent = sent.borrow();
        assert_eq!(
            sent[0],
            net::Request {
                method: net::Method::Get,
                url: API.to_owned(),
                headers: vec![
                    ("User-Agent".to_owned(), DEFAULT_USER_AGENT.to_owned()),
                    ("Accept-Language".to_owned(), "en-US,en;q=0.9".to_owned()),
                    ("Accept".to_owned(), "text/html,application/xhtml+xml,application/xml;q=0.9,image/webp,*/*;q=0.8".to_owned()),
                ],
                body: None,
                timeout_ms: 25_000,
                follow_redirects: false,
                public_only: false,
                max_bytes: 6 * MB,
            }
        );
        assert_eq!(
            sent[1],
            net::Request {
                method: net::Method::Post,
                url: API.to_owned(),
                headers: vec![("X-Key".to_owned(), "k".to_owned()), ("user-agent".to_owned(), "its own".to_owned())],
                body: Some("{\"q\":\"é\"}".as_bytes().to_vec()),
                timeout_ms: 8_000,
                follow_redirects: false,
                public_only: false,
                max_bytes: 1000,
            }
        );
        // curl was not asked
        assert!(curls.borrow().is_empty());
    });
}

#[test]
fn a_kept_open_request_hands_on_a_redirects_target_and_any_status_as_the_answer() {
    rt::run(async {
        network(Ok(net::Response::new(302, "").with_header("Location", "/elsewhere")));
        assert_eq!(
            transport::get(API, PageRequest::new().kept_open()).await.unwrap(),
            PageResponse { status: 302, body: String::new(), redirect: "/elsewhere".to_owned() }
        );
        network(Ok(net::Response::new(403, b"caf\xc3\xa9 \xff".to_vec())));
        assert_eq!(
            transport::get(API, PageRequest::new().kept_open()).await.unwrap(),
            PageResponse { status: 403, body: "café \u{fffd}".to_owned(), redirect: String::new() }
        );
    });
}

#[test]
fn a_kept_open_request_that_fails_says_request_failed_whatever_went_wrong() {
    rt::run(async {
        for (said, message) in [
            ("timed out after 8 s", "request failed: timed out after 8 s"),
            ("answer too large", "request failed: answer too large"),
            ("request failed: connection reset", "request failed: connection reset"),
            ("", "request failed: "),
        ] {
            let sent = network(Err(Error::new(said)));
            assert_eq!(transport::get(API, PageRequest::new().kept_open()).await.unwrap_err().to_string(), message);
            assert_eq!(sent.borrow().len(), 1);
        }
        // What went wrong is kept to 180 characters, as curl's word is kept short
        network(Err(Error::new("é".repeat(300))));
        let long = transport::get(API, PageRequest::new().kept_open()).await.unwrap_err().to_string();
        assert_eq!(long, format!("request failed: {}", "é".repeat(164)));
        // Not sent at all: only https, and only to an address that is one
        let sent = network(Ok(net::Response::new(200, "")));
        assert_eq!(transport::get("http://index.example/1", PageRequest::new().kept_open()).await.unwrap_err().to_string(), "request failed: not https");
        assert_eq!(transport::get("index.example", PageRequest::new().kept_open()).await.unwrap_err().to_string(), "Invalid URL");
        assert!(sent.borrow().is_empty());
        net::no_stand_in();
    });
}

#[test]
fn a_source_asks_over_the_kept_open_connection_when_the_request_says_so() {
    rt::run_paused(async {
        let db = set_up();
        let source =
            Upstream::new("search", "https://index.example", UpstreamOptions::new(vec![(60, 9, 9)], 0, 60_000, 60_000).refused(|res| res.status == 429));
        let sent = network(Ok(net::Response::new(200, "{}")));
        let curls = answered("from curl", Some("200 000 "));
        let request = PageRequest::new().kept_open().timeout_seconds(4).body("{}");
        assert_eq!(source.get(API, WAITING, Some(request)).await.unwrap().body, "{}");
        assert_eq!((sent.borrow().len(), sent.borrow()[0].timeout_ms, curls.borrow().len()), (1, 4_000, 0));
        assert_eq!(requests(&db, "search"), 1);
        // A failure of the connection is the request's, and nothing rests
        network(Err(Error::new("timed out after 4 s")));
        let err = source.get(API, WAITING, Some(PageRequest::new().kept_open())).await.unwrap_err();
        assert_eq!((err.to_string().as_str(), err.is_source_busy()), ("request failed: timed out after 4 s", false));
        assert!(!source.paused().unwrap());
    });
}

#[test]
fn a_stand_in_for_the_transport_answers_for_curl_and_the_kept_connection_alike_and_can_be_taken_back() {
    rt::run(async {
        let seen = notes_requests(ok());
        assert_eq!(transport::get(A, PageRequest::default()).await.unwrap(), ok());
        assert_eq!(transport::get(API, PageRequest::new().kept_open()).await.unwrap(), ok());
        assert_eq!(*seen.borrow(), [PageRequest::default(), PageRequest::new().kept_open()]);
        transport::no_stand_in();
        answered("from curl", Some("200 000 "));
        assert_eq!(transport::get(A, PageRequest::default()).await.unwrap().body, "from curl");
        assert!(!transport::no_gap());
        transport::set_no_gap(true);
        assert!(transport::no_gap());
        transport::set_no_gap(false);
        assert!(!transport::no_gap());
    });
}

// ---------- found in review: what a panic leaves behind ----------

#[test]
fn a_request_that_panics_fails_alone_whoever_asked_is_told_and_the_line_goes_on() {
    rt::run_paused(async {
        set_up();
        let source = roomy("panicking", 60_000, None);
        transport::stand_in(|url, _| async move {
            rt::sleep(10).await;
            assert!(!url.ends_with("/broken"), "a fault of the code");
            Ok(ok())
        });
        let broken = source.get(&at("/broken"), WAITING, None);
        let behind = source.get(&at("/behind"), WAITING, None);
        // An hour each: nothing else is going on, and no request takes that long
        let broken = rt::timeout(3_600_000, broken).await.map(|answer| answer.is_ok());
        let behind = rt::timeout(3_600_000, behind).await.map(|answer| answer.is_ok());
        assert_eq!((broken, behind), (Some(false), Some(true)));
    });
}
