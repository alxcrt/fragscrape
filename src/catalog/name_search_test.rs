use std::cell::RefCell;
use std::rc::Rc;

use serde::Deserialize;
use serde_json::{Value, json};
use url::Url;

use super::*;
use crate::catalog::index_stage_test::{self as stage, set_up, value};
use crate::catalog::text_cases::{check, read};
use crate::catalog::upstream::{PageResponse, transport};
use crate::config::Config;
use crate::database::Db;
use crate::logger::Level;

const WAITING: Urgency = Urgency::Waiting;
const BACKGROUND: Urgency = Urgency::Background;

// ---------- what the tests are made of ----------

/// A text as base64, with its padding.
fn base64(text: &str) -> String {
    const LETTERS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for group in text.as_bytes().chunks(3) {
        let bits = group.iter().fold(0u32, |bits, byte| bits << 8 | u32::from(*byte)) << (8 * (3 - group.len()));
        for place in 0..4 {
            out.push(if place <= group.len() { char::from(LETTERS[(bits >> (18 - 6 * place) & 63) as usize]) } else { '=' });
        }
    }
    out
}

/// A key as the search page carries one: base64 of some text and its expiry.
fn key_for(until: i64, seed: char) -> String {
    base64(&format!("{}validUntil={until}", seed.to_string().repeat(64)))
}

/// The search page with that key, among other long texts.
fn page_with(key: &str, app: &str) -> String {
    format!(
        "<html><script>\n  let md5 = \"45036c42ccf9bca9e70cc5b98c3efe4b\"; let other = \"{}\";\n  let toAbby = \"{key}\"; window.fragranticaRuntime = {{\"algoliaAppId\":\"{app}\",\"tinyApiKey\":\"7hgk\"}};\n</script></html>",
        base64(&"x".repeat(90))
    )
}

/// The index's answer with these perfumes.
fn answer(hits: Value) -> String {
    json!({ "results": [{ "hits": hits }] }).to_string()
}

/// A perfume as the index answers with one, and as it is read.
fn loren() -> Value {
    json!({ "naslov": "Loren", "dizajner": "Al Ambra", "godina": 2024, "id": 91360, "slug": "Al-Ambra/Loren", "spol": "unisex" })
}

fn loren_hit() -> Hit {
    Hit {
        brand: "Al Ambra".into(),
        name: "Loren".into(),
        year: Some(2024),
        sid: Some(91360),
        slug: Some("Al-Ambra/Loren".into()),
        gender: Some(Gender::Unisex),
    }
}

fn answered(status: u16, body: impl Into<String>) -> Result<PageResponse> {
    Ok(PageResponse { status, body: body.into(), redirect: String::new() })
}

/// The sources of the Jest tests: the search page with a key good for twenty days, an index
/// that answers with one perfume, and every request noted.
struct Sources {
    db: Rc<Db>,
    calls: Rc<RefCell<Vec<(String, PageRequest)>>>,
    page: Rc<RefCell<Result<PageResponse>>>,
    index: Rc<RefCell<Rc<dyn Fn() -> Result<PageResponse>>>>,
}

impl Sources {
    /// From here on the search page is this.
    fn page(&self, body: String) {
        *self.page.borrow_mut() = answered(200, body);
    }

    /// From here on the index answers with this.
    fn index(&self, status: u16, body: impl Into<String>) {
        let body = body.into();
        self.index_does(move || answered(status, body.clone()));
    }

    fn index_does(&self, answer: impl Fn() -> Result<PageResponse> + 'static) {
        *self.index.borrow_mut() = Rc::new(answer);
    }

    fn asked(&self) -> usize {
        self.calls.borrow().len()
    }

    /// The hosts asked, in order (`new URL(c.url).host`).
    fn hosts(&self) -> Vec<String> {
        self.calls.borrow().iter().map(|(url, _)| Url::parse(url).unwrap().host_str().unwrap().to_owned()).collect()
    }

    fn to_index(&self) -> usize {
        self.calls.borrow().iter().filter(|(url, _)| url.contains("algolia.net")).count()
    }

