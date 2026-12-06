use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::rc::Rc;

use serde_json::{Value, json};

use super::super::details::kit::*;
use super::super::{ImageStatus, detail, second_detail_stand_in};
use super::*;
use crate::catalog::second::{Accord, SecondDetail};
use crate::logger::Level;
use crate::rt;
use crate::types::NotePyramid;

/// Another perfume's photo, as the first source served it under a marked address.
const FOREIGN: &str = "0d/0d9e6c-ippi-patchouli-essence-de-parfum-carrement-belle_1200.jpg";

/// What every test here starts from (`beforeEach` of the two describes): the Jest file's
/// database, no details from the second source, and no pause.
fn start() -> Rc<crate::database::Db> {
    let db = set_up_as_jest();
    no_second_details();
    db
}

fn status_of<T>(answer: &Result<T>) -> Option<u16> {
    answer.as_ref().err().and_then(Error::status)
}

/// What was warned of fake pages (the page reader warns of its own, of pages as bare as the tests').
fn fake_page_warnings() -> Vec<String> {
    logger::captured_at(Level::Warn).into_iter().filter(|line| line.contains("the source answered twice")).collect()
}

fn count(calls: &RefCell<Vec<String>>, part: &str) -> usize {
    calls.borrow().iter().filter(|url| url.contains(part)).count()
}

// ---------- the Jest tests of tests/catalog/service.test.ts ----------

mod a_perfume_without_a_photo_of_its_own {
    use super::*;

    /// As the first source serves it: a placeholder where the photo would be, and further
    /// down the photos of other perfumes of the house.
    fn page(name: &str, more: &str) -> String {
        format!(
            r#"<html><head><title>{name} by Rimmel » Reviews & Perfume Facts</title></head><body>
    <div class="p_image_wrapper"><div id="p_image_holder_no_imagery" class="text-center">
      <img src="https://www.parfumo.com/assets/images/perfume_bottle/480.png" alt="{name} by Rimmel" class="p-main-img" fetchpriority="high" itemprop="image">
    </div></div>
    <h1 class="p_name_h1" itemprop="name">{name} <span itemprop="brand" itemscope itemtype="https://schema.org/Brand"><span class="p_brand_name nobold"><a href="https://www.parfumo.com/Perfumes/Rimmel_Eugene_Rimmel" itemprop="url"><span itemprop="name">Rimmel</span></a> <a href="https://www.parfumo.com/Release_Years/1866"><span class="label_a">1866</span></a></span></span></h1>
    <div class="p_details_desc"><span itemprop="description">A perfume by Rimmel for women, released in 1866. It appears to have been discontinued.</span></div>
    {more}
    <h2>Popular by Rimmel</h2>
    <div class="pgrid pgrid-tiny"><a href="https://www.parfumo.com/Perfumes/Rimmel_Eugene_Rimmel/Eau_de_Tabac" class="col"><img src="https://media.parfumo.com/perfumes/fc/fcfea1-eau-de-tabac-rimmel_1200.jpg?width=140&aspect_ratio=1:1" alt="Eau de Tabac by Rimmel" loading="lazy"></a></div>
    </body></html>"#
        )
    }

    const RATED: &str = r#"<div itemprop="aggregateRating" itemscope itemtype="https://schema.org/AggregateRating"><span itemprop="ratingValue">7.4</span> <span itemprop="ratingCount">12 Ratings</span></div>"#;

    fn entry(name: &str) -> i64 {
        catalog::upsert_item(&ListingItem {
            path: Some(format!("Rimmel_Eugene_Rimmel/{name}")),
            name: name.to_owned(),
            brand: "Rimmel".to_owned(),
            year: Some(1866),
            gender: Some(Gender::Female),
            ..ListingItem::default()
        })
        .unwrap()
    }

    /// The source answers every address with the page of the perfume the address ends in.
    fn serves_pages() -> Rc<RefCell<Vec<String>>> {
        serves(|url| page_response(200, page(url.rsplit('/').next().unwrap(), if url.ends_with("Rated") { RATED } else { "" })))
    }

