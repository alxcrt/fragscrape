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
}

const FACTS = {
  eu: { currency: 'EUR', alsoFirstFor: [] },
  us: { currency: 'USD', alsoFirstFor: ['CAD', 'MXN', 'BRL'] },
} as const satisfies Record<string, MarketFacts>;

export type Market = keyof typeof FACTS;
export const MARKETS = Object.keys(FACTS) as Market[];
export const isMarket = (value: string): value is Market => value in FACTS;

/** What a market's shops ask in */
export const marketCurrency = (market: Market): string => FACTS[market].currency;

/**
 * A price in a currency that no market is first for is asked of this one: it has by far
 * the longer list of shops (up to 18 for a perfume, against 8).
 */
const OTHERWISE: Market = 'eu';

/** The market whose shops a price in `currency` is asked of first. */
export function marketFor(currency: string): Market {
  return MARKETS.find((market) => FACTS[market].currency === currency || (FACTS[market] as MarketFacts).alsoFirstFor.includes(currency)) ?? OTHERWISE;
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
