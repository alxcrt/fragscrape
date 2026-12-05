import type Database from 'better-sqlite3';
import database from '../database/database';
import { normalizeText, photoBelongs, tokenize, tokenWeight } from './normalize';
import { counterpart, sameBrand } from './names';
import type { ListingItem } from './source';

export interface CatalogRow {
  id: number;
  path: string | null;
  media_key: string | null;
  image: string | null;
  name: string;
  brand: string;
  variant: string | null;
  year: number | null;
  gender: string | null;
  rating: number | null;
  votes: number | null;
}

let db: Database.Database;

/** Create the catalog tables. Call after database.initialize(). */
export function initCatalog(): void {
  db = database.getDb();
  db.exec(`
    CREATE TABLE IF NOT EXISTS catalog (
      id INTEGER PRIMARY KEY AUTOINCREMENT,
      path TEXT UNIQUE,
      media_key TEXT UNIQUE,
      image TEXT,
      name TEXT NOT NULL,
      brand TEXT NOT NULL,
      variant TEXT,
      year INTEGER,
      gender TEXT,
      rating REAL,
      votes INTEGER,
      search_text TEXT NOT NULL,
      updated_at DATETIME NOT NULL DEFAULT (datetime('now'))
    );
    CREATE VIRTUAL TABLE IF NOT EXISTS catalog_fts USING fts5(
      search_text, content='catalog', content_rowid='id', tokenize='trigram'
    );
    CREATE TRIGGER IF NOT EXISTS catalog_ai AFTER INSERT ON catalog BEGIN
      INSERT INTO catalog_fts(rowid, search_text) VALUES (new.id, new.search_text);
    END;
    CREATE TRIGGER IF NOT EXISTS catalog_ad AFTER DELETE ON catalog BEGIN
      INSERT INTO catalog_fts(catalog_fts, rowid, search_text) VALUES ('delete', old.id, old.search_text);
    END;
    CREATE TRIGGER IF NOT EXISTS catalog_au AFTER UPDATE OF search_text ON catalog BEGIN
      INSERT INTO catalog_fts(catalog_fts, rowid, search_text) VALUES ('delete', old.id, old.search_text);
      INSERT INTO catalog_fts(rowid, search_text) VALUES (new.id, new.search_text);
    END;
    CREATE TABLE IF NOT EXISTS list_cache (
      key TEXT PRIMARY KEY,
      ids TEXT NOT NULL,
      fetched_at DATETIME NOT NULL DEFAULT (datetime('now'))
    );
    CREATE TABLE IF NOT EXISTS image_cache_v4 (
      id INTEGER NOT NULL,
      width INTEGER NOT NULL,
      type TEXT NOT NULL,
      data BLOB NOT NULL,
      fetched_at DATETIME NOT NULL DEFAULT (datetime('now')),
      PRIMARY KEY (id, width)
    );
    CREATE TABLE IF NOT EXISTS image_jobs (
      id INTEGER PRIMARY KEY,
      priority INTEGER NOT NULL,
      attempts INTEGER NOT NULL DEFAULT 0,
      added_at DATETIME NOT NULL DEFAULT (datetime('now'))
    );
    CREATE TABLE IF NOT EXISTS image_meta (
      id INTEGER PRIMARY KEY,
      bounds TEXT,
      rendered_at DATETIME NOT NULL DEFAULT (datetime('now'))
    );
    CREATE TABLE IF NOT EXISTS image_plain (
      id INTEGER NOT NULL,
      width INTEGER NOT NULL,
      data BLOB NOT NULL,
      PRIMARY KEY (id, width)
    );
    CREATE TABLE IF NOT EXISTS live_queries (
      query TEXT PRIMARY KEY,
      result_count INTEGER NOT NULL,
      fetched_at DATETIME NOT NULL DEFAULT (datetime('now'))
    );
    CREATE TABLE IF NOT EXISTS name_search (
      query TEXT PRIMARY KEY,
      hits TEXT NOT NULL,
      fetched_at DATETIME NOT NULL DEFAULT (datetime('now'))
    );
  `);
  // Images from earlier pipelines are rebuilt
  db.exec('DROP TABLE IF EXISTS image_cache; DROP TABLE IF EXISTS image_cache_v2; DROP TABLE IF EXISTS image_cache_v3');
  db.exec('CREATE TABLE IF NOT EXISTS migrations (name TEXT PRIMARY KEY, ran_at DATETIME NOT NULL DEFAULT (datetime(\'now\')))');
  try { db.exec('ALTER TABLE image_meta ADD COLUMN model TEXT'); } catch { /* exists */ }
  // Similar perfumes for a detail page, as [{ id, similarity }]
  try { db.exec('ALTER TABLE catalog ADD COLUMN similar TEXT'); } catch { /* exists */ }
  // Which photo a cut-out was made from: 'second' for the second source's photo
  try { db.exec('ALTER TABLE image_meta ADD COLUMN source TEXT'); } catch { /* exists */ }
  // Width / height of the bottle's box in pixels: what a trimmed image's proportions are
  try { db.exec('ALTER TABLE image_meta ADD COLUMN aspect REAL'); } catch { /* exists */ }
  // Where a cut-out put in by hand came from (pinned.ts); NULL for the pipeline's own
  try { db.exec('ALTER TABLE image_meta ADD COLUMN pinned TEXT'); } catch { /* exists */ }
  // A listing without a page address or a photo is found again by its name (upsertItem)
  db.exec('CREATE INDEX IF NOT EXISTS catalog_search_text ON catalog (search_text)');
  // 1 when the first source lists notes without a pyramid and their levels are only estimated
  try { db.exec('ALTER TABLE catalog ADD COLUMN notes_estimated INTEGER'); } catch { /* exists */ }
  // Second source (second.ts): brand listings, links to its pages and its details
  db.exec(`
    CREATE TABLE IF NOT EXISTS second_brand (
      key TEXT PRIMARY KEY,
      entries TEXT NOT NULL,
      failed INTEGER NOT NULL DEFAULT 0,
      fetched_at DATETIME NOT NULL DEFAULT (datetime('now'))
    );
    CREATE TABLE IF NOT EXISTS second_link (
      id INTEGER PRIMARY KEY,
      sid INTEGER,
      path TEXT,
      photo INTEGER,
      photo_tried_at DATETIME,
      checked_at DATETIME NOT NULL DEFAULT (datetime('now'))
    );
    CREATE TABLE IF NOT EXISTS second_detail (
      id INTEGER PRIMARY KEY,
      data TEXT NOT NULL,
      fetched_at DATETIME NOT NULL DEFAULT (datetime('now'))
    );
  `);
  // Columns added while this was in development (a database from then keeps the older shape)
  try { db.exec('ALTER TABLE second_brand ADD COLUMN failed INTEGER NOT NULL DEFAULT 0'); } catch { /* exists */ }
  try { db.exec('ALTER TABLE second_link ADD COLUMN photo_tried_at DATETIME'); } catch { /* exists */ }
  // 1 when the photo choice was made by hand (second.choosePhotoByHand): kept whatever the rules say
  try { db.exec('ALTER TABLE second_link ADD COLUMN photo_by_hand INTEGER NOT NULL DEFAULT 0'); } catch { /* exists */ }
  // When the second source last served its "image coming soon" graphic as the perfume's photo
  try { db.exec('ALTER TABLE second_link ADD COLUMN photo_none_at DATETIME'); } catch { /* exists */ }
  // An entry is found by its page number when the second source's search names it
  db.exec('CREATE INDEX IF NOT EXISTS second_link_sid ON second_link (sid)');
  // Entries the first source was searched for and does not have: not asked again on every view
  db.exec("CREATE TABLE IF NOT EXISTS first_missing (id INTEGER PRIMARY KEY, checked_at DATETIME NOT NULL DEFAULT (datetime('now')))");
  // How many perfumes each source lists (stats.ts): its last counts, when they were read,
  // and when a reading last failed
  db.exec(`
    CREATE TABLE IF NOT EXISTS source_counts (
      source TEXT PRIMARY KEY,
      data TEXT,
      fetched_at INTEGER,
      tried_at INTEGER NOT NULL DEFAULT 0
    );
  `);
  // What shops ask for a perfume (prices.ts), per market: its offers, when they were on the
  // page, when the page was last read and when a reading last failed; each size's price on
  // the days it was read; and the exchange rates that amounts are converted with.
  // `price_offers` is where the offers were kept before there were markets (API 2.8 and
  // 2.9). Its rows are taken over once (prices.takeOver), and it is left as it is, so the
  // release before this one still finds its data.
  // `web_offers` holds, in the same form, what a web search found for a perfume no shop
  // list carries (webPrices.ts).
  db.exec(`
    CREATE TABLE IF NOT EXISTS price_offers (
      id INTEGER PRIMARY KEY,
      offers TEXT,
      fetched_at INTEGER,
      tried_at INTEGER NOT NULL DEFAULT 0
    );
    CREATE TABLE IF NOT EXISTS market_offers (
      id INTEGER NOT NULL,
      market TEXT NOT NULL,
      offers TEXT,
      seen_at INTEGER,
      fetched_at INTEGER,
      tried_at INTEGER NOT NULL DEFAULT 0,
      failures INTEGER NOT NULL DEFAULT 0,
      PRIMARY KEY (id, market)
    ) WITHOUT ROWID;
    CREATE TABLE IF NOT EXISTS web_offers (
      id INTEGER NOT NULL,
      market TEXT NOT NULL,
      offers TEXT,
      seen_at INTEGER,
      fetched_at INTEGER,
      tried_at INTEGER NOT NULL DEFAULT 0,
      failures INTEGER NOT NULL DEFAULT 0,
      PRIMARY KEY (id, market)
    ) WITHOUT ROWID;
    CREATE TABLE IF NOT EXISTS price_history (
      id INTEGER NOT NULL,
      market TEXT NOT NULL,
      day TEXT NOT NULL,
      ml REAL NOT NULL,
      price REAL NOT NULL,
      low REAL NOT NULL,
      high REAL NOT NULL,
      shops INTEGER NOT NULL,
      currency TEXT NOT NULL,
      PRIMARY KEY (id, market, day, ml)
    ) WITHOUT ROWID;
    CREATE TABLE IF NOT EXISTS exchange_rates (
      base TEXT PRIMARY KEY,
      day TEXT,
      rates TEXT,
      fetched_at INTEGER,
      tried_at INTEGER NOT NULL DEFAULT 0
    );
  `);
  // The barcode (EAN-13) the first source gives for a perfume: the number on the box of one of its sizes
  try { db.exec('ALTER TABLE catalog ADD COLUMN barcode TEXT'); } catch { /* exists */ }
  // Request log and circuit-breaker state per data source (upstream.ts)
  db.exec(`
    CREATE TABLE IF NOT EXISTS upstream_requests (source TEXT NOT NULL, at INTEGER NOT NULL);
    CREATE INDEX IF NOT EXISTS upstream_requests_at ON upstream_requests (source, at);
    CREATE TABLE IF NOT EXISTS upstream_state (key TEXT PRIMARY KEY, value TEXT NOT NULL);
  `);
}

