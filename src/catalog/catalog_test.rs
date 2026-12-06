use serde::Deserialize;
use serde_json::{Value, json};

use super::*;
use crate::catalog::text_cases::read;
use crate::database;
use crate::errors::Error;

#[test]
fn the_tables_are_made_once_and_making_them_again_changes_nothing() {
    let db = database::initialize_in_memory();
    init_catalog().unwrap();
    init_catalog().unwrap();
    let tables: Vec<String> = db
        .all("SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'catalog_fts_%' AND name NOT LIKE 'sqlite_%' ORDER BY name", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(
        tables,
        [
            "catalog",
            "catalog_fts",
            "exchange_rates",
            "first_missing",
            "image_cache_v4",
            "image_jobs",
            "image_meta",
            "image_plain",
            "list_cache",
            "live_queries",
            "market_offers",
            "migrations",
            "name_search",
            "perfumes",
            "price_history",
            "price_offers",
            "second_brand",
            "second_detail",
            "second_link",
            "source_counts",
            "upstream_requests",
            "upstream_state",
            "web_offers",
        ]
    );
    for (table, column) in [
        ("catalog", "similar"),
        ("catalog", "notes_estimated"),
        ("catalog", "barcode"),
        ("image_meta", "model"),
        ("image_meta", "source"),
        ("image_meta", "aspect"),
        ("image_meta", "pinned"),
        ("second_link", "photo_by_hand"),
        ("second_link", "photo_none_at"),
        ("second_link", "photo_tried_at"),
        ("second_brand", "failed"),
    ] {
        assert!(db.has_column(table, column).unwrap(), "{table}.{column}");
    }
}

#[test]
fn the_search_index_follows_the_catalog() {
    let db = database::initialize_in_memory();
    init_catalog().unwrap();
    let id = db.insert("INSERT INTO catalog (name, brand, search_text) VALUES ('Aventus', 'Creed', ' creed aventus ')", []).unwrap();
    let found = |gram: &str| db.all("SELECT rowid FROM catalog_fts WHERE catalog_fts MATCH ?", [format!("\"{gram}\"")], |row| row.get::<_, i64>(0)).unwrap();
    assert_eq!(found("ven"), [id]);
    db.run("UPDATE catalog SET search_text = ' creed silver mountain water ' WHERE id = ?", [id]).unwrap();
    assert!(found("ven").is_empty());
    assert_eq!(found("ilv"), [id]);
    db.run("DELETE FROM catalog WHERE id = ?", [id]).unwrap();
    assert!(found("ilv").is_empty());
}

#[test]
fn a_one_time_migration_runs_once_and_not_at_all_when_it_fails() {
    let db = database::initialize_in_memory();
    init_catalog().unwrap();
    let ran = || db.get("SELECT COUNT(*) FROM live_queries", [], |row| row.get::<_, i64>(0)).unwrap().unwrap();
    let work = || db.run("INSERT INTO live_queries (query, result_count) VALUES ('q' || (SELECT COUNT(*) FROM live_queries), 0)", []).map(drop);
    assert!(run_once("first", work).unwrap());
    assert!(!run_once("first", work).unwrap());
    assert_eq!(ran(), 1);
    let failed = run_once("second", || {
        work()?;
        Err(Error::new("broke off"))
    });
    assert_eq!(failed.unwrap_err().to_string(), "broke off");
    // Nothing of it was kept, and it is not remembered as done
    assert_eq!(ran(), 1);
    assert!(run_once("second", work).unwrap());
    assert_eq!(ran(), 2);
}

// --- tests/catalog/catalog.test.ts ---
//
// The Jest tests share one database, and some lean on what an earlier test stored. Each
// test here has a database of its own, and first stores what it needs of that.

/// A database with the catalog's tables: what every Jest test starts from.
fn catalog() -> Rc<Db> {
    let db = database::initialize_in_memory();
    init_catalog().unwrap();
    db
}

/// `{ ...base }`: a listing with nothing in it.
fn base() -> ListingItem {
    ListingItem::default()
}

/// `{ ...base, name, brand }`.
fn listed(name: &str, brand: &str) -> ListingItem {
    ListingItem { name: name.to_owned(), brand: brand.to_owned(), ..base() }
}

impl ListingItem {
    fn path(mut self, path: &str) -> Self {
        self.path = Some(path.to_owned());
        self
    }

    /// `{ mediaKey, image }`: a photo and the key it is found by.
    fn photo(mut self, media_key: &str, image: &str) -> Self {
        self.media_key = Some(media_key.to_owned());
        self.image = Some(image.to_owned());
        self
    }

    fn media_key(mut self, media_key: &str) -> Self {
        self.media_key = Some(media_key.to_owned());
        self
    }

    fn variant(mut self, variant: &str) -> Self {
        self.variant = Some(variant.to_owned());
        self
    }

    fn year(mut self, year: i64) -> Self {
        self.year = Some(year);
        self
    }

    fn rating(mut self, rating: f64) -> Self {
        self.rating = Some(rating);
        self
    }

    fn votes(mut self, votes: i64) -> Self {
        self.votes = Some(votes);
        self
    }
}

fn house(name: &str, slug: &str) -> Option<House> {
    Some(House { name: name.to_owned(), slug: slug.to_owned() })
}

fn entry(id: i64) -> CatalogRow {
    get_by_id(id).unwrap().unwrap()
}

// a house as the first source has it

#[test]
fn is_read_from_the_perfumes_of_that_house_the_catalog_holds_its_name_there_and_its_page_address() {
    let _db = catalog();
    upsert_item(&listed("I_Ristretto", "Maison Tahité").path("maison-tahite/i-ristretto")).unwrap();
    upsert_item(&listed("Sel_Vanille", "Maison Tahité").path("maison-tahite/sel-vanille")).unwrap();
    assert_eq!(house_at_first("Maison Tahité", false).unwrap(), house("Maison Tahité", "maison-tahite"));
    // The same house written longer, as the other source does
    assert_eq!(house_at_first("Maison Tahité – Officine Creative Profumi", false).unwrap(), house("Maison Tahité", "maison-tahite"));
    assert_eq!(house_at_first("Maison Tahité – Officine Creative Profumi", true).unwrap(), None);
    assert_eq!(house_at_first("Maison Inconnue", false).unwrap(), None);
}

#[test]
fn is_the_house_of_that_very_name_when_another_house_shares_a_word_with_it() {
    let _db = catalog();
    for (i, name) in ["Code", "Si", "Acqua"].into_iter().enumerate() {
        upsert_item(&listed(name, "Giorgio Armani").path(&format!("Giorgio_Armani/{name}")).votes(i as i64)).unwrap();
    }
    upsert_item(&listed("Diamonds", "Emporio Armani").path("Emporio_Armani/Diamonds")).unwrap();
    assert_eq!(house_at_first("Emporio Armani", false).unwrap(), house("Emporio Armani", "Emporio_Armani"));
    assert_eq!(house_at_first("Giorgio Armani", true).unwrap(), house("Giorgio Armani", "Giorgio_Armani"));
    // "Armani" alone could be either; the catalog's best-known house with the word is taken...
    assert_eq!(house_at_first("Armani", false).unwrap(), house("Giorgio Armani", "Giorgio_Armani"));
    // ...unless a house is written exactly so, however few of its perfumes are held
    upsert_item(&listed("Privé", "Armani").path("Armani/Prive")).unwrap();
    assert_eq!(house_at_first("Armani", false).unwrap(), house("Armani", "Armani"));
}

// catalog

#[test]
fn upserts_by_path_and_keeps_ids_stable() {
    let _db = catalog();
    let id = upsert_item(&listed("Aventus", "Creed").path("Creed/aventus").media_key("66dd48").votes(1)).unwrap();
    let again = upsert_item(&listed("Aventus", "Creed").path("Creed/aventus").votes(8900)).unwrap();
    assert_eq!(again, id);
    let row = entry(id);
    assert_eq!((row.votes, row.media_key.as_deref()), (Some(8900), Some("66dd48")));
}

#[test]
fn links_an_image_only_entry_to_its_page_later() {
    let _db = catalog();
    let id = upsert_item(&listed("Club de Nuit Intense Man", "Armaf").media_key("f7f71f")).unwrap();
    assert_eq!(upsert_item(&listed("Club de Nuit Intense Man", "Armaf").path("Armaf/club").media_key("f7f71f")).unwrap(), id);
    assert_eq!(entry(id).path.as_deref(), Some("Armaf/club"));
}

#[test]
fn a_listing_with_neither_a_page_address_nor_a_photo_joins_the_entry_of_that_name_and_adds_none() {
    let _db = catalog();
    let id = upsert_item(
        &listed("Chergui", "Serge Lutens").path("Serge_Lutens/chergui-limited").media_key("c4e761").variant("Limited Edition").year(2019).rating(8.1).votes(40),
    )
    .unwrap();
    let before = count().unwrap();
    // As in a page's "similar perfumes" strip when the perfume has no photo: a name, nothing else
    let card = listed("Chergui", "Serge Lutens").variant("Limited Edition");
    assert_eq!(upsert_item(&card).unwrap(), id);
    assert_eq!(upsert_item(&ListingItem { name: "CHERGUI".to_owned(), brand: "Serge  Lutens".to_owned(), ..card }).unwrap(), id);
    assert_eq!(count().unwrap(), before);
    // The entry is as it was: the card has nothing to add
    let row = entry(id);
    assert_eq!(
        (row.path.as_deref(), row.media_key.as_deref(), row.name.as_str(), row.year, row.rating, row.votes),
        (Some("Serge_Lutens/chergui-limited"), Some("c4e761"), "Chergui", Some(2019), Some(8.1), Some(40))
    );
    // Another variant of the name is another perfume
    let plain = upsert_item(&listed("Chergui", "Serge Lutens")).unwrap();
    assert_ne!(plain, id);
    // ...known by its name alone, and found by it at the next reading
    assert_eq!(upsert_item(&listed("Chergui", "Serge Lutens")).unwrap(), plain);
    assert_eq!(count().unwrap(), before + 1);
}

#[test]
fn of_several_entries_of_one_name_such_a_listing_joins_the_one_with_a_page_then_the_best_known() {
    let _db = catalog();
    let old = upsert_item(&listed("Black Orchid", "Tom Ford").path("Tom_Ford/black-orchid-parfum").variant("Parfum").votes(30)).unwrap();
    let known = upsert_item(&listed("Black Orchid", "Tom Ford").path("Tom_Ford/black-orchid-parfum-2020").variant("Parfum").year(2020).votes(900)).unwrap();
    assert_ne!(known, old);
    assert_eq!(upsert_item(&listed("Black Orchid", "Tom Ford").variant("Parfum")).unwrap(), known);
}

#[test]
fn a_listing_with_a_photo_of_its_own_is_still_found_by_that_photo_not_by_its_name() {
    let _db = catalog();
    let by_name = upsert_item(&listed("Tonka 25", "Le Labo").path("Le_Labo/tonka-25-oil").variant("Perfume Oil")).unwrap();
    let with_photo = listed("Tonka 25", "Le Labo").photo("aa11bb", "perfumes/aa/aa11bb_tonka-25-perfume-oil-le-labo_1200.jpg").variant("Perfume Oil");
    let by_photo = upsert_item(&with_photo).unwrap();
    assert_ne!(by_photo, by_name);
    assert_eq!(upsert_item(&with_photo).unwrap(), by_photo);
}

#[test]
fn finds_candidates_by_fuzzy_trigrams_and_short_prefixes() {
    let _db = catalog();
    // (Stored by an earlier test of the Jest file)
    upsert_item(&listed("Aventus", "Creed").path("Creed/aventus").media_key("66dd48").votes(8900)).unwrap();
    let typo: Vec<String> = candidates("avnetus", CANDIDATES).unwrap().into_iter().map(|row| row.name).collect();
    assert!(typo.contains(&"Aventus".to_owned()));
    assert!(candidates("cr", CANDIDATES).unwrap().iter().any(|row| row.brand == "Creed"));
}

#[test]
fn remembers_live_lookups() {
    let _db = catalog();
    assert!(!recently_queried("Aventus").unwrap());
    mark_queried("Aventus", 3).unwrap();
    assert!(recently_queried("aventus").unwrap());
}

#[test]
fn queues_image_jobs_by_priority_newest_first_and_gives_up_after_3_failures() {
    let _db = catalog();
    enqueue_image_job(10, 1).unwrap();
    enqueue_image_job(11, 1).unwrap();
    enqueue_image_job(12, 2).unwrap();
    assert_eq!(next_image_job().unwrap(), Some(12));
    finish_image_job(12).unwrap();
    assert_eq!(next_image_job().unwrap(), Some(11)); // most recent of equal priority
    enqueue_image_job(10, 2).unwrap(); // viewed: jumps ahead
    assert_eq!(next_image_job().unwrap(), Some(10));
    for _ in 0..3 {
        fail_image_job(10, false).unwrap();
    }
    assert_eq!(next_image_job().unwrap(), Some(11));
    assert_eq!(image_queue_length().unwrap(), 1);
}

#[test]
fn knows_whether_the_final_image_or_a_plain_fallback_is_stored() {
    let _db = catalog();
    assert!(!has_final_image(20, 240).unwrap());
    set_plain_image(20, 240, b"p").unwrap();
    assert_eq!(get_plain_image(20, 240).unwrap().as_deref(), Some(&b"p"[..]));
    set_image(20, 240, "image/webp", b"f").unwrap();
    assert!(has_final_image(20, 240).unwrap());
}

#[test]
fn lists_and_deletes_final_images() {
    let _db = catalog();
    set_image(30, 240, "image/webp", b"a").unwrap();
    set_image(30, 720, "image/webp", b"b").unwrap();
    assert!(final_image_ids(240).unwrap().contains(&30));
    delete_final_images(30).unwrap();
    assert!(!(has_final_image(30, 240).unwrap() || has_final_image(30, 720).unwrap()));
}

#[test]
fn stores_lists_similar_ids_and_images() {
    let _db = catalog();
    // (The entry 1 the similar ones are stored with: an earlier test of the Jest file stored it)
    assert_eq!(upsert_item(&listed("I_Ristretto", "Maison Tahité").path("maison-tahite/i-ristretto")).unwrap(), 1);
    set_list("k", &[1, 2]).unwrap();
    assert_eq!(get_list("k").unwrap().unwrap().ids, [1, 2]);
    set_similar(1, &[Similar { id: 2, similarity: Some(0.5) }]).unwrap();
    assert_eq!(get_similar(1).unwrap(), Some(vec![Similar { id: 2, similarity: Some(0.5) }]));
    set_image(1, 240, "image/webp", b"x").unwrap();
    assert_eq!(get_image(1, 240).unwrap().unwrap().data, b"x");
}

// image jobs that gave up

#[test]
fn get_new_tries_an_hour_after_giving_up_however_often_the_image_is_asked_for_meanwhile() {
    let db = catalog();
    db.run("DELETE FROM image_jobs", []).unwrap();
    enqueue_image_job(900_001, 2).unwrap();
    db.run("UPDATE image_jobs SET added_at = datetime('now', '-3 hours') WHERE id = 900001", []).unwrap();
    for _ in 0..3 {
        fail_image_job(900_001, false).unwrap();
    }
    // Giving up starts the hour (not the first request, three hours ago)
    enqueue_image_job(900_001, 2).unwrap();
    assert_eq!(next_image_job().unwrap(), None);
    // 50 minutes later, asked for again and again at the same priority: still waiting, and the clock was not reset
    db.run("UPDATE image_jobs SET added_at = datetime('now', '-50 minutes') WHERE id = 900001", []).unwrap();
    enqueue_image_job(900_001, 2).unwrap();
    enqueue_image_job(900_001, 2).unwrap();
    assert_eq!(next_image_job().unwrap(), None);
    let kept: Option<i64> = db.get("SELECT added_at < datetime('now', '-49 minutes') AS kept FROM image_jobs WHERE id = 900001", [], |row| row.get(0)).unwrap();
    assert_eq!(kept, Some(1));
    db.run("UPDATE image_jobs SET added_at = datetime('now', '-61 minutes') WHERE id = 900001", []).unwrap();
    enqueue_image_job(900_001, 1).unwrap();
    assert_eq!(next_image_job().unwrap(), Some(900_001));
    let now: Option<(i64, i64)> = db.get("SELECT attempts, priority FROM image_jobs WHERE id = 900001", [], |row| Ok((row.get(0)?, row.get(1)?))).unwrap();
    assert_eq!(now, Some((0, 2)));
    finish_image_job(900_001).unwrap();
}

// upgrading a database from an earlier build of the second source

#[test]
fn adds_the_columns_that_build_did_not_have() {
    let db = catalog();
    db.exec(
        "
        DROP TABLE second_brand;
        DROP TABLE second_link;
        CREATE TABLE second_brand (key TEXT PRIMARY KEY, entries TEXT NOT NULL, fetched_at DATETIME NOT NULL DEFAULT (datetime('now')));
        CREATE TABLE second_link (id INTEGER PRIMARY KEY, sid INTEGER, path TEXT, photo INTEGER, checked_at DATETIME NOT NULL DEFAULT (datetime('now')));
        ",
    )
    .unwrap();
    init_catalog().unwrap();
    let columns = |table: &str| db.all(&format!("SELECT name FROM pragma_table_info('{table}')"), [], |row| row.get::<_, String>(0)).unwrap();
    assert!(columns("second_brand").contains(&"failed".to_owned()));
    assert!(columns("second_link").contains(&"photo_tried_at".to_owned()));
}

// photos that are not the perfume's own

/// The first source sometimes shows another perfume's photo as the main image of a page
fn own_photo_listing() -> ListingItem {
    listed("Own Photo", "Creed").path("Creed/own-photo").photo("66dd48", "perfumes/66/66dd48_own-photo-creed_1200.jpg")
}

/// `{ ...listing, ...decoy }`.
fn with_decoy(listing: ListingItem) -> ListingItem {
    listing.photo("0d9e6c", "perfumes/0d/0d9e6c-ippi-patchouli-essence-de-parfum-carrement-belle_1200.jpg")
}

#[test]
fn do_not_replace_an_entrys_photo_or_the_key_it_is_found_by() {
    let _db = catalog();
    let aventus = own_photo_listing();
    let id = upsert_item(&aventus).unwrap();
    assert_eq!(upsert_item(&with_decoy(aventus.clone()).votes(9000)).unwrap(), id);
    let row = entry(id);
    assert_eq!((row.media_key.as_deref(), row.image, row.votes), (Some("66dd48"), aventus.image, Some(9000)));
}

#[test]
fn are_not_stored_with_a_new_entry() {
    let _db = catalog();
    let id = upsert_item(&with_decoy(listed("No Photo Yet", "Tom Ford").path("Tom_Ford/No_Photo_Yet"))).unwrap();
    let row = entry(id);
    assert_eq!((row.media_key, row.image), (None, None));
    // ...and its own photo is taken when a listing brings it
    upsert_item(&listed("No Photo Yet", "Tom Ford").path("Tom_Ford/No_Photo_Yet").photo("abc123", "perfumes/ab/abc123-no-photo-yet-tom-ford_1200.jpg"))
        .unwrap();
    let row = entry(id);
    assert_eq!((row.media_key.as_deref(), row.image.as_deref()), (Some("abc123"), Some("perfumes/ab/abc123-no-photo-yet-tom-ford_1200.jpg")));
}

#[test]
fn do_not_turn_the_perfume_they_really_show_into_another_one() {
    let _db = catalog();
    let real = upsert_item(&with_decoy(listed("ippi patchouli", "Carrement Belle").path("Carrement_Belle/ippi-patchouli"))).unwrap();
    assert_eq!(entry(real).media_key.as_deref(), Some("0d9e6c"));
    // An entry without a path (from a strip of similar perfumes) is found by its photo's key:
    // not when the photo is someone else's
    let other = upsert_item(&with_decoy(listed("Delina", "Parfums de Marly"))).unwrap();
    assert_ne!(other, real);
    let row = entry(real);
    assert_eq!((row.name.as_str(), row.brand.as_str(), row.path.as_deref()), ("ippi patchouli", "Carrement Belle", Some("Carrement_Belle/ippi-patchouli")));
    let row = entry(other);
    assert_eq!((row.name.as_str(), row.media_key, row.image), ("Delina", None, None));
}

#[test]
fn replace_a_photo_that_is_someone_elses_and_a_photo_that_only_partly_fits_replaces_none() {
    let db = catalog();
    let fix_me = || listed("Fix Me", "Byredo").path("Byredo/Fix_Me");
    // stored before photos were checked: another perfume's
    let id = upsert_item(&fix_me()).unwrap();
    db.run("UPDATE catalog SET media_key = '48b07c', image = 'perfumes/48/48b07c-embrace-leighton-denny_1200.jpg' WHERE id = ?", [id]).unwrap();
    // the house is spelt differently in the file name: fits partly, and is better than a stranger's
    upsert_item(&fix_me().photo("111aaa", "perfumes/11/111aaa-fix-me-old-house-name_1200.jpg")).unwrap();
    assert_eq!(entry(id).media_key.as_deref(), Some("111aaa"));
    // ...but it does not replace a photo that fits
    upsert_item(&fix_me().photo("222bbb", "perfumes/22/222bbb-fix-me-byredo_1200.jpg")).unwrap();
    upsert_item(&fix_me().photo("333ccc", "perfumes/33/333ccc-something-else-byredo_1200.jpg")).unwrap();
    let row = entry(id);
    assert_eq!((row.media_key.as_deref(), row.image.as_deref()), (Some("222bbb"), Some("perfumes/22/222bbb-fix-me-byredo_1200.jpg")));
}

// --- tests/catalog/databaseBusy.test.ts: a database another connection holds ---

#[test]
fn is_told_by_the_error_of_a_real_write_against_a_real_lock() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("held.db");
    let holder = rusqlite::Connection::open(&file).unwrap();
    // The second connection does not wait for the lock at all (the Jest test waits 50 ms,
    // not the five seconds it waits by default; no test here waits for real)
    let writer = rusqlite::Connection::open(&file).unwrap();
    writer.busy_timeout(std::time::Duration::ZERO).unwrap();
    holder.execute_batch("CREATE TABLE t (n INTEGER)").unwrap();
    holder.execute_batch("BEGIN IMMEDIATE").unwrap();
    let thrown = writer.execute("INSERT INTO t (n) VALUES (1)", []).unwrap_err();
    // `{ code: 'SQLITE_BUSY', message: 'database is locked' }`
    assert_eq!(thrown.sqlite_error_code(), Some(rusqlite::ErrorCode::DatabaseBusy));
    assert_eq!(thrown.to_string(), "database is locked");
    assert!(database_busy(&Error::from(thrown)));
    // The lock gone, the same write goes through
    holder.execute_batch("COMMIT").unwrap();
    writer.execute("INSERT INTO t (n) VALUES (1)", []).unwrap();
}

