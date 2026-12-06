//! Prices found by a web search, for perfumes no shop list carries: whether one is still
//! to be made, the making, and the queue that makes them one at a time.
//!
//! Owner C. `service.ts` 761–768 (`priceSearch`) and 884–942 (`namesIt`, `searchOffers`,
//! `toSearch`, `searchQueue`). `SEARCH_SOON` and `SEARCH_PATIENCE` (943–951) are used by
//! `prices` alone and are in [`super::price_answers`].
//!
//! A queued search has a first part, made when the queue calls for it
//! ([`read_queued_search`], a plain `fn`): the catalog is asked for the perfume, the lists
//! whether one gives a price by now, and the search is begun, which checks its budget and
//! spends from it. `prices` reads how long the next search has to wait
//! (`web_discovery::wait_for`) right after it has queued one: by then the search it started
//! must have spent its place, as in the TypeScript, or the answer names another time.
//!
use std::cell::RefCell;
use std::future::Future;
use std::rc::Rc;

use futures::FutureExt;
use futures::future::LocalBoxFuture;

use super::offers::{MarketState, open_markets, sold_as};
use super::search::rank_local;
use crate::catalog::catalog::{self, CatalogRow};
use crate::catalog::markets::{MARKETS, Market};
use crate::catalog::matcher::MatchMode;
use crate::catalog::prices::{self, Via};
use crate::catalog::readings::{ReadingQueue, ReadingQueueOptions};
use crate::catalog::web_discovery;
use crate::catalog::web_prices::{self, SearchAsk, SearchReading};
use crate::errors::{Error, ErrorKind, Result};
use crate::{js, logger};

/// Whether prices are also looked for on the web, for perfumes no shop list carries, for
/// /health: `Open`, `Resting` (the search refused or could not be reached a moment ago, or
/// its budget is used up), or `None` where no such search is set up.
pub fn price_search() -> Result<Option<MarketState>> {
    if !web_discovery::open() {
        return Ok(None);
    }
    Ok(Some(if web_discovery::wait_for()? > 0 { MarketState::Resting } else { MarketState::Open }))
}

/// Whether a text (the product as a shop's page names it) names this perfume before any
/// other the catalog knows.
fn names_it(text: &str, id: i64) -> Result<bool> {
    Ok(rank_local(text, MatchMode::Match, 1)?.first().is_some_and(|first| first.row.id == id && !first.house_only))
}

/// Whether the catalog holds perfumes of a house written exactly so (`knowsHouse`: a shop's
/// product of a house the catalog knows, which names none of its perfumes, is another product).
fn knows_house(brand: &str) -> Result<bool> {
    Ok(catalog::house_at_first(brand, true)?.is_some())
}

/// What a failed search says in the log (`webPrices.said(err)`). A search's own failure
/// (`ErrorKind::SearchFailed`, made by `web_discovery::discover`) says what
/// `web_discovery::said` said of it. Of any other failure only its kind: the TypeScript
/// named the error's class and never its message, which may repeat what a gateway was sent
/// or quote a page.
fn said(err: &Error) -> String {
    match err.kind {
        ErrorKind::SearchFailed => err.message().to_owned(),
        kind => format!("{kind:?}"),
    }
}

/// The search of a perfume's prices in a market, and the keeping of what it found (the
/// `try` of `searchOffers`). Its first part is made when this is called.
fn search(row: &CatalogRow, market: Market) -> LocalBoxFuture<'static, Result<()>> {
    let id = row.id;
    let lookup_error = Rc::new(RefCell::new(None));
    let checked = {
        let lookup_error = Rc::clone(&lookup_error);
        move |result: Result<bool>| {
            result.unwrap_or_else(|err| {
                lookup_error.borrow_mut().get_or_insert(err);
                false
            })
        }
    };
    let checked_name = checked.clone();
    let reading = web_prices::search(SearchAsk {
        sold: sold_as(row),
        market,
        names: Rc::new(move |text| checked_name(names_it(text, id))),
        knows_house: Rc::new(move |brand| checked(knows_house(brand))),
    });
    async move {
        let reading = reading.await?;
        if let Some(err) = lookup_error.take() {
            return Err(err);
        }
        match &reading {
            SearchReading::Unread { .. } => prices::store_unread(id, market, Via::Search)?,
            _ => prices::store(id, reading.offers(), market, Via::Search)?,
        }
        let report = reading.report();
        let searches = report.searches.map_or_else(|| "?".to_owned(), |value| value.to_string());
        let tokens = report.tokens.map_or_else(|| "?".to_owned(), js::number_to_string);
        logger::info(format!(
            "Web search for the {market} price of perfume {id}: {} ({} pages, {} unread, {searches} searches, {tokens} tokens)",
            reading.status(),
            report.discovered,
            report.unread
        ));
        Ok(())
    }
    .boxed_local()
}

