//! The catalog: every perfume the service knows, and what is stored beside it.

use std::collections::HashMap;
use std::rc::Rc;
use std::sync::LazyLock;

use indexmap::IndexMap;
use rusqlite::types::ValueRef;
use rusqlite::{Row, params};
use serde::{Deserialize, Serialize};

use crate::catalog::matcher::Candidate;
use crate::catalog::names::{Named, counterpart, same_brand_normalized};
use crate::catalog::normalize::{Belongs, Word, normalize_onto, normalize_text, photo_belongs, tokens_of};
use crate::catalog::source::ListingItem;
use crate::database::{self, Db};
use crate::errors::{Error, ErrorKind, Result};
use crate::js;
use crate::types::Gender;

/// A perfume of the catalog.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CatalogRow {
    pub id: i64,
    /// Its page at the first source ("Creed/aventus"), once known
    pub path: Option<String>,
    /// What its photo at the first source is found by ("66dd48")
    pub media_key: Option<String>,
    pub image: Option<String>,
    pub name: String,
    pub brand: String,
    pub variant: Option<String>,
    pub year: Option<i64>,
    pub gender: Option<String>,
    pub rating: Option<f64>,
    pub votes: Option<i64>,
}

impl Candidate for CatalogRow {
    fn brand(&self) -> &str {
        &self.brand
    }

    fn name(&self) -> &str {
        &self.name
    }

    fn variant(&self) -> Option<&str> {
        self.variant.as_deref()
    }

    fn votes(&self) -> Option<i64> {
        self.votes
    }
}

impl Named for CatalogRow {
    fn name(&self) -> &str {
        &self.name
    }

    fn variant(&self) -> Option<&str> {
        self.variant.as_deref()
    }

    fn year(&self) -> Option<i64> {
        self.year
    }

    fn gender(&self) -> Option<&str> {
        self.gender.as_deref()
    }
}

/// The database the catalog lives in.
pub fn raw_db() -> Rc<Db> {
    database::db()
}

/// Create the catalog's tables, and bring those an earlier release made up to date. Call
/// after the database is opened.
pub fn init_catalog() -> Result<()> {
    let db = raw_db();
    db.exec(
        "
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
        ",
    )?;
    // Images from earlier pipelines are rebuilt
    db.exec("DROP TABLE IF EXISTS image_cache; DROP TABLE IF EXISTS image_cache_v2; DROP TABLE IF EXISTS image_cache_v3")?;
    db.exec("CREATE TABLE IF NOT EXISTS migrations (name TEXT PRIMARY KEY, ran_at DATETIME NOT NULL DEFAULT (datetime('now')))")?;
    db.add_columns("image_meta", &[("model", "TEXT"), ("source", "TEXT"), ("aspect", "REAL"), ("pinned", "TEXT")])?;
    db.add_columns("catalog", &[("similar", "TEXT"), ("notes_estimated", "INTEGER"), ("barcode", "TEXT")])?;
    // A listing without a page address or a photo is found again by its name (upsert_item)
    db.exec(
        "CREATE INDEX IF NOT EXISTS catalog_search_text ON catalog (search_text);
         CREATE INDEX IF NOT EXISTS catalog_awaiting_first ON catalog (id) WHERE path IS NULL AND media_key IS NULL;
         CREATE INDEX IF NOT EXISTS image_cache_v4_width ON image_cache_v4 (width, id);
         CREATE INDEX IF NOT EXISTS image_jobs_pending ON image_jobs (priority DESC, added_at DESC) WHERE attempts < 3;",
    )?;
    // Second source (second.rs): brand listings, links to its pages and its details
    db.exec(
        "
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
        ",
    )?;
    // Columns added while this was in development (a database from then keeps the older shape)
    db.add_column("second_brand", "failed", "INTEGER NOT NULL DEFAULT 0")?;
    db.add_columns("second_link", &[("photo_tried_at", "DATETIME"), ("photo_by_hand", "INTEGER NOT NULL DEFAULT 0"), ("photo_none_at", "DATETIME")])?;
    // An entry is found by its page number when the second source's search names it
    db.exec("CREATE INDEX IF NOT EXISTS second_link_sid ON second_link (sid)")?;
    // Entries the first source was searched for and does not have: not asked again on every view
    db.exec("CREATE TABLE IF NOT EXISTS first_missing (id INTEGER PRIMARY KEY, checked_at DATETIME NOT NULL DEFAULT (datetime('now')))")?;
    // How many perfumes each source lists (stats.rs): its last counts, when they were read,
    // and when a reading last failed
    db.exec(
        "
        CREATE TABLE IF NOT EXISTS source_counts (
          source TEXT PRIMARY KEY,
          data TEXT,
          fetched_at INTEGER,
          tried_at INTEGER NOT NULL DEFAULT 0
        );
        ",
    )?;
    // What shops ask for a perfume (prices.rs), per market: its offers, when they were on the
    // page, when the page was last read and when a reading last failed; each size's price on
    // the days it was read; and the exchange rates that amounts are converted with.
    // `price_offers` is where the offers were kept before there were markets (API 2.8 and
    // 2.9). Its rows are taken over once (prices::take_over), and it is left as it is, so the
    // release before this one still finds its data.
    // `web_offers` holds, in the same form, what a web search found for a perfume no shop
    // list carries (web_prices.rs).
    db.exec(
        "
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
        ",
    )?;
    // Request log and circuit-breaker state per data source (upstream.rs)
    db.exec(
        "
        CREATE TABLE IF NOT EXISTS upstream_requests (source TEXT NOT NULL, at INTEGER NOT NULL);
        CREATE INDEX IF NOT EXISTS upstream_requests_at ON upstream_requests (source, at);
        CREATE INDEX IF NOT EXISTS upstream_requests_age ON upstream_requests (at);
        CREATE TABLE IF NOT EXISTS upstream_state (key TEXT PRIMARY KEY, value TEXT NOT NULL);
        ",
    )
}

