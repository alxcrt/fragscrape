//! Tests of web_discovery.rs: the Jest tests of tests/catalog/webDiscovery.test.ts, the
//! contract test of the gateway (tests/adapter/gateway.contract.test.cjs, which ran the
//! SDK against a stand-in for the network; here the same answers meet this module's own
//! client), and the golden files recorded from the TypeScript and the SDK
//! (tools/golden/web_discovery.cjs).

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use serde::Deserialize;
use serde_json::{Value, json};

use super::*;
use crate::catalog::catalog::{self, raw_db};
use crate::catalog::text_cases::{check, read};
use crate::config::{Config, PriceSearch};
use crate::database;
use crate::logger::Level;

const KEY: &str = "test-key-that-is-long-enough-0123456789";
const MODEL: &str = "google/gemini-3.7-flash";

/// A database in memory with the catalog's tables, a key for the gateway, and the log kept.
fn set_up() {
    database::initialize_in_memory();
    catalog::init_catalog().unwrap();
    with_key(Some(KEY));
    logger::capture();
}

fn with_key(key: Option<&str>) {
    config::set(Config { price_search: PriceSearch { key: key.map(str::to_owned), model: MODEL.to_owned() }, ..Config::defaults() });
}

fn sold() -> Sold {
    Sold { house: "Maison Alhambra".to_owned(), name: "Gray Ash".to_owned(), version: None }
}

fn ask() -> WebAsk {
    WebAsk { sold: sold(), market: Market::Eu }
}

fn answer() -> Searched {
    Searched { searches: Some(1), ..Searched::default() }
}

/// Every table a search writes to, emptied
fn forget() {
    for table in ["upstream_requests", "upstream_state"] {
        raw_db().run(&format!("DELETE FROM {table}"), ()).unwrap();
    }
}

fn requests() -> i64 {
    raw_db().get("SELECT COUNT(*) FROM upstream_requests WHERE source = 'price-search'", (), |row| row.get(0)).unwrap().unwrap()
}

/// The rest is over: a search can be made again
fn rested() {
    raw_db().run("UPDATE upstream_state SET value = '0' WHERE key = 'price-search:paused_until'", ()).unwrap();
}

/// From now on the finder answers with `outcome`, and counts how often it is asked
fn finding(outcome: Result<Searched, Failure>) -> Rc<Cell<usize>> {
    let asked = Rc::new(Cell::new(0));
    let counted = asked.clone();
    leads_stand_in(move |_| {
        counted.set(counted.get() + 1);
        let outcome = outcome.clone();
        async move { outcome }
    });
    asked
}

fn warned() -> Vec<String> {
    logger::captured_at(Level::Warn)
}

// ---------- tests/catalog/webDiscovery.test.ts ----------

#[test]
fn keeps_only_valid_public_shop_addresses_without_changing_path_case_or_query() {
    assert_eq!(address("https://www.shop.example/Case?Size=100#top").as_deref(), Some("https://www.shop.example/Case?Size=100"));
    for value in [
        "https://localhost/a",
        "https://127.0.0.1/a",
        "https://[::1]/a",
        "https://u:p@shop.example/a",
        "https://shop.example:444/a",
        "https://ebay.de/a",
        "https://parfumo.com/a",
        "https://parfumo.de/a",
        "https://fragrantica.com/a",
    ] {
        assert_eq!(address(value), None, "{value}");
    }
}

#[test]
fn keeps_each_address_with_its_own_title_and_snippet() {
    let mut urls = IndexMap::new();
    read_result(Some(&json!({ "results": [{ "url": "https://shop.example/Case#top", "title": "wrong", "snippet": "100 ml 1 EUR" }] })), &mut urls).unwrap();
    assert_eq!(
        urls.into_iter().collect::<Vec<_>>(),
        vec![("https://shop.example/Case".to_owned(), vec![SearchEvidence { title: "wrong".to_owned(), snippet: "100 ml 1 EUR".to_owned() }])]
    );
}

#[test]
fn rejects_malformed_or_failed_tool_output_instead_of_reading_it_as_empty() {
    for output in [json!({ "error": "rate_limit" }), json!("not a result"), json!({}), Value::Null] {
        let failure = read_result(Some(&output), &mut IndexMap::new()).unwrap_err();
        assert_eq!(failure.name, "SearchFailed", "{output}");
        assert!(failure.kind.is_some());
    }
    // Nothing at all (JavaScript's undefined)
    assert_eq!(read_result(None, &mut IndexMap::new()).unwrap_err().kind.as_deref(), Some("unreadable"));
}

fn at(shop: &str, page: &str) -> String {
    format!("https://{shop}/{page}")
}

#[test]
fn the_pages_chosen_from_the_nominations_are_at_most_two_of_one_retailer_in_the_order_nominated_whatever_its_country_domains() {
    // As nominated for Dior Vanilla Diorama on 2 December 2026: twelve pages of dior.com, which gave one shop's price
    let dior: Vec<String> = ["de_de/a-C1", "de_de/a-C2", "en_at/a-Y1", "fr_fr/a-E2"].iter().map(|page| at("www.dior.com", page)).collect();
    let nominated = [dior.clone(), vec![at("www.notino.de", "a"), at("www.notino.fr", "a"), at("www.notino.at", "a"), at("shop-b.example", "a")]].concat();
    assert_eq!(
        choose_pages(&nominated),
        Chosen {
            addresses: vec![dior[0].clone(), dior[1].clone(), at("www.notino.de", "a"), at("www.notino.fr", "a"), at("shop-b.example", "a")],
            truncated: false
        }
    );
}

#[test]
fn the_pages_chosen_from_the_nominations_are_at_most_twelve_only_then_is_the_list_cut_short() {
    let many: Vec<String> = (0..14).map(|i| at(&format!("shop-{i}.example"), "a")).collect();
    assert_eq!(choose_pages(&many), Chosen { addresses: many[..12].to_vec(), truncated: true });
    assert_eq!(choose_pages(&many[..12]), Chosen { addresses: many[..12].to_vec(), truncated: false });
}

#[test]
fn without_a_key_for_the_gateway_there_is_no_search_none_is_made_whoever_asks_for_one() {
    set_up();
    with_key(None);
    rt::run_paused(async {
        let asked = finding(Ok(answer()));
        assert!(!open());
        let refusal = discover(ask()).await.unwrap_err();
        assert!(refusal.is_source_busy());
        assert_eq!(asked.get(), 0);
        // Nothing was counted either
        assert_eq!(requests(), 0);
    });
    with_key(Some(KEY));
    assert!(open());
}