/// Look for a perfume's prices in a market on the web (web_prices) and store what holds:
/// an empty list only after readable records were refused or no page was nominated.
/// Unread pages count as failures. Rejects only when no search can be made now, or the
/// database cannot be written now; any other failure is remembered, and the search is
/// tried again after a day, then two, then four.
///
/// A plain `fn`: the search is begun when this is called ([`search`]); the future waits
/// for it and sees to what follows a failure.
fn search_offers(row: &CatalogRow, market: Market) -> impl Future<Output = Result<()>> + use<> {
    let id = row.id;
    let searched = search(row, market);
    async move {
        match searched.await {
            Err(err) if !err.is_source_busy() && !catalog::database_busy(&err) => {
                logger::warn(format!("The web search for the {market} price of perfume {id} failed: {}", said(&err)));
                prices::store_unread(id, market, Via::Search)
            }
            searched => searched,
        }
    }
}

/// Whether a perfume's price is still to be looked for on the web: no list gives a price
/// for its usual bottle. A search may wait for hours behind its budget, and a list may
/// come to carry the perfume meanwhile: then the money is not spent. (That no search of
/// the last month is stored is seen to before a search is queued, and a perfume waits in
/// the queue once: nothing else stores one meanwhile.)
fn to_search(id: i64) -> Result<bool> {
    for listed in open_markets() {
        if prices::gives_price(prices::held(id, listed, Via::List)?.as_ref(), None) {
            return Ok(false);
        }
    }
    Ok(true)
}

thread_local! {
    /// Perfumes whose prices are to be looked for on the web, as background work: never
    /// while a caller waits (a search takes up to a minute and a half). What cannot be
    /// searched now (the budget used up, the search resting) stays queued for the next
    /// look, a minute on. Only this queue makes searches, one at a time.
    static SEARCH_QUEUE: ReadingQueue<Market> =
        ReadingQueue::new(&MARKETS, ReadingQueueOptions::new("web prices", 200, 60 * 1000, read_queued_search).halts(catalog::database_busy));
}

/// The queue of web searches for prices ([`SEARCH_QUEUE`]). `prices` adds to it; the
/// queue-wide functions (`forget_queued_offers`, `offers_idle`, `offers_queued`) ask it
/// and the offer queue together.
pub(super) fn search_queue() -> ReadingQueue<Market> {
    SEARCH_QUEUE.with(Clone::clone)
}

/// One search of the queue (`searchQueue`'s `read`): the perfume's price in this market,
/// unless the catalog no longer has the perfume or its price is no longer to be looked
/// for ([`to_search`]).
///
/// A plain `fn`: the catalog and the lists are asked, and the search is begun
/// ([`search_offers`]), when the queue calls this; the future only waits for the search.
fn read_queued_search(id: i64, market: Market) -> impl Future<Output = Result<()>> {
    let begun = (|| {
        let Some(row) = catalog::get_by_id(id)? else { return Ok(None) };
        Ok(if to_search(id)? { Some(search_offers(&row, market)) } else { None })
    })();
    async move {
        match begun {
            Ok(Some(searched)) => searched.await,
            Ok(None) => Ok(()),
            Err(err) => Err(err),
        }
    }
}

#[cfg(test)]
#[path = "web_search_test.rs"]
mod tests;
