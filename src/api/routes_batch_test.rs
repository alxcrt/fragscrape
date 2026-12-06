//! tests/api/batch.test.ts, test for test: `GET /api/perfumes?ids=`.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use futures::FutureExt;
use rusqlite::params;
use serde_json::{Value, json};

use super::{BASE, Pages, World, answer_pages, assert_holds, ids_of, listed, no_image_worker, no_page, page, world};
use crate::catalog::merge::Notes;
use crate::catalog::source::perfume_url;
use crate::catalog::upstream::{PageResponse, transport};
use crate::catalog::{catalog, second, service};
use crate::database::StoredPerfume;
use crate::types::{NotePyramid, Perfume};
use crate::{clock, rt};

/// What every test of this file starts from (the file's `beforeAll` and `beforeEach`).
struct Shelf {
    world: World,
    /// Pages asked of the sources (none answers: a reading read ahead finds nothing)
    asked: Pages,
    /// First-source details stored for a perfume page, by its address: the only ones that count as read
    stored: Rc<RefCell<HashMap<String, Perfume>>>,
    perfumes: Cell<u32>,
}

fn set_up() -> Shelf {
    let world = world();
    let stored: Rc<RefCell<HashMap<String, Perfume>>> = Rc::default();
    let read = Rc::clone(&stored);
    service::stored_perfume_stand_in(move |url| read.borrow().get(url).map(|perfume| StoredPerfume { perfume: perfume.clone(), age_seconds: 0.0 }));
    no_image_worker();
    service::forget_read_ahead();
    let asked = Pages::default();
    answer_pages(&asked, |_| no_page());
    Shelf { world, asked, stored, perfumes: Cell::new(0) }
}

fn notes(top: &[&str], heart: &[&str], base: &[&str]) -> NotePyramid {
    let level = |names: &[&str]| names.iter().map(|name| (*name).to_owned()).collect();
    NotePyramid { top: level(top), heart: level(heart), base: level(base) }
}

/// A second-source page the details are read from
const SECOND_PAGE: &str = concat!(
    r#"<h1>Fig <span>for women and men</span></h1><span itemprop="ratingValue">4.1</span><span itemprop="ratingCount" content="900">900</span>"#,
    r#"<pyramid-level-new notes="top"><span class="pyramid-note-label">Fig</span></pyramid-level-new>"#
);

/// The second source answers its pages of the house; nothing else answers
fn second_source_answers(url: &str) -> PageResponse {
    if url.contains("/perfume/Batch/") { page(SECOND_PAGE) } else { no_page() }
}

impl Shelf {
    /// A perfume with a first-source page; `notes` stores its details as read
    fn perfume(&self, notes: Option<NotePyramid>) -> i64 {
        self.perfumes.set(self.perfumes.get() + 1);
        let n = self.perfumes.get();
        let path = format!("Batch/perfume-{n}");
        let id = catalog::upsert_item(&listed(&path, &format!("Perfume {n}"), "Batch", 2020)).unwrap();
        if let Some(notes) = notes {
            let url = perfume_url(&path);
            let perfume = Perfume { name: format!("Perfume {n}"), brand: "Batch".to_owned(), url: url.clone(), notes: Some(notes), ..Perfume::default() };
            self.stored.borrow_mut().insert(url, perfume);
        }
        id
    }

    /// Known from a search only, not at the first source, linked to its second-source page
    fn second_only(&self, sid: i64) -> i64 {
        let id = catalog::insert_from_search(&format!("Second {sid}"), "Batch", Some(2024), None).unwrap();
        catalog::mark_missing_at_first(id).unwrap();
        second::set_link(id, sid, &format!("/perfume/Batch/Second-{sid}.html")).unwrap();
        id
    }

    /// `count` requests of a source's budget were made a moment ago
    fn spent(&self, source: &str, count: usize) {
        for _ in 0..count {
            self.world.db.run("INSERT INTO upstream_requests (source, at) VALUES (?, ?)", params![source, clock::now_seconds() - 5]).unwrap();
        }
    }

    async fn get(&self, path: &str) -> (u16, Value) {
        let response = self.world.get(path).await;
        (response.status.as_u16(), response.body_json())
    }

    fn asked(&self) -> Vec<String> {
        self.asked.borrow().clone()
    }

    /// The pages asked of the first source
    fn first_pages(&self) -> Vec<String> {
        self.asked.borrow().iter().filter(|url| url.contains("/Perfumes/")).cloned().collect()
    }