#[test]
fn a_search_is_counted_and_hands_on_what_the_finder_found() {
    set_up();
    rt::run_paused(async {
        let given = Searched { addresses: vec!["https://shop.example/a".to_owned()], ..answer() };
        let asked = Rc::new(RefCell::new(Vec::new()));
        let (seen, found) = (asked.clone(), given.clone());
        leads_stand_in(move |ask| {
            seen.borrow_mut().push(ask);
            let found = found.clone();
            async move { Ok(found) }
        });
        assert_eq!(discover(ask()).await.unwrap(), given);
        assert_eq!(*asked.borrow(), vec![ask()]);
        assert_eq!(requests(), 1);
        assert_eq!(wait_for().unwrap(), 0);
    });
}

#[test]
fn a_search_is_not_made_beyond_six_in_ten_minutes_the_seventh_has_to_wait_and_is_told_for_how_long() {
    set_up();
    rt::run_paused(async {
        let asked = finding(Ok(answer()));
        for _ in 0..6 {
            discover(ask()).await.unwrap();
        }
        assert!(discover(ask()).await.unwrap_err().is_source_busy());
        assert_eq!(asked.get(), 6);
        assert_eq!(requests(), 6);
        let wait = wait_for().unwrap();
        assert!(wait > 9 * 60);
        assert!(wait <= 10 * 60);
    });
}

#[test]
fn a_search_is_not_made_beyond_twenty_in_an_hour_or_sixty_in_a_day_either() {
    set_up();
    rt::run_paused(async {
        let asked = finding(Ok(answer()));
        let fill = |ago: i64| raw_db().run("INSERT INTO upstream_requests (source, at) VALUES (?, ?)", ("price-search", clock_seconds() - ago)).unwrap();
        // Nineteen in the last hour, none in the last ten minutes: one more can be made, and then none
        for _ in 0..19 {
            fill(1800);
        }
        discover(ask()).await.unwrap();
        assert!(discover(ask()).await.unwrap_err().is_source_busy());
        assert!(wait_for().unwrap() > 29 * 60);
        assert!(wait_for().unwrap() <= 30 * 60);
        // Fifty-nine in the last day, none in the last hour: one more, and then none until the oldest is a day old
        raw_db().run("DELETE FROM upstream_requests", ()).unwrap();
        for _ in 0..59 {
            fill(7200);
        }
        discover(ask()).await.unwrap();
        assert!(discover(ask()).await.unwrap_err().is_source_busy());
        assert!(wait_for().unwrap() > 21 * 3600);
        assert_eq!(asked.get(), 2);
    });
}

fn clock_seconds() -> i64 {
    crate::clock::now_seconds()
}

#[test]
fn a_search_rests_six_hours_at_most_however_often_it_is_refused() {
    set_up();
    rt::run_paused(async {
        let asked = finding(Err(Failure::named("Error", "down").status(503)));
        for _ in 0..9 {
            // Each time the rest is over and the budget free again
            rested();
            raw_db().run("DELETE FROM upstream_requests", ()).unwrap();
            assert!(discover(ask()).await.unwrap_err().is_source_busy());
        }
        assert_eq!(asked.get(), 9);
        assert!(wait_for().unwrap() > 6 * 3600 - 5);
        assert!(wait_for().unwrap() <= 6 * 3600);
    });
}

#[test]
fn a_search_that_the_gateway_answers_with_a_refusal_rests_every_search_ten_minutes_then_twice_as_long_and_from_the_start_again_after_one_that_worked() {
    set_up();
    rt::run_paused(async {
        let refused = Failure::named("GatewayError", "Insufficient credit").status(402);
        let asked = finding(Err(refused.clone()));
        assert!(discover(ask()).await.unwrap_err().is_source_busy());
        assert!(wait_for().unwrap() > 9 * 60);
        assert!(wait_for().unwrap() <= 10 * 60);
        let said = warned();
        assert!(said[0].contains("price search cannot be asked (GatewayError (HTTP 402)); none for 10 min"), "{said:?}");
        // While it rests nothing is asked
        assert!(discover(ask()).await.unwrap_err().is_source_busy());
        assert_eq!(asked.get(), 1);
        // The rest over, refused again: twenty minutes
        rested();
        assert!(discover(ask()).await.unwrap_err().is_source_busy());
        assert!(wait_for().unwrap() > 19 * 60);
        assert!(warned()[0].contains("none for 20 min"));
        // One that works: the next refusal rests ten minutes again
        rested();
        finding(Ok(answer()));
        discover(ask()).await.unwrap();
        finding(Err(refused));
        assert!(discover(ask()).await.unwrap_err().is_source_busy());
        assert!(wait_for().unwrap() <= 10 * 60);
    });
}

#[test]
fn a_search_that_never_reached_the_gateway_rests_every_search_too_so_does_a_status_or_a_failure_to_connect_that_the_sdk_wraps_in_an_error_of_its_own() {
    set_up();
    rt::run_paused(async {
        let fetch_failed = || Failure::named("TypeError", "fetch failed");
        for err in [
            fetch_failed().holding(Failure::named("Error", "getaddrinfo").code("ENOTFOUND")),
            Failure::named("Error", "Cannot connect to API").holding(fetch_failed()),
            Failure::named("Error", "No object generated").holding(Failure::named("Error", "Too many requests").status(429)),
            // As the SDK gives up after its own retries: the gateway's answer is the last of the errors it holds
            Failure::named("AI_RetryError", "Failed after 2 attempts. Last error: slow down")
                .holding(Failure::named("GatewayRateLimitError", "slow down").status(429)),
            Failure::named("AI_RetryError", "Failed after 2 attempts").holding(Failure::named("Error", "upstream down").status(503)),
            Failure::named("AI_RetryError", "Failed after 2 attempts").holding(
                Failure::named("Error", "Cannot connect").holding(fetch_failed().holding(Failure::named("Error", "connect ECONNREFUSED").code("ECONNREFUSED"))),
            ),
            // A connection that broke while the answer was read says so only by its code
            Failure::named("TypeError", "terminated").holding(Failure::named("SocketError", "other side closed").code("UND_ERR_SOCKET")),
            Failure::named("Error", "read ECONNRESET").code("ECONNRESET"),
            // The SDK's error for a key the gateway does not accept carries no status at all: it is told by what it is
            Failure::named("GatewayAuthenticationError", "\u{1b}[1m\u{1b}[31mUnauthenticated request to AI Gateway.\u{1b}[0m\n\nTo authenticate, set the key."),
        ] {
            // Each error meets a search that could be made: neither resting nor over its budget
            forget();
            assert_eq!(wait_for().unwrap(), 0);
            let asked = finding(Err(err.clone()));
            assert!(discover(ask()).await.unwrap_err().is_source_busy(), "{err:?}");
            assert_eq!(asked.get(), 1);
            assert!(wait_for().unwrap() > 9 * 60);
        }
    });
}

