import dotenv from 'dotenv';
import { z } from 'zod';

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
};

// Validate configuration at startup
try {
  configSchema.parse(config);
} catch (error) {
  console.error('Invalid configuration:', error);
  process.exit(1);
}

export default config;