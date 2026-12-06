use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::Rc;

use serde::Deserialize;
use serde_json::{Value, json};

use super::*;
use crate::catalog::catalog;
use crate::catalog::text_cases::{check, read};
use crate::catalog::upstream::{PageRequest, PageResponse, transport};
use crate::config::Config;
use crate::database::{self, Db};
use crate::{clock, rt};

const PROXY: &str = "http://100.64.0.9:13128";

// ---------- the Jest tests of tests/catalog/source.test.ts ----------

fn card(path: &str, name: &str, brand_link: &str) -> String {
    format!(
        r#"
  <div class="col">
    <div class="image"><a href="https://www.parfumo.com/Perfumes/{path}"><img src="https://media.parfumo.com/perfumes/66/66dd48_aventus-creed_1200.jpg?width=240&aspect_ratio=1:1" alt=""></a></div>
    <div class="name"><a href="https://www.parfumo.com/Perfumes/{path}">{name}</a>
      {brand_link}
    </div>
    <div class="av av_scent"> 8.4<span class="tv"><i class="fa fa-user"></i> 8900</span></div>

  </div>"#
    )
}

fn listed(html: &str) -> Vec<ListingItem> {
    parse_listing(html).unwrap()
}

#[test]
fn parses_search_cards() {
    let html = format!(
        r#"<div class="pgrid">{}</div>"#,
        card(
            "Creed/aventus",
            "Aventus",
            r#"<span class="brand"> - <a href="https://www.parfumo.com/Perfumes/Creed">Creed</a> <span class="release_year"><a>(2010)</a></span> <span><i class="fa fa-mars"></i></span></span>"#
        )
    );
    assert_eq!(
        listed(&html),
        [ListingItem {
            path: Some("Creed/aventus".into()),
            media_key: Some("66dd48".into()),
            image: Some("perfumes/66/66dd48_aventus-creed_1200.jpg".into()),
            name: "Aventus".into(),
            brand: "Creed".into(),
            variant: None,
            year: Some(2010),
            gender: Some(Gender::Male),
            rating: Some(8.4),
            votes: Some(8900),
            similarity: None,
        }]
    );
}

#[test]
fn parses_variants_and_brand_pages_without_brand_links() {
    let html = format!(
        r#"<div class="pgrid">{}</div>"#,
        card(
            "Tom_Ford/Oud_Wood_Eau_de_Parfum",
            r#"Oud Wood<span class="ml-0-5"><i class="fa fa-venus-mars"></i></span> <span class="label_a small upper"> Eau de Parfum</span>"#,
            ""
        )
    );
    let items = listed(&html);
    let item = &items[0];
    assert_eq!(
        (item.name.as_str(), item.brand.as_str(), item.variant.as_deref(), item.gender),
        ("Oud Wood", "Tom Ford", Some("Eau de Parfum"), Some(Gender::Unisex))
    );
}

