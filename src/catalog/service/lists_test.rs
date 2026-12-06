use std::cell::RefCell;
use std::rc::Rc;

use futures::FutureExt;

use super::super::details::kit::*;
use super::*;
use crate::catalog::upstream::{PageResponse, transport};
use crate::database::{self, Db};
use crate::errors::Error;
use crate::logger::Level;
use crate::{clock, rt};

fn names(rows: &[CatalogRow]) -> Vec<&str> {
    rows.iter().map(|row| row.name.as_str()).collect()
}

/// The list stored under `key`: the names of its entries.
fn stored(key: &str) -> Option<Vec<String>> {
    let hit = catalog::get_list(key).unwrap()?;
    Some(catalog::get_by_ids(&hit.ids).unwrap().into_iter().map(|row| row.name).collect())
}

/// The list stored under `key` was read `hours` ago.
fn aged(db: &Db, key: &str, hours: i64) {
    assert_eq!(db.run(&format!("UPDATE list_cache SET fetched_at = datetime('now', '-{hours} hours') WHERE key = ?"), [key]).unwrap(), 1);
}

fn refreshing() -> Vec<String> {
    LIST_REFRESHING.with_borrow(|refreshing| refreshing.iter().cloned().collect())
}

/// The lines logged since the last look about a list's refresh.
fn refresh_lines() -> Vec<(Level, String)> {
    crate::logger::captured().into_iter().filter(|(_, line)| line.starts_with("List refresh ")).collect()
}

/// From now on the first source answers every request with `body()`, once `gate` is
/// opened. How many were asked.
fn listed_later(body: impl Fn() -> String + 'static) -> (Rc<RefCell<usize>>, rt::Resolve<()>) {
    let (open, opened) = rt::deferred();
    let opened = opened.shared();
    let asked = Rc::new(RefCell::new(0));
    let seen = asked.clone();
    transport::stand_in(move |_, _| {
        *seen.borrow_mut() += 1;
        let (opened, body) = (opened.clone(), body());
        async move {
            opened.await;
            Ok(PageResponse { status: 200, body, redirect: String::new() })
        }
    });
    (asked, open)
}

// ---------- the Jest test of tests/catalog/service.test.ts ----------

mod perfumes_found_through_the_second_sources_search {
    use super::*;

    #[test]
    fn a_houses_perfumes_are_asked_for_under_its_page_address_which_its_name_does_not_always_give() {
        rt::run_paused(async {
            let sources = sources();
            held("maison-slug/one", "One", "Maison Slüg", More::default());
            sources.house("maison-slug", card("maison-slug/two", "Two", "Maison Slüg", "ab8101"));
            assert_eq!(names(&brand("Maison Slüg", 1).await.unwrap()), ["Two"]);
            assert_eq!(sources.asked().first, ["house:maison-slug"]);
            // A house the catalog has no perfume of: the address is made from the name, as before
            let _ = brand("Never Seen", 1).await;
            assert_eq!(sources.asked().first, ["house:maison-slug", "house:Never_Seen"]);
        });
    }
}

// ---------- added: what no Jest test pins ----------

mod a_list {
    use super::*;

    #[test]
    fn is_read_once_kept_under_its_key_and_answered_from_the_store_after_that() {
        rt::run_paused(async {
            let sources = sources();
            sources.house("Maison_X", [card("maison-x/un", "Un", "Maison X", "ab9101"), card("maison-x/deux", "Deux", "Maison X", "ab9102")].concat());
            assert_eq!(stored("brand:maison x:1"), None);
            assert_eq!(names(&brand("Maison X", 1).await.unwrap()), ["Un", "Deux"]);
            assert_eq!(stored("brand:maison x:1").unwrap(), ["Un", "Deux"]);
            // Stored: answered when asked, without waiting, however the house is written
            let again = brand("  maison x ", 1).now_or_never().unwrap().unwrap();
            assert_eq!(names(&again), ["Un", "Deux"]);
            assert_eq!(sources.asked().first, ["house:Maison_X"]);
            // Another page of the listing is another list (asked for where the house's perfumes now in the catalog say its page is)
            sources.house("maison-x", card("maison-x/trois", "Trois", "Maison X", "ab9103"));
            assert_eq!(names(&brand("Maison X", 2).await.unwrap()), ["Trois"]);
            assert_eq!(stored("brand:maison x:2").unwrap(), ["Trois"]);
            assert_eq!(sources.asked().first, ["house:Maison_X", "house:maison-x"]);
            assert_eq!(refreshing(), [] as [&str; 0]);
        });
    }

