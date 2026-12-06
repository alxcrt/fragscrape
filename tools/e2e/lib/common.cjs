/**
 * What every script of the harness shares: arguments, the oracle checkout, seeded random
 * numbers, small helpers. Nothing here reaches the network or writes outside the paths it
 * is given.
 */
const crypto = require('crypto');
const fs = require('fs');
const os = require('os');
const path = require('path');

/** The moment the seeded database describes: every time in it is this, or so long before it. */
const SEED_NOW_DEFAULT = Date.UTC(2026, 11, 1, 12, 0, 0);
/** A key for the harness's own runs. Made up: it opens nothing but the service started here. */
const API_KEY = 'e2e-harness-key-0123456789abcdef';

const REPO = path.resolve(__dirname, '../../..');
/** Sibling checkout with the TypeScript compiled and its dependencies installed. */
const ORACLE_DEFAULT = path.resolve(REPO, '../fragscrape-typescript');
const E2E = path.resolve(__dirname, '..');

/** `--name value`, `--name=value` and bare `--flag` (true); the rest in `_`. */
function parseArgs(argv = process.argv.slice(2)) {
  const out = { _: [] };
  for (let i = 0; i < argv.length; i++) {
    const arg = argv[i];
    if (!arg.startsWith('--')) { out._.push(arg); continue; }
    const eq = arg.indexOf('=');
    if (eq > 0) { out[arg.slice(2, eq)] = arg.slice(eq + 1); continue; }
    const next = argv[i + 1];
    if (next === undefined || next.startsWith('--')) out[arg.slice(2)] = true;
    else { out[arg.slice(2)] = next; i++; }
  }
  return out;
}

const oraclePath = (args = {}) => path.resolve(String(args.oracle || process.env.ORACLE || ORACLE_DEFAULT));

// ---------- seeded random numbers ----------

/** A 32-bit hash of a text (xmur3). */
function hash32(text) {
  let h = 1779033703 ^ text.length;
  for (let i = 0; i < text.length; i++) {
    h = Math.imul(h ^ text.charCodeAt(i), 3432918353);
    h = (h << 13) | (h >>> 19);
  }
  h = Math.imul(h ^ (h >>> 16), 2246822507);
  h = Math.imul(h ^ (h >>> 13), 3266489909);
  return (h ^ (h >>> 16)) >>> 0;
}

/**
 * A generator of numbers in [0, 1) that depends on nothing but `key` (sfc32). With the
 * helpers: `int(n)` in [0, n), `pick(list)`, `chance(p)`, `range(a, b)` inclusive,
 * `sample(list, n)` distinct members in drawn order, `shuffle(list)` a new list.
 */
function rng(key) {
  let a = hash32(`${key}/a`), b = hash32(`${key}/b`), c = hash32(`${key}/c`), d = hash32(`${key}/d`);
  const next = () => {
    a >>>= 0; b >>>= 0; c >>>= 0; d >>>= 0;
    const t = (((a + b) | 0) + d) | 0;
    d = (d + 1) | 0;
    a = b ^ (b >>> 9);
    b = (c + (c << 3)) | 0;
    c = (c << 21) | (c >>> 11);
    c = (c + t) | 0;
    return (t >>> 0) / 4294967296;
  };
  for (let i = 0; i < 12; i++) next();
  next.int = (n) => Math.floor(next() * n);
  next.range = (lo, hi) => lo + Math.floor(next() * (hi - lo + 1));
  next.pick = (list) => list[Math.floor(next() * list.length)];
  next.chance = (p) => next() < p;
  next.shuffle = (list) => {
    const copy = list.slice();
    for (let i = copy.length - 1; i > 0; i--) {
      const j = Math.floor(next() * (i + 1));
      [copy[i], copy[j]] = [copy[j], copy[i]];
    }
    return copy;
  };
  next.sample = (list, n) => next.shuffle(list).slice(0, Math.min(n, list.length));
  return next;
}

// ---------- the oracle's modules ----------

/**
 * The compiled TypeScript of the oracle checkout, loaded into this process so that rows
 * are written and pages are read by the service's own functions.
 *
 * - The logger is replaced by a silent one before anything else is loaded: the real one
 *   opens `logs/*.log` under the working directory.
 * - `config` reads `.env` from the working directory when it is first loaded, so the
 *   working directory is an empty folder made for this, and the settings come from `env`
 *   alone (everything else the service reads is removed from this process's environment).
 * - With `databasePath`, the database is opened (created if missing) and the schema made
 *   as the service makes it at start: database.initialize(), then catalog.initCatalog().
 */