/// The columns of a [`CatalogRow`], in its order.
pub(crate) const ROW: &str = "id, path, media_key, image, name, brand, variant, year, gender, rating, votes";
/// The same, of the table called `c`.
pub(crate) const ROW_OF_C: &str = "c.id, c.path, c.media_key, c.image, c.name, c.brand, c.variant, c.year, c.gender, c.rating, c.votes";

/// A whole number of a column; a number that is none (JavaScript stored whatever it was given) is read as the whole number in it.
pub(crate) fn whole(row: &Row<'_>, column: usize) -> rusqlite::Result<Option<i64>> {
    Ok(match row.get_ref(column)? {
        ValueRef::Integer(n) => Some(n),
        ValueRef::Real(x) => Some(x as i64),
        _ => None,
    })
}

/// A number of a column.
pub(crate) fn real(row: &Row<'_>, column: usize) -> rusqlite::Result<Option<f64>> {
    Ok(match row.get_ref(column)? {
        ValueRef::Integer(n) => Some(n as f64),
        ValueRef::Real(x) => Some(x),
        _ => None,
    })
}

/// A row read as [`ROW`] names it.
pub(crate) fn catalog_row(row: &Row<'_>) -> rusqlite::Result<CatalogRow> {
    Ok(CatalogRow {
        id: row.get(0)?,
        path: row.get(1)?,
        media_key: row.get(2)?,
        image: row.get(3)?,
        name: row.get(4)?,
        brand: row.get(5)?,
        variant: row.get(6)?,
        year: whole(row, 7)?,
        gender: row.get(8)?,
        rating: real(row, 9)?,
        votes: whole(row, 10)?,
    })
}

/// Stored JSON that cannot be read: the row is broken, not the request.
fn unreadable(what: &str, err: &serde_json::Error) -> Error {
    Error::of(ErrorKind::Database, format!("{what} cannot be read: {err}"))
}

/// What an entry is found by: its house, name and variant, normalised, with a space on
/// either side, so that a whole word can be asked for (`LIKE '% word %'`).
fn search_text(brand: &str, name: &str, variant: Option<&str>) -> String {
    let written = format!("{brand} {name} {}", variant.unwrap_or_default());
    let mut text = String::with_capacity(written.len() + 2);
    text.push(' ');
    normalize_onto(&written, &mut text);
    text.push(' ');
    text
}

/// The words a house is looked for by: those of its (normalised) name that are longer than
/// a letter, each once, six at the most.
fn house_words(normalized: &str) -> Vec<&str> {
    let mut words: Vec<&str> = Vec::new();
    for word in normalized.split(' ').filter(|word| word.len() > 1) {
        if !words.contains(&word) {
            words.push(word);
        }
    }
    words.truncate(6);
    words
}

/// `column LIKE ? OR column LIKE ? ...`, once for each of `count` words.
fn any_like(column: &str, count: usize) -> String {
    vec![format!("{column} LIKE ?"); count].join(" OR ")
}

/// What is held of an entry a listing is about to be written to.
struct Held {
    id: i64,
    path: Option<String>,
    media_key: Option<String>,
    image: Option<String>,
}

/// The photo an entry may take from a listing or a page (and the key it is found by): only
/// one whose file name belongs to the perfume ([`photo_belongs`]), and one that only partly
/// fits never replaces another photo. A photo of another perfume would also bring that
/// perfume's media key, by which entries are found again.
fn own_photo<'a>(item: &'a ListingItem, held: Option<&Held>) -> (Option<&'a str>, Option<&'a str>) {
    let Some(image) = item.image.as_deref().filter(|image| !image.is_empty()) else { return (None, item.media_key.as_deref()) };
    let path = item.path.as_deref().or_else(|| held?.path.as_deref());
    let fits = photo_belongs(Some(image), path, &item.name, &item.brand);
    if fits == Belongs::No {
        return (None, None);
    }
    if fits == Belongs::Partly
        && let Some(held) = held
        && let Some(held_image) = held.image.as_deref().filter(|image| !image.is_empty())
        && held.media_key != item.media_key
        && photo_belongs(Some(held_image), path, &item.name, &item.brand) != Belongs::No
    {
        return (None, None);
    }
    (Some(image), item.media_key.as_deref())
}