const searchText = (item: Pick<ListingItem, 'brand' | 'name' | 'variant'>) =>
  ` ${normalizeText(`${item.brand} ${item.name} ${item.variant ?? ''}`)} `;

/**
 * Insert or update a perfume, matched by source path first, then image key.
 * Returns its id. Ids never change once handed out.
 */
/**
 * The photo an entry may take from a listing or a page: only one whose file name belongs to
 * the perfume (photoBelongs), and one that only partly fits never replaces another photo.
 * A photo of another perfume would also bring that perfume's media key, by which entries
 * are found again.
 */
function ownPhoto(item: ListingItem, held: { path: string | null; media_key: string | null; image: string | null } | undefined): Pick<ListingItem, 'image' | 'mediaKey'> {
  const none = { image: null, mediaKey: null };
  if (!item.image) return { image: null, mediaKey: item.mediaKey };
  const perfume = { path: item.path ?? held?.path, name: item.name, brand: item.brand };
  const fits = photoBelongs(item.image, perfume);
  if (fits === 'no') return none;
  if (fits === 'partly' && held?.image && held.media_key !== item.mediaKey && photoBelongs(held.image, perfume) !== 'no') return none;
  return { image: item.image, mediaKey: item.mediaKey };
}

/**
 * Entries of this house that came from the second source's search and have neither a page
 * nor a photo at the first source yet: the ones a listing of the first source may describe.
 */