async function loadOracle(oracle, { databasePath = null, env = {} } = {}) {
  const dist = (file) => path.join(oracle, 'dist', file);
  const lib = (name) => require(path.join(oracle, 'node_modules', name));
  if (!fs.existsSync(dist('index.js'))) throw new Error(`no compiled service at ${dist('index.js')} (is --oracle right?)`);
  for (const name of SERVICE_SETTINGS) delete process.env[name];
  Object.assign(process.env, { NODE_ENV: 'test', LOG_LEVEL: 'error', ...env });
  if (databasePath) process.env.DATABASE_PATH = path.resolve(databasePath);
  const empty = fs.mkdtempSync(path.join(os.tmpdir(), 'fragscrape-e2e-cwd-'));
  const before = process.cwd();
  process.chdir(empty);
  try {
    const quiet = { error() {}, warn() {}, info() {}, debug() {}, log() {}, add() {} };
    const logger = require.resolve(dist('utils/logger.js'));
    require.cache[logger] = { id: logger, filename: logger, loaded: true, exports: { __esModule: true, default: quiet } };
    const modules = {
      dist, lib,
      config: require(dist('config/config.js')).default,
      normalize: require(dist('catalog/normalize.js')),
      names: require(dist('catalog/names.js')),
      source: require(dist('catalog/source.js')),
      prices: require(dist('catalog/prices.js')),
      second: require(dist('catalog/second.js')),
      stats: require(dist('catalog/stats.js')),
      catalog: require(dist('catalog/catalog.js')),
      cutout: require(dist('catalog/cutout.js')),
      imageVariant: require(dist('catalog/imageVariant.js')),
      markets: require(dist('catalog/markets.js')),
      scraper: require(dist('scrapers/parfumoScraper.js')).default,
      database: require(dist('database/database.js')).default,
      sharp: lib('sharp'),
      Database: lib('better-sqlite3'),
    };
    if (databasePath) {
      await modules.database.initialize();
      modules.catalog.initCatalog();
      modules.db = modules.database.getDb();
    }
    return modules;
  } finally {
    process.chdir(before);
    fs.rmSync(empty, { recursive: true, force: true });
  }
}

/** Every setting the service reads from its environment (config.ts, logger.ts, imageAi.ts, service.ts, nameSearch.ts). */
const SERVICE_SETTINGS = [
  'API_KEYS', 'REQUIRE_API_KEY', 'PORT', 'NODE_ENV', 'DATABASE_PATH', 'TRUST_PROXY', 'PUBLIC_URL',
  'RATE_LIMIT_WINDOW_MS', 'RATE_LIMIT_MAX_REQUESTS', 'LOG_LEVEL', 'LOG_CONSOLE_LEVEL', 'LOG_FILE_MAX_SIZE_MB',
  'LOG_FILE_MAX_FILES', 'LOG_DIR', 'BG_MODEL', 'BG_MODEL_DIR', 'BG_MODEL_THREADS', 'SCRAPER_BASE_URL', 'OFFERS_HOME_MARKET',
  'OFFERS_EU_PROXY', 'OFFERS_US_PROXY', 'AI_GATEWAY_API_KEY', 'PRICE_SEARCH_MODEL', 'SECOND_SOURCE', 'NAME_SEARCH',
];

// ---------- small helpers ----------

const sha256 = (data) => crypto.createHash('sha256').update(data).digest('hex');
const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
const readJson = (file) => JSON.parse(fs.readFileSync(file, 'utf8'));
function writeJson(file, value) {
  fs.mkdirSync(path.dirname(path.resolve(file)), { recursive: true });
  fs.writeFileSync(file, `${JSON.stringify(value, null, 1)}\n`);
}

/** Letters without their accents, as the first source writes page addresses and photo names. */
const fold = (text) => text.normalize('NFKD').replace(/\p{M}/gu, '').replace(/\u00df/g, 'ss').replace(/[\u00f8\u00d8]/g, 'o').replace(/[\u0142\u0141]/g, 'l');
/** "Mâle Le Parfum" → "male-le-parfum" */
const hyphenated = (text) => fold(text).toLowerCase().replace(/[^a-z0-9]+/g, '-').replace(/^-|-$/g, '');

const escapeHtml = (text) => String(text).replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;').replace(/"/g, '&quot;');

/** "2026-12-01 12:00:00", as SQLite's datetime('now') writes a time. */
const sqlTime = (ms) => new Date(ms).toISOString().slice(0, 19).replace('T', ' ');

module.exports = {
  ORACLE_DEFAULT, SEED_NOW_DEFAULT, API_KEY, REPO, E2E, SERVICE_SETTINGS,
  parseArgs, oraclePath, hash32, rng, loadOracle, sha256, sleep, readJson, writeJson, fold, hyphenated, escapeHtml, sqlTime,
};
