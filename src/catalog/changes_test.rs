//! The list of changes: what each way of writing the catalogue notes there, and how the
//! list is read. (New with API 3.0: there is no Jest test behind any of these.)

use std::cell::Cell;
use std::rc::Rc;

use rusqlite::params;

use super::*;
use crate::catalog::catalog::{self, ImageBounds, Similar};
use crate::catalog::second::{self, Accord, SecondDetail};
use crate::catalog::source::{ListingItem, perfume_url};
use crate::catalog::{pinned, prices};
use crate::database::{self, Db};
use crate::types::{Gender, NotePyramid, Perfume};
use crate::{js, rt};

fn fresh() -> Rc<Db> {
    let db = database::initialize_in_memory();
    catalog::init_catalog().expect("the catalog's tables");
    init().expect("the list of changes");
    db
}

/// What was noted since the last look.
struct Watch {
    db: Rc<Db>,
    seen: Cell<i64>,
}

impl Watch {
    fn new(db: &Rc<Db>) -> Self {
        Self { db: Rc::clone(db), seen: Cell::new(cursor().unwrap()) }
    }

    /// The perfumes and kinds noted since the last look, in the order noted.
    fn noted(&self) -> Vec<(i64, String)> {
        let rows: Vec<(i64, i64, String)> = self
            .db
            .all("SELECT seq, id, kind FROM changes WHERE seq > ? ORDER BY seq", [self.seen.get()], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
            .unwrap();
        if let Some((seq, ..)) = rows.last() {
            self.seen.set(*seq);
        }
        rows.into_iter().map(|(_, id, kind)| (id, kind)).collect()
    }

    /// `write` notes exactly `expected`.
    fn step<T>(&self, call: &str, expected: &[(i64, &str)], write: impl FnOnce() -> T) -> T {
        let made = write();
        let noted = self.noted();
        let noted: Vec<(i64, &str)> = noted.iter().map(|(id, kind)| (*id, kind.as_str())).collect();
        assert_eq!(noted, expected, "{call}");
        made
    }
}

fn aventus() -> ListingItem {
    ListingItem {
        path: Some("Creed/aventus".to_owned()),
        media_key: Some("av001".to_owned()),
        image: Some("perfumes/av/av001_aventus_1200.jpg".to_owned()),
        name: "Aventus".to_owned(),
        brand: "Creed".to_owned(),
        year: Some(2010),
        gender: Some(Gender::Male),
        rating: Some(8.4),
        votes: Some(9000),
        ..ListingItem::default()
    }
}

fn page() -> Perfume {
    Perfume {
        brand: "Creed".to_owned(),
        name: "Aventus".to_owned(),
        year: Some(2010),
        url: perfume_url("Creed/aventus"),
        notes: Some(NotePyramid { top: vec!["Pineapple".to_owned()], heart: vec!["Birch".to_owned()], base: vec!["Musk".to_owned()] }),
        accords: Some(vec!["Fruity".to_owned(), "Smoky".to_owned()]),
        rating: Some(8.4),
        total_ratings: Some(9000),
        scraped_at: 1_796_500_000_000,
        ..Perfume::default()
    }
}

/// The statement of `second::store_detail` (which only a reading of the source's page
/// reaches): whoever writes the table writes the change with it.
fn store_second(db: &Db, id: i64, detail: &SecondDetail) {
    db.run("INSERT OR REPLACE INTO second_detail (id, data, fetched_at) VALUES (?, ?, datetime('now'))", (id, js::json(detail))).unwrap();
}

fn cutout() -> Vec<u8> {
    let path = format!("{}/tests/golden/pinned/files/jest-cutout-254.png", env!("CARGO_MANIFEST_DIR"));
    std::fs::read(&path).unwrap_or_else(|err| panic!("{path}: {err}"))
}

/// The golden list: this call, these changes. Every way the merged modules write what a
/// record is made from is here once where it changes something a record shows, and once
/// where it does not.
#[test]
fn every_write_notes_what_it_changed_and_nothing_when_nothing_shown_changed() {
    rt::run(async {
        let db = fresh();
        let watch = Watch::new(&db);
        let bounds = ImageBounds { x: 0.25, y: 0.1, w: 0.5, h: 0.8 };

        // ----- catalog::upsert_item, insert_from_search: the record -----
        let a = watch.step("upsert_item: a perfume new to the catalogue", &[], || catalog::upsert_item(&aventus()).unwrap());
        watch.step("upsert_item: the same listing again", &[], || catalog::upsert_item(&aventus()).unwrap());
        watch.step("upsert_item: another rating, more votes", &[], || {
            catalog::upsert_item(&ListingItem { rating: Some(8.5), votes: Some(9100), ..aventus() }).unwrap()
        });
        watch.step("upsert_item: another name", &[(a, "record")], || {
            catalog::upsert_item(&ListingItem { name: "Aventus 2010".to_owned(), ..aventus() }).unwrap()
        });
        watch.step("upsert_item: the first name again", &[(a, "record")], || catalog::upsert_item(&aventus()).unwrap());
        watch.step("upsert_item: another house", &[(a, "record")], || {
            catalog::upsert_item(&ListingItem { brand: "House of Creed".to_owned(), ..aventus() }).unwrap()
        });
        watch.step("upsert_item: the house as before", &[(a, "record")], || catalog::upsert_item(&aventus()).unwrap());
        watch.step("upsert_item: a variant", &[(a, "record")], || {
            catalog::upsert_item(&ListingItem { variant: Some("Eau de Parfum".to_owned()), ..aventus() }).unwrap()
        });
        watch.step("upsert_item: a listing that names no variant (the one known stays)", &[], || catalog::upsert_item(&aventus()).unwrap());
        watch.step("upsert_item: another year", &[(a, "record")], || catalog::upsert_item(&ListingItem { year: Some(2011), ..aventus() }).unwrap());
        watch.step("upsert_item: another gender", &[(a, "record")], || {
            catalog::upsert_item(&ListingItem { gender: Some(Gender::Unisex), ..aventus() }).unwrap()
        });
        // (The listing as the catalogue now has it)
        let aventus = || ListingItem { gender: Some(Gender::Unisex), ..aventus() };
        watch.step("upsert_item: another photo of the same perfume", &[], || {
            catalog::upsert_item(&ListingItem { image: Some("perfumes/av/av001_aventus_2400.jpg".to_owned()), ..aventus() }).unwrap()
        });
        let b = watch.step("insert_from_search: a perfume new to the catalogue", &[], || {
            catalog::insert_from_search("Sauvage", "Dior", Some(2015), Some("male")).unwrap()
        });
        watch.step("second::set_link", &[], || second::set_link(b, 4242, "/Dior/Sauvage-4242.html").unwrap());
        // The first source lists the perfume the search had found: the entry keeps its id
        // and its name, and has a photo from now on
        let listed = ListingItem {
            path: Some("Dior/sauvage".to_owned()),
            media_key: Some("sv001".to_owned()),
            image: Some("perfumes/sv/sv001_sauvage_1200.jpg".to_owned()),
            name: "Sauvage".to_owned(),
            brand: "Dior".to_owned(),
            year: Some(2015),
            ..ListingItem::default()
        };
        assert_eq!(watch.step("upsert_item: the listing of a perfume known from the search", &[(b, "picture")], || catalog::upsert_item(&listed).unwrap()), b);
        watch.step("upsert_items: both again", &[], || catalog::upsert_items(&[aventus(), listed.clone()]).unwrap());

        // ----- what the catalogue keeps beside a record -----
        watch.step("set_barcode", &[], || catalog::set_barcode(a, "3508441001114").unwrap());
        watch.step("mark_missing_at_first", &[], || catalog::mark_missing_at_first(b).unwrap());
        watch.step("set_list", &[], || catalog::set_list("rankings:mens:1", &[a, b]).unwrap());
        watch.step("mark_queried", &[], || catalog::mark_queried("aventus", 1).unwrap());

        // ----- the details: similar perfumes, estimated notes, the two sources' pages -----
        let similar = [Similar { id: b, similarity: Some(0.87) }];
        watch.step("set_similar: the first time", &[(a, "details")], || catalog::set_similar(a, &similar).unwrap());
        watch.step("set_similar: the same again", &[], || catalog::set_similar(a, &similar).unwrap());
        watch.step("set_similar: others", &[(a, "details")], || catalog::set_similar(a, &[Similar { id: b, similarity: None }]).unwrap());
        watch.step("set_notes_estimated: not estimated, as before anything was known", &[], || catalog::set_notes_estimated(a, false).unwrap());
        watch.step("set_notes_estimated: estimated", &[(a, "details")], || catalog::set_notes_estimated(a, true).unwrap());
        watch.step("set_notes_estimated: estimated still", &[], || catalog::set_notes_estimated(a, true).unwrap());
        watch.step("save_perfume: the page's data, the first time", &[(a, "details")], || database::save_perfume(&page()).unwrap());
        watch.step("save_perfume: the same page read again later", &[], || {
            database::save_perfume(&Perfume { scraped_at: 1_796_600_000_000, ..page() }).unwrap()
        });
        watch.step("save_perfume: other ratings and counts", &[], || {
            database::save_perfume(&Perfume {
                rating: Some(8.5),
                total_ratings: Some(9100),
                longevity: Some(8.0),
                review_count: Some(12),
                rank: Some(3),
                ..page()
            })
            .unwrap()
        });
        watch.step("save_perfume: another note", &[(a, "details")], || {
            let notes = NotePyramid { top: vec!["Pineapple".to_owned(), "Bergamot".to_owned()], ..page().notes.unwrap() };
            database::save_perfume(&Perfume { notes: Some(notes), ..page() }).unwrap()
        });
        watch.step("save_perfume: other accords", &[(a, "details")], || {
            database::save_perfume(&Perfume { accords: Some(vec!["Woody".to_owned()]), ..page() }).unwrap()
        });
        watch.step("save_perfume: a description", &[(a, "details")], || {
            database::save_perfume(&Perfume { accords: Some(vec!["Woody".to_owned()]), description: Some("A fruity chypre".to_owned()), ..page() }).unwrap()
        });
        watch.step("save_perfume: the page of a perfume the catalogue does not hold", &[], || {
            database::save_perfume(&Perfume { name: "Nobody".to_owned(), url: perfume_url("Creed/nobody"), ..page() }).unwrap()
        });
        watch.step("save_perfume: a page from somewhere else", &[], || {
            database::save_perfume(&Perfume { name: "Elsewhere".to_owned(), url: "https://example.com/elsewhere".to_owned(), ..page() }).unwrap()
        });
        let woody =
            SecondDetail { accords: vec![Accord { name: "woody".to_owned(), strength: 1.0 }], rating: Some(4.1), votes: Some(10), ..SecondDetail::default() };
        watch.step("second::store_detail: a page nothing could be read from", &[], || {
            store_second(&db, b, &SecondDetail { empty: true, ..SecondDetail::default() });
        });
        watch.step("second::store_detail: the page's data", &[(b, "details")], || store_second(&db, b, &woody));
        watch.step("second::store_detail: the same again", &[], || store_second(&db, b, &woody));
        watch.step("second::store_detail: another rating, more votes", &[], || {
            store_second(&db, b, &SecondDetail { rating: Some(4.2), votes: Some(11), ..woody.clone() });
        });
        watch.step("second::store_detail: a perfumer", &[(b, "details")], || {
            store_second(&db, b, &SecondDetail { perfumers: vec!["F. Demachy".to_owned()], ..woody.clone() })
        });
        watch.step("second::store_detail: notes", &[(b, "details")], || {
            store_second(&db, b, &SecondDetail { flat_notes: Some(vec!["Pepper".to_owned()]), perfumers: vec!["F. Demachy".to_owned()], ..woody.clone() });
        });
        watch.step("second::store_unreadable: the time of a good record renewed", &[], || {
            db.run("UPDATE second_detail SET fetched_at = datetime('now') WHERE id = ?", [b]).unwrap()
        });
        watch.step("second::set_photo_choice", &[], || second::set_photo_choice(b, Some(true)).unwrap());
        watch.step("second::choose_photo_by_hand", &[], || second::choose_photo_by_hand(b, Some(false)).unwrap());
        watch.step("second::set_no_photo", &[], || second::set_no_photo(b, true).unwrap());

        // ----- the picture -----
        watch.step("set_plain_image: the photo as it came", &[], || catalog::set_plain_image(a, 240, b"photo").unwrap());
        watch.step("enqueue_image_job", &[], || catalog::enqueue_image_job(a, 1).unwrap());
        watch.step("set_image: the small cut-out stored", &[(a, "picture")], || catalog::set_image(a, 240, "image/webp", b"small").unwrap());
        watch.step("set_image: the larger sizes", &[], || {
            catalog::set_image(a, 720, "image/webp", b"large").unwrap();
            catalog::set_image(a, 1440, "image/webp", b"xl").unwrap();
        });
        watch.step("set_image: the same small cut-out again", &[], || catalog::set_image(a, 240, "image/webp", b"small").unwrap());
        watch.step("set_image: another small cut-out", &[(a, "picture")], || catalog::set_image(a, 240, "image/webp", b"small, again").unwrap());
        watch.step("set_image_meta: what the cut-out shows, the first time", &[(a, "picture")], || {
            catalog::set_image_meta(a, Some(&bounds), Some("birefnet"), None, Some(0.417)).unwrap()
        });
        watch.step("finish_image_job", &[], || catalog::finish_image_job(a).unwrap());
        // (As if it had been made a while ago, so that "now" is another time)
        watch.step("the cut-out's time set back by hand", &[(a, "picture")], || {
            db.run("UPDATE image_meta SET rendered_at = '2026-11-28 00:54:00' WHERE id = ?", [a]).unwrap()
        });
        watch.step("set_image_meta: rendered again", &[(a, "picture")], || {
            catalog::set_image_meta(a, Some(&bounds), Some("birefnet"), None, Some(0.417)).unwrap()
        });
        watch.step("set_image_bounds: the same box", &[], || catalog::set_image_bounds(a, Some(&bounds), "2026-11-28 00:54:00").unwrap());
        watch.step("set_image_bounds: another box", &[(a, "picture")], || {
            catalog::set_image_bounds(a, Some(&ImageBounds { x: 0.2, ..bounds }), "2026-11-28 00:54:00").unwrap()
        });
        watch.step("set_image_aspect: the same proportions", &[], || catalog::set_image_aspect(a, 0.417).unwrap());
        watch.step("set_image_aspect: other proportions", &[(a, "picture")], || catalog::set_image_aspect(a, 0.5).unwrap());
        watch.step("set_image_pinned: pinned", &[(a, "picture")], || catalog::set_image_pinned(a, Some("file")).unwrap());
        watch.step("set_image_pinned: pinned still, from the same place", &[], || catalog::set_image_pinned(a, Some("file")).unwrap());
        watch.step("the model of a cut-out renamed (unpin_cutout's statement)", &[], || {
            db.run("UPDATE image_meta SET model = ? WHERE id = ?", params!["stale", a]).unwrap()
        });
        watch.step("set_image_pinned: handed back", &[(a, "picture")], || catalog::set_image_pinned(a, None).unwrap());
        watch.step("delete_final_images", &[(a, "picture")], || catalog::delete_final_images(a).unwrap());
        watch.step("delete_final_images: of a perfume without a cut-out", &[], || catalog::delete_final_images(a).unwrap());
        watch.step("set_image_bounds: the box of a cut-out not known before", &[(a, "picture")], || {
            catalog::set_image_bounds(a, Some(&bounds), "2026-11-28 00:54:00").unwrap()
        });
        // Three sizes, what they show and the pin, in one transaction: one change
        let stored = pinned::pin_cutout(b, cutout(), "file", None).await;
        watch.step("pinned::pin_cutout", &[(b, "picture")], || stored.unwrap());
        watch.step("pinned::unpin_cutout", &[(b, "picture")], || assert!(pinned::unpin_cutout(b).unwrap()));
        watch.step("pinned::unpin_cutout: of a cut-out that is not pinned", &[], || assert!(!pinned::unpin_cutout(b).unwrap()));
        watch.step("fail_image_job", &[], || catalog::fail_image_job(b, true).unwrap());

        // ----- prices are no part of a record -----
        watch.step("the stored offers of a perfume", &[], || {
            db.run("INSERT OR REPLACE INTO price_offers (id, offers, fetched_at) VALUES (?, '[]', 0)", [a]).unwrap();
        });
        assert_eq!(prices::REVISION, 4);

        // One row a perfume and kind, whatever happened how often
        let rows: Vec<(i64, String)> = db.all("SELECT id, kind FROM changes ORDER BY id, kind", [], |row| Ok((row.get(0)?, row.get(1)?))).unwrap();
        let rows: Vec<(i64, &str)> = rows.iter().map(|(id, kind)| (*id, kind.as_str())).collect();
        assert_eq!(rows, [(a, "details"), (a, "picture"), (a, "record"), (b, "details"), (b, "picture")]);
    });
}

fn perfumes(count: usize) -> Vec<i64> {
    (0..count)
        .map(|n| {
            catalog::upsert_item(&ListingItem {
                path: Some(format!("House/perfume-{n}")),
                name: format!("Perfume {n}"),
                brand: "House".to_owned(),
                ..ListingItem::default()
            })
            .unwrap()
        })
        .collect()
}

fn rename(id: i64, name: &str) {
    catalog::raw_db().run("UPDATE catalog SET name = ? WHERE id = ?", params![name, id]).unwrap();
}

fn entry(id: i64, kinds: &[&str], seq: i64) -> Change {
    Change { id, kinds: Kinds::of(kinds), seq }
}

#[test]
fn a_newer_change_takes_the_place_of_the_older_under_a_number_never_used_before() {
    let db = fresh();
    let ids = perfumes(2);
    rename(ids[0], "First");
    rename(ids[1], "Second");
    assert_eq!(since(Some(0), 10).unwrap().changes, [entry(ids[0], &["record"], 1), entry(ids[1], &["record"], 2)]);
    // The latest row is replaced: its number is not given out again
    rename(ids[1], "Second, again");
    rename(ids[1], "Second, once more");
    assert_eq!(
        since(Some(0), 10).unwrap(),
        Changes { changes: vec![entry(ids[0], &["record"], 1), entry(ids[1], &["record"], 4)], cursor: 4, more: false, reset: false }
    );
    assert_eq!(db.get("SELECT COUNT(*) FROM changes", [], |row| row.get::<_, i64>(0)).unwrap(), Some(2));
    // A client that had read up to the first change of the second perfume hears of the later one
    assert_eq!(since(Some(2), 10).unwrap().changes, [entry(ids[1], &["record"], 4)]);
    // When it was noted is kept, as the catalogue writes its times
    let at: String = db.get("SELECT at FROM changes WHERE seq = 4", [], |row| row.get(0)).unwrap().unwrap();
    assert!(at.len() == 19 && at.as_bytes()[10] == b' ', "{at}");
}

#[test]
fn a_statement_that_ignores_or_replaces_conflicts_notes_its_change_all_the_same() {
    let db = fresh();
    let ids = perfumes(1);
    let watch = Watch::new(&db);
    for _ in 0..2 {
        // A row for (perfume, record) is there the second time: the trigger's own insert
        // must not be the one that is ignored
        watch.step("UPDATE OR IGNORE", &[(ids[0], "record")], || {
            let name = format!("Renamed {}", cursor().unwrap());
            db.run("UPDATE OR IGNORE catalog SET name = ? WHERE id = ?", params![name, ids[0]]).unwrap()
        });
        watch.step("UPDATE OR REPLACE", &[(ids[0], "record")], || {
            let name = format!("Renamed {}", cursor().unwrap());
            db.run("UPDATE OR REPLACE catalog SET name = ? WHERE id = ?", params![name, ids[0]]).unwrap()
        });
    }
    watch.step("INSERT OR IGNORE: stored", &[(ids[0], "picture")], || {
        db.run("INSERT OR IGNORE INTO image_cache_v4 (id, width, type, data) VALUES (?, 240, 'image/webp', x'01')", [ids[0]]).unwrap()
    });
    // Ignored, and so nothing changed. (The trigger runs before the row is refused, and
    // cannot know: the same picture is no change, another one that is then not stored is noted.)
    watch.step("INSERT OR IGNORE: the same picture, not stored", &[], || {
        db.run("INSERT OR IGNORE INTO image_cache_v4 (id, width, type, data) VALUES (?, 240, 'image/webp', x'01')", [ids[0]]).unwrap()
    });
    assert_eq!(db.get("SELECT COUNT(*) FROM changes", [], |row| row.get::<_, i64>(0)).unwrap(), Some(2));
}

#[test]
fn what_is_not_kept_is_not_noted() {
    let db = fresh();
    let ids = perfumes(1);
    let failed: Result<()> = db.transaction(|| {
        rename(ids[0], "Renamed");
        catalog::set_image(ids[0], 240, "image/webp", b"small")?;
        assert_eq!(cursor()?, 2);
        Err(crate::errors::Error::new("and then it failed"))
    });
    assert!(failed.is_err());
    assert_eq!(since(Some(0), 10).unwrap(), Changes { changes: Vec::new(), cursor: 0, more: false, reset: false });
    // The numbers of what was undone are free again: nobody was told of them
    rename(ids[0], "Renamed");
    assert_eq!(since(Some(0), 10).unwrap().changes, [entry(ids[0], &["record"], 1)]);
}

#[test]
fn without_a_cursor_the_list_begins_at_the_present() {
    fresh();
    let ids = perfumes(3);
    // Nothing has changed yet
    assert_eq!(since(None, 200).unwrap(), Changes { changes: Vec::new(), cursor: 0, more: false, reset: false });
    assert_eq!(since(Some(0), 200).unwrap(), Changes { changes: Vec::new(), cursor: 0, more: false, reset: false });
    rename(ids[0], "A");
    rename(ids[1], "B");
    // A client that begins now has just fetched what it holds: it is told nothing, and where to go on
    let begin = since(None, 200).unwrap();
    assert_eq!(begin, Changes { changes: Vec::new(), cursor: 2, more: false, reset: false });
    assert_eq!(since(Some(begin.cursor), 200).unwrap(), begin);
    rename(ids[2], "C");
    catalog::set_similar(ids[2], &[]).unwrap();
    let next = since(Some(begin.cursor), 200).unwrap();
    assert_eq!(next, Changes { changes: vec![entry(ids[2], &["record", "details"], 4)], cursor: 4, more: false, reset: false });
    // From the very beginning: everything
    let all = since(Some(0), 200).unwrap();
    assert_eq!(all.changes, [entry(ids[0], &["record"], 1), entry(ids[1], &["record"], 2), entry(ids[2], &["record", "details"], 4)]);
    assert_eq!((all.cursor, all.more), (4, false));
    // A cursor below the beginning is the beginning
    assert_eq!(since(Some(-5), 200).unwrap(), all);
}

#[test]
fn more_changes_than_the_limit_are_read_in_stretches_that_miss_nothing() {
    fresh();
    let ids = perfumes(8);
    // 1..=8: every perfume's record; 9, 10: the picture of the first and of the fourth;
    // 11: the first perfume's record once more (its row 1 is gone)
    for (n, id) in ids.iter().enumerate() {
        rename(*id, &format!("Renamed {n}"));
    }
    catalog::set_image(ids[0], 240, "image/webp", b"small").unwrap();
    catalog::set_image(ids[3], 240, "image/webp", b"small").unwrap();
    rename(ids[0], "Renamed again");
    assert_eq!(cursor().unwrap(), 11);

    let first = since(Some(0), 3).unwrap();
    assert_eq!(first.changes, [entry(ids[1], &["record"], 2), entry(ids[2], &["record"], 3), entry(ids[3], &["record"], 4)]);
    assert_eq!((first.cursor, first.more), (4, true));
    let second = since(Some(first.cursor), 3).unwrap();
    assert_eq!(second.changes, [entry(ids[4], &["record"], 5), entry(ids[5], &["record"], 6), entry(ids[6], &["record"], 7)]);
    assert_eq!((second.cursor, second.more), (7, true));
    // Both changes of the first perfume are one entry, under the number of the later;
    // the fourth perfume, named in the first stretch for its record, is named again for its picture
    let third = since(Some(second.cursor), 3).unwrap();
    assert_eq!(third.changes, [entry(ids[7], &["record"], 8), entry(ids[3], &["picture"], 10), entry(ids[0], &["record", "picture"], 11)]);
    assert_eq!((third.cursor, third.more), (11, false));
    assert_eq!(since(Some(third.cursor), 3).unwrap(), Changes { changes: Vec::new(), cursor: 11, more: false, reset: false });

    // Whatever the limit, a client that asks until there is no more has heard of every
    // perfume and kind, and of none after the cursor it was left with
    for limit in 1..=9 {
        let mut heard: Vec<(i64, &str)> = Vec::new();
        let (mut at, mut asked) = (0, 0);
        loop {
            let stretch = since(Some(at), limit).unwrap();
            assert!(stretch.changes.len() <= limit && (!stretch.more || stretch.changes.len() == limit), "limit {limit}");
            assert!(stretch.changes.windows(2).all(|pair| pair[0].seq < pair[1].seq), "limit {limit}");
            assert!(stretch.changes.iter().all(|change| change.seq > at && change.seq <= stretch.cursor), "limit {limit}");
            for change in &stretch.changes {
                heard.extend(change.kinds.names().map(|kind| (change.id, kind)));
            }
            asked += 1;
            at = stretch.cursor;
            if !stretch.more {
                break;
            }
        }
        assert_eq!(at, 11, "limit {limit}");
        assert!(asked <= 11_usize.div_ceil(limit) + 1, "limit {limit}: {asked} questions");
        heard.sort_unstable();
        heard.dedup();
        let mut all: Vec<(i64, &str)> = ids.iter().map(|id| (*id, "record")).chain([(ids[0], "picture"), (ids[3], "picture")]).collect();
        all.sort_unstable();
        assert_eq!(heard, all, "limit {limit}");
    }
    // The limit is kept within what the route allows
    assert_eq!(since(Some(0), 0).unwrap().changes.len(), 1);
    assert_eq!(since(Some(0), 100_000).unwrap().changes.len(), 8);
}

#[test]
fn a_full_stretch_of_the_largest_size_is_one_read() {
    fresh();
    let ids = perfumes(MAX_LIMIT + 20);
    for id in &ids {
        rename(*id, "Renamed");
        catalog::set_similar(*id, &[]).unwrap();
        catalog::set_image(*id, 240, "image/webp", b"small").unwrap();
    }
    let first = since(Some(0), MAX_LIMIT).unwrap();
    assert_eq!((first.changes.len(), first.more), (MAX_LIMIT, true));
    assert!(first.changes.iter().all(|change| change.kinds == Kinds::of(&KINDS)));
    assert_eq!(first.cursor, i64::try_from(MAX_LIMIT * 3).unwrap());
    let rest = since(Some(first.cursor), DEFAULT_LIMIT).unwrap();
    assert_eq!((rest.changes.len(), rest.more), (20, false));
}

#[test]
fn a_cursor_from_the_future_is_told_to_begin_again() {
    fresh();
    let ids = perfumes(2);
    rename(ids[0], "A");
    rename(ids[1], "B");
    // The present is no future
    assert_eq!(since(Some(2), 200).unwrap(), Changes { changes: Vec::new(), cursor: 2, more: false, reset: false });
    // One further is: this catalogue has not come that far
    for future in [3, 1_000_000, i64::MAX] {
        assert_eq!(since(Some(future), 200).unwrap(), Changes { changes: Vec::new(), cursor: 2, more: false, reset: true }, "{future}");
    }
    // In an empty list every cursor but 0 is one
    fresh();
    assert_eq!(since(Some(1), 200).unwrap(), Changes { changes: Vec::new(), cursor: 0, more: false, reset: true });
}

#[test]
fn an_answer_is_written_in_the_shape_the_api_documents() {
    let changes = Changes { changes: vec![entry(7, &["details", "record"], 12), entry(9, &["picture"], 15)], cursor: 15, more: true, reset: false };
    assert_eq!(
        js::json(&changes),
        r#"{"changes":[{"id":7,"kinds":["record","details"],"seq":12},{"id":9,"kinds":["picture"],"seq":15}],"cursor":15,"more":true}"#
    );
    let begin_again = Changes { changes: Vec::new(), cursor: 15, more: false, reset: true };
    assert_eq!(js::json(&begin_again), r#"{"changes":[],"cursor":15,"more":false,"reset":true}"#);
    assert_eq!(Kinds::of(&KINDS).names().collect::<Vec<_>>(), KINDS);
}

#[test]
fn a_kind_this_release_does_not_know_is_passed_over() {
    let db = fresh();
    let ids = perfumes(2);
    rename(ids[0], "A");
    db.run("INSERT INTO changes (id, kind, at) VALUES (?, 'offers', datetime('now'))", [ids[1]]).unwrap();
    db.run("INSERT INTO changes (id, kind, at) VALUES (?, 'offers', datetime('now'))", [ids[0]]).unwrap();
    // Its rows are read past, and the cursor with them: they are not read again and again
    assert_eq!(since(Some(0), 200).unwrap(), Changes { changes: vec![entry(ids[0], &["record"], 1)], cursor: 3, more: false, reset: false });
    assert_eq!(since(Some(1), 200).unwrap(), Changes { changes: Vec::new(), cursor: 3, more: false, reset: false });
}

fn schema_version(db: &Db) -> i64 {
    db.get("PRAGMA schema_version", [], |row| row.get(0)).unwrap().unwrap()
}

fn trigger_names(db: &Db) -> Vec<String> {
    db.all("SELECT name FROM sqlite_master WHERE type = 'trigger' AND name LIKE 'changes!_%' ESCAPE '!' ORDER BY name", [], |row| row.get(0)).unwrap()
}

#[test]
fn starting_again_writes_nothing_and_an_older_release_s_triggers_are_brought_up_to_date() {
    let db = fresh();
    let names = trigger_names(&db);
    assert_eq!(
        names,
        [
            "changes_details_page",
            "changes_details_second",
            "changes_details_similar",
            "changes_picture_forgotten",
            "changes_picture_photo",
            "changes_picture_removed",
            "changes_picture_rendered",
            "changes_picture_rendered_again",
            "changes_picture_stored",
            "changes_record",
        ]
    );
    // The catalogue's own triggers and tables are as they were
    assert!(db.exists("SELECT 1 FROM sqlite_master WHERE type = 'trigger' AND name = 'catalog_au'", []).unwrap());
    let ids = perfumes(1);
    rename(ids[0], "A");
    let version = schema_version(&db);
    init().unwrap();
    catalog::init_catalog().unwrap();
    init().unwrap();
    assert_eq!(schema_version(&db), version);
    // A trigger that says something else, one that is no more, one that is missing
    db.exec(
        "DROP TRIGGER changes_record;
         CREATE TRIGGER changes_record AFTER UPDATE OF name ON catalog BEGIN SELECT 1; END;
         CREATE TRIGGER changes_of_old AFTER DELETE ON catalog BEGIN SELECT 1; END;
         DROP TRIGGER changes_picture_stored;",
    )
    .unwrap();
    init().unwrap();
    assert_eq!(trigger_names(&db), names);
    assert_ne!(schema_version(&db), version);
    // ... and what was noted before is still there
    rename(ids[0], "B");
    catalog::set_image(ids[0], 240, "image/webp", b"small").unwrap();
    assert_eq!(since(Some(0), 200).unwrap().changes, [entry(ids[0], &["record", "picture"], 3)]);
}
