//! What a perfume costs, as it is answered: one perfume's price, a shelf of them, and what
//! is said meanwhile about readings that are still to come.
//!
//! Owner C. `service.ts` 747–759 (`forgetQueuedOffers`, `offersIdle`, `offersQueued`) and
//! 943–1086 (`SEARCH_SOON`, `SEARCH_PATIENCE`, `PriceOptions`, `prices`, `pricesOf`,
//! `shelf`).
//!
//! From this owner's other files: `super::offers::{open_markets, resting_for, load_offers,
//! offer_queue}` and `super::web_search::search_queue`. From `web_discovery` (merged):
//! `open`, `wait_for` and `PER_TEN_MINUTES`.
//!
//! One answer asks the store for each thing once. The perfume's entry is read by whoever
//! is asked first ([`prices`], or [`shelf`] for each of its perfumes) and handed on
//! ([`price_of`]); the exchange rates are read when first needed and kept for as long as
//! nothing is waited for ([`RatesAtHand`]), a whole shelf long.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};

use serde::Serialize;

use super::offers::{load_offers, offer_queue, open_markets, resting_for};
use super::web_search::search_queue;
use crate::catalog::catalog::{self, CatalogRow, raw_db};
use crate::catalog::markets::{Market, market_currency, market_order};
use crate::catalog::prices::{self, AnswerOptions, Held, Prices, Rates, Via};
use crate::catalog::source::home_market;
use crate::catalog::upstream::Urgency;
use crate::catalog::web_discovery;
use crate::errors::{Error, Result};
use crate::{js, rt};

/// For tests: forget the readings that wait, and the look set for them.
pub fn forget_queued_offers() {
    offer_queue().clear();
    search_queue().clear();
}

/// Resolves once no queued reading or search is being made (`ReadingQueue::idle`).
///
/// `async fn`: it only waits for the two queues.
pub async fn offers_idle() {
    let (offers, searches) = (offer_queue(), search_queue());
    futures::join!(offers.idle(), searches.idle());
}

/// How many readings of prices wait as background work (shop lists and web searches), for /health.
pub fn offers_queued() -> usize {
    offer_queue().size() + search_queue().size()
}

/// A search that was just queued is worth asking about again this many seconds on: one took 7 to 32 when tried
const SEARCH_SOON: i64 = 45;
/// A search that can be made within this many seconds is worth an answer that is not
/// final. One that cannot (it failed and is tried again a day on, or every search rests
/// for hours) is made when its time comes, and "no price" stands until then: no caller is
/// kept waiting on a search that may not come.
const SEARCH_PATIENCE: i64 = 10 * 60;

/// What a price is asked for.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PriceOptions {
    /// The bottle size the estimate is for; the usual bottle when left out
    pub ml: Option<f64>,
    /// Currency of the answer; the one the shops ask in when left out
    pub currency: Option<String>,
    /// Whose shops to ask first; when left out, the currency decides (`markets::market_order`)
    pub market: Option<Market>,
}

/// What [`prices`] answers. The route sends `prices`; an answer that is not `complete` is
/// sent as not the last word, with `retry_after` when there is one.
#[derive(Debug, Clone, PartialEq)]
pub struct PriceAnswer {
    pub prices: Prices,
    /// False while a market that could still change the answer is not settled, or an
    /// amount could not be converted
    pub complete: bool,
    /// In how many seconds the answer is worth asking for again, when that is known. Only
    /// ever set on an answer that is not `complete`.
    pub retry_after: Option<i64>,
}

