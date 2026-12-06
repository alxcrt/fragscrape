//! What the shops of a market ask for a perfume: the markets there is a way to, the reading
//! of a perfume's offers from the first source, and the queue of readings made as
//! background work.
//!
//! Owner C. `service.ts` 724–745 (`openMarkets`, `priceMarkets`, `restingFor`) and 770–882
//! (`takeOverOldOffers`, `soldAs`, `offerKey`, `offerLoads`, `readOffers`, `loadOffers`,
//! `offerQueue`).
//!
//! A reading has a first part, made when it is asked for (`readOffers` up to its first
//! `await`): whether there is a way to the market, whether that way has budget left,
//! whether this server's own perfume pages rest, and the first step of finding the
//! perfume's page, which takes its place in the source's line. [`load_offers`] makes that
//! part before it makes the promise ([`begin`]), and [`read_queued_offers`] calls it when
//! the queue calls it: so the first reading of a pass has taken its place when
//! `ReadingQueue::add` returns, as in the TypeScript. What follows ([`Begun::rest`]) runs
//! inside the promise everyone shares.
//!
//! From owner A: `super::pages::pages_off_until()` (this server's own perfume pages rest
//! after fake ones, and an offers page is one), `super::pages::resolve_path` and
//! `super::pages::own_page`.

use std::cell::RefCell;
use std::collections::HashMap;
use std::future::Future;

use futures::future::LocalBoxFuture;
use indexmap::IndexMap;
use serde::Serialize;

use super::pages::{own_page, pages_off_until, resolve_path};
use crate::catalog::catalog::{self, CatalogRow};
use crate::catalog::markets::{MARKETS, Market, market_currency};
use crate::catalog::prices::{self, Offer, Sold, Via};
use crate::catalog::readings::{ReadingQueue, ReadingQueueOptions};
use crate::catalog::source::{fetch_html, home_market, perfume_url, route_to};
use crate::catalog::upstream::{Upstream, Urgency};
use crate::errors::{Error, ErrorKind, Result};
use crate::html::Document;
use crate::scrapers::html_extractor::{extract_all_ratings, extract_main_image};
use crate::{clock, logger, rt};

/// Whether something can be asked right now, for /health: `open`, or `resting` (not for
/// the moment).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum MarketState {
    Open,
    Resting,
}

/// The markets there is a way to (this server's own view is always one), in the order of
/// `MARKETS`.
pub(super) fn open_markets() -> Vec<Market> {
    MARKETS.into_iter().filter(|market| route_to(*market).is_some()).collect()
}

/// How each market's shop prices can be asked right now, for /health: `open` (they are
/// read as they are asked for), or `resting` (not for the moment: the source refused, the
/// way to it failed a moment ago, or this server's own perfume pages rest after fake ones).
/// While a market rests, answers that need it are not final; what is stored is answered.
/// Only the markets there is a way to, in the order of `MARKETS`.
pub fn price_markets() -> Result<IndexMap<Market, MarketState>> {
    let mut markets = IndexMap::with_capacity(MARKETS.len());
    for market in MARKETS {
        if let Some(way) = route_to(market) {
            markets.insert(market, if rest_of(&way, market)? > 0 { MarketState::Resting } else { MarketState::Open });
        }
    }
    Ok(markets)
}

/// For how many more seconds a market's offers cannot be read at all: its way pauses, or
/// (the home market) this server's own perfume pages rest. Never less than 0.
pub(super) fn resting_for(market: Market) -> Result<i64> {
    rest_of(&route_to(market).ok_or_else(|| no_way(market))?, market)
}

/// [`resting_for`], of a market whose way is at hand.
fn rest_of(way: &Upstream, market: Market) -> Result<i64> {
    let paused = way.paused_for()?;
    if market != home_market() {
        return Ok(paused.max(0));
    }
    // What is left of the pause after fake pages, in whole seconds, a begun one counted
    let left = pages_off_until() - clock::now_ms();
    Ok(paused.max(left.div_euclid(1000) + i64::from(left.rem_euclid(1000) != 0)).max(0))
}

/// Offers were asked of a market there is no way to.
fn no_way(market: Market) -> Error {
    Error::new(format!("no way to the {market} shops is set"))
}

/// Once, at the first start with markets: what was stored before becomes the home
/// market's (`prices::take_over`). Says in the log how many perfumes' prices were taken over.
pub fn take_over_old_offers() -> Result<()> {
    let home = home_market();
    let taken = prices::take_over(home, |id| Ok(catalog::get_by_id(id)?.as_ref().map(sold_as)))?;
    if taken > 0 {
        logger::info(format!("Shop prices of {taken} perfumes, stored before there were markets, are now the {home} market's"));
    }
    Ok(())
}

