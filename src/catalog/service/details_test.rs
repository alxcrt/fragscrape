use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::future::Future;
use std::rc::Rc;

use futures::future::join_all;
use serde_json::Value;

use super::kit::*;
use super::*;
use crate::catalog::second::Accord;
use crate::catalog::source::ListingItem;
use crate::catalog::upstream::PageResponse;
use crate::catalog::upstream::Reading;
use crate::database::Db;
use crate::logger::Level;
use crate::{clock, database, js};

const WAITING: Urgency = Urgency::Waiting;
const BACKGROUND: Urgency = Urgency::Background;

fn status_of<T>(answer: &Result<T>) -> Option<u16> {
    answer.as_ref().err().and_then(Error::status)
}

/// A request to the first source that is no perfume's, for someone waiting.
fn other_request(name: &str) -> impl Future<Output = Result<PageResponse>> + use<> {
    source::upstream().get(&format!("https://www.parfumo.com/{name}"), WAITING, None)
}

/// A perfume opened: the answer goes on to its end whether or not the test waits for it yet.
fn opened(id: i64) -> rt::Promise<Result<Detail>> {
    rt::Promise::new(detail(id, BASE))
}

/// What every test here starts from (`beforeEach`): the Jest file's database, no
/// details from the second source, and the similar perfumes as they are stored.
fn start() -> Rc<Db> {
    let db = set_up_as_jest();
    no_second_details();
    db
}

/// The source answers each perfume page only once the gate is opened: two askers meet while it is being read.
fn answer_later(name: &'static str, key: &'static str) -> (Rc<RefCell<Vec<String>>>, Gate) {
    let gate = Gate::new();
    let passed = gate.clone();
    let asked = asks(move |_| {
        let passed = passed.passed();
        async move {
            passed.await;
            page_response(200, creed_page(name, key))
        }
    });
    (asked, gate)
}

async fn best_match(text: &str) -> Option<i64> {
    super::super::r#match(text, 5).await.unwrap().first().map(|best| best.row.id)
}

// ---------- the Jest tests of tests/catalog/service.test.ts ----------

mod perfumes_found_through_the_second_sources_search {
    use super::*;

    mod when_opened {
        use super::*;

        /// A perfume the catalog knows from the search alone (filed under its house as the catalog has it, if it does)
        async fn found(sources: &Sources, id: i64, name: &str, brand: &str, year: Option<i64>) -> i64 {
            sources.answers(&name.to_lowercase(), vec![hit(id, name, brand, year)]);
            let first = super::super::super::super::autocomplete(&name.to_lowercase(), 8, None).await.unwrap().remove(0);
            assert_eq!((first.row.name.as_str(), first.row.path.as_deref()), (name, None));
            sources.forget_asked();
            first.row.id
        }

        #[test]
        fn finds_its_page_at_the_first_source_under_the_houses_name_as_written_there() {
            rt::run_paused(async {
                let sources = sources();
                held("quarzo/another", "Another One", "Quarzo", More::default());
                let id = found(&sources, 701, "Nerium", "Quarzo Perfumes", None).await;
                sources.lists("nerium quarzo", card("quarzo/nerium", "Nerium", "Quarzo", "dd4444"));
                sources.page("quarzo/nerium", perfume_page("Nerium", "Quarzo", "dd4444"));
                detail(id, BASE).await.unwrap();
                // One search (the first source matches whole phrases: the longer house name would find nothing), then the page
                assert_eq!(sources.asked().first, ["nerium quarzo", "page:quarzo/nerium"]);
                // The same entry, now the first source's too
                let entry = row(id);
                assert_eq!(
                    (entry.path.as_deref(), entry.name.as_str(), entry.brand.as_str(), entry.media_key.as_deref()),
                    (Some("quarzo/nerium"), "Nerium", "Quarzo", Some("dd4444"))
                );
                assert_eq!(named(&sources.db, "Nerium").len(), 1);
                assert_eq!(saved(&sources.db).len(), 1);
            });
        }

        #[test]
        fn finds_it_by_its_name_alone_when_the_house_is_written_differently_and_the_catalog_has_none_of_its_perfumes() {
            rt::run_paused(async {
                let sources = sources();
                let id = found(&sources, 711, "Nuit de Velours", "Paco Rabanne", None).await;
                sources.lists("nuit de velours", card("rabanne/nuit-de-velours", "Nuit de Velours", "Rabanne", "ab7777"));
                sources.page("rabanne/nuit-de-velours", perfume_page("Nuit de Velours", "Rabanne", "ab7777"));
                detail(id, BASE).await.unwrap();
                assert_eq!(sources.asked().first, ["nuit de velours paco rabanne", "nuit de velours", "page:rabanne/nuit-de-velours"]);
                assert_eq!((row(id).path.as_deref(), row(id).brand.as_str()), (Some("rabanne/nuit-de-velours"), "Rabanne"));
            });
        }

        #[test]
        fn finds_it_on_the_houses_own_page_when_the_first_source_spells_the_name_a_letter_differently() {
            rt::run_paused(async {
                let sources = sources();
                held("maison-lagune/other-one", "Other One", "Maison Lagune", More::default());
                let id = found(&sources, 721, "Tonkextasy", "Maison Lagune – Officine Profumi", Some(2021)).await;
                sources.house("maison-lagune", card_of("maison-lagune/tonkexstasy", "Tonkexstasy", "Maison Lagune", "ac7210", 2021, ""));
                sources.page("maison-lagune/tonkexstasy", perfume_page("Tonkexstasy", "Maison Lagune", "ac7210"));
                detail(id, BASE).await.unwrap();
                assert_eq!(sources.asked().first, ["tonkextasy maison lagune", "tonkextasy", "house:maison-lagune", "page:maison-lagune/tonkexstasy"]);
                let entry = row(id);
                assert_eq!((entry.path.as_deref(), entry.name.as_str(), entry.year), (Some("maison-lagune/tonkexstasy"), "Tonkexstasy", Some(2021)));
                assert_eq!(named(&sources.db, "Tonkextasy").len(), 0);
            });
        }

        #[test]
        fn is_not_joined_with_a_namesake_of_another_year_on_that_page() {
            rt::run_paused(async {
                let sources = sources();
                held("maison-relance/other", "Other", "Maison Relance", More::default());
                let id = found(&sources, 731, "Relancee", "Maison Relance", Some(2021)).await;
                sources.house("maison-relance", card_of("maison-relance/relancee-1975", "Relancée", "Maison Relance", "ac7310", 1975, ""));
                second_detail_stand_in(|_, _| Ok(Some(SecondDetail { perfumers: vec!["Someone".into()], ..SecondDetail::default() })));
                let answer = detail(id, BASE).await.unwrap();
                assert_eq!((answer.item.id, answer.item.name.as_str(), answer.perfumer.as_deref()), (id, "Relancee", Some("Someone")));
                assert_eq!(row(id).path, None);
                // Searched for, and not there: remembered, so the house's page is not asked for on every view
                assert_eq!(sources.asked().first, ["relancee maison relance", "relancee", "house:maison-relance"]);
                assert!(catalog::missing_at_first(id).unwrap());
                detail(id, BASE).await.unwrap();
                assert_eq!(sources.asked().first.len(), 3);
            });
        }