/// What a perfume costs (the price book, `catalog::prices`), from one market's shops. Of
/// the markets in the order asked for (`markets::market_order`): the first whose shops list
/// the perfume now with a price for the size; else the first with such a price last seen
/// (the shops list it no longer); else the first that lists it at all. With no currency
/// named the answer is in the currency of the first market asked, whichever answers.
///
/// A market answers once it is settled (`prices::settled`): its offers are stored (old ones
/// answer at once and are read again behind the answer), or a reading less than a week
/// old found none, or its page failed too often to wait for. One that is not settled is
/// read now when `wait`, otherwise as background work. A later market is read only once
/// every market before it is settled: no request is spent on it meanwhile, though what is
/// stored of it answers.
///
/// No shop list gives a price: what a web search found for the market asked first answers,
/// also while a list is being read again. A search is made only once every list has been
/// asked (it costs money, and a list may yet give the price), and it is never waited for.
///
/// `complete` is false while a market that could still change the answer is not settled,
/// or an amount could not be converted: the answer is then not the last word (the price
/// may be another market's, or missing), and worth asking for again, in `retry_after`
/// seconds when that is known. So a price from the second market is final only when the
/// first has really been asked, however long the way to it is closed.
///
/// An id the catalog does not have is `Error::not_found("Perfume {id}")`; a currency the
/// exchange rates do not have is `Error::validation("currency: not one of ..")`; a currency
/// asked for while the rates cannot be read is `Error::source_busy_because(..)`.
///
/// The TypeScript's default for `wait` is `true` (the route); `shelf` passes `false`.
///
/// `async fn`: every caller (the route, `shelf`, the tests) awaits it where it calls it.
/// What it starts before its first await takes its own place when called
/// (`ReadingQueue::add`, `offers::load_offers`) and ends without it. The reading
/// it waits for must be queued again when it fails even if nobody waits any more: that
/// follow-up belongs to the reading (a promise), not to this future.
pub async fn prices(id: i64, options: &PriceOptions, wait: bool) -> Result<PriceAnswer> {
    keep(|| Asked::Prices { id, options: options.clone(), wait });
    let row = catalog::get_by_id(id)?.ok_or_else(|| Error::not_found(format!("Perfume {id}")))?;
    price_of(&row, options.ml, options.currency.as_deref(), options.market, wait, &mut RatesAtHand::default()).await
}

/// The exchange rates as an answer last read them. They are read when first needed, and
/// what was read stands for as long as nothing is waited for: nothing else runs meanwhile,
/// so they cannot have changed. After every wait they are read again when next needed
/// (the TypeScript read them anew at each of up to four places in one answer).
#[derive(Default)]
struct RatesAtHand(Option<Option<Rates>>);

impl RatesAtHand {
    /// The rates, read now unless they are at hand; `None` when none were ever read.
    fn get(&mut self) -> Result<Option<&Rates>> {
        if self.0.is_none() {
            self.0 = Some(prices::rates()?);
        }
        Ok(self.0.as_ref().and_then(Option::as_ref))
    }

    /// Something was waited for: the rates may be others now.
    fn waited(&mut self) {
        self.0 = None;
    }
}

/// A market, and what is stored of the perfume's offers there.
type Pick = (Market, Held);

/// Whether offers are stored, and not none (`stored?.offers?.length`)
fn has_offers(stored: Option<&Held>) -> bool {
    stored.and_then(|stored| stored.offers.as_ref()).is_some_and(|offers| !offers.is_empty())
}

/// Read a market's offers now, for someone who waits. The source cannot be asked just now:
/// then the reading is queued, to be made by itself once it can be
/// (`loadOffers(..).catch(() => offerQueue.add(id, market))`). That is seen to whether or
/// not the caller is still there when the reading ends: it is a promise of its own, begun
/// when this is called.
fn read_or_queue(row: &CatalogRow, market: Market) -> rt::Promise<()> {
    let id = row.id;
    let reading = load_offers(row, market, Urgency::Waiting);
    rt::Promise::new(async move {
        if reading.await.is_err() {
            offer_queue().add(id, market);
        }
    })
}

/// Validate a requested currency against the exchange rates table, refreshing if needed.
async fn validate_currency(named: Option<&str>, table: &mut RatesAtHand) -> Result<()> {
    if let Some(currency) = named {
        if table.get()?.is_none() {
            prices::refresh_rates().await?;
            table.waited();
        }
        if let Some(supported) = table.get()?
            && !supported.per_euro.contains_key(currency)
        {
            let mut codes: Vec<&str> = supported.per_euro.keys().map(String::as_str).collect();
            codes.sort_by(|a, b| js::cmp(a, b));
            return Err(Error::validation(format!("currency: not one of {}", codes.join(", "))));
        }
    }
    Ok(())
}

