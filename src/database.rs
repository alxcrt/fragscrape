//! The SQLite database: one connection, used from the service's one thread.
//!
//! The file keeps the shape it has always had, so a database written by an earlier release
//! opens as it is (and that release still opens one written by this). What changed is how it
//! is used: write-ahead logging (readers such as a backup or the `pin` tool no longer block
//! the service, and a write is one sync instead of three), and every statement is compiled
//! once and kept.

use std::borrow::Cow;
use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::path::Path;
use std::rc::Rc;

use rusqlite::{Connection, OptionalExtension, Params, Row};

use crate::errors::{Error, ErrorKind, Result};
use crate::types::{Gender, NotePyramid, Perfume, ProductionStatus, SimilarFragrance};
use crate::{clock, logger};

/// The open database.
pub struct Db {
    conn: Connection,
    /// How many [`Db::transaction`]s are open, one inside the other
    depth: Cell<u32>,
}

/// A transaction whose work has not come to an end yet. Dropped before it is [`done`]
/// (the work panicked), it undoes the transaction and gives its place back.
///
/// [`done`]: Unfinished::done
struct Unfinished<'a> {
    db: &'a Db,
    depth: u32,
    rollback: &'a str,
    armed: bool,
}

impl Unfinished<'_> {
    /// The work came to an end, well or badly: what becomes of the transaction is the caller's to say.
    fn done(mut self) {
        self.armed = false;
        self.db.depth.set(self.depth);
    }
}

impl Drop for Unfinished<'_> {
    fn drop(&mut self) {
        if self.armed {
            self.db.depth.set(self.depth);
            drop(self.db.conn.execute_batch(self.rollback));
        }
    }
}

thread_local! {
    static CURRENT: RefCell<Option<Rc<Db>>> = const { RefCell::new(None) };
}

#[cfg(test)]
thread_local! {
    /// What a test makes statements fail with ([`fail_when`])
    static FAIL: RefCell<Option<Rc<dyn Fn(&str) -> Option<Error>>>> = const { RefCell::new(None) };
}

/// From now on, on this thread, every statement is first shown to `fails` (its SQL text):
/// when that gives an error, the statement is not run and fails with it. For a test of
/// what happens when the database cannot be written or read at one particular moment
/// ("the next UPDATE of market_offers finds the database locked"), which a real lock from
/// a second connection cannot aim that finely.
#[cfg(test)]
pub fn fail_when(fails: impl Fn(&str) -> Option<Error> + 'static) {
    FAIL.set(Some(Rc::new(fails)));
}

/// Statements run again as they are.
#[cfg(test)]
pub fn fail_never() {
    FAIL.set(None);
}

/// The failure of a statement that found the database locked by another connection.
#[cfg(test)]
pub fn busy() -> Error {
    Error::of(ErrorKind::DatabaseBusy, "database is locked")
}

/// How long a statement waits for another connection's lock before it fails as busy (ms).
const BUSY_TIMEOUT_MS: u32 = 5000;

impl Db {
    /// The failure a test has ordered for this statement ([`fail_when`]), if any.
    #[cfg(test)]
    fn trip(sql: &str) -> Result<()> {
        match FAIL.with_borrow(Clone::clone) {
            Some(fails) => fails(sql).map_or(Ok(()), Err),
            None => Ok(()),
        }
    }

    #[cfg(not(test))]
    #[inline(always)]
    #[allow(clippy::unnecessary_wraps)]
    const fn trip(_sql: &str) -> Result<()> {
        Ok(())
    }

    fn configure(conn: Connection, in_memory: bool) -> Result<Self> {
        conn.busy_timeout(std::time::Duration::from_millis(u64::from(BUSY_TIMEOUT_MS)))?;
        conn.set_prepared_statement_cache_capacity(512);
        if !in_memory {
            // Kept in the file from here on. An earlier release opens such a file as well.
            conn.pragma_update(None, "journal_mode", "WAL")?;
            // With the log, a sync per checkpoint keeps the file whole; the last writes
            // before a power cut may be lost, never a part of one
            conn.pragma_update(None, "synchronous", "NORMAL")?;
            // Larger page cache (32 MB), memory-mapped reads (128 MB) and bounded WAL size (64 MB)
            conn.pragma_update(None, "cache_size", -32_000)?;
            conn.pragma_update(None, "mmap_size", 134_217_728_i64)?;
            conn.pragma_update(None, "journal_size_limit", 67_108_864_i64)?;
        }
        conn.pragma_update(None, "foreign_keys", "ON")?;
        conn.pragma_update(None, "temp_store", "MEMORY")?;
        Ok(Self { conn, depth: Cell::new(0) })
    }

    /// The connection itself, for what the methods here do not cover.
    pub const fn conn(&self) -> &Connection {
        &self.conn
    }