        #[test]
        fn is_answered_from_the_second_source_when_the_first_source_does_not_have_it_and_is_not_searched_for_again() {
            rt::run_paused(async {
                let sources = sources();
                let id = found(&sources, 741, "Solitaire Bleu", "Atelier Unique", Some(2023)).await;
                second_detail_stand_in(|_, _| {
                    Ok(Some(SecondDetail {
                        notes: Some(NotePyramid { top: vec!["Bergamot".into()], heart: vec!["Iris".into()], base: vec!["Musk".into()] }),
                        accords: vec![Accord { name: "Powdery".into(), strength: 100.0 }],
                        perfumers: vec!["A Nose".into()],
                        gender: Some(Gender::Unisex),
                        ..SecondDetail::default()
                    }))
                });
                let answer = detail(id, BASE).await.unwrap();
                assert_eq!(
                    (answer.item.id, answer.item.name.as_str(), answer.item.brand.as_str(), answer.item.year, answer.perfumer.as_deref()),
                    (id, "Solitaire Bleu", "Atelier Unique", Some(2023), Some("A Nose"))
                );
                assert_eq!((answer.accords.as_deref(), answer.item.image_status), (Some(&["Powdery".to_owned()][..]), ImageStatus::Pending));
                assert!(js::json(&answer.notes).contains("Bergamot"));
                assert!(answer.image_large.as_deref().unwrap().contains(&format!("/images/{id}.webp")));
                assert_eq!(sources.asked().first, ["solitaire bleu atelier unique", "solitaire bleu"]);
                detail(id, BASE).await.unwrap();
                assert_eq!(sources.asked().first.len(), 2);
            });
        }

        #[test]
        fn says_try_again_later_while_neither_source_has_given_anything_yet() {
            rt::run_paused(async {
                let sources = sources();
                let id = found(&sources, 751, "Encore Rien", "Atelier Unique", Some(2024)).await;
                assert_eq!(status_of(&detail(id, BASE).await), Some(503));
                // The second source's page has been read and gave nothing: what the entry says is all there is
                sources.db.run("INSERT OR REPLACE INTO second_detail (id, data) VALUES (?, ?)", (id, r#"{"accords":[],"perfumers":[],"empty":true}"#)).unwrap();
                let answer = detail(id, BASE).await.unwrap();
                assert_eq!(
                    (answer.item.id, answer.item.name.as_str(), answer.item.brand.as_str(), answer.item.year, answer.similar.len()),
                    (id, "Encore Rien", "Atelier Unique", Some(2024), 0)
                );
            });
        }

        #[test]
        fn is_answered_with_what_the_entry_says_when_neither_source_has_the_perfume() {
            rt::run_paused(async {
                let sources = sources();
                // Known by its photo from a "similar" strip; no page at the first source, no counterpart at the second
                let id = catalog::upsert_item(&ListingItem {
                    media_key: Some("ad7610".into()),
                    image: Some("perfumes/ad/ad7610_nulle-part-atelier-unique_1200.jpg".into()),
                    name: "Nulle Part".into(),
                    brand: "Atelier Unique".into(),
                    ..ListingItem::default()
                })
                .unwrap();
                assert_eq!(status_of(&detail(id, BASE).await), Some(503));
                sources.db.run("INSERT OR REPLACE INTO second_link (id, sid, path) VALUES (?, NULL, NULL)", [id]).unwrap();
                let answer = detail(id, BASE).await.unwrap();
                assert_eq!((answer.item.id, answer.item.name.as_str(), answer.similar.len()), (id, "Nulle Part", 0));
            });
        }

        #[test]
        fn is_left_as_it_is_while_the_first_source_cannot_be_asked_nothing_is_concluded_from_that() {
            rt::run_paused(async {
                let sources = sources();
                let id = found(&sources, 761, "Patience Noire", "Atelier Unique", Some(2024)).await;
                spend(&sources.db, "first", 12, 5);
                assert_eq!(status_of(&detail(id, BASE).await), Some(503));
                assert!(!catalog::missing_at_first(id).unwrap());
            });
        }
    }
}

mod a_perfume_asked_for_again_while_its_page_is_being_read {
    use super::*;

    /// An unrelated request under way holds the source's queue until its gate is opened; a
    /// scan then warms the perfume, so its background reading waits in the queue when it
    /// is opened.
    async fn hold_queue_then_warm(
        name: &str,
        answer: impl Fn(&str) -> PageResponse + 'static,
    ) -> (Rc<RefCell<Vec<String>>>, impl Future<Output = Result<PageResponse>>, Gate) {
        let (hold, holding) = (Gate::new(), Gate::new());
        let (held, passed) = (holding.clone(), hold.clone());
        let asked = asks(move |url| {
            let (held, passed) = (held.clone(), passed.passed());
            let res = answer(&url);
            async move {
                if url.ends_with("/hold") {
                    held.open();
                    passed.await;
                }
                res
            }
        });
        let first = other_request("hold");
        holding.passed().await;
        assert!(best_match(&format!("Creed {name}")).await.unwrap() > 0);
        (asked, first, hold)
    }

    #[test]
    fn is_read_from_the_source_once_when_two_open_it_at_the_same_time_and_both_get_its_details() {
        rt::run_paused(async {
            let db = start();
            let id = creed("Opentwice", "ee55f1");
            let (asked, release) = answer_later("Opentwice", "ee55f1");
            let both = [opened(id), opened(id)];
            rt::settle().await;
            release.open();
            let both = join_all(both).await;
            assert_eq!(pages_of(&asked, "Opentwice"), 1);
            assert_eq!(saved(&db).len(), 1);
            for answer in both {
                let answer = answer.unwrap();
                assert_eq!((answer.item.id, answer.item.name.as_str(), answer.item.brand.as_str()), (id, "Opentwice", "Creed"));
            }
        });
    }

    #[test]
    fn joins_the_reading_a_scan_started_ahead_of_time_when_the_perfume_is_then_opened() {
        rt::run_paused(async {
            let db = start();
            let id = creed("Scannedfirst", "ee55f2");
            let (asked, release) = answer_later("Scannedfirst", "ee55f2");
            // A confident match warms the perfume: its page is read in the background
            assert_eq!(best_match("Creed Scannedfirst").await, Some(id));
            let opened = opened(id);
            rt::settle().await;
            release.open();
            let answer = opened.await.unwrap();
            assert_eq!((answer.item.id, answer.item.name.as_str()), (id, "Scannedfirst"));
            assert_eq!(pages_of(&asked, "Scannedfirst"), 1);
            assert_eq!(saved(&db).len(), 1);
        });
    }

