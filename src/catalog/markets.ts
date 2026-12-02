/**
 * The markets shop prices come from.
 *
 * The first source lists, on a perfume's offers page, the shops of the country the page is
 * asked from: US online shops in dollars, or German and other EU online shops in euros
 * (prices.ts says what was measured). A market is one such list. Everything that differs
 * between markets is in the one table here; which market this server sees by itself, and
 * which it reaches through a proxy, are settings (config.ts).
 */

/** What is known of a market */
interface MarketFacts {
  /** What its shops ask in; an offer without a currency sign is in it */
  currency: string;
  /** Other currencies whose prices are asked of this market's shops first */
  alsoFirstFor: readonly string[];
  /**
   * For a web search of its shops (webPrices.ts): the country the search is made as from,
   * how its shops are named to the search, and how its currency is written beside a price
   * (lower case)
   */
  search: { country: string; shops: string; money: readonly string[] };
}

export type Market = 'eu' | 'us';

const FACTS: Record<Market, MarketFacts> = {
  // Stryker disable next-line ArrayDeclaration: adding an EU alias still selects EU, the fallback for every non-US currency.
  eu: { currency: 'EUR', alsoFirstFor: [], search: { country: 'DE', shops: 'online shops in the European Union', money: ['€', 'eur', 'euro'] } },
  us: { currency: 'USD', alsoFirstFor: ['CAD', 'MXN', 'BRL'], search: { country: 'US', shops: 'online shops in the United States', money: ['$', 'usd'] } },
};

export const MARKETS = Object.keys(FACTS) as Market[];

/** What a market's shops ask in */
export const marketCurrency = (market: Market): string => FACTS[market].currency;
/** How a market's shops are searched for on the web */
export const marketSearch = (market: Market): MarketFacts['search'] => FACTS[market].search;

/**
 * A price in a currency that no market is first for is asked of this one: it has by far
 * the longer list of shops (up to 18 for a perfume, against 8).
 */
const OTHERWISE: Market = 'eu';

/** The market whose shops a price in `currency` is asked of first. */
export function marketFor(currency: string): Market {
  return MARKETS.find((market) => FACTS[market].currency === currency || FACTS[market].alsoFirstFor.includes(currency)) ?? OTHERWISE;
}

/**
 * The markets a price is looked for in, the first before the others: the one asked for,
 * else the one a price in that currency is asked of first, and then the rest. With
 * neither named it is `home`, the market this server sees by itself: what every answer
 * was before there was more than one, so a caller from then gets what it got. Only
 * markets that are `open` (that can be read) are in the order.
 */
export function marketOrder(asked: Market | undefined, currency: string | undefined, open: readonly Market[], home: Market): Market[] {
  const first = asked ?? (currency ? marketFor(currency) : home);
  return [first, ...MARKETS.filter((market) => market !== first)].filter((market) => open.includes(market));
}