    /// Run statements that return nothing (`db.exec`).
    pub fn exec(&self, sql: &str) -> Result<()> {
        Self::trip(sql)?;
        Ok(self.conn.execute_batch(sql)?)
    }

    /// Run one statement; the number of rows it changed (`stmt.run(...).changes`).
    pub fn run(&self, sql: &str, params: impl Params) -> Result<usize> {
        Self::trip(sql)?;
        Ok(self.conn.prepare_cached(sql)?.execute(params)?)
    }

    /// Run an INSERT; the id of the row it made (`stmt.run(...).lastInsertRowid`).
    pub fn insert(&self, sql: &str, params: impl Params) -> Result<i64> {
        Self::trip(sql)?;
        self.conn.prepare_cached(sql)?.execute(params)?;
        Ok(self.conn.last_insert_rowid())
    }

    /// The first row of a query, read by `read`; `None` when there is none (`stmt.get`).
    pub fn get<T>(&self, sql: &str, params: impl Params, read: impl FnOnce(&Row<'_>) -> rusqlite::Result<T>) -> Result<Option<T>> {
        Self::trip(sql)?;
        Ok(self.conn.prepare_cached(sql)?.query_row(params, read).optional()?)
    }

    /// Every row of a query, each read by `read` (`stmt.all`).
    pub fn all<T>(&self, sql: &str, params: impl Params, read: impl FnMut(&Row<'_>) -> rusqlite::Result<T>) -> Result<Vec<T>> {
        Self::trip(sql)?;
        let mut statement = self.conn.prepare_cached(sql)?;
        let rows = statement.query_map(params, read)?;
        Ok(rows.collect::<rusqlite::Result<Vec<T>>>()?)
    }

    /// Whether a query has any row (`!!stmt.get(...)`).
    pub fn exists(&self, sql: &str, params: impl Params) -> Result<bool> {
        Self::trip(sql)?;
        Ok(self.conn.prepare_cached(sql)?.exists(params)?)
    }

    /// Do `work` as one transaction: all of it is kept, or, when it fails, none. Inside
    /// another transaction it is a part of that one, undone alone when it fails.
    ///
    /// The outermost one takes the right to write when it begins (`BEGIN IMMEDIATE`), and
    /// waits for it as long as the busy timeout says. One that began by reading could not
    /// wait when it came to write: had another connection written in between (the pin
    /// command beside the running service), its first write would fail as busy at once.
    ///
    /// Work that panics is undone as work that fails is: nothing of it stays open behind
    /// the panic, and what is stored afterwards is kept.
    pub fn transaction<T>(&self, work: impl FnOnce() -> Result<T>) -> Result<T> {
        let depth = self.depth.get();
        let (begin, commit, rollback): (Cow<'static, str>, Cow<'static, str>, Cow<'static, str>) = if depth == 0 {
            (Cow::Borrowed("BEGIN IMMEDIATE"), Cow::Borrowed("COMMIT"), Cow::Borrowed("ROLLBACK"))
        } else {
            (
                Cow::Owned(format!("SAVEPOINT nested_{depth}")),
                Cow::Owned(format!("RELEASE nested_{depth}")),
                Cow::Owned(format!("ROLLBACK TO nested_{depth}; RELEASE nested_{depth}")),
            )
        };
        self.conn.execute_batch(&begin)?;
        self.depth.set(depth + 1);
        let unfinished = Unfinished { db: self, depth, rollback: &rollback, armed: true };
        let outcome = work();
        unfinished.done();
        match outcome {
            Ok(value) => match self.conn.execute_batch(&commit) {
                Ok(()) => Ok(value),
                Err(err) => {
                    // Not kept (the database is locked, say): nothing of it must stay open
                    drop(self.conn.execute_batch(&rollback));
                    Err(err.into())
                }
            },
            Err(err) => {
                drop(self.conn.execute_batch(&rollback));
                Err(err)
            }
        }
    }

    /// Every column name of `table`, read once so migrations do not query `pragma_table_info` per column.
    pub fn table_columns(&self, table: &str) -> Result<HashSet<String>> {
        let names = self.all("SELECT name FROM pragma_table_info(?1)", [table], |row| row.get::<_, String>(0))?;
        Ok(names.into_iter().collect())
    }

    /// Whether `table` has a column of that name.
    pub fn has_column(&self, table: &str, column: &str) -> Result<bool> {
        self.exists("SELECT 1 FROM pragma_table_info(?1) WHERE name = ?2", (table, column))
    }

    /// Add a column to a table that was made before the column was thought of. Nothing
    /// when it is there. `declaration` is the column's type and constraints.
    pub fn add_column(&self, table: &str, column: &str, declaration: &str) -> Result<()> {
        if self.has_column(table, column)? {
            return Ok(());
        }
        self.exec(&format!("ALTER TABLE {table} ADD COLUMN {column} {declaration}"))
    }

    /// Add several columns to one table, checking `pragma_table_info` only once.
    pub fn add_columns(&self, table: &str, columns: &[(&str, &str)]) -> Result<()> {
        let existing = self.table_columns(table)?;
        for &(column, declaration) in columns {
            if !existing.contains(column) {
                self.exec(&format!("ALTER TABLE {table} ADD COLUMN {column} {declaration}"))?;
            }
        }
        Ok(())
    }
}

/// Open the database file (its folder is made if need be), bring its tables up to date,
/// and make it this thread's database.
pub fn initialize(path: &str) -> Result<Rc<Db>> {
    let open = || -> Result<Db> {
        if let Some(directory) = Path::new(path).parent().filter(|directory| !directory.as_os_str().is_empty()) {
            std::fs::create_dir_all(directory)?;
        }
        let db = Db::configure(Connection::open(path)?, false)?;
        create_tables(&db)?;
        Ok(db)
    };
    match open() {
        Ok(db) => {
            logger::info("Database initialized successfully");
            Ok(install(db))
        }
        Err(err) => {
            logger::error(format!("Failed to initialize database: {err}"));
            Err(err)
        }
    }
}

/// A database in memory, with the same tables, as this thread's database: for tests.
pub fn initialize_in_memory() -> Rc<Db> {
    let db = Db::configure(Connection::open_in_memory().expect("an in-memory database opens"), true).expect("an in-memory database is set up");
    create_tables(&db).expect("the tables are made");
    install(db)
}

fn install(db: Db) -> Rc<Db> {
    let db = Rc::new(db);
    CURRENT.set(Some(db.clone()));
    db
}

/// This thread's database.
///
/// # Panics
/// Before [`initialize`]: nothing asks for the database before the service has opened it.
pub fn db() -> Rc<Db> {
    CURRENT.with_borrow(Clone::clone).expect("Database not initialized")
}

/// Whether the database answers.
pub fn health_check() -> bool {
    CURRENT.with_borrow(|current| current.as_ref().is_some_and(|db| db.conn.query_row("SELECT 1", [], |_| Ok(())).is_ok()))
}

/// Close this thread's database: the write-ahead log is folded back into the file.
pub fn close() {
    CURRENT.with_borrow(|current| {
        if let Some(db) = current.as_ref() {
            let _ = db.conn.execute_batch("PRAGMA optimize");
        }
    });
    CURRENT.set(None);
}

fn create_tables(db: &Db) -> Result<()> {
    db.exec(
        "CREATE TABLE IF NOT EXISTS perfumes (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            brand TEXT NOT NULL,
            name TEXT NOT NULL,
            year INTEGER,
            url TEXT UNIQUE NOT NULL,
            image_url TEXT,
            concentration TEXT,
            gender TEXT,
            description TEXT,
            notes_top TEXT,
            notes_heart TEXT,
            notes_base TEXT,
            accords TEXT,
            rating REAL,
            total_ratings INTEGER,
            longevity REAL,
            longevity_rating_count INTEGER,
            sillage REAL,
            sillage_rating_count INTEGER,
            bottle REAL,
            bottle_rating_count INTEGER,
            price_value REAL,
            price_value_rating_count INTEGER,
            review_count INTEGER,
            statement_count INTEGER,
            photo_count INTEGER,
            rank INTEGER,
            rank_category TEXT,
            perfumer TEXT,
            similar_fragrances TEXT,
            scraped_at DATETIME NOT NULL,
            UNIQUE(brand, name, year)
        )",
    )?;
    // Columns added to a table that an older release made
    let existing = db.table_columns("perfumes")?;
    for (column, declaration) in [
        ("bottle", "REAL"),
        ("longevity_rating_count", "INTEGER"),
        ("sillage_rating_count", "INTEGER"),
        ("bottle_rating_count", "INTEGER"),
        ("price_value_rating_count", "INTEGER"),
        ("review_count", "INTEGER"),
        ("statement_count", "INTEGER"),
        ("photo_count", "INTEGER"),
        ("rank", "INTEGER"),
        ("rank_category", "TEXT"),
        ("perfumer", "TEXT"),
        ("production_status", "TEXT"),
    ] {
        if !existing.contains(column) {
            db.exec(&format!("ALTER TABLE perfumes ADD COLUMN {column} {declaration}"))?;
            logger::info(format!("Added {column} column to perfumes table"));
        }
    }
    // Tables of releases long gone
    db.exec("DROP TABLE IF EXISTS request_logs; DROP TABLE IF EXISTS subusers")?;
    // The age of a row is its scraped_at
    if existing.contains("cached_until") {
        match db.exec("ALTER TABLE perfumes DROP COLUMN cached_until") {
            Ok(()) => logger::info("Dropped cached_until column from perfumes table"),
            Err(err) => logger::debug(format!("Migration for perfumes.cached_until removal failed: {err}")),
        }
    }
    db.exec("CREATE INDEX IF NOT EXISTS idx_perfumes_brand ON perfumes(brand)")
}

/// A count as it is stored: nothing for none (JavaScript's `value || null`).
fn count(value: Option<i64>) -> Option<i64> {
    value.filter(|n| *n != 0)
}

/// A rating as it is stored: nothing for none.
fn amount(value: Option<f64>) -> Option<f64> {
    value.filter(|x| *x != 0.0 && !x.is_nan())
}

/// A text as it is stored: nothing for an empty one.
fn text(value: Option<&str>) -> Option<&str> {
    value.filter(|s| !s.is_empty())
}

fn names(list: Option<&Vec<String>>) -> String {
    list.map_or_else(|| "[]".to_owned(), |names| crate::js::json(names.as_slice()))
}

/// Store a perfume's details, in place of what was stored under its address or its
/// brand, name and year.
pub fn save_perfume(perfume: &Perfume) -> Result<()> {
    db().run(
        "INSERT OR REPLACE INTO perfumes (
            brand, name, year, url, image_url, concentration, gender,
            description, notes_top, notes_heart, notes_base, accords,
            rating, total_ratings, longevity, longevity_rating_count,
            sillage, sillage_rating_count, bottle, bottle_rating_count,
            price_value, price_value_rating_count, review_count, statement_count,
            photo_count, rank, rank_category, perfumer, production_status,
            similar_fragrances, scraped_at
        ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        rusqlite::params![
            perfume.brand,
            perfume.name,
            count(perfume.year),
            perfume.url,
            text(perfume.image_url.as_deref()),
            text(perfume.concentration.as_deref()),
            perfume.gender.map(Gender::as_str),
            text(perfume.description.as_deref()),
            names(perfume.notes.as_ref().map(|notes| &notes.top)),
            names(perfume.notes.as_ref().map(|notes| &notes.heart)),
            names(perfume.notes.as_ref().map(|notes| &notes.base)),
            names(perfume.accords.as_ref()),
            amount(perfume.rating),
            count(perfume.total_ratings),
            amount(perfume.longevity),
            count(perfume.longevity_rating_count),
            amount(perfume.sillage),
            count(perfume.sillage_rating_count),
            amount(perfume.bottle_rating),
            count(perfume.bottle_rating_count),
            amount(perfume.price_value),
            count(perfume.price_value_rating_count),
            count(perfume.review_count),
            count(perfume.statement_count),
            count(perfume.photo_count),
            count(perfume.rank),
            text(perfume.rank_category.as_deref()),
            text(perfume.perfumer.as_deref()),
            perfume.production_status.map(ProductionStatus::as_str),
            crate::js::json(perfume.similar_fragrances.as_deref().unwrap_or_default()),
            clock::iso(perfume.scraped_at),
        ],
    )?;
    Ok(())
}

/// A stored perfume and how old its details are.
#[derive(Debug, Clone, PartialEq)]
pub struct StoredPerfume {
    pub perfume: Perfume,
    pub age_seconds: f64,
}

const PERFUME_COLUMNS: &str = "id, brand, name, year, url, image_url, concentration, gender, description, \
    notes_top, notes_heart, notes_base, accords, rating, total_ratings, longevity, \
    longevity_rating_count, sillage, sillage_rating_count, bottle, bottle_rating_count, \
    price_value, price_value_rating_count, review_count, statement_count, photo_count, \
    rank, rank_category, perfumer, production_status, similar_fragrances, scraped_at";

/// The stored details of the perfume at `url`, however old, with their age in seconds.
pub fn get_perfume_by_url_any_age(url: &str) -> Result<Option<StoredPerfume>> {
    let db = db();
    let stored = db.get(const_format_perfume_select(), [url], |row| Ok((row_to_perfume(row)?, row.get::<_, Option<f64>>(32)?)))?;
    match stored {
        None => Ok(None),
        Some((perfume, age)) => Ok(Some(StoredPerfume { perfume: perfume?, age_seconds: age.unwrap_or(f64::NAN) })),
    }
}

fn const_format_perfume_select() -> &'static str {
    static SQL: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    SQL.get_or_init(|| format!("SELECT {PERFUME_COLUMNS}, (julianday('now') - julianday(scraped_at)) * 86400 FROM perfumes WHERE url = ?"))
}

