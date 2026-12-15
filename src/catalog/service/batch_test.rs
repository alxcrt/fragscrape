use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use serde_json::Value;

use super::super::details::kit::*;
use super::super::{detail, to_item};
use super::*;
use crate::catalog::upstream::PageResponse;
use crate::database::{self, Db};
use crate::js;
use crate::logger::Level;
use crate::types::{NotePyramid, Perfume};

fn ids_of(answer: &Batch) -> Vec<i64> {
    answer.items.iter().map(|item| item.item.id).collect()
}

/// Which records of an answer still wait for their notes.
fn waiting(answer: &Batch) -> Vec<bool> {
    answer.items.iter().map(|item| item.notes_pending == Some(true)).collect()
}

/// The perfumes being read ahead, in the catalog's order.
fn ahead() -> Vec<i64> {
    let mut ids: Vec<i64> = READING_AHEAD.with_borrow(|ahead| ahead.keys().copied().collect());
    ids.sort_unstable();
    ids
}

/// The perfumes whose reading ahead is remembered to have failed, in the catalog's order.
fn failed() -> Vec<i64> {
    let mut ids: Vec<i64> = READ_AHEAD_FAILED_AT.with_borrow(|failed| failed.keys().copied().collect());
    ids.sort_unstable();
    ids
}

/// The lines logged since the last look about readings ahead.
fn lines() -> Vec<(Level, String)> {
    crate::logger::captured().into_iter().filter(|(_, line)| line.starts_with("Reading ahead the details of ")).collect()
}

/// Perfumes of the house Creed with pages of their own, in this order; their ids.
fn creeds(perfumes: &[(&str, &str)]) -> Vec<i64> {
    perfumes.iter().map(|(name, key)| creed(name, key)).collect()
}

/// The first source's answer for an address: the page of the perfume of these it is the
/// address of; not found otherwise.
fn page_of(perfumes: &[(&'static str, &'static str)]) -> impl Fn(&str) -> PageResponse + 'static {
    let pages: HashMap<&str, &str> = perfumes.iter().copied().collect();
    move |url| {
        let name = url.rsplit('/').next().unwrap_or_default();
        match pages.get(name) {
            Some(key) => page_response(200, creed_page(name, key)),
            None => page_response(404, ""),
        }
    }
}

/// The first source answers with the perfumes' pages once the gate is opened.
fn pages_later(perfumes: &'static [(&'static str, &'static str)]) -> (Rc<RefCell<Vec<String>>>, Gate) {
    let gate = Gate::new();
    let (passed, page) = (gate.clone(), Rc::new(page_of(perfumes)));
    let asked = asks(move |url| {
        let (passed, page) = (passed.passed(), page.clone());
        async move {
            passed.await;
            page(&url)
        }
    });
    (asked, gate)
}

fn last_parts(asked: &RefCell<Vec<String>>) -> Vec<String> {
    asked.borrow().iter().map(|url| url.rsplit('/').next().unwrap_or_default().to_owned()).collect()
}

fn keys(of: &Value) -> Vec<&str> {
    of.as_object().unwrap().keys().map(String::as_str).collect()
}

/// A page stored as read just now.
fn page_stored(name: &str, notes: Option<NotePyramid>) {
    database::save_perfume(&Perfume {
        name: name.into(),
        brand: "Creed".into(),
        url: source::perfume_url(&format!("Creed/{name}")),
        notes,
        scraped_at: clock::now_ms(),
        ..Perfume::default()
    })
    .unwrap();
}

/// The statements run from now on that count a source's requests.
fn budget_reads() -> Rc<RefCell<usize>> {
    let count = Rc::new(RefCell::new(0));
    let seen = count.clone();
    database::fail_when(move |sql| {
        if sql.starts_with("SELECT COUNT(*) FROM upstream_requests") {
            *seen.borrow_mut() += 1;
        }
        None
    });
    count
}

mod a_batch_answer {
    use super::*;

