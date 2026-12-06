//! Tests of web_prices.rs. The TypeScript had no test of webPrices.ts alone (its searches
//! are those of tests/catalog/webSearch.test.ts, through the service): here are whole
//! searches replayed against the TypeScript under a clock that stands still, from the
//! question to the rows stored (tools/golden/web_prices.cjs), and the rules of `search`
//! one by one.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, VecDeque};

use indexmap::IndexMap;
use serde::Deserialize;

use super::*;
use crate::catalog::catalog::{self, raw_db};
use crate::catalog::normalize::normalize_text;
use crate::catalog::prices::{self, Rates, Via};
use crate::catalog::text_cases::read;
use crate::catalog::upstream::{PageResponse, transport};
use crate::catalog::web_discovery::{SearchEvidence, hostname};
use crate::catalog::web_pages::{get_stand_in, lookup_stand_in, read_pages_stand_in};
use crate::config::{self, Config, PriceSearch};
use crate::errors::Error;
use crate::logger::{self, Level};
use crate::{database, rt};

const KEY: &str = "test-key-that-is-long-enough-0123456789";

/// A database in memory with the catalog's tables, a key for the search, no gap between a
/// host's requests, a resolver that names a public address, and the log kept.
fn set_up() {
    database::initialize_in_memory();
    catalog::init_catalog().unwrap();
    config::set(Config { price_search: PriceSearch { key: Some(KEY.to_owned()), model: "google/gemini-3.7-flash".to_owned() }, ..Config::defaults() });
    transport::set_no_gap(true);
    lookup_stand_in(|_host| async { Ok(vec!["93.184.216.34".parse().unwrap()]) });
    logger::capture();
}

fn sauvage() -> SearchAsk {
    SearchAsk {
        sold: Sold { house: "Dior".to_owned(), name: "Sauvage".to_owned(), version: Some("Eau de Toilette".to_owned()) },
        market: Market::Eu,
        names: Rc::new(|text: &str| text.contains("Sauvage") && !text.contains("Elixir")),
        knows_house: Rc::new(|brand: &str| brand == "Chanel"),
    }
}

/// A shop's page with one product record
fn product(name: &str, price: &str, currency: &str) -> String {
    format!(
        r#"<html><head><script type="application/ld+json">{{"@context":"https://schema.org","@type":"Product","name":"{name}","brand":{{"@type":"Brand","name":"Dior"}},"offers":{{"@type":"Offer","price":"{price}","priceCurrency":"{currency}","availability":"https://schema.org/InStock"}}}}</script></head></html>"#
    )
}

fn found(addresses: &[&str]) -> Searched {
    Searched { addresses: addresses.iter().map(|&at| at.to_owned()).collect(), searches: Some(1), tokens: Some(1200.0), ..Searched::default() }
}

/// The search stood in for: it answers `searched`, every time.
fn the_search_finds(searched: Searched) {
    leads_stand_in(move |_ask| {
        let searched = searched.clone();
        async move { Ok(searched) }
    });
}

/// The shops stood in for: no robots.txt anywhere, and `page` for every address else.
fn the_shops_answer(page: impl Fn(&str) -> Result<PageResponse> + 'static) {
    get_stand_in(move |url, _seconds| {
        let answer = if url.ends_with("/robots.txt") { Ok(PageResponse { status: 404, body: String::new(), redirect: String::new() }) } else { page(&url) };
        async move { answer }
    });
}

fn page(status: u16, body: &str) -> Result<PageResponse> {
    Ok(PageResponse { status, body: body.to_owned(), redirect: String::new() })
}

fn quoted(title: &str, snippet: &str) -> Vec<SearchEvidence> {
    vec![SearchEvidence { title: title.to_owned(), snippet: snippet.to_owned() }]
}

#[test]
fn a_search_reads_the_pages_named_and_hands_on_the_offers_of_the_perfume() {
    set_up();
    rt::run(async {
        the_search_finds(found(&["https://shop.example/p/sauvage", "https://other.example/p/elixir"]));
        the_shops_answer(|url| {
            page(
                200,
                &if url.contains("elixir") {
                    product("Dior Sauvage Elixir 60 ml", "150.00", "EUR")
                } else {
                    product("Dior Sauvage Eau de Toilette 100 ml", "89.90", "EUR")
                },
            )
        });
        let reading = search(sauvage()).await.unwrap();
        assert_eq!(reading.status(), "found");
        assert_eq!(
            reading.offers(),
            [Offer {
                shop: "shop.example".to_owned(),
                ml: 100.0,
                price: 89.9,
                currency: "EUR".to_owned(),
                link: Some("https://shop.example/p/sauvage".to_owned()),
                title: Some("Dior Sauvage Eau de Toilette 100 ml".to_owned()),
                verified: None
            }]
        );
        assert_eq!(*reading.report(), SearchReport { searches: Some(1), tokens: Some(1200.0), discovered: 2, answered: 2, unread: 0, refused: 1 });
    });
}

