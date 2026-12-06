use std::cell::RefCell;
use std::rc::Rc;

use super::super::details::kit::*;
use super::*;
use crate::catalog::upstream::transport;
use crate::config::Config;
use crate::errors::SOURCE_BUSY;
use crate::logger::Level;
use crate::{clock, database};

const SECOND: i64 = 1000;
const MINUTE: i64 = 60 * SECOND;

/// When each step of the enrichment was begun from now on, in milliseconds from now (a
/// step begins by looking for a perfume whose photo is to be chosen).
fn steps() -> Rc<RefCell<Vec<i64>>> {
    let (began, steps) = (clock::now_ms(), Rc::new(RefCell::new(Vec::new())));
    let seen = steps.clone();
    database::fail_when(move |sql| {
        if sql.starts_with("SELECT c.id FROM catalog c") && sql.contains("l.photo IS NULL") {
            seen.borrow_mut().push(clock::now_ms() - began);
        }
        None
    });
    steps
}

/// The page of a ranking an address is of: "unisex 1", "mens 3".
fn page_of(url: &str) -> Option<(usize, String)> {
    let category = ["g_u=1", "g_m=1", "g_f=1"].iter().position(|mark| url.contains(mark))?;
    let page: usize = url.split("current_page=").nth(1).map_or(1, |page| page.parse().unwrap());
    Some((category * 10 + page, format!("{} {page}", SEED_CATEGORIES[category])))
}

/// From now on the first source lists one perfume of its own on every page of a ranking
/// (an error page for the pages in `broken`). When each page was asked, in milliseconds
/// from now.
fn rankings_listed(broken: &'static [&'static str]) -> Rc<RefCell<Vec<(i64, String)>>> {
    let (began, asked) = (clock::now_ms(), Rc::new(RefCell::new(Vec::new())));
    let seen = asked.clone();
    transport::stand_in(move |url: String, _| {
        let res = match page_of(&url) {
            Some((nth, page)) => {
                seen.borrow_mut().push((clock::now_ms() - began, page.clone()));
                if broken.contains(&page.as_str()) {
                    answered(500, "")
                } else {
                    answered(200, card(&format!("maison/{}", page.replace(' ', "-")), &page, "Maison", &format!("ab{nth:04}")))
                }
            }
            None => answered(404, ""),
        };
        async move { res }
    });
    asked
}

fn at(times: &[(i64, &str)]) -> Vec<(i64, String)> {
    times.iter().map(|(at, page)| (*at, (*page).to_owned())).collect()
}

/// The lines logged since the last look about the filling of the catalog.
fn seeding_lines() -> Vec<(Level, String)> {
    crate::logger::captured().into_iter().filter(|(_, line)| line.starts_with("Seeding ") || line.starts_with("Catalog seeded")).collect()
}

/// These pages of the rankings are stored already, each with this one perfume.
fn lists_kept(pages: &[(&str, i64)]) {
    let known = held("maison/known", "Known", "Maison", More::default());
    for (category, page) in pages {
        catalog::set_list(&format!("rank:{category}:{page}:all:all"), &[known]).unwrap();
    }
}

mod the_enrichment {
    use super::*;

    #[test]
    fn makes_its_first_step_twenty_seconds_after_the_start_and_one_every_half_hour_while_nothing_is_left_to_do() {
        rt::run_paused(async {
            set_up();
            let steps = steps();
            start_enrichment();
            rt::advance(19_999).await;
            assert_eq!(*steps.borrow(), [] as [i64; 0]);
            rt::advance(1).await;
            assert_eq!(*steps.borrow(), [20 * SECOND]);
            rt::advance(30 * 60 * 1000 - 1).await;
            assert_eq!(steps.borrow().len(), 1);
            rt::advance(1).await;
            assert_eq!(*steps.borrow(), [20 * SECOND, 20 * SECOND + 30 * MINUTE]);
            rt::advance(30 * 60 * 1000).await;
            assert_eq!(*steps.borrow(), [20 * SECOND, 20 * SECOND + 30 * MINUTE, 20 * SECOND + 60 * MINUTE]);
        });
    }

    #[test]
    fn makes_the_next_step_two_minutes_later_while_the_second_source_cannot_be_asked() {
        rt::run_paused(async {
            let sources = sources();
            // A perfume to link, whose house's listing would have to be asked for; the background's share
            // of the second source (4 in ten minutes) is used up
            catalog::insert_from_search("Attente", "Atelier Unique", None, None).unwrap();
            spend(&sources.db, "second", 4, 0);
            let steps = steps();
            start_enrichment();
            rt::advance(5 * 60 * 1000).await;
            assert_eq!(*steps.borrow(), [20 * SECOND, 20 * SECOND + 2 * MINUTE, 20 * SECOND + 4 * MINUTE]);
        });
    }