/// [`prices`] for a perfume whose catalog entry is at hand. `table`: the exchange rates as
/// far as the caller has read them.
async fn price_of(
    row: &CatalogRow,
    ml: Option<f64>,
    currency: Option<&str>,
    market: Option<Market>,
    wait: bool,
    table: &mut RatesAtHand,
) -> Result<PriceAnswer> {
    let named = currency.filter(|currency| !currency.is_empty());
    validate_currency(named, table).await?;
    let order = market_order(market, named, &open_markets(), home_market());
    price_for_id(row.id, Some(row), ml, currency, named, &order, wait, table, &mut None).await
}

/// Lazy per-market batch cache for [`shelf_of`]: prefetches only the primary market upfront
/// and loads fallback markets on first miss, taking ownership without cloning when shelf IDs are unique.
struct Prefetched<'a> {
    ids: &'a [i64],
    unique: bool,
    by_market: Vec<(Market, HashMap<i64, Held>)>,
}

impl<'a> Prefetched<'a> {
    fn new(ids: &'a [i64], unique: bool, first: Option<Market>) -> Result<Self> {
        let mut by_market = Vec::with_capacity(2);
        if let Some(market) = first {
            by_market.push((market, prices::held_batch(ids, market, Via::List)?));
        }
        Ok(Self { ids, unique, by_market })
    }

    fn take(&mut self, id: i64, market: Market) -> Result<Option<Held>> {
        let map = if let Some(idx) = self.by_market.iter().position(|(m, _)| *m == market) {
            &mut self.by_market[idx].1
        } else {
            let loaded = prices::held_batch(self.ids, market, Via::List)?;
            self.by_market.push((market, loaded));
            &mut self.by_market.last_mut().expect("just pushed").1
        };
        Ok(if self.unique { map.remove(&id) } else { map.get(&id).cloned() })
    }
}

/// Core price resolution for one perfume id, reusing pre-validated `order` and optional
/// prefetched `market_offers` cache (used by [`shelf_of`] to avoid N+1 DB queries).
#[allow(clippy::too_many_arguments)]
async fn price_for_id(
    id: i64,
    row: Option<&CatalogRow>,
    ml: Option<f64>,
    currency: Option<&str>,
    named: Option<&str>,
    order: &[Market],
    wait: bool,
    table: &mut RatesAtHand,
    prefetched: &mut Option<Prefetched<'_>>,
) -> Result<PriceAnswer> {
    let mut to_come = false;
    // When to ask again, as far as anything says
    let mut retry_after: Option<i64> = None;
    let (mut listed, mut last_seen, mut without_price): (Option<Pick>, Option<Pick>, Option<Pick>) = (None, None, None);
    for &market in order {
        let mut stored = match prefetched.as_mut() {
            Some(cache) => cache.take(id, market)?,
            None => prices::held(id, market, Via::List)?,
        };
        if !to_come && stored.as_ref().is_none_or(|stored| stored.due) {
            if has_offers(stored.as_ref()) || !wait {
                offer_queue().add(id, market);
            } else {
                // The source cannot be asked just now: the answer says so (not settled, below), and
                // the reading is made by itself once it can be
                let row = row.expect("row is provided when wait is true");
                read_or_queue(row, market).await;
                table.waited();
                *prefetched = None;
                stored = prices::held(id, market, Via::List)?;
            }
        }
        if !prices::settled(stored.as_ref()) {
            // The first market that is waited for says when to ask again (the ones after it wait
            // for it): a reading that failed is tried again after a while, and a way that rests
            // is open again after a while. Asking sooner changes nothing; with neither, soon.
            if !to_come {
                let after = stored.as_ref().map_or(0, |stored| stored.retry_in).max(resting_for(market)?);
                retry_after = (after != 0).then_some(after);
            }
            to_come = true;
        }
        let Some(stored) = stored.filter(|stored| has_offers(Some(stored))) else { continue };
        if !prices::gives_price(Some(&stored), ml) {
            without_price.get_or_insert((market, stored));
        } else if prices::listed_now(&stored) {
            listed = Some((market, stored));
            break;
        } else {
            last_seen.get_or_insert((market, stored));
        }
    }
    // No shop list gives a price: what a web search found for the market asked first
    // answers (web_prices), also while a list is being read again.
    let mut searched: Option<Pick> = None;
    if listed.is_none()
        && last_seen.is_none()
        && web_discovery::open()
        && let Some(&market) = order.first()
    {
        let found = prices::held(id, market, Via::Search)?;
        // A search is made only once every list has been asked (it costs money, and a list
        // may yet give the price), and it is never waited for. While one can be made within
        // minutes, the answer is not final.
        if !to_come {
            let before = if found.as_ref().is_none_or(|found| found.due) { search_queue().add(id, market) } else { None };
            // "Not final" promises that asking again soon is worth it: only for a search that is
            // in the line, with no more before it than can be made in ten minutes
            let soon = before.and_then(|before| i64::try_from(before).ok()).filter(|before| *before < web_discovery::PER_TEN_MINUTES);
            if !prices::settled(found.as_ref())
                && let Some(before) = soon
            {
                // (How long the next search waits is asked only where it decides something,
                // and after the search was queued: one begun just now has spent its place)
                let wait = found.as_ref().map_or(0, |found| found.retry_in).max(web_discovery::wait_for()?);
                if wait <= SEARCH_PATIENCE {
                    to_come = true;
                    retry_after = Some(wait.max(SEARCH_SOON * (before + 1)));
                }
            }
        }
        if has_offers(found.as_ref()) && prices::gives_price(found.as_ref(), ml) {
            searched = found.map(|found| (market, found));
        }
    }
    let via = if listed.is_none() && last_seen.is_none() && searched.is_some() { Via::Search } else { Via::List };
    let (from, stored) = listed.or(last_seen).or(searched).or(without_price).unzip();
    // No currency named: that of the first market asked, whichever answers (a caller from
    // before there were markets reads dollars, and must not be handed euros as such)
    let currency = currency.or_else(|| from.and(order.first()).map(|first| market_currency(*first)));
    let needs_rates = prices::needs_rates(stored.as_ref(), currency);
    if needs_rates && table.get()?.is_none() {
        prices::refresh_rates().await?;
        table.waited();
        *prefetched = None;
    }
    let table = table.get()?;
    if table.is_none() && needs_rates {
        if named.is_some() {
            return Err(Error::source_busy_because("Exchange rates cannot be read right now; try again later, or leave out `currency`"));
        }
        // Prices there are, and no rate to give them in the currency of the answer: not "no price"
        to_come = true;
    }
    Ok(PriceAnswer {
        prices: prices::answer(id, stored.as_ref(), AnswerOptions { ml, currency }, table, from, via),
        complete: !to_come,
        retry_after: retry_after.filter(|_| to_come),
    })
}