function awaitingFirst(brand: string): CatalogRow[] {
  const words = [...new Set(normalizeText(brand).split(' ').filter((w) => w.length > 1))].slice(0, 6);
  if (words.length === 0) return [];
  const rows = db.prepare(`
    SELECT c.* FROM catalog c JOIN second_link l ON l.id = c.id
    WHERE c.path IS NULL AND c.media_key IS NULL AND l.sid IS NOT NULL
      AND (${words.map(() => 'c.search_text LIKE ?').join(' OR ')})
  `).all(...words.map((w) => `% ${w} %`)) as CatalogRow[];
  return rows.filter((row) => sameBrand(row.brand, brand));
}

/**
 * The entry a listing with neither a page address nor a photo of its own describes: the one
 * of the same house, name and variant (the best-known one, should there be several). A card
 * in a page's "similar perfumes" strip is such a listing when the perfume has no photo: it
 * carries nothing else by which its entry could be found again, and every reading of the
 * page added another, empty entry for the same perfume.
 */
function sameNamed(item: ListingItem): number | null {
  const row = db.prepare('SELECT id FROM catalog WHERE search_text = ? ORDER BY path IS NULL, votes DESC, id LIMIT 1')
    .get(searchText(item)) as { id: number } | undefined;
  return row?.id ?? null;
}