#[test]
fn is_not_any_other_failure_a_broken_statement_a_constraint_an_error_without_a_code_or_nothing_at_all() {
    let db = rusqlite::Connection::open_in_memory().unwrap();
    db.execute_batch("CREATE TABLE t (n INTEGER PRIMARY KEY)").unwrap();
    db.execute("INSERT INTO t (n) VALUES (1)", []).unwrap();
    let failures = [db.execute("INSERT INTO t (n) VALUES (1)", []).unwrap_err(), db.prepare("SELECT * FROM nowhere").unwrap_err()];
    for err in failures {
        assert!(!database_busy(&Error::from(err)));
    }
    // An error that only says so in words, and errors that are no failure of the database
    // (the Jest test also passes a string, null, undefined and `{ code: 7 }`: here an error is an `Error`)
    for err in
        [Error::new("SQLITE_BUSY: database is locked"), Error::of(ErrorKind::Database, "SQLITE_BUSY"), Error::validation("busy"), Error::not_found("database")]
    {
        assert!(!database_busy(&err));
    }
    // The other codes that mean "held by another": a locked table, a snapshot that is busy
    // (SQLITE_LOCKED, SQLITE_BUSY_SNAPSHOT, SQLITE_LOCKED_SHAREDCACHE)
    for code in [rusqlite::ffi::SQLITE_LOCKED, rusqlite::ffi::SQLITE_BUSY_SNAPSHOT, rusqlite::ffi::SQLITE_LOCKED_SHAREDCACHE] {
        assert!(database_busy(&Error::from(rusqlite::Error::SqliteFailure(rusqlite::ffi::Error::new(code), Some("x".to_owned())))));
    }
}