/// Entries of this house that came from the second source's search and have neither a page
/// nor a photo at the first source yet: the ones a listing of the first source may describe.
fn awaiting_first(db: &Db, brand: &str) -> Result<Vec<CatalogRow>> {
    let key = normalize_text(brand);
    let words = house_words(&key);
    if words.is_empty() {
        return Ok(Vec::new());
    }
    let sql = format!(
        "SELECT {ROW_OF_C} FROM catalog c JOIN second_link l ON l.id = c.id
         WHERE c.path IS NULL AND c.media_key IS NULL AND l.sid IS NOT NULL AND ({})",
        any_like("c.search_text", words.len())
    );
    let rows = db.all(&sql, rusqlite::params_from_iter(words.iter().map(|word| format!("% {word} %"))), catalog_row)?;
    Ok(rows.into_iter().filter(|row| same_brand_normalized(&normalize_text(&row.brand), &key)).collect())
}

/// The entry a listing with neither a page address nor a photo of its own describes: the one
/// of the same house, name and variant (the best-known one, should there be several). A card
/// in a page's "similar perfumes" strip is such a listing when the perfume has no photo: it
/// carries nothing else by which its entry could be found again, and every reading of the
/// page added another, empty entry for the same perfume.
fn same_named(db: &Db, search_text: &str) -> Result<Option<i64>> {
    db.get("SELECT id FROM catalog WHERE search_text = ? ORDER BY path IS NULL, votes DESC, id LIMIT 1", [search_text], |row| row.get(0))
}

/// Insert or update a perfume, matched by source path first, then image key.
/// Returns its id. Ids never change once handed out.
pub fn upsert_item(listed: &ListingItem) -> Result<i64> {
    let db = raw_db();
    let held = |row: &Row<'_>| Ok(Held { id: row.get(0)?, path: row.get(1)?, media_key: row.get(2)?, image: row.get(3)? });
    let listed_path = listed.path.as_deref().filter(|path| !path.is_empty());
    let by_path = match listed_path {
        Some(path) => db.get("SELECT id, path, media_key, image FROM catalog WHERE path = ?", [path], held)?,
        None => None,
    };
    // An entry is found by its photo only when that photo is the listed perfume's own
    let key = listed
        .media_key
        .as_deref()
        .filter(|key| !key.is_empty() && photo_belongs(listed.image.as_deref(), listed.path.as_deref(), &listed.name, &listed.brand) != Belongs::No);
    let by_media = match key {
        Some(key) => db.get("SELECT id, path, media_key, image FROM catalog WHERE media_key = ?", [key], held)?,
        None => None,
    };
    let found_by_media = by_media.as_ref().map(|held| held.id);
    let mut target = by_path.or(by_media);
    let text = search_text(&listed.brand, &listed.name, listed.variant.as_deref());
    if target.is_none() && listed_path.is_none() && key.is_none() {
        // Such a listing has nothing to add to the entry it names: the entry stays as it is
        if let Some(known) = same_named(&db, &text)? {
            return Ok(known);
        }
    }
    if target.is_none() {
        // A perfume found through the second source's search before the first source listed it:
        // this listing is the same perfume (names.rs), so it joins that entry and keeps its id
        let waiting = awaiting_first(&db, &listed.brand)?;
        if let Some(waiting) = counterpart(listed, &waiting).matched {
            target = Some(Held { id: waiting.id, path: None, media_key: None, image: None });
        }
    }
    let (image, media_key) = own_photo(listed, target.as_ref());
    let gender = listed.gender.map(Gender::as_str);
    if let Some(target) = target {
        // Two rows can describe one perfume (one found by link, one by image); never merge ids
        let media_key = if found_by_media.is_some_and(|id| id != target.id) { None } else { media_key };
        // That the second source has no counterpart was found by what the entry said then. A card
        // without a year is often followed by a listing with one: it is looked for again
        db.run(
            "DELETE FROM second_link WHERE id = ?1 AND sid IS NULL AND EXISTS (
               SELECT 1 FROM catalog WHERE id = ?1 AND (name IS NOT ?2 OR brand IS NOT ?3 OR variant IS NOT COALESCE(?4, variant)
                 OR year IS NOT COALESCE(?5, year) OR gender IS NOT COALESCE(?6, gender)))",
            params![target.id, listed.name, listed.brand, listed.variant, listed.year, gender],
        )?;
        db.run(
            "UPDATE catalog SET
               path = COALESCE(?, path), media_key = COALESCE(?, media_key), image = COALESCE(?, image),
               name = ?, brand = ?, variant = COALESCE(?, variant), year = COALESCE(?, year),
               gender = COALESCE(?, gender), rating = COALESCE(?, rating), votes = COALESCE(?, votes),
               search_text = ?, updated_at = datetime('now')
             WHERE id = ?",
            params![
                listed.path,
                media_key,
                image,
                listed.name,
                listed.brand,
                listed.variant,
                listed.year,
                gender,
                listed.rating,
                listed.votes,
                text,
                target.id
            ],
        )?;
        return Ok(target.id);
    }
    db.insert(
        "INSERT INTO catalog (path, media_key, image, name, brand, variant, year, gender, rating, votes, search_text)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        params![listed.path, media_key, image, listed.name, listed.brand, listed.variant, listed.year, gender, listed.rating, listed.votes, text],
    )
}

