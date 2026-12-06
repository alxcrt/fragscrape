use std::cell::RefCell;
use std::rc::Rc;

use serde_json::{Value, json};
use url::Url;

use super::*;
use crate::catalog::catalog;
use crate::catalog::index_stage_test::{self as stage, set_up};
use crate::catalog::source::ListingItem;
use crate::catalog::text_cases::{check, read};
use crate::catalog::upstream::{PageResponse, transport};
use crate::database::Db;
use crate::logger::Level;

// ---------- what the tests are made of ----------

fn now_year() -> i64 {
    clock::parts(clock::now_ms()).year
}

/// The front page's own markup around its totals (29 November 2026)
fn front_page(perfumes: &str, brands: &str) -> String {
    format!(
        r#"<html><head><title>Perfumes, Reviews and Fragrance News; 240000+ Fragrance Directory</title></head><body>
<div class="sidebar"><div class="text-xl lightgrey text-center mt-1 mb-3">
	{perfumes} <a href="https://www.parfumo.com/Perfumes" class="lightgrey">Perfumes</a> by<br><a href="https://www.parfumo.com/Brands" class="lightgrey">{brands} Brands</a>
</div>
<div class="text-lg"><a href="https://www.parfumo.com/Recently_added" class="black bold">Recently added</a></div>
<span class="release_year"> <a href="https://www.parfumo.com/Release_Years/2026">(2026)</a></span></div></body></html>"#
    )
}

fn the_front_page() -> String {
    front_page("240,056", "15,071")
}

/// The page of release years: one box per year, in the page's own markup
fn year_box(year: i64, perfumes: i64) -> String {
    let word = if perfumes == 1 { "Perfume" } else { "Perfumes" };
    format!(
        r#"<a href="https://www.parfumo.com/Release_Years/{year}" class="year_toggle rounded">
	<span class="text-lg mt-0-5 block">{year}</span>
	<span class="block text-2xs leading-6 lightgrey upper">
		{perfumes} {word} <i class="fa fa-angle-right" aria-hidden="true"></i>
	</span>
</a>"#
    )
}

/// A perfume for each of 60 years of the 20th century, and the given years on top
fn years_page(counts: &[(i64, i64)]) -> String {
    let boxes = |years: &mut dyn Iterator<Item = (i64, i64)>| years.map(|(year, perfumes)| year_box(year, perfumes)).collect::<Vec<_>>().join("\n");
    format!(
        r#"<html><title>Years of Release - Perfumes</title><nav class="years-boxes mt-1 mb-1">
{}
{}
</nav><div class="lightgrey upper pb-1">Popular from this era</div>
<span class="release_year"><a href="https://www.parfumo.com/Release_Years/1999">(1999)</a></span></html>"#,
        boxes(&mut (0..60).map(|i| (1900 + i, 1))),
        boxes(&mut counts.iter().copied()),
    )
}

/// The index's answer: all perfumes counted per year, wearer and country; then the most
/// frequent notes and perfumers
fn index_answer(perfumes: i64, years: &[(i64, i64)], more: Value) -> String {
    let mut godina = serde_json::Map::new();
    godina.insert("0".into(), json!(26695));
    for year in 1900..1960 {
        godina.insert(year.to_string(), json!(2));
    }
    for (year, count) in years {
        godina.insert(year.to_string(), json!(count));
    }
    let mut facets = json!({ "godina": godina, "spol": { "unisex": 60, "female": 30, "male": 10 }, "designer_meta.country": { "France": 30, "United States": 50, "Italy": 20 } });
    facets.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
    json!({
        "results": [
            { "hits": [], "nbHits": perfumes, "exhaustiveNbHits": true, "facets": facets },
            { "hits": [], "nbHits": perfumes, "facets": { "ingredients.EN": { "Vanilla": perfumes / 4, "Musk": perfumes / 2 }, "nosevi": { "Alberto Morillas": 562, "Dominique Ropion": 465 } } },
        ],
    })
    .to_string()
}

/// The sources of the Jest tests, and the addresses asked of them.
struct Sources {
    db: Rc<Db>,
    calls: Rc<RefCell<Vec<String>>>,
    front: Rc<RefCell<String>>,
    years: Rc<RefCell<String>>,
    index: Rc<RefCell<(u16, String)>>,
}