#[test]
fn no_offer_is_none_when_every_page_was_read_and_unread_when_one_was_not() {
    set_up();
    rt::run(async {
        the_search_finds(found(&["https://shop.example/p/elixir", "https://gone.example/p/sauvage"]));
        the_shops_answer(|url| if url.contains("gone.example") { page(404, "") } else { page(200, &product("Dior Sauvage Elixir 60 ml", "150.00", "EUR")) });
        let reading = search(sauvage()).await.unwrap();
        assert_eq!(
            reading,
            SearchReading::None { report: SearchReport { searches: Some(1), tokens: Some(1200.0), discovered: 2, answered: 1, unread: 0, refused: 2 } }
        );
        assert!(reading.offers().is_empty());
        // A page that would not show is no answer yet
        the_shops_answer(|url| if url.contains("gone.example") { page(503, "") } else { page(200, &product("Dior Sauvage Elixir 60 ml", "150.00", "EUR")) });
        let reading = search(sauvage()).await.unwrap();
        assert_eq!(
            reading,
            SearchReading::Unread { report: SearchReport { searches: Some(1), tokens: Some(1200.0), discovered: 2, answered: 1, unread: 1, refused: 1 } }
        );
        // Nor is a search that named no page at all anything but none
        the_search_finds(found(&[]));
        assert_eq!(search(sauvage()).await.unwrap().status(), "none");
    });
}

#[test]
fn a_list_of_pages_cut_short_is_a_search_not_read_in_full() {
    set_up();
    rt::run(async {
        the_search_finds(Searched { truncated: Some(true), ..found(&["https://shop.example/p/elixir"]) });
        the_shops_answer(|_| page(200, &product("Dior Sauvage Elixir 60 ml", "150.00", "EUR")));
        let reading = search(sauvage()).await.unwrap();
        assert_eq!(reading.status(), "unread");
        assert_eq!(reading.report().unread, 1);
        the_search_finds(Searched { truncated: Some(false), ..found(&["https://shop.example/p/elixir"]) });
        assert_eq!(search(sauvage()).await.unwrap().status(), "none");
    });
}

#[test]
fn what_search_results_quote_counts_only_where_no_page_confirmed_a_price() {
    set_up();
    rt::run(async {
        // Two shops that will not be read, whose search results agree on a price, and one that records the product
        let mut results = IndexMap::new();
        results.insert("https://wall.example/p/sauvage".to_owned(), quoted("Dior Sauvage Eau de Toilette", "100 ml 95 EUR"));
        results.insert("https://curtain.example/p/sauvage".to_owned(), quoted("Dior Sauvage Eau de Toilette", "100 ml 100 EUR"));
        the_search_finds(Searched {
            pages: results,
            ..found(&["https://wall.example/p/sauvage", "https://curtain.example/p/sauvage", "https://shop.example/p/sauvage"])
        });
        the_shops_answer(
            |url| if url.contains("shop.example") { page(200, &product("Dior Sauvage Eau de Toilette 100 ml", "89.90", "EUR")) } else { page(503, "") },
        );
        // What a page records is what is kept
        let reading = search(sauvage()).await.unwrap();
        let shops: Vec<(&str, Option<bool>)> = reading.offers().iter().map(|offer| (offer.shop.as_str(), offer.verified)).collect();
        assert_eq!(shops, [("shop.example", None)]);
        assert_eq!(reading.report().unread, 2);
        // No page can be read: the quotes are all there is, and say that they are quotes
        the_shops_answer(|_| page(503, ""));
        let reading = search(sauvage()).await.unwrap();
        let shops: Vec<(&str, f64, Option<bool>)> = reading.offers().iter().map(|offer| (offer.shop.as_str(), offer.price, offer.verified)).collect();
        assert_eq!(shops, [("curtain.example", 100.0, Some(false)), ("wall.example", 95.0, Some(false))]);
        assert_eq!(reading.report().unread, 3);
        // Written as the TypeScript stored a quote: size and price first
        assert_eq!(
            js::json(&reading.offers()[..1]),
            r#"[{"ml":100,"price":100,"currency":"EUR","shop":"curtain.example","link":"https://curtain.example/p/sauvage","title":"Dior Sauvage Eau de Toilette","verified":false}]"#
        );
        // A page that answered without the perfume takes its quote with it, and one shop's word is not enough
        the_shops_answer(|url| if url.contains("wall.example") { page(200, &product("Dior Sauvage Elixir 60 ml", "150.00", "EUR")) } else { page(503, "") });
        let reading = search(sauvage()).await.unwrap();
        assert_eq!(reading.status(), "unread");
        assert!(reading.offers().is_empty());
    });
}

