//! `prices` and `shelf` replayed against the TypeScript: the scenarios of
//! `tools/golden/service_prices.cjs` (`tests/golden/service_prices/`), step by step on this
//! side's own clock and store.
//!
//! A scenario is a world (where the server is, which ways it has, whether a web search is
//! set up, the perfumes of its catalog, what each market's page of each answers) and steps:
//! a perfume or a shelf is asked for, time passes, a page changes, a way's budget is spent,
//! offers are stored as an earlier reading or a web search left them. After every step the
//! TypeScript said what it answered, which requests it took, which are still under way, how
//! much waits in the queues, how the markets are and what was warned of; and at the end
//! what was left in the tables. Here the same is said after the same steps, and compared.
//!
//! Requests are held when they are made, and answered one at a time, the one with the
//! smallest address first, each only once everything that can run has run. So the order
//! in which two tasks get their turn (which is not the same here as in JavaScript) decides
//! nothing: both sides see the same requests, in the same order.
//!
//! The web search rests in every world (none is made: it is not ported yet), so what a
//! search found is what the steps stored.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, VecDeque};
use std::rc::Rc;
use std::sync::Arc;

use serde::Deserialize;

use super::super::offers::world::{EU_PROXY, US_PROXY};
use super::super::offers::{MarketState, price_markets};
use super::super::web_search::price_search;
use super::{PriceOptions, ShelfItem, forget_queued_offers, offers_queued, prices, shelf};
use crate::catalog::catalog;
use crate::catalog::markets::Market;
use crate::catalog::prices::{self as book, Offer, Via};
use crate::catalog::source::ListingItem;
use crate::catalog::text_cases::read;
use crate::catalog::upstream::{PageRequest, PageResponse, transport};
use crate::config::{self, Config, Offers, PriceSearch};
use crate::database::{self, Db};
use crate::errors::{Error, Result};
use crate::logger::{self, Level};
use crate::types::Gender;
use crate::{clock, js, rt};

const BASE: &str = "https://www.parfumo.com";
/// What every offers page's address ends with
const OFFERS_QUERY: &str = "/prices?provider=&order=prog_name&reset=1";

/// A scenario: a world, and what is done in it.
#[derive(Deserialize)]
struct Scenario {
    world: Told,
    steps: Vec<Step>,
}

/// A world, as the scenario tells it.
#[derive(Deserialize)]
struct Told {
    /// Where the server is
    home: Market,
    /// The markets it has a way to, through another country
    ways: Vec<Market>,
    /// Whether a web search for prices is set up
    search: bool,
    /// The time at which it begins, in milliseconds
    start: i64,
    /// The status the bank answers with at first
    bank: u16,
    /// The catalog: name, house, variant, and the page at the first source where it is known
    entries: Vec<(String, String, Option<String>, Option<String>)>,
    /// What each market's offers page of a perfume answers, one after another
    pages: Vec<(Market, String, Vec<String>)>,
}

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Found {
    List,
    Search,
}

