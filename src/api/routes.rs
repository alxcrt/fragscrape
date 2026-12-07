//! The routes: everything under `/api` and the images (src/api/routes/simple.ts), and
//! `/health` (src/index.ts). [`crate::api::app`] puts them in place, in index.ts's order.
//!
//! Each route reads its input by its schema, asks the service, and writes the answer in
//! the API's envelope; nothing else is decided here. What the TypeScript did before a
//! handler's first `await` (reading the input, and starting whatever the service starts
//! when it is called) is done when the request arrives, before the handler becomes a task.
//!
//! API 3.0 adds, and changes nothing an API 2.12 client reads:
//!
//! - `missing` in the envelope of `GET /api/perfumes?ids=` and `POST /api/prices`: the ids
//!   asked for that the catalogue does not hold, in the order asked, left out when none;
//! - `pricingRevision` in the envelope of both price answers ([`prices::REVISION`]);
//! - `pending: true` in the `data` of one perfume's prices whenever the envelope says
//!   `incomplete` (as each perfume of a shelf has always said it);
//! - `Retry-After` on every answer whose envelope has `retryAfter`, in the same seconds
//!   (the envelope's builder, [`Response::answer`]), and on every 429 and 503 (the kit);
//! - `GET /api/changes` ([`crate::catalog::changes`]).

use std::borrow::Cow;
use std::cell::{Cell, RefCell};
use std::future::Future;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::rc::Rc;
use std::sync::OnceLock;
use std::time::Instant;

use futures::future::try_join_all;
use http::header::{CACHE_CONTROL, ETAG};
use http::{HeaderName, HeaderValue};
use indexmap::{IndexMap, IndexSet};
use serde::Serialize;
use serde_json::Value;

use crate::api::middleware::validate;
use crate::api::validation::{Rule, list, number, object, one_of, optional, positive_int_param, text, union};
use crate::api_docs::guide::API_VERSION;
use crate::catalog::catalog::{self, CatalogRow};
use crate::catalog::image_variant::{parse_variant, variant_key};
use crate::catalog::markets::Market;
use crate::catalog::service::{self, ImageSize, Item, MarketState, PriceAnswer, PriceOptions, Ranked, Shelf, ShelfItem, ShelfPrices, Suggestions};
use crate::catalog::upstream::Urgency;
use crate::catalog::{changes, prices};
use crate::config::Config;
use crate::errors::{Error, Result};
use crate::http::app::panicked;
use crate::http::rate_limit::{Key, Options};
use crate::http::security::CROSS_ORIGIN_RESOURCE_POLICY;
use crate::http::{App, Flow, Input, RateLimit, Request, Response};
use crate::utils::api_response::Incomplete;
use crate::{clock, database, js, logger, rt};

/// How soon an incomplete search answer is worth asking for again: the shortest pace window.
const SEARCH_RETRY_SECONDS: i64 = 30;

/// How soon a batch answer with notes still to be read is worth asking for again
const NOTES_RETRY_SECONDS: i64 = 60;

/// How soon prices that could not be read yet are worth asking for again: one perfume, and a list
const PRICE_RETRY_SECONDS: i64 = 30;
const PRICES_RETRY_SECONDS: i64 = 60;

/// How sure a match has to be to be given as the match, and not as the first alternative.
const MATCH_CONFIDENCE: f64 = 0.55;

/// How many texts of one `POST /api/match` are matched at a time.
const MATCHES_AT_A_TIME: usize = 3;

/// The address image links in answers begin with: the one the settings name
/// (`PUBLIC_URL`), or where the client reached the service.
#[derive(Debug, Clone)]
struct Base(Option<Rc<str>>);

impl Base {
    fn new(config: &Config) -> Self {
        Self(Some(config.api.public_url.as_str()).filter(|url| !url.is_empty()).map(Rc::from))
    }

    /// `config.api.publicUrl || req.protocol + '://' + req.get('host')`
    fn of(&self, request: &Request) -> Cow<'_, str> {
        match &self.0 {
            Some(url) => Cow::Borrowed(url),
            None => Cow::Owned(request.origin()),
        }
    }
}

// ---------- what each route reads ----------

/// `autocompleteQuery`
#[derive(Debug, Clone, PartialEq, Serialize)]
pub(crate) struct AutocompleteQuery {
    pub q: String,
    pub limit: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub brand: Option<String>,
}