    #[test]
    fn gets_someone_waiting_who_joins_a_background_reading_the_page_when_the_background_share_is_used_up() {
        rt::run_paused(async {
            let db = start();
            let id = creed("Sharerefused", "ee55f3");
            // The minute's background share (6 of 12) is used up; the share kept for someone waiting is not
            spend(&db, "first", 6, 0);
            let (asked, first, release_hold) = hold_queue_then_warm("Sharerefused", |_| page_response(200, creed_page("Sharerefused", "ee55f3"))).await;
            let opened = opened(id);
            release_hold.open();
            first.await.unwrap();
            let answer = opened.await.unwrap();
            assert_eq!((answer.item.id, answer.item.name.as_str()), (id, "Sharerefused"));
            assert_eq!(pages_of(&asked, "Sharerefused"), 1);
        });
    }

    /// The source's answers to a perfume's page: an error page the first time, its page after that.
    fn error_page_first(name: &'static str, key: &'static str) -> impl Fn(&str) -> PageResponse {
        let pages = Cell::new(0);
        move |url| {
            if url.contains(&format!("Creed/{name}")) {
                pages.set(pages.get() + 1);
                if pages.get() == 1 {
                    return page_response(500, "");
                }
            }
            page_response(200, creed_page(name, key))
        }
    }

    #[test]
    fn gives_everyone_waiting_who_joined_a_background_reading_that_got_an_error_page_one_request_of_their_own_shared() {
        rt::run_paused(async {
            start();
            let id = creed("Multijoiner", "ee55fa");
            let (asked, first, release_hold) = hold_queue_then_warm("Multijoiner", error_page_first("Multijoiner", "ee55fa")).await;
            let opened = [opened(id), opened(id), opened(id)];
            release_hold.open();
            first.await.unwrap();
            let outcomes = join_all(opened).await;
            assert_eq!(outcomes.iter().map(Result::is_ok).collect::<Vec<_>>(), [true, true, true]);
            // The background reading's request, then one for all three
            assert_eq!(pages_of(&asked, "Multijoiner"), 2);
        });
    }

    #[test]
    fn still_asks_for_someone_waiting_when_the_background_reading_they_joined_gets_an_error_page() {
        rt::run_paused(async {
            start();
            let id = creed("Errorpage", "ee55f9");
            let (asked, first, release_hold) = hold_queue_then_warm("Errorpage", error_page_first("Errorpage", "ee55f9")).await;
            let opened = opened(id);
            release_hold.open();
            first.await.unwrap();
            let answer = opened.await.unwrap();
            assert_eq!((answer.item.id, answer.item.name.as_str()), (id, "Errorpage"));
            // The background reading's request, then their own: as many as before readings were shared
            assert_eq!(pages_of(&asked, "Errorpage"), 2);
        });
    }

    #[test]
    fn keeps_its_place_in_the_queue_for_someone_waiting_who_joins_a_background_reading() {
        rt::run_paused(async {
            let db = start();
            let id = creed("Queueplace", "ee55f4");
            // Nine of the minute's twelve requests are spent: past the background share (six), three left for someone waiting
            spend(&db, "first", 9, 0);
            let (hold, holding) = (Gate::new(), Gate::new());
            let (held, passed) = (holding.clone(), hold.clone());
            let asked = asks(move |url| {
                let (held, passed) = (held.clone(), passed.passed());
                async move {
                    if url.ends_with("/hold") {
                        held.open();
                        passed.await;
                    }
                    page_response(200, creed_page("Queueplace", "ee55f4"))
                }
            });
            // An unrelated request is under way (the tenth); the scan's warm reading of the perfume queues behind it
            let first = other_request("hold");
            holding.passed().await;
            assert_eq!(best_match("Creed Queueplace").await, Some(id));
            // Someone opens the perfume; then two more requests for someone waiting arrive
            let opened = opened(id);
            rt::immediate().await;
            let later = [other_request("later1"), other_request("later2")];
            hold.open();
            first.await.unwrap();
            assert_eq!(opened.await.unwrap().item.name, "Queueplace");
            join_all(later).await;
            assert_eq!(pages_of(&asked, "Queueplace"), 1);
        });
    }

    #[test]
    fn keeps_the_place_in_the_queue_of_someone_waiting_who_joins_a_background_request_under_way_that_then_gets_an_error_page() {
        rt::run_paused(async {
            let db = start();
            let id = creed("Retryqueue", "ee55fb");
            // Five of the minute's twelve requests are spent; the scan's warm reading of the perfume will be the sixth
            spend(&db, "first", 5, 0);
            let (answer, background_under_way) = (Gate::new(), Gate::new());
            let (answering, background_asked) = (answer.clone(), background_under_way.clone());
            let pages = Rc::new(Cell::new(0));
            asks(move |url| {
                let first_page = url.contains("Creed/Retryqueue") && pages.replace(pages.get() + 1) == 0;
                let (answering, background_asked) = (answering.passed(), background_asked.clone());
                async move {
                    if first_page {
                        background_asked.open();
                        answering.await;
                        return page_response(500, "");
                    }
                    page_response(200, creed_page("Retryqueue", "ee55fb"))
                }
            });
            assert_eq!(best_match("Creed Retryqueue").await, Some(id));
            background_under_way.passed().await;
            // Someone opens it while that request is under way; then six more requests for someone waiting would use the rest
            let opened = opened(id);
            rt::immediate().await;
            let later: Vec<_> = (0..6).map(|i| other_request(&format!("later{i}"))).collect();
            answer.open();
            assert_eq!(opened.await.unwrap().item.name, "Retryqueue");
            // The open's own request came before the six: the last of them is the one refused
            let later = join_all(later).await;
            assert_eq!(later.iter().map(Result::is_ok).collect::<Vec<_>>(), [true, true, true, true, true, false]);
        });
    }

    #[test]
    fn makes_the_rest_of_a_background_reading_for_someone_waiting_who_joined_it_its_next_request_is_not_refused_for_the_background_share() {
        rt::run_paused(async {
            let db = start();
            let id = creed("Promoted", "ee55fd");
            // Five of the minute's twelve requests are spent; the warm reading's first request is the sixth, the last of the background share
            spend(&db, "first", 5, 0);
            let (answer, background_under_way) = (Gate::new(), Gate::new());
            let (answering, background_asked) = (answer.clone(), background_under_way.clone());
            let pages = Rc::new(Cell::new(0));
            let asked = asks(move |url| {
                let page = if url.contains("Creed/Promoted") { pages.replace(pages.get() + 1) + 1 } else { 0 };
                let (answering, background_asked) = (answering.passed(), background_asked.clone());
                async move {
                    // Another perfume's page first (asked once more), then an error page, then its own
                    match page {
                        1 => {
                            background_asked.open();
                            answering.await;
                            page_response(200, creed_page("Foreign", "112233"))
                        }
                        2 => page_response(500, ""),
                        _ => page_response(200, creed_page("Promoted", "ee55fd")),
                    }
                }
            });
            assert_eq!(best_match("Creed Promoted").await, Some(id));
            background_under_way.passed().await;
            let opened = opened(id);
            answer.open();
            let answer = opened.await.unwrap();
            assert_eq!((answer.item.id, answer.item.name.as_str()), (id, "Promoted"));
            // The reading's second request is made for them (as background it would be refused), then their own
            assert_eq!(pages_of(&asked, "Promoted"), 3);
        });
    }