#[test]
fn at_most_forty_offers_one_of_each_shop_size_and_price_in_the_order_of_shop_size_and_price() {
    set_up();
    rt::run(async {
        // 45 shops, and the first of them with two storefronts more: one asking the same, one asking more
        let mut addresses: Vec<String> = (0..45).map(|n| format!("https://shop{n:02}.example/p/sauvage")).collect();
        addresses.push("https://www.shop00.example/p/sauvage".to_owned());
        addresses.push("https://www.shop00.example/p/dearer".to_owned());
        the_search_finds(Searched { addresses, ..Searched::default() });
        // Every page stood in for, read in backward order
        read_pages_stand_in(|addresses| async move {
            Ok(addresses
                .into_iter()
                .rev()
                .map(|address| {
                    let html = if address.ends_with("dearer") {
                        product("Dior Sauvage Eau de Toilette 100 ml", "120.00", "EUR")
                    } else if address.contains("//shop00") {
                        [product("Dior Sauvage Eau de Toilette 100 ml", "89.90", "EUR"), product("Dior Sauvage Eau de Toilette 50 ml", "99.00", "EUR")].concat()
                    } else {
                        product("Dior Sauvage Eau de Toilette 100 ml", "89.90", "EUR")
                    };
                    PageReading::Answered { address, html }
                })
                .collect())
        });
        let reading = search(sauvage()).await.unwrap();
        let offers = reading.offers();
        assert_eq!(offers.len(), 40);
        let first: Vec<(&str, f64, f64, Option<&str>)> =
            offers.iter().take(4).map(|offer| (offer.shop.as_str(), offer.ml, offer.price, offer.link.as_deref())).collect();
        assert_eq!(
            first,
            [
                ("shop00.example", 50.0, 99.0, Some("https://shop00.example/p/sauvage")),
                ("shop00.example", 100.0, 89.9, Some("https://shop00.example/p/sauvage")),
                ("shop00.example", 100.0, 120.0, Some("https://www.shop00.example/p/dearer")),
                ("shop01.example", 100.0, 89.9, Some("https://shop01.example/p/sauvage"))
            ]
        );
        assert_eq!(offers.last().unwrap().shop, "shop37.example");
        assert_eq!(reading.report().answered, 47);
    });
}

#[test]
fn offers_in_the_markets_own_currency_are_preferred_to_those_brought_to_it_by_the_rates() {
    set_up();
    rt::run(async {
        raw_db().run("INSERT INTO exchange_rates (base, day, rates, fetched_at) VALUES ('EUR', '2026-12-01', '{\"EUR\":1,\"GBP\":0.8}', 0)", ()).unwrap();
        the_search_finds(found(&["https://shop.example/p/sauvage", "https://shop.co.uk/p/sauvage"]));
        the_shops_answer(|url| {
            page(
                200,
                &if url.contains("co.uk") {
                    product("Dior Sauvage Eau de Toilette 100 ml", "70.00", "GBP")
                } else {
                    product("Dior Sauvage Eau de Toilette 100 ml", "89.90", "EUR")
                },
            )
        });
        let currencies: Vec<String> = search(sauvage()).await.unwrap().offers().iter().map(|offer| offer.currency.clone()).collect();
        assert_eq!(currencies, ["EUR"]);
        // Only the pound is asked: with the day's rates it counts, without them it does not
        the_shops_answer(|_| page(200, &product("Dior Sauvage Eau de Toilette 100 ml", "70.00", "GBP")));
        let currencies: Vec<String> = search(sauvage()).await.unwrap().offers().iter().map(|offer| offer.currency.clone()).collect();
        assert_eq!(currencies, ["GBP", "GBP"]);
        raw_db().run("DELETE FROM exchange_rates", ()).unwrap();
        assert!(search(sauvage()).await.unwrap().offers().is_empty());
    });
}