/// The age in seconds of a stored perfume row, without loading or parsing its JSON fields.
pub fn get_perfume_age_by_url(url: &str) -> Result<Option<f64>> {
    let db = db();
    let age = db.get("SELECT (julianday('now') - julianday(scraped_at)) * 86400 FROM perfumes WHERE url = ?", [url], |row| row.get::<_, Option<f64>>(0))?;
    Ok(age.map(|age| age.unwrap_or(f64::NAN)))
}

/// Only the stored note pyramid of the perfume at `url`, without reading or parsing its other columns.
pub fn get_perfume_notes_by_url(url: &str) -> Result<Option<NotePyramid>> {
    let db = db();
    let stored = db.get("SELECT notes_top, notes_heart, notes_base FROM perfumes WHERE url = ?", [url], |row| {
        Ok((stored_names_at(row, 0, "notes_top")?, stored_names_at(row, 1, "notes_heart")?, stored_names_at(row, 2, "notes_base")?))
    })?;
    match stored {
        None => Ok(None),
        Some((top, heart, base)) => Ok(Some(NotePyramid { top: top?, heart: heart?, base: base? })),
    }
}

/// Parse one stored list of names (`notes_top`, `notes_heart`, `notes_base`, `accords`).
pub(crate) fn parse_stored_names(stored: Option<&str>, column: &str) -> Result<Vec<String>> {
    match stored.filter(|s| !s.is_empty()) {
        None | Some("[]") => Ok(Vec::new()),
        Some(json) => serde_json::from_str(json).map_err(|err| Error::of(ErrorKind::Database, format!("perfumes.{column} is not a list of names: {err}"))),
    }
}