#[test]
fn names_the_house_of_a_brand_page_as_the_page_does_not_as_its_address_is_written() {
    let page = |title: &str, cards: &str| format!(r#"<html><head><title>{title}</title></head><body><div class="pgrid">{cards}</div></body></html>"#);
    let brands = |html: &str| listed(html).into_iter().map(|item| item.brand).collect::<Vec<_>>();
    let cards = card("maison-tahite/vanexstasy", "VaneXstasy", "") + &card("maison-tahite/sel-vanille", "Sel_Vanille", "");
    assert_eq!(brands(&page("Maison Tahité » Fragrances, Reviews and Information", &cards)), ["Maison Tahité", "Maison Tahité"]);
    // A page titled otherwise, or a card of another house on it: the house is read from the card's own link
    assert_eq!(brands(&page("Search results » Parfumo", &cards)), ["maison-tahite", "maison-tahite"]);
    assert_eq!(brands(&page("Maison Tahité » Fragrances", &card("Paco_Rabanne/1-million", "1 Million", "")))[0], "Paco Rabanne");
    assert_eq!(brands(&format!(r#"<div class="pgrid">{}</div>"#, card("Dolce_Gabbana/the-one", "The One", "")))[0], "Dolce Gabbana");
}

#[test]
fn parses_similar_strips_from_image_alt_text() {
    let html = r#"<div class="sim_item"><img src="https://media.parfumo.com/perfumes/f7/f7f71f-club-de-nuit-intense-man-eau-de-toilette-armaf_1200.jpg?width=120" alt="Club de Nuit Intense Man (Eau de Toilette) by Armaf">
      <span class="fill" data-percentage="81.1"></span>
      <div class="text-xs grey mt-0-5">Club de Nuit Intense Man <span class="text-2xs">Eau de Toilette</span></div></div>"#;
    let items = parse_similar(html);
    let item = &items[0];
    assert_eq!(
        (item.path.as_deref(), item.media_key.as_deref(), item.name.as_str(), item.brand.as_str(), item.variant.as_deref(), item.similarity),
        (None, Some("f7f71f"), "Club de Nuit Intense Man", "Armaf", Some("Eau de Toilette"), Some(0.81))
    );
}

#[test]
fn extracts_perfumers_and_description() {
    let html = r#"<span itemprop="description">A popular perfume. <span class="btn">Play</span></span>
      <h2 class="text-lg bold"> Perfumer </h2><div><a href="https://www.parfumo.com/Perfumers/A">A One</a> <a href="https://www.parfumo.com/Perfumers/B">B Two</a></div>"#;
    assert_eq!(parse_detail_extras(html), DetailExtras { perfumer: Some("A One, B Two".into()), description: Some("A popular perfume.".into()) });
}

#[test]
fn reads_the_barcode_a_perfume_page_gives_when_its_check_digit_is_right() {
    let page = |code: &str| {
        format!(
            r#"<div itemscope itemtype="https://schema.org/Product"><meta itemprop="url" content="https://www.parfumo.com/Perfumes/Dior/Sauvage_Eau_de_Toilette">
      <meta itemprop="gtin13" content="{code}"></div>"#
        )
    };
    assert_eq!(parse_barcode(&page("3348901333030")), Some("3348901333030"));
    assert_eq!(parse_barcode(&page("3348901520195")), Some("3348901520195"));
    // One digit off, too short, or not there
    assert_eq!(parse_barcode(&page("3348901333031")), None);
    assert_eq!(parse_barcode(&page("334890133303")), None);
    assert_eq!(parse_barcode(r#"<h1 class="p_name_h1">Sauvage</h1>"#), None);
}

#[test]
fn derives_identities_from_links_and_images() {
    assert_eq!(path_from_href(Some("https://www.parfumo.com/Perfumes/Creed/aventus?x=1")), Some("Creed/aventus"));
    assert_eq!(media_key_from_src(Some("https://media.parfumo.com/perfumes/50/50639a-baccarat_1200.jpg?w=1")).as_deref(), Some("50639a"));
    assert_eq!(image_path_from_src(Some("https://evil.example/perfumes/50/50639a-x.jpg")), None);
}

// ---------- the shape of a listing ----------

#[test]
fn a_listing_is_written_as_the_typescript_wrote_it() {
    let card = r#"{"path":"Creed/aventus","mediaKey":"66dd48","image":"perfumes/66/66dd48_aventus-creed_1200.jpg","name":"Aventus","brand":"Creed","variant":null,"year":2010,"gender":"male","rating":8.4,"votes":8900,"similarity":0.5}"#;
    let item: ListingItem = serde_json::from_str(card).unwrap();
    assert_eq!((item.media_key.as_deref(), item.gender, item.similarity), (Some("66dd48"), Some(Gender::Male), Some(0.5)));
    assert_eq!(js::json(&item), card);
    let bare = r#"{"path":null,"mediaKey":null,"image":null,"name":"Chergui","brand":"Serge Lutens","variant":null,"year":null,"gender":null,"rating":null,"votes":null}"#;
    assert_eq!(js::json(&serde_json::from_str::<ListingItem>(bare).unwrap()), bare);
}

// ---------- golden data: the address helpers ----------

#[test]
fn the_address_helpers_answer_as_the_typescript_s() {
    check::<Option<String>, Option<String>>(include_str!("../../tests/golden/source/media_key_from_src.json"), 40, |src| media_key_from_src(src.as_deref()));
    check::<Option<String>, Option<String>>(include_str!("../../tests/golden/source/image_path_from_src.json"), 40, |src| {
        image_path_from_src(src.as_deref()).map(str::to_owned)
    });
    check::<Option<String>, Option<String>>(include_str!("../../tests/golden/source/path_from_href.json"), 30, |href| {
        path_from_href(href.as_deref()).map(str::to_owned)
    });
    check::<(String, u32), String>(include_str!("../../tests/golden/source/image_url.json"), 30, |(path, width)| image_url(path, *width));
    config::set(Config::defaults());
    check::<String, String>(include_str!("../../tests/golden/source/perfume_url.json"), 6, |path| perfume_url(path));
}

#[test]
fn a_perfume_s_address_is_under_the_source_s_address_as_it_is_set() {
    config::set(Config { scraper_base_url: "https://source.example/base".into(), ..Config::defaults() });
    assert_eq!(perfume_url("Creed/aventus"), "https://source.example/base/Perfumes/Creed/aventus");
}

// ---------- golden data: the page readers ----------

/// A value as the JSON JavaScript writes of it.
fn value(of: &(impl Serialize + ?Sized)) -> Value {
    serde_json::from_str(&js::json(of)).unwrap()
}

/// What `parse_listing` answers, as the golden data has it.
fn listing_answer(html: &str) -> Value {
    match parse_listing(html) {
        Ok(items) => json!({ "items": value(&items) }),
        Err(err) => json!({ "error": err.message() }),
    }
}

/// An answer of the TypeScript's as it is kept here: of a year or a count with a fraction
/// (a card that wrote "ca. 2010", or "8.900" votes) the whole part, of one beyond every
/// whole number the largest. How many numbers that changed.
fn kept(mut answer: Value, changed: &mut usize) -> Value {
    for item in answer.get_mut("items").and_then(Value::as_array_mut).into_iter().flatten() {
        for field in ["year", "votes"] {
            if let Some(number) = item[field].as_f64()
                && !item[field].is_u64()
            {
                item[field] = json!(number as i64);
                *changed += 1;
            }
        }
    }
    answer
}

#[derive(Deserialize)]
struct PageCase {
    name: String,
    input: String,
    output: Value,
}

/// Every difference at once, the first few in full.
fn none_differ(differences: &[String], compared: usize, at_least: usize) {
    assert!(compared >= at_least, "only {compared} cases were compared, not the {at_least} there should be");
    assert!(
        differences.is_empty(),
        "{} of {compared} differ from the TypeScript's:\n{}",
        differences.len(),
        differences[..differences.len().min(8)].join("\n")
    );
}

fn differs(what: &str, got: &Value, expected: &Value) -> Option<String> {
    (got != expected).then(|| format!("{what}:\n   here       {got}\n   TypeScript {expected}"))
}

#[test]
fn listings_are_read_as_the_typescript_reads_them() {
    let cases: Vec<PageCase> = serde_json::from_str(include_str!("../../tests/golden/source/listing.json")).unwrap();
    let mut changed = 0;
    let differences: Vec<String> =
        cases.iter().filter_map(|case| differs(&case.name, &listing_answer(&case.input), &kept(case.output.clone(), &mut changed))).collect();
    none_differ(&differences, cases.len(), 280);
    // The cases do hold what is kept otherwise here, and pages that fail
    assert!(changed >= 60, "{changed}");
    assert!(cases.iter().filter(|case| case.output.get("error").is_some()).count() >= 10);
}

#[test]
fn similar_strips_are_read_as_the_typescript_reads_them() {
    let cases: Vec<PageCase> = serde_json::from_str(include_str!("../../tests/golden/source/similar.json")).unwrap();
    let differences: Vec<String> =
        cases.iter().filter_map(|case| differs(&case.name, &json!({ "items": value(&parse_similar(&case.input)) }), &case.output)).collect();
    none_differ(&differences, cases.len(), 240);
}

#[test]
fn barcodes_are_read_as_the_typescript_reads_them() {
    check::<String, Option<String>>(include_str!("../../tests/golden/source/barcode.json"), 190, |html| parse_barcode(html).map(str::to_owned));
}

#[test]
fn perfumers_and_descriptions_are_read_as_the_typescript_reads_them() {
    let cases: Vec<PageCase> = serde_json::from_str(include_str!("../../tests/golden/source/extras.json")).unwrap();
    let differences: Vec<String> = cases.iter().filter_map(|case| differs(&case.name, &value(&parse_detail_extras(&case.input)), &case.output)).collect();
    none_differ(&differences, cases.len(), 220);
}

#[test]
fn every_page_of_the_corpus_is_read_as_the_typescript_reads_it() {
    let pages: Vec<Value> = serde_json::from_str(include_str!("../../tests/golden/source/corpus.json")).unwrap();
    let mut differences = Vec::new();
    let mut changed = 0;
    for golden in &pages {
        let name = golden["page"].as_str().unwrap();
        let file = format!("{}/tests/golden/scrapers/pages/{name}.html", env!("CARGO_MANIFEST_DIR"));
        let html = std::fs::read_to_string(&file).unwrap_or_else(|err| panic!("{file}: {err}"));
        differences.extend(differs(&format!("{name}: listing"), &listing_answer(&html), &kept(golden["listing"].clone(), &mut changed)));
        differences.extend(differs(&format!("{name}: similar"), &value(&parse_similar(&html)), &golden["similar"]));
        differences.extend(differs(&format!("{name}: barcode"), &value(&parse_barcode(&html)), &golden["barcode"]));
        differences.extend(differs(&format!("{name}: extras"), &value(&parse_detail_extras(&html)), &golden["extras"]));
    }
    none_differ(&differences, pages.len(), 370);
}

// ---------- requests ----------

/// A database in memory with the catalog's tables, the configuration the golden data was
/// made with (the US at home, the EU through a proxy), and no pause between requests.
fn set_up() -> Rc<Db> {
    let mut config = Config::defaults();
    config.offers.proxies = BTreeMap::from([(Market::Eu, PROXY.to_owned())]);
    config::set(config);
    let db = database::initialize_in_memory();
    catalog::init_catalog().unwrap();
    transport::set_no_gap(true);
    db
}

fn forget(db: &Db) {
    db.exec("DELETE FROM upstream_requests; DELETE FROM upstream_state").unwrap();
}

fn answer(status: u16, body: &str, redirect: &str) -> PageResponse {
    PageResponse { status, body: body.to_owned(), redirect: redirect.to_owned() }
}

/// From now on the source answers every request with what `answer` gives for it. The
/// requests made, in order.
fn serves(answer: impl Fn(&str) -> PageResponse + 'static) -> Rc<RefCell<Vec<(String, PageRequest)>>> {
    let asked = Rc::new(RefCell::new(Vec::new()));
    let seen = asked.clone();
    transport::stand_in(move |url, request| {
        let res = answer(&url);
        seen.borrow_mut().push((url, request));
        async move { Ok(res) }
    });
    asked
}

fn urls(asked: &RefCell<Vec<(String, PageRequest)>>) -> Vec<String> {
    asked.borrow().iter().map(|(url, _)| url.clone()).collect()
}

#[test]
fn search_ranking_and_brand_pages_are_asked_at_the_typescript_s_addresses() {
    let db = set_up();
    let asked = serves(|_| answer(404, "", ""));
    rt::run_paused(async {
        let cases = read::<Value, String>(include_str!("../../tests/golden/source/requests.json"));
        assert!(cases.len() >= 680);
        let mut differences = Vec::new();
        for case in &cases {
            forget(&db);
            asked.borrow_mut().clear();
            let input = &case.input;
            let text = |field: &str| input[field].as_str().unwrap_or_default();
            let page = input["page"].as_i64().unwrap_or_default();
            let items = match text("fn") {
                "searchSource" => search_source(text("query"), Urgency::Waiting).await,
                "rankingSource" => ranking_source(text("category"), page, text("production"), text("edition"), Urgency::Waiting).await,
                "brandSource" => brand_source(text("brand"), page, Urgency::Waiting, input["slug"].as_str()).await,
                other => panic!("{other}"),
            };
            // (The source says "not found": a listing of nothing)
            assert_eq!(items.unwrap(), []);
            if urls(&asked) != [case.output.clone()] {
                differences.push(format!("{input}:\n   here       {:?}\n   TypeScript {}", urls(&asked), case.output));
            }
        }
        none_differ(&differences, cases.len(), 680);
    });
}

#[test]
fn a_fetched_page_is_what_the_typescript_makes_of_the_answer() {
    #[derive(Deserialize)]
    struct Answered {
        status: u16,
        body: String,
        redirect: String,
    }
    #[derive(Deserialize)]
    struct Input {
        url: String,
        needs: Option<String>,
        asker: String,
        response: Vec<Answered>,
    }
    let db = set_up();
    rt::run_paused(async {
        let cases = read::<Input, Value>(include_str!("../../tests/golden/source/fetch_html.json"));
        let mut differences = Vec::new();
        for case in &cases {
            forget(&db);
            let input = &case.input;
            let answers: Vec<PageResponse> = input.response.iter().map(|res| answer(res.status, &res.body, &res.redirect)).collect();
            let turn = Cell::new(0);
            let asked = serves(move |_| {
                turn.set(turn.get() + 1);
                answers.get(turn.get() - 1).cloned().unwrap_or_else(|| answer(599, "asked too often", ""))
            });
            let urgency = if input.asker == "waiting" { Urgency::Waiting } else { Urgency::Background };
            let mut output = match fetch_html(&input.url, input.needs.as_deref(), urgency, None).await {
                Ok(html) => json!({ "html": html }),
                Err(err) => json!({ "error": err.message(), "busy": err.is_source_busy() }),
            };
            output["asked"] = json!(urls(&asked));
            // What is said of a source that cannot be asked is the API's to word (errors.rs)
            let mut expected = case.output.clone();
            if expected["busy"] == json!(true) {
                expected["error"] = output["error"].clone();
            }
            differences.extend(differs(&format!("{:?} of {:?}, needing {:?}", input.asker, input.url, input.needs), &output, &expected));
        }
        none_differ(&differences, cases.len(), 190);
    });
}

#[test]
fn the_ways_to_the_source_and_their_paces_are_the_typescript_s() {
    let db = set_up();
    rt::run_paused(async {
        let cases = read::<String, Value>(include_str!("../../tests/golden/source/ways.json"));
        assert_eq!(cases.len(), 2);
        for case in &cases {
            let market = Market::named(&case.input).unwrap();
            let expected = &case.output;
            let way = route_to(market).unwrap();
            assert_eq!(way.name(), expected["name"], "{market}");
            assert_eq!(home_market() == market, expected["home"], "{market}");

            // The request leaves through the market's proxy, if it has one
            forget(&db);
            let asked = serves(|_| answer(404, "", ""));
            assert_eq!(fetch_html("https://www.parfumo.com/x", None, Urgency::Waiting, Some(&way)).await.unwrap(), "");
            let (url, request) = asked.borrow()[0].clone();
            assert_eq!(url, expected["url"]);
            assert_eq!(json!(request.proxy), expected.get("proxy").cloned().unwrap_or(Value::Null), "{market}");

            // How many requests of an age fill a window, for each urgency
            let now = clock::now_seconds();
            for probe in expected["budget"].as_array().unwrap() {
                forget(&db);
                let urgency = if probe["urgency"] == "waiting" { Urgency::Waiting } else { Urgency::Background };
                let mut full = None;
                for made in 0..=420 {
                    if !way.budget_left(urgency).unwrap() {
                        full = Some(made);
                        break;
                    }
                    db.run("INSERT INTO upstream_requests (source, at) VALUES (?, ?)", (way.name(), now - probe["age"].as_i64().unwrap())).unwrap();
                }
                assert_eq!(json!(full), probe["full"], "{market}: {probe}");
            }

            // The pause after each of eight refusals in a row
            forget(&db);
            serves(|_| answer(429, "", ""));
            let mut pauses = Vec::new();
            for _ in 0..8 {
                db.run("UPDATE upstream_state SET value = '0' WHERE key = ?", [format!("{}:paused_until", way.name())]).unwrap();
                db.exec("DELETE FROM upstream_requests").unwrap();
                assert!(way.get("https://www.parfumo.com/x", Urgency::Waiting, None).await.unwrap_err().is_source_busy());
                pauses.push(way.paused_for().unwrap());
            }
            assert_eq!(json!(pauses), expected["pauses"], "{market}");

            // The gap between two requests
            forget(&db);
            transport::set_no_gap(false);
            let at = Rc::new(RefCell::new(Vec::new()));
            let seen = at.clone();
            transport::stand_in(move |_, _| {
                seen.borrow_mut().push(clock::now_ms());
                async { Ok(answer(200, "", "")) }
            });
            way.get("https://www.parfumo.com/x", Urgency::Waiting, None).await.unwrap();
            way.get("https://www.parfumo.com/x", Urgency::Waiting, None).await.unwrap();
            transport::set_no_gap(true);
            assert_eq!(json!(at.borrow()[1] - at.borrow()[0]), expected["gapMs"], "{market}");
        }
    });
}

// ---------- what the TypeScript's tests did not cover ----------

#[test]
fn without_a_proxy_a_market_has_no_way_and_the_home_market_is_this_server_s_own() {
    config::set(Config::defaults());
    assert_eq!(home_market(), Market::Us);
    assert_eq!(route_to(Market::Us).unwrap().name(), "first");
    assert_eq!(upstream().name(), "first");
    assert!(route_to(Market::Eu).is_none());
}

#[test]
fn another_home_market_turns_the_ways_around() {
    let mut config = Config::defaults();
    config.offers.home_market = Market::Eu;
    config.offers.proxies = BTreeMap::from([(Market::Us, "http://proxy.example:8080".to_owned())]);
    config::set(config);
    assert_eq!(home_market(), Market::Eu);
    assert_eq!(route_to(Market::Eu).unwrap().name(), "first");
    assert_eq!(route_to(Market::Us).unwrap().name(), "first-us");
}

#[test]
fn the_ways_are_made_once_from_the_configuration_in_force_at_first_use() {
    config::set(Config { scraper_base_url: "https://source.example/base".into(), ..Config::defaults() });
    let db = database::initialize_in_memory();
    catalog::init_catalog().unwrap();
    transport::set_no_gap(true);
    let asked = serves(|_| answer(200, "a page", ""));
    rt::run_paused(async {
        // The source's pages are all at the origin of its address
        assert_eq!(fetch_html("https://source.example/elsewhere", None, Urgency::Waiting, None).await.unwrap(), "a page");
        let outside = fetch_html("https://www.parfumo.com/Perfumes/Creed/aventus", None, Urgency::Waiting, None).await.unwrap_err();
        assert_eq!(outside.message(), "request outside the source");
        // A later change of the settings leaves the ways as they are; addresses follow it
        config::set(Config::defaults());
        assert!(fetch_html("https://source.example/again", None, Urgency::Waiting, None).await.is_ok());
        assert_eq!(perfume_url("a/b"), "https://www.parfumo.com/Perfumes/a/b");
    });
    assert_eq!(urls(&asked), ["https://source.example/elsewhere", "https://source.example/again"]);
    assert_eq!(db.get("SELECT COUNT(*) FROM upstream_requests WHERE source = 'first'", [], |row| row.get::<_, i64>(0)).unwrap(), Some(2));
}

#[test]
fn a_request_takes_its_place_in_the_line_when_it_is_made_not_when_it_is_waited_for() {
    let _db = set_up();
    let asked = serves(|_| answer(404, "", ""));
    rt::run_paused(async {
        // Made in this order, waited for in the other
        let search = search_source("first", Urgency::Waiting);
        let brand = brand_source("Second", 1, Urgency::Waiting, None);
        let ranking = ranking_source("mens", 1, "all", "all", Urgency::Background);
        let page = fetch_html("https://www.parfumo.com/fourth", None, Urgency::Waiting, None);
        assert_eq!(page.await.unwrap(), "");
        assert_eq!(ranking.await.unwrap(), []);
        assert_eq!(brand.await.unwrap(), []);
        assert_eq!(search.await.unwrap(), []);
    });
    assert_eq!(
        urls(&asked),
        [
            "https://www.parfumo.com/s_perfumes_x.php?in=1&order=&filter=first",
            "https://www.parfumo.com/Perfumes/Second?page=1",
            "https://www.parfumo.com/s_perfumes_x.php?in=1&g_m=1&o=nr_desc",
            "https://www.parfumo.com/fourth",
        ]
    );
}

#[test]
fn a_request_is_made_even_when_nobody_waits_for_its_answer() {
    let _db = set_up();
    let asked = serves(|_| answer(404, "", ""));
    rt::run_paused(async {
        drop(search_source("dropped", Urgency::Waiting));
        rt::settle().await;
    });
    assert_eq!(urls(&asked), ["https://www.parfumo.com/s_perfumes_x.php?in=1&order=&filter=dropped"]);
}

#[test]
fn a_listing_that_was_fetched_is_parsed_and_one_that_cannot_be_read_fails() {
    let _db = set_up();
    rt::run_paused(async {
        serves(|_| answer(200, r#"<div class="pgrid"><div class="col"><div class="name"><a href="/Perfumes/Creed/aventus">Aventus</a></div></div></div>"#, ""));
        let items = search_source("aventus", Urgency::Waiting).await.unwrap();
        assert_eq!(items.iter().map(|item| (item.brand.as_str(), item.name.as_str())).collect::<Vec<_>>(), [("Creed", "Aventus")]);
        serves(|_| answer(200, r#"<div class="pgrid"><div class="col"><div class="name"><a href="/Perfumes/100%/x">X</a></div></div></div>"#, ""));
        assert_eq!(brand_source("100%", 1, Urgency::Waiting, None).await.unwrap_err().message(), "URI malformed");
        serves(|_| answer(500, "", ""));
        assert_eq!(ranking_source("unisex", 2, "all", "all", Urgency::Waiting).await.unwrap_err().message(), "HTTP 500");
    });
}

#[test]
fn a_year_or_a_count_with_a_fraction_is_kept_as_its_whole_part() {
    let card = |year: &str, votes: &str| {
        format!(
            r#"<div class="pgrid"><div class="col"><div class="name"><a href="/Perfumes/Creed/aventus">Aventus</a> <span class="release_year">{year}</span></div><div class="av_scent">8.4<span class="tv">{votes}</span></div></div></div>"#
        )
    };
    let read = |year: &str, votes: &str| {
        let item = listed(&card(year, votes)).remove(0);
        (item.year, item.votes, item.rating)
    };
    assert_eq!(read("(2010)", "8,900"), (Some(2010), Some(8900), Some(8.4)));
    // JavaScript kept 0.201 and 8.9
    assert_eq!(read("ca. 2010", "8.900"), (Some(0), Some(8), Some(8.4)));
    assert_eq!(read("", "none"), (None, None, Some(8.4)));
    assert_eq!(read(&"1".repeat(30), &"7".repeat(22)), (Some(i64::MAX), Some(i64::MAX), Some(8.4)));
    // Too long to be a number at all, in JavaScript too
    assert_eq!(read(&"1".repeat(400), ".."), (None, None, Some(8.4)));
}