/// One perfume of a shelf: its id, and the bottle size its estimate is for (the usual
/// bottle when left out).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ShelfItem {
    pub id: i64,
    pub ml: Option<f64>,
}

/// A perfume's prices on a shelf: `pending` while its offers are still to be read.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ShelfPrices {
    #[serde(flatten)]
    pub prices: Prices,
    /// Only ever `Some(true)` (`pending?: true`)
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pending: Option<bool>,
}

/// What [`shelf`] answers. The route sends `prices`, as not the last word while any is
/// pending.
#[derive(Debug, Clone, PartialEq)]
pub struct Shelf {
    pub prices: Vec<ShelfPrices>,
    /// The soonest time any pending answer names; `None` when everything is final, or
    /// nothing says when
    pub retry_after: Option<i64>,
}

/// Prices of several perfumes at once (a shelf), in the order given; unknown ids are left
/// out. Nothing is waited for: a perfume whose offers are still to be read is `pending`,
/// and they are read as background work.
///
/// `async fn`: it is `shelf` and nothing more.
pub async fn prices_of(items: &[ShelfItem], currency: Option<&str>, market: Option<Market>) -> Result<Vec<ShelfPrices>> {
    Ok(shelf_of(items, currency, market).await?.prices)
}

/// [`prices_of`], with when the shelf is worth asking for again: as soon as any of what is
/// still to be read can be there. `None` when everything is final, or nothing says when
/// (one pending answer that names no time can be there at any moment).
///
/// `async fn`: every caller awaits it where it calls it; it asks [`prices`] for each
/// perfume in turn, without waiting for readings.
pub async fn shelf(items: &[ShelfItem], currency: Option<&str>, market: Option<Market>) -> Result<Shelf> {
    keep(|| Asked::Shelf { items: items.to_vec(), currency: currency.map(str::to_owned), market });
    shelf_of(items, currency, market).await
}