    #[test]
    fn makes_the_next_step_three_seconds_after_one_that_did_something() {
        rt::run_paused(async {
            sources();
            // Two perfumes of two houses to link: a request each, then nothing is left to do
            let first = catalog::insert_from_search("Premier", "Atelier Unique", None, None).unwrap();
            let second = catalog::insert_from_search("Second", "Maison Autre", None, None).unwrap();
            let steps = steps();
            start_enrichment();
            rt::advance(20_000).await;
            assert_eq!(*steps.borrow(), [20 * SECOND]);
            rt::advance(2999).await;
            assert_eq!(steps.borrow().len(), 1);
            rt::advance(1).await;
            assert_eq!(*steps.borrow(), [20 * SECOND, 23 * SECOND]);
            rt::advance(30 * 60 * 1000 + 3000).await;
            assert_eq!(*steps.borrow(), [20 * SECOND, 23 * SECOND, 26 * SECOND, 26 * SECOND + 30 * MINUTE]);
            assert!(crate::catalog::second::linked(first).unwrap().is_known() && crate::catalog::second::linked(second).unwrap().is_known());
        });
    }

    #[test]
    fn makes_the_next_step_half_a_minute_after_a_photo_was_chosen() {
        rt::run_paused(async {
            let db = set_up();
            // A linked perfume with a cut-out, whose photo is not chosen yet; neither photo can be had
            let id = creed("Chosen", "ee8101");
            db.run("INSERT INTO second_link (id, sid, path, photo, checked_at) VALUES (?, 77, '/perfume/Creed/Chosen-77.html', NULL, datetime('now'))", [id])
                .unwrap();
            catalog::set_image_meta(id, None, None, None, None).unwrap();
            serves(|_| page_response(404, ""));
            super::super::photos::tests::serve(None, None);
            let steps = steps();
            start_enrichment();
            rt::advance(20_000).await;
            assert_eq!(*steps.borrow(), [20 * SECOND]);
            rt::advance(29_999).await;
            assert_eq!(steps.borrow().len(), 1);
            rt::advance(1).await;
            assert_eq!(*steps.borrow(), [20 * SECOND, 50 * SECOND]);
        });
    }
}

mod a_catalog_filled_from_the_rankings {
    use super::*;

    #[test]
    fn is_left_alone_when_it_holds_three_hundred_perfumes() {
        rt::run_paused(async {
            let db = set_up();
            let asked = rankings_listed(&[]);
            db.transaction(|| (0..299).try_for_each(|n| catalog::insert_from_search(&format!("Parfum {n}"), "Maison", None, None).map(drop))).unwrap();
            assert_eq!(catalog::count().unwrap(), 299);
            // One short of three hundred: filled
            let filling = rt::Promise::new(fill_from_rankings());
            rt::settle().await;
            assert_eq!(*asked.borrow(), at(&[(0, "unisex 1")]));
            drop(filling);
            let began = clock::now_ms();
            assert_eq!(catalog::count().unwrap(), 300);
            assert_eq!(futures::FutureExt::now_or_never(fill_from_rankings()), Some(Ok(())));
            assert_eq!((asked.borrow().len(), clock::now_ms()), (1, began));
            assert_eq!(seeding_lines(), []);
        });
    }

    #[test]
    fn asks_for_a_page_every_eight_seconds_in_the_background_and_stops_when_the_source_cannot_be_asked() {
        rt::run_paused(async {
            set_up();
            let asked = rankings_listed(&[]);
            let began = clock::now_ms();
            assert_eq!(fill_from_rankings().await, Ok(()));
            // Six pages, eight seconds apart; the seventh comes within the minute of the first, and the
            // background's share of the first source is six requests a minute. (A real request takes its
            // time: where a page takes two seconds and more, the seventh is a minute after the first.)
            assert_eq!(
                *asked.borrow(),
                at(&[(0, "unisex 1"), (8000, "unisex 2"), (16_000, "unisex 3"), (24_000, "unisex 4"), (32_000, "unisex 5"), (40_000, "mens 1")])
            );
            assert_eq!(clock::now_ms() - began, 48_000);
            assert_eq!(seeding_lines(), [(Level::Warn, format!("Seeding mens page 2 failed: {SOURCE_BUSY}"))]);
            assert_eq!(catalog::count().unwrap(), 6);
            // Each page is kept as the list it is
            assert_eq!(catalog::get_list("rank:mens:1:all:all").unwrap().unwrap().ids.len(), 1);
        });
    }