/// A perfume known from the second source's search alone: no page or photo at the first
/// source (yet). Its link to the second source is stored by the caller (second::set_link).
pub fn insert_from_search(name: &str, brand: &str, year: Option<i64>, gender: Option<&str>) -> Result<i64> {
    raw_db().insert(
        "INSERT INTO catalog (name, brand, year, gender, search_text) VALUES (?, ?, ?, ?, ?)",
        params![name, brand, year, gender, search_text(brand, name, None)],
    )
}

/// Whether the first source was searched for this entry not long ago (14 days) and did not have it.
pub fn missing_at_first(id: i64) -> Result<bool> {
    raw_db().exists("SELECT 1 FROM first_missing WHERE id = ? AND checked_at > datetime('now', '-14 days')", [id])
}

/// Remember that the first source was searched for this entry and does not have it.
pub fn mark_missing_at_first(id: i64) -> Result<()> {
    raw_db().run("INSERT OR REPLACE INTO first_missing (id, checked_at) VALUES (?, datetime('now'))", [id]).map(drop)
}

/// A house as the first source has it: its name there and its part of a page address
/// ("Maison Tahité", "maison-tahite").
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct House {
    pub name: String,
    pub slug: String,
}

/// A house as the first source has it, taken from the perfumes of that house the catalog
/// holds. The same spelling first; otherwise the same house written longer or shorter
/// (names::same_brand), unless `exact`. `None` when the catalog holds none of its perfumes.
pub fn house_at_first(brand: &str, exact: bool) -> Result<Option<House>> {
    struct Seen<'a> {
        name: &'a str,
        exact: bool,
        n: usize,
    }
    let key = normalize_text(brand);
    let words = house_words(&key);
    if words.is_empty() {
        return Ok(None);
    }
    let sql = format!("SELECT brand, path FROM catalog WHERE path IS NOT NULL AND ({}) LIMIT 4000", any_like("search_text", words.len()));
    let rows: Vec<(String, String)> =
        raw_db().all(&sql, rusqlite::params_from_iter(words.iter().map(|word| format!("% {word} %"))), |row| Ok((row.get(0)?, row.get(1)?)))?;
    // A house is written one way in all its rows: each spelling is judged once. `Some(true)`
    // for the very spelling asked for, `Some(false)` for the same house written otherwise
    let mut judged: HashMap<&str, Option<bool>> = HashMap::new();
    let mut count: IndexMap<&str, Seen<'_>> = IndexMap::new();
    for (written, path) in &rows {
        let same = *judged.entry(written).or_insert_with(|| {
            let normalized = normalize_text(written);
            if normalized == key {
                Some(true)
            } else if !exact && same_brand_normalized(&normalized, &key) {
                Some(false)
            } else {
                None
            }
        });
        let Some(same) = same else { continue };
        let slug = path.split('/').next().unwrap_or_default();
        count.entry(slug).or_insert(Seen { name: written, exact: same, n: 0 }).n += 1;
    }
    // The very spelling before another, then the one with the most perfumes; of equals, the one met first
    let mut best: Option<(&str, &Seen<'_>)> = None;
    for (slug, seen) in &count {
        if best.is_none_or(|(_, best)| (seen.exact, seen.n) > (best.exact, best.n)) {
            best = Some((slug, seen));
        }
    }
    Ok(best.map(|(slug, seen)| House { name: seen.name.to_owned(), slug: slug.to_owned() }))
}

/// [`upsert_item`] for a whole listing, all of it or none. The entries, in the listing's order.
pub fn upsert_items(items: &[ListingItem]) -> Result<Vec<CatalogRow>> {
    let ids = raw_db().transaction(|| items.iter().map(upsert_item).collect::<Result<Vec<i64>>>())?;
    get_by_ids(&ids)
}

/// The entry with this id.
pub fn get_by_id(id: i64) -> Result<Option<CatalogRow>> {
    static SQL: LazyLock<String> = LazyLock::new(|| format!("SELECT {ROW} FROM catalog WHERE id = ?"));
    raw_db().get(&SQL, [id], catalog_row)
}

/// How many entries the catalog has.
pub fn count() -> Result<i64> {
    Ok(raw_db().get("SELECT COUNT(*) FROM catalog", [], |row| row.get(0))?.unwrap_or(0))
}