pub(crate) fn autocomplete_query() -> impl Rule<Out = AutocompleteQuery> {
    object(|o| {
        let q = o.field("q", text().trim().min_or(1, "q is required").max(100));
        let limit = o.field("limit", positive_int_param("limit").max(50).default(8));
        let brand = o.field("brand", optional(text().trim().min(1).max(100)));
        Some(AutocompleteQuery { q: q?, limit: limit?, brand: brand? })
    })
}

/// `matchInput`
#[derive(Debug, Clone, PartialEq, Serialize)]
pub(crate) struct MatchInput {
    pub text: String,
    pub limit: i64,
}

pub(crate) fn match_input() -> impl Rule<Out = MatchInput> {
    object(|o| {
        let wanted = o.field("text", text().trim().min_or(1, "text is required").max(500));
        let limit = o.field("limit", positive_int_param("limit").max(10).default(5));
        Some(MatchInput { text: wanted?, limit: limit? })
    })
}

/// What a `POST /api/match` asks to be matched: one text, or several.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Wanted {
    Text(String),
    Texts(Vec<String>),
}

/// `matchBody`: one text, or several
#[derive(Debug, Clone, PartialEq, Serialize)]
pub(crate) struct MatchBody {
    #[serde(flatten)]
    pub wanted: Wanted,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub limit: Option<i64>,
}

pub(crate) fn match_body() -> impl Rule<Out = MatchBody> {
    let limit = || optional(number().int().min(1).max(10));
    union((
        object(move |o| {
            let one = o.field("text", text().trim().min(1).max(2000));
            let limit = o.field("limit", limit());
            Some(MatchBody { wanted: Wanted::Text(one?), limit: limit? })
        }),
        object(move |o| {
            let several = o.field("texts", list(text().trim().min(1).max(2000)).min(1).max(20));
            let limit = o.field("limit", limit());
            Some(MatchBody { wanted: Wanted::Texts(several?), limit: limit? })
        }),
    ))
}

/// What a batch answer can carry beyond the basic records
const BATCH_INCLUDES: &[&str] = &["notes"];

/// `^\d+(,\d+)*$`
fn comma_separated_numbers(sent: &str) -> bool {
    sent.split(',').all(|part| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit()))
}

/// `idsQuery`. The ids are the numbers JavaScript reads the digits as (`Number`), each once.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub(crate) struct IdsQuery {
    pub ids: Vec<f64>,
    pub include: Vec<&'static str>,
}

pub(crate) fn ids_query() -> impl Rule<Out = IdsQuery> {
    object(|o| {
        let ids = o.field(
            "ids",
            text()
                .matching(comma_separated_numbers, "ids must be comma-separated numbers")
                .map(|sent| sent.split(',').map(|id| js::to_number(id).to_bits()).collect::<IndexSet<u64>>())
                .refine(|ids| ids.len() <= 50, "at most 50 ids"),
        );
        let include = o.field(
            "include",
            optional(text())
                .map(|sent| sent.unwrap_or_default().split(',').map(|part| js::trim(part).to_owned()).filter(|part| !part.is_empty()).collect::<Vec<String>>())
                .pipe(list(one_of(BATCH_INCLUDES).message("include must be one of notes"))),
        );
        Some(IdsQuery { ids: ids?.into_iter().map(f64::from_bits).collect(), include: include? })
    })
}

/// `z.object({ id: positiveIntParam('id') })`, of the path
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub(crate) struct IdParams {
    pub id: i64,
}

pub(crate) fn id_params() -> impl Rule<Out = IdParams> {
    object(|o| Some(IdParams { id: o.field("id", positive_int_param("id"))? }))
}

/// `currencyCode`
fn currency_code() -> impl Rule<Out = String> {
    text()
        .trim()
        .matching(|sent| sent.len() == 3 && sent.bytes().all(|byte| byte.is_ascii_alphabetic()), "a three-letter currency code, e.g. EUR")
        .map(|code| code.to_uppercase())
}

/// The names of the markets (`MARKETS`), as a request names them
pub(crate) const MARKET_CODES: &[&str] = &["eu", "us"];

/// `marketCode`: whose shops to ask first, one of the markets (catalog/markets.rs)
fn market_code() -> impl Rule<Out = Market> {
    text()
        .trim()
        .lower()
        .pipe(one_of(MARKET_CODES).message("market must be one of eu, us"))
        .try_map(|code| Market::named(code).ok_or_else(|| "market must be one of eu, us".to_owned()))
}

/// `pricesQuery`
#[derive(Debug, Clone, PartialEq, Serialize)]
pub(crate) struct PricesQuery {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ml: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub currency: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub market: Option<Market>,
}