impl From<Found> for Via {
    fn from(found: Found) -> Self {
        match found {
            Found::List => Self::List,
            Found::Search => Self::Search,
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(tag = "do", rename_all = "lowercase")]
enum Step {
    /// A perfume's prices are asked for
    Prices {
        id: i64,
        #[serde(default)]
        ml: Option<f64>,
        #[serde(default)]
        currency: Option<String>,
        #[serde(default)]
        market: Option<Market>,
        wait: bool,
    },
    /// A shelf's: each item an id and a size
    Shelf {
        items: Vec<(i64, Option<f64>)>,
        #[serde(default)]
        currency: Option<String>,
        #[serde(default)]
        market: Option<Market>,
    },
    /// The exchange rates are read
    Rates,
    /// Every request under way is answered, and every one that follows
    Settle,
    /// Time passes. `rests`: for how many seconds the web search still rests after it
    Advance {
        ms: u64,
        #[serde(default)]
        rests: Option<i64>,
    },
    /// From now on the web search rests for so long
    Rests { seconds: i64 },
    /// What waits in the queues is forgotten
    Forget,
    /// From now on a market's page of a perfume answers these, one after another
    Page { market: Market, path: String, answers: Vec<String> },
    /// So many requests are counted against a source's pace, as made now
    Spend { source: String, times: usize },
    /// Offers are stored as a reading or a web search found them
    Store { id: i64, market: Market, via: Found, offers: String },
    /// ...or that they could not be read
    Unread { id: i64, market: Market, via: Found },
    /// From now on the bank answers with this status
    Bank { status: u16 },
}

/// What there is to say after a step.
#[derive(Debug, Default, PartialEq, Deserialize)]
struct Said {
    /// The answer: the prices as the text they are sent as, whether it is the last word
    /// (a shelf does not say), and when to ask again
    #[serde(default)]
    ok: Option<(String, Option<bool>, Option<i64>)>,
    /// ...or the refusal: its status and what it says
    #[serde(default)]
    err: Option<(Option<u16>, String)>,
    /// The requests answered in the step, in order
    #[serde(default)]
    released: Vec<String>,
    /// The requests still under way after it, sorted
    #[serde(default)]
    pending: Vec<String>,
    /// How much waits in the queues
    #[serde(default)]
    queued: usize,
    /// How each market's prices can be asked
    markets: String,
    /// ...and the web search, where one is set up
    #[serde(default)]
    search: Option<String>,
    #[serde(default)]
    warned: Vec<String>,
}

/// A row of the offers kept: the table, id, market, the offers, then when they were last
/// seen, read and tried (seconds since the world began), and the failures running.
type OffersRow = (String, i64, String, Option<String>, Option<i64>, Option<i64>, Option<i64>, i64);

/// What is left in the store when a scenario has ended.
#[derive(Debug, PartialEq, Deserialize)]
struct Left {
    offers: Vec<OffersRow>,
    /// id, market, day, ml, price, low, high, shops, currency
    history: Vec<(i64, String, String, f64, f64, f64, f64, i64, String)>,
    /// How many requests each source was asked
    requests: Vec<(String, i64)>,
    /// What the sources remember: a pause as milliseconds since the world began
    state: Vec<(String, i64)>,
    /// The day of the exchange rates
    rates: Option<String>,
    /// The page of each perfume of the catalog, as far as it is known
    paths: Vec<Option<String>>,
    /// How many perfumes the catalog holds
    known: i64,
}

/// A request that was made and is not answered yet.
struct Held {
    /// What it is told by when the next one to answer is chosen: its proxy and its address
    key: String,
    url: String,
    /// Whose shops it asks
    market: Market,
    answer: rt::Resolve<Result<PageResponse>>,
}

/// A world on this side: the store, and a source that answers when the replay says so.
struct Replay {
    told: Told,
    db: Rc<Db>,
    /// The catalog ids of the world's perfumes, in their order
    ids: Vec<i64>,
    /// The pages by name (`pages.json`)
    texts: Arc<HashMap<String, String>>,
    pending: Rc<RefCell<Vec<Held>>>,
    pages: RefCell<HashMap<(Market, String), VecDeque<String>>>,
    bank: Cell<u16>,
    /// How many statements were run, and how many requests made: while neither moves, nothing runs
    statements: Rc<Cell<u64>>,
    made: Rc<Cell<u64>>,
}

fn proxy_of(market: Market) -> &'static str {
    match market {
        Market::Eu => EU_PROXY,
        Market::Us => US_PROXY,
    }
}

fn state_of(state: MarketState) -> &'static str {
    match state {
        MarketState::Open => "open",
        MarketState::Resting => "resting",
    }
}

impl Replay {
    /// The service over an empty store, in the world's settings and at its time.
    fn open(told: Told, texts: Arc<HashMap<String, String>>) -> Self {
        clock::mock(told.start);
        let defaults = Config::defaults();
        config::set(Config {
            offers: Offers { home_market: told.home, proxies: told.ways.iter().map(|&market| (market, proxy_of(market).to_owned())).collect() },
            price_search: PriceSearch { key: told.search.then(|| "a-key-for-the-golden-cases".to_owned()), model: defaults.price_search.model.clone() },
            ..defaults
        });
        let db = database::initialize_in_memory();
        catalog::init_catalog().unwrap();
        transport::set_no_gap(true);
        logger::capture();

        let (statements, made) = (Rc::new(Cell::new(0)), Rc::new(Cell::new(0)));
        let run = statements.clone();
        database::fail_when(move |_| {
            run.set(run.get() + 1);
            None
        });
        let pending: Rc<RefCell<Vec<Held>>> = Rc::default();
        let (held, asked, home, ways) = (pending.clone(), made.clone(), told.home, told.ways.clone());
        transport::stand_in(move |url, request: PageRequest| {
            let market = match request.proxy.as_deref() {
                None => home,
                Some(proxy) => ways.iter().copied().find(|way| proxy_of(*way) == proxy).unwrap_or_else(|| panic!("unexpected proxy {proxy}")),
            };
            let (answer, answered) = rt::deferred();
            held.borrow_mut().push(Held { key: format!("{} {url}", request.proxy.as_deref().unwrap_or("")), url, market, answer });
            asked.set(asked.get() + 1);
            answered
        });

        let ids = told
            .entries
            .iter()
            .map(|(name, brand, variant, path)| match path {
                Some(path) => catalog::upsert_item(&ListingItem {
                    path: Some(path.clone()),
                    name: name.clone(),
                    brand: brand.clone(),
                    variant: variant.clone(),
                    year: Some(2015),
                    gender: Some(Gender::Male),
                    rating: Some(8.0),
                    votes: Some(100),
                    ..ListingItem::default()
                })
                .unwrap(),
                // Found through the second source's search: an entry the first source's listing may come to describe
                None => {
                    let id = catalog::insert_from_search(name, brand, Some(2019), Some("unisex")).unwrap();
                    db.run("INSERT INTO second_link (id, sid) VALUES (?, ?)", (id, 9000 + id)).unwrap();
                    id
                }
            })
            .collect();
        let pages = told.pages.iter().map(|(market, path, answers)| ((*market, path.clone()), answers.iter().cloned().collect())).collect();
        let bank = Cell::new(told.bank);
        Self { told, db, ids, texts, pending, pages: RefCell::new(pages), bank, statements, made }
    }