export function upsertItem(listed: ListingItem): number {
  type Held = { id: number; path: string | null; media_key: string | null; image: string | null };
  const byPath = listed.path ? db.prepare('SELECT id, path, media_key, image FROM catalog WHERE path = ?').get(listed.path) as Held | undefined : undefined;
  // An entry is found by its photo only when that photo is the listed perfume's own
  const key = listed.mediaKey && photoBelongs(listed.image, listed) !== 'no' ? listed.mediaKey : null;
  const byMedia = key ? db.prepare('SELECT id, path, media_key, image FROM catalog WHERE media_key = ?').get(key) as Held | undefined : undefined;
  let target = byPath ?? byMedia;
  if (!target && !listed.path && !key) {
    // Such a listing has nothing to add to the entry it names: the entry stays as it is
    const known = sameNamed(listed);
    if (known !== null) return known;
  }
  if (!target) {
    // A perfume found through the second source's search before the first source listed it:
    // this listing is the same perfume (names.ts), so it joins that entry and keeps its id
    const waiting = counterpart(listed, awaitingFirst(listed.brand)).match;
    if (waiting) target = { id: waiting.id, path: null, media_key: null, image: null };
  }
  const item = { ...listed, ...ownPhoto(listed, target) };
  if (target) {
    // Two rows can describe one perfume (one found by link, one by image); never merge ids
    const mediaKey = byMedia && byMedia.id !== target.id ? null : item.mediaKey;
    db.prepare(`
      UPDATE catalog SET
        path = COALESCE(?, path), media_key = COALESCE(?, media_key), image = COALESCE(?, image),
        name = ?, brand = ?, variant = COALESCE(?, variant), year = COALESCE(?, year),
        gender = COALESCE(?, gender), rating = COALESCE(?, rating), votes = COALESCE(?, votes),
        search_text = ?, updated_at = datetime('now')
      WHERE id = ?
    `).run(item.path, mediaKey, item.image, item.name, item.brand, item.variant, item.year,
      item.gender, item.rating, item.votes, searchText(item), target.id);
    // A perfume found through the second source's search gets its cut-out before it has a photo
    // here, and its choice between the two photos is then noted as tried (with nothing to choose
    // from) for a day: with the first photo come, it is chosen at the next background step
    if (!target.image && item.image) {
      db.prepare('UPDATE second_link SET photo_tried_at = NULL WHERE id = ? AND photo IS NULL').run(target.id);
    }
    return target.id;
  }
  const result = db.prepare(`
    INSERT INTO catalog (path, media_key, image, name, brand, variant, year, gender, rating, votes, search_text)
    VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
  `).run(item.path, item.mediaKey, item.image, item.name, item.brand, item.variant, item.year,
    item.gender, item.rating, item.votes, searchText(item));
  return Number(result.lastInsertRowid);
}

/**
 * A perfume known from the second source's search alone: no page or photo at the first
 * source (yet). Its link to the second source is stored by the caller (second.setLink).
 */