#[test]
fn a_search_whose_search_tool_says_it_failed_rests_every_search_the_tools_trouble_is_not_this_perfumes() {
    set_up();
    rt::run_paused(async {
        // Also a kind this module has never heard of: whatever the tool says but "I will not take this question" is its trouble
        let mut said_first = None;
        for kind in ["rate_limit", "api_error", "timeout", "unknown", "unreadable", "gateway_rate_limit", "configuration_error", "a kind of tomorrow"] {
            forget();
            finding(Err(Failure::search_failed(kind, (kind == "rate_limit").then_some(429.0))));
            assert!(discover(ask()).await.unwrap_err().is_source_busy());
            assert!(wait_for().unwrap() > 9 * 60);
            said_first.get_or_insert_with(|| warned().remove(0));
        }
        assert!(said_first.unwrap().contains("price search cannot be asked (SearchFailed (HTTP 429): the search tool failed (rate_limit, HTTP 429))"));
        // A question the tool would not take is this search's own failure
        forget();
        let refused = Failure::search_failed("invalid_input", Some(400.0));
        finding(Err(refused.clone()));
        let handed = discover(ask()).await.unwrap_err();
        assert_eq!(handed, Error::of(ErrorKind::SearchFailed, said(&refused)));
        assert_eq!(wait_for().unwrap(), 0);
    });
}

#[test]
fn a_search_that_fails_for_a_reason_of_its_own_no_list_from_the_model_no_search_made_is_that_searchs_failure_nothing_rests() {
    set_up();
    rt::run_paused(async {
        for err in [Failure::named("AI_NoObjectGeneratedError", "No object generated: response did not match schema."), Failure::no_search_made()] {
            finding(Err(err.clone()));
            assert_eq!(discover(ask()).await.unwrap_err(), Error::of(ErrorKind::SearchFailed, said(&err)));
            assert_eq!(wait_for().unwrap(), 0);
        }
        assert!(warned().is_empty());
        // Each was counted against the budget all the same: it was made
        assert_eq!(requests(), 2);
    });
}

#[test]
fn a_search_that_ran_out_of_its_time_rests_every_search_and_is_that_searchs_failure_too_one_perfume_whose_search_never_ends_is_not_first_in_line_after_every_rest()
 {
    set_up();
    rt::run_paused(async {
        let slow = Failure::named("TimeoutError", "The operation was aborted due to timeout");
        let mut said_first = None;
        // Also as the SDK hands it on: inside an error of its own
        for err in [slow.clone(), Failure::named("AI_APICallError", "Failed to process successful response").holding(slow)] {
            raw_db().run("DELETE FROM upstream_state", ()).unwrap();
            finding(Err(err.clone()));
            assert_eq!(discover(ask()).await.unwrap_err(), Error::of(ErrorKind::SearchFailed, said(&err)));
            assert!(wait_for().unwrap() > 9 * 60);
            said_first.get_or_insert_with(|| warned().remove(0));
        }
        assert!(said_first.unwrap().contains("price search cannot be asked (TimeoutError); none for 10 min"));
    });
}

#[test]
fn a_search_puts_into_the_log_the_kind_of_failure_and_its_status_and_of_its_words_only_this_modules_own() {
    // A gateway may repeat what it was sent, and the SDK quotes the model, whose words are a page's: neither reaches the log
    assert_eq!(
        said(&Failure::named("GatewayAuthenticationError", "Invalid API key vck_0123456789abcdefghijklmnopqrstuvwxyz provided").status(401)),
        "GatewayAuthenticationError (HTTP 401)"
    );
    assert_eq!(said(&Failure::named("AI_NoObjectGeneratedError", "No object generated: could not parse the response.")), "AI_NoObjectGeneratedError");
    assert_eq!(said(&Failure::search_failed("rate_limit", Some(429.0))), "SearchFailed (HTTP 429): the search tool failed (rate_limit, HTTP 429)");
    assert_eq!(said(&Failure::no_search_made()), "NoSearchMade: the model answered without searching");
}

// ---------- tests/adapter/gateway.contract.test.cjs ----------

/// A request the client sent
#[derive(Debug, Clone)]
struct Sent {
    url: String,
    method: net::Method,
    headers: Vec<(String, String)>,
    body: Value,
    text: String,
}

/// What the gateway's stand-in does with a request
#[derive(Debug, Clone)]
enum Reply {
    Answer(u16, String),
    /// No connection: refused
    Refused,
    /// No connection in the time the network gives one
    NoConnection,
    /// No answer, ever
    Hangs,
}

fn replied(body: Value) -> Reply {
    Reply::Answer(200, js::json(&body))
}

/// From now on the gateway's stand-in answers the nth request with the nth reply (the last
/// one for every later request), and remembers what was sent
fn answering(replies: Vec<Reply>) -> Rc<RefCell<Vec<Sent>>> {
    let sent = Rc::new(RefCell::new(Vec::new()));
    let seen = sent.clone();
    net::stand_in(move |request: net::Request| {
        let text = String::from_utf8(request.body.clone().unwrap_or_default()).unwrap();
        seen.borrow_mut().push(Sent {
            url: request.url.clone(),
            method: request.method,
            headers: request.headers.clone(),
            body: serde_json::from_str(&text).unwrap(),
            text,
        });
        let reply = replies.get(seen.borrow().len() - 1).or(replies.last()).cloned();
        async move {
            match reply {
                Some(Reply::Answer(status, body)) => Ok(net::Response::new(status, body).with_header("content-type", "application/json")),
                Some(Reply::Refused) => Err(Error::new("request failed: connection refused")),
                Some(Reply::NoConnection) => Err(Error::new("timed out after 120 s")),
                Some(Reply::Hangs) => std::future::pending().await,
                None => Ok(net::Response::new(500, "the test has no reply")),
            }
        }
    });
    sent
}

fn usage() -> Value {
    json!({ "inputTokens": { "total": 1200, "noCache": 1200, "cacheRead": 0, "cacheWrite": 0 }, "outputTokens": { "total": 80, "text": 80, "reasoning": 0 } })
}

fn stop() -> Value {
    json!({ "unified": "stop", "raw": "stop" })
}