pub(crate) fn prices_query() -> impl Rule<Out = PricesQuery> {
    object(|o| {
        let ml = o.field(
            "ml",
            optional(text()).try_map(|sent| match sent.as_deref() {
                None | Some("") => Ok(None),
                Some(sent) => {
                    Some(js::to_number(sent)).filter(|ml| (0.5..=2000.0).contains(ml)).map(Some).ok_or_else(|| "ml must be between 0.5 and 2000".to_owned())
                }
            }),
        );
        let currency = o.field("currency", optional(currency_code()));
        let market = o.field("market", optional(market_code()));
        Some(PricesQuery { ml: ml?, currency: currency?, market: market? })
    })
}

/// One perfume of a `POST /api/prices`
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub(crate) struct PricesItem {
    pub id: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ml: Option<f64>,
}

/// `pricesBody`
#[derive(Debug, Clone, PartialEq, Serialize)]
pub(crate) struct PricesBody {
    pub items: Vec<PricesItem>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub currency: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub market: Option<Market>,
}

pub(crate) fn prices_body() -> impl Rule<Out = PricesBody> {
    object(|o| {
        let item = object(|o| {
            let id = o.field("id", number().int().positive());
            let ml = o.field("ml", optional(number().min(0.5).max(2000.0)));
            Some(PricesItem { id: id?, ml: ml? })
        });
        let items = o.field("items", list(item).min(1).max(50));
        let currency = o.field("currency", optional(currency_code()));
        let market = o.field("market", optional(market_code()));
        Some(PricesBody { items: items?, currency: currency?, market: market? })
    })
}

/// The path of `GET /api/brands/:name`
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct BrandParams {
    pub name: String,
}

pub(crate) fn brand_params() -> impl Rule<Out = BrandParams> {
    object(|o| Some(BrandParams { name: o.field("name", text().trim().min(1).max(100))? }))
}

/// The query of `GET /api/brands/:name`
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub(crate) struct BrandQuery {
    pub page: i64,
}

pub(crate) fn brand_query() -> impl Rule<Out = BrandQuery> {
    object(|o| Some(BrandQuery { page: o.field("page", positive_int_param("page").max(500).default(1))? }))
}

/// `rankingsQuery`
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub(crate) struct RankingsQuery {
    pub category: &'static str,
    pub page: i64,
    pub limit: i64,
    pub production: &'static str,
    pub edition: &'static str,
}

pub(crate) fn rankings_query() -> impl Rule<Out = RankingsQuery> {
    object(|o| {
        let category = o.field("category", one_of(&["mens", "womens", "unisex"]));
        let page = o.field("page", positive_int_param("page").max(100).default(1));
        let limit = o.field("limit", positive_int_param("limit").max(100).default(20));
        let production = o.field("production", optional(one_of(&["in-production", "discontinued", "all"])).or("all"));
        let edition = o.field("edition", optional(one_of(&["regular", "limited", "collectors", "all"])).or("all"));
        Some(RankingsQuery { category: category?, page: page?, limit: limit?, production: production?, edition: edition? })
    })
}

/// The query of `GET /api/changes` (API 3.0): where the client has read to, and how many
/// perfumes one answer may list.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub(crate) struct ChangesQuery {
    /// `None` when no cursor was sent: the client begins at the present
    #[serde(skip_serializing_if = "Option::is_none")]
    pub since: Option<i64>,
    pub limit: i64,
}

pub(crate) fn changes_query() -> impl Rule<Out = ChangesQuery> {
    object(|o| {
        let since = o.field(
            "since",
            optional(text().matching(
                |sent| !sent.is_empty() && sent.bytes().all(|byte| byte.is_ascii_digit()),
                "since must be the cursor of an earlier answer, or 0 for every change",
            ))
            // A number no cursor can be is one from the future like any other
            .map(|sent| sent.map(|digits| digits.parse::<i64>().unwrap_or(i64::MAX))),
        );
        let limit = o.field("limit", positive_int_param("limit").max(changes::MAX_LIMIT as i64).default(changes::DEFAULT_LIMIT as i64));
        Some(ChangesQuery { since: since?, limit: limit? })
    })
}

// ---------- what the routes answer with ----------

/// A record with how sure the match is (`{ ...toItem(row), confidence }`)
#[derive(Serialize)]
struct Matched {
    #[serde(flatten)]
    item: Item,
    confidence: f64,
}