    fn request(&self, at: usize) -> PageRequest {
        self.calls.borrow()[at].1.clone()
    }

    /// The key a request was sent with.
    fn key(&self, at: usize) -> String {
        let headers = self.request(at).headers.unwrap();
        headers.iter().find(|(name, _)| name == "X-Algolia-API-Key").unwrap().1.clone()
    }

    /// The question of a request to the index.
    fn question(&self, at: usize) -> Value {
        serde_json::from_str::<Value>(&self.request(at).body.unwrap()).unwrap()["requests"][0].clone()
    }

    fn forget_calls(&self) {
        self.calls.borrow_mut().clear();
    }
}

const SEARCH_HOST: &str = "www.fragrantica.com";
const INDEX_HOST: &str = "fgvi612dfz-dsn.algolia.net";

/// What every test of `search` starts from (`beforeAll` and `beforeEach` of the Jest tests).
/// Called inside the test's runtime, where the clock stands still.
fn sources() -> Sources {
    let db = set_up();
    let sources = Sources {
        db,
        calls: Rc::default(),
        page: Rc::new(RefCell::new(answered(200, page_with(&key_for(now() + 20 * DAY, 'a'), APP)))),
        index: Rc::new(RefCell::new(Rc::new(|| answered(200, answer(json!([loren()])))))),
    };
    let (calls, page, index) = (sources.calls.clone(), sources.page.clone(), sources.index.clone());
    transport::stand_in(move |url, request| {
        calls.borrow_mut().push((url.clone(), request));
        let res = if url.contains("algolia.net") {
            let answer = index.borrow().clone();
            answer()
        } else {
            page.borrow().clone()
        };
        async move { res }
    });
    sources
}

/// The perfumes a search answers with, as a list.
async fn found(text: &str, urgency: Urgency) -> Option<Vec<Hit>> {
    search(text, urgency).await.map(|hits| hits.to_vec())
}

fn spend(db: &Db, source: &str, count: usize) {
    for _ in 0..count {
        db.run("INSERT INTO upstream_requests (source, at) VALUES (?, ?)", (source, now())).unwrap();
    }
}

// ---------- the Jest tests of tests/catalog/nameSearch.test.ts ----------

// search page

#[test]
fn finds_the_key_by_the_expiry_it_carries_among_other_long_texts() {
    let until = clock::now_seconds() + 5 * DAY;
    assert_eq!(parse_search_page(&page_with(&key_for(until, 'a'), APP)), Some(SearchKey { key: key_for(until, 'a'), until }));
}

#[test]
fn gives_nothing_for_a_page_without_a_key_or_for_another_search_application() {
    assert_eq!(parse_search_page("<html>Perfumes Search</html>"), None);
    assert_eq!(parse_search_page(&page_with(&key_for(clock::now_seconds() + HOUR, 'a'), "OTHERAPP01")), None);
}

// answers

#[test]
fn reads_house_name_year_wearer_and_the_perfume_s_page_and_skips_incomplete_or_broken_ones() {
    let body =
        answer(json!([loren(), { "naslov": "No House" }, { "naslov": 5, "dizajner": "X" }, { "naslov": " Lorena ", "dizajner": "Amzan", "godina": "2025" }]));
    let lorena = Hit { brand: "Amzan".into(), name: "Lorena".into(), year: None, sid: None, slug: None, gender: None };
    assert_eq!(parse_hits(&body), Some(vec![loren_hit(), lorena]));
    // A page address is taken only in the shape the source writes it; a number only as a whole one
    let changed = |changes: Value| {
        let mut hit = loren();
        hit.as_object_mut().unwrap().extend(changes.as_object().unwrap().clone());
        hit
    };
    let odd = answer(json!([
        changed(json!({ "slug": "../../etc/passwd", "id": 12.5, "spol": "robots" })),
        changed(json!({ "slug": "Al-Ambra/Loren?x=1", "id": "91360" }))
    ]));
    assert_eq!(parse_hits(&odd), Some(vec![Hit { sid: None, slug: None, gender: None, ..loren_hit() }, Hit { sid: None, slug: None, ..loren_hit() }]));
    assert_eq!(parse_hits(&answer(json!([null, 7, loren()]))).unwrap().len(), 1);
    assert_eq!(parse_hits(&answer(json!([]))), Some(vec![]));
}