    /// Everything that can run without the clock moving has run: nothing was asked of the
    /// store or of a source through a whole round of turns.
    async fn quiet(&self) {
        loop {
            let before = (self.statements.get(), self.made.get(), self.pending.borrow().len());
            rt::settle().await;
            if before == (self.statements.get(), self.made.get(), self.pending.borrow().len()) {
                return;
            }
        }
    }

    /// A request as the steps name it: whose shops it asks, and its address without what
    /// every address has.
    fn named(request: &Held) -> String {
        if request.url.contains("ecb.europa.eu") {
            return "bank".to_owned();
        }
        format!("{} {}", request.market, request.url.replacen(BASE, "", 1).replacen(OFFERS_QUERY, "/prices", 1))
    }

    /// What a request is answered with, now.
    fn answer(&self, request: &Held) -> Result<PageResponse> {
        let reply = |status: u16, body: &str| Ok(PageResponse { status, body: body.to_owned(), redirect: String::new() });
        let url = request.url.as_str();
        if url.contains("ecb.europa.eu") {
            let status = self.bank.get();
            return reply(status, if status == 200 { &self.texts["rates"] } else { "" });
        }
        if url.contains("/s_perfumes_x.php?") {
            return reply(200, &self.texts["listing"]);
        }
        let Some(path) = url.strip_prefix(BASE).and_then(|rest| rest.strip_prefix("/Perfumes/")).and_then(|rest| rest.strip_suffix(OFFERS_QUERY)) else {
            return reply(404, "");
        };
        // One after another; the last one stays
        let given = match self.pages.borrow_mut().get_mut(&(request.market, path.to_owned())) {
            Some(kept) if kept.len() > 1 => kept.pop_front(),
            Some(kept) => kept.front().cloned(),
            None => None,
        };
        match given.as_deref().unwrap_or("404") {
            "way" => Err(Error::way("request failed: curl: (7) Failed to connect")),
            "error" => Err(Error::new("request failed: curl: (28) Operation timed out after 25001 milliseconds")),
            status if status.bytes().all(|digit| digit.is_ascii_digit()) => reply(status.parse().unwrap(), ""),
            page => reply(200, &self.texts[page]),
        }
    }

    /// Answer the request with the smallest address (of two alike the one made first), and
    /// say which it was.
    fn release(&self) -> String {
        let request = {
            let mut pending = self.pending.borrow_mut();
            let mut first = 0;
            for i in 1..pending.len() {
                if pending[i].key < pending[first].key {
                    first = i;
                }
            }
            pending.remove(first)
        };
        let named = Self::named(&request);
        let given = self.answer(&request);
        request.answer.resolve(given);
        named
    }