export function insertFromSearch(item: { name: string; brand: string; year: number | null; gender: string | null }): number {
  const result = db.prepare('INSERT INTO catalog (name, brand, year, gender, search_text) VALUES (?, ?, ?, ?, ?)')
    .run(item.name, item.brand, item.year, item.gender, searchText({ ...item, variant: null }));
  return Number(result.lastInsertRowid);
}

const FIRST_RECHECK_DAYS = 14;

/** Whether the first source was searched for this entry not long ago and did not have it. */
export function missingAtFirst(id: number): boolean {
  return !!db.prepare(`SELECT 1 FROM first_missing WHERE id = ? AND checked_at > datetime('now', '-${FIRST_RECHECK_DAYS} days')`).get(id);
}

export function markMissingAtFirst(id: number): void {
  db.prepare("INSERT OR REPLACE INTO first_missing (id, checked_at) VALUES (?, datetime('now'))").run(id);
}

/**
 * A house as the first source has it: its name there and its part of a page address
 * ("Maison Tahité", "maison-tahite"), taken from the perfumes of that house the catalog
 * holds. The same spelling first; otherwise the same house written longer or shorter
 * (names.sameBrand), unless `exact`. Null when the catalog holds none of its perfumes.
 */
export function houseAtFirst(brand: string, exact = false): { name: string; slug: string } | null {
  const key = normalizeText(brand);
  const words = [...new Set(key.split(' ').filter((w) => w.length > 1))].slice(0, 6);
  if (words.length === 0) return null;
  const rows = db.prepare(`
    SELECT brand, path FROM catalog WHERE path IS NOT NULL AND (${words.map(() => 'search_text LIKE ?').join(' OR ')}) LIMIT 4000
  `).all(...words.map((w) => `% ${w} %`)) as Array<{ brand: string; path: string }>;
  const count = new Map<string, { name: string; slug: string; exact: boolean; n: number }>();
  for (const row of rows) {
    const same = normalizeText(row.brand) === key;
    if (!same && (exact || !sameBrand(row.brand, brand))) continue;
    const slug = row.path.split('/')[0];
    const seen = count.get(slug) ?? { name: row.brand, slug, exact: same, n: 0 };
    seen.n++;
    count.set(slug, seen);
  }
  const best = [...count.values()].sort((a, b) => Number(b.exact) - Number(a.exact) || b.n - a.n)[0];
  return best ? { name: best.name, slug: best.slug } : null;
}

export function upsertItems(items: ListingItem[]): CatalogRow[] {
  const tx = db.transaction((list: ListingItem[]) => list.map((item) => upsertItem(item)));
  const ids = tx(items);
  return ids.map((id) => getById(id)!).filter(Boolean);
}

export function getById(id: number): CatalogRow | undefined {
  return db.prepare('SELECT * FROM catalog WHERE id = ?').get(id) as CatalogRow | undefined;
}

export function count(): number {
  return (db.prepare('SELECT COUNT(*) AS n FROM catalog').get() as { n: number }).n;
}

/** Candidate rows for free text: trigram overlap first, prefix fallback for 1-2 letter words. */
export function candidates(query: string, limit = 300): CatalogRow[] {
  // Both spellings of a number word: the index holds "one", the matcher compares "1"
  const tokens = [...new Set([...tokenize(query), ...normalizeText(query).split(' ')])].filter((t) => t && tokenWeight(t) > 0);
  const grams = new Set<string>();
  for (const t of [...tokens].sort((a, b) => b.length - a.length)) {
    for (let i = 0; i + 3 <= t.length && grams.size < 40; i++) grams.add(t.slice(i, i + 3));
  }
  const rows = new Map<number, CatalogRow>();
  if (grams.size > 0) {
    const expr = [...grams].map((g) => `"${g}"`).join(' OR ');
    for (const row of db.prepare(`
      SELECT c.* FROM catalog_fts f JOIN catalog c ON c.id = f.rowid
      WHERE catalog_fts MATCH ? ORDER BY bm25(catalog_fts) LIMIT ?
    `).all(expr, limit) as CatalogRow[]) rows.set(row.id, row);
  }
  const short = tokens.filter((t) => t.length < 3);
  if (short.length > 0 && rows.size < limit) {
    for (const t of short) {
      for (const row of db.prepare(`
        SELECT * FROM catalog WHERE search_text LIKE ? ORDER BY votes DESC LIMIT ?
      `).all(`% ${t}%`, limit) as CatalogRow[]) rows.set(row.id, row);
    }
  }
  return [...rows.values()];
}

