//! A perfume's prices looked for on the web, whole: one search names shops' pages
//! (web_discovery.rs), the pages are read (web_pages.rs), the products they record are
//! judged (web_products.rs), and what the search results themselves quote is added for
//! the pages that could not be read (web_snippets.rs) (webPrices.ts).

use std::rc::Rc;

use futures::FutureExt;
use futures::future::LocalBoxFuture;

use crate::catalog::markets::Market;
use crate::catalog::prices::{Offer, Sold, rates};
use crate::catalog::web_discovery::discover;
use crate::catalog::web_offers::{distinct_offers, market_offers};
use crate::catalog::web_pages::{PageReading, read_pages};
use crate::catalog::web_products::{JudgeAsk, judge_products, read_products};
use crate::catalog::web_snippets::{SnippetPage, SnippetStatus, snippet_offers};
use crate::errors::Result;
use crate::{clock, js};

pub use crate::catalog::web_discovery::{Failure, PER_TEN_MINUTES, Searched, WebAsk, leads_stand_in, no_leads_stand_in, open, said, wait_for};

/// The most offers a search hands on
const MOST_OFFERS: usize = 40;

/// What a search is asked: the perfume as shops sell it, the market, and what the catalog
/// knows: whether a text names this perfume before any other, and whether a brand is a
/// house it knows.
#[derive(Clone)]
pub struct SearchAsk {
    pub sold: Sold,
    pub market: Market,
    pub names: Rc<dyn Fn(&str) -> bool>,
    pub knows_house: Rc<dyn Fn(&str) -> bool>,
}

/// What a search came to, in numbers: how often the model searched and what it read and
/// wrote in tokens (where the gateway said), how many pages were nominated and read, how
/// many of them answered, and how much could not be read or was refused.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct SearchReport {
    pub searches: Option<i64>,
    pub tokens: Option<f64>,
    /// Pages the search named, of those that are read
    pub discovered: usize,
    /// Pages that answered
    pub answered: usize,
    /// Pages that could not be read, pages whose records could not be read for certain, and one for a list of pages cut short
    pub unread: usize,
    /// Pages the shop says are gone, and records that are no offer of the perfume
    pub refused: usize,
}

/// What a search found: offers (one at least, forty at most); none, every page having been
/// read; or none while something could not be read, which is no answer yet.
#[derive(Debug, Clone, PartialEq)]
pub enum SearchReading {
    Found { offers: Vec<Offer>, report: SearchReport },
    None { report: SearchReport },
    Unread { report: SearchReport },
}

impl SearchReading {
    /// "found", "none" or "unread"
    pub const fn status(&self) -> &'static str {
        match self {
            Self::Found { .. } => "found",
            Self::None { .. } => "none",
            Self::Unread { .. } => "unread",
        }
    }

    /// The search in numbers.
    pub const fn report(&self) -> &SearchReport {
        match self {
            Self::Found { report, .. } | Self::None { report } | Self::Unread { report } => report,
        }
    }

    /// The offers found; none unless the search found some.
    pub fn offers(&self) -> &[Offer] {
        match self {
            Self::Found { offers, .. } => offers,
            Self::None { .. } | Self::Unread { .. } => &[],
        }
    }
}

/// Look for a perfume's prices in a market on the web. The rates of the day are read, and
/// the search is begun (its budget spent), when this is called. Fails as [`discover`]
/// fails (no search can be made now, or this one failed), or when the database cannot be
/// read or written now.
pub fn search(ask: SearchAsk) -> LocalBoxFuture<'static, Result<SearchReading>> {
    let table = match rates() {
        Ok(table) => table,
        Err(err) => return async move { Err(err) }.boxed_local(),
    };
    let discovering = discover(WebAsk { sold: ask.sold.clone(), market: ask.market });
    async move {
        let discovered = discovering.await?;
        let pages = read_pages(&discovered.addresses).await?;
        let query =
            JudgeAsk { sold: &ask.sold, market: ask.market, names: &*ask.names, knows_house: &*ask.knows_house, at: clock::now_ms(), table: table.as_ref() };
        let mut report = SearchReport {
            searches: discovered.searches,
            tokens: discovered.tokens,
            discovered: discovered.addresses.len(),
            answered: 0,
            unread: usize::from(discovered.truncated == Some(true)),
            refused: 0,
        };
        let mut offers: Vec<Offer> = Vec::new();
        let mut snippet_pages: Vec<SnippetPage> = Vec::new();
        for (i, page) in pages.iter().enumerate() {
            // What a search result quotes of a page is believed only when the page itself could not be read
            if let Some(url) = discovered.addresses.get(i) {
                let status = if matches!(page, PageReading::Unread { .. }) { SnippetStatus::Unread } else { SnippetStatus::Refused };
                snippet_pages.push(SnippetPage { url: url.clone(), status });
            }
            match page {
                PageReading::Unread { .. } => report.unread += 1,
                PageReading::Gone { address } => {
                    snippet_pages.push(SnippetPage { url: address.clone(), status: SnippetStatus::Refused });
                    report.refused += 1;
                }
                PageReading::Answered { address, html } => {
                    snippet_pages.push(SnippetPage { url: address.clone(), status: SnippetStatus::Refused });
                    report.answered += 1;
                    let judged = judge_products(&read_products(html), address, &query);
                    report.refused += judged.refused.len();
                    report.unread += usize::from(judged.unresolved);
                    offers.extend(judged.offers);
                }
            }
        }
        offers.extend(snippet_offers(&discovered.pages, &snippet_pages, &query));
        let preferred = market_offers(offers, |offer| offer.currency.as_str(), ask.market, query.table);
        // What a shop's page confirmed, when there is any; else what search results quote
        let mut selected: Vec<Offer> = if preferred.iter().any(|offer| offer.verified != Some(false)) {
            preferred.into_iter().filter(|offer| offer.verified != Some(false)).collect()
        } else {
            preferred
        };
        selected.sort_by(|a, b| {
            js::locale_compare(&a.shop, &b.shop)
                .then_with(|| a.ml.partial_cmp(&b.ml).unwrap_or(std::cmp::Ordering::Equal))
                .then_with(|| a.price.partial_cmp(&b.price).unwrap_or(std::cmp::Ordering::Equal))
                .then_with(|| js::locale_compare(&a.currency, &b.currency))
                .then_with(|| js::locale_compare(a.link.as_deref().unwrap_or(""), b.link.as_deref().unwrap_or("")))
        });
        let mut distinct = distinct_offers(selected);
        if !distinct.is_empty() {
            distinct.truncate(MOST_OFFERS);
            return Ok(SearchReading::Found { offers: distinct, report });
        }
        Ok(if report.unread > 0 { SearchReading::Unread { report } } else { SearchReading::None { report } })
    }
    .boxed_local()
}

#[cfg(test)]
#[path = "web_prices_test.rs"]
mod tests;