/// The model called the search (the gateway ran it), and what came back
fn searched(n: u32, output: Value) -> Vec<Value> {
    vec![
        json!({ "type": "tool-call", "toolCallId": format!("call-{n}"), "toolName": "search", "input": js::json(&json!({ "query": format!("Maison Alhambra Gray Ash {n}") })), "providerExecuted": true }),
        json!({ "type": "tool-result", "toolCallId": format!("call-{n}"), "toolName": "search", "result": output, "providerExecuted": true }),
    ]
}

/// A search the gateway marks as failed
fn failed_search(n: u32, output: Value) -> Vec<Value> {
    let mut parts = searched(n, output);
    parts[1]["isError"] = json!(true);
    parts
}

fn page_of(shop: &str, text: &str) -> Value {
    json!({ "id": format!("search-{shop}"), "results": [{ "title": "Maison Alhambra Gray Ash Eau de Parfum 100 ml", "url": format!("https://www.{shop}/gray-ash/"), "snippet": text, "lastUpdated": "2026-11-20" }] })
}

fn listed(pages: &[String], offers: Value) -> Value {
    json!({ "type": "text", "text": js::json(&json!({ "pages": pages, "offers": offers })) })
}

fn offer(shop: &str) -> String {
    format!("https://www.{shop}/gray-ash/")
}

fn whole(content: Vec<Vec<Value>>) -> Value {
    json!({ "content": content.concat(), "finishReason": stop(), "usage": usage(), "warnings": [] })
}

fn header<'a>(sent: &'a Sent, name: &str) -> &'a str {
    sent.headers.iter().find(|(header, _)| header == name).map_or("", |(_, value)| value)
}

#[test]
fn one_search_is_one_request_the_model_named_the_search_tool_set_for_the_markets_country_the_question_and_a_list_asked_for() {
    set_up();
    rt::run_paused(async {
        let sent = answering(vec![replied(whole(vec![
            searched(1, page_of("shop.example", "100 ml 20,29 € Auf Lager")),
            vec![listed(&[offer("shop.example")], json!([]))],
        ]))]);
        let answer = leads(ask()).await.unwrap();
        let sent = sent.borrow();
        assert_eq!(sent.len(), 1);
        let request = &sent[0];
        assert_eq!(request.url, "https://ai-gateway.vercel.sh/v4/ai/language-model");
        assert_eq!(request.method, net::Method::Post);
        assert_eq!(header(request, "authorization"), format!("Bearer {KEY}"));
        assert_eq!(header(request, "ai-language-model-id"), MODEL);
        assert_eq!(
            request.body["tools"],
            json!([{ "type": "provider", "name": "search", "id": "gateway.perplexity_search", "args": { "maxResults": 10, "country": "DE", "maxTokensPerPage": 600 } }])
        );
        let asked: Vec<String> = request.body["prompt"]
            .as_array()
            .unwrap()
            .iter()
            .map(|message| message["content"].as_array().unwrap().iter().map(|part| part["text"].as_str().unwrap()).collect())
            .collect();
        assert!(
            asked
                .join("\n")
                .contains("Find product pages where online shops in the European Union sell a new bottle of the perfume \"Maison Alhambra Gray Ash\"")
        );
        assert_eq!(request.body["responseFormat"]["type"], "json");
        assert_eq!(request.body["responseFormat"]["schema"]["properties"].as_object().unwrap().keys().collect::<Vec<_>>(), ["pages"]);
        assert_eq!(request.body["responseFormat"]["schema"]["properties"]["pages"]["items"]["type"], "string");
        assert_eq!(answer.addresses, [offer("shop.example")]);
        assert_eq!(answer.searches, Some(1));
        assert_eq!(answer.tokens, Some(1280.0));
    });
}

#[test]
fn for_the_us_market_the_search_is_made_as_from_the_united_states() {
    set_up();
    rt::run_paused(async {
        let sent = answering(vec![replied(whole(vec![searched(1, json!({ "id": "s", "results": [] })), vec![listed(&[], json!([]))]]))]);
        let answer = leads(WebAsk { sold: sold(), market: Market::Us }).await.unwrap();
        assert_eq!(sent.borrow()[0].body["tools"][0]["args"]["country"], "US");
        assert!(sent.borrow()[0].text.contains("online shops in the United States"));
        // A search that found no page is an answer: nothing on the web
        assert_eq!(answer.searches, Some(1));
        assert!(answer.addresses.is_empty());
    });
}

#[test]
fn several_searches_in_one_answer_are_read_together() {
    set_up();
    rt::run_paused(async {
        let sent = answering(vec![replied(whole(vec![
            searched(1, page_of("shop-a.example", "100 ml 20,29 €")),
            searched(2, page_of("shop-b.example", "100 ml 22,00 €")),
            vec![listed(&[offer("shop-a.example"), offer("shop-b.example")], json!([]))],
        ]))]);
        let answer = leads(ask()).await.unwrap();
        assert_eq!(answer.searches, Some(2));
        assert_eq!(answer.addresses, [offer("shop-a.example"), offer("shop-b.example")]);
        assert_eq!(sent.borrow().len(), 1);
    });
}

#[test]
fn a_search_tool_that_reports_a_failure_is_a_failure_though_the_model_answers_with_an_empty_list_every_search_rests() {
    set_up();
    rt::run_paused(async {
        answering(vec![replied(whole(vec![
            searched(1, json!({ "error": "rate_limit", "statusCode": 429, "message": "slow down" })),
            vec![listed(&[], json!([]))],
        ]))]);
        let raw = leads(ask()).await.unwrap_err();
        assert_eq!(raw.name, "SearchFailed");
        assert_eq!(raw.kind.as_deref(), Some("rate_limit"));
        // Through the paced search: nothing is handed on as "none"
        assert!(discover(ask()).await.unwrap_err().is_source_busy());
        assert!(wait_for().unwrap() > 9 * 60);
    });
}

#[test]
fn a_search_the_gateway_marks_as_failed_is_a_failure_also_beside_one_that_worked_nothing_is_handed_on_as_none() {
    set_up();
    rt::run_paused(async {
        answering(vec![replied(whole(vec![
            searched(1, page_of("shop-a.example", "100 ml 20,29 €")),
            failed_search(2, json!({ "error": "api_error", "statusCode": 503, "message": "the search is down" })),
            vec![listed(&[], json!([]))],
        ]))]);
        let beside = leads(ask()).await.unwrap_err();
        assert_eq!(beside.name, "SearchFailed");
        assert_eq!(beside.kind.as_deref(), Some("api_error"));
        assert_eq!(beside.status_code, Some(503.0));
        // The only search failed: that is the tool's trouble, not an answer from memory
        logger::captured();
        answering(vec![replied(whole(vec![failed_search(1, json!({ "error": "gateway_rate_limit", "message": "too many" })), vec![listed(&[], json!([]))]]))]);
        assert!(discover(ask()).await.unwrap_err().is_source_busy());
        assert!(wait_for().unwrap() > 9 * 60);
        let said = warned();
        assert!(said[0].contains("SearchFailed") && said[0].contains("gateway_rate_limit"), "{said:?}");
    });
}