/// How many rows [`candidates`] gives where the TypeScript did not say.
pub const CANDIDATES: usize = 300;

/// Candidate rows for free text: trigram overlap first, prefix fallback for 1-2 letter words.
pub fn candidates(query: &str, limit: usize) -> Result<Vec<CatalogRow>> {
    static BY_TRIGRAMS: LazyLock<String> = LazyLock::new(|| {
        format!("SELECT {ROW_OF_C} FROM catalog_fts f JOIN catalog c ON c.id = f.rowid WHERE catalog_fts MATCH ? ORDER BY bm25(catalog_fts) LIMIT ?")
    });
    static BY_START: LazyLock<String> = LazyLock::new(|| format!("SELECT {ROW} FROM catalog WHERE search_text LIKE ? ORDER BY votes DESC LIMIT ?"));
    let db = raw_db();
    let normalized = normalize_text(query);
    // Both spellings of a number word: the index holds "one", the matcher compares "1"
    let mut tokens: Vec<&str> = Vec::new();
    for token in tokens_of(&normalized).chain(normalized.split(' ')) {
        if !token.is_empty() && Word::of(token).weight() > 0.0 && !tokens.contains(&token) {
            tokens.push(token);
        }
    }
    // The trigrams of the longest words first, 40 at the most
    let mut longest_first = tokens.clone();
    longest_first.sort_by_key(|token| std::cmp::Reverse(token.len()));
    let mut grams: Vec<&str> = Vec::with_capacity(40);
    for token in longest_first {
        for start in 0..token.len().saturating_sub(2) {
            if grams.len() >= 40 {
                break;
            }
            let gram = &token[start..start + 3];
            if !grams.contains(&gram) {
                grams.push(gram);
            }
        }
    }
    let limit_rows = i64::try_from(limit).unwrap_or(i64::MAX);
    let mut rows = Vec::new();
    if !grams.is_empty() {
        let mut expression = String::with_capacity(grams.len() * 9);
        for gram in grams {
            if !expression.is_empty() {
                expression.push_str(" OR ");
            }
            expression.push('"');
            expression.push_str(gram);
            expression.push('"');
        }
        rows = db.all(&BY_TRIGRAMS, params![expression, limit_rows], catalog_row)?;
    }
    let mut short = tokens.iter().filter(|token| token.len() < 3).peekable();
    if short.peek().is_some() && rows.len() < limit {
        let mut found: std::collections::HashSet<i64> = rows.iter().map(|row| row.id).collect();
        for token in short {
            for row in db.all(&BY_START, params![format!("% {token}%"), limit_rows], catalog_row)? {
                if found.insert(row.id) {
                    rows.push(row);
                }
            }
        }
    }
    Ok(rows)
}

/// Whether a live lookup for this text ran recently (results kept 7 days, empty ones 1 day).
pub fn recently_queried(query: &str) -> Result<bool> {
    raw_db().exists(
        "SELECT 1 FROM live_queries WHERE query = ?
         AND fetched_at > datetime('now', CASE WHEN result_count > 0 THEN '-7 days' ELSE '-1 day' END)",
        [normalize_text(query)],
    )
}

/// Remember that a live lookup for this text ran now, and how many perfumes it found.
pub fn mark_queried(query: &str, result_count: i64) -> Result<()> {
    raw_db()
        .run(
            "INSERT INTO live_queries (query, result_count, fetched_at) VALUES (?, ?, datetime('now'))
             ON CONFLICT(query) DO UPDATE SET result_count = excluded.result_count, fetched_at = excluded.fetched_at",
            params![normalize_text(query), result_count],
        )
        .map(drop)
}

/// A perfume a page calls similar to another: its entry, and how similar where the page says.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Similar {
    pub id: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub similarity: Option<f64>,
}

/// Store the similar perfumes of a detail page.
pub fn set_similar(id: i64, similar: &[Similar]) -> Result<()> {
    raw_db().run("UPDATE catalog SET similar = ? WHERE id = ?", params![js::json(similar), id]).map(drop)
}

/// The similar perfumes stored for an entry; `None` when none were stored yet.
pub fn get_similar(id: i64) -> Result<Option<Vec<Similar>>> {
    let stored: Option<Option<String>> = raw_db().get("SELECT similar FROM catalog WHERE id = ?", [id], |row| row.get(0))?;
    match stored.flatten().filter(|json| !json.is_empty()) {
        Some(json) => serde_json::from_str(&json).map(Some).map_err(|err| unreadable("catalog.similar", &err)),
        None => Ok(None),
    }
}

/// A stored list of entries (a ranking, a house's page), and how old it is.
#[derive(Debug, Clone, PartialEq)]
pub struct StoredList {
    pub ids: Vec<i64>,
    pub age_seconds: f64,
}