    fn forget_asked(&self) {
        self.asked.borrow_mut().clear();
    }
}

/// The address of a perfume's page at the first source
fn page_of(id: i64) -> String {
    perfume_url(&catalog::get_by_id(id).unwrap().unwrap().path.unwrap())
}

fn pages_of(ids: &[i64]) -> Vec<String> {
    ids.iter().copied().map(page_of).collect()
}

fn joined(ids: &[i64]) -> String {
    ids.iter().map(i64::to_string).collect::<Vec<_>>().join(",")
}

fn records(body: &Value) -> &Vec<Value> {
    body["data"].as_array().expect("a list of records")
}

#[test]
fn answers_as_before_without_include_no_notes_nothing_pending_nothing_read() {
    rt::run(async {
        let shelf = set_up();
        let a = shelf.perfume(Some(notes(&["Bergamot"], &["Rose"], &["Musk"])));
        let b = shelf.perfume(None);
        let (status, body) = shelf.get(&format!("/api/perfumes?ids={b},{a}")).await;
        assert_eq!(status, 200);
        assert_eq!(ids_of(&body["data"]), [b, a]);
        for item in records(&body) {
            assert!(item.get("notes").is_none(), "{item}");
            assert!(item.get("notesPending").is_none(), "{item}");
        }
        assert!(body.get("incomplete").is_none(), "{body}");
        assert_eq!(shelf.asked(), Vec::<String>::new());
    });
}

#[test]
fn with_include_notes_gives_each_perfume_the_notes_its_own_answer_gives_from_both_sources_stored_details() {
    rt::run(async {
        let shelf = set_up();
        let id = shelf.perfume(Some(notes(&["Bergamot", "Pink Pepper"], &["Rose"], &["Musk"])));
        // The second source's details, read earlier: they confirm and add to the first's
        let db = &shelf.world.db;
        db.run("INSERT INTO second_link (id, sid, path, photo, checked_at) VALUES (?, 5001, '/perfume/Batch/One-5001.html', 0, datetime('now'))", params![id])
            .unwrap();
        let detail = json!({ "accords": [], "perfumers": [], "notes": { "top": ["Bergamot"], "heart": ["Rose", "Jasmine"], "base": ["Musk", "Amber"] } });
        db.run("INSERT INTO second_detail (id, data, fetched_at) VALUES (?, ?, datetime('now'))", params![id, detail.to_string()]).unwrap();
        catalog::set_similar(id, &[]).unwrap();
        let (status, body) = shelf.get(&format!("/api/perfumes?ids={id}&include=notes")).await;
        assert_eq!(status, 200);
        let (_, single) = shelf.get(&format!("/api/perfumes/{id}")).await;
        assert!(single["data"].get("notes").is_some(), "{single}");
        assert_eq!(records(&body)[0]["notes"], single["data"]["notes"]);
        let heart = records(&body)[0]["notes"]["heart"].as_array().unwrap().clone();
        assert!(heart.contains(&json!("Rose")) && heart.contains(&json!("Jasmine")), "{heart:?}");
        assert!(records(&body)[0].get("notesPending").is_none());
        assert!(body.get("incomplete").is_none(), "{body}");
        assert_eq!(shelf.first_pages(), Vec::<String>::new());
    });
}

#[test]
fn says_which_perfumes_notes_are_still_to_be_read_reads_a_few_of_them_ahead_and_the_same_one_not_again_soon() {
    rt::run(async {
        let shelf = set_up();
        let known = shelf.perfume(Some(notes(&["Lemon"], &[], &["Vetiver"])));
        let unread = [shelf.perfume(None), shelf.perfume(None), shelf.perfume(None), shelf.perfume(None), shelf.perfume(None)];
        let ids = joined(&[&[known][..], &unread[..]].concat());
        let (status, first) = shelf.get(&format!("/api/perfumes?ids={ids}&include=notes")).await;
        assert_eq!(status, 200);
        assert_eq!(first["incomplete"], json!(true));
        assert_eq!(first["retryAfter"], json!(60));
        assert_holds(&records(&first)[0], &json!({ "id": known, "notes": { "top": ["Lemon"], "base": ["Vetiver"] } }));
        assert!(records(&first)[0].get("notesPending").is_none());
        for item in &records(&first)[1..] {
            assert_holds(item, &json!({ "notesPending": true }));
            assert!(item.get("notes").is_none(), "{item}");
        }
        // The answer waited for nothing; three readings went to the background, in the order given
        service::details_idle().await;
        let read_first = shelf.first_pages();
        assert_eq!(read_first.len(), 3);
        assert_eq!(read_first, pages_of(&unread[..3]));
        // Asked again: the other two are read ahead; the first three not again within a quarter of an hour
        shelf.forget_asked();
        shelf.get(&format!("/api/perfumes?ids={ids}&include=notes")).await;
        service::details_idle().await;
        assert_eq!(shelf.first_pages(), pages_of(&unread[3..]));
        shelf.forget_asked();
        shelf.get(&format!("/api/perfumes?ids={ids}&include=notes")).await;
        service::details_idle().await;
        assert_eq!(shelf.first_pages(), Vec::<String>::new());
    });
}