/// What a text was matched to
#[derive(Serialize)]
struct MatchResult {
    r#match: Option<Matched>,
    alternatives: Vec<Matched>,
    /// The size the text names: what the bottle's price is asked for (`ml` of the prices call)
    ml: Option<f64>,
}

/// One of several texts, and what it was matched to (`{ text, ...matchResult }`)
#[derive(Serialize)]
struct TextMatch {
    text: String,
    #[serde(flatten)]
    result: MatchResult,
}

/// A record with its place in a ranking (`{ rank, ...toItem(row) }`)
#[derive(Serialize)]
struct RankedItem {
    rank: i64,
    #[serde(flatten)]
    item: Item,
}

/// The records of `rows`, as lists show them.
fn items(rows: &[CatalogRow], base_url: &str) -> Result<Vec<Item>> {
    rows.iter().map(|row| service::to_item(row, base_url)).collect()
}

/// `matchResult`
fn match_result(base_url: &str, wanted: &str, ranked: &[Ranked]) -> Result<MatchResult> {
    let matched = |found: &Ranked| Ok(Matched { item: service::to_item(&found.row, base_url)?, confidence: found.score });
    let sure = ranked.first().filter(|top| top.score >= MATCH_CONFIDENCE);
    Ok(MatchResult {
        r#match: sure.map(matched).transpose()?,
        alternatives: ranked.iter().skip(usize::from(sure.is_some())).map(matched).collect::<Result<_>>()?,
        ml: prices::size_in_text(wanted),
    })
}

/// Have the images of the first `count` perfumes of `ranked` prepared ahead of time.
fn prefetch_top(ranked: &[Ranked], count: usize) -> Result<()> {
    let mut ids = [0_i64; 3];
    let top = ranked.len().min(count).min(ids.len());
    for (id, found) in ids.iter_mut().zip(ranked) {
        *id = found.row.id;
    }
    service::prefetch_images(&ids[..top])
}

/// A text matched, with the image of the best match prepared ahead of time.
async fn matched(base_url: &str, wanted: &str, limit: usize) -> Result<MatchResult> {
    let ranked = service::r#match(wanted, limit).await?;
    prefetch_top(&ranked, 1)?;
    match_result(base_url, wanted, &ranked)
}

/// `work` done for every item, at most `concurrency` of them at a time, the answers in the
/// order of the items (`mapLimit`). As many workers as that take the items in turn, each
/// the next one when it is done with its own; the first failure is the answer, and what
/// the other workers had begun still comes to its end.
pub(crate) async fn map_limit<T, R, F, Fut>(items: Vec<T>, concurrency: usize, work: F) -> Result<Vec<R>>
where
    T: 'static,
    R: 'static,
    F: Fn(T) -> Fut + 'static,
    Fut: Future<Output = Result<R>> + 'static,
{
    struct Line<T, R, F> {
        items: RefCell<Vec<Option<T>>>,
        next: Cell<usize>,
        out: RefCell<Vec<Option<R>>>,
        work: F,
    }
    let count = items.len();
    let line = Rc::new(Line {
        items: RefCell::new(items.into_iter().map(Some).collect()),
        next: Cell::new(0),
        out: RefCell::new(std::iter::repeat_with(|| None).take(count).collect()),
        work,
    });
    let workers: Vec<rt::Promise<Result<()>>> = (0..concurrency.min(count))
        .map(|_| {
            let line = Rc::clone(&line);
            rt::Promise::new(async move {
                loop {
                    let at = line.next.get();
                    let Some(item) = line.items.borrow_mut().get_mut(at).and_then(Option::take) else { return Ok(()) };
                    line.next.set(at + 1);
                    let made = (line.work)(item).await?;
                    if let Some(slot) = line.out.borrow_mut().get_mut(at) {
                        *slot = Some(made);
                    }
                }
            })
        })
        .collect();
    try_join_all(workers).await?;
    let out = line.out.take();
    out.into_iter().collect::<Option<Vec<R>>>().ok_or_else(|| Error::new("an item was left without its answer"))
}

/// The ids asked for that the answer has nothing for, in the order asked, each once.
/// `answered` are the ids of the answer, which keeps the order asked and leaves out what
/// the catalogue does not hold.
fn missing(asked: impl Iterator<Item = f64>, answered: impl Iterator<Item = i64>) -> Vec<f64> {
    let mut answered = answered.peekable();
    let mut missing = Vec::new();
    for id in asked {
        if answered.peek().is_some_and(|found| *found as f64 == id) {
            answered.next();
        } else if !missing.contains(&id) {
            missing.push(id);
        }
    }
    missing
}