    #[test]
    fn has_its_page_stored_even_when_nobody_rated_or_described_it_yet() {
        rt::run_paused(async {
            let db = start();
            let asked = serves_pages();
            let id = entry("Tilia");
            let answer = detail(id, BASE).await.unwrap();
            let stored = saved(&db);
            assert_eq!(stored.len(), 1);
            assert_eq!((&stored[0]["name"], &stored[0]["brand"], &stored[0]["image_url"]), (&json!("Tilia"), &json!("Rimmel"), &Value::Null));
            assert_eq!((answer.item.name.as_str(), answer.item.brand.as_str(), answer.item.image_status), ("Tilia", "Rimmel", ImageStatus::None));
            assert!(answer.description.as_deref().unwrap().contains("released in 1866"));
            // ...and it is not taken for another perfume's page: asked once, nothing paused
            assert_eq!(asked.borrow().iter().filter(|url| url.ends_with("/Tilia")).count(), 1);
            detail(entry("Malvetta"), BASE).await.unwrap();
            assert_eq!(saved(&db).len(), 2);
        });
    }

    #[test]
    fn keeps_the_barcode_its_page_gives() {
        rt::run_paused(async {
            let db = start();
            let id = entry("Barcoded");
            serves(|url| page_response(200, page(url.rsplit('/').next().unwrap(), r#"<meta itemprop="gtin13" content="3348901333030">"#)));
            detail(id, BASE).await.unwrap();
            assert_eq!(rows(&db, &format!("SELECT barcode FROM catalog WHERE id = {id}")), json!([{ "barcode": "3348901333030" }]));
        });
    }

    #[test]
    fn never_gets_the_photo_of_another_perfume_of_the_house_from_further_down_its_page() {
        rt::run_paused(async {
            let db = start();
            serves_pages();
            let id = entry("Rated");
            detail(id, BASE).await.unwrap();
            let stored = saved(&db);
            assert_eq!((&stored[0]["name"], &stored[0]["rating"], &stored[0]["image_url"]), (&json!("Rated"), &json!(7.4), &Value::Null));
            assert_eq!((row(id).image, row(id).media_key), (None, None));
        });
    }
}

mod a_page_that_is_another_perfumes_under_this_perfumes_name {
    use super::*;

    /// The page the source answers with, whatever is asked: Aventus by Creed, with this photo.
    fn page(photo: &str) -> String {
        creed_page_with("Aventus", photo)
    }

    /// From now on the source answers every request with this page.
    fn answer(html: String) -> Rc<RefCell<Vec<String>>> {
        serves(move |_| page_response(200, html.clone()))
    }

    #[test]
    fn is_not_stored_neither_its_details_nor_its_photo_and_the_entry_stays_as_it_was() {
        rt::run_paused(async {
            let db = start();
            let id = creed("fakepage", "aa11b1");
            answer(page(FOREIGN));
            assert_eq!(status_of(&detail(id, BASE).await), Some(503));
            assert_eq!(saved(&db).len(), 0);
            let entry = row(id);
            assert_eq!(
                (entry.media_key.as_deref(), entry.image.as_deref(), entry.gender.as_deref()),
                (Some("aa11b1"), Some("perfumes/aa/aa11b1_fakepage-creed_1200.jpg"), Some("male"))
            );
            assert_eq!(catalog::get_similar(id).unwrap(), None);
        });
    }

    #[test]
    fn is_asked_for_once_more_and_the_perfumes_own_page_from_the_second_answer_is_stored() {
        rt::run_paused(async {
            let db = start();
            let id = creed("secondtry", "aa11b7");
            let answers = RefCell::new(VecDeque::from([page(FOREIGN), page("aa/aa11b7_secondtry-creed_1200.jpg")]));
            let asked = serves(move |_| page_response(200, answers.borrow_mut().pop_front().unwrap_or_default()));
            detail(id, BASE).await.unwrap();
            assert_eq!(count(&asked, "Creed/secondtry"), 2);
            assert_eq!(saved(&db).len(), 1);
            assert_eq!(row(id).media_key.as_deref(), Some("aa11b7"));
            // ...and nothing is paused: the next perfume is asked for as usual
            let next = creed("aftersecondtry", "aa11b8");
            answer(page("aa/aa11b8_aftersecondtry-creed_1200.jpg"));
            detail(next, BASE).await.unwrap();
            assert_eq!(saved(&db).len(), 2);
        });
    }

    #[test]
    fn stops_perfume_pages_being_asked_for_for_a_while() {
        rt::run_paused(async {
            start();
            let (first, next) = (creed("fakefirst", "aa11b2"), creed("fakenext", "aa11b3"));
            let asked = answer(page(FOREIGN));
            assert_eq!(status_of(&detail(first, BASE).await), Some(503));
            // asked twice: the second request would usually leave from another address
            assert_eq!(count(&asked, "Creed/fakefirst"), 2);
            let before = asked.borrow().len();
            assert_eq!(status_of(&detail(next, BASE).await), Some(503));
            assert_eq!(asked.borrow().len(), before);
        });
    }

    #[test]
    fn is_told_from_the_perfumes_own_page_which_is_stored() {
        rt::run_paused(async {
            let db = start();
            let id = creed("ownpage", "aa11b4");
            let asked = answer(page("aa/aa11b4_ownpage-creed_1200.jpg"));
            detail(id, BASE).await.unwrap();
            assert_eq!(saved(&db).len(), 1);
            assert_eq!(count(&asked, "Creed/ownpage"), 1);
        });
    }

    #[test]
    fn is_answered_from_the_second_source_alone_when_that_has_the_perfume() {
        rt::run_paused(async {
            let db = start();
            let id = creed("secondonly", "aa11b6");
            answer(page(FOREIGN));
            second_detail_stand_in(|_, _| {
                Ok(Some(SecondDetail {
                    notes: Some(NotePyramid { top: vec!["Pineapple".into()], heart: vec!["Birch".into()], base: vec!["Musk".into()] }),
                    accords: vec![Accord { name: "Fruity".into(), strength: 100.0 }],
                    perfumers: vec!["Erwin Creed".into()],
                    gender: Some(Gender::Male),
                    ..SecondDetail::default()
                }))
            });
            let answer = detail(id, BASE).await.unwrap();
            assert_eq!(
                (answer.item.name.as_str(), answer.item.brand.as_str(), answer.perfumer.as_deref(), answer.accords.as_deref()),
                ("secondonly", "Creed", Some("Erwin Creed"), Some(&["Fruity".to_owned()][..]))
            );
            assert!(crate::js::json(&answer.notes).contains("Pineapple"));
            assert_eq!(saved(&db).len(), 0);
        });
    }

    #[test]
    fn is_suspected_when_the_photo_is_of_the_same_house_only_and_the_page_has_no_ratings() {
        rt::run_paused(async {
            let db = start();
            let id = creed("samehouse", "aa11b5");
            answer(page("49/49a8e0-foxcroft-creed_1200.jpg"));
            assert_eq!(status_of(&detail(id, BASE).await), Some(503));
            assert_eq!(saved(&db).len(), 0);
        });
    }
}

// ---------- beyond the Jest tests ----------

mod the_rest_after_fake_pages {
    use super::*;

    /// The source answers the perfumes named `fake..` with another perfume's page, and
    /// every other with its own.
    fn marked() -> Rc<RefCell<Vec<String>>> {
        serves(|url| {
            let name = url.rsplit('/').next().unwrap();
            if name.starts_with("fake") { page_response(200, creed_page_with("Aventus", FOREIGN)) } else { page_response(200, creed_page(name, "bb22c0")) }
        })
    }

    #[test]
    fn doubles_from_two_minutes_with_each_perfume_answered_falsely_up_to_an_hour() {
        rt::run_paused(async {
            start();
            let asked = marked();
            let mut minutes = Vec::new();
            for round in 0..8 {
                let id = creed(&format!("fake{round}"), &format!("aa22c{round}"));
                let before = clock::now_ms();
                assert_eq!(status_of(&detail(id, BASE).await), Some(503));
                let pause = pages_off_until() - before;
                minutes.push(pause / 60_000);
                // The pause starts when the second false answer came, and is whole minutes
                assert_eq!(pause % 60_000, 0);
                // A moment before its end nothing is asked; at its end, pages are asked for again
                rt::advance(u64::try_from(pause).unwrap() - 1).await;
                let asked_before = asked.borrow().len();
                assert_eq!(status_of(&detail(id, BASE).await), Some(503));
                assert_eq!(asked.borrow().len(), asked_before);
                rt::advance(1).await;
            }
            assert_eq!(minutes, [2, 4, 8, 16, 32, 60, 60, 60]);
            // Each perfume was asked for twice, and never while the pages rested
            assert_eq!(asked.borrow().len(), 16);
            let warned = fake_page_warnings();
            assert_eq!(warned.len(), 8);
            assert!(
                warned[0].ends_with(
                    "(Creed/fake0): the source answered twice with another perfume's page (0d9e6c-ippi-patchouli-essence-de-parfum-carrement-belle_1200.jpg); nothing kept, perfume pages are left alone for 2 min"
                ),
                "{}",
                warned[0]
            );
            assert!(warned[5].ends_with("perfume pages are left alone for 60 min"), "{}", warned[5]);
        });
    }

    #[test]
    fn starts_at_two_minutes_again_once_a_perfumes_own_page_was_read() {
        rt::run_paused(async {
            let db = start();
            marked();
            for round in 0..3 {
                let id = creed(&format!("fake{round}"), &format!("aa33c{round}"));
                assert_eq!(status_of(&detail(id, BASE).await), Some(503));
                rt::advance(u64::try_from(pages_off_until() - clock::now_ms()).unwrap()).await;
            }
            // Eight minutes was the last pause. A page that is the perfume's own ends the row
            detail(creed("genuine", "bb22c0"), BASE).await.unwrap();
            assert_eq!(saved(&db).len(), 1);
            let before = clock::now_ms();
            assert_eq!(status_of(&detail(creed("fakeagain", "aa33c9"), BASE).await), Some(503));
            assert_eq!(pages_off_until() - before, FAKE_PAGE_PAUSE_MS);
        });
    }

    #[test]
    fn is_forgotten_by_forget_fake_pages() {
        rt::run_paused(async {
            start();
            let asked = marked();
            assert_eq!(status_of(&detail(creed("fake", "aa44c1"), BASE).await), Some(503));
            assert!(pages_off_until() > clock::now_ms());
            forget_fake_pages();
            assert_eq!(pages_off_until(), 0);
            // Pages are asked for again at once, and the next pause is the first again
            let before = clock::now_ms();
            assert_eq!(status_of(&detail(creed("fakenext", "aa44c2"), BASE).await), Some(503));
            assert_eq!(asked.borrow().len(), 4);
            assert_eq!(pages_off_until() - before, FAKE_PAGE_PAUSE_MS);
        });
    }

    #[test]
    fn a_page_that_is_gone_at_the_second_request_counts_as_answered_falsely_twice() {
        rt::run_paused(async {
            let db = start();
            let id = creed("fakethengone", "aa55c1");
            let answers = Cell::new(0);
            let asked = serves(move |_| {
                answers.set(answers.get() + 1);
                if answers.get() == 1 { page_response(200, creed_page_with("Aventus", FOREIGN)) } else { page_response(404, "") }
            });
            assert_eq!(status_of(&detail(id, BASE).await), Some(503));
            assert_eq!(asked.borrow().len(), 2);
            assert_eq!(saved(&db).len(), 0);
            assert!(pages_off_until() > clock::now_ms());
        });
    }

    #[test]
    fn the_perfumes_own_page_at_the_second_request_is_said_once_in_the_log() {
        rt::run_paused(async {
            start();
            let id = creed("secondtry", "aa11b7");
            let answers = RefCell::new(VecDeque::from([creed_page_with("Aventus", FOREIGN), creed_page_with("Aventus", "aa/aa11b7_secondtry-creed_1200.jpg")]));
            serves(move |_| page_response(200, answers.borrow_mut().pop_front().unwrap_or_default()));
            detail(id, BASE).await.unwrap();
            assert_eq!(pages_off_until(), 0);
            // (What was logged is handed out once)
            let said: Vec<(Level, String)> = logger::captured().into_iter().filter(|(_, line)| line.contains("another perfume's page")).collect();
            assert_eq!(
                said,
                [(
                    Level::Info,
                    format!(
                        "Perfume {id} (Creed/secondtry): another perfume's page (0d9e6c-ippi-patchouli-essence-de-parfum-carrement-belle_1200.jpg) at first, its own page at the second request"
                    )
                )]
            );
        });
    }
}

mod what_a_page_says {
    use super::*;

    #[test]
    fn tells_notes_without_levels_by_how_the_page_marks_them() {
        // /data-nt="[tmhb]"/ and /data-nt="n"/
        assert!(notes_without_levels(r#"<span data-nt="n">Rose</span>"#));
        assert!(!notes_without_levels(r#"<span data-nt="t">Rose</span><span data-nt="n">Musk</span>"#));
        for level in ["t", "m", "h", "b"] {
            assert!(!notes_without_levels(&format!(r#"<i data-nt="{level}"></i><i data-nt="n"></i>"#)), "{level}");
        }
        assert!(!notes_without_levels("<p>no notes at all</p>"));
        // Only the very marks count: a longer word, or one cut off at the page's end, is none
        assert!(!notes_without_levels(r#"<i data-nt="nn"></i>"#));
        assert!(notes_without_levels(r#"<i data-nt="top"></i><i data-nt="n"></i>"#));
        assert!(!notes_without_levels(r#"<i data-nt="n"#));
        assert!(!notes_without_levels(r#"<i data-nt=""#));
    }

    #[test]
    fn names_a_photos_file_without_its_query() {
        assert_eq!(file_name(Some("https://media.parfumo.com/perfumes/0d/0d9e6c-ippi_1200.jpg?width=720&aspect_ratio=1:1")), "0d9e6c-ippi_1200.jpg");
        assert_eq!(file_name(Some("plain.jpg")), "plain.jpg");
        assert_eq!(file_name(Some("https://host/dir/")), "");
        // `${undefined}` of the TypeScript, which no page reaches: a page without a photo is the perfume's own
        assert_eq!(file_name(None), "undefined");
    }

    #[test]
    fn puts_a_listing_in_the_catalog_whole_or_not_at_all() {
        let db = set_up();
        let listed =
            |path: &str, name: &str| ListingItem { path: Some(path.to_owned()), name: name.to_owned(), brand: "Maison".to_owned(), ..ListingItem::default() };
        let ids = put_in_catalog(&[listed("maison/a", "A"), listed("maison/b", "B"), listed("maison/a", "A")]).unwrap();
        assert_eq!(ids, [ids[0], ids[1], ids[0]]);
        assert_eq!(
            ids,
            catalog::upsert_items(&[listed("maison/a", "A"), listed("maison/b", "B"), listed("maison/a", "A")])
                .unwrap()
                .iter()
                .map(|row| row.id)
                .collect::<Vec<_>>()
        );
        // One that cannot be stored undoes those before it
        crate::database::fail_when(|sql| sql.contains("INSERT INTO catalog").then(crate::database::busy));
        let failed = put_in_catalog(&[listed("maison/a", "A renamed"), listed("maison/c", "C")]);
        crate::database::fail_never();
        assert!(failed.unwrap_err().is_database_busy());
        assert_eq!(rows(&db, "SELECT name FROM catalog ORDER BY id"), json!([{ "name": "A" }, { "name": "B" }]));
    }
}