#[test]
fn a_failed_search_that_says_nothing_a_program_can_read_still_fails_the_search() {
    set_up();
    rt::run_paused(async {
        answering(vec![replied(json!({ "content": [
            { "type": "tool-call", "toolCallId": "call-1", "toolName": "search", "input": "{\"query\":\"x\"}", "providerExecuted": true },
            { "type": "tool-result", "toolCallId": "call-1", "toolName": "search", "result": "upstream exploded", "isError": true, "providerExecuted": true },
            listed(&[], json!([])),
        ], "finishReason": stop(), "usage": usage(), "warnings": [] }))]);
        let err = leads(ask()).await.unwrap_err();
        assert_eq!(err.name, "SearchFailed");
        assert_eq!(err.kind.as_deref(), Some("unreadable"));
    });
}

#[test]
fn a_search_that_runs_out_of_its_time_rests_every_search_and_is_handed_on_as_that_searchs_failure() {
    set_up();
    rt::run_paused(async {
        let sent = answering(vec![Reply::Hangs]);
        let err = discover(ask()).await.unwrap_err();
        assert!(!err.is_source_busy());
        assert_eq!(err, Error::of(ErrorKind::SearchFailed, "TimeoutError"));
        assert!(wait_for().unwrap() > 9 * 60);
        assert_eq!(sent.borrow().len(), 1);
    });
}

#[test]
fn an_answer_from_memory_without_a_search_is_that_searchs_own_failure() {
    set_up();
    rt::run_paused(async {
        answering(vec![replied(whole(vec![vec![listed(&[offer("shop.example")], json!([]))]]))]);
        let err = discover(ask()).await.unwrap_err();
        assert_eq!(err.message(), "NoSearchMade: the model answered without searching");
        assert_eq!(wait_for().unwrap(), 0);
    });
}

#[test]
fn an_answer_that_is_no_list_is_that_searchs_own_failure() {
    set_up();
    rt::run_paused(async {
        answering(vec![replied(whole(vec![
            searched(1, page_of("shop.example", "100 ml 20,29 €")),
            vec![json!({ "type": "text", "text": "I could not find any offers." })],
        ]))]);
        let err = discover(ask()).await.unwrap_err();
        assert_eq!(err.message(), "AI_NoObjectGeneratedError");
        assert_eq!(wait_for().unwrap(), 0);
        // ...and so is a search the gateway handed back unfinished
        let sent = answering(vec![replied(
            json!({ "content": searched(1, page_of("shop.example", "100 ml 20,29 €")), "finishReason": { "unified": "tool-calls", "raw": "tool_calls" }, "usage": usage(), "warnings": [] }),
        )]);
        let unfinished = discover(ask()).await.unwrap_err();
        assert_eq!(unfinished.message(), "AI_NoOutputGeneratedError");
        assert_eq!(sent.borrow().len(), 1);
    });
}

/// The gateway refusing or failing rests every search, after one request and no second try
fn refusing(reply: Reply) {
    set_up();
    rt::run_paused(async {
        let sent = answering(vec![reply]);
        let err = discover(ask()).await.unwrap_err();
        assert!(err.is_source_busy(), "{err:?}");
        assert_eq!(sent.borrow().len(), 1);
        assert!(wait_for().unwrap() > 9 * 60);
        // Said once in the log, without the key
        let said = warned();
        assert_eq!(said.len(), 1);
        assert!(said[0].starts_with("The price search cannot be asked (") && said[0].ends_with("); none for 10 min"), "{said:?}");
        assert!(!said[0].contains(KEY));
        // While it rests nothing is sent
        assert!(discover(ask()).await.is_err());
        assert_eq!(sent.borrow().len(), 1);
    });
}

fn refusal_of(kind: &str, message: &str, status: u16) -> Reply {
    Reply::Answer(status, js::json(&json!({ "error": { "message": message, "type": kind } })))
}

#[test]
fn the_gateway_refusing_or_failing_rests_every_search_after_one_request_and_no_second_try_no_credit_402() {
    refusing(refusal_of("insufficient_funds", "Insufficient credit", 402));
}

#[test]
fn the_gateway_refusing_or_failing_rests_every_search_after_one_request_and_no_second_try_too_many_requests_429() {
    refusing(refusal_of("rate_limit_exceeded", "slow down", 429));
}

#[test]
fn the_gateway_refusing_or_failing_rests_every_search_after_one_request_and_no_second_try_the_gateways_own_failure_503() {
    refusing(refusal_of("internal_server_error", "upstream down", 503));
}

#[test]
fn the_gateway_refusing_or_failing_rests_every_search_after_one_request_and_no_second_try_a_key_it_does_not_accept_401() {
    refusing(refusal_of("authentication_error", "Invalid API key", 401));
}

#[test]
fn the_gateway_refusing_or_failing_rests_every_search_after_one_request_and_no_second_try_not_reaching_it() {
    refusing(Reply::Refused);
}

#[test]
fn nominations_must_be_tool_results_preserve_path_case_and_query_exclude_catalog_sources_and_marketplaces_and_stop_at_twelve() {
    set_up();
    rt::run_paused(async {
        let urls: Vec<String> = (0..14).map(|i| format!("https://shop-{i}.example/Case/{i}?Size=100#part")).collect();
        let excluded: Vec<String> =
            ["https://www.ebay.de/x", "https://www.parfumo.com/x", "https://www.fragrantica.com/x", "http://shop.example/x", "https://localhost/x"]
                .map(str::to_owned)
                .to_vec();
        let results: Vec<Value> = urls.iter().chain(&excluded).map(|url| json!({ "url": url })).collect();
        let nominated = [vec!["https://invented.example/x".to_owned()], excluded, urls.clone()].concat();
        answering(vec![replied(whole(vec![searched(1, json!({ "results": results })), vec![listed(&nominated, json!([]))]]))]);
        let answer = leads(ask()).await.unwrap();
        assert_eq!(answer.addresses, urls[..12].iter().map(|url| url.split('#').next().unwrap().to_owned()).collect::<Vec<_>>());
        assert_eq!(answer.truncated, Some(true));
    });
}