#[test]
fn tells_an_answer_without_perfumes_from_something_that_is_not_an_answer() {
    assert_eq!(parse_hits("<html>error</html>"), None);
    assert_eq!(parse_hits(r#"{"results":[]}"#), None);
    assert_eq!(parse_hits(r#"{"message":"indexName is not valid"}"#), None);
}

// search

#[test]
fn reads_the_key_once_asks_the_index_with_it_and_stores_the_answer() {
    rt::run_paused(async {
        let sources = sources();
        assert_eq!(found("Loren", WAITING).await, Some(vec![loren_hit()]));
        assert_eq!(sources.hosts(), [SEARCH_HOST, INDEX_HOST]);
        assert_eq!(sources.key(1), key_for(now() + 20 * DAY, 'a'));
        let question = sources.question(1);
        assert_eq!(question["indexName"], "fragrantica_perfumes");
        assert_eq!(question["query"], "loren");
        assert_eq!(question["removeWordsIfNoResults"], "allOptional");
        assert_eq!(question["attributesToRetrieve"], json!(["naslov", "dizajner", "godina", "id", "slug", "spol"]));
        // Asked again, in any spelling: no request
        assert_eq!(found("  LOREN ", BACKGROUND).await.unwrap().len(), 1);
        assert_eq!(sources.asked(), 2);
        // Another text: the stored key is used
        found("Oud & Roses EXTRAIT DE PARFUM 60 ml", WAITING).await;
        assert_eq!(sources.hosts()[2..], [INDEX_HOST]);
        // Sizes, the concentration and "&" are not part of what is asked
        assert_eq!(sources.question(2)["query"], "oud roses");
        found("oud and roses", WAITING).await;
        assert_eq!(sources.asked(), 3);
    });
}

#[test]
fn asks_once_more_for_a_text_whose_stored_answer_lacks_the_perfumes_pages_stored_before_they_were_kept() {
    rt::run_paused(async {
        let sources = sources();
        sources.db.run("INSERT INTO name_search (query, hits) VALUES ('oldformat', ?)", [r#"[{"brand":"Al Ambra","name":"Loren","year":2024}]"#]).unwrap();
        assert_eq!(found("oldformat", WAITING).await, Some(vec![loren_hit()]));
        assert_eq!(sources.to_index(), 1);
        assert_eq!(found("oldformat", WAITING).await, Some(vec![loren_hit()]));
        assert_eq!(sources.to_index(), 1);
    });
}

#[test]
fn remembers_that_nothing_was_found_for_a_day() {
    rt::run_paused(async {
        let sources = sources();
        sources.index(200, answer(json!([])));
        assert_eq!(found("zzzzzz", WAITING).await, Some(vec![]));
        assert_eq!(found("zzzzzz", WAITING).await, Some(vec![]));
        assert_eq!(sources.asked(), 2);
        sources.db.exec("UPDATE name_search SET fetched_at = datetime('now', '-2 days')").unwrap();
        found("zzzzzz", WAITING).await;
        assert_eq!(sources.asked(), 3);
    });
}

#[test]
fn replaces_a_key_that_is_about_to_expire() {
    rt::run_paused(async {
        let sources = sources();
        set_state(KEY_UNTIL, now() + HOUR).unwrap();
        sources.db.exec("INSERT OR REPLACE INTO upstream_state (key, value) VALUES ('search:key', 'oldkey')").unwrap();
        found("loren", WAITING).await;
        assert_eq!(sources.asked(), 2);
        assert_ne!(sources.key(1), "oldkey");
    });
}

#[test]
fn replaces_a_refused_key_at_the_next_search_when_it_was_read_over_an_hour_ago() {
    rt::run_paused(async {
        let sources = sources();
        found("first text", WAITING).await;
        set_state(KEY_READ_AT, now() - 2 * HOUR).unwrap();
        set_state(KEY_RETRY_AT, now() - HOUR).unwrap();
        sources.index(403, r#"{"message":"Invalid Application-ID or API key"}"#);
        assert_eq!(found("second text", WAITING).await, None);
        sources.page(page_with(&key_for(now() + 20 * DAY, 'b'), APP));
        sources.index(200, answer(json!([loren()])));
        assert_eq!(found("second text", WAITING).await.unwrap().len(), 1);
        assert_eq!(sources.hosts()[2..], [INDEX_HOST, SEARCH_HOST, INDEX_HOST]);
        assert_eq!(sources.key(4), key_for(now() + 20 * DAY, 'b'));
    });
}

#[test]
fn stops_searching_for_a_while_when_a_key_fresh_from_the_page_is_refused() {
    rt::run_paused(async {
        let sources = sources();
        sources.index(403, "");
        assert_eq!(found("one", WAITING).await, None);
        assert_eq!(found("two", WAITING).await, None);
        assert_eq!(found("three", WAITING).await, None);
        assert_eq!(sources.asked(), 2);
    });
}

#[test]
fn reads_the_search_page_at_most_once_an_hour_when_it_holds_no_key() {
    rt::run_paused(async {
        let sources = sources();
        sources.page("<html>Perfumes Search</html>".into());
        assert_eq!(found("one", WAITING).await, None);
        assert_eq!(found("two", WAITING).await, None);
        assert_eq!(sources.asked(), 1);
    });
}

#[test]
fn stops_asking_for_five_minutes_after_the_index_fails_and_stores_nothing() {
    rt::run_paused(async {
        let sources = sources();
        for (status, body) in [(500, "error"), (200, "<html>maintenance</html>")] {
            set_state(OFF_UNTIL, 0).unwrap();
            sources.forget_calls();
            sources.index(status, body);
            assert_eq!(found("one", WAITING).await, None);
            sources.index(200, answer(json!([loren()])));
            // Thirty more labels in the same scan: none of them waits on the index
            for i in 0..30 {
                assert_eq!(found(&format!("label {i}"), WAITING).await, None);
            }
            assert_eq!(sources.calls.borrow().iter().filter(|(url, _)| url.contains("algolia")).count(), 1);
        }
        // Later: the same text is asked again, as nothing was stored for it
        set_state(OFF_UNTIL, now() - 1).unwrap();
        assert_eq!(found("one", WAITING).await.unwrap().len(), 1);
    });
}

#[test]
fn gives_the_index_a_short_time_limit_and_carries_on_when_the_request_itself_fails() {
    rt::run_paused(async {
        let sources = sources();
        found("one", WAITING).await;
        assert!(sources.request(1).timeout_seconds.unwrap() <= 10);
        sources.index_does(|| Err(Error::new("request failed: curl: (28) Operation timed out")));
        assert_eq!(found("two", WAITING).await, None);
        assert_eq!(found("three", WAITING).await, None);
    });
}

#[test]
fn reads_the_key_on_the_share_kept_for_waiting_requests_whoever_asks_first() {
    rt::run_paused(async {
        let sources = sources();
        // Background work has used up its share of the second source, as the enrichment job does all day
        spend(&sources.db, "second", 4);
        assert_eq!(found("typed text", BACKGROUND).await.unwrap().len(), 1);
        assert_eq!(sources.hosts(), [SEARCH_HOST, INDEX_HOST]);
    });
}

#[test]
fn does_not_start_the_hour_of_waiting_when_no_request_for_the_page_could_be_sent() {
    rt::run_paused(async {
        let sources = sources();
        spend(&sources.db, "second", 8);
        assert_eq!(found("one", WAITING).await, None);
        assert_eq!(sources.asked(), 0);
        sources.db.exec("DELETE FROM upstream_requests WHERE source = 'second'").unwrap();
        assert_eq!(found("one", WAITING).await.unwrap().len(), 1);
    });
}

#[test]
fn waits_twelve_hours_after_the_search_page_is_refused_every_refusal_pauses_the_whole_source() {
    rt::run_paused(async {
        let sources = sources();
        let working = sources.page.replace(answered(403, "refused"));
        assert_eq!(found("one", WAITING).await, None);
        *sources.page.borrow_mut() = working;
        // The pause of the source ends after an hour; the page is still left alone
        sources.db.exec("UPDATE upstream_state SET value = '0' WHERE key = 'second:paused_until'").unwrap();
        assert_eq!(found("two", WAITING).await, None);
        assert_eq!(sources.asked(), 1);
        let retry: i64 = state(KEY_RETRY_AT).unwrap().unwrap().parse().unwrap();
        assert!(retry - now() > 11 * HOUR);
    });
}

#[test]
fn ignores_the_refusal_of_a_key_that_has_been_replaced_meanwhile() {
    rt::run_paused(async {
        let sources = sources();
        found("first text", WAITING).await;
        let old_key = key_for(now() + 20 * DAY, 'a');
        let new_key = key_for(now() + 20 * DAY, 'b');
        // A request with the old key is still under way when another search has already stored a new key
        let stored = new_key.clone();
        sources.index_does(move || {
            set_state(KEY, &stored).unwrap();
            set_state(KEY_READ_AT, now()).unwrap();
            answered(403, "")
        });
        assert_eq!(found("second text", WAITING).await, None);
        assert_eq!(sources.key(sources.asked() - 1), old_key);
        // The search is not switched off, and the new key is used
        sources.index(200, answer(json!([loren()])));
        assert_eq!(found("third text", WAITING).await.unwrap().len(), 1);
        assert_eq!(sources.key(sources.asked() - 1), new_key);
    });
}

#[test]
fn asks_with_at_most_200_characters_cut_between_words() {
    rt::run_paused(async {
        let sources = sources();
        let text = (0..80).map(|i| format!("word{i}")).collect::<Vec<_>>().join(" ");
        found(&text, WAITING).await;
        let question = sources.question(1);
        let query = question["query"].as_str().unwrap();
        assert!(js::len(query) <= 200);
        assert!(!query.ends_with(' '));
        assert!(query.split(' ').all(|word| word.strip_prefix("word").is_some_and(|number| !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit()))));
    });
}

#[test]
fn pauses_after_too_many_requests() {
    rt::run_paused(async {
        let sources = sources();
        sources.index(429, "");
        assert_eq!(found("one", WAITING).await, None);
        sources.index(200, answer(json!([loren()])));
        assert_eq!(found("two", WAITING).await, None);
        assert_eq!(sources.asked(), 2);
    });
}

#[test]
fn is_off_together_with_the_second_source_or_on_its_own_and_ignores_texts_too_short_to_mean_anything() {
    rt::run_paused(async {
        let sources = sources();
        for off in [Config { second_source: false, ..Config::defaults() }, Config { name_search: false, ..Config::defaults() }] {
            config::set(off);
            let answered = found("loren", WAITING).await;
            config::set(Config::defaults());
            assert_eq!(answered, None);
        }
        assert_eq!(found("lo", WAITING).await, None);
        assert_eq!(sources.asked(), 0);
    });
}

// ---------- golden data: the page's key, answers, what is asked ----------

#[test]
fn the_search_page_s_key_is_found_as_the_typescript_finds_it() {
    #[derive(Debug, PartialEq, Deserialize)]
    struct Found {
        key: String,
        until: i64,
    }
    check::<String, Option<Found>>(include_str!("../../tests/golden/name_search/search_page.json"), 700, |html| {
        parse_search_page(html).map(|found| Found { key: found.key, until: found.until })
    });
}

#[test]
fn answers_are_read_as_the_typescript_reads_them() {
    check::<String, Value>(include_str!("../../tests/golden/name_search/hits.json"), 800, |body| value(&parse_hits(body)));
}

#[test]
fn the_index_is_asked_for_a_text_what_the_typescript_asks_it() {
    rt::run_paused(async {
        let sources = sources();
        set_state(KEY, key_for(now() + 20 * DAY, 'a')).unwrap();
        set_state(KEY_UNTIL, now() + 20 * DAY).unwrap();
        sources.index(200, answer(json!([])));
        let cases = read::<String, Option<String>>(include_str!("../../tests/golden/name_search/queries.json"));
        assert!(cases.len() >= 2300, "{}", cases.len());
        let mut wrong = Vec::new();
        for case in &cases {
            sources.db.exec("DELETE FROM name_search; DELETE FROM upstream_requests").unwrap();
            sources.forget_calls();
            assert_eq!(found(&case.input, WAITING).await.is_some(), case.output.is_some(), "{:?}", case.input);
            let asked = (sources.asked() > 0).then(|| sources.question(0)["query"].as_str().unwrap().to_owned());
            assert!(sources.asked() <= 1 && sources.to_index() == sources.asked(), "{:?}", case.input);
            // (What is asked is also what the answer is stored under)
            if asked != case.output {
                wrong.push(format!("{:?}\n   here: {asked:?}\n  there: {:?}", case.input, case.output));
            }
        }
        assert!(wrong.is_empty(), "{} of {} differ from the TypeScript's, the first:\n{}", wrong.len(), cases.len(), wrong[..wrong.len().min(12)].join("\n"));
    });
}

// ---------- golden data: the index's pace ----------

#[test]
fn the_index_s_pace_is_the_typescript_s() {
    rt::run_paused(async {
        let sources = sources();
        let db = sources.db.clone();
        let forget = || db.exec("DELETE FROM upstream_requests; DELETE FROM upstream_state").unwrap();
        let cases = read::<String, Value>(include_str!("../../tests/golden/name_search/ways.json"));
        assert_eq!(cases.len(), 1);
        let expected = &cases[0].output;
        let way = upstream();
        assert_eq!(way.name(), expected["name"]);
        assert_eq!(way.get(QUERIES, WAITING, None).await.unwrap().status, 200);
        assert_eq!(sources.calls.borrow()[0].0, expected["url"]);

        // How many requests of an age fill a window, for each urgency
        let now = now();
        for probe in expected["budget"].as_array().unwrap() {
            forget();
            let urgency = if probe["urgency"] == "waiting" { WAITING } else { BACKGROUND };
            let mut full = None;
            for made in 0..=1600 {
                if !way.budget_left(urgency).unwrap() {
                    full = Some(made);
                    break;
                }
                db.run("INSERT INTO upstream_requests (source, at) VALUES ('search', ?)", [now - probe["age"].as_i64().unwrap()]).unwrap();
            }
            assert_eq!(json!(full), probe["full"], "{probe}");
        }

        // Which answers the index is taken to refuse with: "too many requests" alone
        assert!(expected["refused"].as_array().unwrap().len() >= 11);
        for probe in expected["refused"].as_array().unwrap() {
            forget();
            sources.index(probe["status"].as_u64().unwrap() as u16, "");
            let answered = match way.get(QUERIES, WAITING, None).await {
                Ok(res) => json!(res.status),
                Err(err) => json!(err.message()),
            };
            assert_eq!(answered, probe["answered"], "{probe}");
            assert_eq!(json!(way.paused().unwrap()), probe["paused"], "{probe}");
        }

        // The pause after each refusal in a row
        forget();
        sources.index(429, "");
        let mut pauses = Vec::new();
        for _ in 0..expected["pauses"].as_array().unwrap().len() {
            db.exec("UPDATE upstream_state SET value = '0' WHERE key = 'search:paused_until'; DELETE FROM upstream_requests").unwrap();
            assert!(way.get(QUERIES, WAITING, None).await.unwrap_err().is_source_busy());
            pauses.push(way.paused_for().unwrap());
        }
        assert_eq!(json!(pauses), expected["pauses"]);

        // The gap between two requests
        forget();
        transport::set_no_gap(false);
        let at = Rc::new(RefCell::new(Vec::new()));
        let seen = at.clone();
        transport::stand_in(move |_, _| {
            seen.borrow_mut().push(clock::now_ms());
            async { answered(200, "") }
        });
        way.get(QUERIES, WAITING, None).await.unwrap();
        way.get(QUERIES, WAITING, None).await.unwrap();
        transport::set_no_gap(true);
        assert_eq!(json!(at.borrow()[1] - at.borrow()[0]), expected["gapMs"]);

        // The search page is not the index's to fetch
        assert_eq!(json!(way.get(SEARCH_PAGE, WAITING, None).await.unwrap_err().message()), expected["outside"]);
    });
}

// ---------- golden data: requests, time and the store ----------

#[test]
fn what_is_asked_answered_and_stored_is_what_the_typescript_asks_answers_and_stores() {
    stage::play(include_str!("../../tests/golden/name_search/scenarios.json"), 35, 330);
}

// ---------- what the TypeScript's tests did not cover ----------

#[test]
fn an_answer_is_stored_as_the_typescript_stored_it_and_read_back() {
    rt::run_paused(async {
        let sources = sources();
        sources.index(200, answer(json!([loren(), { "naslov": " Lorena ", "dizajner": "Amzan", "godina": "2025" }])));
        let hits = found("Loren", WAITING).await.unwrap();
        let stored_text: String = sources.db.get("SELECT hits FROM name_search WHERE query = 'loren'", [], |row| row.get(0)).unwrap().unwrap();
        assert_eq!(
            stored_text,
            r#"[{"brand":"Al Ambra","name":"Loren","year":2024,"sid":91360,"slug":"Al-Ambra/Loren","gender":"unisex"},{"brand":"Amzan","name":"Lorena","year":null,"sid":null,"slug":null,"gender":null}]"#
        );
        assert_eq!(stored("loren").unwrap().unwrap().to_vec(), hits);
    });
}

/// A deliberate difference: the TypeScript took any number between 1700 and 2100 for a
/// year, also 2024.5. A year is a whole number here, so such a one is no year.
#[test]
fn a_year_with_a_fraction_is_no_year() {
    let body = r#"{"results":[{"hits":[{"naslov":"Loren","dizajner":"Al Ambra","godina":2024.5},{"naslov":"Lorena","dizajner":"Amzan","godina":2024.0}]}]}"#;
    let years: Vec<Option<i64>> = parse_hits(body).unwrap().iter().map(|hit| hit.year).collect();
    assert_eq!(years, [None, Some(2024)]);
}

/// A deliberate difference: JSON that only JavaScript reads (a number beyond a double, half
/// a surrogate pair) is no answer here when it stands where the reader takes a value or a
/// field's name. The TypeScript read such a number as infinity and kept the half pair.
/// Where it is passed over, the answer is read as the TypeScript reads it (the golden data).
#[test]
fn json_that_only_javascript_reads_is_no_answer_where_it_is_read() {
    let with = |field: &str| format!(r#"{{"results":[{{"hits":[{{"naslov":"A","dizajner":"B",{field}}}]}}]}}"#);
    let a_hit = Some(vec![Hit { brand: "B".into(), name: "A".into(), year: None, sid: None, slug: None, gender: None }]);
    assert_eq!(parse_hits(&with(r#""x":1e999"#)), a_hit);
    assert_eq!(parse_hits(&with(r#""x":"\ud800""#)), a_hit);
    assert_eq!(parse_hits(&with(r#""godina":1e999"#)), None);
    assert_eq!(parse_hits(&with(r#""id":-1e999"#)), None);
    assert_eq!(parse_hits(&with(r#""slug":"\ud800""#)), None);
    assert_eq!(parse_hits(&with(r#""\ud800":1"#)), None);
    assert_eq!(parse_hits(r#"{"results":[{"hits":[{"naslov":"A\udc00","dizajner":"B"}]}]}"#), None);
}

/// A deliberate difference: a stored answer whose perfumes lack a house or a name (nothing
/// this service ever stored) was handed on as it was by the TypeScript. Here it cannot be
/// read, so the text is asked again.
#[test]
fn a_stored_answer_of_another_shape_is_asked_again() {
    rt::run_paused(async {
        let sources = sources();
        sources.db.exec(r#"INSERT INTO name_search (query, hits) VALUES ('odd', '[{"sid":1}]')"#).unwrap();
        assert_eq!(found("odd", WAITING).await, Some(vec![loren_hit()]));
        assert_eq!(sources.to_index(), 1);
        assert!(logger::captured_at(Level::Warn)[0].starts_with("Name search: stored answer unreadable: "));
    });
}

#[test]
fn a_search_nobody_waits_for_is_asked_and_stored_all_the_same() {
    rt::run_paused(async {
        let sources = sources();
        drop(search("left alone", BACKGROUND));
        assert_eq!(sources.asked(), 0);
        stage::tick().await;
        assert_eq!(sources.hosts(), [SEARCH_HOST, INDEX_HOST]);
        assert_eq!(stored("left alone").unwrap().unwrap().to_vec(), [loren_hit()]);
        // ...and so is a question to the index
        drop(ask_index(&[json!({ "query": "" })], BACKGROUND));
        stage::tick().await;
        assert_eq!(sources.to_index(), 2);
    });
}

#[test]
fn those_who_ask_for_a_text_that_is_under_way_are_given_the_same_promise() {
    rt::run_paused(async {
        let sources = sources();
        let first = search("Loren", BACKGROUND);
        let second = search(" loren ", WAITING);
        let other = search("lorena", WAITING);
        assert!(first.same(&second) && !first.same(&other));
        assert_eq!(first.clone().await, second.await);
        other.await;
        assert_eq!(sources.hosts(), [SEARCH_HOST, INDEX_HOST, INDEX_HOST]);
        // Once it is answered, a new search of the text is a new one: answered from the store
        assert!(!search("loren", WAITING).same(&first));
        assert_eq!(sources.asked(), 3);
    });
}

#[test]
fn a_question_s_own_fields_come_after_the_index_s_name_and_replace_it_when_named_again() {
    rt::run_paused(async {
        let sources = sources();
        #[derive(Serialize)]
        #[serde(rename_all = "camelCase")]
        struct Question {
            query: &'static str,
            hits_per_page: u32,
        }
        sources.index(200, "{}");
        assert_eq!(ask_index(&[Question { query: "oud", hits_per_page: 0 }], WAITING).await.unwrap().as_deref(), Some("{}"));
        assert_eq!(
            sources.request(1).body.unwrap(),
            r#"{"requests":[{"indexName":"fragrantica_perfumes","attributesToHighlight":[],"query":"oud","hitsPerPage":0}]}"#
        );
        ask_index(&[json!({ "facets": ["godina"], "indexName": "another" }), json!(5)], BACKGROUND).await.unwrap();
        assert_eq!(
            sources.request(2).body.unwrap(),
            r#"{"requests":[{"indexName":"another","attributesToHighlight":[],"facets":["godina"]},{"indexName":"fragrantica_perfumes","attributesToHighlight":[]}]}"#
        );
        // A question is not kept open as a search is, and has the same time limit
        assert_eq!((sources.request(1).kept_open, sources.request(1).timeout_seconds), (false, Some(8)));
    });
}

#[test]
fn base64_is_read_as_far_as_it_is_base64() {
    assert_eq!(base64_bytes(&base64("validUntil=1796558400")), b"validUntil=1796558400");
    assert_eq!(base64_bytes("QUJD"), b"ABC");
    assert_eq!(base64_bytes("QUI="), b"AB");
    assert_eq!(base64_bytes("QUI"), b"AB");
    assert_eq!(base64_bytes("QQ=="), b"A");
    assert_eq!(base64_bytes("QQ"), b"A");
    assert_eq!(base64_bytes("Q"), b"");
    assert_eq!(base64_bytes("QUJD=QUJD"), b"ABC");
    assert_eq!(base64_bytes("+/+/"), [0xfb, 0xff, 0xbf]);
    assert_eq!(base64_bytes(""), b"");
}