    #[test]
    fn stops_at_once_when_the_source_cannot_be_asked_at_the_start() {
        rt::run_paused(async {
            let db = set_up();
            let asked = rankings_listed(&[]);
            spend(&db, "first", 6, 0);
            let began = clock::now_ms();
            assert_eq!(fill_from_rankings().await, Ok(()));
            assert_eq!((asked.borrow().len(), clock::now_ms() - began), (0, 0));
            assert_eq!(seeding_lines(), [(Level::Warn, format!("Seeding unisex page 1 failed: {SOURCE_BUSY}"))]);
        });
    }

    #[test]
    fn goes_through_five_pages_of_three_rankings_pausing_after_each_whether_or_not_the_source_was_asked() {
        rt::run_paused(async {
            set_up();
            // Nine of the fifteen lists are stored: they cost the source nothing
            lists_kept(&[("unisex", 2), ("unisex", 3), ("unisex", 4), ("unisex", 5), ("mens", 1), ("mens", 2), ("mens", 3), ("mens", 4), ("mens", 5)]);
            let asked = rankings_listed(&[]);
            let began = clock::now_ms();
            assert_eq!(fill_from_rankings().await, Ok(()));
            assert_eq!(
                *asked.borrow(),
                at(&[(0, "unisex 1"), (80_000, "womens 1"), (88_000, "womens 2"), (96_000, "womens 3"), (104_000, "womens 4"), (112_000, "womens 5")])
            );
            assert_eq!(clock::now_ms() - began, 120_000);
            assert_eq!(seeding_lines(), [(Level::Info, "Catalog seeded: 7 perfumes".to_owned())]);
        });
    }

    #[test]
    fn goes_on_after_a_page_that_failed_otherwise_and_says_so() {
        rt::run_paused(async {
            set_up();
            lists_kept(&[
                ("unisex", 4),
                ("unisex", 5),
                ("mens", 1),
                ("mens", 2),
                ("mens", 3),
                ("mens", 4),
                ("mens", 5),
                ("womens", 1),
                ("womens", 2),
                ("womens", 3),
                ("womens", 4),
                ("womens", 5),
            ]);
            let asked = rankings_listed(&["unisex 2"]);
            let began = clock::now_ms();
            assert_eq!(fill_from_rankings().await, Ok(()));
            assert_eq!(*asked.borrow(), at(&[(0, "unisex 1"), (8000, "unisex 2"), (16_000, "unisex 3")]));
            assert_eq!(clock::now_ms() - began, 120_000);
            let lines = seeding_lines();
            assert_eq!(lines.len(), 2);
            assert_eq!(lines[0].0, Level::Warn);
            assert!(lines[0].1.starts_with("Seeding unisex page 2 failed: "), "{}", lines[0].1);
            assert_eq!(lines[1], (Level::Info, "Catalog seeded: 3 perfumes".to_owned()));
        });
    }
}

mod the_start {
    use super::*;

    #[test]
    fn starts_the_enrichment_and_fills_the_catalog() {
        rt::run_paused(async {
            set_up();
            let (steps, asked) = (steps(), rankings_listed(&[]));
            let seeding = rt::Promise::new(seed());
            rt::advance(19_999).await;
            assert_eq!(*steps.borrow(), [] as [i64; 0]);
            rt::advance(1).await;
            assert_eq!(steps.borrow().first(), Some(&(20 * SECOND)));
            assert_eq!(*asked.borrow(), at(&[(0, "unisex 1"), (8000, "unisex 2"), (16_000, "unisex 3")]));
            rt::advance(28_000).await;
            assert_eq!(seeding.peek(), Some(Ok(())));
            assert_eq!(asked.borrow().len(), 6);
        });
    }

    #[test]
    fn does_not_start_the_enrichment_when_the_second_source_is_switched_off() {
        rt::run_paused(async {
            set_up();
            crate::config::set(Config { second_source: false, ..Config::defaults() });
            let (steps, asked) = (steps(), rankings_listed(&[]));
            let seeding = rt::Promise::new(seed());
            rt::advance(60 * 60 * 1000).await;
            assert_eq!(*steps.borrow(), [] as [i64; 0]);
            assert_eq!(seeding.peek(), Some(Ok(())));
            assert_eq!(asked.borrow().len(), 6);
        });
    }
}