/// An id a request named, as the catalogue numbers its perfumes; `None` for a number no
/// perfume can have (JavaScript read "99999999999999999999" as 1e20).
fn catalogue_id(id: f64) -> Option<i64> {
    const LARGEST: f64 = 9_007_199_254_740_991.0;
    (id.fract() == 0.0 && (0.0..=LARGEST).contains(&id)).then_some(id as i64)
}

/// A handler that is given the address image links begin with.
fn with_base<F, Fut>(base: &Base, handler: F) -> impl Fn(Request) -> Fut + 'static
where
    F: Fn(Request, Base) -> Fut + 'static,
    Fut: Future<Output = Result<Response>> + 'static,
{
    let base = base.clone();
    move |request| handler(request, base.clone())
}

/// Everything under `/api` (the router of simple.ts, and `GET /api/changes`).
pub(crate) fn api(app: &mut App, config: &Config) {
    let base = Base::new(config);

    // GET /api/autocomplete?q=cre&limit=8[&brand=Creed]
    app.get(
        "/api/autocomplete",
        with_base(&base, |request, base| async move {
            let AutocompleteQuery { q, limit, brand } = validate::query(&request, autocomplete_query())?;
            let Suggestions { ranked, complete } = service::suggest(&q, usize::try_from(limit).unwrap_or(0), brand.as_deref()).await?;
            // Keystrokes are frequent: prepare only the top suggestions' images ahead of time
            prefetch_top(&ranked, 3)?;
            let base_url = base.of(&request);
            let found = ranked.iter().map(|found| service::to_item(&found.row, &base_url)).collect::<Result<Vec<Item>>>()?;
            // Not everything could be looked up (a pace limit was reached): an empty list is then
            // not "no such perfume", and the same request is worth sending again shortly
            let incomplete = (!complete).then_some(Incomplete { retry_after: Some(SEARCH_RETRY_SECONDS) });
            Ok(Response::answer(&found).incomplete(incomplete).send())
        }),
    );

    // GET /api/match?text=CREED AVENTUS eau de parfum 100ml
    app.get(
        "/api/match",
        with_base(&base, |request, base| async move {
            let MatchInput { text, limit } = validate::query(&request, match_input())?;
            Ok(Response::success(&matched(&base.of(&request), &text, usize::try_from(limit).unwrap_or(0)).await?))
        }),
    );

    // POST /api/match { "text": "..." } for one text, or { "texts": [...] } (up to 20,
    // e.g. every bottle read from one shelf photo) for one result per text, in order.
    app.post(
        "/api/match",
        with_base(&base, |request, base| async move {
            let MatchBody { wanted, limit } = validate::body(&request, match_body())?;
            let limit = usize::try_from(limit.unwrap_or(5)).unwrap_or(0);
            let base_url: Rc<str> = Rc::from(base.of(&request));
            match wanted {
                Wanted::Text(one) => Ok(Response::success(&matched(&base_url, &one, limit).await?)),
                Wanted::Texts(several) => {
                    let results = map_limit(several, MATCHES_AT_A_TIME, move |wanted: String| {
                        let base_url = Rc::clone(&base_url);
                        async move {
                            let result = matched(&base_url, &wanted, limit).await?;
                            Ok(TextMatch { text: wanted, result })
                        }
                    })
                    .await?;
                    Ok(Response::success(&results))
                }
            }
        }),
    );

    // GET /api/perfumes?ids=1,2,3 (up to 50)[&include=notes]: basic records with image state, in the order given
    {
        let base = base.clone();
        app.get_now("/api/perfumes", move |request| {
            let IdsQuery { ids, include } = validate::query(request, ids_query())?;
            let known: Vec<i64> = ids.iter().copied().filter_map(catalogue_id).collect();
            let service::Batch { items, pending } = service::batch(&known, &base.of(request), include.contains(&"notes"))?;
            let missing = missing(ids.iter().copied(), items.iter().map(|found| found.item.id));
            let incomplete = pending.then_some(Incomplete { retry_after: Some(NOTES_RETRY_SECONDS) });
            Ok(Response::answer(&items).incomplete(incomplete).missing(&missing).send())
        });
    }

    // GET /api/perfumes/:id
    app.get(
        "/api/perfumes/:id",
        with_base(&base, |request, base| {
            // The reading is joined or started as the request arrives
            let reading = validate::params(&request, id_params()).map(|IdParams { id }| service::detail(id, &base.of(&request)));
            async move {
                let detail = reading?.await?;
                service::prefetch_images(&[detail.item.id])?;
                Ok(Response::success(&detail))
            }
        }),
    );

    // GET /api/perfumes/:id/prices?ml=100&currency=EUR: what shops ask for it, per bottle size
    app.get("/api/perfumes/:id/prices", |request: Request| async move {
        let PricesQuery { ml, currency, market } = validate::query(&request, prices_query())?;
        let IdParams { id } = validate::params(&request, id_params())?;
        let PriceAnswer { prices: found, complete, retry_after } = service::prices(id, &PriceOptions { ml, currency, market }, true).await?;
        let incomplete = (!complete).then(|| Incomplete { retry_after: Some(PRICE_RETRY_SECONDS.max(retry_after.unwrap_or(0))) });
        // API 3.0: the perfume says itself that its prices are not final yet, as each perfume of a shelf does
        let data = ShelfPrices { prices: found, pending: incomplete.map(|_| true) };
        Ok(Response::answer(&data).incomplete(incomplete).pricing_revision(prices::REVISION).send())
    });

    // POST /api/prices { "items": [{ "id": 12, "ml": 100 }, { "id": 5 }], "currency": "EUR" }:
    // a whole shelf in one call (up to 50), answered from what is stored.
    app.post("/api/prices", |request: Request| async move {
        let PricesBody { items, currency, market } = validate::body(&request, prices_body())?;
        let asked: Vec<ShelfItem> = items.iter().map(|item| ShelfItem { id: item.id, ml: item.ml }).collect();
        let Shelf { prices: found, retry_after } = service::shelf(&asked, currency.as_deref(), market).await?;
        // The envelope's `retryAfter` is the whole shelf's. (A perfume's own would go here,
        // beside its `pending`: `service::shelf` would have to hand on what each perfume's
        // answer named, which it folds into the soonest of them.)
        let incomplete =
            found.iter().any(|one| one.pending == Some(true)).then(|| Incomplete { retry_after: Some(PRICES_RETRY_SECONDS.max(retry_after.unwrap_or(0))) });
        let missing = missing(asked.iter().map(|item| item.id as f64), found.iter().map(|one| one.prices.id));
        Ok(Response::answer(&found).incomplete(incomplete).missing(&missing).pricing_revision(prices::REVISION).send())
    });

    // GET /api/brands/:name?page=1
    app.get(
        "/api/brands/:name",
        with_base(&base, |request, base| {
            let listing = validate::query(&request, brand_query())
                .and_then(|BrandQuery { page }| Ok(service::brand(&validate::params(&request, brand_params())?.name, page)));
            async move { Ok(Response::success(&items(&listing?.await?, &base.of(&request))?)) }
        }),
    );

    // GET /api/rankings?category=unisex
    app.get(
        "/api/rankings",
        with_base(&base, |request, base| {
            let asked = validate::query(&request, rankings_query())
                .map(|query| (query, service::rankings(query.category, query.page, query.production, query.edition, Urgency::Waiting)));
            async move {
                let (RankingsQuery { page, limit, .. }, ranking) = asked?;
                let rows = ranking.await?;
                let base_url = base.of(&request);
                let before = (page - 1) * i64::try_from(rows.len()).unwrap_or(i64::MAX);
                let ranked = (1..)
                    .zip(rows.iter().take(usize::try_from(limit).unwrap_or(0)))
                    .map(|(place, row)| Ok(RankedItem { rank: before + place, item: service::to_item(row, &base_url)? }))
                    .collect::<Result<Vec<_>>>()?;
                Ok(Response::success(&ranked))
            }
        }),
    );

    // GET /api/stats: how many perfumes there are, and how many this service holds
    app.get_now("/api/stats", |_| Ok(Response::success(&crate::catalog::stats::summary()?))).with(Rc::new(|request: &mut Request| {
        // The counts are read once a day. (Set before the counts are asked for, as the
        // TypeScript sets it: an answer that fails carries it as well.)
        request.answer_headers_mut().insert(CACHE_CONTROL, HeaderValue::from_static("private, max-age=3600"));
        Ok(Flow::Next)
    }));

    // GET /api/changes?since=<cursor>&limit=200 (API 3.0): which perfumes to fetch again
    app.get_now("/api/changes", |request| {
        let ChangesQuery { since, limit } = validate::query(request, changes_query())?;
        Ok(Response::success(&changes::since(since, usize::try_from(limit).unwrap_or(changes::DEFAULT_LIMIT))?))
    });
}