impl Sources {
    fn front(&self, page: String) {
        *self.front.borrow_mut() = page;
    }

    fn years(&self, page: String) {
        *self.years.borrow_mut() = page;
    }

    fn index(&self, status: u16, body: impl Into<String>) {
        *self.index.borrow_mut() = (status, body.into());
    }

    fn forget_calls(&self) {
        self.calls.borrow_mut().clear();
    }

    fn asked(&self) -> usize {
        self.calls.borrow().len()
    }

    /// The requests for pages and to the index, without the search page's: host and path
    fn page_requests(&self) -> Vec<String> {
        let calls = self.calls.borrow();
        calls
            .iter()
            .filter(|url| !url.ends_with("/search/"))
            .map(|url| Url::parse(url).unwrap())
            .map(|url| format!("{}{}", url.host_str().unwrap(), url.path()))
            .collect()
    }

    fn sorted_page_requests(&self) -> Vec<String> {
        let mut requests = self.page_requests();
        requests.sort();
        requests
    }

    /// Make the stored counts look this many hours older
    fn age(&self, hours: i64) {
        self.db.run("UPDATE source_counts SET fetched_at = fetched_at - ?1, tried_at = MAX(0, tried_at - ?1)", [hours * HOUR]).unwrap();
    }
}

const INDEX: &str = "fgvi612dfz-dsn.algolia.net/1/indexes/*/queries";
const FRONT: &str = "www.parfumo.com/";
const YEARS: &str = "www.parfumo.com/Release_Years";

/// What every test of the readings starts from (`beforeAll` and `beforeEach` of the Jest
/// tests). Called inside the test's runtime, where the clock stands still.
fn sources() -> Sources {
    let db = set_up();
    let (this_year, last_year) = (now_year(), now_year() - 1);
    let sources = Sources {
        db,
        calls: Rc::default(),
        front: Rc::new(RefCell::new(the_front_page())),
        years: Rc::new(RefCell::new(years_page(&[(last_year, 13239), (this_year, 10011), (1668, 1)]))),
        index: Rc::new(RefCell::new((
            200,
            index_answer(146_318, &[(last_year, 13409), (this_year, 9000), (this_year + 1, 12), (1533, 1), (1070, 1)], json!({})),
        ))),
    };
    // (A key as the search page carries one: base64 of 64 letters and its expiry, twenty days
    // from now. 63 of the letters are "YWFh" 21 times over; the last one goes with the rest.)
    let until = clock::now_seconds() + 20 * 24 * HOUR;
    let key = format!("{}{}", "YWFh".repeat(21), base64(&format!("avalidUntil={until:010}")));
    let search_page = format!("<html><script>let toAbby = \"{key}\";\n  window.fragranticaRuntime = {{\"algoliaAppId\":\"FGVI612DFZ\"}};</script></html>");
    let (calls, front, years, index) = (sources.calls.clone(), sources.front.clone(), sources.years.clone(), sources.index.clone());
    transport::stand_in(move |url, _| {
        calls.borrow_mut().push(url.clone());
        let answer = |status: u16, body: String| PageResponse { status, body, redirect: String::new() };
        let res = if url.contains("algolia.net") {
            let (status, body) = index.borrow().clone();
            answer(status, body)
        } else {
            match url.as_str() {
                "https://www.fragrantica.com/search/" => answer(200, search_page.clone()),
                "https://www.parfumo.com/" => answer(200, front.borrow().clone()),
                "https://www.parfumo.com/Release_Years" => answer(200, years.borrow().clone()),
                _ => answer(404, String::new()),
            }
        };
        async move { Ok(res) }
    });
    sources
}

/// A text as base64, with its padding.
fn base64(text: &str) -> String {
    const LETTERS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for group in text.as_bytes().chunks(3) {
        let bits = group.iter().fold(0u32, |bits, byte| bits << 8 | u32::from(*byte)) << (8 * (3 - group.len()));
        for place in 0..4 {
            out.push(if place <= group.len() { char::from(LETTERS[(bits >> (18 - 6 * place) & 63) as usize]) } else { '=' });
        }
    }
    out
}