#[test]
fn of_one_retailers_nominated_pages_two_are_read_the_rest_of_the_allowance_goes_to_other_shops() {
    set_up();
    rt::run_paused(async {
        let one: Vec<String> = (0..5).map(|i| format!("https://www.dior.example/c{i}/vanilla-diorama-C{i}.html")).collect();
        let other = "https://other.example/vanilla-diorama".to_owned();
        let all = [one.clone(), vec![other.clone()]].concat();
        answering(vec![replied(whole(vec![
            searched(1, json!({ "results": all.iter().map(|url| json!({ "url": url })).collect::<Vec<_>>() })),
            vec![listed(&all, json!([]))],
        ]))]);
        let answer = leads(ask()).await.unwrap();
        assert_eq!(answer.addresses, [one[0].clone(), one[1].clone(), other]);
        assert_eq!(answer.truncated, Some(false));
    });
}

#[test]
fn retains_the_tool_snippets_without_accepting_model_supplied_offers() {
    set_up();
    rt::run_paused(async {
        let url = offer("shop.example");
        let sent = answering(vec![replied(whole(vec![
            searched(1, page_of("shop.example", "100 ml 20,29 €")),
            vec![listed(std::slice::from_ref(&url), json!([{ "url": url, "ml": 100, "price": 999, "currency": "EUR" }]))],
        ]))]);
        let answer = leads(ask()).await.unwrap();
        assert_eq!(answer.addresses, std::slice::from_ref(&url));
        assert_eq!(
            answer.pages.get(&url),
            Some(&vec![SearchEvidence { title: "Maison Alhambra Gray Ash Eau de Parfum 100 ml".to_owned(), snippet: "100 ml 20,29 €".to_owned() }])
        );
        assert_eq!(sent.borrow()[0].body["responseFormat"]["schema"]["properties"].as_object().unwrap().keys().collect::<Vec<_>>(), ["pages"]);
        assert!(sent.borrow()[0].text.contains("at most two searches"));
    });
}