// ---------- the images ----------

/// `imageSize`: the stored size a request asks for (`size=small|large|xl`, small unless said)
fn image_size(request: &Request) -> ImageSize {
    match request.query().text("size").as_deref() {
        Some("xl") => ImageSize::Xl,
        Some("large") => ImageSize::Large,
        _ => ImageSize::Small,
    }
}

/// `parseInt(req.params.id, 10)`; `None` when it is no number.
fn image_id(request: &Request) -> Option<i64> {
    js::parse_int(&request.param("id")?)
}

static CF_CONNECTING_IP: HeaderName = HeaderName::from_static("cf-connecting-ip");

/// Cloudflare's visitor header is honored only from a trusted proxy.
fn visitor(request: &Request) -> Key {
    if request.trusts_peer() {
        let mut lines = request.headers().get_all(&CF_CONNECTING_IP).iter();
        if let (Some(first), None) = (lines.next(), lines.next())
            && let Ok(ip) = first.to_str()
            && let Ok(address) = ip.parse::<std::net::IpAddr>()
        {
            return Key::address(address);
        }
    }
    Key::client(request)
}

/// `String(value)` of what a query gives under a name.
fn written(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Array(list) => list.iter().map(|one| if one.is_null() { String::new() } else { written(one) }).collect::<Vec<_>>().join(","),
        Value::Object(_) => "[object Object]".to_owned(),
        other => other.to_string(),
    }
}