    /// Make a call, and answer requests until it has ended.
    async fn call<T: Clone + 'static>(&self, made: impl Future<Output = T> + 'static) -> (T, Vec<String>) {
        let call = rt::Promise::new(made);
        let mut released = Vec::new();
        loop {
            self.quiet().await;
            if let Some(ended) = call.peek() {
                return (ended, released);
            }
            assert!(!self.pending.borrow().is_empty(), "a call waits, and no request is under way");
            released.push(self.release());
        }
    }

    /// Answer requests until none is under way.
    async fn settle(&self) -> Vec<String> {
        let mut released = Vec::new();
        loop {
            self.quiet().await;
            if self.pending.borrow().is_empty() {
                return released;
            }
            released.push(self.release());
            assert!(released.len() <= 400, "requests without end");
        }
    }

    /// From now on the web search rests for so many milliseconds.
    fn rests(&self, ms: i64) {
        let until = (clock::now_ms() + ms).to_string();
        self.db.run("INSERT OR REPLACE INTO upstream_state (key, value) VALUES ('price-search:paused_until', ?)", [until]).unwrap();
    }

    /// One step, and what there is to say of it.
    async fn take(&self, step: &Step) -> Said {
        let mut said = Said::default();
        let refused = |err: &Error| Some((err.status(), err.message().to_owned()));
        match step {
            Step::Prices { id, ml, currency, market, wait } => {
                let (id, wait) = (*id, *wait);
                let options = PriceOptions { ml: *ml, currency: currency.clone(), market: *market };
                let (ended, released) = self.call(async move { prices(id, &options, wait).await }).await;
                match ended {
                    Ok(answer) => said.ok = Some((js::json(&answer.prices), Some(answer.complete), answer.retry_after)),
                    Err(err) => said.err = refused(&err),
                }
                said.released = released;
            }
            Step::Shelf { items, currency, market } => {
                let items: Vec<ShelfItem> = items.iter().map(|&(id, ml)| ShelfItem { id, ml }).collect();
                let (currency, market) = (currency.clone(), *market);
                let (ended, released) = self.call(async move { shelf(&items, currency.as_deref(), market).await }).await;
                match ended {
                    Ok(shelf) => said.ok = Some((js::json(&shelf.prices), None, shelf.retry_after)),
                    Err(err) => said.err = refused(&err),
                }
                said.released = released;
            }
            Step::Rates => {
                let (ended, released) = self.call(async { book::refresh_rates().await }).await;
                if let Err(err) = ended {
                    said.err = refused(&err);
                }
                said.released = released;
            }
            Step::Settle => said.released = self.settle().await,
            Step::Advance { ms, rests } => {
                // The web search rests through the time that passes and beyond: none is ever made
                if let Some(rests) = rests {
                    self.rests(i64::try_from(*ms).unwrap() + rests * 1000);
                }
                rt::advance(*ms).await;
            }
            Step::Rests { seconds } => self.rests(seconds * 1000),
            Step::Forget => forget_queued_offers(),
            Step::Page { market, path, answers } => {
                self.pages.borrow_mut().insert((*market, path.clone()), answers.iter().cloned().collect());
            }
            Step::Spend { source, times } => {
                for _ in 0..*times {
                    self.db.run("INSERT INTO upstream_requests (source, at) VALUES (?, ?)", (source.as_str(), clock::now_seconds())).unwrap();
                }
            }
            Step::Store { id, market, via, offers } => {
                let offers: Vec<Offer> = serde_json::from_str(offers).unwrap();
                book::store(*id, &offers, *market, (*via).into()).unwrap();
            }
            Step::Unread { id, market, via } => book::store_unread(*id, *market, (*via).into()).unwrap(),
            Step::Bank { status } => self.bank.set(*status),
        }
        self.quiet().await;
        said.pending = self.pending.borrow().iter().map(Self::named).collect();
        said.pending.sort();
        said.queued = offers_queued();
        said.markets = price_markets().unwrap().iter().map(|(market, state)| format!("{market}={}", state_of(*state))).collect::<Vec<_>>().join(" ");
        said.search = price_search().unwrap().map(|state| state_of(state).to_owned());
        said.warned = logger::captured()
            .into_iter()
            .filter_map(|(level, message)| match level {
                Level::Warn => Some(message),
                Level::Error => Some(format!("error: {message}")),
                _ => None,
            })
            .collect();
        said
    }

    /// What is left in the store, times as seconds since the world began.
    fn left(&self) -> Left {
        let began = self.told.start.div_euclid(1000);
        let since = |seconds: Option<i64>| seconds.map(|seconds| if seconds == 0 { 0 } else { seconds - began });
        let mut offers = Vec::new();
        for table in ["market_offers", "web_offers"] {
            let rows =
                self.db.all(&format!("SELECT id, market, offers, seen_at, fetched_at, tried_at, failures FROM {table} ORDER BY id, market"), [], |row| {
                    Ok((table.to_owned(), row.get(0)?, row.get(1)?, row.get(2)?, since(row.get(3)?), since(row.get(4)?), since(row.get(5)?), row.get(6)?))
                });
            offers.extend(rows.unwrap());
        }
        let history = self
            .db
            .all("SELECT id, market, day, ml, price, low, high, shops, currency FROM price_history ORDER BY id, market, day, ml", [], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?, row.get(5)?, row.get(6)?, row.get(7)?, row.get(8)?))
            })
            .unwrap();
        let requests =
            self.db.all("SELECT source, COUNT(*) FROM upstream_requests GROUP BY source ORDER BY source", [], |row| Ok((row.get(0)?, row.get(1)?))).unwrap();
        let state = self
            .db
            .all("SELECT key, CAST(value AS TEXT) FROM upstream_state ORDER BY key", [], |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)))
            .unwrap()
            .into_iter()
            .map(|(key, value)| {
                let value: i64 = value.parse().unwrap();
                let value = if key.ends_with(":paused_until") { value - self.told.start } else { value };
                (key, value)
            })
            .collect();
        let rates = self.db.get("SELECT day FROM exchange_rates WHERE base = 'EUR' AND rates IS NOT NULL", [], |row| row.get(0)).unwrap();
        let paths = self.ids.iter().map(|id| catalog::get_by_id(*id).unwrap().and_then(|row| row.path)).collect();
        Left { offers, history, requests, state, rates, paths, known: catalog::count().unwrap() }
    }
}