// --- the answers of the TypeScript (tools/golden/catalog.cjs) ---

/// One operation of the sequence: a function of the store by its TypeScript name, and what it is given.
#[derive(Debug, Deserialize)]
struct Step {
    op: String,
    args: Vec<Value>,
}

impl Step {
    /// The argument at `at`, as the function takes it.
    fn arg<T: serde::de::DeserializeOwned>(&self, at: usize) -> T {
        serde_json::from_value(self.args.get(at).cloned().unwrap_or(Value::Null))
            .unwrap_or_else(|err| panic!("{} takes something else at {at}: {err}", self.op))
    }
}

/// A value as the file holds one: written as JavaScript writes it and read back, so that 8.0 is 8 there and here.
fn value(written: &(impl Serialize + ?Sized)) -> Value {
    serde_json::from_str(&js::json(written)).unwrap()
}

/// A time stamp as the file holds one: "now" when it is.
fn recent(db: &Db, stamp: String) -> String {
    let now: Option<Option<bool>> = db.get("SELECT abs(julianday(?) - julianday('now')) * 86400 < 120", [&stamp], |row| row.get(0)).unwrap();
    if now.flatten() == Some(true) { "now".to_owned() } else { stamp }
}

/// The rows of any query, each a list of its values.
fn rows_of(db: &Db, query: &str) -> Result<Value> {
    let rows = db.all(query, [], |row| {
        (0..row.as_ref().column_count())
            .map(|column| {
                Ok(match row.get_ref(column)? {
                    ValueRef::Null => Value::Null,
                    ValueRef::Integer(n) => json!(n),
                    ValueRef::Real(x) => js::num(x),
                    ValueRef::Text(text) => json!(String::from_utf8_lossy(text)),
                    ValueRef::Blob(_) => panic!("the queries of the sequence ask for no bytes"),
                })
            })
            .collect::<rusqlite::Result<Vec<Value>>>()
    })?;
    Ok(json!(rows))
}