#[test]
fn a_search_that_cannot_be_made_or_fails_is_the_failure_and_reads_no_page() {
    set_up();
    rt::run(async {
        let asked = Rc::new(Cell::new(0));
        let counted = asked.clone();
        get_stand_in(move |_url, _seconds| {
            counted.set(counted.get() + 1);
            async { page(200, "") }
        });
        // The search's own failure, said as `said` says it
        leads_stand_in(|_ask| async { Err(Failure::no_search_made()) });
        let failed = search(sauvage()).await.unwrap_err();
        assert_eq!(failed.message(), said(&Failure::no_search_made()));
        assert!(!failed.is_source_busy());
        // The gateway refusing: no search for a while, whichever perfume is asked for
        leads_stand_in(|_ask| async { Err(Failure::named("GatewayRateLimitError", "Rate limit exceeded").status(429)) });
        assert!(search(sauvage()).await.unwrap_err().is_source_busy());
        assert_eq!(logger::captured_at(Level::Warn), ["The price search cannot be asked (GatewayRateLimitError (HTTP 429)); none for 10 min"]);
        the_search_finds(found(&["https://shop.example/p/sauvage"]));
        assert!(search(sauvage()).await.unwrap_err().is_source_busy());
        assert!(wait_for().unwrap() > 0);
        // Without a key there is no search at all
        config::set(Config::defaults());
        assert!(!open());
        assert!(search(sauvage()).await.unwrap_err().is_source_busy());
        assert_eq!(asked.get(), 0);
    });
}

#[test]
fn the_search_is_begun_and_its_budget_spent_when_it_is_asked_for_not_when_it_is_waited_for() {
    set_up();
    rt::run(async {
        the_search_finds(found(&[]));
        let spent = || raw_db().get("SELECT COUNT(*) FROM upstream_requests WHERE source = 'price-search'", (), |row| row.get::<_, i64>(0)).unwrap().unwrap();
        let pending = search(sauvage());
        assert_eq!(spent(), 1);
        assert_eq!(pending.await.unwrap().status(), "none");
        assert_eq!(spent(), 1);
        assert_eq!(PER_TEN_MINUTES, 6);
    });
}

#[test]
fn a_database_that_is_busy_while_pages_are_read_is_the_failure() {
    set_up();
    rt::run(async {
        the_search_finds(found(&["https://shop.example/p/sauvage"]));
        read_pages_stand_in(|_addresses| async { Err(Error::of(crate::errors::ErrorKind::DatabaseBusy, "database is locked")) });
        assert!(search(sauvage()).await.unwrap_err().is_database_busy());
    });
}

// ---------- whole searches, replayed ----------

/// When the clock of every replay starts (tools/golden/web-clock.cjs)
const T0: i64 = 1_800_000_000_000;
/// The perfume's row in the catalog, for what is stored
const ID: i64 = 7;

#[derive(Deserialize, Debug)]
struct Replay {
    sold: SoldAs,
    market: Market,
    table: Option<Rates>,
    no_gap: bool,
    names: Rule,
    knows: Vec<String>,
    routes: HashMap<String, VecDeque<Answer>>,
    steps: Vec<Step>,
}

#[derive(Deserialize, Debug)]
struct SoldAs {
    house: String,
    name: String,
    version: Option<String>,
}

/// The generator's stand-in for the catalog: a text names the perfume when it has all of these words and none of those
#[derive(Deserialize, Debug, Clone)]
struct Rule {
    all: Vec<String>,
    none: Vec<String>,
}

impl Rule {
    fn names(&self, said: &str) -> bool {
        let text = format!(" {} ", normalize_text(said));
        self.all.iter().all(|word| text.contains(&format!(" {word} "))) && !self.none.iter().any(|word| text.contains(&format!(" {word} ")))
    }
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
    leads: Leads,
}

/// What the search answers one time, after `ms`
#[derive(Deserialize, Debug, Clone)]
struct Leads {
    ms: u64,
    answer: Option<Found>,
    failure: Option<Failed>,
}

#[derive(Deserialize, Debug, Clone)]
struct Found {
    addresses: Vec<String>,
    pages: Vec<(String, Vec<Said>)>,
    searches: Option<i64>,
    tokens: Option<f64>,
    truncated: Option<bool>,
}

#[derive(Deserialize, Debug, Clone)]
struct Said {
    title: String,
    snippet: String,
}

#[derive(Deserialize, Debug, Clone)]
struct Failed {
    name: String,
    message: Option<String>,
    kind: Option<String>,
    #[serde(rename = "statusCode")]
    status_code: Option<f64>,
    code: Option<String>,
    #[serde(default)]
    inside: Vec<Self>,
}