    #[test]
    fn gives_someone_waiting_who_joins_a_background_reading_its_not_found_without_asking_again() {
        rt::run_paused(async {
            start();
            let id = creed("Nopagejoined", "ee55fc");
            let (asked, first, release_hold) =
                hold_queue_then_warm("Nopagejoined", |url| if url.contains("Creed/Nopagejoined") { page_response(404, "") } else { page_response(200, "") })
                    .await;
            let opened = opened(id);
            release_hold.open();
            first.await.unwrap();
            assert_eq!(status_of(&opened.await), Some(404));
            assert_eq!(pages_of(&asked, "Nopagejoined"), 1);
        });
    }

    #[test]
    fn gives_every_asker_the_same_not_found_and_reads_the_page_again_for_a_later_asker() {
        rt::run_paused(async {
            start();
            let id = creed("Notfoundonce", "ee55f5");
            let go = Gate::new();
            let gate = go.clone();
            let asked = asks(move |_| {
                let gate = gate.passed();
                async move {
                    gate.await;
                    page_response(404, "")
                }
            });
            let outcomes = [opened(id), opened(id)];
            rt::settle().await;
            go.open();
            for outcome in join_all(outcomes).await {
                assert_eq!(status_of(&outcome), Some(404));
            }
            assert_eq!(pages_of(&asked, "Notfoundonce"), 1);
            let (asked_later, release) = answer_later("Notfoundonce", "ee55f5");
            let next = opened(id);
            rt::settle().await;
            release.open();
            assert_eq!(next.await.unwrap().item.name, "Notfoundonce");
            assert_eq!(pages_of(&asked, "Notfoundonce") + pages_of(&asked_later, "Notfoundonce"), 2);
        });
    }

    #[test]
    fn gives_every_asker_the_refusal_of_another_perfumes_page_stores_nothing_and_keeps_perfume_pages_resting() {
        rt::run_paused(async {
            let db = start();
            let id = creed("Fakeforboth", "ee55f8");
            let go = Gate::new();
            let gate = go.clone();
            let asked = asks(move |_| {
                let gate = gate.passed();
                async move {
                    gate.await;
                    page_response(200, creed_page("Foreign", "112233"))
                }
            });
            assert_eq!(best_match("Creed Fakeforboth").await, Some(id));
            let outcomes = [opened(id), opened(id)];
            rt::settle().await;
            go.open();
            for outcome in join_all(outcomes).await {
                assert_eq!(status_of(&outcome), Some(503));
            }
            assert_eq!(saved(&db).len(), 0);
            // Asked twice in all (once more, as a foreign page is), and not again while perfume pages rest
            assert_eq!(pages_of(&asked, "Fakeforboth"), 2);
            assert_eq!(status_of(&detail(id, BASE).await), Some(503));
            assert_eq!(pages_of(&asked, "Fakeforboth"), 2);
        });
    }
}

// ---------- added: what no Jest test pins ----------

/// The reading of a perfume's page under way: for whom now, whether it began in the
/// background, the number of the place held for its next request, and whether someone
/// waiting joined it.
fn under_way(id: i64) -> Option<(Urgency, bool, Option<u64>, bool)> {
    DETAIL_LOADS.with_borrow(|loads| {
        loads.get(&id).map(|under| (under.reading.urgency(), under.in_background, under.reading.place().map(|place| place.at()), under.for_waiting.is_some()))
    })
}

/// The lines logged since the last look that contain `part`, with their levels.
fn logged(part: &str) -> Vec<(Level, String)> {
    crate::logger::captured().into_iter().filter(|(_, line)| line.contains(part)).collect()
}

/// A place nobody used or gave up is passed by a timer, with this warning.
const LEFT_HELD: &str = "neither used nor given up";

/// The last part of each address asked.
fn last_parts(asked: &RefCell<Vec<String>>) -> Vec<String> {
    asked.borrow().iter().map(|url| url.rsplit('/').next().unwrap_or_default().to_owned()).collect()
}

mod a_reading_of_a_perfumes_page {
    use super::*;

    #[test]
    fn is_joined_as_it_is_by_background_work_and_made_theirs_by_someone_waiting() {
        rt::run_paused(async {
            start();
            let id = creed("Joined", "ee6601");
            let (asked, release) = answer_later("Joined", "ee6601");
            let entry = row(id);
            let background = read_detail(&entry, BACKGROUND, None);
            // Under way from the call on, in the background, with no place held
            assert_eq!(under_way(id), Some((BACKGROUND, true, None, false)));
            rt::settle().await;
            // Background work joins it as it is
            assert!(read_detail(&entry, BACKGROUND, None).same(&background));
            assert_eq!(under_way(id), Some((BACKGROUND, true, None, false)));
            // Someone waiting makes it theirs: its urgency rises, a place is held, and they wait for more than the reading
            let waiting = read_detail(&entry, WAITING, None);
            assert!(!waiting.same(&background));
            let (urgency, in_background, place, joined) = under_way(id).unwrap();
            assert_eq!((urgency, in_background, joined), (WAITING, true, true));
            assert!(place.is_some());
            // The next one waiting shares that answer and that place; background work still joins the reading itself
            assert!(read_detail(&entry, WAITING, None).same(&waiting));
            assert_eq!(under_way(id).unwrap().2, place);
            assert!(read_detail(&entry, BACKGROUND, None).same(&background));
            assert_eq!(under_way(id).unwrap().0, WAITING);
            release.open();
            assert_eq!(waiting.await.unwrap().name, "Joined");
            assert_eq!(background.await.unwrap().name, "Joined");
            assert_eq!(under_way(id), None);
            assert_eq!(pages_of(&asked, "Joined"), 1);
        });
    }

    #[test]
    fn gives_up_the_place_held_for_someone_waiting_when_it_ends_without_using_it() {
        rt::run_paused(async {
            start();
            let id = creed("Heldplace", "ee6602");
            let (asked, release) = answer_later("Heldplace", "ee6602");
            let background = read_detail(&row(id), BACKGROUND, None);
            // Its one request is under way: the place held for whoever joins will not be used
            rt::settle().await;
            let waiting = read_detail(&row(id), WAITING, None);
            let after = rt::Promise::new(other_request("after"));
            let began = clock::now_ms();
            release.open();
            assert_eq!(waiting.await.unwrap().name, "Heldplace");
            assert!(background.await.is_ok());
            // The request that came after them is made without a timer passing the place
            assert!(after.await.is_ok());
            assert_eq!(clock::now_ms(), began);
            assert_eq!(logged(LEFT_HELD), []);
            assert_eq!(last_parts(&asked), ["Heldplace", "after"]);
        });
    }