/** Whether a live lookup for this text ran recently (results kept 7 days, empty ones 1 day). */
export function recentlyQueried(query: string): boolean {
  const row = db.prepare(`
    SELECT 1 FROM live_queries WHERE query = ?
    AND fetched_at > datetime('now', CASE WHEN result_count > 0 THEN '-7 days' ELSE '-1 day' END)
  `).get(normalizeText(query));
  return !!row;
}

export function markQueried(query: string, resultCount: number): void {
  db.prepare(`
    INSERT INTO live_queries (query, result_count, fetched_at) VALUES (?, ?, datetime('now'))
    ON CONFLICT(query) DO UPDATE SET result_count = excluded.result_count, fetched_at = excluded.fetched_at
  `).run(normalizeText(query), resultCount);
}

export function setSimilar(id: number, similar: Array<{ id: number; similarity?: number }>): void {
  db.prepare('UPDATE catalog SET similar = ? WHERE id = ?').run(JSON.stringify(similar), id);
}

export function getSimilar(id: number): Array<{ id: number; similarity?: number }> | null {
  const row = db.prepare('SELECT similar FROM catalog WHERE id = ?').get(id) as { similar: string | null } | undefined;
  return row?.similar ? JSON.parse(row.similar) : null;
}

export function getList(key: string): { ids: number[]; ageSeconds: number } | null {
  const row = db.prepare(`
    SELECT ids, (julianday('now') - julianday(fetched_at)) * 86400 AS age FROM list_cache WHERE key = ?
  `).get(key) as { ids: string; age: number } | undefined;
  return row ? { ids: JSON.parse(row.ids), ageSeconds: row.age } : null;
}

export function setList(key: string, ids: number[]): void {
  db.prepare(`
    INSERT INTO list_cache (key, ids, fetched_at) VALUES (?, ?, datetime('now'))
    ON CONFLICT(key) DO UPDATE SET ids = excluded.ids, fetched_at = excluded.fetched_at
  `).run(key, JSON.stringify(ids));
}

export function getImage(id: number, width: number): { type: string; data: Buffer } | null {
  return (db.prepare('SELECT type, data FROM image_cache_v4 WHERE id = ? AND width = ?').get(id, width) as { type: string; data: Buffer } | undefined) ?? null;
}

export function setImage(id: number, width: number, type: string, data: Buffer): void {
  db.prepare('INSERT OR REPLACE INTO image_cache_v4 (id, width, type, data) VALUES (?, ?, ?, ?)').run(id, width, type, data);
}

/** Whether the final (background removed) image is stored. */
export function hasFinalImage(id: number, width: number): boolean {
  return !!db.prepare('SELECT 1 FROM image_cache_v4 WHERE id = ? AND width = ?').get(id, width);
}

export function getPlainImage(id: number, width: number): Buffer | null {
  const row = db.prepare('SELECT data FROM image_plain WHERE id = ? AND width = ?').get(id, width) as { data: Buffer } | undefined;
  return row?.data ?? null;
}

export function setPlainImage(id: number, width: number, data: Buffer): void {
  db.prepare('INSERT OR REPLACE INTO image_plain (id, width, data) VALUES (?, ?, ?)').run(id, width, data);
}

/**
 * Queue an image job; a higher priority wins when it is already queued. A job that gave
 * up after 3 failures gets another 3 tries when it is asked for again an hour after it
 * gave up, so a passing problem (the photo host was down) never leaves an image pending
 * for good. While it waits out that hour its time stamp (when it gave up) is kept,
 * however often the image is asked for.
 */
export function enqueueImageJob(id: number, priority: number): void {
  db.prepare(`
    INSERT INTO image_jobs (id, priority) VALUES (?, ?)
    ON CONFLICT(id) DO UPDATE SET
      attempts = CASE WHEN attempts >= 3 AND added_at < datetime('now', '-1 hour') THEN 0 ELSE attempts END,
      added_at = CASE
        WHEN attempts >= 3 AND added_at >= datetime('now', '-1 hour') THEN added_at
        WHEN attempts >= 3 OR excluded.priority >= priority THEN datetime('now')
        ELSE added_at END,
      priority = MAX(priority, excluded.priority)
  `).run(id, priority);
}