impl Failed {
    fn failure(&self) -> Failure {
        let mut failure = if self.name == "SearchFailed" {
            Failure::search_failed(self.kind.as_deref().unwrap_or_default(), self.status_code)
        } else {
            let named = Failure::named(&self.name, self.message.clone().unwrap_or_default());
            match self.status_code {
                Some(status) => named.status(status),
                None => named,
            }
        };
        if let Some(code) = &self.code {
            failure = failure.code(code);
        }
        self.inside.iter().fold(failure, |failure, inner| failure.holding(inner.failure()))
    }
}

#[derive(Deserialize, Debug, PartialEq)]
struct Ended {
    outcome: Outcome,
    /// When (since the clock's start), what address, how many seconds allowed
    requests: Vec<(i64, String, f64)>,
    /// How often the search was asked
    asked: usize,
    warnings: Vec<String>,
    took: i64,
    /// upstream_state, by key
    state: Vec<(String, String)>,
    /// upstream_requests, as made
    spent: Vec<(String, i64)>,
    /// web_offers: id, market, offers, seen_at, fetched_at, tried_at, failures
    offers: Vec<(i64, String, Option<String>, Option<i64>, Option<i64>, i64, i64)>,
    /// price_history: id, market, day, ml, price, low, high, shops, currency
    history: Vec<(i64, String, String, f64, f64, f64, f64, i64, String)>,
}

#[derive(Deserialize, Debug, PartialEq)]
#[serde(untagged)]
enum Outcome {
    /// The offers as the JSON they are stored as
    Read {
        status: String,
        offers: Option<String>,
        report: Report,
    },
    Busy {
        busy: bool,
    },
    Failed {
        failed: String,
    },
}

#[derive(Deserialize, Debug, PartialEq)]
struct Report {
    searches: Option<i64>,
    tokens: Option<f64>,
    discovered: usize,
    answered: usize,
    unread: usize,
    refused: usize,
}