    #[test]
    fn gives_up_a_place_brought_to_a_reading_under_way_at_once() {
        rt::run_paused(async {
            start();
            let id = creed("Ownplace", "ee6603");
            let (asked, release) = answer_later("Ownplace", "ee6603");
            let first = read_detail(&row(id), WAITING, None);
            rt::settle().await;
            let place = source::upstream().hold();
            // A reading for someone waiting is joined as it is, by whoever comes
            assert!(read_detail(&row(id), WAITING, Some(place)).same(&first));
            assert_eq!(under_way(id), Some((WAITING, false, None, false)));
            let after = rt::Promise::new(other_request("after"));
            let began = clock::now_ms();
            release.open();
            assert!(first.await.is_ok());
            assert!(after.await.is_ok());
            assert_eq!(clock::now_ms(), began);
            assert_eq!(logged(LEFT_HELD), []);
            assert_eq!(last_parts(&asked), ["Ownplace", "after"]);
        });
    }

    #[test]
    fn makes_its_first_request_at_the_place_held_for_it() {
        rt::run_paused(async {
            start();
            let id = creed("Placed", "ee6604");
            let (hold, holding) = (Gate::new(), Gate::new());
            let (held, passed) = (holding.clone(), hold.clone());
            let asked = asks(move |url| {
                let (held, passed) = (held.clone(), passed.passed());
                async move {
                    if url.ends_with("/hold") {
                        held.open();
                        passed.await;
                    }
                    page_response(200, creed_page("Placed", "ee6604"))
                }
            });
            let first = other_request("hold");
            holding.passed().await;
            let place = source::upstream().hold();
            let later = [other_request("later1"), other_request("later2")];
            let reading = read_detail(&row(id), WAITING, Some(place));
            hold.open();
            assert!(first.await.is_ok());
            assert_eq!(reading.await.unwrap().name, "Placed");
            join_all(later).await;
            assert_eq!(last_parts(&asked), ["hold", "Placed", "later1", "later2"]);
            assert_eq!(logged(LEFT_HELD), []);
        });
    }

    #[test]
    fn gives_up_the_place_held_for_it_when_it_ends_without_asking() {
        rt::run_paused(async {
            start();
            // Perfume pages rest: another perfume's page came twice under a perfume's name
            let faked = creed("Faked", "ee66f0");
            serves(|_| page_response(200, creed_page("Foreign", "112233")));
            assert!(read_detail(&row(faked), WAITING, None).await.unwrap_err().is_source_busy());
            let id = creed("Resting", "ee6605");
            let asked = serves(|_| page_response(200, creed_page("Resting", "ee6605")));
            let place = source::upstream().hold();
            let reading = read_detail(&row(id), WAITING, Some(place));
            // Under way from the call on, though it is refused already
            assert!(reading_detail(id));
            let after = rt::Promise::new(other_request("after"));
            let began = clock::now_ms();
            assert!(reading.await.unwrap_err().is_source_busy());
            assert!(!reading_detail(id));
            assert!(after.await.is_ok());
            assert_eq!(clock::now_ms(), began);
            assert_eq!(logged(LEFT_HELD), []);
            assert_eq!(last_parts(&asked), ["after"]);
        });
    }

    #[test]
    fn is_under_way_no_more_once_it_failed_and_the_next_asker_reads_again() {
        rt::run_paused(async {
            let db = start();
            let id = creed("Failing", "ee6606");
            let asked = serves(|_| page_response(500, ""));
            let reading = read_detail(&row(id), WAITING, None);
            assert_eq!(detail_loads().len(), 1);
            let failure = reading.await.unwrap_err();
            assert!(!failure.is_not_found() && !failure.is_source_busy());
            assert!(!reading_detail(id));
            assert!(detail_loads().is_empty());
            // Whoever opens it is told what the reading was told (an error page is neither "try again later" nor "not found")
            assert_eq!(detail(id, BASE).await.unwrap_err(), failure);
            assert_eq!(pages_of(&asked, "Failing"), 2);
            assert_eq!(saved(&db).len(), 0);
        });
    }

    #[test]
    fn leaves_the_entry_of_another_reading_of_the_same_perfume_alone_when_it_ends() {
        rt::run_paused(async {
            start();
            let id = creed("Replaced", "ee6607");
            let (_, release) = answer_later("Replaced", "ee6607");
            let first = read_detail(&row(id), WAITING, None);
            rt::settle().await;
            // No reading takes the place of one under way today (an entry is only made where there is none);
            // should one, the end of the earlier reading does not take the later one's entry away
            let other = DetailLoad {
                reading: Reading::new(BACKGROUND, None),
                in_background: true,
                load: rt::Promise::resolved(Err(Error::source_busy())),
                for_waiting: None,
            };
            DETAIL_LOADS.with_borrow_mut(|loads| loads.insert(id, other));
            release.open();
            assert!(first.await.is_ok());
            assert_eq!(under_way(id), Some((BACKGROUND, true, None, false)));
            DETAIL_LOADS.with_borrow_mut(HashMap::clear);
        });
    }

    #[test]
    fn is_refused_when_its_turn_comes_while_the_background_share_is_used_up_and_nobody_waiting_joined() {
        rt::run_paused(async {
            let db = start();
            let id = creed("Refusedfirst", "ee6608");
            // The background share of the minute is used up: the background reading's request is refused when its turn comes
            spend(&db, "first", 6, 0);
            let (hold, holding) = (Gate::new(), Gate::new());
            let (held, passed) = (holding.clone(), hold.clone());
            let asked = asks(move |url| {
                let (held, passed) = (held.clone(), passed.passed());
                async move {
                    if url.ends_with("/hold") {
                        held.open();
                        passed.await;
                    }
                    page_response(200, creed_page("Refusedfirst", "ee6608"))
                }
            });
            let first = other_request("hold");
            holding.passed().await;
            let background = read_detail(&row(id), BACKGROUND, None);
            hold.open();
            assert!(first.await.is_ok());
            // Nobody joined: refused, and nothing asked
            assert!(background.await.unwrap_err().is_source_busy());
            assert_eq!(pages_of(&asked, "Refusedfirst"), 0);
            assert_eq!(under_way(id), None);
        });
    }
}

mod a_page_read_again_in_the_background {
    use super::*;

    const REFRESH: &str = "Background refresh of";