    #[test]
    fn that_came_empty_is_not_kept_and_is_asked_for_again() {
        rt::run_paused(async {
            let sources = sources();
            assert_eq!(names(&brand("Maison Vide", 1).await.unwrap()), [] as [&str; 0]);
            assert_eq!(catalog::get_list("brand:maison vide:1").unwrap(), None);
            sources.house("Maison_Vide", card("maison-vide/un", "Un", "Maison Vide", "ab9201"));
            assert_eq!(names(&brand("Maison Vide", 1).await.unwrap()), ["Un"]);
            assert_eq!(sources.asked().first, ["house:Maison_Vide", "house:Maison_Vide"]);
        });
    }

    #[test]
    fn that_cannot_be_read_now_fails_for_whoever_asked_and_nothing_is_kept() {
        rt::run_paused(async {
            let sources = sources();
            spend(&sources.db, "first", 12, 0);
            assert!(brand("Maison X", 1).await.unwrap_err().is_source_busy());
            assert_eq!(catalog::get_list("brand:maison x:1").unwrap(), None);
            // What the store fails with is the answer, at once
            database::fail_when(|sql| sql.contains("FROM list_cache").then(database::busy));
            assert!(brand("Maison X", 1).now_or_never().unwrap().unwrap_err().is_database_busy());
            database::fail_never();
            assert_eq!(sources.asked().first, [] as [&str; 0]);
            assert_eq!(refresh_lines(), []);
        });
    }

    #[test]
    fn of_a_ranking_is_kept_under_all_that_was_asked_and_read_for_whom_it_is_asked() {
        rt::run_paused(async {
            let db = set_up();
            let asked = serves(|_| page_response(200, card("maison-x/un", "Un", "Maison X", "ab9301")));
            assert_eq!(names(&rankings("mens", 2, "discontinued", "limited", Urgency::Waiting).await.unwrap()), ["Un"]);
            assert_eq!(stored("rank:mens:2:discontinued:limited").unwrap(), ["Un"]);
            assert_eq!(*asked.borrow(), ["https://www.parfumo.com/s_perfumes_x.php?in=1&g_m=1&s_1=1&e_1=1&o=nr_desc&current_page=2"]);
            // In the background a list is read only from the background's share of the source
            spend(&db, "first", 6, 0);
            assert!(rankings("womens", 1, "all", "all", Urgency::Background).await.unwrap_err().is_source_busy());
            assert_eq!(names(&rankings("womens", 1, "all", "all", Urgency::Waiting).await.unwrap()), ["Un"]);
            assert_eq!(asked.borrow().len(), 2);
            assert_eq!(stored("rank:womens:1:all:all").unwrap(), ["Un"]);
        });
    }
}

mod an_old_list {
    use super::*;

    const KEY: &str = "brand:maison x:1";

    /// The house's list as stored from a first reading: one perfume.
    async fn kept(sources: &Sources) {
        sources.house("Maison_X", card("maison-x/un", "Un", "Maison X", "ab9401"));
        assert_eq!(names(&brand("Maison X", 1).await.unwrap()), ["Un"]);
    }

    #[test]
    fn is_fresh_for_twelve_hours() {
        rt::run_paused(async {
            let sources = sources();
            kept(&sources).await;
            aged(&sources.db, KEY, 11);
            brand("Maison X", 1).await.unwrap();
            rt::settle().await;
            assert_eq!(sources.asked().first.len(), 1);
            aged(&sources.db, KEY, 13);
            brand("Maison X", 1).await.unwrap();
            rt::settle().await;
            assert_eq!(sources.asked().first.len(), 2);
        });
    }

