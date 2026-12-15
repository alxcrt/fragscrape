use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use futures::future::join_all;
use rusqlite::types::ValueRef;
use serde::Deserialize;
use serde_json::{Value, json};
use url::Url;

use super::*;
use crate::catalog::names::{self, Called};
use crate::catalog::source::ListingItem;
use crate::catalog::text_cases::read;
use crate::catalog::upstream::{PageResponse, transport};
use crate::config::{self, Config};
use crate::database::{self, Db};
use crate::logger::Level;

const WAITING: Urgency = Urgency::Waiting;
const BACKGROUND: Urgency = Urgency::Background;

// ---------- what the tests are made of ----------

/// A database in memory with the catalog's tables, no pause between requests, and what is
/// logged kept: what every test of the source starts from.
fn set_up() -> Rc<Db> {
    config::set(Config::defaults());
    let db = database::initialize_in_memory();
    catalog::init_catalog().unwrap();
    transport::set_no_gap(true);
    logger::capture();
    db
}

/// An entry of a brand's listing, as the Jest tests make one.
fn entry(sid: i64, name: &str, year: Option<i64>) -> Entry {
    worn(sid, name, year, Some("unisex"))
}

fn worn(sid: i64, name: &str, year: Option<i64>, gender: Option<&str>) -> Entry {
    let mut written = String::new();
    for c in name.chars() {
        if c.is_ascii_alphanumeric() || c == '_' {
            written.push(c);
        } else if !written.ends_with('-') {
            written.push('-');
        }
    }
    Entry { sid, path: format!("/perfume/Brand/{written}-{sid}.html"), name: name.to_owned(), year, gender: gender.map(str::to_owned) }
}

/// A perfume as the first source lists it.
fn listed(path: &str, name: &str, brand: &str) -> ListingItem {
    ListingItem {
        path: Some(path.to_owned()),
        name: name.to_owned(),
        brand: brand.to_owned(),
        year: Some(2020),
        gender: Some(Gender::Unisex),
        rating: Some(8.0),
        votes: Some(100),
        ..ListingItem::default()
    }
}

/// A perfume of the catalog, as most tests need one.
fn item(path: &str, name: &str, brand: &str) -> i64 {
    catalog::upsert_item(&listed(path, name, brand)).unwrap()
}

fn row(id: i64) -> CatalogRow {
    catalog::get_by_id(id).unwrap().unwrap()
}

fn answer(status: u16, body: &str, redirect: &str) -> PageResponse {
    PageResponse { status, body: body.to_owned(), redirect: redirect.to_owned() }
}

/// From now on the source answers every request with what `answer` gives for its address.
/// The addresses asked, in order.
fn serves(answer: impl Fn(&str) -> PageResponse + 'static) -> Rc<RefCell<Vec<String>>> {
    let calls = Rc::new(RefCell::new(Vec::new()));
    let seen = calls.clone();
    transport::stand_in(move |url, _| {
        let res = answer(&url);
        seen.borrow_mut().push(url);
        async move { Ok(res) }
    });
    calls
}

/// The paths of the addresses asked (`new URL(u).pathname`).
fn paths(calls: &RefCell<Vec<String>>) -> Vec<String> {
    calls.borrow().iter().map(|url| Url::parse(url).unwrap().path().to_owned()).collect()
}

/// A chooser of photos that notes whom it was asked about and does nothing.
fn looks(looked: &Rc<RefCell<Vec<i64>>>) -> impl FnOnce(CatalogRow) -> future::Ready<Result<()>> + use<> {
    let looked = looked.clone();
    move |row| {
        looked.borrow_mut().push(row.id);
        future::ready(Ok(()))
    }
}

fn nothing(_: CatalogRow) -> future::Ready<Result<()>> {
    future::ready(Ok(()))
}

/// The link stored for a perfume, which the test knows to have one.
fn link_of(id: i64) -> Link {
    linked(id).unwrap().into_link().unwrap_or_else(|| panic!("{id} has no link"))
}

// ---------- the shapes that are stored ----------

#[test]
fn a_stored_record_reads_and_writes_as_the_typescript_wrote_it() {
    let stored = r#"{"accords":[{"name":"Woody","strength":100},{"name":"Amber","strength":74.5}],"perfumers":["Jane Doe"],"rating":4.01,"votes":9925,"notes":{"top":["Pear"],"heart":[],"base":["Musk"]},"gender":"unisex"}"#;
    let detail: SecondDetail = serde_json::from_str(stored).unwrap();
    assert_eq!(detail.accords[1], Accord { name: "Amber".into(), strength: 74.5 });
    assert_eq!((detail.rating, detail.votes, detail.gender, detail.empty), (Some(4.01), Some(9925), Some(Gender::Unisex), false));
    assert_eq!(js::json(&detail), stored);
    let flat = r#"{"accords":[],"perfumers":[],"flatNotes":["Vetiver","Cedar"]}"#;
    assert_eq!(js::json(&serde_json::from_str::<SecondDetail>(flat).unwrap()), flat);
}