/// The list stored under `key`.
pub fn get_list(key: &str) -> Result<Option<StoredList>> {
    let stored: Option<(String, Option<f64>)> =
        raw_db().get("SELECT ids, (julianday('now') - julianday(fetched_at)) * 86400 AS age FROM list_cache WHERE key = ?", [key], |row| {
            Ok((row.get(0)?, row.get(1)?))
        })?;
    let Some((ids, age)) = stored else { return Ok(None) };
    let ids = serde_json::from_str(&ids).map_err(|err| unreadable("list_cache.ids", &err))?;
    Ok(Some(StoredList { ids, age_seconds: age.unwrap_or(f64::NAN) }))
}

/// Store a list under `key`, as read now.
pub fn set_list(key: &str, ids: &[i64]) -> Result<()> {
    raw_db()
        .run(
            "INSERT INTO list_cache (key, ids, fetched_at) VALUES (?, ?, datetime('now'))
             ON CONFLICT(key) DO UPDATE SET ids = excluded.ids, fetched_at = excluded.fetched_at",
            params![key, js::json(ids)],
        )
        .map(drop)
}

/// A stored image: its bytes and what kind of image they are ("image/webp").
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredImage {
    /// `type` in the table and in the TypeScript
    pub content_type: String,
    pub data: Vec<u8>,
}

/// The final (background removed) image of an entry at a width.
pub fn get_image(id: i64, width: u32) -> Result<Option<StoredImage>> {
    raw_db().get("SELECT type, data FROM image_cache_v4 WHERE id = ? AND width = ?", params![id, width], |row| {
        Ok(StoredImage { content_type: row.get(0)?, data: row.get(1)? })
    })
}

/// Store the final image of an entry at a width.
pub fn set_image(id: i64, width: u32, content_type: &str, data: &[u8]) -> Result<()> {
    raw_db().run("INSERT OR REPLACE INTO image_cache_v4 (id, width, type, data) VALUES (?, ?, ?, ?)", params![id, width, content_type, data]).map(drop)
}

/// Whether the final (background removed) image is stored.
pub fn has_final_image(id: i64, width: u32) -> Result<bool> {
    raw_db().exists("SELECT 1 FROM image_cache_v4 WHERE id = ? AND width = ?", params![id, width])
}

/// The photo as it came (background not removed), at a width: shown until the final image is made.
pub fn get_plain_image(id: i64, width: u32) -> Result<Option<Vec<u8>>> {
    raw_db().get("SELECT data FROM image_plain WHERE id = ? AND width = ?", params![id, width], |row| row.get(0))
}

/// Store the photo as it came, at a width.
pub fn set_plain_image(id: i64, width: u32, data: &[u8]) -> Result<()> {
    raw_db().run("INSERT OR REPLACE INTO image_plain (id, width, data) VALUES (?, ?, ?)", params![id, width, data]).map(drop)
}

/// Queue an image job; a higher priority wins when it is already queued. A job that gave
/// up after 3 failures gets another 3 tries when it is asked for again an hour after it
/// gave up, so a passing problem (the photo host was down) never leaves an image pending
/// for good. While it waits out that hour its time stamp (when it gave up) is kept,
/// however often the image is asked for.
pub fn enqueue_image_job(id: i64, priority: i64) -> Result<()> {
    raw_db()
        .run(
            "INSERT INTO image_jobs (id, priority) VALUES (?, ?)
             ON CONFLICT(id) DO UPDATE SET
               attempts = CASE WHEN attempts >= 3 AND added_at < datetime('now', '-1 hour') THEN 0 ELSE attempts END,
               added_at = CASE
                 WHEN attempts >= 3 AND added_at >= datetime('now', '-1 hour') THEN added_at
                 WHEN attempts >= 3 OR excluded.priority >= priority THEN datetime('now')
                 ELSE added_at END,
               priority = MAX(priority, excluded.priority)",
            [id, priority],
        )
        .map(drop)
}

/// Next job: highest priority first, then the most recently requested (what someone
/// is looking at right now); jobs that failed 3 times are skipped.
pub fn next_image_job() -> Result<Option<i64>> {
    raw_db().get("SELECT id FROM image_jobs WHERE attempts < 3 ORDER BY priority DESC, added_at DESC, rowid DESC LIMIT 1", [], |row| row.get(0))
}

/// Whether a job for this entry's image is queued (waiting, or given up).
pub fn image_job_queued(id: i64) -> Result<bool> {
    raw_db().exists("SELECT 1 FROM image_jobs WHERE id = ?", [id])
}

/// The job is done: take it off the queue.
pub fn finish_image_job(id: i64) -> Result<()> {
    raw_db().run("DELETE FROM image_jobs WHERE id = ?", [id]).map(drop)
}

/// Count a failed try. On the third the job gives up, and its time stamp becomes "gave up
/// at". With `give_up` it gives up at once (trying again right away would change nothing).
pub fn fail_image_job(id: i64, give_up: bool) -> Result<()> {
    raw_db()
        .run(
            "UPDATE image_jobs SET attempts = CASE WHEN ? THEN MAX(attempts + 1, 3) ELSE attempts + 1 END,
               added_at = CASE WHEN ? OR attempts + 1 >= 3 THEN datetime('now') ELSE added_at END
             WHERE id = ?",
            params![give_up, give_up, id],
        )
        .map(drop)
}