#[test]
fn logs_searches_and_tokens_even_when_the_tool_fails_or_output_is_invalid() {
    set_up();
    rt::run_paused(async {
        let logged = || logger::captured_at(Level::Info).pop().unwrap();
        answering(vec![replied(whole(vec![searched(1, json!({ "error": "rate_limit" })), vec![listed(&[], json!([]))]]))]);
        leads(ask()).await.unwrap_err();
        assert_eq!(logged(), r#"Price search gateway call {"outcome":"failed","searches":1,"tokens":1280}"#);
        answering(vec![replied(whole(vec![searched(1, page_of("shop.example", "100 ml 20 EUR")), vec![json!({ "type": "text", "text": "invalid" })]]))]);
        leads(ask()).await.unwrap_err();
        assert_eq!(logged(), r#"Price search gateway call {"outcome":"failed","searches":1,"tokens":1280}"#);
        answering(vec![Reply::Hangs]);
        leads(ask()).await.unwrap_err();
        assert_eq!(logged(), r#"Price search gateway call {"outcome":"failed","searches":null,"tokens":null}"#);
        answering(vec![replied(whole(vec![searched(1, json!({ "results": [] })), vec![listed(&[], json!([]))]]))]);
        leads(ask()).await.unwrap();
        assert_eq!(logged(), r#"Price search gateway call {"outcome":"answered","searches":1,"tokens":1280}"#);
    });
}

// ---------- what this module had to decide ----------

#[test]
fn the_key_is_in_no_log_line_and_in_no_failure_whatever_the_gateway_answers() {
    set_up();
    rt::run_paused(async {
        for reply in [
            Reply::Answer(401, js::json(&json!({ "error": { "message": format!("Invalid API key {KEY} provided"), "type": "authentication_error" } }))),
            Reply::Answer(500, format!("the key {KEY} is not accepted")),
            Reply::Answer(200, format!("{{\"echo\":\"{KEY}\"}}")),
            Reply::Refused,
        ] {
            forget();
            answering(vec![reply]);
            let failure = leads(ask()).await.unwrap_err();
            assert!(!format!("{failure:?}").contains(KEY));
            let err = discover(ask()).await.unwrap_err();
            assert!(!err.message().contains(KEY));
        }
        assert!(logger::captured().iter().all(|(_, line)| !line.contains(KEY)));
    });
}

#[test]
fn without_a_key_the_search_itself_fails_as_one_the_gateway_would_not_accept_and_nothing_is_sent() {
    set_up();
    with_key(None);
    rt::run_paused(async {
        let sent = answering(vec![Reply::Refused]);
        let failure = leads(ask()).await.unwrap_err();
        assert_eq!(failure.name, "GatewayAuthenticationError");
        assert!(sent.borrow().is_empty());
    });
}

#[test]
fn a_key_the_gateway_does_not_accept_is_named_as_the_sdk_names_it_in_production() {
    set_up();
    let mut settings = Config { price_search: PriceSearch { key: Some(KEY.to_owned()), model: MODEL.to_owned() }, ..Config::defaults() };
    settings.api.environment = Environment::Production;
    config::set(settings);
    rt::run_paused(async {
        answering(vec![refusal_of("authentication_error", "Invalid API key", 401)]);
        assert!(discover(ask()).await.unwrap_err().is_source_busy());
        assert_eq!(warned(), ["The price search cannot be asked (GatewayError); none for 10 min"]);
    });
}

#[test]
fn half_a_character_pair_in_an_answer_is_read_as_the_sign_for_what_cannot_be_read() {
    // A high half alone, a whole pair, a backslash before a "u", a low half and a high half
    let given = ["{\"a\":\"", "\\ud83d x ", "\\ud83d\\ude00 ", "\\\\ud83d ", "\\udc00", "\\ud83d", "\"}"].concat();
    let read = ["{\"a\":\"", "\\ufffd x ", "\\ud83d\\ude00 ", "\\\\ud83d ", "\\ufffd", "\\ufffd", "\"}"].concat();
    assert_eq!(without_lone_halves(&given), read);
    assert_eq!(parse_json(&given), Some(json!({ "a": "\u{fffd} x \u{1f600} \\ud83d \u{fffd}\u{fffd}" })));
    assert_eq!(parse_json(r#"{"a":1,"__proto__":{}}"#), None);
}

#[test]
fn an_objects_keys_are_written_in_the_order_javascript_keeps_them() {
    assert_eq!(
        js::json(&js_order(json!({ "b": 1, "10": 2, "2": { "z": 1, "1": 2 }, "01": 3, "4294967295": 4, "4294967294": 5, "-1": 6 }))),
        r#"{"2":{"1":2,"z":1},"10":2,"4294967294":5,"b":1,"01":3,"4294967295":4,"-1":6}"#
    );
}

// ---------- the golden files ----------

#[derive(Debug, Deserialize, PartialEq)]
struct Named {
    domain: Option<String>,
    without: Option<String>,
}

#[test]
fn registrable_domains_are_those_tldts_answers() {
    check(include_str!("../../tests/golden/web_discovery/registrable.json"), 11000, |host: &String| {
        let found = registrable(host);
        Named { domain: found.map(|name| name.domain.to_owned()), without: found.map(|name| name.without_suffix.to_owned()) }
    });
}

#[test]
fn addresses_are_kept_and_written_as_the_typescript_does() {
    config::set(Config::defaults());
    check(include_str!("../../tests/golden/web_discovery/address.json"), 2500, |raw: &String| address(raw));
}

#[derive(Debug, Deserialize, PartialEq)]
struct ChosenPages {
    addresses: Vec<String>,
    truncated: bool,
}

#[test]
fn the_pages_chosen_are_those_the_typescript_chooses() {
    check(include_str!("../../tests/golden/web_discovery/choose_pages.json"), 600, |nominated: &Vec<String>| {
        let chosen = choose_pages(nominated);
        ChosenPages { addresses: chosen.addresses, truncated: chosen.truncated }
    });
}

#[derive(Debug, Deserialize)]
struct SoldAs {
    house: String,
    name: String,
    version: Option<String>,
}

impl SoldAs {
    fn sold(&self) -> Sold {
        Sold { house: self.house.clone(), name: self.name.clone(), version: self.version.clone() }
    }
}

#[derive(Debug, Deserialize)]
struct Asked {
    sold: SoldAs,
    shops: String,
}

#[test]
fn the_question_is_the_typescripts_word_for_word() {
    check(include_str!("../../tests/golden/web_discovery/question.json"), 48, |asked: &Asked| question(&asked.sold.sold(), &asked.shops));
}

fn pages_as_json(pages: &IndexMap<String, Vec<SearchEvidence>>) -> Value {
    pages
        .iter()
        .map(|(at, said)| json!([at, said.iter().map(|evidence| json!({ "title": evidence.title, "snippet": evidence.snippet })).collect::<Vec<_>>()]))
        .collect()
}

#[test]
fn search_results_are_read_as_the_typescript_reads_them() {
    check(include_str!("../../tests/golden/web_discovery/read_result.json"), 1500, |outputs: &Vec<Value>| {
        let mut pages = IndexMap::new();
        let read: Vec<Value> = outputs
            .iter()
            .map(|output| match read_result(Some(output), &mut pages) {
                Ok(()) => Value::Null,
                Err(failure) => json!({ "kind": failure.kind, "statusCode": failure.status_code.map(js::num), "message": failure.message }),
            })
            .collect();
        json!({ "read": read, "pages": pages_as_json(&pages) })
    });
}

/// An error as the golden file describes one
fn failure_of(spec: &Value) -> Failure {
    if let Some(tool) = spec.get("searchFailed") {
        return Failure::search_failed(tool["kind"].as_str().unwrap(), tool["statusCode"].as_f64());
    }
    let mut failure = Failure::named(spec["name"].as_str().unwrap(), spec["message"].as_str().unwrap());
    failure.status_code = spec.get("statusCode").and_then(Value::as_f64);
    failure.code = spec.get("code").and_then(Value::as_str).map(Into::into);
    failure.inside = spec.get("inside").and_then(Value::as_array).map(|inside| inside.iter().map(failure_of).collect()).unwrap_or_default();
    failure
}

fn log_as_json() -> Value {
    logger::captured().into_iter().map(|(level, line)| json!([level.name(), line])).collect()
}

#[test]
fn failures_come_to_what_they_come_to_in_the_typescript() {
    set_up();
    rt::run_paused(async {
        let cases = read::<Value, Value>(include_str!("../../tests/golden/web_discovery/failures.json"));
        assert!(cases.len() >= 1500);
        let mut wrong = Vec::new();
        for case in &cases {
            forget();
            logger::captured();
            let failure = failure_of(&case.input);
            finding(Err(failure.clone()));
            let outcome = match discover(ask()).await {
                Ok(_) => "answered".to_owned(),
                Err(err) if err.is_source_busy() => "busy".to_owned(),
                Err(err) if err == Error::of(ErrorKind::SearchFailed, said(&failure)) => "own".to_owned(),
                Err(err) => format!("other: {err:?}"),
            };
            let got = json!({ "said": said(&failure), "outcome": outcome, "wait": wait_for().unwrap(), "log": log_as_json() });
            if got != case.output {
                wrong.push(format!("{}\n   here: {got}\n  there: {}", case.input, case.output));
            }
        }
        assert!(wrong.is_empty(), "{} of {} differ, the first:\n{}", wrong.len(), cases.len(), wrong[..wrong.len().min(8)].join("\n"));
    });
}

#[test]
fn a_search_sends_what_the_sdk_sent() {
    let cases = read::<Value, Value>(include_str!("../../tests/golden/web_discovery/requests.json"));
    assert!(cases.len() >= 6);
    for case in &cases {
        set_up();
        config::set(Config {
            price_search: PriceSearch { key: Some(KEY.to_owned()), model: case.input["model"].as_str().unwrap().to_owned() },
            ..Config::defaults()
        });
        let sold: SoldAs = serde_json::from_value(case.input["sold"].clone()).unwrap();
        let market = if case.input["market"] == "us" { Market::Us } else { Market::Eu };
        rt::run_paused(async {
            let sent = answering(vec![replied(whole(vec![searched(1, json!({ "results": [] })), vec![listed(&[], json!([]))]]))]);
            leads(WebAsk { sold: sold.sold(), market }).await.unwrap();
            let sent = sent.borrow();
            let there = &case.output;
            assert_eq!(sent.len(), 1);
            assert_eq!(sent[0].url, there["url"].as_str().unwrap());
            assert_eq!((sent[0].method, there["method"].as_str().unwrap()), (net::Method::Post, "POST"));
            // Every header the SDK sent, with the key in its place, and no other
            let mut here: Vec<(String, String)> = sent[0].headers.clone();
            let mut expected: Vec<(String, String)> =
                there["headers"].as_object().unwrap().iter().map(|(name, value)| (name.clone(), value.as_str().unwrap().replace("<key>", KEY))).collect();
            here.sort();
            expected.sort();
            assert_eq!(here, expected);
            // The body, key for key and in the SDK's order
            assert_eq!(sent[0].body, there["body"]);
            assert_eq!(sent[0].text, js::json(&there["body"]));
        });
    }
}

/// What the corpus says the gateway's stand-in does
fn reply_of(spec: &Value) -> Reply {
    match (spec.get("fails").and_then(Value::as_str), spec.get("hangs")) {
        (Some("refused"), _) => Reply::Refused,
        (Some(_), _) => Reply::NoConnection,
        (None, Some(_)) => Reply::Hangs,
        (None, None) => Reply::Answer(u16::try_from(spec["status"].as_u64().unwrap()).unwrap(), spec["body"].as_str().unwrap().to_owned()),
    }
}

/// Whether the SDK told the model, in a request after the first, that what it gave the
/// search tool is not what the tool takes: in V8's and zod's own words, which this module
/// does not write. It ends such a search at once as the failure of the tool that the
/// TypeScript made of it in the end, unless a later answer failed in another way.
fn told_in_words_not_written_here(requests: &[Value]) -> bool {
    requests.iter().skip(1).any(|request| js::json(request).contains("AI_InvalidToolInputError"))
}

#[test]
fn answers_of_the_gateway_are_read_as_the_sdk_and_the_typescript_read_them() {
    let cases = read::<Value, Value>(include_str!("../../tests/golden/web_discovery/answers.json"));
    assert!(cases.len() >= 800);
    let (mut wrong, mut ended_early, mut uncounted) = (Vec::new(), 0, 0);
    for case in &cases {
        set_up();
        let replies: Vec<Reply> = case.input["replies"].as_array().unwrap().iter().map(reply_of).collect();
        let there = &case.output;
        let asked_for = there["requests"].as_array().unwrap();
        rt::run_paused(async {
            let mut replies = replies;
            replies.push(Reply::Answer(500, "the corpus has no further reply".to_owned()));
            let sent = answering(replies);
            let handed = match discover(ask()).await {
                Ok(answer) => {
                    json!({ "answered": { "addresses": answer.addresses, "truncated": answer.truncated, "pages": pages_as_json(&answer.pages), "searches": answer.searches, "tokens": answer.tokens.map(js::num) } })
                }
                Err(err) if err.is_source_busy() => json!({ "busy": true }),
                Err(err) => json!({ "failed": err.message() }),
            };
            let sent: Vec<Value> = sent.borrow().iter().map(|request| request.body.clone()).collect();
            let got = json!({ "requests": sent, "handed": handed, "wait": wait_for().unwrap(), "log": log_as_json() });
            if told_in_words_not_written_here(asked_for) {
                // The requests up to there are the SDK's, and the search ends as the tool's failure
                ended_early += 1;
                let unreadable =
                    got["log"].as_array().unwrap().iter().any(|line| line[1].as_str().unwrap().contains("(SearchFailed: the search tool failed (unreadable))"));
                if sent[..] != asked_for[..sent.len()] || handed != json!({ "busy": true }) || !unreadable {
                    wrong.push(format!("{}\n   here: {got}", case.input["name"]));
                }
            } else if tokens_that_are_no_numbers(&case.input["replies"]) {
                // JavaScript adds such totals as words ("0" + "x" + 80); here they are not counted
                uncounted += 1;
                if without_tokens(&got) != without_tokens(there) {
                    wrong.push(format!("{}\n   here: {got}\n  there: {there}", case.input["name"]));
                }
            } else if got != *there || sent.iter().map(js::json).ne(asked_for.iter().map(js::json)) {
                let which = ["requests", "handed", "wait", "log"].into_iter().filter(|key| got[key] != there[key]).collect::<Vec<_>>().join(", ");
                let part = |all: &Value| ["handed", "wait", "log"].into_iter().map(|key| js::take(&all[key].to_string(), 300)).collect::<Vec<_>>().join(" ");
                wrong.push(format!(
                    "{} ({which})\n   here: {}\n  there: {}\n  given: {}",
                    case.input["name"],
                    part(&got),
                    part(there),
                    js::take(&case.input["replies"].to_string(), 1200)
                ));
            }
        });
    }
    assert!(wrong.is_empty(), "{} of {} differ, the first:\n{}", wrong.len(), cases.len(), wrong[..wrong.len().min(30)].join("\n"));
    assert!(ended_early <= 3, "more searches than known end early: {ended_early}");
    assert!(uncounted <= 40, "more answers than known count tokens that are no numbers: {uncounted}");
}

/// Whether an answer among these gives a total of tokens that is no number: the gateway
/// never does, and JavaScript then adds words where the Rust counts nothing.
fn tokens_that_are_no_numbers(replies: &Value) -> bool {
    replies.as_array().unwrap().iter().filter_map(|reply| serde_json::from_str::<Value>(reply["body"].as_str()?).ok()).any(|body| {
        ["inputTokens", "outputTokens"].into_iter().any(|key| body["usage"][key].get("total").is_some_and(|total| !(total.is_number() || total.is_null())))
    })
}

/// What a search came to, without its tokens: neither in the answer nor in the log.
fn without_tokens(all: &Value) -> Value {
    let mut all = all.clone();
    if let Some(tokens) = all["handed"].get_mut("answered").and_then(|answer| answer.get_mut("tokens")) {
        *tokens = Value::Null;
    }
    for line in all["log"].as_array_mut().unwrap() {
        let words = line[1].as_str().unwrap();
        if let Some(at) = words.find(",\"tokens\":") {
            line[1] = json!(words[..at]);
        }
    }
    all
}

// ---------- found in review: a search nobody waits for ----------

#[test]
fn a_search_that_was_asked_for_is_made_and_a_refusal_rests_every_search_whether_or_not_anyone_waits_for_it() {
    set_up();
    rt::run_paused(async {
        let asked = Rc::new(Cell::new(0));
        let counted = asked.clone();
        leads_stand_in(move |_| {
            counted.set(counted.get() + 1);
            async {
                rt::sleep(1000).await;
                Err(Failure::named("GatewayError", "Insufficient credit").status(402))
            }
        });
        // Asked for, and the answer never waited for
        drop(discover(ask()));
        rt::advance(2000).await;
        let never_waited_for = (requests(), asked.get(), pace().paused().unwrap());
        forget();
        // Asked for, and the one who waited gave up before the gateway answered
        assert!(rt::timeout(10, discover(ask())).await.is_none());
        rt::advance(2000).await;
        let given_up = (requests(), asked.get(), pace().paused().unwrap());
        assert_eq!((never_waited_for, given_up), ((1, 1, true), (1, 2, true)));
    });
}