    #[test]
    fn is_answered_from_the_store_and_refreshed_in_the_background_once_however_many_ask_meanwhile() {
        rt::run_paused(async {
            let sources = sources();
            kept(&sources).await;
            aged(&sources.db, KEY, 13);
            let (asked, open) =
                listed_later(|| [card("maison-x/deux", "Deux", "Maison X", "ab9402"), card("maison-x/un", "Un", "Maison X", "ab9401")].concat());
            let began = clock::now_ms();
            // Answered when asked, from what is stored; the refresh is under way from the call on
            assert_eq!(names(&brand("Maison X", 1).now_or_never().unwrap().unwrap()), ["Un"]);
            assert_eq!(refreshing(), [KEY]);
            rt::settle().await;
            assert_eq!(*asked.borrow(), 1);
            // Another caller meanwhile: the same answer, and no second refresh
            assert_eq!(names(&brand("Maison X", 1).now_or_never().unwrap().unwrap()), ["Un"]);
            rt::settle().await;
            assert_eq!((*asked.borrow(), refreshing()), (1, vec![KEY.to_owned()]));
            assert_eq!(stored(KEY).unwrap(), ["Un"]);
            // The listing comes: the list is as the source has it now, and may be refreshed again when it is old
            open.resolve(());
            rt::settle().await;
            assert_eq!(refreshing(), [] as [&str; 0]);
            assert_eq!(stored(KEY).unwrap(), ["Deux", "Un"]);
            assert_eq!(names(&brand("Maison X", 1).now_or_never().unwrap().unwrap()), ["Deux", "Un"]);
            rt::settle().await;
            assert_eq!((*asked.borrow(), clock::now_ms()), (1, began));
            assert_eq!(refresh_lines(), []);
        });
    }

    #[test]
    fn stays_as_it_is_when_its_refresh_fails_which_is_logged_by_whoever_started_it() {
        rt::run_paused(async {
            let sources = sources();
            kept(&sources).await;
            aged(&sources.db, KEY, 13);
            let asked = serves(|_| page_response(500, ""));
            assert_eq!(names(&brand("Maison X", 1).await.unwrap()), ["Un"]);
            rt::settle().await;
            let lines = refresh_lines();
            assert_eq!(lines.len(), 1);
            assert_eq!(lines[0].0, Level::Warn);
            assert!(lines[0].1.starts_with(&format!("List refresh {KEY} failed: ")), "{}", lines[0].1);
            assert_eq!((refreshing().len(), asked.borrow().len()), (0, 1));
            assert_eq!(stored(KEY).unwrap(), ["Un"]);
            // Still old: the next caller starts the next refresh
            brand("Maison X", 1).await.unwrap();
            rt::settle().await;
            assert_eq!(asked.borrow().len(), 2);
        });
    }

    #[test]
    fn is_left_for_later_without_a_word_while_the_source_cannot_be_asked() {
        rt::run_paused(async {
            let sources = sources();
            kept(&sources).await;
            aged(&sources.db, KEY, 13);
            // The background's share of the minute is used up
            spend(&sources.db, "first", 6, 0);
            assert_eq!(names(&brand("Maison X", 1).await.unwrap()), ["Un"]);
            rt::settle().await;
            assert_eq!((refresh_lines(), refreshing().len(), sources.asked().first.len()), (vec![], 0, 1));
        });
    }

    #[test]
    fn is_answered_all_the_same_when_its_refresh_fails_before_the_source_is_asked() {
        rt::run_paused(async {
            let sources = sources();
            kept(&sources).await;
            aged(&sources.db, KEY, 13);
            // Where the house's page is cannot be read from the catalog
            database::fail_when(|sql| sql.starts_with("SELECT brand, path FROM catalog").then(|| Error::new("no such column")));
            assert_eq!(names(&brand("Maison X", 1).now_or_never().unwrap().unwrap()), ["Un"]);
            database::fail_never();
            assert_eq!(refreshing(), [KEY]);
            rt::settle().await;
            assert_eq!(refresh_lines(), [(Level::Warn, format!("List refresh {KEY} failed: no such column"))]);
            assert_eq!((refreshing().len(), sources.asked().first.len()), (0, 1));
        });
    }

    #[test]
    fn keeps_what_it_had_when_the_source_lists_nothing_now() {
        rt::run_paused(async {
            let sources = sources();
            kept(&sources).await;
            aged(&sources.db, KEY, 13);
            sources.house("Maison_X", "<html></html>".to_owned());
            brand("Maison X", 1).await.unwrap();
            rt::settle().await;
            assert_eq!(sources.asked().first.len(), 2);
            assert_eq!((stored(KEY).unwrap(), refreshing().len(), refresh_lines()), (vec!["Un".to_owned()], 0, vec![]));
        });
    }
}