fn replay(input: &Replay) -> Vec<Ended> {
    rt::run_paused(async {
        clock::mock(T0);
        for table in ["upstream_state", "upstream_requests", "web_offers", "price_history", "exchange_rates"] {
            raw_db().run(&format!("DELETE FROM {table}"), ()).unwrap();
        }
        if let Some(table) = &input.table {
            raw_db()
                .run("INSERT INTO exchange_rates (base, day, rates, fetched_at) VALUES ('EUR', ?, ?, ?)", (&table.day, js::json(&table.per_euro), T0 / 1000))
                .unwrap();
        }
        transport::set_no_gap(input.no_gap);
        let left = Rc::new(RefCell::new(input.routes.clone()));
        let requests: Rc<RefCell<Vec<(i64, String, f64)>>> = Rc::default();
        let made = requests.clone();
        get_stand_in(move |url, seconds| {
            made.borrow_mut().push((clock::now_ms() - T0, url.clone(), seconds));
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
        let asked = Rc::new(Cell::new(0));
        let script: Rc<RefCell<Option<Leads>>> = Rc::default();
        let (counted, scripted) = (asked.clone(), script.clone());
        leads_stand_in(move |_ask| {
            counted.set(counted.get() + 1);
            let leads = scripted.borrow().clone().expect("a search is asked within a step");
            async move {
                rt::sleep(leads.ms).await;
                match (leads.answer, leads.failure) {
                    (_, Some(failed)) => Err(failed.failure()),
                    (Some(found), None) => Ok(Searched {
                        addresses: found.addresses,
                        pages: found
                            .pages
                            .into_iter()
                            .map(|(url, said)| (url, said.into_iter().map(|said| SearchEvidence { title: said.title, snippet: said.snippet }).collect()))
                            .collect(),
                        searches: found.searches,
                        tokens: found.tokens,
                        truncated: found.truncated,
                    }),
                    (None, None) => panic!("a search answers or fails"),
                }
            }
        });
        let sold = Sold { house: input.sold.house.clone(), name: input.sold.name.clone(), version: input.sold.version.clone() };
        let (rule, houses) = (input.names.clone(), input.knows.clone());
        let ask = SearchAsk {
            sold,
            market: input.market,
            names: Rc::new(move |said: &str| rule.names(said)),
            knows_house: Rc::new(move |brand: &str| houses.contains(&normalize_text(brand))),
        };
        let mut out = Vec::new();
        for step in &input.steps {
            rt::sleep(step.wait).await;
            requests.borrow_mut().clear();
            asked.set(0);
            logger::captured();
            *script.borrow_mut() = Some(step.leads.clone());
            let began = clock::now_ms();
            // As the service does (service.ts, searchOffers)
            let outcome = match search(ask.clone()).await {
                Ok(reading) => {
                    if matches!(reading, SearchReading::Unread { .. }) {
                        prices::store_unread(ID, input.market, Via::Search).unwrap();
                    } else {
                        prices::store(ID, reading.offers(), input.market, Via::Search).unwrap();
                    }
                    let report = reading.report();
                    Outcome::Read {
                        status: reading.status().to_owned(),
                        offers: matches!(reading, SearchReading::Found { .. }).then(|| js::json(reading.offers())),
                        report: Report {
                            searches: report.searches,
                            tokens: report.tokens,
                            discovered: report.discovered,
                            answered: report.answered,
                            unread: report.unread,
                            refused: report.refused,
                        },
                    }
                }
                Err(err) if err.is_source_busy() || err.is_database_busy() => Outcome::Busy { busy: true },
                Err(err) => {
                    prices::store_unread(ID, input.market, Via::Search).unwrap();
                    Outcome::Failed { failed: err.message().to_owned() }
                }
            };
            let db = raw_db();
            out.push(Ended {
                outcome,
                requests: requests.borrow().clone(),
                asked: asked.get(),
                warnings: logger::captured().into_iter().filter(|(level, _)| matches!(level, Level::Warn | Level::Error)).map(|(_, message)| message).collect(),
                took: clock::now_ms() - began,
                state: db.all("SELECT key, CAST(value AS TEXT) FROM upstream_state ORDER BY key", (), |row| Ok((row.get(0)?, row.get(1)?))).unwrap(),
                spent: db.all("SELECT source, at FROM upstream_requests ORDER BY rowid", (), |row| Ok((row.get(0)?, row.get(1)?))).unwrap(),
                offers: db
                    .all("SELECT id, market, offers, seen_at, fetched_at, tried_at, failures FROM web_offers ORDER BY id, market", (), |row| {
                        Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?, row.get(5)?, row.get(6)?))
                    })
                    .unwrap(),
                history: db
                    .all("SELECT id, market, day, ml, price, low, high, shops, currency FROM price_history ORDER BY id, market, day, ml", (), |row| {
                        Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?, row.get(5)?, row.get(6)?, row.get(7)?, row.get(8)?))
                    })
                    .unwrap(),
            });
        }
        out
    })
}

/// The requests of each moment by host: which of two hosts is asked first at one and the
/// same millisecond is the one thing a replay does not promise (web_pages_test.rs says why).
fn by_moment(mut searches: Vec<Ended>) -> Vec<Ended> {
    for search in &mut searches {
        search.requests.sort_by_cached_key(|(at, url, _)| (*at, hostname(url)));
    }
    searches
}

#[test]
fn golden_whole_searches_replayed_find_ask_warn_and_store_as_the_typescript() {
    set_up();
    let cases = read::<Replay, Vec<Ended>>(include_str!("../../tests/golden/web_prices/searches.json"));
    let total = cases.len();
    assert!(total >= 400);
    let mut same_order = 0;
    let mut kinds: HashMap<String, usize> = HashMap::new();
    for (n, case) in cases.into_iter().enumerate() {
        let here = replay(&case.input);
        same_order += usize::from(here == case.output);
        for search in &case.output {
            let kind = match &search.outcome {
                Outcome::Read { status, offers, .. } if offers.as_deref().is_some_and(|offers| offers.contains(r#""verified":false"#)) => {
                    format!("{status}, quoted")
                }
                Outcome::Read { status, .. } => status.clone(),
                Outcome::Busy { .. } => "busy".to_owned(),
                Outcome::Failed { .. } => "failed".to_owned(),
            };
            *kinds.entry(kind).or_default() += 1;
        }
        assert_eq!(by_moment(here), by_moment(case.output), "replay {n}");
    }
    transport::set_no_gap(false);
    // Nearly all are the same to the order of the requests of one moment too
    assert!(same_order * 100 >= total * 95, "{same_order} of {total}");
    // The file's searches are of all kinds
    for (kind, least) in [("found", 150), ("found, quoted", 3), ("none", 150), ("unread", 300), ("busy", 100), ("failed", 40)] {
        assert!(kinds.get(kind).is_some_and(|count| *count >= least), "{kind}: {:?}", kinds.get(kind));
    }
}