/// The picture of both sources, which the test knows to be there.
fn the_world() -> World {
    world().unwrap().expect("counts are stored")
}

async fn look() {
    refresh().await.unwrap();
}

fn year_of(world: &World, year: i64) -> Option<YearCount> {
    world.years.iter().find(|count| count.year == year).copied()
}

fn share(name: &str, share: f64) -> Share {
    Share { name: name.to_owned(), share }
}

// ---------- the Jest tests of tests/catalog/stats.test.ts ----------

// front page

#[test]
fn gives_the_number_of_perfumes_and_brands() {
    assert_eq!(parse_totals(&the_front_page()), Some(Totals { perfumes: 240_056, brands: 15071 }));
    assert_eq!(parse_totals(&front_page("1.240.056", "15.071")), Some(Totals { perfumes: 1_240_056, brands: 15071 }));
}

#[test]
fn gives_nothing_for_another_page_or_for_numbers_that_cannot_be_a_whole_listing() {
    assert_eq!(parse_totals(r#"<html><a href="https://www.parfumo.com/Brands">Brands</a> 240,056 Perfumes</html>"#), None);
    assert_eq!(parse_totals(&front_page("56", "15,071")), None);
    assert_eq!(parse_totals(&front_page("240,056", "12")), None);
    assert_eq!(parse_totals(&front_page("15,071", "240,056")), None);
}

// page of release years

#[test]
fn gives_the_perfumes_of_each_year_also_a_single_one_and_skips_the_year_links_of_perfume_cards() {
    let years = parse_years(&years_page(&[(2025, 13239), (1668, 1)])).unwrap();
    assert_eq!(years.get("2025"), Some(13239));
    assert_eq!(years.get("1668"), Some(1));
    assert_eq!(years.get("1999"), None);
    assert_eq!(years.len(), 62);
}

#[test]
fn gives_nothing_for_a_page_with_only_a_few_years() {
    assert_eq!(parse_years(&format!("<html>{}{}</html>", year_box(2025, 13239), year_box(2024, 11187))), None);
}

// index answer

#[test]
fn gives_the_total_and_the_counts_most_frequent_first_without_the_unknown_year() {
    let counts = parse_index_counts(&index_answer(146_318, &[(2025, 13409)], json!({}))).unwrap();
    assert_eq!(counts.perfumes, 146_318);
    assert_eq!(counts.years.get("2025"), Some(13409));
    assert_eq!(counts.years.get("0"), None);
    assert_eq!(counts.gender, Wearers { female: 30, male: 10, unisex: 60 });
    assert_eq!(counts.notes, [("Musk".to_owned(), 73159), ("Vanilla".to_owned(), 36579)]);
    assert_eq!(counts.perfumers, [("Alberto Morillas".to_owned(), 562), ("Dominique Ropion".to_owned(), 465)]);
    assert_eq!(counts.countries, [("United States".to_owned(), 50), ("France".to_owned(), 30), ("Italy".to_owned(), 20)]);
}

#[test]
fn leaves_out_names_that_are_empty_or_too_long_and_counts_that_are_not_whole_numbers() {
    let odd = json!({ "designer_meta.country": { "France": 30, " ": 9, "x".repeat(81): 8, "Italy": "7", "Spain": 2.5, "Chile": 0 } });
    let counts = parse_index_counts(&index_answer(146_318, &[], odd)).unwrap();
    assert_eq!(counts.countries, [("France".to_owned(), 30)]);
}

#[test]
fn gives_nothing_for_an_error_a_search_answer_or_a_listing_far_too_small() {
    assert_eq!(parse_index_counts("<html>error</html>"), None);
    assert_eq!(parse_index_counts(r#"{"message":"indexName is not valid"}"#), None);
    assert_eq!(parse_index_counts(&json!({ "results": [{ "hits": [{ "naslov": "Loren" }], "nbHits": 3 }] }).to_string()), None);
    assert_eq!(parse_index_counts(&index_answer(900, &[(2025, 13409)], json!({}))), None);
    assert_eq!(parse_index_counts(&json!({ "results": [{ "nbHits": 146_318, "facets": { "godina": { "2025": 5 } } }, {}] }).to_string()), None);
}

// reading the counts

#[test]
fn asks_each_source_once_two_pages_of_the_first_one_question_to_the_index() {
    rt::run_paused(async {
        let sources = sources();
        assert_eq!(world().unwrap(), None);
        look().await;
        assert_eq!(sources.sorted_page_requests(), [INDEX, FRONT, YEARS]);
        let world = the_world();
        assert_eq!((world.perfumes, world.brands, world.as_of), (240_056, Some(15071), clock::day(clock::now_ms())));
    });
}

#[test]
fn does_not_ask_again_for_a_day_then_asks_again() {
    rt::run_paused(async {
        let sources = sources();
        look().await;
        sources.forget_calls();
        sources.age(23);
        look().await;
        assert_eq!(sources.asked(), 0);
        sources.age(2);
        sources.front(front_page("240,100", "15,080"));
        look().await;
        assert_eq!(sources.page_requests().len(), 3);
        assert_eq!((the_world().perfumes, the_world().brands), (240_100, Some(15080)));
    });
}

#[test]
fn keeps_the_last_counts_of_a_source_that_cannot_be_read_and_tries_it_again_only_after_six_hours() {
    rt::run_paused(async {
        let sources = sources();
        look().await;
        sources.age(25);
        sources.front("<html>Something else</html>".into());
        sources.index(500, "error");
        sources.forget_calls();
        look().await;
        assert_eq!(sources.sorted_page_requests(), [INDEX, FRONT]);
        assert_eq!((the_world().perfumes, the_world().gender.unwrap().unisex), (240_056, 0.6));
        sources.forget_calls();
        sources.age(5);
        look().await;
        assert_eq!(sources.asked(), 0);
        sources.age(2);
        sources.front(front_page("240,300", "15,071"));
        look().await;
        assert!(sources.page_requests().contains(&FRONT.to_owned()));
        assert_eq!(the_world().perfumes, 240_300);
    });
}

#[test]
fn takes_an_index_answer_without_counts_as_a_failed_reading_no_second_question_right_away() {
    rt::run_paused(async {
        let sources = sources();
        sources.index(200, r#"{"results":[{"hits":[],"nbHits":0},{"hits":[]}]}"#);
        look().await;
        assert_eq!((the_world().perfumes, the_world().gender), (240_056, None));
        sources.forget_calls();
        look().await;
        assert_eq!(sources.asked(), 0);
    });
}

#[test]
fn keeps_the_last_release_years_when_only_their_page_cannot_be_read() {
    rt::run_paused(async {
        let sources = sources();
        let last_year = now_year() - 1;
        look().await;
        sources.age(25);
        sources.front(front_page("240,200", "15,071"));
        sources.years("<html>Years of Release</html>".into());
        sources.index(200, index_answer(146_318, &[(last_year, 5)], json!({})));
        look().await;
        let world = the_world();
        let growth = world.growth.unwrap();
        assert_eq!((world.perfumes, growth.year, growth.perfumes), (240_200, last_year, 13239));
    });
}

#[test]
fn looks_again_at_the_next_chance_when_a_source_could_not_be_asked_at_all() {
    rt::run_paused(async {
        let sources = sources();
        for _ in 0..80 {
            sources.db.run("INSERT INTO upstream_requests (source, at) VALUES (?, ?)", ("first", now())).unwrap();
        }
        look().await;
        assert_eq!(sources.page_requests(), [INDEX]);
        assert_eq!((the_world().perfumes, the_world().brands), (146_318, None));
        sources.db.exec("DELETE FROM upstream_requests").unwrap();
        sources.forget_calls();
        look().await;
        assert_eq!(sources.page_requests(), [FRONT, YEARS]);
        assert_eq!((the_world().perfumes, the_world().brands), (240_056, Some(15071)));
    });
}

// the picture of both sources

#[test]
fn takes_the_larger_number_of_perfumes_in_total_and_for_each_year() {
    rt::run_paused(async {
        let _sources = sources();
        look().await;
        let (this_year, last_year) = (now_year(), now_year() - 1);
        let world = the_world();
        assert_eq!(world.perfumes, 240_056);
        assert_eq!(year_of(&world, last_year), Some(YearCount { year: last_year, perfumes: 13409 }));
        assert_eq!(year_of(&world, this_year), Some(YearCount { year: this_year, perfumes: 10011 }));
        assert_eq!(year_of(&world, 1900), Some(YearCount { year: 1900, perfumes: 2 }));
    });
}

#[test]
fn lists_the_years_newest_first_without_next_year_s_announcements_and_without_mistyped_early_years() {
    rt::run_paused(async {
        let _sources = sources();
        look().await;
        let years: Vec<i64> = the_world().years.iter().map(|count| count.year).collect();
        assert_eq!(years[0], now_year());
        assert_eq!(years[years.len() - 2..], [1668, 1533]);
        assert!(years.is_sorted_by(|a, b| a > b));
    });
}

#[test]
fn gives_the_last_complete_year_as_the_pace_of_new_perfumes() {
    rt::run_paused(async {
        let _sources = sources();
        look().await;
        let last_year = now_year() - 1;
        let leap = (last_year % 4 == 0 && last_year % 100 != 0) || last_year % 400 == 0;
        let per_day = js::round(13409.0 / if leap { 366.0 } else { 365.0 } * 10.0) / 10.0;
        assert_eq!(the_world().growth, Some(Growth { year: last_year, perfumes: 13409, per_day }));
    });
}

#[test]
fn gives_shares_of_wearers_notes_and_countries_and_perfumes_per_perfumer() {
    rt::run_paused(async {
        let _sources = sources();
        look().await;
        let world = the_world();
        assert_eq!(world.gender, Some(Wearers { female: 0.3, male: 0.1, unisex: 0.6 }));
        assert_eq!(world.notes, [share("Musk", 0.5), share("Vanilla", 0.25)]);
        assert_eq!(world.countries, [share("United States", 0.5), share("France", 0.3), share("Italy", 0.2)]);
        assert_eq!(world.perfumers, [Perfumer { name: "Alberto Morillas".into(), perfumes: 562 }, Perfumer { name: "Dominique Ropion".into(), perfumes: 465 }]);
    });
}

#[test]
fn dates_the_number_of_perfumes_by_the_reading_it_came_from() {
    rt::run_paused(async {
        let sources = sources();
        look().await;
        let seconds = |year, month, day| clock::from_parts(year, month, day, 0, 0, 0, 0).unwrap() / 1000;
        sources.db.run("UPDATE source_counts SET fetched_at = ? WHERE source = 'first'", [seconds(2026, 10, 3)]).unwrap();
        assert_eq!(the_world().as_of, "2026-10-03");
        // The other listing has grown past it: its number, and its day
        sources
            .db
            .run("UPDATE source_counts SET data = json_set(data, '$.perfumes', 300000), fetched_at = ? WHERE source = 'second'", [seconds(2026, 11, 7)])
            .unwrap();
        let world = the_world();
        assert_eq!((world.perfumes, world.as_of.as_str(), world.brands), (300_000, "2026-11-07", Some(15071)));
    });
}

#[test]
fn answers_with_one_source_alone() {
    rt::run_paused(async {
        let sources = sources();
        look().await;
        sources.db.exec("DELETE FROM source_counts WHERE source = 'second'").unwrap();
        let world = the_world();
        assert_eq!((world.perfumes, world.brands, world.gender, world.growth.unwrap().perfumes), (240_056, Some(15071), None, 13239));
        assert!(world.notes.is_empty() && world.perfumers.is_empty() && world.countries.is_empty());
        sources.db.exec("DELETE FROM source_counts WHERE source = 'first'").unwrap();
        assert_eq!(super::world().unwrap(), None);
    });
}

// summary

#[test]
fn counts_what_the_catalog_itself_holds() {
    rt::run_paused(async {
        let sources = sources();
        let item = |path: &str, name: &str, brand: &str| {
            catalog::upsert_item(&ListingItem { path: Some(path.to_owned()), name: name.to_owned(), brand: brand.to_owned(), ..ListingItem::default() })
                .unwrap()
        };
        let aventus = item("Creed/aventus", "Aventus", "Creed");
        item("Creed/viking", "Viking", "Creed");
        item("Dior/sauvage", "Sauvage", "Dior");
        sources.db.run("INSERT INTO image_meta (id) VALUES (?)", [aventus]).unwrap();
        assert_eq!(summary().unwrap(), Summary { world: None, catalog: Held { perfumes: 3, brands: 2, images: 1 } });
        look().await;
        assert_eq!(summary().unwrap().world.unwrap().perfumes, 240_056);
    });
}

// ---------- golden data: the readers of pages and answers ----------

#[test]
fn the_front_page_s_totals_are_read_as_the_typescript_reads_them() {
    #[derive(Debug, PartialEq, Deserialize)]
    struct Found {
        perfumes: i64,
        brands: i64,
    }
    check::<String, Option<Found>>(include_str!("../../tests/golden/stats/totals.json"), 430, |html| {
        parse_totals(html).map(|totals| Found { perfumes: totals.perfumes, brands: totals.brands })
    });
}

/// The answers are compared as the text that is stored: the years in the TypeScript's order.
#[test]
fn the_page_of_years_is_read_as_the_typescript_reads_it() {
    check::<String, Option<String>>(include_str!("../../tests/golden/stats/years.json"), 130, |html| parse_years(html).map(|years| js::json(&years)));
}

#[test]
fn the_index_s_counts_are_read_as_the_typescript_reads_them() {
    check::<String, Option<String>>(include_str!("../../tests/golden/stats/index_counts.json"), 430, |body| {
        parse_index_counts(body).map(|counts| js::json(&counts))
    });
}

// ---------- golden data: the picture of both sources ----------

#[test]
fn the_picture_of_stored_counts_is_the_typescript_s() {
    #[derive(Debug, Deserialize)]
    struct Row {
        source: String,
        data: Option<String>,
        fetched_at: Option<i64>,
        tried_at: i64,
    }
    #[derive(Debug, Deserialize)]
    struct Input {
        now: i64,
        rows: Vec<Row>,
    }
    rt::run_paused(async {
        let db = set_up();
        let cases = read::<Input, Option<String>>(include_str!("../../tests/golden/stats/world.json"));
        assert!(cases.len() >= 68, "{}", cases.len());
        let mut wrong = Vec::new();
        for case in &cases {
            db.exec("DELETE FROM source_counts").unwrap();
            for row in &case.input.rows {
                db.run(
                    "INSERT INTO source_counts (source, data, fetched_at, tried_at) VALUES (?, ?, ?, ?)",
                    (&row.source, &row.data, row.fetched_at, row.tried_at),
                )
                .unwrap();
            }
            clock::mock(case.input.now);
            let got = world().unwrap().map(|world| js::json(&world));
            if got != case.output {
                wrong.push(format!("{:?}\n   here: {got:?}\n  there: {:?}", case.input, case.output));
            }
        }
        assert!(wrong.is_empty(), "{} of {} differ from the TypeScript's, the first:\n{}", wrong.len(), cases.len(), wrong[..wrong.len().min(6)].join("\n"));
    });
}

// ---------- golden data: requests, time and the store ----------

#[test]
fn what_is_asked_answered_and_stored_is_what_the_typescript_asks_answers_and_stores() {
    stage::play(include_str!("../../tests/golden/stats/scenarios.json"), 24, 230);
}

// ---------- what the TypeScript's tests did not cover ----------

#[test]
fn counts_are_stored_in_the_typescript_s_shape_and_read_back() {
    let first = r#"{"perfumes":240056,"brands":15071,"years":{"1668":1,"1900":1,"2025":13239,"0999":3}}"#;
    let read: FirstCounts = serde_json::from_str(first).unwrap();
    assert_eq!((read.perfumes, read.brands, read.years.get("2025"), read.years.len()), (240_056, Some(15071), Some(13239), 4));
    assert_eq!(js::json(&read), first);
    let second = r#"{"perfumes":146318,"years":{"1533":1,"2025":13409},"gender":{"female":30,"male":10,"unisex":60},"notes":[["Musk",73159],["Vanilla",36579]],"perfumers":[["Alberto Morillas",562]],"countries":[["United States",50],["France",30]]}"#;
    let read: SecondCounts = serde_json::from_str(second).unwrap();
    assert_eq!((read.gender.unisex, &read.notes[0], read.countries.len()), (60, &("Musk".to_owned(), 73159), 2));
    assert_eq!(js::json(&read), second);
    // Years are written as an object of JavaScript's lists them: the whole numbers first, by size
    let years: Years = serde_json::from_str(r#"{"2025":1,"0999":2,"1668":3,"0001":4,"1900":5}"#).unwrap();
    assert_eq!(js::json(&years), r#"{"1668":3,"1900":5,"2025":1,"0999":2,"0001":4}"#);
    assert_eq!(years.iter().next(), Some(("1668", 3)));
    assert!(!years.is_empty());
}

#[test]
fn the_answer_is_written_as_the_typescript_wrote_it() {
    rt::run_paused(async {
        let db = set_up();
        clock::mock(stage::T0);
        db.run(
            "INSERT INTO source_counts (source, data, fetched_at) VALUES ('second', ?, ?)",
            (r#"{"perfumes":50000,"years":{"2025":365},"gender":{"female":1,"male":1,"unisex":2},"notes":[["Musk",25000]],"perfumers":[["A",2]],"countries":[["France",3]]}"#, stage::T0 / 1000),
        )
        .unwrap();
        assert_eq!(
            js::json(&summary().unwrap()),
            r#"{"world":{"asOf":"2026-12-06","perfumes":50000,"brands":null,"growth":{"year":2025,"perfumes":365,"perDay":1},"years":[{"year":2025,"perfumes":365}],"gender":{"female":0.25,"male":0.25,"unisex":0.5},"notes":[{"name":"Musk","share":0.5}],"perfumers":[{"name":"A","perfumes":2}],"countries":[{"name":"France","share":1}]},"catalog":{"perfumes":0,"brands":0,"images":0}}"#
        );
    });
}

#[test]
fn the_counts_are_looked_at_a_minute_after_the_start_and_then_every_hour() {
    const HOUR_MS: u64 = 3_600_000;
    rt::run_paused(async {
        let sources = sources();
        start();
        rt::advance(59_000).await;
        assert_eq!(sources.asked(), 0);
        rt::advance(1050).await;
        assert_eq!(sources.sorted_page_requests(), [INDEX, FRONT, YEARS]);
        assert_eq!(the_world().perfumes, 240_056);
        // Every hour from the start: nothing is due until the counts are a day old
        sources.forget_calls();
        sources.front(front_page("240,100", "15,080"));
        rt::advance(24 * HOUR_MS).await;
        assert_eq!(sources.asked(), 0);
        rt::advance(HOUR_MS).await;
        assert_eq!(sources.sorted_page_requests(), [INDEX, FRONT, YEARS]);
        assert_eq!(the_world().perfumes, 240_100);
        // A look that fails altogether is told, and the next one is taken all the same
        sources.db.exec("ALTER TABLE source_counts RENAME TO elsewhere").unwrap();
        rt::advance(HOUR_MS).await;
        let warned = logger::captured_at(Level::Warn);
        assert!(warned.last().unwrap().starts_with("World counts failed: "), "{warned:?}");
        sources.db.exec("ALTER TABLE elsewhere RENAME TO source_counts").unwrap();
        sources.forget_calls();
        rt::advance(24 * HOUR_MS).await;
        assert_eq!(sources.sorted_page_requests(), [INDEX, FRONT, YEARS]);
    });
}

/// A deliberate difference: a count is a whole number of at most 2^63 - 1 here. One written
/// larger (no source has that many perfumes) is the largest one; JavaScript kept such a
/// number rounded, and wrote it as "1e+21".
#[test]
fn a_count_too_large_for_a_whole_number_is_the_largest_one() {
    let boxes: String = (0..60).map(|i| year_box(1900 + i, 1)).collect();
    let years = parse_years(&format!("<html>{boxes}{}</html>", year_box(2025, 1).replace("1 Perfume", "99999999999999999999999 Perfumes"))).unwrap();
    assert_eq!(years.get("2025"), Some(i64::MAX));
    let counts =
        parse_index_counts(&index_answer(146_318, &[], json!({ "designer_meta.country": { "France": 1e21, "Italy": 18_446_744_073_709_551_615u64 } })))
            .unwrap();
    assert_eq!(counts.countries, [("France".to_owned(), i64::MAX), ("Italy".to_owned(), i64::MAX)]);
    assert_eq!(parse_totals(&front_page("99999999999999999999999", "15,071")), None);
}

/// What the TypeScript stored of such a count ("1e+23", or its digits when below 1e21) is
/// read as the largest count too, and the picture is made of it without a sum running over.
#[test]
fn stored_counts_too_large_for_a_whole_number_are_read_as_the_largest_one() {
    rt::run_paused(async {
        let db = set_up();
        clock::mock(stage::T0);
        let years: Years = serde_json::from_str(r#"{"2025":1e+23,"2024":100000000000000000000,"2023":18446744073709551615,"2022":7,"2021":3.0}"#).unwrap();
        assert_eq!(years.iter().collect::<Vec<_>>(), [("2021", 3), ("2022", 7), ("2023", i64::MAX), ("2024", i64::MAX), ("2025", i64::MAX)]);
        db.run(
            "INSERT INTO source_counts (source, data, fetched_at) VALUES ('first', ?, ?)",
            (r#"{"perfumes":1e+21,"brands":1e+21,"years":{"2025":1e+23}}"#, now()),
        )
        .unwrap();
        db.run(
            "INSERT INTO source_counts (source, data, fetched_at) VALUES ('second', ?, ?)",
            (
                r#"{"perfumes":146318,"years":{"2025":5},"gender":{"female":1e+22,"male":9223372036854775807,"unisex":1},"notes":[["Musk",1e+30]],"perfumers":[["A",1e+30]],"countries":[["France",9223372036854775807],["Italy",9223372036854775807]]}"#,
                now(),
            ),
        )
        .unwrap();
        let world = the_world();
        assert_eq!((world.perfumes, world.brands), (i64::MAX, Some(i64::MAX)));
        assert_eq!(world.growth.unwrap().perfumes, i64::MAX);
        assert_eq!(world.gender, Some(Wearers { female: 1.0, male: 1.0, unisex: 0.0 }));
        assert_eq!(world.countries, [share("France", 1.0), share("Italy", 1.0)]);
        assert_eq!(world.perfumers, [Perfumer { name: "A".into(), perfumes: i64::MAX }]);
        // A count that is no whole number was never stored, and is not read
        assert!(serde_json::from_str::<Years>(r#"{"2025":2.5}"#).is_err());
        assert!(serde_json::from_str::<FirstCounts>(r#"{"perfumes":"240056"}"#).is_err());
    });
}

/// A deliberate difference: a year is a whole number. A stored year that is none (no reader
/// of a source stores one) is left out of the picture; the TypeScript listed "2024.5".
#[test]
fn a_stored_year_that_is_no_whole_number_is_left_out() {
    rt::run_paused(async {
        let db = set_up();
        db.run(
            "INSERT INTO source_counts (source, data, fetched_at) VALUES ('first', ?, ?)",
            (r#"{"perfumes":240056,"brands":15071,"years":{"2024.5":7,"2024":3," 2023 ":2,"x":1}}"#, now()),
        )
        .unwrap();
        clock::mock(stage::T0);
        assert_eq!(the_world().years, [YearCount { year: 2024, perfumes: 3 }, YearCount { year: 2023, perfumes: 2 }]);
    });
}

#[test]
fn counts_that_cannot_be_read_are_a_failure_of_the_answer_not_of_the_readings() {
    rt::run_paused(async {
        let sources = sources();
        sources
            .db
            .run("INSERT INTO source_counts (source, data, fetched_at, tried_at) VALUES ('second', '{\"perfumes\":', ?, 0)", [now() - 25 * HOUR])
            .unwrap();
        assert!(world().is_err() && summary().is_err());
        // The next reading replaces them
        look().await;
        assert_eq!(the_world().perfumes, 240_056);
    });
}
