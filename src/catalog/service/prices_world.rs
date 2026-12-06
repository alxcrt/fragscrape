//! What the tests of the prices share (`offers_test.rs`, `web_search_test.rs`,
//! `price_answers_test.rs`): the first source's offers pages and the bank's file of rates
//! as the Jest tests wrote them, entries of the catalog, and a world in which every request
//! is answered by the test (`transport.get = async (url, request) => ..`).

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::rc::Rc;

use futures::FutureExt;
use futures::future::{LocalBoxFuture, Shared};
use serde_json::{Value, json};

use super::super::price_answers::{PriceAnswer, PriceOptions, Shelf, ShelfItem, prices};
use crate::catalog::catalog;
use crate::catalog::markets::Market;
use crate::catalog::prices::{self, Held, Via};
use crate::catalog::source::ListingItem;
use crate::catalog::upstream::{PageRequest, PageResponse, transport};
use crate::config::{self, Config, Offers, PriceSearch};
use crate::database::{self, Db};
use crate::errors::{Error, Result};
use crate::types::Gender;
use crate::{clock, js, rt};

pub(crate) const EU: Market = Market::Eu;
pub(crate) const US: Market = Market::Us;
/// The way to the EU's shops of `tests/catalog/markets.test.ts`
pub(crate) const EU_PROXY: &str = "http://100.64.0.9:8888";
/// The way to the US shops of `tests/catalog/marketsHomeEu.test.ts`
pub(crate) const US_PROXY: &str = "http://us-proxy.example:3128";

// ---------- pages ----------

/// An offer as the first source's offers page has it; the shop's own page names the
/// product. `through`: the address of the affiliate link up to the shop's own.
pub(crate) fn offer_through(through: &str, shop: &str, price: &str, size: &str, product: &str, sign: &str) -> String {
    let (whole, part) = price.split_once('.').unwrap_or((price, "undefined"));
    let link = js::encode_uri_component(&format!("https://www.{shop}/{product}.html"));
    format!(
        r#"<div class="col">
  <a href="{through}{link}" class="card" target="_blank">
  <img src="https://img.parfumo.de/programs/20.png" class="prog_img" alt="{shop}">
  <div class="price pblue bold"><span class="price-split"><span class="price-int">{whole}</span><span class="price-sup">{part}<span class="price-cur">{sign}</span></span></span> <span class="label_a small ml-0-5">{size}</span></div>
  </a></div>"#
    )
}