    #[test]
    fn is_not_started_twice_and_its_failure_is_logged_by_whoever_started_it() {
        rt::run_paused(async {
            start();
            let id = creed("Refreshfail", "ee6611");
            let asked = serves(|_| page_response(500, ""));
            refresh_in_background(&row(id));
            assert_eq!(under_way(id), Some((BACKGROUND, true, None, false)));
            refresh_in_background(&row(id));
            rt::settle().await;
            assert_eq!(pages_of(&asked, "Refreshfail"), 1);
            let lines = logged(REFRESH);
            assert_eq!(lines.len(), 1);
            assert_eq!(lines[0].0, Level::Warn);
            assert!(lines[0].1.starts_with(&format!("Background refresh of {id} failed: ")), "{}", lines[0].1);
            assert_eq!(under_way(id), None);
        });
    }

    #[test]
    fn says_nothing_when_the_source_cannot_be_asked_now() {
        rt::run_paused(async {
            let db = start();
            let id = creed("Refreshbusy", "ee6612");
            spend(&db, "first", 12, 0);
            let asked = serves(|_| page_response(200, creed_page("Refreshbusy", "ee6612")));
            refresh_in_background(&row(id));
            rt::settle().await;
            assert_eq!((pages_of(&asked, "Refreshbusy"), logged(REFRESH), under_way(id)), (0, vec![], None));
        });
    }

    #[test]
    fn says_nothing_when_the_first_source_has_no_page_for_the_perfume() {
        rt::run_paused(async {
            let sources = sources();
            let id = catalog::insert_from_search("Nulle Part", "Atelier Unique", None, None).unwrap();
            refresh_in_background(&row(id));
            rt::settle().await;
            assert_eq!(sources.asked().first, ["nulle part atelier unique", "nulle part"]);
            assert!(catalog::missing_at_first(id).unwrap());
            assert_eq!((logged(REFRESH), under_way(id)), (vec![], None));
        });
    }
}

mod a_perfume_warmed {
    use super::*;

    /// The second source's details are asked for, and answer nothing: for which entry, waiting how long.
    fn second_asked() -> Rc<RefCell<Vec<(i64, u64)>>> {
        let asked = Rc::new(RefCell::new(Vec::new()));
        let seen = asked.clone();
        second_detail_stand_in(move |row, wait_ms| {
            seen.borrow_mut().push((row.id, wait_ms));
            Ok(None)
        });
        asked
    }

    #[test]
    fn has_its_page_read_in_the_background_when_it_is_not_stored_is_old_or_lacks_the_similar_perfumes() {
        rt::run_paused(async {
            // The store answers for itself here: nothing stands in for the stored pages
            let db = set_up();
            let second = second_asked();
            let id = creed("Warmed", "ee6621");
            let asked = serves(|_| page_response(200, creed_page("Warmed", "ee6621")));
            // No entry: nothing
            warm(None).unwrap();
            assert_eq!((asked.borrow().len(), second.borrow().len()), (0, 0));
            // Not stored: read in the background; the second source's details are asked for without waiting
            warm(Some(&row(id))).unwrap();
            assert_eq!(under_way(id), Some((BACKGROUND, true, None, false)));
            assert_eq!(*second.borrow(), [(id, 0)]);
            // Being read: not read twice
            warm(Some(&row(id))).unwrap();
            rt::settle().await;
            assert_eq!((pages_of(&asked, "Warmed"), saved(&db).len()), (1, 1));
            // Stored, fresh, with its similar perfumes (none, as the page says): nothing to read
            assert_eq!(catalog::get_similar(id).unwrap(), Some(vec![]));
            warm(Some(&row(id))).unwrap();
            rt::settle().await;
            assert_eq!(pages_of(&asked, "Warmed"), 1);
            // The similar perfumes unknown: read again
            db.run("UPDATE catalog SET similar = NULL WHERE id = ?", [id]).unwrap();
            warm(Some(&row(id))).unwrap();
            rt::settle().await;
            assert_eq!(pages_of(&asked, "Warmed"), 2);
            // Older than a month: read again; a day less than that: not
            db.run("UPDATE perfumes SET scraped_at = datetime('now', '-29 days')", []).unwrap();
            warm(Some(&row(id))).unwrap();
            rt::settle().await;
            assert_eq!(pages_of(&asked, "Warmed"), 2);
            db.run("UPDATE perfumes SET scraped_at = datetime('now', '-31 days')", []).unwrap();
            warm(Some(&row(id))).unwrap();
            rt::settle().await;
            assert_eq!(pages_of(&asked, "Warmed"), 3);
            assert_eq!(second.borrow().len(), 6);
        });
    }

    #[test]
    fn logs_the_second_sources_stored_details_that_cannot_be_read_and_goes_on() {
        rt::run_paused(async {
            start();
            no_similar_perfumes();
            let id = creed("Unreadable", "ee6622");
            second_detail_stand_in(|_, _| Err(Error::new("unreadable second_detail.data")));
            warm(Some(&row(id))).unwrap();
            let lines = logged("could not be warmed");
            assert_eq!(lines, [(Level::Error, format!("The second source's details of perfume {id} could not be warmed: unreadable second_detail.data"))]);
        });
    }
}

mod notes {
    use super::*;

    fn pyramid(top: &[&str], heart: &[&str], base: &[&str]) -> NotePyramid {
        let names = |names: &[&str]| names.iter().map(|name| (*name).to_owned()).collect();
        NotePyramid { top: names(top), heart: names(heart), base: names(base) }
    }

    fn levels(top: &[&str], heart: &[&str], base: &[&str]) -> Notes {
        pyramid(top, heart, base).into()
    }

    /// The statements run from now on that read whether an entry's levels are estimated.
    fn estimates_read() -> Rc<RefCell<usize>> {
        let count = Rc::new(RefCell::new(0));
        let seen = count.clone();
        database::fail_when(move |sql| {
            if sql.contains("SELECT notes_estimated") {
                *seen.borrow_mut() += 1;
            }
            None
        });
        count
    }