    #[test]
    fn has_the_records_in_the_order_asked_without_the_ids_the_catalog_does_not_have() {
        rt::run_paused(async {
            set_up();
            let ids = creeds(&[("Alpha", "ee7101"), ("Beta", "ee7102")]);
            let (a, b) = (ids[0], ids[1]);
            let asked = serves(|_| page_response(200, ""));
            // An id asked twice is answered twice
            let answer = batch(&[b, 999, a, b, 0, -1], BASE, false).unwrap();
            assert_eq!(ids_of(&answer), [b, a, b]);
            assert!(!answer.pending);
            for (item, id) in answer.items.iter().zip([b, a, b]) {
                assert_eq!(*item, BatchItem { item: to_item(&row(id), BASE).unwrap(), notes: None, notes_pending: None });
            }
            // A record without notes is the record alone
            assert_eq!(js::json(&answer.items[1]), js::json(&to_item(&row(a), BASE).unwrap()));
            // No notes asked for: nothing is read ahead
            rt::settle().await;
            assert_eq!((ahead(), asked.borrow().len()), (vec![], 0));
            assert_eq!(batch(&[], BASE, true).unwrap(), Batch { items: vec![], pending: false });
            assert_eq!(batch(&[999], BASE, true).unwrap(), Batch { items: vec![], pending: false });
        });
    }