/**
 * Next job: highest priority first, then the most recently requested (what someone
 * is looking at right now); jobs that failed 3 times are skipped.
 */
export function nextImageJob(): number | null {
  const row = db.prepare('SELECT id FROM image_jobs WHERE attempts < 3 ORDER BY priority DESC, added_at DESC, rowid DESC LIMIT 1').get() as { id: number } | undefined;
  return row?.id ?? null;
}

export function imageJobQueued(id: number): boolean {
  return !!db.prepare('SELECT 1 FROM image_jobs WHERE id = ?').get(id);
}

export function finishImageJob(id: number): void {
  db.prepare('DELETE FROM image_jobs WHERE id = ?').run(id);
}

/**
 * Count a failed try. On the third the job gives up, and its time stamp becomes "gave up
 * at". With `giveUp` it gives up at once (trying again right away would change nothing).
 */
export function failImageJob(id: number, giveUp = false): void {
  db.prepare(`
    UPDATE image_jobs SET attempts = CASE WHEN ? THEN MAX(attempts + 1, 3) ELSE attempts + 1 END,
      added_at = CASE WHEN ? OR attempts + 1 >= 3 THEN datetime('now') ELSE added_at END
    WHERE id = ?
  `).run(giveUp ? 1 : 0, giveUp ? 1 : 0, id);
}

export function imageQueueLength(): number {
  return (db.prepare('SELECT COUNT(*) AS n FROM image_jobs WHERE attempts < 3').get() as { n: number }).n;
}

export function finalImageIds(width: number): number[] {
  return (db.prepare('SELECT id FROM image_cache_v4 WHERE width = ?').all(width) as Array<{ id: number }>).map((r) => r.id);
}

export function deleteFinalImages(id: number): void {
  db.prepare('DELETE FROM image_cache_v4 WHERE id = ?').run(id);
  db.prepare('DELETE FROM image_meta WHERE id = ?').run(id);
}

export interface ImageBounds { x: number; y: number; w: number; h: number }

export function setImageMeta(id: number, bounds: ImageBounds | null, model?: string, source?: string, aspect?: number | null): void {
  db.prepare(`
    INSERT INTO image_meta (id, bounds, rendered_at, model, source, aspect) VALUES (?, ?, datetime('now'), ?, ?, ?)
    ON CONFLICT(id) DO UPDATE SET bounds = excluded.bounds, rendered_at = excluded.rendered_at,
      model = COALESCE(excluded.model, model), source = excluded.source, aspect = excluded.aspect
  `).run(id, bounds ? JSON.stringify(bounds) : null, model ?? null, source ?? null, aspect ?? null);
}

export function setImageAspect(id: number, aspect: number): void {
  db.prepare('UPDATE image_meta SET aspect = ? WHERE id = ?').run(aspect, id);
}

/** Cut-outs with a known box whose proportions were not recorded yet. */
export function imagesWithoutAspect(): number[] {
  return (db.prepare('SELECT id FROM image_meta WHERE aspect IS NULL AND bounds IS NOT NULL').all() as Array<{ id: number }>).map((r) => r.id);
}

/** Bounds only (backfill): keeps rendered_at and model. */
export function setImageBounds(id: number, bounds: ImageBounds | null, renderedAt: string): void {
  db.prepare(`
    INSERT INTO image_meta (id, bounds, rendered_at) VALUES (?, ?, ?)
    ON CONFLICT(id) DO UPDATE SET bounds = excluded.bounds
  `).run(id, bounds ? JSON.stringify(bounds) : null, renderedAt);
}

export function getImageMeta(id: number): { bounds: ImageBounds | null; renderedAt: string; model: string | null; source: string | null; aspect: number | null; pinned: string | null } | null {
  const row = db.prepare('SELECT bounds, rendered_at, model, source, aspect, pinned FROM image_meta WHERE id = ?').get(id) as
    { bounds: string | null; rendered_at: string; model: string | null; source: string | null; aspect: number | null; pinned: string | null } | undefined;
  return row ? { bounds: row.bounds ? JSON.parse(row.bounds) : null, renderedAt: row.rendered_at, model: row.model, source: row.source, aspect: row.aspect, pinned: row.pinned } : null;
}