    #[test]
    fn are_merged_from_both_sources_and_the_estimate_is_read_only_where_it_decides() {
        rt::run_paused(async {
            set_up();
            let id = creed("Noted", "ee6631");
            let read = estimates_read();
            let first = || Some(pyramid(&["Iris"], &["Musk"], &[]));
            let second = SecondDetail { notes: Some(pyramid(&["Musk"], &["Iris"], &["Amber"])), ..SecondDetail::default() };
            let flat = SecondDetail { flat_notes: Some(vec!["Musk".into()]), ..SecondDetail::default() };
            let no_levels = SecondDetail { notes: Some(pyramid(&[], &[], &[])), ..SecondDetail::default() };
            assert_eq!(notes_from(id, None, None).unwrap(), None);
            assert_eq!(notes_from(id, Some(pyramid(&[], &[], &[])), None).unwrap(), None);
            assert_eq!(notes_from(id, first(), None).unwrap(), Some(levels(&["Iris"], &["Musk"], &[])));
            assert_eq!(notes_from(id, None, Some(&second)).unwrap(), Some(levels(&["Musk"], &["Iris"], &["Amber"])));
            assert_eq!(notes_from(id, first(), Some(&flat)).unwrap(), Some(levels(&["Iris"], &["Musk"], &[])));
            assert_eq!(notes_from(id, first(), Some(&no_levels)).unwrap(), Some(levels(&["Iris"], &["Musk"], &[])));
            assert_eq!(notes_from(id, None, Some(&flat)).unwrap(), Some(Notes { other: Some(vec!["Musk".into()]), ..Notes::default() }));
            assert_eq!(*read.borrow(), 0);
            // Both sources give levels: the first source's decide, unless they are only estimated
            assert_eq!(notes_from(id, first(), Some(&second)).unwrap(), Some(levels(&["Iris"], &["Musk"], &["Amber"])));
            catalog::set_notes_estimated(id, true).unwrap();
            assert_eq!(notes_from(id, first(), Some(&second)).unwrap(), Some(levels(&["Musk"], &["Iris"], &["Amber"])));
            assert_eq!(*read.borrow(), 2);
            database::fail_never();
        });
    }

    fn second_stored(db: &Db, id: i64, data: &str) -> Option<StoredDetail> {
        db.run("INSERT OR REPLACE INTO second_detail (id, data) VALUES (?, ?)", (id, data)).unwrap();
        second::stored_detail(id).unwrap()
    }