/// A perfume as shops sell it: house and name, and its version, by which another product
/// among its offers is told.
pub(super) fn sold_as(row: &CatalogRow) -> Sold {
    Sold { house: row.brand.clone(), name: row.name.clone(), version: row.variant.clone() }
}

/// What a reading is told by among those under way: the market and the catalog id (`offerKey`).
type OfferKey = (Market, i64);

thread_local! {
    /// The readings of offers under way, by market and catalog id (`offerKey`)
    static OFFER_LOADS: RefCell<HashMap<OfferKey, rt::Promise<Result<()>>>> = RefCell::new(HashMap::new());

    /// Perfumes whose offers are to be read as background work, market by market
    /// (readings), inside the share of requests kept for background work. What cannot be
    /// asked now (a pace limit reached, a way resting) stays queued for the next look, a
    /// minute on; the other market's are still read. A reading that was made meanwhile is
    /// not made again. A locked database stops every reading alike: the pass ends, and the
    /// look tries again.
    static OFFER_QUEUE: ReadingQueue<Market> =
        ReadingQueue::new(&MARKETS, ReadingQueueOptions::new("shop offers", 1000, 60 * 1000, read_queued_offers).halts(catalog::database_busy));
}

/// What an offers page says: its offers, and what tells whose page it is.
struct OffersPage {
    offers: Vec<Offer>,
    /// The page's main photo
    photo: Option<String>,
    /// Its scent rating
    rating: Option<f64>,
}

impl OffersPage {
    /// Ask for the offers page at `url` on `way`, and read it. The request takes its place
    /// in the way's line when this is first waited for, which is at once where it is called.
    async fn read(url: &str, market: Market, urgency: Urgency, way: &Upstream) -> Result<Self> {
        let html = fetch_html(url, Some(prices::OFFERS_MARK), urgency, Some(way)).await?;
        // Read once, for the offers and for what tells whose page it is
        let page = Document::parse(&html);
        Ok(Self { offers: prices::offers_in(&page, market), photo: extract_main_image(&page, url), rating: extract_all_ratings(&page).scent })
    }

    /// Whether the page is the perfume's own, as a perfume page is told (`pages::own_page`).
    fn own(&self, path: &str, row: &CatalogRow) -> bool {
        own_page(self.photo.as_deref(), self.rating, path, row)
    }
}

/// A reading whose first part is made: the way can be asked, and the perfume's page is
/// being found.
struct Begun {
    entry: CatalogRow,
    market: Market,
    urgency: Urgency,
    way: Upstream,
    /// The perfume's page at the first source, once it is found
    path: LocalBoxFuture<'static, Result<String>>,
}

/// The first part of a reading (`readOffers` up to its first `await`), made when the
/// reading is asked for. The checks, in this order, before anything is asked: there is a
/// way to the market; that way has budget left for this urgency; for the home market,
/// perfume pages do not rest. Only then the perfume's page is looked for
/// (`pages::resolve_path`, whose first search takes its place in the source's line now).
fn begin(entry: &CatalogRow, market: Market, urgency: Urgency) -> Result<Begun> {
    let way = route_to(market).ok_or_else(|| no_way(market))?;
    // Before anything is asked: a way that cannot be asked now costs no request (finding a
    // perfume's page is one, from here)
    if !way.budget_left(urgency)? {
        return Err(Error::source_busy());
    }
    // This server's own perfume pages rest after fake ones, and an offers page is one. A way
    // through another country leaves from another address. (Finding a perfume's page the
    // first time is a search, from here; searches were never answered with fakes.)
    if market == home_market() && clock::now_ms() < pages_off_until() {
        return Err(Error::source_busy());
    }
    Ok(Begun { entry: entry.clone(), market, urgency, way, path: resolve_path(entry, urgency.into()) })
}

impl Begun {
    /// Read what one market's shops ask for the perfume, from the first source, and store
    /// it (`readOffers` from its first `await` on): an empty list when no shop offers it, or
    /// when the first source has no page for it. Offers whose main photo belongs to another
    /// perfume are asked for once more, as a perfume page is; when they still are, none are
    /// kept. Nor are offers of another market than the one asked for: the page was then not
    /// answered from where it was asked.
    async fn rest(self) -> Result<()> {
        let Self { entry, market, urgency, way, path } = self;
        let path = match path.await {
            Ok(path) => path,
            Err(err) if err.is(ErrorKind::NotAtFirstSource) => return prices::store(entry.id, &[], market, Via::List),
            Err(err) => return Err(err),
        };
        // Finding its page may have given the entry the first source's name for it
        let row = catalog::get_by_id(entry.id)?.unwrap_or(entry);
        let url = prices::offers_url(&perfume_url(&path));
        let mut page = OffersPage::read(&url, market, urgency, &way).await?;
        if !page.own(&path, &row) {
            page = OffersPage::read(&url, market, urgency, &way).await?;
        }
        if !page.own(&path, &row) {
            logger::warn(format!("Perfume {} ({path}): the {market} offers on its page are another perfume's; none kept", row.id));
            return prices::store_unread(row.id, market, Via::List);
        }
        if let Some(currency) = prices::main_currency(&page.offers).filter(|currency| !currency.is_empty() && *currency != market_currency(market)) {
            logger::warn(format!("Perfume {} ({path}): asked for the {market} shops, answered with prices in {currency}; none kept", row.id));
            return prices::store_unread(row.id, market, Via::List);
        }
        prices::store(row.id, &prices::own_offers(&page.offers, &sold_as(&row), false), market, Via::List)
    }
}