/// A list of names as stored; `[]` for a column that was never written.
fn stored_names_at(row: &Row<'_>, index: usize, column: &str) -> rusqlite::Result<Result<Vec<String>>> {
    let stored: Option<String> = row.get(index)?;
    Ok(parse_stored_names(stored.as_deref(), column))
}

/// The perfumes a page called similar: records, or, from early releases, plain names.
fn stored_similar(json: Option<&str>) -> Result<Vec<SimilarFragrance>> {
    let Some(json) = json.filter(|s| !s.is_empty()) else { return Ok(Vec::new()) };
    let unreadable = |err: serde_json::Error| Error::of(ErrorKind::Database, format!("perfumes.similar_fragrances cannot be read: {err}"));
    // Fast path for modern records (`[ { ... } ]` or `[]`) without building serde_json::Value DOM
    let trimmed = json.trim_start();
    if let Some(rest) = trimmed.strip_prefix('[') {
        match rest.trim_start().as_bytes().first().copied() {
            Some(b']') => return Ok(Vec::new()),
            Some(b'{') => return serde_json::from_str(json).map_err(unreadable),
            _ => {}
        }
    }
    let raw: Vec<serde_json::Value> = serde_json::from_str(json).map_err(unreadable)?;
    if raw.first().is_some_and(serde_json::Value::is_string) {
        return Ok(raw
            .iter()
            .map(|name| SimilarFragrance { name: name.as_str().unwrap_or_default().to_owned(), brand: None, url: None, similarity: 0.0 })
            .collect());
    }
    raw.into_iter().map(|record| serde_json::from_value(record).map_err(unreadable)).collect()
}