#[test]
fn reads_ahead_at_most_three_perfumes_at_a_time_however_many_calls_overlap() {
    rt::run(async {
        let shelf = set_up();
        let (open, gate) = rt::deferred::<()>();
        let gate = gate.shared();
        let asked = Rc::clone(&shelf.asked);
        transport::stand_in(move |url, _| {
            let (asked, gate) = (Rc::clone(&asked), gate.clone());
            async move {
                asked.borrow_mut().push(url.clone());
                if url.contains("/Perfumes/") {
                    gate.await;
                }
                Ok(no_page())
            }
        });
        let unread: Vec<i64> = (0..9).map(|_| shelf.perfume(None)).collect();
        // Three calls while the first readings are still under way
        for three in unread.chunks(3) {
            shelf.get(&format!("/api/perfumes?ids={}&include=notes", joined(three))).await;
        }
        open.resolve(());
        service::details_idle().await;
        assert_eq!(shelf.first_pages(), pages_of(&unread[..3]));
    });
}

#[test]
fn reads_a_perfume_the_budget_held_back_at_the_next_call_not_a_quarter_of_an_hour_later() {
    rt::run(async {
        let shelf = set_up();
        let id = shelf.perfume(None);
        // The first source's background share of the minute is used up
        shelf.spent("first", 6);
        let (_, body) = shelf.get(&format!("/api/perfumes?ids={id}&include=notes")).await;
        assert_holds(&body, &json!({ "incomplete": true }));
        service::details_idle().await;
        assert_eq!(shelf.first_pages(), Vec::<String>::new());
        shelf.world.db.run("DELETE FROM upstream_requests", []).unwrap();
        shelf.get(&format!("/api/perfumes?ids={id}&include=notes")).await;
        service::details_idle().await;
        assert_eq!(shelf.first_pages(), [page_of(id)]);
    });
}

#[test]
fn reads_only_the_source_a_perfume_s_notes_wait_for_not_the_second_source_s_stored_details_again() {
    rt::run(async {
        let shelf = set_up();
        let id = shelf.perfume(None);
        let db = &shelf.world.db;
        db.run(
            "INSERT INTO second_link (id, sid, path, photo, checked_at) VALUES (?, 5003, '/perfume/Batch/Three-5003.html', 0, datetime('now'))",
            params![id],
        )
        .unwrap();
        // The second source's details are stored, old enough to be refreshed by a full answer
        let detail = json!({ "accords": [], "perfumers": [], "notes": { "top": ["Lime"], "heart": [], "base": [] } });
        db.run("INSERT INTO second_detail (id, data, fetched_at) VALUES (?, ?, datetime('now', '-40 days'))", params![id, detail.to_string()]).unwrap();
        shelf.get(&format!("/api/perfumes?ids={id}&include=notes")).await;
        service::details_idle().await;
        // A request to the second source would come within a few turns of the event loop: give it many
        let mut passes = 0;
        while passes < 50 && !shelf.asked().iter().any(|url| url.contains("/perfume/Batch/")) {
            passes += 1;
            rt::immediate().await;
        }
        assert_eq!(passes, 50);
        assert_eq!(shelf.asked(), [page_of(id)]);
    });
}