/// Do one operation of the sequence, and say what it answered the way the file says it.
fn answer(db: &Db, step: &Step) -> Result<Value> {
    #[derive(Deserialize)]
    struct Found {
        name: String,
        brand: String,
        year: Option<i64>,
        gender: Option<String>,
    }
    let text = |bytes: Vec<u8>| String::from_utf8(bytes).unwrap();
    Ok(match step.op.as_str() {
        "sql" => {
            db.exec(&step.arg::<String>(0))?;
            Value::Null
        }
        "rows" => rows_of(db, &step.arg::<String>(0))?,
        "upsertItem" => json!(upsert_item(&step.arg(0))?),
        "upsertItems" => value(&upsert_items(&step.arg::<Vec<ListingItem>>(0))?),
        "insertFromSearch" => {
            let found: Found = step.arg(0);
            json!(insert_from_search(&found.name, &found.brand, found.year, found.gender.as_deref())?)
        }
        "missingAtFirst" => json!(missing_at_first(step.arg(0))?),
        "markMissingAtFirst" => json!(mark_missing_at_first(step.arg(0))?),
        "houseAtFirst" => match house_at_first(&step.arg::<String>(0), step.arg(1))? {
            Some(house) => json!({ "name": house.name, "slug": house.slug }),
            None => Value::Null,
        },
        "getById" => value(&get_by_id(step.arg(0))?),
        "getByIds" => value(&get_by_ids(&step.arg::<Vec<i64>>(0))?),
        "count" => json!(count()?),
        "candidates" => json!(candidates(&step.arg::<String>(0), step.arg(1))?.iter().map(|row| row.id).collect::<Vec<_>>()),
        "recentlyQueried" => json!(recently_queried(&step.arg::<String>(0))?),
        "markQueried" => json!(mark_queried(&step.arg::<String>(0), step.arg(1))?),
        "setSimilar" => json!(set_similar(step.arg(0), &step.arg::<Vec<Similar>>(1))?),
        "getSimilar" => value(&get_similar(step.arg(0))?),
        "getList" => match get_list(&step.arg::<String>(0))? {
            Some(list) => json!({ "ids": list.ids, "minutes": js::num(js::round(list.age_seconds / 60.0)) }),
            None => Value::Null,
        },
        "setList" => json!(set_list(&step.arg::<String>(0), &step.arg::<Vec<i64>>(1))?),
        "getImage" => match get_image(step.arg(0), step.arg(1))? {
            Some(image) => json!({ "type": image.content_type, "data": text(image.data) }),
            None => Value::Null,
        },
        "setImage" => json!(set_image(step.arg(0), step.arg(1), &step.arg::<String>(2), step.arg::<String>(3).as_bytes())?),
        "hasFinalImage" => json!(has_final_image(step.arg(0), step.arg(1))?),
        "getPlainImage" => json!(get_plain_image(step.arg(0), step.arg(1))?.map(text)),
        "setPlainImage" => json!(set_plain_image(step.arg(0), step.arg(1), step.arg::<String>(2).as_bytes())?),
        "enqueueImageJob" => json!(enqueue_image_job(step.arg(0), step.arg(1))?),
        "nextImageJob" => json!(next_image_job()?),
        "imageJobQueued" => json!(image_job_queued(step.arg(0))?),
        "finishImageJob" => json!(finish_image_job(step.arg(0))?),
        "failImageJob" => json!(fail_image_job(step.arg(0), step.arg(1))?),
        "imageQueueLength" => json!(image_queue_length()?),
        "finalImageIds" => json!(final_image_ids(step.arg(0))?),
        "deleteFinalImages" => json!(delete_final_images(step.arg(0))?),
        "setImageMeta" => {
            let (bounds, model, source): (Option<ImageBounds>, Option<String>, Option<String>) = (step.arg(1), step.arg(2), step.arg(3));
            json!(set_image_meta(step.arg(0), bounds.as_ref(), model.as_deref(), source.as_deref(), step.arg(4))?)
        }
        "setImageAspect" => json!(set_image_aspect(step.arg(0), step.arg(1))?),
        "imagesWithoutAspect" => json!(images_without_aspect()?),
        "setImageBounds" => json!(set_image_bounds(step.arg(0), step.arg::<Option<ImageBounds>>(1).as_ref(), &step.arg::<String>(2))?),
        "getImageMeta" => match get_image_meta(step.arg(0))? {
            Some(meta) => json!({
                "bounds": value(&meta.bounds),
                "renderedAt": recent(db, meta.rendered_at),
                "model": meta.model,
                "source": meta.source,
                "aspect": meta.aspect.map(js::num),
                "pinned": meta.pinned,
            }),
            None => Value::Null,
        },
        "setImagePinned" => json!(set_image_pinned(step.arg(0), step.arg::<Option<String>>(1).as_deref())?),
        "pinnedImages" => {
            let pinned: Vec<PinnedImage> =
                pinned_images()?.into_iter().map(|image| PinnedImage { rendered_at: recent(db, image.rendered_at), ..image }).collect();
            value(&pinned)
        }
        "notesEstimated" => json!(notes_estimated(step.arg(0))?),
        "setNotesEstimated" => json!(set_notes_estimated(step.arg(0), step.arg(1))?),
        "setBarcode" => json!(set_barcode(step.arg(0), &step.arg::<String>(1))?),
        "enqueueUnrendered" => json!(enqueue_unrendered(step.arg(0), step.arg(1))?),
        "finalImageIdsWithoutMeta" => json!(final_image_ids_without_meta(step.arg(0))?),
        "imageRenderedAt" => json!(image_rendered_at(step.arg(0))?.map(|stamp| recent(db, stamp))),
        other => panic!("the sequence names a function the store does not have: {other}"),
    })
}

#[test]
fn the_store_answers_a_long_sequence_of_operations_as_the_typescript_does() {
    let db = catalog();
    let steps = read::<Step, Value>(include_str!("../../tests/golden/catalog/store.json"));
    assert!(steps.len() > 2000);
    let mut wrong = Vec::new();
    for (at, step) in steps.iter().enumerate() {
        // What the database refuses is refused there and here, in the same words
        let got = answer(&db, &step.input).unwrap_or_else(|err| json!({ "error": err.message() }));
        if got != step.output {
            wrong.push(format!("step {at}, {} {}\n   here: {got}\n  there: {}", step.input.op, json!(step.input.args), step.output));
        }
    }
    assert!(
        wrong.is_empty(),
        "{} of {} answers differ from the TypeScript's, the first:\n{}",
        wrong.len(),
        steps.len(),
        wrong[..wrong.len().min(8)].join("\n")
    );
}
