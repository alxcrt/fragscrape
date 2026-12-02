import dotenv from 'dotenv';
import { z } from 'zod';
import { MARKETS, Market } from '../catalog/markets';

dotenv.config();

const configSchema = z.object({
  api: z.object({
    port: z.number(),
    nodeEnv: z.enum(['development', 'production', 'test']),
    trustProxy: z.union([z.boolean(), z.number(), z.string()]),
    apiKeys: z.array(z.string().min(16, 'API keys must be at least 16 characters')),
    requireApiKey: z.boolean(),
    publicUrl: z.string(),
  }),
  database: z.object({
    path: z.string(),
  }),
  logging: z.object({
    level: z.enum(['error', 'warn', 'info', 'debug']),
    fileMaxSizeMB: z.number().default(5),
    fileMaxFiles: z.number().default(5),
  }),
  rateLimit: z.object({
    windowMs: z.number(),
    maxRequests: z.number(),
  }),
  scraper: z.object({
    baseUrl: z.string().url().default('https://www.parfumo.com'),
  }),
  /** Shop prices (catalog/markets.ts): the market this server sees by itself, and the proxies other markets are asked through */
  offers: z.object({
    homeMarket: z.enum(MARKETS as [Market, ...Market[]], `OFFERS_HOME_MARKET must be one of ${MARKETS.join(', ')}`),
    proxies: z.record(z.string(), z.string().regex(/^http:\/\/[^\s/@]+:\d+$/, 'a market\'s proxy (OFFERS_EU_PROXY, OFFERS_US_PROXY) must look like http://host:port')),
  }).refine((offers) => !(offers.homeMarket in offers.proxies), 'the home market (OFFERS_HOME_MARKET) is asked directly: it takes no proxy'),
  /**
   * Prices by web search, for perfumes no shop list carries (catalog/webPrices.ts):
   * the key of the Vercel AI Gateway the search is made through (without one there is no
   * such search), and the model that reads the search results
   */
  priceSearch: z.object({
    key: z.string().min(16, 'AI_GATEWAY_API_KEY is too short to be a key').optional(),
    model: z.string().regex(/^[a-z0-9-]+\/[a-z0-9.-]+$/, 'PRICE_SEARCH_MODEL must look like provider/model'),
  }),
});

export type Config = z.infer<typeof configSchema>;

/**
 * Parse TRUST_PROXY for Express's 'trust proxy' setting.
 * Unset/'false' disables it; 'true' trusts all; a number trusts that many hops;
 * anything else is passed through (e.g. 'loopback', a subnet list).
 */
function parseTrustProxy(value: string | undefined): boolean | number | string {
  if (!value || value === 'false') return false;
  if (value === 'true') return true;
  if (/^\d+$/.test(value)) return parseInt(value, 10);
  return value;
}

const config: Config = {
  api: {
    port: parseInt(process.env.PORT || '3000', 10),
    nodeEnv: (process.env.NODE_ENV as 'development' | 'production' | 'test') || 'development',
    trustProxy: parseTrustProxy(process.env.TRUST_PROXY),
    apiKeys: (process.env.API_KEYS || '').split(',').map((k) => k.trim()).filter(Boolean),
    requireApiKey: process.env.REQUIRE_API_KEY === 'true',
    publicUrl: (process.env.PUBLIC_URL || '').replace(/\/+$/, ''),
  },
  database: {
    path: process.env.DATABASE_PATH || './data/fragscrape.db',
  },
  logging: {
    level: (process.env.LOG_LEVEL as 'error' | 'warn' | 'info' | 'debug') || 'info',
    fileMaxSizeMB: parseFloat(process.env.LOG_FILE_MAX_SIZE_MB || '5'),
    fileMaxFiles: parseInt(process.env.LOG_FILE_MAX_FILES || '5', 10),
  },
  rateLimit: {
    windowMs: parseInt(process.env.RATE_LIMIT_WINDOW_MS || '900000', 10),
    maxRequests: parseInt(process.env.RATE_LIMIT_MAX_REQUESTS || '100', 10),
  },
  scraper: {
    baseUrl: process.env.SCRAPER_BASE_URL || 'https://www.parfumo.com',
  },
  offers: {
    homeMarket: (process.env.OFFERS_HOME_MARKET?.trim().toLowerCase() || 'us') as Market,
    proxies: Object.fromEntries(MARKETS.flatMap((market) => {
      const proxy = process.env[`OFFERS_${market.toUpperCase()}_PROXY`]?.trim();
      return proxy ? [[market, proxy]] : [];
    })),
  },
  priceSearch: {
    key: process.env.AI_GATEWAY_API_KEY?.trim() || undefined,
    model: process.env.PRICE_SEARCH_MODEL?.trim() || 'google/gemini-3.7-flash',
  },
};

// Validate configuration at startup
try {
  configSchema.parse(config);
} catch (error) {
  console.error('Invalid configuration:', error);
  process.exit(1);
}

export default config;