#[test]
fn a_page_that_could_not_be_read_is_stored_as_empty() {
    let stored = r#"{"accords":[],"perfumers":[],"empty":true}"#;
    let detail: SecondDetail = serde_json::from_str(stored).unwrap();
    assert!(detail.empty);
    assert_eq!(js::json(&detail), stored);
    assert_eq!(js::json(&SecondDetail::default()), r#"{"accords":[],"perfumers":[]}"#);
}

// ---------- the Jest tests of tests/catalog/second.test.ts ----------

// nameKey

#[test]
fn sets_concentration_punctuation_and_a_trailing_year_aside() {
    assert_eq!(name_key("Sauvage Eau de Parfum", false), names::NameKey { key: "sauvage".into(), conc: "edp", year: None });
    let key = name_key("Fleur d'Oranger 27", false);
    assert_eq!((key.key.as_str(), key.conc), ("fleurdoranger27", ""));
    assert_eq!(name_key("Fleur d Oranger 27", false).key, "fleurdoranger27");
    assert_eq!(name_key("Dior Homme Intense (2011)", false), names::NameKey { key: "diorhommeintense".into(), conc: "", year: Some(2011) });
    let key = name_key("Aventus Cologne", false);
    assert_eq!((key.key.as_str(), key.conc), ("aventus", "edc"));
}

#[test]
fn keeps_other_variants_in_the_name() {
    assert_eq!(name_key("AnOther 13 Perfume Oil", false).key, "another13perfumeoil");
    assert_eq!(name_key("Sauvage Elixir", false).key, "sauvageelixir");
}

#[test]
fn sets_wearer_words_aside_only_when_loose() {
    assert_eq!(name_key("Reflection 45 Man", false).key, "reflection45man");
    assert_eq!(name_key("Reflection 45 Man", true).key, "reflection45");
}

// matchEntry

fn called<'a>(name: &'a str, variant: Option<&'a str>, year: Option<i64>) -> Called<'a> {
    Called { name, variant, year, gender: None }
}

/// The number of the page a perfume is matched to, if any.
fn matched(row: Called<'_>, entries: &[Entry]) -> Option<i64> {
    match_entry(&row, entries).map(|entry| entry.sid)
}

fn sauvage() -> [Entry; 4] {
    [
        worn(1, "Sauvage", Some(2015), Some("male")),
        worn(2, "Sauvage Eau de Parfum", Some(2018), Some("male")),
        worn(3, "Sauvage Parfum", Some(2019), Some("male")),
        worn(4, "Sauvage Elixir", Some(2021), Some("male")),
    ]
}

#[test]
fn links_each_concentration_to_its_own_page() {
    let sauvage = sauvage();
    assert_eq!(matched(called("Sauvage", Some("Eau de Toilette"), Some(2015)), &sauvage), Some(1));
    assert_eq!(matched(called("Sauvage", Some("Eau de Parfum"), Some(2018)), &sauvage), Some(2));
    assert_eq!(matched(called("Sauvage", Some("Parfum"), Some(2019)), &sauvage), Some(3));
    assert_eq!(matched(called("Sauvage Elixir", None, Some(2021)), &sauvage), Some(4));
}

#[test]
fn never_links_a_concentration_to_another_release() {
    // Only the 2015 original exists: an Eau de Parfum from 2018 has no counterpart
    assert_eq!(matched(called("Sauvage", Some("Eau de Parfum"), Some(2018)), &sauvage()[..1]), None);
}

#[test]
fn prefers_the_release_from_the_same_year_over_a_newer_one_with_the_same_concentration() {
    let list = [entry(1, "Acqua di Giò Profondo", Some(2020)), entry(2, "Acqua di Giò Profondo Eau de Parfum (2024)", Some(2024))];
    assert_eq!(matched(called("Acqua di Giò Profondo (2020)", Some("Eau de Parfum"), Some(2020)), &list), Some(1));
    let blue = [entry(1, "Light Blue", Some(2001)), entry(2, "Light Blue Eau de Toilette", Some(2025))];
    assert_eq!(matched(called("Light Blue", Some("Eau de Toilette"), Some(2001)), &blue), Some(1));
}

#[test]
fn accepts_the_same_concentration_when_the_sources_disagree_on_the_year_by_a_little() {
    let shalimar = [entry(1, "Shalimar", Some(1925)), entry(2, "Shalimar Eau de Parfum", Some(1990))];
    assert_eq!(matched(called("Shalimar", Some("Eau de Parfum"), Some(1986)), &shalimar), Some(2));
    assert_eq!(matched(called("Solo", None, None), &[entry(1, "Solo", Some(2003))]), Some(1));
}

#[test]
fn never_links_an_original_to_a_relaunch_from_years_later() {
    assert_eq!(matched(called("Light Blue", Some("Eau de Toilette"), Some(2001)), &[entry(2, "Light Blue Eau de Toilette", Some(2025))]), None);
    assert_eq!(matched(called("Classic", None, Some(1976)), &[entry(1, "Classic", Some(2003))]), None);
}

#[test]
fn does_not_take_an_unlabelled_entry_for_a_concentration_the_source_lists_separately() {
    // The source has the original (2004, no concentration in its name) and the Eau de Parfum under 2015
    let list = [entry(52, "Instant pour Homme", Some(2004)), entry(44763, "Instant pour Homme EDP", Some(2015))];
    assert_eq!(matched(called("Instant pour Homme", Some("Eau de Parfum"), Some(2005)), &list), None);
    assert_eq!(matched(called("Instant pour Homme", Some("Eau de Toilette"), Some(2004)), &list), Some(52));
    // Without a separate entry for the concentration, a year apart is still the same perfume
    let rouge = [entry(1, "Rouge 540", Some(2015)), entry(2, "Rouge 540 Extrait de Parfum", Some(2017))];
    assert_eq!(matched(called("Rouge 540", Some("Eau de Parfum"), Some(2016)), &rouge), Some(1));
}

#[test]
fn keeps_other_variants_apart() {
    let list = [entry(1, "Another 13", Some(2010)), entry(2, "Another 13 Perfume Oil", Some(2012))];
    assert_eq!(matched(called("AnOther 13", Some("Eau de Parfum"), Some(2010)), &list), Some(1));
    assert_eq!(matched(called("AnOther 13", Some("Perfume Oil"), Some(2012)), &list), Some(2));
    assert_eq!(matched(called("AnOther 13", Some("Liquid Balm"), Some(2020)), &list), None);
}

#[test]
fn sets_wearer_words_aside_only_when_year_and_gender_agree() {
    let list = [
        worn(1, "Reflection Man", Some(2006), Some("male")),
        worn(2, "Reflection Woman", Some(2006), Some("female")),
        worn(3, "Reflection 45 Man", Some(2021), Some("male")),
    ];
    assert_eq!(matched(Called { name: "Reflection 45", variant: None, year: Some(2021), gender: Some("male") }, &list), Some(3));
    let blue = [worn(1, "Light Blue Eau Intense", Some(2017), Some("female"))];
    assert_eq!(matched(Called { name: "Light Blue pour Homme Eau Intense", variant: None, year: Some(2017), gender: Some("male") }, &blue), None);
}

#[test]
fn gives_no_link_on_a_tie() {
    assert_eq!(matched(called("Twin", None, None), &[entry(1, "Twin", Some(2001)), entry(2, "Twin", Some(2010))]), None);
}

// sameBrand

#[test]
fn compares_whole_words_not_parts_of_them() {
    assert!(same_brand("Kilian", "By Kilian"));
    assert!(same_brand("Paco Rabanne", "Rabanne"));
    assert!(same_brand("Dolce & Gabbana", "Dolce Gabbana"));
    assert!(same_brand("Hermès", "Hermes"));
    assert!(!same_brand("Lab", "Le Labo"));
    assert!(!same_brand("Ali", "Kayali"));
    assert!(!same_brand("Mona", "Montana"));
    assert!(!same_brand("", "Anything"));
}

// parseBrandPage

#[test]
fn reads_name_year_and_gender_from_each_perfume_link() {
    let html = r#"
      <a href="/perfume/Le-Labo/Another-13-10131.html" title="Le Labo Another 13 unisex 2010">x</a>
      <a href="/perfume/Le-Labo/Another-13-10131.html" title="Le Labo Another 13 unisex 2010">again</a>
      <a href="/perfume/Le-Labo/Lys-41-18923.html" title="Le Labo Lys 41 female 2013">x</a>
      <a href="/perfume/Le-Labo/Fleur-d-Oranger-27-6340.html" title="Le Labo Fleur d&#039;Oranger 27 unisex 2006">x</a>
      <a href="/perfume/Le-Labo/Lys-41-Perfume-Oil-17277.html" title="Le Labo Lys 41 Perfume Oil unisex &nbsp;">x</a>
      <a href="/perfume/Le-Labo/../../evil-1.html" title="Le Labo Evil unisex 2000">x</a>
      <a href="/designers/Le-Labo.html" title="Le Labo">x</a>"#;
    let at = |sid: i64, path: &str, name: &str, year: Option<i64>, gender: &str| Entry {
        sid,
        path: path.into(),
        name: name.into(),
        year,
        gender: Some(gender.into()),
    };
    assert_eq!(
        parse_brand_page(html, None),
        [
            at(10131, "/perfume/Le-Labo/Another-13-10131.html", "Another 13", Some(2010), "unisex"),
            at(18923, "/perfume/Le-Labo/Lys-41-18923.html", "Lys 41", Some(2013), "female"),
            at(6340, "/perfume/Le-Labo/Fleur-d-Oranger-27-6340.html", "Fleur d'Oranger 27", Some(2006), "unisex"),
            at(17277, "/perfume/Le-Labo/Lys-41-Perfume-Oil-17277.html", "Lys 41 Perfume Oil", None, "unisex"),
        ]
    );
}

#[test]
fn leaves_out_links_to_other_brands_when_the_page_brand_is_given() {
    let html = concat!(
        r#"<a href="/perfume/Le-Labo/Santal-33-12201.html" title="Le Labo Santal 33 unisex 2011">x</a>"#,
        r#"<a href="/perfume/Other-House/Santal-33-5.html" title="Other House Santal 33 unisex 2011">popular</a>"#
    );
    let sids = |slug: Option<&str>| parse_brand_page(html, slug).iter().map(|entry| entry.sid).collect::<Vec<_>>();
    assert_eq!(sids(Some("Le-Labo")), [12201]);
    assert_eq!(sids(None), [12201, 5]);
}

#[test]
fn strips_a_brand_written_differently_in_the_title() {
    let html = r#"<a href="/perfume/Dolce-Gabbana/Light-Blue-485.html" title="Dolce&amp;Gabbana Light Blue female 2001">x</a>"#;
    let entries = parse_brand_page(html, None);
    assert_eq!((entries[0].name.as_str(), entries[0].year), ("Light Blue", Some(2001)));
}

// parseDetailPage

#[test]
fn reads_rating_accords_notes_perfumer_and_gender() {
    let html = r#"
    <h1>Another 13 Le Labo <span>for women and men</span></h1>
    <p itemprop="aggregateRating"><span itemprop="ratingValue">4.01</span> out of <span itemprop="bestRating">5</span>
      with <span itemprop="ratingCount" content="9925">9,925</span> votes</p>
    <a href="/accords-search/?musky=100&amp;amber=74&amp;woody=51&amp;white+floral=20&amp;f_from_perfume_id=10131">Search by accords</a>
    <pyramid-level-new notes="top"><span class="pyramid-note-label"> Pear </span><span class="pyramid-note-label">Citruses</span></pyramid-level-new>
    <pyramid-level-new notes="middle"><span class="pyramid-note-label">Ambrette (Musk Mallow)</span></pyramid-level-new>
    <pyramid-level-new notes="base"><span class="pyramid-note-label">Iso E Super</span><span class="pyramid-note-label">Iso E Super</span></pyramid-level-new>
    <a href="/noses/">Perfumers</a><a href="/noses/Nathalie_Lorson.html">x</a>"#;
    let accord = |name: &str, strength: f64| Accord { name: name.into(), strength };
    assert_eq!(
        parse_detail_page(html),
        SecondDetail {
            rating: Some(4.01),
            votes: Some(9925),
            accords: vec![accord("Musky", 100.0), accord("Amber", 74.0), accord("Woody", 51.0), accord("White Floral", 20.0)],
            notes: Some(NotePyramid {
                top: vec!["Pear".into(), "Citruses".into()],
                heart: vec!["Ambrette (Musk Mallow)".into()],
                base: vec!["Iso E Super".into()]
            }),
            perfumers: vec!["Nathalie Lorson".into()],
            gender: Some(Gender::Unisex),
            ..SecondDetail::default()
        }
    );
}

#[test]
fn keeps_notes_without_a_pyramid_as_a_flat_list() {
    let flat = r#"<h1>X <span>for men</span></h1><span class="pyramid-note-label">Vetiver</span><span class="pyramid-note-label">Cedar</span>"#;
    assert_eq!(
        parse_detail_page(flat),
        SecondDetail { flat_notes: Some(vec!["Vetiver".into(), "Cedar".into()]), gender: Some(Gender::Male), ..SecondDetail::default() }
    );
}

// links and the request budget

/// The perfume of the first of these tests, and the listing of its house, stored.
fn another_13(db: &Db) -> i64 {
    let id = catalog::upsert_item(&ListingItem {
        media_key: Some("aaaaaa".into()),
        image: Some("perfumes/aa/aaaaaa_another-13-le-labo_1200.jpg".into()),
        variant: Some("Eau de Parfum".into()),
        year: Some(2010),
        rating: Some(7.5),
        votes: Some(1266),
        ..listed("Le_Labo/another-13", "AnOther 13", "Le Labo")
    })
    .unwrap();
    db.run("INSERT INTO second_brand (key, entries) VALUES ('lelabo', ?)", [js::json(&[entry(10131, "Another 13", Some(2010))])]).unwrap();
    id
}

#[test]
fn stores_a_link_and_the_photo_choice() {
    let db = set_up();
    let calls = serves(|_| answer(404, "", ""));
    rt::run_paused(async {
        let id = another_13(&db);
        db.exec("DELETE FROM second_brand").unwrap();
        assert_eq!(linked(id).unwrap(), Linked::Unknown);
        assert!(link_needs_request(&row(id)).unwrap());
        db.run("INSERT INTO second_brand (key, entries) VALUES ('lelabo', ?)", [js::json(&[entry(10131, "Another 13", Some(2010))])]).unwrap();
        assert!(!link_needs_request(&row(id)).unwrap());
        let link = link(&row(id), BACKGROUND).await.unwrap().unwrap();
        assert_eq!((link.sid, link.photo), (10131, None));
        set_photo_choice(id, Some(true)).unwrap();
        let stored = link_of(id);
        assert_eq!((stored.sid, stored.photo), (10131, Some(true)));
        assert!(photo_url(10131).ends_with("/o.10131.jpg"));
    });
    assert_eq!(*calls.borrow(), [] as [&str; 0]);
}

#[test]
fn remembers_that_a_perfume_has_no_counterpart() {
    let db = set_up();
    rt::run_paused(async {
        // (The listing of the house is stored, as the test before left it)
        another_13(&db);
        let id = catalog::upsert_item(&ListingItem {
            media_key: Some("bbbbbb".into()),
            gender: None,
            rating: None,
            votes: None,
            ..listed("Le_Labo/ghost", "Ghost", "Le Labo")
        })
        .unwrap();
        assert_eq!(link(&row(id), BACKGROUND).await.unwrap(), None);
        assert_eq!(linked(id).unwrap(), Linked::Nowhere);
    });
}

/// The listing of a house, stored.
fn house(db: &Db, key: &str, entries: &[Entry]) {
    db.run("INSERT OR REPLACE INTO second_brand (key, entries) VALUES (?, ?)", (key, js::json(entries))).unwrap();
}

/// A perfume as a card of a "similar" strip or a listing gives it.
fn perfume(path: &str, brand: &str, name: &str, variant: Option<&str>, year: Option<i64>) -> i64 {
    catalog::upsert_item(&ListingItem { variant: variant.map(str::to_owned), year, ..listed(path, name, brand) }).unwrap()
}

/// The page a perfume is linked to when it is looked for now.
async fn found(id: i64) -> Option<i64> {
    link(&row(id), BACKGROUND).await.unwrap().map(|link| link.sid)
}

/// 15 December 2026, Lattafa's Angham: no notes although the second source had them.
#[test]
fn looks_for_a_perfume_again_once_its_entry_says_more_than_when_it_was_not_found() {
    let db = set_up();
    rt::run_paused(async {
        // The source also has an Eau de Parfum by name, so a card that says no year proves nothing
        house(&db, "lattafa", &[entry(96768, "Angham", Some(2024)), entry(2, "Yara Eau de Parfum", Some(2023))]);
        let card = |year| perfume("Lattafa/angham-eau-de-parfum-1", "Lattafa", "Angham", Some("Eau de Parfum"), year);
        let id = card(None);
        assert_eq!(found(id).await, None);
        // The same card again tells nothing new: not looked for anew
        assert_eq!((card(None), linked(id).unwrap()), (id, Linked::Nowhere));
        // Its listing has the year
        assert_eq!((card(Some(2024)), linked(id).unwrap()), (id, Linked::Unknown));
        assert_eq!(found(id).await, Some(96768));
        // A link stays, whatever is listed later
        assert_eq!((card(Some(2023)), link_of(id).sid), (id, 96768));
    });
}

#[test]
fn links_a_concentration_without_a_year_where_the_source_never_writes_that_concentration() {
    let db = set_up();
    rt::run_paused(async {
        let superz =
            [entry(91334, "Soho", Some(2024)), entry(79427, "Mystery Saffron", Some(2022)), entry(3, "Twin", Some(2020)), entry(4, "Twin", Some(2023))];
        house(&db, "superz", &superz);
        let of = |name: &str, variant, year| perfume(&format!("superz/{name}-{variant:?}"), "Superz.", name, Some(variant), year);
        assert_eq!(found(of("Soho", "Extrait de Parfum", None)).await, Some(91334));
        // With a year of its own the rules have decided already
        assert_eq!(found(of("Mystery Saffron", "Extrait de Parfum", Some(2012))).await, None);
        assert_eq!(found(of("Twin", "Extrait de Parfum", None)).await, None);
        // Two perfumes of the house have the name: either could be the one the source has
        let edp = of("Mystery Saffron", "Eau de Parfum", None);
        assert_eq!(found(edp).await, None);
        // The source writes the concentration for this house: the perfume without it is another version
        house(&db, "dior", &[entry(1, "Sauvage", Some(2015)), entry(2, "Homme Eau de Parfum", Some(2020))]);
        assert_eq!(found(perfume("Dior/sauvage-edp", "Dior", "Sauvage", Some("Eau de Parfum"), None)).await, None);
    });
}

#[test]
fn links_a_perfume_whose_name_begins_with_its_house() {
    let db = set_up();
    rt::run_paused(async {
        let entries = [entry(55791, "Amber Oud Tobacco Edition", Some(2019)), entry(2, "Amber Oud Rouge", Some(2021)), entry(3, "Junoon", Some(2019))];
        house(&db, "alharamain", &entries);
        let of = |name: &str, year| perfume(&format!("Al_Haramain/{name}"), "Al Haramain", name, None, year);
        assert_eq!(found(of("Haramain Amber Oud Tobacco Edition", Some(2019))).await, Some(55791));
        // Another release, and a name of which a single word is left
        assert_eq!(found(of("Haramain Amber Oud Rouge", Some(2005))).await, None);
        assert_eq!(found(of("Haramain Junoon", Some(2019))).await, None);
        // The perfume that has the name as the source writes it is the one
        let plain = of("Amber Oud Rouge", Some(2021));
        assert_eq!(found(plain).await, Some(2));
        assert_eq!(found(of("Al Haramain Amber Oud Rouge", Some(2021))).await, None);
    });
}

// fetching through the budgeted queue

const BRAND_HTML: &str = concat!(
    r#"<a href="/perfume/By-Kilian/Angels-Share-62615.html" title="By Kilian Angels' Share unisex 2020">x</a>"#,
    r#"<a href="/perfume/Other-House/Angels-Share-999.html" title="Other House Angels' Share unisex 2020">from a side bar</a>"#
);
const DETAIL_HTML: &str =
    r#"<h1>Angels' Share <span>for women and men</span></h1><span itemprop="ratingValue">4.3</span><span itemprop="ratingCount" content="1000">1,000</span>"#;

#[test]
fn follows_a_brand_redirect_on_the_same_host_links_the_perfume_and_stores_its_details() {
    let _db = set_up();
    let calls = serves(|url| {
        if url.ends_with("/designers/Kilian.html") {
            answer(301, "", "https://www.fragrantica.com/designers/By-Kilian.html")
        } else if url.ends_with("/designers/By-Kilian.html") {
            answer(200, BRAND_HTML, "")
        } else {
            answer(200, DETAIL_HTML, "")
        }
    });
    rt::run_paused(async {
        let id = item("Kilian/angels-share", "Angels' Share", "Kilian");
        let detail = fetch_detail(&row(id), WAITING).await.unwrap().unwrap();
        assert_eq!((detail.rating, detail.votes, detail.gender), (Some(4.3), Some(1000), Some(Gender::Unisex)));
        assert_eq!(paths(&calls), ["/designers/Kilian.html", "/designers/By-Kilian.html", "/perfume/By-Kilian/Angels-Share-62615.html"]);
        assert_eq!(link_of(id).sid, 62615);
        let stored = stored_detail(id).unwrap().unwrap();
        assert_eq!((stored.fresh, stored.detail.rating), (true, Some(4.3)));
        // Stored: asking again makes no request
        assert_eq!(detail_for(&row(id), 10).await.unwrap().unwrap().rating, Some(4.3));
        assert_eq!(calls.borrow().len(), 3);
    });
}

#[test]
fn reads_the_listing_of_a_house_as_large_as_the_largest_one_through_a_redirect() {
    let db = set_up();
    // The Dua Brand, 5 December 2026: 3,490 perfumes on one 21.8 MB page, each in a card of about
    // 6 KB and linked twice (grid and list). Its listing had failed every day at the 6 MB a page may have
    let sources = r#"<source type="image/avif" srcset="https://fimgs.net/mdimg/perfume-thumbs/dark-270x270.1.avif 1x">"#.repeat(60);
    let card = |n: usize| {
        let link = format!(r#"<a href="/perfume/The-Dua-Brand/Scent-{n}-{}.html" title="The Dua Brand Scent {n} unisex 2024">"#, 200_000 + n);
        format!(r#"{link}<div class="tw-gridlist-card-base">{sources}</div></a>{link}Scent {n}</a>"#)
    };
    let page = Rc::new((1..=3490).map(card).collect::<Vec<_>>().join("\n"));
    assert!(page.len() > 20 * 1024 * 1024);
    let calls = Rc::new(RefCell::new(Vec::new()));
    let limits = Rc::new(RefCell::new(Vec::new()));
    let (called, limited) = (calls.clone(), limits.clone());
    transport::stand_in(move |url, request| {
        limited.borrow_mut().push(request.max_bytes);
        let res = if url.ends_with("/designers/Dua-Brand.html") {
            Ok(answer(301, "", "/designers/The-Dua-Brand.html"))
        } else if page.len() > request.max_bytes.unwrap_or(6 * 1024 * 1024) {
            // As curl does: a page larger than the request takes (6 MB unless it says more) is a failure
            Err(Error::new("request failed: the page is larger than the request takes"))
        } else {
            Ok(PageResponse { status: 200, body: String::clone(&page), redirect: String::new() })
        };
        called.borrow_mut().push(url);
        async move { res }
    });
    rt::run_paused(async {
        let id = item("The_Dua_Brand/scent-3490", "Scent 3490", "Dua Brand");
        assert_eq!(link(&row(id), BACKGROUND).await.unwrap().unwrap().sid, 203_490);
        assert_eq!(paths(&calls), ["/designers/Dua-Brand.html", "/designers/The-Dua-Brand.html"]);
        assert_eq!(limits.borrow()[0], limits.borrow()[1]);
        assert_eq!(limits.borrow()[0], Some(LISTING_MAX_BYTES));
        let stored =
            db.get("SELECT failed, json_array_length(entries) FROM second_brand WHERE key = 'duabrand'", [], |row| Ok((row.get(0)?, row.get(1)?))).unwrap();
        assert_eq!(stored, Some((0_i64, 3490_i64)));
    });
}

#[test]
fn never_follows_a_redirect_to_another_host_and_treats_the_front_page_as_no_such_brand() {
    let _db = set_up();
    let calls =
        serves(
            |url| {
                if url.contains("Evil") { answer(302, "", "https://example.com/designers/Evil.html") } else { answer(301, "", "https://www.fragrantica.com/") }
            },
        );
    rt::run_paused(async {
        let a = item("Evil/one", "One", "Evil");
        let b = item("Nobody/two", "Two", "Nobody");
        assert_eq!(link(&row(a), WAITING).await.unwrap(), None);
        assert_eq!(link(&row(b), WAITING).await.unwrap(), None);
        assert_eq!(calls.borrow().len(), 2);
        assert_eq!(linked(a).unwrap(), Linked::Nowhere);
    });
}

#[test]
fn rejects_a_brand_page_that_belongs_to_a_different_brand() {
    let _db = set_up();
    serves(|url| {
        if url.ends_with("/Mona.html") {
            answer(301, "", "/designers/Montana.html")
        } else {
            answer(200, r#"<a href="/perfume/Montana/Solo-1.html" title="Montana Solo unisex 2020">x</a>"#, "")
        }
    });
    rt::run_paused(async {
        let id = item("Mona/solo", "Solo", "Mona");
        assert_eq!(link(&row(id), WAITING).await.unwrap(), None);
    });
}

#[test]
fn pauses_after_a_refusal_and_makes_no_further_requests() {
    let _db = set_up();
    let calls = serves(|_| answer(429, "", ""));
    rt::run_paused(async {
        let id = item("Paused/x", "X", "Paused");
        assert!(link(&row(id), WAITING).await.unwrap_err().is_source_busy());
        assert!(upstream().paused().unwrap());
        assert!(link(&row(id), WAITING).await.unwrap_err().is_source_busy());
        assert_eq!(calls.borrow().len(), 1);
        // A response is never held up or failed by this: it simply has no second-source data
        assert_eq!(detail_for(&row(id), 10).await.unwrap(), None);
        assert_eq!(linked(id).unwrap(), Linked::Unknown);
    });
}

// a page that cannot be read

#[test]
fn a_page_that_cannot_be_read_is_remembered_so_it_is_not_fetched_again_in_a_loop() {
    let db = set_up();
    let calls = serves(|url| {
        if url.contains("/designers/Gone") {
            answer(200, r#"<a href="/perfume/Gone/Gone-5.html" title="Gone Gone unisex 2020">x</a>"#, "")
        } else {
            answer(404, "", "")
        }
    });
    let page_calls = || calls.borrow().iter().filter(|url| url.contains("/perfume/Gone/")).count();
    rt::run_paused(async {
        let id = catalog::upsert_item(&ListingItem { gender: None, rating: None, votes: None, ..listed("Gone/gone", "Gone", "Gone") }).unwrap();
        // (What the TypeScript's tests before this one had left to work through: a perfume
        // that is not linked, and one that is and has no details)
        let unlinked = item("Paused/x", "X", "Paused");
        let linked_only = item("Le_Labo/another-13", "AnOther 13", "Le Labo");
        db.run("INSERT INTO second_link (id, sid, path) VALUES (?, 10131, '/perfume/Le-Labo/Another-13-10131.html')", [linked_only]).unwrap();

        assert_eq!(fetch_detail(&row(id), BACKGROUND).await.unwrap(), None);
        let stored = stored_detail(id).unwrap().unwrap();
        assert!(stored.fresh && stored.detail.empty);
        assert_eq!(known_detail(id).unwrap(), None);
        assert_eq!(detail_for(&row(id), 10).await.unwrap(), None);
        assert_eq!(page_calls(), 1);
        // The background pass works through everything else and never asks for this page again
        db.exec("DELETE FROM upstream_requests").unwrap();
        let mut steps = 0;
        while steps < 40 && enrich_step(nothing).await == Step::Worked {
            db.exec("DELETE FROM upstream_requests").unwrap();
            steps += 1;
        }
        assert_eq!(steps, 2);
        assert_eq!(linked(unlinked).unwrap(), Linked::Nowhere);
        assert!(stored_detail(linked_only).unwrap().unwrap().detail.empty);
        assert_eq!(page_calls(), 1);
        assert_eq!(enrich_step(nothing).await, Step::Idle);
    });
}

// photo choice for perfumes that already have a cut-out

#[test]
fn photo_choice_asks_once_and_when_it_cannot_be_decided_leaves_it_open_until_the_next_day() {
    let db = set_up();
    let pages = serves(|_| answer(200, r#"<span itemprop="ratingValue">4.1</span>"#, ""));
    rt::run_paused(async {
        let id = catalog::upsert_item(&ListingItem {
            media_key: Some("cccccc".into()),
            image: Some("perfumes/cc/cccccc_decide-le-labo_1200.jpg".into()),
            year: Some(2015),
            gender: None,
            votes: Some(999_999),
            ..listed("Le_Labo/decide", "Decide", "Le Labo")
        })
        .unwrap();
        db.run("INSERT INTO second_link (id, sid, path) VALUES (?, 7, ?)", (id, "/perfume/Le-Labo/Decide-7.html")).unwrap();
        db.run("INSERT INTO image_meta (id, bounds, model) VALUES (?, NULL, 'bria+glass2')", [id]).unwrap();
        let asked = Rc::new(RefCell::new(Vec::new()));
        // The chooser cannot decide (a photo did not download)
        assert_eq!(enrich_step(looks(&asked)).await, Step::Chose);
        assert_eq!(*asked.borrow(), [id]);
        assert_eq!(link_of(id).photo, None);
        // The next step leaves the chooser alone and goes on to other work: this perfume's details
        assert_eq!(enrich_step(looks(&asked)).await, Step::Worked);
        assert_eq!(*asked.borrow(), [id]);
        assert_eq!(paths(&pages), ["/perfume/Le-Labo/Decide-7.html"]);
        db.run("UPDATE second_link SET photo_tried_at = datetime('now', '-2 days') WHERE id = ?", [id]).unwrap();
        let chose = {
            let asked = asked.clone();
            move |row: CatalogRow| {
                asked.borrow_mut().push(row.id);
                future::ready(set_photo_choice(row.id, Some(true)))
            }
        };
        assert_eq!(enrich_step(chose).await, Step::Chose);
        assert_eq!(link_of(id).photo, Some(true));
    });
}

// photo choices made by hand

/// Known from a search only (no page here): the background has no details to fetch for it.
/// A choice the rules made carries the time it was made.
fn linked_perfume(db: &Db, name: &str, sid: i64, photo: Option<i64>) -> i64 {
    let id = catalog::insert_from_search(name, "Hand", Some(2020), None).unwrap();
    db.run(
        "INSERT INTO second_link (id, sid, path, photo, photo_tried_at) VALUES (?, ?, ?, ?, CASE WHEN ? IS NULL THEN NULL ELSE datetime('now') END)",
        (id, sid, format!("/perfume/Hand/{name}-{sid}.html"), photo, photo),
    )
    .unwrap();
    id
}

#[test]
fn photo_choices_made_by_hand_are_kept_whatever_the_rules_choose_later_until_handed_back() {
    let db = set_up();
    let id = linked_perfume(&db, "Travel-Spray", 801, Some(0));
    assert!(choose_photo_by_hand(id, Some(true)).unwrap());
    assert_eq!(link_of(id).photo, Some(true));
    // The rules, or a photo that did not download, change nothing
    set_photo_choice(id, Some(false)).unwrap();
    set_photo_choice(id, None).unwrap();
    assert_eq!(link_of(id).photo, Some(true));
    // Handed back: open, for the rules to choose again; then theirs to set
    assert!(choose_photo_by_hand(id, None).unwrap());
    assert_eq!(link_of(id).photo, None);
    set_photo_choice(id, Some(false)).unwrap();
    assert_eq!(link_of(id).photo, Some(false));
}

#[test]
fn photo_choices_made_by_hand_need_a_linked_page() {
    let db = set_up();
    let id = catalog::insert_from_search("Unlinked", "Hand", Some(2020), None).unwrap();
    assert!(!choose_photo_by_hand(id, Some(true)).unwrap());
    db.run("INSERT INTO second_link (id, sid, path) VALUES (?, NULL, NULL)", [id]).unwrap();
    assert!(!choose_photo_by_hand(id, Some(true)).unwrap());
}

#[test]
fn photo_choices_made_by_hand_stay_when_the_rules_choices_of_the_second_photo_are_reopened() {
    let db = set_up();
    // (A perfume of another test, which the rules had given the second photo)
    linked_perfume(&db, "Of-Another-Test", 800, Some(1));
    let auto = linked_perfume(&db, "Boxed", 802, Some(1));
    let kept = linked_perfume(&db, "First-Chosen", 803, Some(0));
    let hand = linked_perfume(&db, "By-Hand", 804, None);
    choose_photo_by_hand(hand, Some(true)).unwrap();
    // Other tests' perfumes share this database: theirs are reopened too, and put back after
    let others: Vec<(i64, Option<String>)> = db
        .all("SELECT id, photo_tried_at FROM second_link WHERE photo = 1 AND photo_by_hand = 0 AND id <> ?", [auto], |row| Ok((row.get(0)?, row.get(1)?)))
        .unwrap();
    assert_eq!(others.len(), 1);
    assert_eq!(reopen_second_photo_choices().unwrap(), others.len() + 1);
    // Open and not "tried": the background chooses again soon, not a day later
    assert_eq!(link_of(auto).photo, None);
    assert_eq!(db.get("SELECT photo_tried_at FROM second_link WHERE id = ?", [auto], |row| row.get::<_, Option<String>>(0)).unwrap(), Some(None));
    assert_eq!(link_of(kept).photo, Some(false));
    assert_eq!(link_of(hand).photo, Some(true));
    for (id, tried_at) in &others {
        db.run("UPDATE second_link SET photo = 1, photo_tried_at = ? WHERE id = ?", (tried_at, id)).unwrap();
    }
    db.run("UPDATE second_link SET photo = 1 WHERE id = ?", [auto]).unwrap();
    assert_eq!(reopen_second_photo_choices().unwrap(), 2);
}

// the "coming soon" graphic

#[test]
fn the_coming_soon_graphic_means_no_photo_for_a_week_then_the_perfume_is_looked_at_again_at_most_once_a_day() {
    let db = set_up();
    rt::run_paused(async {
        let id = catalog::insert_from_search("Soon", "Coming", Some(2026), None).unwrap();
        set_link(id, 901, "/perfume/Coming/Soon-901.html").unwrap();
        assert!(!link_of(id).no_photo);
        set_no_photo(id, true).unwrap();
        assert!(link_of(id).no_photo);
        // Whatever else the background step finds to do is answered "not found"
        serves(|_| answer(404, "", ""));
        let looked = Rc::new(RefCell::new(Vec::new()));
        // Not due yet
        enrich_step(looks(&looked)).await;
        assert!(!looked.borrow().contains(&id));
        db.run("UPDATE second_link SET photo_none_at = datetime('now', '-8 days') WHERE id = ?", [id]).unwrap();
        assert!(!link_of(id).no_photo);
        assert_eq!(enrich_step(looks(&looked)).await, Step::Chose);
        assert_eq!(*looked.borrow(), [id]);
        // The look told nothing (the photo did not download): not again until tomorrow
        assert!(link_of(id).no_photo);
        enrich_step(looks(&looked)).await;
        assert_eq!(*looked.borrow(), [id]);
        // A perfume with a photo of the first source needs no second look: it has a photo anyway
        let own = catalog::upsert_item(&ListingItem {
            media_key: Some("c5c5c5".into()),
            image: Some("perfumes/c5/c5c5c5_own-coming_1200.jpg".into()),
            year: Some(2026),
            gender: None,
            votes: Some(99_999_999),
            ..listed("Coming/own", "Own", "Coming")
        })
        .unwrap();
        db.run(
            "INSERT INTO second_link (id, sid, path, photo, photo_none_at) VALUES (?, 902, '/perfume/Coming/Own-902.html', 0, datetime('now', '-30 days'))",
            [own],
        )
        .unwrap();
        enrich_step(looks(&looked)).await;
        assert_eq!(*looked.borrow(), [id]);
        // A real photo clears it
        set_no_photo(id, false).unwrap();
        assert_eq!(db.get("SELECT photo_none_at FROM second_link WHERE id = ?", [id], |row| row.get::<_, Option<String>>(0)).unwrap(), Some(None));
    });
}

// budget shares and failures

#[test]
fn uses_the_background_share_when_nothing_waits_for_the_answer() {
    let db = set_up();
    let calls = serves(|_| answer(200, r#"<a href="/perfume/Share/One-11.html" title="Share One unisex 2020">x</a>"#, ""));
    rt::run_paused(async {
        let id = item("Share/one", "One", "Share");
        let now = clock::now_seconds();
        // The background share of the ten-minute window (4) is used up; the waiting share (8) is not
        for _ in 0..4 {
            db.run("INSERT INTO upstream_requests (source, at) VALUES ('second', ?)", [now]).unwrap();
        }
        assert_eq!(detail_for(&row(id), 0).await.unwrap(), None);
        // A wait does not help either while two requests (listing, then page) are needed
        assert_eq!(detail_for(&row(id), 50).await.unwrap(), None);
        rt::sleep(20).await;
        assert_eq!(calls.borrow().len(), 0);
    });
}

#[test]
fn remembers_a_brand_listing_that_failed_instead_of_asking_again_for_each_of_its_perfumes() {
    let db = set_up();
    let calls = serves(|_| answer(500, "", ""));
    rt::run_paused(async {
        let a = item("Broken/a", "A", "Broken");
        let b = item("Broken/b", "B", "Broken");
        assert!(link(&row(a), BACKGROUND).await.unwrap_err().is_source_busy());
        assert!(link(&row(b), BACKGROUND).await.unwrap_err().is_source_busy());
        assert_eq!(calls.borrow().len(), 1);
        // The perfumes stay unlinked (not "no counterpart"), and the listing is tried again a day later
        assert_eq!(linked(a).unwrap(), Linked::Unknown);
        db.exec("UPDATE second_brand SET fetched_at = datetime('now', '-2 days') WHERE key = 'broken'").unwrap();
        serves(|_| answer(200, r#"<a href="/perfume/Broken/A-21.html" title="Broken A unisex 2020">x</a>"#, ""));
        assert_eq!(link(&row(a), BACKGROUND).await.unwrap().unwrap().sid, 21);
    });
    assert_eq!(logger::captured_at(Level::Warn), ["Second source listing for \"Broken\" failed: second source HTTP 500"]);
}

#[test]
fn renews_an_unreadable_page_record_so_the_background_pass_does_not_ask_for_it_again_and_again() {
    let db = set_up();
    let calls = serves(|_| answer(404, "", ""));
    rt::run_paused(async {
        let id = item("Stale/x", "X", "Stale");
        db.run("INSERT INTO second_brand (key, entries) VALUES ('stale', ?)", [js::json(&[entry(31, "X", Some(2020))])]).unwrap();
        db.run(
            "INSERT INTO second_detail (id, data, fetched_at) VALUES (?, ?, datetime('now', '-10 days'))",
            (id, r#"{"accords":[],"perfumers":[],"empty":true}"#),
        )
        .unwrap();
        assert!(!stored_detail(id).unwrap().unwrap().fresh);
        assert_eq!(fetch_detail(&row(id), BACKGROUND).await.unwrap(), None);
        let stored = stored_detail(id).unwrap().unwrap();
        assert!(stored.fresh && stored.detail.empty);
        // Good details survive a refresh that cannot be read, and are not asked for again either
        db.run(
            "UPDATE second_detail SET data = ?, fetched_at = datetime('now', '-40 days') WHERE id = ?",
            (r#"{"accords":[],"perfumers":[],"rating":4.5,"votes":10}"#, id),
        )
        .unwrap();
        assert_eq!(fetch_detail(&row(id), BACKGROUND).await.unwrap(), None);
        let stored = stored_detail(id).unwrap().unwrap();
        assert_eq!((stored.fresh, stored.detail.rating), (true, Some(4.5)));
        assert_eq!(calls.borrow().len(), 2);
    });
}

// brands that cannot be asked now

#[test]
fn brands_that_cannot_be_asked_now_never_hide_the_brands_behind_them_however_many_of_their_perfumes_come_first() {
    let db = set_up();
    rt::run_paused(async {
        // (Perfumes of the tests before)
        item("Le_Labo/another-13", "AnOther 13", "Le Labo");
        item("Gone/gone", "Gone", "Gone");
        // Everything linkable so far is linked; then 250 very popular perfumes of a brand whose listing failed
        for id in db.all("SELECT id FROM catalog", [], |row| row.get::<_, i64>(0)).unwrap() {
            db.run("INSERT OR IGNORE INTO second_link (id, sid, path, photo) VALUES (?, NULL, NULL, NULL)", [id]).unwrap();
        }
        db.exec("INSERT OR REPLACE INTO second_brand (key, entries, failed) VALUES ('downbrand', '[]', 1)").unwrap();
        db.transaction(|| {
            for i in 0..250 {
                catalog::upsert_item(&ListingItem {
                    gender: None,
                    rating: Some(9.0),
                    votes: Some(9_000_000 - i),
                    ..listed(&format!("Downbrand/p{i}"), &format!("Perfume {i}"), "Downbrand")
                })?;
            }
            Ok(())
        })
        .unwrap();
        let healthy =
            catalog::upsert_item(&ListingItem { gender: None, rating: Some(7.0), votes: Some(3), ..listed("Upbrand/one", "One", "Upbrand") }).unwrap();
        let calls = serves(|_| answer(200, r#"<a href="/perfume/Upbrand/One-41.html" title="Upbrand One unisex 2020">x</a>"#, ""));
        assert_eq!(enrich_step(nothing).await, Step::Worked);
        assert_eq!(paths(&calls), ["/designers/Upbrand.html"]);
        assert_eq!(link_of(healthy).sid, 41);
    });
}

#[test]
fn brands_that_cannot_be_asked_now_keep_using_a_stored_listing_when_its_refresh_fails() {
    let db = set_up();
    rt::run_paused(async {
        db.run(
            "INSERT OR REPLACE INTO second_brand (key, entries, failed, fetched_at) VALUES ('oldlist', ?, 0, datetime('now', '-20 days'))",
            [js::json(&[entry(51, "First", Some(2020)), entry(52, "Second", Some(2021))])],
        )
        .unwrap();
        let plain = |path: &str, name: &str, year: i64| {
            catalog::upsert_item(&ListingItem { year: Some(year), gender: None, rating: Some(7.0), votes: Some(3), ..listed(path, name, "Oldlist") }).unwrap()
        };
        let a = plain("Oldlist/first", "First", 2020);
        let b = plain("Oldlist/second", "Second", 2021);
        let calls = serves(|_| answer(500, "", ""));
        // The refresh fails: the stored entries stay in use, for this perfume and for the brand's others
        assert_eq!(link(&row(a), BACKGROUND).await.unwrap().unwrap().sid, 51);
        assert!(!link_needs_request(&row(b)).unwrap());
        assert_eq!(link(&row(b), BACKGROUND).await.unwrap().unwrap().sid, 52);
        assert_eq!(calls.borrow().len(), 1);
    });
}

// ---------- golden data: the page readers ----------

/// A value as the JSON JavaScript writes of it.
fn value(of: &(impl Serialize + ?Sized)) -> Value {
    serde_json::from_str(&js::json(of)).unwrap()
}

/// Every difference at once, the first few in full.
fn none_differ(differences: &[String], compared: usize, at_least: usize) {
    assert!(compared >= at_least, "only {compared} cases were compared, not the {at_least} there should be");
    assert!(
        differences.is_empty(),
        "{} of {compared} differ from the TypeScript's:\n{}",
        differences.len(),
        differences[..differences.len().min(6)].join("\n")
    );
}

fn differs(what: &str, got: &Value, expected: &Value) -> Option<String> {
    (got != expected).then(|| format!("{what}:\n   here       {got}\n   TypeScript {expected}"))
}

#[test]
fn brand_listings_are_read_as_the_typescript_reads_them() {
    #[derive(Deserialize)]
    struct Input {
        html: String,
        slug: Option<String>,
    }
    #[derive(Deserialize)]
    struct Case {
        name: String,
        input: Input,
        output: Vec<Entry>,
    }
    let cases: Vec<Case> = serde_json::from_str(include_str!("../../tests/golden/second/brand_page.json")).unwrap();
    let differences: Vec<String> = cases
        .iter()
        .filter_map(|case| differs(&case.name, &value(&parse_brand_page(&case.input.html, case.input.slug.as_deref())), &value(&case.output)))
        .collect();
    none_differ(&differences, cases.len(), 210);
    // The cases do hold entries of every kind
    let entries = || cases.iter().flat_map(|case| &case.output);
    assert!(entries().count() > 700);
    assert!(entries().any(|entry| entry.year.is_none() && entry.gender.is_some()) && entries().any(|entry| entry.gender.is_none()));
}

#[test]
fn a_listing_of_more_perfumes_than_one_is_read_for_is_cut_as_the_typescript_cuts_it() {
    let cases = read::<Value, Value>(include_str!("../../tests/golden/second/brand_page_large.json"));
    for case in &cases {
        let card = case.input["card"].as_str().unwrap();
        let html: String = (1..=case.input["count"].as_u64().unwrap()).map(|n| card.replace("{n}", &n.to_string())).collect();
        let entries = parse_brand_page(&html, Some("Big-House"));
        assert_eq!(json!({ "count": entries.len(), "first": value(&entries[0]), "last": value(entries.last().unwrap()) }), case.output);
        assert_eq!(entries.len(), MAX_BRAND_ENTRIES);
    }
    assert_eq!(cases.len(), 1);
}

#[test]
fn detail_pages_are_read_as_the_typescript_reads_them() {
    #[derive(Deserialize)]
    struct Case {
        name: String,
        input: String,
        output: Value,
    }
    let cases: Vec<Case> = serde_json::from_str(include_str!("../../tests/golden/second/detail_page.json")).unwrap();
    let differences: Vec<String> = cases.iter().filter_map(|case| differs(&case.name, &value(&parse_detail_page(&case.input)), &case.output)).collect();
    none_differ(&differences, cases.len(), 230);
    // What is written is written in the TypeScript's order of keys
    for case in &cases {
        assert_eq!(js::json(&parse_detail_page(&case.input)), serde_json::to_string(&case.output).unwrap(), "{}", case.name);
    }
}

#[test]
fn a_brand_s_listing_is_asked_at_the_typescript_s_address() {
    let cases = read::<String, Option<String>>(include_str!("../../tests/golden/second/brand_url.json"));
    assert!(cases.len() >= 50);
    for case in &cases {
        // (A brand without a letter or a digit is asked nowhere)
        assert_eq!((!brand_key(&case.input).is_empty()).then(|| brand_url(&case.input)), case.output, "{:?}", case.input);
    }
}

// ---------- golden data: the source's pace ----------

#[test]
fn the_source_s_pace_is_the_typescript_s() {
    let db = set_up();
    let forget = || db.exec("DELETE FROM upstream_requests; DELETE FROM upstream_state").unwrap();
    rt::run_paused(async {
        let cases = read::<String, Value>(include_str!("../../tests/golden/second/ways.json"));
        assert_eq!(cases.len(), 1);
        let expected = &cases[0].output;
        let way = upstream();
        assert_eq!(way.name(), expected["name"]);
        let asked = serves(|_| answer(404, "", ""));
        assert_eq!(way.get("https://www.fragrantica.com/x", WAITING, None).await.unwrap().status, 404);
        assert_eq!(asked.borrow()[0], expected["url"]);

        // How many requests of an age fill a window, for each urgency
        let now = clock::now_seconds();
        for probe in expected["budget"].as_array().unwrap() {
            forget();
            let urgency = if probe["urgency"] == "waiting" { WAITING } else { BACKGROUND };
            let mut full = None;
            for made in 0..=420 {
                if !way.budget_left(urgency).unwrap() {
                    full = Some(made);
                    break;
                }
                db.run("INSERT INTO upstream_requests (source, at) VALUES ('second', ?)", [now - probe["age"].as_i64().unwrap()]).unwrap();
            }
            assert_eq!(json!(full), probe["full"], "{probe}");
        }

        // The pause after each refusal in a row
        forget();
        serves(|_| answer(429, "", ""));
        let mut pauses = Vec::new();
        for _ in 0..expected["pauses"].as_array().unwrap().len() {
            db.exec("UPDATE upstream_state SET value = '0' WHERE key = 'second:paused_until'; DELETE FROM upstream_requests").unwrap();
            assert!(way.get("https://www.fragrantica.com/x", WAITING, None).await.unwrap_err().is_source_busy());
            pauses.push(way.paused_for().unwrap());
        }
        assert_eq!(json!(pauses), expected["pauses"]);

        // The gap between two requests
        forget();
        transport::set_no_gap(false);
        let at = Rc::new(RefCell::new(Vec::new()));
        let seen = at.clone();
        transport::stand_in(move |_, _| {
            seen.borrow_mut().push(clock::now_ms());
            async { Ok(answer(200, "", "")) }
        });
        way.get("https://www.fragrantica.com/x", WAITING, None).await.unwrap();
        way.get("https://www.fragrantica.com/x", WAITING, None).await.unwrap();
        transport::set_no_gap(true);
        assert_eq!(json!(at.borrow()[1] - at.borrow()[0]), expected["gapMs"]);

        // A photo is not the source's to fetch
        assert_eq!(json!(way.get("https://fimgs.net/mdimg/perfume/o.1.jpg", WAITING, None).await.unwrap_err().message()), expected["outside"]);
    });
}

// ---------- golden data: requests and the store ----------

#[derive(Deserialize)]
struct Scenario {
    name: String,
    pages: HashMap<String, String>,
    steps: Vec<Value>,
    output: Value,
}

/// What the source answers, and what it was asked.
#[derive(Default)]
struct Source {
    routes: Vec<Value>,
    pages: HashMap<String, String>,
    asked: Vec<Value>,
}

fn urgency_of(call: &Value) -> Urgency {
    if call["urgency"] == "waiting" { WAITING } else { BACKGROUND }
}

fn link_value(link: Option<&Link>) -> Value {
    link.map_or(Value::Null, |link| json!({ "sid": link.sid, "path": link.path, "photo": link.photo, "noPhoto": link.no_photo }))
}

/// An answer as the scenarios write one: its value, or that the source could not be asked, or the failure.
fn settled(answer: Result<Value>) -> Value {
    match answer {
        Ok(value) => json!({ "value": value }),
        Err(err) if err.is_source_busy() => json!({ "busy": true }),
        Err(err) => json!({ "error": err.message() }),
    }
}

/// Begin one of the functions that ask the source: at once, as its caller would. What it answers.
fn begin(call: &Value, ids: &HashMap<String, i64>) -> LocalBoxFuture<'static, Value> {
    let row = call["row"].as_str().map(|key| row(ids[key]));
    let row = || row.as_ref().expect("the call names a perfume");
    match call["fn"].as_str().unwrap() {
        "link" => link(row(), urgency_of(call)).map(|link| settled(link.map(|link| link_value(link.as_ref())))).boxed_local(),
        "fetchDetail" => fetch_detail(row(), urgency_of(call)).map(|detail| settled(detail.map(|detail| value(&detail)))).boxed_local(),
        "detailFor" => detail_for(row(), call["waitMs"].as_u64().unwrap()).map(|detail| settled(detail.map(|detail| value(&detail)))).boxed_local(),
        "enrichStep" => {
            let looked = Rc::new(RefCell::new(Vec::new()));
            let (noted, what) = (looked.clone(), call["choose"].as_str().unwrap().to_owned());
            // What a chooser of photos does with the perfume it is given, besides noting it
            let step = enrich_step(move |row: CatalogRow| {
                noted.borrow_mut().push(row.id);
                async move {
                    match what.as_str() {
                        "second" => set_photo_choice(row.id, Some(true)),
                        "first" => set_photo_choice(row.id, Some(false)),
                        "none yet" => set_no_photo(row.id, true),
                        "a photo" => set_no_photo(row.id, false),
                        "fail" => Err(Error::new("a photo did not download")),
                        _ => Ok(()),
                    }
                }
            });
            async move { json!({ "value": { "step": step.await.as_str(), "looked": *looked.borrow() } }) }.boxed_local()
        }
        other => panic!("no function {other}"),
    }
}

/// The rows of a query, each as an object of its columns.
fn rows(db: &Db, sql: &str) -> Value {
    let mut statement = db.conn().prepare(sql).unwrap();
    let names: Vec<String> = statement.column_names().map(str::to_owned).collect();
    let rows = statement
        .query_map([], |row| {
            let mut object = serde_json::Map::new();
            for (at, name) in names.iter().enumerate() {
                let value = match row.get_ref(at)? {
                    ValueRef::Null => Value::Null,
                    ValueRef::Integer(n) => json!(n),
                    ValueRef::Real(x) => json!(x),
                    ValueRef::Text(text) => json!(String::from_utf8_lossy(text)),
                    ValueRef::Blob(_) => json!("a blob"),
                };
                object.insert(name.clone(), value);
            }
            Ok(Value::Object(object))
        })
        .unwrap();
    Value::Array(rows.map(|row| row.unwrap()).collect())
}

/// What is stored of the source: the same queries as in tools/golden/second.cjs. Times are
/// whole hours before now.
fn dump(db: &Db) -> Value {
    let hours = |column: &str| format!("CASE WHEN {column} IS NULL THEN NULL ELSE CAST(ROUND((julianday('now') - julianday({column})) * 24) AS INTEGER) END");
    json!({
        "brands": rows(db, &format!("SELECT key, entries, failed, {} AS fetched FROM second_brand ORDER BY key", hours("fetched_at"))),
        "links": rows(db, &format!(
            "SELECT id, sid, path, photo, photo_by_hand, {} AS tried, {} AS none, {} AS checked FROM second_link ORDER BY id",
            hours("photo_tried_at"), hours("photo_none_at"), hours("checked_at")
        )),
        "details": rows(db, &format!("SELECT id, data, {} AS fetched FROM second_detail ORDER BY id", hours("fetched_at"))),
        "requests": db.get("SELECT COUNT(*) FROM upstream_requests WHERE source = 'second'", [], |row| row.get::<_, i64>(0)).unwrap(),
        "paused": upstream().paused().unwrap(),
    })
}

/// Let everything run that can without the clock moving, requests after requests.
async fn tick() {
    for _ in 0..6 {
        rt::settle().await;
    }
}

async fn run_step(
    step: &Value,
    db: &Db,
    source: &Rc<RefCell<Source>>,
    ids: &mut HashMap<String, i64>,
    begun: &mut HashMap<String, LocalBoxFuture<'static, Value>>,
) -> Value {
    let id = step["row"].as_str().map(|key| ids[key]);
    let id = || id.expect("the step names a perfume");
    let choice = || match step["use"].as_str() {
        Some("second") => Some(true),
        Some("first") => Some(false),
        _ => None,
    };
    let done = |result: Result<()>| {
        result.unwrap();
        Value::Null
    };
    match step["op"].as_str().unwrap() {
        "item" => {
            let id = catalog::upsert_item(&serde_json::from_value::<ListingItem>(step["item"].clone()).unwrap()).unwrap();
            ids.insert(step["key"].as_str().unwrap().to_owned(), id);
            json!(id)
        }
        "found" => {
            let item = &step["item"];
            let id =
                catalog::insert_from_search(item["name"].as_str().unwrap(), item["brand"].as_str().unwrap(), item["year"].as_i64(), item["gender"].as_str())
                    .unwrap();
            ids.insert(step["key"].as_str().unwrap().to_owned(), id);
            json!(id)
        }
        "serve" => {
            source.borrow_mut().routes.clone_from(step["routes"].as_array().unwrap());
            Value::Null
        }
        "sql" => {
            let params: Vec<rusqlite::types::Value> = step["params"]
                .as_array()
                .unwrap()
                .iter()
                .map(|param| match param {
                    Value::Null => rusqlite::types::Value::Null,
                    Value::Number(n) => rusqlite::types::Value::Integer(n.as_i64().unwrap()),
                    Value::String(text) => rusqlite::types::Value::Text(text.clone()),
                    Value::Object(of) => rusqlite::types::Value::Integer(ids[of["id"].as_str().unwrap()]),
                    other => panic!("no parameter {other}"),
                })
                .collect();
            db.run(step["sql"].as_str().unwrap(), rusqlite::params_from_iter(params)).unwrap();
            Value::Null
        }
        "spend" => {
            for _ in 0..step["count"].as_i64().unwrap() {
                db.run("INSERT INTO upstream_requests (source, at) VALUES ('second', ?)", [clock::now_seconds() - step["ago"].as_i64().unwrap()]).unwrap();
            }
            Value::Null
        }
        "forget" => done(db.exec("DELETE FROM upstream_requests")),
        "wait" => {
            rt::sleep(step["ms"].as_u64().unwrap()).await;
            tick().await;
            Value::Null
        }
        "settle" => {
            tick().await;
            Value::Null
        }
        "call" => begin(step, ids).await,
        "together" => {
            let calls: Vec<_> = step["calls"].as_array().unwrap().iter().map(|call| begin(call, ids)).collect();
            Value::Array(join_all(calls).await)
        }
        "start" => {
            begun.insert(step["as"].as_str().unwrap().to_owned(), begin(step, ids));
            Value::Null
        }
        "await" => begun.remove(step["of"].as_str().unwrap()).unwrap().await,
        "linked" => match linked(id()).unwrap() {
            Linked::Unknown => json!("unknown"),
            known => link_value(known.link()),
        },
        "linkNeedsRequest" => json!(link_needs_request(&row(id())).unwrap()),
        "storedDetail" => stored_detail(id()).unwrap().map_or(Value::Null, |stored| json!({ "detail": value(&stored.detail), "fresh": stored.fresh })),
        "knownDetail" => value(&known_detail(id()).unwrap()),
        "bySid" => json!(by_sid(step["sid"].as_i64().unwrap()).unwrap()),
        "setLink" => done(set_link(id(), step["sid"].as_i64().unwrap(), step["path"].as_str().unwrap())),
        "setPhotoChoice" => done(set_photo_choice(id(), choice())),
        "choosePhotoByHand" => json!(choose_photo_by_hand(id(), choice()).unwrap()),
        "reopen" => json!(reopen_second_photo_choices().unwrap()),
        "setNoPhoto" => done(set_no_photo(id(), step["none"].as_bool().unwrap())),
        "budgetLeft" => json!(upstream().budget_left(urgency_of(step)).unwrap()),
        "dump" => dump(db),
        other => panic!("no step {other}"),
    }
}

/// One scenario, on a thread of its own: a database, a source and a log of its own.
fn replay(scenario: &Scenario) -> Value {
    std::thread::scope(|scope| {
        let replayed = scope.spawn(|| {
            let db = set_up();
            let source = Rc::new(RefCell::new(Source { pages: scenario.pages.clone(), ..Source::default() }));
            let asked = source.clone();
            transport::stand_in(move |url, request| {
                let mut source = asked.borrow_mut();
                source.asked.push(json!({ "url": url, "maxBytes": request.max_bytes }));
                let at = Url::parse(&url).unwrap();
                let path = format!("{}{}", at.path(), at.query().map(|query| format!("?{query}")).unwrap_or_default());
                let route = source.routes.iter().find(|route| route["path"] == path.as_str()).cloned().unwrap_or(Value::Null);
                let page = route["page"].as_str().map(|page| source.pages[page].clone()).unwrap_or_default();
                async move {
                    if let Some(delay) = route["delayMs"].as_u64() {
                        rt::sleep(delay).await;
                    }
                    match route["fail"].as_str() {
                        Some(failure) => Err(Error::new(failure)),
                        None => Ok(PageResponse {
                            status: route["status"].as_u64().map_or(404, |status| status as u16),
                            body: page,
                            redirect: route["redirect"].as_str().unwrap_or_default().to_owned(),
                        }),
                    }
                }
            });
            rt::run_paused(async {
                let mut ids = HashMap::new();
                let mut begun = HashMap::new();
                let mut answers = Vec::new();
                for step in &scenario.steps {
                    answers.push(run_step(step, &db, &source, &mut ids, &mut begun).await);
                }
                // Whatever was left running comes to its end
                rt::sleep(150).await;
                tick().await;
                json!({ "steps": answers, "asked": source.borrow().asked, "warned": logger::captured_at(Level::Warn), "rows": dump(&db) })
            })
        });
        replayed.join().unwrap_or_else(|panic| std::panic::resume_unwind(panic))
    })
}

#[test]
fn what_is_asked_answered_and_stored_is_what_the_typescript_asks_answers_and_stores() {
    let scenarios: Vec<Scenario> = serde_json::from_str(include_str!("../../tests/golden/second/scenarios.json")).unwrap();
    let mut differences = Vec::new();
    let mut steps = 0;
    for scenario in &scenarios {
        let got = replay(scenario);
        let expected = &scenario.output;
        steps += scenario.steps.len();
        for (at, step) in scenario.steps.iter().enumerate() {
            differences.extend(differs(&format!("{}, step {at} {step}", scenario.name), &got["steps"][at], &expected["steps"][at]));
        }
        for part in ["asked", "warned", "rows"] {
            differences.extend(differs(&format!("{}: {part}", scenario.name), &got[part], &expected[part]));
        }
    }
    assert!(steps >= 580, "{steps}");
    none_differ(&differences, scenarios.len(), 35);
}

// ---------- what the TypeScript's tests did not cover ----------

#[test]
fn a_listing_is_asked_for_when_the_link_is_asked_for_and_fetched_though_nobody_waits() {
    let _db = set_up();
    let calls = serves(|_| answer(200, r#"<a href="/perfume/Asked/One-1.html" title="Asked One unisex 2020">x</a>"#, ""));
    rt::run_paused(async {
        let (one, other) = (item("Asked/one", "One", "Asked"), item("Other/two", "Two", "Other"));
        // Asked in this order, and neither waited for
        drop(link(&row(other), WAITING));
        drop(link(&row(one), BACKGROUND));
        assert_eq!(linked(one).unwrap(), Linked::Unknown);
        tick().await;
        assert_eq!(link_of(one).sid, 1);
        assert_eq!(linked(other).unwrap(), Linked::Nowhere);
    });
    assert_eq!(paths(&calls), ["/designers/Other.html", "/designers/Asked.html"]);
}

#[test]
fn details_are_fetched_to_the_end_though_nobody_waits() {
    let db = set_up();
    serves(|_| answer(200, DETAIL_HTML, ""));
    rt::run_paused(async {
        let id = item("Kilian/angels-share", "Angels' Share", "Kilian");
        db.run("INSERT INTO second_link (id, sid, path) VALUES (?, 62615, '/perfume/By-Kilian/Angels-Share-62615.html')", [id]).unwrap();
        drop(fetch_detail(&row(id), BACKGROUND));
        drop(enrich_step(nothing));
        tick().await;
        assert_eq!(known_detail(id).unwrap().unwrap().rating, Some(4.3));
        // The step that was left is over: another may begin
        assert_eq!(enrich_step(nothing).await, Step::Idle);
    });
}

#[test]
fn the_wait_for_details_is_counted_from_the_moment_they_are_asked_for() {
    let db = set_up();
    transport::stand_in(|_, _| async {
        rt::sleep(40).await;
        Ok(answer(200, DETAIL_HTML, ""))
    });
    rt::run_paused(async {
        let linked_item = |path: &str, sid: i64| {
            let id = item(path, path, "Kilian");
            db.run("INSERT INTO second_link (id, sid, path) VALUES (?, ?, '/perfume/By-Kilian/X-1.html')", (id, sid)).unwrap();
            id
        };
        // The page comes after 40 ms: within a wait of 50, not within one of 35, whenever the answer is taken
        let (soon, late) = (linked_item("Kilian/a", 1), linked_item("Kilian/b", 2));
        let asked = detail_for(&row(soon), 50);
        rt::sleep(30).await;
        assert_eq!(asked.await.unwrap().unwrap().rating, Some(4.3));
        db.exec("DELETE FROM upstream_requests").unwrap();
        let asked = detail_for(&row(late), 35);
        rt::sleep(30).await;
        assert_eq!(asked.await.unwrap(), None);
        // It is stored all the same, a moment later
        rt::sleep(20).await;
        assert_eq!(known_detail(late).unwrap().unwrap().rating, Some(4.3));
    });
}

#[test]
fn what_is_stored_and_cannot_be_read_is_a_failure_where_it_is_needed() {
    let db = set_up();
    let calls = serves(|_| answer(404, "", ""));
    rt::run_paused(async {
        let id = item("Broken/a", "A", "Broken");
        db.run("INSERT INTO second_detail (id, data) VALUES (?, '{not json')", [id]).unwrap();
        assert!(stored_detail(id).is_err() && known_detail(id).is_err());
        assert!(detail_for(&row(id), 10).await.is_err());
        // A brand's entries are read when they are used: a listing that is due again is fetched without
        db.exec("INSERT INTO second_brand (key, entries, fetched_at) VALUES ('broken', '[oops', datetime('now', '-20 days'))").unwrap();
        assert!(link_needs_request(&row(id)).unwrap());
        assert_eq!(link(&row(id), WAITING).await.unwrap(), None);
        assert_eq!(calls.borrow().len(), 1);
        db.exec("DELETE FROM second_link; UPDATE second_brand SET entries = '[oops'").unwrap();
        assert!(!link_needs_request(&row(id)).unwrap());
        assert!(!link(&row(id), WAITING).await.unwrap_err().is_source_busy());
        assert_eq!(calls.borrow().len(), 1);
    });
}

#[test]
fn a_count_of_votes_too_large_for_a_whole_number_is_the_largest_one() {
    let page = |count: &str| format!(r#"<span itemprop="ratingValue">4.5</span><span itemprop="ratingCount" content="{count}">x</span>"#);
    assert_eq!(parse_detail_page(&page("9007199254740992")).votes, Some(9_007_199_254_740_992));
    // (JavaScript kept 1e+30 here, and wrote it so)
    assert_eq!(parse_detail_page(&page(&"9".repeat(30))).votes, Some(i64::MAX));
}

#[test]
fn a_step_and_what_is_stored_of_a_link_are_told_as_the_typescript_told_them() {
    assert_eq!([Step::Chose, Step::Worked, Step::Idle, Step::Waiting].map(Step::as_str), ["chose", "worked", "idle", "waiting"]);
    let link = Link { sid: 7, path: "/perfume/A/B-7.html".into(), photo: Some(false), no_photo: true };
    assert_eq!(Linked::To(link.clone()).link(), Some(&link));
    assert_eq!(Linked::To(link.clone()).into_link(), Some(link));
    assert_eq!((Linked::Nowhere.link(), Linked::Unknown.into_link()), (None, None));
    assert!(Linked::Nowhere.is_known() && !Linked::Unknown.is_known());
    assert_eq!(photo_url(10131), "https://fimgs.net/mdimg/perfume/o.10131.jpg");
    assert_eq!(cutout_url(10131), "https://fimgs.net/mdimg/perfume/o.10131.png");
}

// ---------- found in review: what a panic leaves behind ----------

#[test]
fn a_brand_listing_whose_load_panicked_is_fetched_again_for_the_next_who_needs_it() {
    use std::panic::AssertUnwindSafe;
    let _db = set_up();
    let calls = serves(|_| answer(200, r#"<a href="/perfume/Asked/One-1.html" title="Asked One unisex 2020">x</a>"#, ""));
    rt::run_paused(async {
        let one = item("Asked/one", "One", "Asked");
        // The first load breaks off in a fault of the code, at the point where it stores the listing
        database::fail_when(|sql| {
            assert!(!sql.starts_with("INSERT OR REPLACE INTO second_brand"), "a fault of the code");
            None
        });
        assert!(AssertUnwindSafe(link(&row(one), WAITING)).catch_unwind().await.is_err());
        database::fail_never();
        // The fault was that moment's: the next who needs the brand has its listing fetched again
        let again = AssertUnwindSafe(link(&row(one), WAITING)).catch_unwind().await;
        assert_eq!(again.ok().map(|found| found.unwrap().map(|link| link.sid)), Some(Some(1)));
        assert_eq!(calls.borrow().len(), 2);
    });
}

/// A house's name is looked for at the front of a title as far as a name of its key can
/// reach: a word for every letter of the key, and a few that add nothing to it.
#[test]
fn a_house_s_name_is_looked_for_at_the_front_of_a_title_as_far_as_it_can_reach() {
    let named = |title: &str| {
        let page = format!(r#"<a href="/perfume/D-S-Durga/From-The-Address-1.html" title="{title} unisex">x</a>"#);
        parse_brand_page(&page, None).remove(0).name
    };
    assert_eq!(named("D.S. &amp; Durga Bowmakers"), "Bowmakers");
    // "dsdurga": seven letters, so a front of up to fifteen words is tried
    assert_eq!(named(&format!("D.S. {}Durga Bowmakers", "&amp; ".repeat(13))), "Bowmakers");
    // One word more, and the name is what the address says
    assert_eq!(named(&format!("D.S. {}Durga Bowmakers", "&amp; ".repeat(14))), "From The Address");
}