/// Replay a scenario; what differs first from what the TypeScript said, if anything does.
async fn replay(scenario: String, there: Vec<String>, texts: Arc<HashMap<String, String>>) -> Option<String> {
    let Scenario { world, steps } = serde_json::from_str(&scenario).expect("a scenario is JSON");
    assert_eq!(there.len(), steps.len() + 1, "what every step answered, and what was left");
    let replay = Replay::open(world, texts);
    for (n, step) in steps.iter().enumerate() {
        let here = replay.take(step).await;
        let there: Said = serde_json::from_str(&there[n]).expect("what a step answered is JSON");
        if here != there {
            return Some(format!("step {n} of {}, {step:?}\n   here: {here:?}\n  there: {there:?}\n  in: {scenario}", steps.len()));
        }
    }
    assert!(replay.pending.borrow().is_empty(), "a scenario ends with no request under way");
    let (here, there) = (replay.left(), serde_json::from_str::<Left>(&there[steps.len()]).expect("what was left is JSON"));
    (here != there).then(|| format!("what is left\n   here: {here:?}\n  there: {there:?}\n  in: {scenario}"))
}

/// The pages the scenarios name.
fn pages() -> Arc<HashMap<String, String>> {
    Arc::new(
        read::<String, String>(include_str!("../../../tests/golden/service_prices/pages.json")).into_iter().map(|page| (page.input, page.output)).collect(),
    )
}

/// Replay the scenarios of a golden file, each in a thread of its own (the ways and the
/// queues are a thread's, and a scenario starts with none), and tell every one that differs.
fn replayed(json: &str, at_least: usize) {
    let scenarios = read::<String, Vec<String>>(json);
    assert!(scenarios.len() >= at_least, "the golden file holds {} scenarios, not the {at_least} it should", scenarios.len());
    let (texts, count) = (pages(), scenarios.len());
    let mut wrong = Vec::new();
    for (i, scenario) in scenarios.into_iter().enumerate() {
        let texts = texts.clone();
        let thread = std::thread::Builder::new().stack_size(8 << 20).spawn(move || rt::run_paused(replay(scenario.input, scenario.output, texts))).unwrap();
        match thread.join() {
            Ok(None) => {}
            Ok(Some(differs)) => wrong.push(format!("scenario {i}, {differs}")),
            Err(panic) => {
                let said = panic.downcast_ref::<String>().cloned().or_else(|| panic.downcast_ref::<&str>().map(|said| (*said).to_owned())).unwrap_or_default();
                wrong.push(format!("scenario {i} broke off: {said}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{} of {count} scenarios differ from the TypeScript's, the first:\n{}", wrong.len(), wrong[..wrong.len().min(3)].join("\n"));
}

#[test]
fn prices_and_shelves_with_a_way_to_the_other_market_as_the_typescript_answers_them() {
    replayed(include_str!("../../../tests/golden/service_prices/two_markets.json"), 100);
}

#[test]
fn prices_and_shelves_of_this_servers_own_market_alone_as_the_typescript_answers_them() {
    replayed(include_str!("../../../tests/golden/service_prices/one_market.json"), 70);
}

#[test]
fn prices_and_shelves_of_a_server_in_the_eu_as_the_typescript_answers_them() {
    replayed(include_str!("../../../tests/golden/service_prices/home_eu.json"), 80);
}

#[test]
fn prices_and_shelves_where_a_web_search_is_set_up_as_the_typescript_answers_them() {
    replayed(include_str!("../../../tests/golden/service_prices/web_search.json"), 92);
}