    #[test]
    fn gives_the_notes_of_stored_details_and_marks_the_records_whose_details_are_still_to_be_read() {
        rt::run_paused(async {
            let db = set_up();
            let ids = creeds(&[("Known", "ee7111"), ("Bare", "ee7112"), ("Unread", "ee7113")]);
            page_stored("Known", Some(NotePyramid { top: vec!["Iris".into()], heart: vec!["Musk".into()], base: vec![] }));
            page_stored("Bare", None);
            // What the second source has stored of a perfume counts in its rating and in its notes
            db.run(
                "INSERT OR REPLACE INTO second_detail (id, data) VALUES (?, ?)",
                (ids[0], r#"{"accords":[],"perfumers":[],"rating":4.5,"votes":1000,"notes":{"top":["Bergamot","Iris"],"heart":[],"base":["Amber"]}}"#),
            )
            .unwrap();
            // (Nothing is read ahead: the background's share of the first source is used up)
            spend(&db, "first", 6, 0);
            let answer = batch(&ids, BASE, true).unwrap();
            assert!(answer.pending);
            assert_eq!(waiting(&answer), [false, false, true]);
            let notes = answer.items[0].notes.as_ref().unwrap();
            assert_eq!(
                (&notes.top[..], &notes.heart[..], &notes.base[..], &notes.other),
                (&["Iris".to_owned(), "Bergamot".to_owned()][..], &["Musk".to_owned()][..], &["Amber".to_owned()][..], &None)
            );
            assert_eq!((&answer.items[1].notes, &answer.items[2].notes), (&None, &None));
            // Each record is the one `to_item` gives, which reads the second source's stored details itself
            for (item, id) in answer.items.iter().zip(&ids) {
                assert_eq!(item.item, to_item(&row(*id), BASE).unwrap());
            }
            assert_ne!(answer.items[0].item.rating, answer.items[1].item.rating);
            // As JSON: the record's keys, then `notes` or `notesPending`
            let json: Value = serde_json::from_str(&js::json(&answer.items)).unwrap();
            let record = |at: usize| keys(&value(&answer.items[at].item)).into_iter().map(str::to_owned).collect::<Vec<_>>();
            assert_eq!(keys(&json[0]), [&record(0)[..], &["notes".to_owned()]].concat());
            assert_eq!(keys(&json[1]), record(1));
            assert_eq!(keys(&json[2]), [&record(2)[..], &["notesPending".to_owned()]].concat());
            assert_eq!(json[2]["notesPending"], true);
            assert_eq!(json[0]["notes"].to_string(), r#"{"top":["Iris","Bergamot"],"heart":["Musk"],"base":["Amber"]}"#);
            assert_eq!((ahead(), failed(), lines()), (vec![], vec![], vec![]));
        });
    }

    #[test]
    fn fails_with_what_the_store_fails_with_and_starts_nothing() {
        rt::run_paused(async {
            set_up();
            let ids = creeds(&[("Locked", "ee7121")]);
            let asked = serves(|_| page_response(200, ""));
            database::fail_when(|sql| sql.contains("FROM second_detail").then(database::busy));
            assert!(batch(&ids, BASE, true).unwrap_err().is_database_busy());
            database::fail_never();
            rt::settle().await;
            assert_eq!((ahead(), asked.borrow().len()), (vec![], 0));
        });
    }
}

mod reading_ahead {
    use super::*;

    const FIVE: &[(&str, &str)] = &[("Un", "ee7201"), ("Deux", "ee7202"), ("Trois", "ee7203"), ("Quatre", "ee7204"), ("Cinq", "ee7205")];

    #[test]
    fn reads_three_perfumes_at_a_time_however_many_calls_come_and_the_rest_with_later_calls() {
        rt::run_paused(async {
            let db = set_up();
            let ids = creeds(FIVE);
            let (asked, release) = pages_later(FIVE);
            let answer = batch(&ids, BASE, true).unwrap();
            assert!(answer.pending);
            assert_eq!(waiting(&answer), [true; 5]);
            // The first three, begun when the answer is given
            assert_eq!(ahead(), ids[..3]);
            // While they are read no other is begun, and none of them twice
            rt::settle().await;
            let again = batch(&[ids[4], ids[0], ids[0], ids[3]], BASE, true).unwrap();
            assert_eq!((waiting(&again), ahead()), (vec![true; 4], ids[..3].to_vec()));
            release.open();
            details_idle().await;
            assert_eq!((ahead(), last_parts(&asked)), (vec![], vec!["Un".to_owned(), "Deux".to_owned(), "Trois".to_owned()]));
            // The next call finds their notes (these pages list none) and reads the other two
            let later = batch(&ids, BASE, true).unwrap();
            assert!(later.pending);
            assert_eq!((waiting(&later), ahead()), (vec![false, false, false, true, true], ids[3..].to_vec()));
            details_idle().await;
            let last = batch(&ids, BASE, true).unwrap();
            assert!(!last.pending);
            assert_eq!(waiting(&last), [false; 5]);
            assert_eq!((asked.borrow().len(), saved(&db).len(), failed(), lines()), (5, 5, vec![], vec![]));
        });
    }

    #[test]
    fn begins_another_as_soon_as_one_of_the_three_has_ended() {
        rt::run_paused(async {
            set_up();
            let ids = creeds(FIVE);
            // The source's line is one request at a time: the first page comes, the second is held
            let (first, rest) = (Gate::new(), Gate::new());
            let (first_passed, rest_passed, page) = (first.clone(), rest.clone(), Rc::new(page_of(FIVE)));
            asks(move |url| {
                let (first, rest, page) = (first_passed.passed(), rest_passed.passed(), page.clone());
                async move {
                    if url.ends_with("/Un") {
                        first.await
                    } else {
                        rest.await
                    }
                    page(&url)
                }
            });
            batch(&ids, BASE, true).unwrap();
            assert_eq!(ahead(), ids[..3]);
            first.open();
            rt::settle().await;
            assert_eq!(ahead(), ids[1..3]);
            let answer = batch(&ids, BASE, true).unwrap();
            assert_eq!((waiting(&answer), ahead()), (vec![false, true, true, true, true], ids[1..4].to_vec()));
            rest.open();
            details_idle().await;
            assert_eq!(ahead(), [] as [i64; 0]);
        });
    }

    #[test]
    fn leaves_alone_a_perfume_whose_page_is_being_read_for_someone() {
        rt::run_paused(async {
            set_up();
            no_second_details();
            let ids = creeds(&FIVE[..1]);
            let (asked, release) = pages_later(FIVE);
            let opened = rt::Promise::new(detail(ids[0], BASE));
            rt::settle().await;
            let answer = batch(&ids, BASE, true).unwrap();
            assert_eq!((waiting(&answer), ahead()), (vec![true], vec![]));
            release.open();
            assert!(opened.await.is_ok());
            assert_eq!(waiting(&batch(&ids, BASE, true).unwrap()), [false]);
            assert_eq!(asked.borrow().len(), 1);
        });
    }

    #[test]
    fn remembers_for_a_quarter_of_an_hour_a_reading_that_failed_after_asking() {
        rt::run_paused(async {
            set_up();
            let ids = creeds(&FIVE[..1]);
            let id = ids[0];
            let asked = serves(|_| page_response(500, ""));
            batch(&ids, BASE, true).unwrap();
            assert_eq!(ahead(), [id]);
            details_idle().await;
            assert_eq!((ahead(), failed()), (vec![], vec![id]));
            let logged = lines();
            assert_eq!(logged.len(), 1);
            assert_eq!(logged[0].0, Level::Warn);
            assert!(logged[0].1.starts_with(&format!("Reading ahead the details of {id} failed: ")), "{}", logged[0].1);
            // Not read ahead again at the next calls...
            assert_eq!(waiting(&batch(&ids, BASE, true).unwrap()), [true]);
            rt::advance(15 * 60 * 1000 - 1).await;
            batch(&ids, BASE, true).unwrap();
            assert_eq!((ahead(), asked.borrow().len()), (vec![], 1));
            // ...until a quarter of an hour has passed
            rt::advance(1).await;
            batch(&ids, BASE, true).unwrap();
            assert_eq!(ahead(), [id]);
            details_idle().await;
            assert_eq!((asked.borrow().len(), failed(), lines().len()), (2, vec![id], 1));
            // (For tests: what failed is forgotten)
            forget_read_ahead();
            assert_eq!(failed(), [] as [i64; 0]);
            batch(&ids, BASE, true).unwrap();
            assert_eq!(ahead(), [id]);
            details_idle().await;
            assert_eq!(asked.borrow().len(), 3);
        });
    }

    #[test]
    fn begins_nothing_and_remembers_nothing_while_the_source_cannot_be_asked_in_the_background() {
        rt::run_paused(async {
            let db = set_up();
            let ids = creeds(FIVE);
            let asked = serves(page_of(FIVE));
            // The background's share of the minute is used up
            spend(&db, "first", 6, 0);
            let reads = budget_reads();
            let answer = batch(&ids, BASE, true).unwrap();
            // Whether the source can be asked is looked up once for the whole answer (its first window says no)
            assert_eq!(*reads.borrow(), 1);
            database::fail_never();
            rt::settle().await;
            assert_eq!(waiting(&answer), [true; 5]);
            assert_eq!((ahead(), failed(), lines(), asked.borrow().len()), (vec![], vec![], vec![], 0));
            // When it can be asked again the next call reads ahead: nothing held it back but the budget
            db.run("DELETE FROM upstream_requests", []).unwrap();
            batch(&ids, BASE, true).unwrap();
            assert_eq!(ahead(), ids[..3]);
            details_idle().await;
        });
    }

    #[test]
    fn begins_nothing_at_the_first_source_while_its_perfume_pages_rest() {
        rt::run_paused(async {
            let db = set_up();
            no_second_details();
            let faked = creed("Faked", "ee72f0");
            // Another perfume's page came twice under a perfume's name: perfume pages are left alone for a while
            serves(|_| page_response(200, creed_page("Foreign", "112233")));
            assert!(detail(faked, BASE).await.unwrap_err().is_source_busy());
            let ids = creeds(FIVE);
            // (The second source has none of them: nothing is read ahead from it either)
            for id in &ids {
                db.run("INSERT OR REPLACE INTO second_link (id, sid, path) VALUES (?, NULL, NULL)", [*id]).unwrap();
            }
            let asked = serves(page_of(FIVE));
            batch(&ids, BASE, true).unwrap();
            rt::settle().await;
            assert_eq!((ahead(), failed(), asked.borrow().len()), (vec![], vec![], 0));
            // Two minutes later they are read again
            rt::advance(2 * 60 * 1000).await;
            batch(&ids, BASE, true).unwrap();
            assert_eq!(ahead(), ids[..3]);
            details_idle().await;
            assert_eq!(asked.borrow().len(), 3);
        });
    }

    /// What the second source has stored of a perfume.
    fn second_stored(db: &Db, id: i64, data: &str) {
        db.run("INSERT OR REPLACE INTO second_detail (id, data) VALUES (?, ?)", (id, data)).unwrap();
    }

    const BERGAMOT: &str = r#"{"accords":[],"perfumers":[],"notes":{"top":["Bergamot"],"heart":[],"base":["Amber"]}}"#;

    /// A story drew a perfume's notes and the list said they were still to be read, for as
    /// long as the first source rested.
    #[test]
    fn gives_the_second_source_s_notes_while_the_first_rests_as_the_perfume_s_own_answer_does() {
        rt::run_paused(async {
            let db = set_up();
            let ids = creeds(&[("Both", "ee72e1"), ("Nothing", "ee72e2"), ("Noteless", "ee72e3"), ("Unreadable", "ee72e4")]);
            second_stored(&db, ids[0], BERGAMOT);
            second_stored(&db, ids[2], r#"{"accords":[],"perfumers":["Olivier Creed"]}"#);
            second_stored(&db, ids[3], r#"{"accords":[],"perfumers":[],"flatNotes":["Iris"],"empty":true}"#);
            db.run("INSERT OR REPLACE INTO second_link (id, sid, path) VALUES (?, NULL, NULL)", [ids[1]]).unwrap();
            let asked = serves(page_of(&[("Both", "ee72e1")]));
            source::upstream().rest("refusals", 60 * 60 * 1000, 60 * 60 * 1000).unwrap();
            let answer = batch(&ids, BASE, true).unwrap();
            // Only the notes there are: a perfume without any is still "not yet", never "none"
            assert_eq!((answer.pending, waiting(&answer)), (true, vec![false, true, true, true]));
            let own = detail(ids[0], BASE).await.unwrap();
            assert!(own.notes.is_some());
            assert_eq!(answer.items[0].notes, own.notes);
            assert_eq!((ahead(), failed(), asked.borrow().len()), (vec![], vec![], 0));
            // All of them answered: the last word for now
            assert!(!batch(&ids[..1], BASE, true).unwrap().pending);
            // Once the first source can be asked again its page is read, and counts
            rt::advance(60 * 60 * 1000).await;
            let after = batch(&ids[..1], BASE, true).unwrap();
            assert_eq!((waiting(&after), ahead()), (vec![true], ids[..1].to_vec()));
            details_idle().await;
            assert_eq!((waiting(&batch(&ids[..1], BASE, true).unwrap()), asked.borrow().len()), (vec![false], 1));
        });
    }

    #[test]
    fn waits_for_the_first_source_when_it_does_not_rest_but_its_background_share_is_used_up() {
        rt::run_paused(async {
            let db = set_up();
            let ids = creeds(&FIVE[..1]);
            second_stored(&db, ids[0], BERGAMOT);
            // Its page is moments away, and counts in the notes
            spend(&db, "first", 6, 0);
            assert_eq!((waiting(&batch(&ids, BASE, true).unwrap()), ahead()), (vec![true], vec![]));
        });
    }

    #[test]
    fn reads_ahead_from_the_second_source_while_the_first_rests() {
        rt::run_paused(async {
            let sources = sources();
            let [unread, nowhere] = ["Non Lu", "Nulle Part"].map(unpaged);
            let read = unpaged("Sans Notes");
            second_stored(&sources.db, read, r#"{"accords":[],"perfumers":["Olivier Creed"]}"#);
            sources.db.run("INSERT OR REPLACE INTO second_link (id, sid, path) VALUES (?, NULL, NULL)", [nowhere]).unwrap();
            source::upstream().rest("refusals", 60 * 60 * 1000, 60 * 60 * 1000).unwrap();
            // Only the one the second source may still say something of; the others wait for the first
            assert_eq!(waiting(&batch(&[read, nowhere, unread], BASE, true).unwrap()), [true; 3]);
            assert_eq!(ahead(), [unread]);
            details_idle().await;
            // The second was read (its house's listing has no such perfume), the first was not asked
            assert_eq!(second::linked(unread).unwrap(), second::Linked::Nowhere);
            assert_eq!(sources.asked().first, [] as [&str; 0]);
            assert_eq!((waiting(&batch(&[unread], BASE, true).unwrap()), ahead(), failed()), (vec![true], vec![], vec![]));
        });
    }

    /// An entry the name search gave: no page at the first source is known for it.
    fn unpaged(name: &str) -> i64 {
        catalog::insert_from_search(name, "Atelier Unique", None, None).unwrap()
    }

    #[test]
    fn goes_on_to_the_second_source_for_a_perfume_the_first_turns_out_not_to_have() {
        rt::run_paused(async {
            let sources = sources();
            let id = unpaged("Sans Page");
            // Its page is looked for at the first source, which has none: nothing to remember, nothing to log
            assert_eq!(waiting(&batch(&[id], BASE, true).unwrap()), [true]);
            assert_eq!(ahead(), [id]);
            details_idle().await;
            assert_eq!(sources.asked(), Asked::of(&["sans page atelier unique", "sans page"], &[]));
            assert!(catalog::missing_at_first(id).unwrap());
            assert_eq!(second::linked(id).unwrap(), second::Linked::Unknown);
            assert_eq!((failed(), lines()), (vec![], vec![]));
            // The next call reads the second source, which has no such perfume either
            assert_eq!(waiting(&batch(&[id], BASE, true).unwrap()), [true]);
            assert_eq!(ahead(), [id]);
            details_idle().await;
            // (It was read: its house's listing has no such perfume, which is now known)
            assert_eq!(second::linked(id).unwrap(), second::Linked::Nowhere);
            assert_eq!(sources.asked(), Asked::of(&["sans page atelier unique", "sans page"], &[]));
            // Then what the entry says is all there is
            assert_eq!(batch(&[id], BASE, true).unwrap().items[0], BatchItem { item: to_item(&row(id), BASE).unwrap(), notes: None, notes_pending: None });
            assert_eq!((ahead(), failed(), lines()), (vec![], vec![], vec![]));
        });
    }

    #[test]
    fn a_perfume_waiting_for_a_source_that_cannot_be_asked_takes_no_place_from_the_ones_after_it() {
        rt::run_paused(async {
            let sources = sources();
            // Three wait for the first source, whose background share is used up; two for the second
            let first: Vec<i64> = ["Un", "Deux", "Trois"].into_iter().map(unpaged).collect();
            let second: Vec<i64> = ["Quatre", "Cinq"].into_iter().map(unpaged).collect();
            for id in &second {
                catalog::mark_missing_at_first(*id).unwrap();
            }
            spend(&sources.db, "first", 6, 0);
            let all = [first.clone(), second.clone()].concat();
            assert_eq!(waiting(&batch(&all, BASE, true).unwrap()), [true; 5]);
            assert_eq!(ahead(), second);
            details_idle().await;
            assert_eq!(sources.asked().first, [] as [&str; 0]);
            // And the other way round: the second source's background share (4 in ten minutes) is used up
            db_cleared(&sources.db);
            spend(&sources.db, "second", 4, 0);
            let more: Vec<i64> = ["Six", "Sept"].into_iter().map(unpaged).collect();
            for id in &more {
                catalog::mark_missing_at_first(*id).unwrap();
            }
            let all = [more.clone(), first.clone()].concat();
            assert_eq!(waiting(&batch(&all, BASE, true).unwrap()), [true; 5]);
            assert_eq!(ahead(), first);
            details_idle().await;
            assert_eq!((failed(), lines()), (vec![], vec![]));
        });
    }

    fn db_cleared(db: &Db) {
        db.run("DELETE FROM upstream_requests", []).unwrap();
    }

    #[test]
    fn forgets_the_failures_that_hold_nothing_back_any_more_once_more_than_five_thousand_are_remembered() {
        rt::run_paused(async {
            set_up();
            let now = clock::now_ms();
            READ_AHEAD_FAILED_AT.with_borrow_mut(|failed| failed.extend((1..=5000).map(|id| (id, now - READ_AHEAD_AGAIN_MS))));
            batch(&[], BASE, true).unwrap();
            assert_eq!(failed().len(), 5000);
            // One more: the old ones go, the one that still holds its perfume back stays
            READ_AHEAD_FAILED_AT.with_borrow_mut(|failed| failed.insert(5001, now - READ_AHEAD_AGAIN_MS + 1));
            batch(&[], BASE, false).unwrap();
            assert_eq!(failed().len(), 5001);
            batch(&[], BASE, true).unwrap();
            assert_eq!(failed(), [5001]);
        });
    }
}

mod details_idle {
    use super::*;

    #[test]
    fn is_over_without_waiting_when_nothing_is_being_read() {
        rt::run_paused(async {
            set_up();
            let began = clock::now_ms();
            super::super::details_idle().await;
            assert_eq!(clock::now_ms(), began);
        });
    }

    #[test]
    fn waits_for_every_reading_ahead_and_otherwise_and_for_what_a_failed_one_makes_whoever_joined_it_ask() {
        rt::run_paused(async {
            let db = set_up();
            no_second_details();
            let ids = creeds(&[("Idle", "ee7301"), ("Other", "ee7302")]);
            // The first request for a page gets an error page, once the gate is opened; the later ones get the page
            let gate = Gate::new();
            let (passed, pages, page) = (gate.clone(), Rc::new(RefCell::new(0)), Rc::new(page_of(&[("Idle", "ee7301"), ("Other", "ee7302")])));
            let asked = asks(move |url| {
                let nth = pages.replace_with(|n| *n + 1);
                let (passed, page) = (passed.passed(), page.clone());
                async move {
                    passed.await;
                    if nth == 0 { page_response(500, "") } else { page(&url) }
                }
            });
            batch(&ids[..1], BASE, true).unwrap();
            rt::settle().await;
            // Someone opens the perfume being read ahead, and another one
            let opened = [rt::Promise::new(detail(ids[0], BASE)), rt::Promise::new(detail(ids[1], BASE))];
            rt::settle().await;
            gate.open();
            super::super::details_idle().await;
            // The reading ahead failed (remembered), the one who joined it asked for themselves, the other was read
            assert_eq!((ahead(), failed(), details::detail_loads().len()), (vec![], vec![ids[0]], 0));
            assert_eq!((pages_of(&asked, "Idle"), pages_of(&asked, "Other"), saved(&db).len()), (2, 1, 2));
            for opened in opened {
                assert!(opened.await.is_ok());
            }
        });
    }
}

mod what_an_answer_asks_of_the_store {
    use std::collections::BTreeMap;

    use super::*;

    /// Every statement made from here on, by the table it reads.
    fn statements() -> Rc<RefCell<BTreeMap<String, usize>>> {
        let made = Rc::new(RefCell::new(BTreeMap::new()));
        let seen = made.clone();
        database::fail_when(move |sql| {
            let table = sql.split_once("FROM ").map_or(sql, |(_, rest)| rest).split_whitespace().next().unwrap_or_default();
            *seen.borrow_mut().entry(table.to_owned()).or_insert(0) += 1;
            None
        });
        made
    }

    fn counted(made: &RefCell<BTreeMap<String, usize>>) -> Vec<(String, usize)> {
        std::mem::take(&mut *made.borrow_mut()).into_iter().collect()
    }

    /// A list of fifty perfumes on a screen: read in a single batched query, with or without notes.
    #[test]
    fn is_one_query_for_a_whole_batch_with_or_without_notes() {
        rt::run_paused(async {
            let db = set_up();
            let ids: Vec<i64> = (0..50).map(|i| creed(&format!("N{i}"), &format!("ab{i:04}"))).collect();
            for i in 0..50 {
                db.run(
                    "INSERT INTO perfumes (brand, name, url, notes_top, notes_heart, notes_base, scraped_at) VALUES ('Creed', ?, ?, '[\"Bergamot\"]', '[\"Iris\"]', '[\"Musk\"]', datetime('now'))",
                    (format!("N{i}"), format!("https://www.parfumo.com/Perfumes/Creed/N{i}")),
                )
                .unwrap();
            }
            let made = statements();
            let answer = batch(&ids, BASE, false).unwrap();
            assert_eq!((answer.items.len(), answer.pending), (50, false));
            assert_eq!(counted(&made).iter().map(|(_, n)| *n).sum::<usize>(), 1);
            let answer = batch(&ids, BASE, true).unwrap();
            assert_eq!((answer.items.len(), answer.pending, answer.items.iter().filter(|item| item.notes.is_some()).count()), (50, false, 50));
            assert_eq!(counted(&made).iter().map(|(_, n)| *n).sum::<usize>(), 1);
            database::fail_never();
        });
    }
}
