//! The markets shop prices come from.
//!
//! The first source lists, on a perfume's offers page, the shops of the country the page is
//! asked from: US online shops in dollars, or German and other EU online shops in euros
//! (prices.rs says what was measured). A market is one such list. Everything that differs
//! between markets is in the one table here; which market this server sees by itself, and
//! which it reaches through a proxy, are settings (config.rs).

use serde::{Deserialize, Serialize};

/// A market: one list of shops.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Market {
    Eu,
    Us,
}

/// For a web search of a market's shops (web_prices.rs): the country the search is made as
/// from, and how its shops are named to the search.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MarketSearch {
    pub country: &'static str,
    pub shops: &'static str,
}

/// What is known of a market
struct MarketFacts {
    /// What its shops ask in; an offer without a currency sign is in it
    currency: &'static str,
    /// Other currencies whose prices are asked of this market's shops first
    also_first_for: &'static [&'static str],
    search: MarketSearch,
}

/// Every market, in the order they are gone through.
pub const MARKETS: [Market; 2] = [Market::Eu, Market::Us];

impl Market {
    const fn facts(self) -> MarketFacts {
        match self {
            Self::Eu => {
                MarketFacts { currency: "EUR", also_first_for: &[], search: MarketSearch { country: "DE", shops: "online shops in the European Union" } }
            }
            Self::Us => MarketFacts {
                currency: "USD",
                also_first_for: &["CAD", "MXN", "BRL"],
                search: MarketSearch { country: "US", shops: "online shops in the United States" },
            },
        }
    }

    /// The market's name in settings, addresses and stored rows: "eu", "us".
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Eu => "eu",
            Self::Us => "us",
        }
    }

    /// The market a name stands for; `None` for a name that is none.
    pub fn named(name: &str) -> Option<Self> {
        MARKETS.into_iter().find(|market| market.as_str() == name)
    }
}

impl std::fmt::Display for Market {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// The markets' names, as an error message lists them: "eu, us".
pub fn market_names() -> String {
    MARKETS.map(Market::as_str).join(", ")
}

/// What a market's shops ask in
pub const fn market_currency(market: Market) -> &'static str {
    market.facts().currency
}

/// How a market's shops are searched for on the web
pub const fn market_search(market: Market) -> MarketSearch {
    market.facts().search
}

/// A price in a currency that no market is first for is asked of this one: it has by far
/// the longer list of shops (up to 18 for a perfume, against 8).
const OTHERWISE: Market = Market::Eu;

/// The market whose shops a price in `currency` is asked of first.
pub fn market_for(currency: &str) -> Market {
    MARKETS
        .into_iter()
        .find(|market| {
            let facts = market.facts();
            facts.currency == currency || facts.also_first_for.contains(&currency)
        })
        .unwrap_or(OTHERWISE)
}

/// The markets a price is looked for in, the first before the others: the one asked for,
/// else the one a price in that currency is asked of first, and then the rest. With
/// neither named it is `home`, the market this server sees by itself: what every answer
/// was before there was more than one, so a caller from then gets what it got. Only
/// markets that are `open` (that can be read) are in the order.
pub fn market_order(asked: Option<Market>, currency: Option<&str>, open: &[Market], home: Market) -> Vec<Market> {
    let first = asked.unwrap_or_else(|| currency.map_or(home, market_for));
    std::iter::once(first).chain(MARKETS.into_iter().filter(|market| *market != first)).filter(|market| open.contains(market)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_market_has_its_currency_and_its_search() {
        assert_eq!(market_currency(Market::Eu), "EUR");
        assert_eq!(market_currency(Market::Us), "USD");
        assert_eq!(market_search(Market::Eu), MarketSearch { country: "DE", shops: "online shops in the European Union" });
        assert_eq!(market_search(Market::Us), MarketSearch { country: "US", shops: "online shops in the United States" });
        assert_eq!(market_names(), "eu, us");
        assert_eq!(Market::named("us"), Some(Market::Us));
        assert_eq!(Market::named("US"), None);
        assert_eq!(serde_json::to_string(&Market::Eu).unwrap(), "\"eu\"");
    }

    #[test]
    fn a_currency_is_asked_of_its_market_first_and_any_other_of_the_eu() {
        assert_eq!(market_for("USD"), Market::Us);
        for currency in ["CAD", "MXN", "BRL"] {
            assert_eq!(market_for(currency), Market::Us, "{currency}");
        }
        for currency in ["EUR", "GBP", "RON", "JPY", ""] {
            assert_eq!(market_for(currency), Market::Eu, "{currency}");
        }
    }

    #[test]
    fn the_order_starts_with_the_market_asked_for_then_the_currency_s_then_home() {
        let both = [Market::Eu, Market::Us];
        assert_eq!(market_order(Some(Market::Us), Some("EUR"), &both, Market::Eu), [Market::Us, Market::Eu]);
        assert_eq!(market_order(None, Some("EUR"), &both, Market::Us), [Market::Eu, Market::Us]);
        assert_eq!(market_order(None, Some("CAD"), &both, Market::Eu), [Market::Us, Market::Eu]);
        assert_eq!(market_order(None, None, &both, Market::Us), [Market::Us, Market::Eu]);
        assert_eq!(market_order(None, None, &both, Market::Eu), [Market::Eu, Market::Us]);
    }

    #[test]
    fn only_open_markets_are_in_the_order() {
        assert_eq!(market_order(Some(Market::Eu), None, &[Market::Us], Market::Us), [Market::Us]);
        assert_eq!(market_order(None, Some("EUR"), &[Market::Us], Market::Us), [Market::Us]);
        assert!(market_order(None, None, &[], Market::Us).is_empty());
    }
}