#[test]
fn gives_no_place_to_perfumes_waiting_for_a_source_that_cannot_be_asked_now() {
    rt::run(async {
        let shelf = set_up();
        answer_pages(&shelf.asked, second_source_answers);
        // The first source's background share is used up; the second source can be asked
        shelf.spent("first", 6);
        let waiting_on_first = [shelf.perfume(None), shelf.perfume(None), shelf.perfume(None)];
        let readable = shelf.second_only(5004);
        shelf.get(&format!("/api/perfumes?ids={}&include=notes", joined(&[&waiting_on_first[..], &[readable][..]].concat()))).await;
        service::details_idle().await;
        let asked = shelf.asked();
        assert_eq!(asked.len(), 1, "{asked:?}");
        assert!(asked[0].ends_with("/perfume/Batch/Second-5004.html"), "{asked:?}");
        // ...and the next call has its notes
        let (_, next) = shelf.get(&format!("/api/perfumes?ids={readable}&include=notes")).await;
        assert_holds(&records(&next)[0], &json!({ "notes": { "top": ["Fig"] } }));
        assert!(next.get("incomplete").is_none(), "{next}");
    });
}

#[test]
fn starts_no_reading_ahead_that_a_person_s_request_for_the_same_perfume_would_join_and_fail_with() {
    rt::run(async {
        let shelf = set_up();
        answer_pages(&shelf.asked, second_source_answers);
        // The second source's background share is used up; what is kept for people waiting is not
        shelf.spent("second", 4);
        let id = shelf.second_only(5005);
        service::batch(&[id], BASE, true).unwrap();
        let opened = service::detail(id, BASE).await.unwrap();
        assert_eq!(opened.notes, Some(Notes { top: vec!["Fig".to_owned()], heart: Vec::new(), base: Vec::new(), other: None }));
    });
}

#[test]
fn lets_a_person_who_joins_a_reading_ahead_the_background_share_then_stops_read_it_for_themselves() {
    rt::run(async {
        let shelf = set_up();
        answer_pages(&shelf.asked, second_source_answers);
        // One request of the second source's background share is left: two perfumes are read ahead, the first takes it
        shelf.spent("second", 3);
        let (a, b) = (shelf.second_only(5008), shelf.second_only(5009));
        service::batch(&[a, b], BASE, true).unwrap();
        // Someone opens the second meanwhile: its reading ahead is stopped by the share, and they read it themselves
        let opened = service::detail(b, BASE).await.unwrap();
        assert_eq!(opened.notes, Some(Notes { top: vec!["Fig".to_owned()], heart: Vec::new(), base: Vec::new(), other: None }));
        service::details_idle().await;
        let read = shelf.asked().iter().filter(|url| url.ends_with("Second-5008.html") || url.ends_with("Second-5009.html")).count();
        assert_eq!(read, 2);
    });
}

#[test]
fn settles_a_perfume_the_first_source_has_no_page_for_once_the_second_source_has_been_asked() {
    rt::run(async {
        let shelf = set_up();
        let db = &shelf.world.db;
        // Known from a search only, not at the first source: no notes at all, and none to wait for
        let none = catalog::insert_from_search("Nowhere", "Batch", Some(2024), None).unwrap();
        catalog::mark_missing_at_first(none).unwrap();
        db.run("INSERT INTO second_link (id, sid, path, checked_at) VALUES (?, NULL, NULL, datetime('now'))", params![none]).unwrap();
        // ...or with the second source's notes as the whole answer
        let only_second = catalog::insert_from_search("Second Only", "Batch", Some(2024), None).unwrap();
        catalog::mark_missing_at_first(only_second).unwrap();
        second::set_link(only_second, 5002, "/perfume/Batch/Second-Only-5002.html").unwrap();
        let detail = json!({ "accords": [], "perfumers": [], "flatNotes": ["Fig", "Cedar"] });
        db.run("INSERT INTO second_detail (id, data, fetched_at) VALUES (?, ?, datetime('now'))", params![only_second, detail.to_string()]).unwrap();
        let (_, body) = shelf.get(&format!("/api/perfumes?ids={none},{only_second}&include=notes")).await;
        assert!(body.get("incomplete").is_none(), "{body}");
        assert!(records(&body)[0].get("notes").is_none());
        assert!(records(&body)[0].get("notesPending").is_none());
        assert_eq!(records(&body)[1]["notes"], json!({ "top": [], "heart": [], "base": [], "other": ["Fig", "Cedar"] }));
    });
}

/// (Refused before anything is asked of the service: this one needs none of the set-up's stand-ins.)
#[test]
fn refuses_what_it_cannot_include_naming_the_field() {
    rt::run(async {
        let world = world();
        let response = world.get("/api/perfumes?ids=1&include=notes,prices").await;
        assert_eq!(response.status, 400);
        assert!(response.text().contains("include"), "{}", response.text());
    });
}