/// How many jobs wait to be done (those that gave up do not).
pub fn image_queue_length() -> Result<i64> {
    Ok(raw_db().get("SELECT COUNT(*) FROM image_jobs WHERE attempts < 3", [], |row| row.get(0))?.unwrap_or(0))
}

/// The entries whose final image is stored at this width.
pub fn final_image_ids(width: u32) -> Result<Vec<i64>> {
    raw_db().all("SELECT id FROM image_cache_v4 WHERE width = ?", [width], |row| row.get(0))
}

/// Drop an entry's final images, at every width, and what is known of them.
pub fn delete_final_images(id: i64) -> Result<()> {
    let db = raw_db();
    db.transaction(|| {
        db.run("DELETE FROM image_cache_v4 WHERE id = ?", [id])?;
        db.run("DELETE FROM image_meta WHERE id = ?", [id])?;
        Ok(())
    })
}

/// The box of the bottle in its cut-out.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ImageBounds {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

/// Record what a cut-out made now shows: its box, the model that made it, which photo it
/// was made from and its proportions. Without a model, the one recorded before stays.
pub fn set_image_meta(id: i64, bounds: Option<&ImageBounds>, model: Option<&str>, source: Option<&str>, aspect: Option<f64>) -> Result<()> {
    raw_db()
        .run(
            "INSERT INTO image_meta (id, bounds, rendered_at, model, source, aspect) VALUES (?, ?, datetime('now'), ?, ?, ?)
             ON CONFLICT(id) DO UPDATE SET bounds = excluded.bounds,
               rendered_at = CASE WHEN datetime(image_meta.rendered_at) >= excluded.rendered_at
                                  THEN datetime(image_meta.rendered_at, '+1 second') ELSE excluded.rendered_at END,
               model = COALESCE(excluded.model, model), source = excluded.source, aspect = excluded.aspect",
            params![id, bounds.map(js::json), model, source, aspect],
        )
        .map(drop)
}

/// Record a cut-out's proportions (width / height of the bottle's box).
pub fn set_image_aspect(id: i64, aspect: f64) -> Result<()> {
    raw_db().run("UPDATE image_meta SET aspect = ? WHERE id = ?", params![aspect, id]).map(drop)
}

/// Cut-outs with a known box whose proportions were not recorded yet.
pub fn images_without_aspect() -> Result<Vec<i64>> {
    raw_db().all("SELECT id FROM image_meta WHERE aspect IS NULL AND bounds IS NOT NULL", [], |row| row.get(0))
}

/// Bounds only (backfill): keeps rendered_at and model.
pub fn set_image_bounds(id: i64, bounds: Option<&ImageBounds>, rendered_at: &str) -> Result<()> {
    raw_db()
        .run(
            "INSERT INTO image_meta (id, bounds, rendered_at) VALUES (?, ?, ?)
             ON CONFLICT(id) DO UPDATE SET bounds = excluded.bounds",
            params![id, bounds.map(js::json), rendered_at],
        )
        .map(drop)
}

/// What is known of an entry's cut-out.
#[derive(Debug, Clone, PartialEq)]
pub struct ImageMeta {
    pub bounds: Option<ImageBounds>,
    pub rendered_at: String,
    pub model: Option<String>,
    /// Which photo it was made from: "second" for the second source's
    pub source: Option<String>,
    pub aspect: Option<f64>,
    /// Where a cut-out put in by hand came from; `None` for the pipeline's own
    pub pinned: Option<String>,
}

/// Parse a stored `image_meta.bounds` JSON column.
pub(crate) fn parse_image_bounds(bounds: Option<&str>) -> Result<Option<ImageBounds>> {
    match bounds.filter(|json| !json.is_empty()) {
        Some(json) => Ok(Some(serde_json::from_str(json).map_err(|err| unreadable("image_meta.bounds", &err))?)),
        None => Ok(None),
    }
}

/// What is known of an entry's cut-out; `None` when it has none.
pub fn get_image_meta(id: i64) -> Result<Option<ImageMeta>> {
    let stored = raw_db().get("SELECT bounds, rendered_at, model, source, aspect, pinned FROM image_meta WHERE id = ?", [id], |row| {
        let bounds: Option<String> = row.get(0)?;
        Ok((bounds, ImageMeta { bounds: None, rendered_at: row.get(1)?, model: row.get(2)?, source: row.get(3)?, aspect: real(row, 4)?, pinned: row.get(5)? }))
    })?;
    let Some((bounds, meta)) = stored else { return Ok(None) };
    let bounds = parse_image_bounds(bounds.as_deref())?;
    Ok(Some(ImageMeta { bounds, ..meta }))
}