/// An offers page with these offers ("No offers found" with none). `title`: whose it says
/// it is; `after`: what follows the offers.
pub(crate) fn offers_page_of(title: &str, offers: &[String], after: &str) -> String {
    let listed = if offers.is_empty() { "No offers found".to_owned() } else { format!(r#"<div class="prices-grid mt-0-5 mb-4">{}</div>"#, offers.concat()) };
    format!(
        r#"<html><head><title>{title}</title></head><body><div class="prices-header-actions"></div>
  {listed}{after}</body></html>"#
    )
}

/// The bank's file of 1 December 2026: the currencies named at their rates, then every
/// other of the bank's at 2 to the euro.
pub(crate) fn rates_file(named: &[(&str, &str)]) -> String {
    let rest = "RON JPY BGN CZK DKK GBP HUF PLN SEK CHF ISK NOK TRY AUD BRL CAD CNY HKD IDR"
        .split(' ')
        .filter(|code| named.iter().all(|(named, _)| named != code))
        .map(|code| format!("<Cube currency='{code}' rate='2'/>"));
    let named = named.iter().map(|(code, rate)| format!("<Cube currency='{code}' rate='{rate}'/>"));
    format!("<Cube><Cube time='2026-12-01'>{}</Cube></Cube>", named.chain(rest).collect::<String>())
}

// ---------- the catalog ----------

/// A perfume of Dior's in the catalog, with its page at the first source (`Dior/{name}`).
pub(crate) fn entry(name: &str) -> i64 {
    catalog::upsert_item(&ListingItem {
        path: Some(format!("Dior/{name}")),
        name: name.to_owned(),
        brand: "Dior".to_owned(),
        year: Some(2015),
        gender: Some(Gender::Male),
        rating: Some(8.0),
        votes: Some(100),
        ..ListingItem::default()
    })
    .unwrap()
}

/// What is stored of a perfume's offers on a market's shop list (`priceBook.held(id, market)`).
pub(crate) fn held(id: i64, market: Market) -> Option<Held> {
    prices::held(id, market, Via::List).unwrap()
}

/// Whether a market's offers of a perfume were read and are stored, be they none
/// (`!!priceBook.held(id, market)?.offers`).
pub(crate) fn offers_read(id: i64, market: Market) -> bool {
    held(id, market).is_some_and(|stored| stored.offers.is_some())
}

/// Seconds since 1970, by the test's clock (`Math.floor(Date.now() / 1000)`).
pub(crate) fn now() -> i64 {
    clock::now_seconds()
}

/// Wait until `done`, a few milliseconds at a time, and fail when it never is.
pub(crate) async fn until(mut done: impl FnMut() -> bool) {
    for _ in 0..2000 {
        if done() {
            return;
        }
        rt::sleep(5).await;
    }
    assert!(done(), "what the test waits for never came");
}

// ---------- what is asked, and answers as a test reads them ----------

/// `{}`: neither size, currency nor market named.
pub(crate) fn plain() -> PriceOptions {
    PriceOptions::default()
}

/// `{ currency }`
pub(crate) fn in_currency(currency: &str) -> PriceOptions {
    PriceOptions { currency: Some(currency.to_owned()), ..PriceOptions::default() }
}

/// `{ ml }`
pub(crate) fn sized(ml: f64) -> PriceOptions {
    PriceOptions { ml: Some(ml), ..PriceOptions::default() }
}

/// `{ currency, market }`
pub(crate) fn from_market(currency: &str, market: Market) -> PriceOptions {
    PriceOptions { market: Some(market), ..in_currency(currency) }
}

/// `{ id }` on a shelf
pub(crate) fn item(id: i64) -> ShelfItem {
    ShelfItem { id, ml: None }
}

/// `{ id, ml }` on a shelf
pub(crate) fn item_of(id: i64, ml: f64) -> ShelfItem {
    ShelfItem { id, ml: Some(ml) }
}

/// `await service.prices(id, options)`, for a caller who waits
pub(crate) async fn price(id: i64, options: PriceOptions) -> PriceAnswer {
    prices(id, &options, true).await.unwrap()
}

/// `await expect(service.prices(id, options)).rejects`: what it was refused with
pub(crate) async fn refused(id: i64, options: PriceOptions) -> Error {
    prices(id, &options, true).await.unwrap_err()
}

/// What `prices` answered, as the TypeScript's object: `{ prices, complete, retryAfter? }`.
pub(crate) fn told(answer: &PriceAnswer) -> Value {
    let mut out = json!({ "complete": answer.complete, "prices": answer.prices });
    if let Some(after) = answer.retry_after {
        out["retryAfter"] = json!(after);
    }
    out
}

/// What `shelf` answered, as the TypeScript's object: `{ prices, retryAfter? }`.
pub(crate) fn told_shelf(shelf: &Shelf) -> Value {
    let mut out = json!({ "prices": shelf.prices });
    if let Some(after) = shelf.retry_after {
        out["retryAfter"] = json!(after);
    }
    out
}

/// `expect(actual).toMatchObject(expected)`: every property `expected` names is in
/// `actual` with that value; a list has the same length, and each of its items matches.
#[track_caller]
pub(crate) fn assert_matches(actual: &impl serde::Serialize, expected: Value) {
    let actual = serde_json::to_value(actual).unwrap();
    if let Some(wrong) = differs(&actual, &expected, "$") {
        panic!("{wrong}\n     got: {actual}\n expected: {expected}");
    }
}

fn differs(actual: &Value, expected: &Value, at: &str) -> Option<String> {
    match (actual, expected) {
        (Value::Object(actual), Value::Object(expected)) => expected.iter().find_map(|(key, expected)| match actual.get(key) {
            Some(actual) => differs(actual, expected, &format!("{at}.{key}")),
            None => Some(format!("{at}.{key} is missing")),
        }),
        (Value::Array(actual), Value::Array(expected)) => {
            if actual.len() != expected.len() {
                return Some(format!("{at} has {} items, not {}", actual.len(), expected.len()));
            }
            actual.iter().zip(expected).enumerate().find_map(|(i, (actual, expected))| differs(actual, expected, &format!("{at}[{i}]")))
        }
        (Value::Number(actual), Value::Number(expected)) => (actual.as_f64() != expected.as_f64()).then(|| format!("{at} is {actual}, not {expected}")),
        _ => (actual != expected).then(|| format!("{at} is {actual}, not {expected}")),
    }
}

// ---------- the world ----------

/// What a page asked for is answered with.
#[derive(Clone)]
pub(crate) enum Answer {
    /// The page, with status 200
    Page(String),
    /// Another status, and its body
    Status(u16, &'static str),
    /// The request fails
    Fails(Error),
}

impl From<String> for Answer {
    fn from(page: String) -> Self {
        Self::Page(page)
    }
}

impl From<&str> for Answer {
    fn from(page: &str) -> Self {
        Self::Page(page.to_owned())
    }
}

impl From<Error> for Answer {
    fn from(failure: Error) -> Self {
        Self::Fails(failure)
    }
}

/// What a market's page of a perfume answers: always the same, or one answer after another
/// (and "no such page" once they are used up).
enum Kept {
    Always(Answer),
    InTurn(VecDeque<Answer>),
}

/// A request, as it was made.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Request {
    pub url: String,
    pub proxy: Option<String>,
}

type Slow = Shared<LocalBoxFuture<'static, ()>>;

struct Inner {
    home: Market,
    /// The way to each market that is not this server's own
    proxies: BTreeMap<Market, String>,
    asked: RefCell<Vec<Request>>,
    offers: RefCell<HashMap<(Market, String), Kept>>,
    /// What a perfume's own page answers, by its page address
    perfumes: RefCell<HashMap<String, String>>,
    /// What the bank answers
    bank: RefCell<(u16, String)>,
    /// Requests that are answered only when let go, by a part of their address
    slow: RefCell<Vec<(String, Slow)>>,
}

/// A database in memory, settings, and a source that answers what the test says.
pub(crate) struct World {
    pub db: Rc<Db>,
    inner: Rc<Inner>,
}

/// A request held back ([`World::hold_back`]) until this is let go.
pub(crate) struct HeldBack(rt::Resolve<()>);

impl HeldBack {
    pub(crate) fn let_go(self) {
        self.0.resolve(());
    }
}

/// The perfume whose offers page an address is (`/\/Perfumes\/([^?]+)\/prices\?/`).
fn offers_path(url: &str) -> Option<&str> {
    let from = url.find("/Perfumes/")? + "/Perfumes/".len();
    let path = &url[from..from + url[from..].find("/prices?")?];
    (!path.is_empty() && !path.contains('?')).then_some(path)
}

impl World {
    /// This server in the US with no way to the EU's shops (`tests/catalog/service.test.ts`).
    pub(crate) fn home_us(rates: &str) -> Self {
        Self::open(US, &[], None, rates)
    }

    /// This server in the US, with a way to the EU's shops (`tests/catalog/markets.test.ts`).
    pub(crate) fn with_eu(rates: &str) -> Self {
        Self::open(US, &[(EU, EU_PROXY)], None, rates)
    }

    /// A fresh store, these settings, no pause between requests, and a bank that answers
    /// with `rates`. `search_key`: the key of the web search for prices, where one is set up.
    pub(crate) fn open(home: Market, proxies: &[(Market, &str)], search_key: Option<&str>, rates: &str) -> Self {
        Self::open_after(home, proxies, search_key, rates, |_| ())
    }

    /// [`World::open`], with `before` done to the store before the catalog's tables are made
    /// in it: what an earlier release left there.
    pub(crate) fn open_after(home: Market, proxies: &[(Market, &str)], search_key: Option<&str>, rates: &str, before: impl FnOnce(&Db)) -> Self {
        let proxies: BTreeMap<Market, String> = proxies.iter().map(|(market, proxy)| (*market, (*proxy).to_owned())).collect();
        let defaults = Config::defaults();
        config::set(Config {
            offers: Offers { home_market: home, proxies: proxies.clone() },
            price_search: PriceSearch { key: search_key.map(str::to_owned), model: defaults.price_search.model.clone() },
            ..defaults
        });
        let db = database::initialize_in_memory();
        before(&db);
        catalog::init_catalog().unwrap();
        transport::set_no_gap(true);
        let inner = Rc::new(Inner {
            home,
            proxies,
            asked: RefCell::default(),
            offers: RefCell::default(),
            perfumes: RefCell::default(),
            bank: RefCell::new((200, rates.to_owned())),
            slow: RefCell::default(),
        });
        let world = inner.clone();
        transport::stand_in(move |url, request| {
            let world = world.clone();
            async move {
                let slow = world.slow.borrow().iter().find(|(part, _)| url.contains(part.as_str())).map(|(_, slow)| slow.clone());
                if let Some(slow) = slow {
                    slow.await;
                }
                world.answer(url, &request)
            }
        });
        Self { db, inner }
    }

    /// From now on a market's offers page of a perfume answers this.
    pub(crate) fn page(&self, market: Market, path: &str, answer: impl Into<Answer>) {
        self.inner.offers.borrow_mut().insert((market, path.to_owned()), Kept::Always(answer.into()));
    }

    /// From now on a market's offers page of a perfume answers these, one after another.
    pub(crate) fn pages(&self, market: Market, path: &str, answers: impl IntoIterator<Item = Answer>) {
        self.inner.offers.borrow_mut().insert((market, path.to_owned()), Kept::InTurn(answers.into_iter().collect()));
    }

    /// From now on a perfume's own page answers this.
    pub(crate) fn perfume_page(&self, path: &str, page: &str) {
        self.inner.perfumes.borrow_mut().insert(path.to_owned(), page.to_owned());
    }

    /// From now on the bank answers with this status (and the same file).
    pub(crate) fn bank_answers(&self, status: u16) {
        self.inner.bank.borrow_mut().0 = status;
    }

    /// From now on a request whose address has `part` in it is answered only once what
    /// this gives is let go.
    pub(crate) fn hold_back(&self, part: &str) -> HeldBack {
        let (let_go, slow) = rt::deferred();
        self.inner.slow.borrow_mut().push((part.to_owned(), slow.boxed_local().shared()));
        HeldBack(let_go)
    }

    /// Every request so far, as asked.
    pub(crate) fn asked(&self) -> Vec<Request> {
        self.inner.asked.borrow().clone()
    }

    /// The addresses of every request so far.
    pub(crate) fn urls(&self) -> Vec<String> {
        self.inner.asked.borrow().iter().map(|asked| asked.url.clone()).collect()
    }

    /// How often the bank was asked for its rates.
    pub(crate) fn bank_asked(&self) -> usize {
        self.inner.asked.borrow().iter().filter(|asked| asked.url.contains("ecb.europa.eu")).count()
    }

    /// Every offers page asked for so far, with the market it was asked of.
    pub(crate) fn offers_asked(&self) -> Vec<(Market, String)> {
        let asked = self.inner.asked.borrow();
        asked.iter().filter_map(|asked| Some((self.inner.market_of(asked.proxy.as_deref()).ok()?, offers_path(&asked.url)?.to_owned()))).collect()
    }

    /// The perfumes whose offers page was asked of a market, in the order asked.
    pub(crate) fn of(&self, market: Market) -> Vec<String> {
        self.offers_asked().into_iter().filter(|(asked, _)| *asked == market).map(|(_, path)| path).collect()
    }

    /// Every other request (searches, perfume pages), as asked: neither the bank nor an offers page.
    pub(crate) fn others(&self) -> Vec<String> {
        let asked = self.inner.asked.borrow();
        asked.iter().filter(|asked| !asked.url.contains("ecb.europa.eu") && offers_path(&asked.url).is_none()).map(|asked| asked.url.clone()).collect()
    }

    /// Forget the requests so far.
    pub(crate) fn forget_asked(&self) {
        self.inner.asked.borrow_mut().clear();
    }

    /// Count `times` requests made just now against a source's pace (`first`, `first-eu`).
    pub(crate) fn spent(&self, source: &str, times: usize) {
        for _ in 0..times {
            self.db.run("INSERT INTO upstream_requests (source, at) VALUES (?, ?)", (source, now())).unwrap();
        }
    }
}

impl Inner {
    /// Whose shops a request asks: through a market's proxy that market's, without one this server's own.
    fn market_of(&self, proxy: Option<&str>) -> Result<Market> {
        match proxy {
            None => Ok(self.home),
            Some(proxy) => self
                .proxies
                .iter()
                .find(|(_, way)| way.as_str() == proxy)
                .map(|(market, _)| *market)
                .ok_or_else(|| Error::new(format!("unexpected proxy {proxy}"))),
        }
    }

    fn answer(&self, url: String, request: &PageRequest) -> Result<PageResponse> {
        let reply = |status: u16, body: &str| Ok(PageResponse { status, body: body.to_owned(), redirect: String::new() });
        let asked = Request { url, proxy: request.proxy.clone() };
        let url = asked.url.clone();
        if url.contains("ecb.europa.eu") {
            self.asked.borrow_mut().push(asked);
            let bank = self.bank.borrow();
            return reply(bank.0, &bank.1);
        }
        let Some(path) = offers_path(&url) else {
            self.asked.borrow_mut().push(asked);
            let own = url.rsplit_once("/Perfumes/").map(|(_, path)| path).filter(|path| !path.contains('?'));
            return match own.and_then(|path| self.perfumes.borrow().get(path).cloned()) {
                Some(page) => reply(200, &page),
                None => reply(404, ""),
            };
        };
        // A request through any other proxy would be a fault of the service
        let market = self.market_of(request.proxy.as_deref())?;
        self.asked.borrow_mut().push(asked);
        let answer = match self.offers.borrow_mut().get_mut(&(market, path.to_owned())) {
            Some(Kept::Always(answer)) => Some(answer.clone()),
            Some(Kept::InTurn(answers)) => answers.pop_front(),
            None => None,
        };
        match answer {
            Some(Answer::Page(page)) => reply(200, &page),
            Some(Answer::Status(status, body)) => reply(status, body),
            Some(Answer::Fails(failure)) => Err(failure),
            None => reply(404, ""),
        }
    }
}