/// Whether a request names the picture it is given: `String(version) === String(req.query.t ?? '')`.
fn names_version(request: &Request, version: &str) -> bool {
    match request.query().get("t") {
        Input::Text(t) => t == version,
        Input::Json(t) => written(&t) == version,
        _ => version.is_empty(),
    }
}

/// The `Content-Type` of an image, without a copy for the kinds the service makes.
fn content_type(kind: &str) -> Result<HeaderValue> {
    Ok(match kind {
        "image/webp" => HeaderValue::from_static("image/webp"),
        "image/avif" => HeaderValue::from_static("image/avif"),
        "image/png" => HeaderValue::from_static("image/png"),
        "image/jpeg" => HeaderValue::from_static("image/jpeg"),
        other => HeaderValue::from_str(other).map_err(|_| Error::new(format!("An image of a kind no header can name: {other:?}")))?,
    })
}

/// The public image route (no API key, for `<img>` tags): `GET /images/:id.webp?size=small|large|xl`,
/// and made to order: `.webp|.avif|.png|.jpg` with `w`, `fit=trim`, `pad`, `bg` (image_variant.rs).
pub(crate) fn images(app: &mut App) {
    // Stored images are served without limit. A request that starts work (a photo download
    // and a place in the cut-out queue) is limited per visitor, so one client cannot walk
    // every id at once. The limit is far above a real page: a shelf of 300 new bottles fits.
    let work =
        RateLimit::new(Options { window_ms: 60 * 1000, max: 300, legacy_headers: false, message: "Too many new images requested at once; retry shortly" })
            .key(visitor)
            .skip(|request| match image_id(request) {
                Some(id) => service::image_stored(id, image_size(request)),
                None => Ok(true),
            });
    // Made-to-order images (a width, a crop, a format) cost a little computing each the first
    // time. Far above what a page needs; repeats are answered by the CDN and from memory.
    let variants = RateLimit::new(Options {
        window_ms: 60 * 1000,
        max: 600,
        legacy_headers: false,
        message: "Too many different images requested at once; retry shortly",
    })
    .key(visitor)
    .skip(|request| {
        let Ok(Some(variant)) = parse_variant(request.query(), &request.param("ext").unwrap_or_default()) else { return Ok(true) };
        match image_id(request) {
            Some(id) => service::image_variant_ready(id, &variant),
            None => Ok(true),
        }
    });

    let route = app.get("/images/:id.:ext(webp|avif|png|jpg|jpeg)", |request: Request| {
        // What is asked for is read, and the stored image's cut-out queued, as the request arrives
        let asked = (|| {
            let Some(id) = image_id(&request).filter(|id| *id >= 1) else { return Ok(None) };
            let size = image_size(&request);
            let variant = parse_variant(request.query(), &request.param("ext").unwrap_or_default())?;
            let stored = if variant.is_none() { Some(service::image(id, size)) } else { None };
            Ok(Some((id, size, variant, stored)))
        })();
        async move {
            let asked: Result<_> = asked;
            let Some((id, size, variant, stored)) = asked? else { return Ok(Response::failure("Invalid image id", 400)) };
            let image = match (&variant, stored) {
                (Some(variant), _) => service::image_variant(id, variant).await?,
                (None, Some(stored)) => stored.await?,
                (None, None) => None,
            };
            let Some(image) = image else { return Ok(Response::failure("Image not found", 404)) };
            let version = image.version.map(|version| version.to_string()).unwrap_or_default();
            // - Plain photo while the cut-out is queued: revalidate every time, so the same URL
            //   shows the cut-out as soon as it is ready.
            // - Cut-out requested with its current render time (`t`): cache for a day. Not
            //   "immutable": a re-render (better model or repair) must reach apps that saved the URL.
            // - Cut-out requested without `t` or with an older one (a saved link): cache briefly, so
            //   it picks up re-renders within minutes.
            let current = image.is_final && image.version.is_some() && names_version(&request, &version);
            let cache = if !image.is_final {
                "no-cache"
            } else if current {
                "public, max-age=86400"
            } else {
                "public, max-age=300"
            };
            // The ETag carries the real render time, so revalidation is a cheap 304 (which
            // the answer becomes by itself when the client holds this very picture)
            let made = if image.is_final { "final" } else { "plain" };
            let etag = match &variant {
                Some(variant) => format!("\"{id}-{made}-{}-{version}\"", variant_key(variant)),
                None => format!("\"{id}-{made}-{}-{version}\"", size.name()),
            };
            Ok(Response::bytes(content_type(&image.content_type)?, image.body)
                // Images are meant for <img> tags on other sites; the default policy would block them there
                .with(CROSS_ORIGIN_RESOURCE_POLICY.clone(), HeaderValue::from_static("cross-origin"))
                .cache_control(cache)
                .with(ETAG, etag))
        }
    });
    route.with(work.middleware()).with(variants.middleware());
}