/// Mark a stored cut-out as put in by hand (`origin` says where it came from), or with `None`
/// as the pipeline's own again. The pipeline leaves a pinned cut-out alone.
pub fn set_image_pinned(id: i64, origin: Option<&str>) -> Result<()> {
    raw_db().run("UPDATE image_meta SET pinned = ? WHERE id = ?", params![origin, id]).map(drop)
}

/// A pinned cut-out: its perfume and where it came from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PinnedImage {
    pub id: i64,
    pub brand: String,
    pub name: String,
    pub pinned: String,
    pub rendered_at: String,
}

/// Every pinned cut-out: its perfume and where it came from.
pub fn pinned_images() -> Result<Vec<PinnedImage>> {
    raw_db().all(
        "SELECT m.id, c.brand, c.name, m.pinned, m.rendered_at
         FROM image_meta m JOIN catalog c ON c.id = m.id WHERE m.pinned IS NOT NULL ORDER BY m.id",
        [],
        |row| Ok(PinnedImage { id: row.get(0)?, brand: row.get(1)?, name: row.get(2)?, pinned: row.get(3)?, rendered_at: row.get(4)? }),
    )
}

/// Whether the first source's note levels for this perfume are only estimated.
pub fn notes_estimated(id: i64) -> Result<bool> {
    Ok(raw_db().get("SELECT notes_estimated FROM catalog WHERE id = ?", [id], |row| whole(row, 0))?.flatten() == Some(1))
}

/// Record whether the first source's note levels for this perfume are only estimated.
pub fn set_notes_estimated(id: i64, estimated: bool) -> Result<()> {
    raw_db().run("UPDATE catalog SET notes_estimated = ? WHERE id = ?", params![estimated, id]).map(drop)
}

/// Record the barcode the first source gives for a perfume.
pub fn set_barcode(id: i64, barcode: &str) -> Result<()> {
    raw_db().run("UPDATE catalog SET barcode = ? WHERE id = ?", params![barcode, id]).map(drop)
}

/// Queue cut-outs for the most popular perfumes that have none yet, at a priority below
/// everything requested. Returns how many were queued.
pub fn enqueue_unrendered(limit: usize, priority: i64) -> Result<usize> {
    raw_db().run(
        "INSERT OR IGNORE INTO image_jobs (id, priority)
         SELECT c.id, ? FROM catalog c
         WHERE c.image IS NOT NULL
           AND NOT EXISTS (SELECT 1 FROM image_cache_v4 i WHERE i.id = c.id AND i.width = 240)
           AND NOT EXISTS (SELECT 1 FROM image_jobs j WHERE j.id = c.id)
         ORDER BY c.votes DESC, c.id LIMIT ?",
        params![priority, i64::try_from(limit).unwrap_or(i64::MAX)],
    )
}

/// Run a one-time data migration (remembered in the migrations table). Whether it ran now.
pub fn run_once(name: &str, work: impl FnOnce() -> Result<()>) -> Result<bool> {
    let db = raw_db();
    if db.exists("SELECT 1 FROM migrations WHERE name = ?", [name])? {
        return Ok(false);
    }
    db.transaction(|| {
        work()?;
        db.run("INSERT INTO migrations (name) VALUES (?)", [name])?;
        Ok(())
    })?;
    Ok(true)
}

/// Whether an error says that the database cannot be written just now: another connection
/// holds it (a backup, a repair script). That is no failure of what was being stored, and
/// the next write would only wait on the same lock again, for seconds.
pub fn database_busy(err: &Error) -> bool {
    err.is_database_busy()
}

/// The entries with a final image at this width of which nothing else is recorded.
pub fn final_image_ids_without_meta(width: u32) -> Result<Vec<i64>> {
    raw_db().all("SELECT i.id FROM image_cache_v4 i LEFT JOIN image_meta m ON m.id = i.id WHERE i.width = ? AND m.id IS NULL", [width], |row| row.get(0))
}

/// The entries with these ids, in their order; an id the catalog does not have is left out.
pub fn get_by_ids(ids: &[i64]) -> Result<Vec<CatalogRow>> {
    match ids {
        [] => Ok(Vec::new()),
        &[id] => Ok(get_by_id(id)?.into_iter().collect()),
        _ => {
            let mut found = std::collections::HashMap::with_capacity(ids.len());
            let json = js::json(ids);
            let fetched = raw_db().all(&format!("SELECT {ROW_OF_C} FROM catalog c WHERE c.id IN (SELECT value FROM json_each(?))"), [json], catalog_row)?;
            for row in fetched {
                found.insert(row.id, row);
            }
            let mut rows = Vec::with_capacity(ids.len());
            for &id in ids {
                if let Some(row) = found.get(&id) {
                    rows.push(row.clone());
                }
            }
            Ok(rows)
        }
    }
}

/// When the stored final image was rendered (its 240 px row).
pub fn image_rendered_at(id: i64) -> Result<Option<String>> {
    raw_db().get("SELECT fetched_at FROM image_cache_v4 WHERE id = ? AND width = 240", [id], |row| row.get(0))
}

#[cfg(test)]
#[path = "catalog_test.rs"]
mod tests;