/**
 * Mark a stored cut-out as put in by hand (`origin` says where it came from), or with null
 * as the pipeline's own again. The pipeline leaves a pinned cut-out alone.
 */
export function setImagePinned(id: number, origin: string | null): void {
  db.prepare('UPDATE image_meta SET pinned = ? WHERE id = ?').run(origin, id);
}

/** Every pinned cut-out: its perfume and where it came from. */
export function pinnedImages(): Array<{ id: number; brand: string; name: string; pinned: string; renderedAt: string }> {
  return db.prepare(`
    SELECT m.id, c.brand, c.name, m.pinned, m.rendered_at AS renderedAt
    FROM image_meta m JOIN catalog c ON c.id = m.id WHERE m.pinned IS NOT NULL ORDER BY m.id
  `).all() as Array<{ id: number; brand: string; name: string; pinned: string; renderedAt: string }>;
}

/** Whether the first source's note levels for this perfume are only estimated. */
export function notesEstimated(id: number): boolean {
  return (db.prepare('SELECT notes_estimated AS n FROM catalog WHERE id = ?').get(id) as { n: number | null } | undefined)?.n === 1;
}

export function setNotesEstimated(id: number, estimated: boolean): void {
  db.prepare('UPDATE catalog SET notes_estimated = ? WHERE id = ?').run(estimated ? 1 : 0, id);
}

export function setBarcode(id: number, barcode: string): void {
  db.prepare('UPDATE catalog SET barcode = ? WHERE id = ?').run(barcode, id);
}

/**
 * Queue cut-outs for the most popular perfumes that have none yet, at a priority below
 * everything requested. Returns how many were queued.
 */
export function enqueueUnrendered(limit: number, priority: number): number {
  return db.prepare(`
    INSERT OR IGNORE INTO image_jobs (id, priority)
    SELECT c.id, ? FROM catalog c
    WHERE c.image IS NOT NULL
      AND c.id NOT IN (SELECT id FROM image_cache_v4 WHERE width = 240)
      AND c.id NOT IN (SELECT id FROM image_jobs)
    ORDER BY c.votes DESC, c.id LIMIT ?
  `).run(priority, limit).changes;
}

/** Run a one-time data migration (remembered in the migrations table). */
export function runOnce(name: string, fn: () => void): boolean {
  if (db.prepare('SELECT 1 FROM migrations WHERE name = ?').get(name)) return false;
  db.transaction(() => {
    fn();
    db.prepare('INSERT INTO migrations (name) VALUES (?)').run(name);
  })();
  return true;
}

export function rawDb(): Database.Database {
  return db;
}

/**
 * Whether an error says that the database cannot be written just now: another connection
 * holds it (a backup, a repair script). That is no failure of what was being stored, and
 * the next write would only wait on the same lock again, for seconds.
 */
export function databaseBusy(err: unknown): boolean {
  const code = (err as { code?: unknown } | null)?.code;
  return typeof code === 'string' && /^SQLITE_(?:BUSY|LOCKED)/.test(code);
}

export function finalImageIdsWithoutMeta(width: number): number[] {
  return (db.prepare('SELECT i.id FROM image_cache_v4 i LEFT JOIN image_meta m ON m.id = i.id WHERE i.width = ? AND m.id IS NULL').all(width) as Array<{ id: number }>).map((r) => r.id);
}

export function getByIds(ids: number[]): CatalogRow[] {
  if (ids.length === 0) return [];
  const rows = db.prepare(`SELECT * FROM catalog WHERE id IN (${ids.map(() => '?').join(',')})`).all(...ids) as CatalogRow[];
  const byId = new Map(rows.map((r) => [r.id, r]));
  return ids.flatMap((id) => (byId.has(id) ? [byId.get(id)!] : []));
}

/** When the stored final image was rendered (its 240 px row). */
export function imageRenderedAt(id: number): string | null {
  const row = db.prepare('SELECT fetched_at FROM image_cache_v4 WHERE id = ? AND width = 240').get(id) as { fetched_at: string } | undefined;
  return row?.fetched_at ?? null;
}