fn row_to_perfume(row: &Row<'_>) -> rusqlite::Result<Result<Perfume>> {
    let top = stored_names_at(row, 9, "notes_top")?;
    let heart = stored_names_at(row, 10, "notes_heart")?;
    let base = stored_names_at(row, 11, "notes_base")?;
    let accords = stored_names_at(row, 12, "accords")?;
    let similar: Option<String> = row.get(30)?;
    let scraped_at: String = row.get(31)?;
    let text = |index: usize| -> rusqlite::Result<Option<String>> { Ok(row.get::<_, Option<String>>(index)?.filter(|s| !s.is_empty())) };
    let count = |index: usize| -> rusqlite::Result<Option<i64>> { Ok(count(row.get(index)?)) };
    let amount = |index: usize| -> rusqlite::Result<Option<f64>> { Ok(amount(row.get(index)?)) };
    let perfume = Perfume {
        id: Some(row.get::<_, i64>(0)?.to_string()),
        brand: row.get(1)?,
        name: row.get(2)?,
        year: count(3)?,
        url: row.get(4)?,
        image_url: text(5)?,
        concentration: text(6)?,
        gender: row.get::<_, Option<String>>(7)?.as_deref().and_then(Gender::named),
        description: text(8)?,
        notes: None,
        accords: None,
        rating: amount(13)?,
        total_ratings: count(14)?,
        longevity: amount(15)?,
        longevity_rating_count: count(16)?,
        sillage: amount(17)?,
        sillage_rating_count: count(18)?,
        bottle_rating: amount(19)?,
        bottle_rating_count: count(20)?,
        price_value: amount(21)?,
        price_value_rating_count: count(22)?,
        review_count: count(23)?,
        statement_count: count(24)?,
        photo_count: count(25)?,
        rank: count(26)?,
        rank_category: text(27)?,
        perfumer: text(28)?,
        production_status: row.get::<_, Option<String>>(29)?.as_deref().and_then(ProductionStatus::named),
        similar_fragrances: None,
        // A time that cannot be read is no time: the details then count as old
        scraped_at: clock::parse(&scraped_at).unwrap_or(0),
    };
    Ok((|| {
        Ok(Perfume {
            notes: Some(NotePyramid { top: top?, heart: heart?, base: base? }),
            accords: Some(accords?),
            similar_fragrances: Some(stored_similar(similar.as_deref())?),
            ..perfume
        })
    })())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn aventus() -> Perfume {
        Perfume {
            brand: "Creed".into(),
            name: "Aventus".into(),
            year: Some(2010),
            url: "https://www.parfumo.com/Perfumes/Creed/aventus".into(),
            image_url: Some("https://media.parfumo.com/perfumes/66/66dd48-aventus-creed_1200.jpg".into()),
            concentration: Some("Eau de Parfum".into()),
            gender: Some(Gender::Male),
            description: Some("A fruity chypre.".into()),
            notes: Some(NotePyramid { top: vec!["Pineapple".into(), "Bergamot".into()], heart: vec!["Birch".into()], base: vec!["Musk".into()] }),
            accords: Some(vec!["Fruity".into(), "Woody".into()]),
            rating: Some(8.4),
            total_ratings: Some(12_345),
            longevity: Some(8.0),
            longevity_rating_count: Some(900),
            sillage: Some(7.9),
            sillage_rating_count: Some(880),
            bottle_rating: Some(8.2),
            bottle_rating_count: Some(700),
            price_value: Some(5.5),
            price_value_rating_count: Some(650),
            review_count: Some(120),
            statement_count: Some(450),
            photo_count: Some(300),
            rank: Some(26),
            rank_category: Some("Men's Perfume".into()),
            perfumer: Some("Olivier Creed".into()),
            production_status: Some(ProductionStatus::InProduction),
            similar_fragrances: Some(vec![SimilarFragrance {
                name: "Club de Nuit Intense Man".into(),
                brand: Some("Armaf".into()),
                url: None,
                similarity: 0.87,
            }]),
            scraped_at: 1_796_509_694_494,
            id: None,
        }
    }

    #[test]
    fn a_stored_perfume_reads_back_as_it_was_stored() {
        initialize_in_memory();
        let perfume = aventus();
        save_perfume(&perfume).unwrap();
        let stored = get_perfume_by_url_any_age(&perfume.url).unwrap().unwrap();
        assert_eq!(stored.perfume, Perfume { id: Some("1".into()), ..perfume });
        assert!(get_perfume_by_url_any_age("https://www.parfumo.com/Perfumes/Creed/none").unwrap().is_none());
    }

    #[test]
    fn its_age_is_counted_from_when_its_page_was_read() {
        initialize_in_memory();
        let hour_ago = Perfume { scraped_at: clock::now_ms() - 3_600_000, ..aventus() };
        save_perfume(&hour_ago).unwrap();
        let age = get_perfume_by_url_any_age(&hour_ago.url).unwrap().unwrap().age_seconds;
        assert!((3599.0..3610.0).contains(&age), "{age}");
    }

    #[test]
    fn storing_again_replaces_what_was_stored() {
        initialize_in_memory();
        save_perfume(&aventus()).unwrap();
        save_perfume(&Perfume { rating: Some(8.5), ..aventus() }).unwrap();
        assert_eq!(db().get("SELECT COUNT(*) FROM perfumes", [], |row| row.get::<_, i64>(0)).unwrap(), Some(1));
        assert_eq!(get_perfume_by_url_any_age(&aventus().url).unwrap().unwrap().perfume.rating, Some(8.5));
    }

    #[test]
    fn nothing_is_stored_for_what_a_page_did_not_say() {
        initialize_in_memory();
        let bare = Perfume {
            brand: "Creed".into(),
            name: "Ghost".into(),
            url: "u".into(),
            rating: Some(0.0),
            year: Some(0),
            perfumer: Some(String::new()),
            scraped_at: 0,
            ..Perfume::default()
        };
        save_perfume(&bare).unwrap();
        let nulls: i64 =
            db().get("SELECT (rating IS NULL) + (year IS NULL) + (perfumer IS NULL) + (gender IS NULL) FROM perfumes", [], |row| row.get(0)).unwrap().unwrap();
        assert_eq!(nulls, 4);
        let stored = get_perfume_by_url_any_age("u").unwrap().unwrap().perfume;
        assert_eq!(stored.notes, Some(NotePyramid::default()));
        assert_eq!(stored.accords, Some(Vec::new()));
        assert_eq!(stored.similar_fragrances, Some(Vec::new()));
        assert_eq!((stored.rating, stored.year, stored.perfumer), (None, None, None));
    }

    #[test]
    fn similar_perfumes_stored_as_plain_names_by_early_releases_are_read() {
        assert_eq!(
            stored_similar(Some(r#"["Sauvage","Bleu de Chanel"]"#)).unwrap(),
            [
                SimilarFragrance { name: "Sauvage".into(), brand: None, url: None, similarity: 0.0 },
                SimilarFragrance { name: "Bleu de Chanel".into(), brand: None, url: None, similarity: 0.0 },
            ]
        );
        assert_eq!(stored_similar(Some(r#"[{"name":"Sauvage","brand":"Dior","similarity":0.5}]"#)).unwrap()[0].brand.as_deref(), Some("Dior"));
        assert!(stored_similar(None).unwrap().is_empty());
        assert!(stored_similar(Some("")).unwrap().is_empty());
    }

    #[test]
    fn a_table_of_an_older_release_gets_its_missing_columns_and_loses_the_dropped_one() {
        let db = Db::configure(Connection::open_in_memory().unwrap(), true).unwrap();
        db.exec("CREATE TABLE perfumes (id INTEGER PRIMARY KEY AUTOINCREMENT, brand TEXT NOT NULL, name TEXT NOT NULL, year INTEGER, url TEXT UNIQUE NOT NULL, scraped_at DATETIME NOT NULL, cached_until DATETIME); CREATE TABLE request_logs (id INTEGER)").unwrap();
        create_tables(&db).unwrap();
        assert!(db.has_column("perfumes", "production_status").unwrap());
        assert!(db.has_column("perfumes", "bottle").unwrap());
        assert!(!db.has_column("perfumes", "cached_until").unwrap());
        assert!(!db.exists("SELECT 1 FROM sqlite_master WHERE name = 'request_logs'", []).unwrap());
        // Run again: nothing to do, nothing fails
        create_tables(&db).unwrap();
    }

    #[test]
    fn a_transaction_keeps_all_or_nothing_and_a_part_of_it_fails_alone() {
        let db = initialize_in_memory();
        db.exec("CREATE TABLE t (n INTEGER)").unwrap();
        db.transaction(|| db.run("INSERT INTO t VALUES (1)", []).map(drop)).unwrap();
        let failed: Result<()> = db.transaction(|| {
            db.run("INSERT INTO t VALUES (2)", [])?;
            Err(Error::new("no"))
        });
        assert_eq!(failed.unwrap_err().to_string(), "no");
        db.transaction(|| {
            db.run("INSERT INTO t VALUES (3)", [])?;
            let part: Result<()> = db.transaction(|| {
                db.run("INSERT INTO t VALUES (4)", [])?;
                Err(Error::new("only this part"))
            });
            assert!(part.is_err());
            db.transaction(|| db.run("INSERT INTO t VALUES (5)", []).map(drop))
        })
        .unwrap();
        assert_eq!(db.all("SELECT n FROM t ORDER BY n", [], |row| row.get::<_, i64>(0)).unwrap(), [1, 3, 5]);
    }

    #[test]
    fn a_transaction_whose_work_panics_is_undone_and_leaves_nothing_open() {
        let db = initialize_in_memory();
        db.exec("CREATE TABLE t (n INTEGER)").unwrap();
        let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            db.transaction(|| {
                db.run("INSERT INTO t VALUES (1)", [])?;
                db.transaction(|| -> Result<()> {
                    db.run("INSERT INTO t VALUES (2)", [])?;
                    panic!("a fault of the code, inside a part of a transaction");
                })
            })
        }));
        assert!(panicked.is_err());
        // Nothing of it is kept, and the connection is in no transaction
        assert!(db.conn().is_autocommit());
        assert_eq!(db.depth.get(), 0);
        // What is written afterwards is kept by itself, as ever
        db.transaction(|| db.run("INSERT INTO t VALUES (3)", []).map(drop)).unwrap();
        db.run("INSERT INTO t VALUES (4)", []).unwrap();
        assert_eq!(db.all("SELECT n FROM t ORDER BY n", [], |row| row.get::<_, i64>(0)).unwrap(), [3, 4]);
    }

    #[test]
    fn the_file_is_made_with_its_folder_and_answers() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("deep/er/fragscrape.db");
        assert!(!health_check());
        let db = initialize(path.to_str().unwrap()).unwrap();
        assert!(health_check());
        assert_eq!(db.get("PRAGMA journal_mode", [], |row| row.get::<_, String>(0)).unwrap().as_deref(), Some("wal"));
        drop(db);
        close();
        assert!(!health_check());
        assert!(path.exists());
    }

    #[test]
    fn a_test_can_make_one_statement_fail_and_no_other() {
        let db = initialize_in_memory();
        db.exec("CREATE TABLE things (id INTEGER PRIMARY KEY, name TEXT)").unwrap();
        let left = std::rc::Rc::new(std::cell::Cell::new(1));
        let once = left.clone();
        fail_when(move |sql| (sql.starts_with("UPDATE things") && once.replace(0) == 1).then(busy));
        assert_eq!(db.insert("INSERT INTO things (name) VALUES ('a')", []).unwrap(), 1);
        let refused = db.run("UPDATE things SET name = 'b' WHERE id = 1", []).unwrap_err();
        assert!(refused.is_database_busy());
        assert_eq!(refused.to_string(), "database is locked");
        // It was not run, and the next one is
        assert_eq!(db.get("SELECT name FROM things", [], |row| row.get::<_, String>(0)).unwrap().as_deref(), Some("a"));
        assert_eq!(db.run("UPDATE things SET name = 'b' WHERE id = 1", []).unwrap(), 1);
        fail_when(|sql| sql.contains("FROM things").then(|| Error::new("broken")));
        assert_eq!(db.all("SELECT name FROM things", [], |row| row.get::<_, String>(0)).unwrap_err().to_string(), "broken");
        assert_eq!(db.exists("SELECT 1 FROM things", []).unwrap_err().to_string(), "broken");
        assert_eq!(db.get("SELECT 1 FROM things", [], |row| row.get::<_, i64>(0)).unwrap_err().to_string(), "broken");
        fail_never();
        assert!(db.exists("SELECT 1 FROM things", []).unwrap());
    }

    #[test]
    fn a_database_another_connection_holds_is_busy_not_broken() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("fragscrape.db");
        let db = initialize(path.to_str().unwrap()).unwrap();
        db.conn().busy_timeout(std::time::Duration::from_millis(20)).unwrap();
        let other = Connection::open(&path).unwrap();
        other.execute_batch("BEGIN IMMEDIATE").unwrap();
        let err = save_perfume(&aventus()).unwrap_err();
        assert!(err.is_database_busy(), "{err}");
        other.execute_batch("ROLLBACK").unwrap();
        save_perfume(&aventus()).unwrap();
    }

    #[test]
    fn a_transaction_whose_work_panics_is_undone_and_what_is_stored_afterwards_is_kept() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("fragscrape.db");
        let db = initialize(path.to_str().unwrap()).unwrap();
        db.exec("CREATE TABLE t (n INTEGER)").unwrap();
        // A handler panics in the middle of a transaction. Its task ends, the service goes on
        let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            db.transaction(|| -> Result<()> {
                db.run("INSERT INTO t VALUES (1)", [])?;
                panic!("a fault of the code")
            })
        }));
        assert!(panicked.is_err());
        // The next requests store something, in a transaction and without one
        db.transaction(|| db.run("INSERT INTO t VALUES (2)", []).map(drop)).unwrap();
        db.run("INSERT INTO t VALUES (3)", []).unwrap();
        // It is in the file: another connection (the pin command, the next start) reads it, and can write
        let other = Connection::open(&path).unwrap();
        other.busy_timeout(std::time::Duration::from_millis(20)).unwrap();
        let kept: Vec<i64> =
            other.prepare("SELECT n FROM t ORDER BY n").unwrap().query_map([], |row| row.get(0)).unwrap().collect::<rusqlite::Result<_>>().unwrap();
        let other_writes = other.execute("INSERT INTO t VALUES (4)", []).is_ok();
        assert_eq!((db.conn().is_autocommit(), kept, other_writes), (true, vec![2, 3], true));
    }

    #[test]
    fn a_transaction_that_reads_and_then_writes_is_kept_whatever_another_connection_does_meanwhile() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("fragscrape.db");
        let db = initialize(path.to_str().unwrap()).unwrap();
        db.exec("CREATE TABLE t (n INTEGER)").unwrap();
        let other = Connection::open(&path).unwrap();
        let began = std::time::Instant::now();
        let stored = db.transaction(|| {
            // A listing is stored: what is there is looked at first ...
            let there: i64 = db.get("SELECT COUNT(*) FROM t", [], |row| row.get(0))?.unwrap_or(0);
            // ... the pin command stores a cut-out at this moment, if it is let ...
            drop(other.execute("INSERT INTO t VALUES (100)", []));
            // ... and then the listing is written
            db.run("INSERT INTO t VALUES (?)", [there]).map(drop)
        });
        assert!(stored.is_ok(), "{stored:?} after {:?}", began.elapsed());
    }
}