/// [`shelf`], whoever asks (`prices_of` asks without the call being kept for a test: the
/// TypeScript's spy on `shelf` did not see that call either).
async fn shelf_of(items: &[ShelfItem], currency: Option<&str>, market: Option<Market>) -> Result<Shelf> {
    if items.is_empty() {
        return Ok(Shelf { prices: Vec::new(), retry_after: None });
    }
    let existing_list: Vec<i64> = if items.len() <= 3 {
        let db = raw_db();
        let mut found = Vec::with_capacity(items.len());
        for item in items {
            if db.get("SELECT 1 FROM catalog WHERE id = ?", [item.id], |row| row.get::<_, i64>(0))?.is_some() {
                found.push(item.id);
            }
        }
        found
    } else {
        let ids: Vec<i64> = items.iter().map(|item| item.id).collect();
        raw_db().all("SELECT id FROM catalog WHERE id IN (SELECT value FROM json_each(?))", [&js::json(&ids)], |row| row.get(0))?
    };
    if existing_list.is_empty() {
        return Ok(Shelf { prices: Vec::new(), retry_after: None });
    }
    let existing: HashSet<i64> = existing_list.iter().copied().collect();
    let unique = items.iter().filter(|item| existing.contains(&item.id)).count() == existing.len();
    let named = currency.filter(|currency| !currency.is_empty());
    let mut table = RatesAtHand::default();
    validate_currency(named, &mut table).await?;
    let order = market_order(market, named, &open_markets(), home_market());
    let mut prefetched = Some(Prefetched::new(&existing_list, unique, order.first().copied())?);
    let mut out = Vec::with_capacity(items.len());
    // The soonest time any pending answer names; 0 once one names none (it can be there at any moment)
    let mut soonest: Option<i64> = None;
    for item in items {
        if !existing.contains(&item.id) {
            continue;
        }
        let found = price_for_id(item.id, None, item.ml, currency, named, &order, false, &mut table, &mut prefetched).await?;
        if !found.complete {
            let named = found.retry_after.unwrap_or(0);
            soonest = Some(soonest.map_or(named, |soonest| soonest.min(named)));
        }
        out.push(ShelfPrices { prices: found.prices, pending: (!found.complete).then_some(true) });
    }
    Ok(Shelf { prices: out, retry_after: soonest.filter(|soonest| *soonest != 0) })
}

// ---------- what the routes asked, for tests ----------

/// A call of [`prices`] or [`shelf`] from outside the service, as a test reads it back.
#[derive(Debug, Clone, PartialEq)]
pub enum Asked {
    Prices { id: i64, options: PriceOptions, wait: bool },
    Shelf { items: Vec<ShelfItem>, currency: Option<String>, market: Option<Market> },
}

thread_local! {
    static ASKED: RefCell<Option<Vec<Asked>>> = const { RefCell::new(None) };
}

/// For tests: from now on, every call of [`prices`] and [`shelf`] on this thread is kept
/// for [`asked`], and still answered as ever (`jest.spyOn(service, 'prices')`, which calls
/// through). `shelf`'s own calls of `prices` are not kept: the spy did not see them.
pub fn capture_asked() {
    ASKED.set(Some(Vec::new()));
}

/// For tests: the calls kept since [`capture_asked`] or the last call of this, oldest
/// first. A route's test reads the last one to see what the route passed on:
/// `assert_eq!(asked().last(), Some(&Asked::Prices { id, options, wait: true }))`.
pub fn asked() -> Vec<Asked> {
    ASKED.with_borrow_mut(|kept| kept.as_mut().map(std::mem::take).unwrap_or_default())
}

/// Keep a call for [`asked`], when a test has asked for that; `call` is not made otherwise.
fn keep(call: impl FnOnce() -> Asked) {
    ASKED.with_borrow_mut(|kept| {
        if let Some(kept) = kept {
            kept.push(call());
        }
    });
}

#[cfg(test)]
#[path = "price_answers_test.rs"]
mod tests;

#[cfg(test)]
#[path = "price_scenarios_test.rs"]
mod scenarios;