/// A reading under way is over when this is dropped, however it ended (also when it broke
/// off, or was never begun): nobody joins it any more (`.finally(() => offerLoads.delete(key))`).
struct UnderWay(OfferKey);

impl Drop for UnderWay {
    fn drop(&mut self) {
        // (Nothing to do when the thread itself is ending.) What is taken out is let go
        // once the map is no longer borrowed
        let over = OFFER_LOADS.try_with(|loads| loads.borrow_mut().remove(&self.0));
        drop(over);
    }
}

/// Read what one market's shops ask for a perfume, from the first source, and store it
/// (`readOffers`): an empty list when no shop offers it, or when the first source has no
/// page for it. Offers whose main photo belongs to another perfume are asked for once
/// more, as a perfume page is; when they still are, none are kept. Nor are offers of
/// another market than the one asked for: the page was then not answered from where it was
/// asked.
///
/// One reading per perfume and market at a time. Rejects only when the source cannot be
/// asked now, or the database cannot be written now (nothing can then be remembered
/// either); any other failure is remembered (`prices::store_unread`), so the page is not
/// asked for again on every request.
///
/// A plain `fn` that answers with a promise: a reading of the same perfume and market
/// under way is joined when this is called, others join this one, and it ends (and stores
/// what it read, or that it could not) with nobody waiting. A new reading's first part
/// ([`begin`]) is made when this is called too; what it finds wrong is the reading's
/// answer, given as every other is, a moment later.
pub(super) fn load_offers(row: &CatalogRow, market: Market, urgency: Urgency) -> rt::Promise<Result<()>> {
    let key = (market, row.id);
    if let Some(load) = OFFER_LOADS.with_borrow(|loads| loads.get(&key).cloned()) {
        return load;
    }
    let id = row.id;
    let begun = begin(row, market, urgency);
    let under_way = UnderWay(key);
    let load = rt::Promise::new(async move {
        let _under_way = under_way;
        let read = match begun {
            Ok(begun) => begun.rest().await,
            Err(err) => Err(err),
        };
        match read {
            Err(err) if !err.is_source_busy() && !catalog::database_busy(&err) => {
                logger::warn(format!("The {market} offers of perfume {id} could not be read: {}", err.message()));
                prices::store_unread(id, market, Via::List)
            }
            read => read,
        }
    });
    OFFER_LOADS.with_borrow_mut(|loads| loads.insert(key, load.clone()));
    load
}

/// How many readings of offers are under way. For tests: none is left behind.
#[cfg(test)]
pub(super) fn offers_being_read() -> usize {
    OFFER_LOADS.with_borrow(HashMap::len)
}

/// The queue of offers to read as background work ([`OFFER_QUEUE`]). `prices` adds to it;
/// the queue-wide functions (`forget_queued_offers`, `offers_idle`, `offers_queued`) ask
/// it and the search queue together.
pub(super) fn offer_queue() -> ReadingQueue<Market> {
    OFFER_QUEUE.with(Clone::clone)
}

/// One reading of the queue (`offerQueue`'s `read`): the perfume's offers in this market,
/// in the background, unless the catalog no longer has the perfume or a reading made
/// meanwhile has stored offers that are not due.
///
/// A plain `fn`: whether the reading is still needed is looked up, and it is begun
/// ([`load_offers`]), when the queue calls this; the future only waits for it.
fn read_queued_offers(id: i64, market: Market) -> impl Future<Output = Result<()>> {
    let begun = (|| {
        let Some(row) = catalog::get_by_id(id)? else { return Ok(None) };
        let due = prices::held(id, market, Via::List)?.is_none_or(|stored| stored.due);
        Ok(due.then(|| load_offers(&row, market, Urgency::Background)))
    })();
    async move {
        match begun {
            Ok(Some(load)) => load.await,
            Ok(None) => Ok(()),
            Err(err) => Err(err),
        }
    }
}

/// What the tests of the prices share: this owner's three test files stand in it.
#[cfg(test)]
#[path = "prices_world.rs"]
pub(super) mod world;

#[cfg(test)]
#[path = "offers_test.rs"]
mod tests;