    #[test]
    fn of_stored_details_are_known_or_say_which_source_they_wait_for() {
        rt::run_paused(async {
            let db = set_up();
            // An entry with a page: the first source's stored page decides, with what the second source's stored details add
            let paged = creed("Paged", "ee6632");
            assert_eq!(stored_notes(&row(paged), None).unwrap(), StoredNotes::WaitsFor(DetailSource::First));
            let stored = second_stored(&db, paged, r#"{"accords":[],"perfumers":[],"notes":{"top":["Bergamot"],"heart":[],"base":[]}}"#);
            assert_eq!(stored_notes(&row(paged), stored.as_ref()).unwrap(), StoredNotes::WaitsFor(DetailSource::First));
            serves(|_| page_response(200, creed_page("Paged", "ee6632")));
            read_detail(&row(paged), WAITING, None).await.unwrap();
            assert_eq!(stored_notes(&row(paged), None).unwrap(), StoredNotes::Known(None));
            assert_eq!(stored_notes(&row(paged), stored.as_ref()).unwrap(), StoredNotes::Known(Some(levels(&["Bergamot"], &[], &[]))));

            // An entry without a page, not looked for at the first source yet
            let unpaged = catalog::insert_from_search("Sans Page", "Atelier Unique", None, None).unwrap();
            assert_eq!(stored_notes(&row(unpaged), None).unwrap(), StoredNotes::WaitsFor(DetailSource::First));
            // Not at the first source: the second source's details are the whole answer, once they are read...
            catalog::mark_missing_at_first(unpaged).unwrap();
            assert_eq!(stored_notes(&row(unpaged), None).unwrap(), StoredNotes::WaitsFor(DetailSource::Second));
            let stored = second_stored(&db, unpaged, r#"{"accords":[],"perfumers":[],"flatNotes":["Iris"]}"#);
            assert_eq!(
                stored_notes(&row(unpaged), stored.as_ref()).unwrap(),
                StoredNotes::Known(Some(Notes { other: Some(vec!["Iris".into()]), ..Notes::default() }))
            );
            // ...also when its page could not be read (those details are not used: `known`)...
            let stored = second_stored(&db, unpaged, r#"{"accords":[],"perfumers":[],"flatNotes":["Iris"],"empty":true}"#);
            assert_eq!(known(stored.as_ref()), None);
            assert_eq!(stored_notes(&row(unpaged), stored.as_ref()).unwrap(), StoredNotes::Known(None));
            // ...or when the second source has no such perfume either
            db.run("DELETE FROM second_detail WHERE id = ?", [unpaged]).unwrap();
            assert_eq!(stored_notes(&row(unpaged), None).unwrap(), StoredNotes::WaitsFor(DetailSource::Second));
            db.run("INSERT OR REPLACE INTO second_link (id, sid, path) VALUES (?, NULL, NULL)", [unpaged]).unwrap();
            assert_eq!(stored_notes(&row(unpaged), None).unwrap(), StoredNotes::Known(None));
        });
    }
}

mod a_perfume_opened {
    use super::*;

    fn keys(json: &str) -> Vec<String> {
        let value: Value = serde_json::from_str(json).unwrap();
        value.as_object().unwrap().keys().cloned().collect()
    }

    /// The second source's details are asked for, and are `answer`: for which entry, waiting how long.
    fn second_gives(answer: Option<SecondDetail>) -> Rc<RefCell<Vec<(i64, u64)>>> {
        let asked = Rc::new(RefCell::new(Vec::new()));
        let seen = asked.clone();
        second_detail_stand_in(move |row, wait_ms| {
            seen.borrow_mut().push((row.id, wait_ms));
            Ok(answer.clone())
        });
        asked
    }

    #[test]
    fn is_not_found_at_once_when_the_catalog_has_no_such_entry() {
        rt::run_paused(async {
            start();
            let asked = serves(|_| page_response(200, ""));
            let failure = detail(9, BASE).now_or_never().unwrap().unwrap_err();
            assert_eq!((failure.status(), failure.message()), (Some(404), "Perfume 9 not found"));
            assert!(asked.borrow().is_empty());
        });
    }

    #[test]
    fn has_its_keys_in_the_order_the_typescript_sets_them() {
        rt::run_paused(async {
            let db = set_up();
            // An entry without a gender of its own: the second source's is set after `similar`
            let id = catalog::upsert_item(&ListingItem {
                path: Some("Creed/Ordered".into()),
                media_key: Some("ee6641".into()),
                image: Some("perfumes/ee/ee6641_ordered-creed_1200.jpg".into()),
                name: "Ordered".into(),
                brand: "Creed".into(),
                ..ListingItem::default()
            })
            .unwrap();
            let other = creed("Akin", "ee6642");
            database::save_perfume(&Perfume {
                name: "Ordered".into(),
                brand: "Creed".into(),
                url: source::perfume_url("Creed/Ordered"),
                concentration: Some("Eau de Parfum".into()),
                description: Some("A scent.".into()),
                perfumer: Some("A Nose".into()),
                notes: Some(NotePyramid { top: vec!["Iris".into()], heart: vec![], base: vec![] }),
                accords: Some(vec!["Powdery".into()]),
                longevity: Some(7.5),
                sillage: Some(7.0),
                bottle_rating: Some(8.0),
                price_value: Some(6.25),
                rank: Some(26),
                rank_category: Some("Men's Perfume".into()),
                production_status: Some(ProductionStatus::Discontinued),
                scraped_at: clock::now_ms(),
                ..Perfume::default()
            })
            .unwrap();
            catalog::set_similar(
                id,
                &[Similar { id: other, similarity: Some(0.5) }, Similar { id: 999, similarity: None }, Similar { id: other, similarity: None }],
            )
            .unwrap();
            let second = second_gives(Some(SecondDetail { gender: Some(Gender::Female), ..SecondDetail::default() }));
            let asked = serves(|_| page_response(200, ""));
            let answer = detail(id, BASE).await.unwrap();
            // Answered from the store: nothing asked of the first source, a short wait for the second
            assert!(asked.borrow().is_empty());
            assert_eq!(*second.borrow(), [(id, SECOND_WAIT_MS)]);
            let json = js::json(&answer);
            assert_eq!(
                keys(&json),
                [
                    "id",
                    "name",
                    "brand",
                    "imageStatus",
                    "imageVersion",
                    "image",
                    "imageTrimmed",
                    "label",
                    "picture",
                    "similar",
                    "gender",
                    "imageLarge",
                    "imageXl",
                    "imageTrimmedLarge",
                    "imageTrimmedXl",
                    "concentration",
                    "description",
                    "perfumer",
                    "notes",
                    "accords",
                    "longevity",
                    "sillage",
                    "bottle",
                    "value",
                    "rank",
                    "status",
                ]
            );
            let value: Value = serde_json::from_str(&json).unwrap();
            assert_eq!(value["gender"], "female");
            assert_eq!(value["rank"].to_string(), r#"{"position":26,"category":"Men's Perfume"}"#);
            assert_eq!(value["notes"].to_string(), r#"{"top":["Iris"],"heart":[],"base":[]}"#);
            assert_eq!(
                (value["longevity"].to_string(), value["value"].to_string(), value["status"].to_string()),
                ("7.5".into(), "6.25".into(), r#""discontinued""#.into())
            );
            // The similar perfumes the catalog has, in the page's order, each with how similar where the page says
            let similar = value["similar"].as_array().unwrap();
            assert_eq!(similar.iter().map(|akin| akin["id"].as_i64().unwrap()).collect::<Vec<_>>(), [other, other]);
            assert_eq!(keys(&similar[0].to_string()).last().unwrap(), "similarity");
            assert_eq!((similar[0]["similarity"].to_string(), similar[1].get("similarity")), ("0.5".into(), None));
            assert_eq!(saved(&db).len(), 1);
        });
    }

    #[test]
    fn leaves_out_what_the_page_does_not_say() {
        rt::run_paused(async {
            set_up();
            no_similar_perfumes();
            let id = creed("Bare", "ee6643");
            database::save_perfume(&Perfume {
                name: "Bare".into(),
                brand: "Creed".into(),
                url: source::perfume_url("Creed/Bare"),
                concentration: Some(String::new()),
                description: Some(String::new()),
                perfumer: Some(String::new()),
                notes: Some(NotePyramid::default()),
                accords: Some(vec![]),
                longevity: Some(0.0),
                sillage: Some(0.0),
                bottle_rating: Some(0.0),
                price_value: Some(0.0),
                rank: Some(0),
                rank_category: Some("Men's Perfume".into()),
                production_status: Some(ProductionStatus::Unknown),
                scraped_at: clock::now_ms(),
                ..Perfume::default()
            })
            .unwrap();
            // The entry says whom it is for: the second source's word on that is not taken
            second_gives(Some(SecondDetail { gender: Some(Gender::Female), ..SecondDetail::default() }));
            let answer = detail(id, BASE).await.unwrap();
            let json = js::json(&answer);
            let after_the_record: Vec<String> = keys(&json).into_iter().skip_while(|key| key != "similar").collect();
            assert_eq!(after_the_record, ["similar", "imageLarge", "imageXl", "imageTrimmedLarge", "imageTrimmedXl"]);
            assert_eq!((answer.item.gender.as_deref(), answer.gender_from_second), (Some("male"), None));
            // A rank without the name of what is ranked
            database::save_perfume(&Perfume {
                name: "Bare".into(),
                brand: "Creed".into(),
                url: source::perfume_url("Creed/Bare"),
                rank: Some(3),
                scraped_at: clock::now_ms(),
                ..Perfume::default()
            })
            .unwrap();
            assert_eq!(js::json(&detail(id, BASE).await.unwrap().rank), r#"{"position":3}"#);
        });
    }

    #[test]
    fn is_answered_from_the_store_while_an_old_page_is_read_again_in_the_background() {
        rt::run_paused(async {
            let db = set_up();
            no_second_details();
            let id = creed("Aged", "ee6644");
            let asked = serves(|_| page_response(200, creed_page("Aged", "ee6644")));
            assert_eq!(detail(id, BASE).await.unwrap().item.name, "Aged");
            assert_eq!(pages_of(&asked, "Aged"), 1);
            // Fresh: nothing asked
            detail(id, BASE).await.unwrap();
            rt::settle().await;
            assert_eq!(pages_of(&asked, "Aged"), 1);
            // Older than a month: answered at once from what is stored, and read again with nobody waiting
            db.run("UPDATE perfumes SET scraped_at = datetime('now', '-31 days'), description = 'As stored'", []).unwrap();
            let opening = detail(id, BASE);
            assert_eq!(under_way(id), Some((BACKGROUND, true, None, false)));
            assert_eq!(opening.await.unwrap().description.as_deref(), Some("As stored"));
            rt::settle().await;
            assert_eq!((pages_of(&asked, "Aged"), under_way(id)), (2, None));
        });
    }

    #[test]
    fn waits_longer_for_the_second_source_when_the_first_gave_nothing() {
        rt::run_paused(async {
            let db = set_up();
            let id = creed("Waited", "ee6645");
            let second = second_gives(None);
            serves(|_| page_response(200, creed_page("Waited", "ee6645")));
            // The first source cannot be asked: the second source's details would be the whole answer
            spend(&db, "first", 12, 0);
            assert_eq!(status_of(&detail(id, BASE).await), Some(503));
            assert_eq!(*second.borrow(), [(id, SECOND_ALONE_WAIT_MS)]);
            db.run("DELETE FROM upstream_requests", []).unwrap();
            // The page is read: a short wait
            detail(id, BASE).await.unwrap();
            assert_eq!(second.borrow()[1..], [(id, SECOND_WAIT_MS)]);
        });
    }

    #[test]
    fn is_not_found_when_its_entry_is_gone_once_its_page_is_read() {
        rt::run_paused(async {
            let db = start();
            let id = creed("Vanished", "ee6646");
            let (_, release) = answer_later("Vanished", "ee6646");
            let opened = opened(id);
            rt::settle().await;
            db.run("DELETE FROM catalog WHERE id = ?", [id]).unwrap();
            release.open();
            let failure = opened.await.unwrap_err();
            assert_eq!((failure.status(), failure.message().to_owned()), (Some(404), format!("Perfume {id} not found")));
        });
    }
}