// ---------- /health ----------

static STARTED: OnceLock<Instant> = OnceLock::new();

/// When the process started, as far as the service knows: the first time this was asked
/// (the executable asks first thing). `/health` counts its uptime from here.
pub fn started() -> Instant {
    *STARTED.get_or_init(Instant::now)
}

#[derive(Serialize)]
struct Uptime {
    seconds: u64,
    readable: String,
}

#[derive(Serialize)]
struct DatabaseHealth {
    status: &'static str,
}

/// Public: only what a monitor or a client needs, nothing about the server's setup
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Health {
    status: &'static str,
    timestamp: String,
    uptime: Uptime,
    database: DatabaseHealth,
    api_key_required: bool,
    image_queue: i64,
    /// Whose shops prices can be asked of, whether the way to them is open just now ...
    price_markets: IndexMap<Market, MarketState>,
    /// ... and whether prices are also looked for on the web, where that is set up
    #[serde(skip_serializing_if = "Option::is_none")]
    price_search: Option<MarketState>,
    /// How many readings of prices wait
    price_queue: usize,
    api_version: &'static str,
}

#[derive(Serialize)]
struct Unhealthy {
    status: &'static str,
    timestamp: String,
    error: &'static str,
}

fn health(api_key_required: bool) -> Result<Health> {
    let db_ok = database::health_check();
    let uptime = started().elapsed().as_secs();
    Ok(Health {
        status: if db_ok { "healthy" } else { "degraded" },
        timestamp: clock::now_iso(),
        uptime: Uptime { seconds: uptime, readable: format!("{}h {}m", uptime / 3600, uptime % 3600 / 60) },
        database: DatabaseHealth { status: if db_ok { "ok" } else { "error" } },
        api_key_required,
        image_queue: catalog::image_queue_length()?,
        price_markets: service::price_markets()?,
        price_search: service::price_search()?,
        price_queue: service::offers_queued(),
        api_version: API_VERSION,
    })
}

/// `GET /health`: whether the service is up, for a monitor. Whatever keeps the answer from
/// being put together (a failure, or a fault of the code) is logged and answered 503.
pub(crate) fn health_route(app: &mut App, config: &Config) {
    let api_key_required = !config.api.api_keys.is_empty();
    app.get_now("/health", move |_| {
        let made = catch_unwind(AssertUnwindSafe(|| health(api_key_required))).unwrap_or_else(|panic| Err(panicked(&*panic)));
        Ok(match made {
            Ok(health) => Response::json(200, &health),
            Err(error) => {
                logger::error(format!("Health check error: {error}"));
                Response::json(503, &Unhealthy { status: "error", timestamp: clock::now_iso(), error: "Health check failed" })
            }
        })
    });
}

#[cfg(test)]
#[path = "routes_test.rs"]
mod tests;
