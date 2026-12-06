use serde_json::{Value, json};

use super::super::golden::{Differences, cases, logged, logs, page, pages, value};
use super::*;
use crate::logger::Level;

const BASE_URL: &str = "https://www.parfumo.com";

/// For every page of the corpus: what `read` answers and what it logs are what the
/// TypeScript's function answered and logged (`key` in tests/golden/scrapers/pages.json).
fn as_the_typescript(key: &str, read: impl Fn(&Document) -> Value) {
    let mut differences = Differences::default();
    for page in pages() {
        let doc = Document::parse(&page.html);
        let golden = &page.golden[key];
        logger::capture();
        let got = read(&doc);
        differences.same(&page.name, &got, &golden["out"]);
        differences.same(format_args!("{}, logged", page.name), &logged(), &logs(golden));
    }
    differences.none(700);
}

#[test]
fn text_is_that_of_the_first_element_found_trimmed() {
    let mut differences = Differences::default();
    for page in pages() {
        let doc = Document::parse(&page.html);
        for asked in page.golden["text"].as_array().expect("the texts asked for") {
            let selector = asked["selector"].as_str().expect("a selector");
            differences.same(format_args!("{}, {selector}", page.name), &json!(extract_text(&doc, &Selector::new(selector))), &asked["out"]);
        }
    }
    differences.none(3000);
}

#[test]
fn the_name_is_the_one_the_typescript_reads() {
    as_the_typescript("name", |doc| value(&extract_name(doc)));
}

#[test]
fn the_house_is_the_one_the_typescript_reads() {
    as_the_typescript("brand", |doc| value(&extract_brand(doc)));
}

#[test]
fn for_whom_a_perfume_is_made_is_what_the_typescript_reads() {
    as_the_typescript("gender", |doc| value(&extract_gender(doc)));
}

#[test]
fn the_notes_are_those_the_typescript_reads() {
    as_the_typescript("notes", |doc| value(&extract_notes(doc)));
}

#[test]
fn the_accords_are_those_the_typescript_reads() {
    as_the_typescript("accords", |doc| value(&extract_accords(doc)));
}

#[test]
fn the_ratings_are_those_the_typescript_reads() {
    as_the_typescript("ratings", |doc| value(&extract_all_ratings(doc)));
}

#[test]
fn what_the_community_wrote_is_counted_as_the_typescript_counts_it() {
    as_the_typescript("communityStats", |doc| value(&extract_community_stats(doc)));
}

#[test]
fn the_ranking_is_the_one_the_typescript_reads() {
    as_the_typescript("ranking", |doc| value(&extract_ranking(doc)));
}

#[test]
fn the_perfumer_is_the_one_the_typescript_reads() {
    as_the_typescript("perfumer", |doc| value(extract_perfumer(doc)));
}

#[test]
fn whether_a_perfume_is_still_made_is_what_the_typescript_reads() {
    as_the_typescript("productionStatus", |doc| value(&extract_production_status(doc)));
}

#[test]
fn the_picture_is_the_one_the_typescript_takes() {
    as_the_typescript("mainImage", |doc| value(&extract_main_image(doc, BASE_URL)));
}

#[test]
fn the_similar_perfumes_are_those_the_typescript_reads() {
    as_the_typescript("similar", |doc| value(&extract_similar_fragrances(doc, 10)));
    as_the_typescript("similarOfThree", |doc| value(&extract_similar_fragrances(doc, 3)));
}

#[test]
fn a_rating_is_parsed_from_a_text_as_the_typescript_parses_it() {
    let mut differences = Differences::default();
    for case in cases(include_str!("../../tests/golden/scrapers/parse_rating.json")) {
        let input = case["input"].as_str().expect("a text");
        differences.same(format_args!("{input:?}"), &value(&parse_rating(input)), &case["output"]);
    }
    differences.none(20);
}

#[test]
fn the_address_of_a_picture_is_completed_as_the_typescript_completes_it() {
    let mut differences = Differences::default();
    for case in cases(include_str!("../../tests/golden/scrapers/extract_image_url.json")) {
        let input = case["input"].as_str();
        differences.same(format_args!("{input:?}"), &value(&extract_image_url(input, BASE_URL)), &case["output"]);
    }
    differences.none(15);
}

// What the Jest tests of the catalog's service ask of this module (tests/catalog/service.test.ts,
// "a perfume without a photo of its own"): the page's own picture decides.

#[test]
fn a_perfume_without_a_photo_never_gets_the_photo_of_another_perfume_of_the_house_from_further_down_its_page() {
    logger::capture();
    for name in ["t-service-no-photo", "t-service-no-photo-rated", "t-service-no-photo-barcode"] {
        let page = page(name);
        // The placeholder is there, and so is another perfume's photo further down
        assert!(page.html.contains("perfume_bottle/480.png") && page.html.contains("media.parfumo.com/perfumes/fc/fcfea1-eau-de-tabac-rimmel_1200.jpg"));
        assert_eq!(extract_main_image(&Document::parse(&page.html), BASE_URL), None, "{name}");
    }
    let rated = Document::parse(&page("t-service-no-photo-rated").html);
    assert_eq!(extract_all_ratings(&rated).scent, Some(7.4));
    // Without a main picture in the page, the first perfume photo is taken
    let other = Document::parse("<img src=\"/logo.png\"><img data-src=\"//media.parfumo.com/perfumes/aa/aa0001_x_1200.jpg\">");
    assert_eq!(extract_main_image(&other, BASE_URL).as_deref(), Some("https://media.parfumo.com/perfumes/aa/aa0001_x_1200.jpg"));
}

#[test]
fn a_rating_is_read_from_its_box_then_from_the_text_with_spaces_then_from_the_text_run_together() {
    logger::capture();
    let read = |html: &str| extract_all_ratings(&Document::parse(html));

    let boxed = read("<div data-type=\"durability\"><span class=\"text-lg bold\">8.3</span><span class=\"lightgrey text-2xs\">17012 Ratings</span></div>");
    assert_eq!((boxed.longevity, boxed.longevity_rating_count), (Some(8.3), Some(17012)));
    assert!(logger::captured_at(Level::Debug).contains(&"Extracted rating (DOM): Longevity = 8.3, count = 17012".to_owned()));

    let spaced = read("<p>Sillage\n7.4\n\n2890 Ratings</p>");
    assert_eq!((spaced.sillage, spaced.sillage_rating_count), (Some(7.4), Some(2890)));
    assert!(logger::captured_at(Level::Debug).contains(&"Extracted rating (separated): Sillage = 7.4, count = 2890".to_owned()));

    // "Longevity6.02895 Ratings": 6.0 and 2895
    let run_together = read("<p>Longevity6.02895 Ratings</p>");
    assert_eq!((run_together.longevity, run_together.longevity_rating_count), (Some(6.0), Some(2895)));
    assert!(logger::captured_at(Level::Debug).contains(&"Extracted rating (concatenated): Longevity = 6, count = 2895".to_owned()));

    // The price's box is never found by its kind (the TypeScript looked for "value"): its text is read
    let price = read(
        "<div data-type=\"pricing\"><div>Value for money</div><span class=\"text-lg bold\">7.2</span><span class=\"lightgrey text-2xs\">5123 Ratings</span></div>",
    );
    assert_eq!((price.price_value, price.price_value_rating_count), (Some(7.2), Some(5123)));
    assert!(
        logger::captured_at(Level::Debug)
            .iter()
            .any(|line| line.starts_with("Extracted rating (concatenated): (?:Value for money|Price[-\\s]*Value|Pricing) = 7.2"))
    );

    // One space between rating and count is no "separated" form, and no other either
    let one_space = read("<p>Bottle 8.0 2901 Ratings</p>");
    assert_eq!((one_space.bottle, one_space.bottle_rating_count), (None, None));
    assert!(logger::captured_at(Level::Debug).contains(&"Failed to extract rating for: Bottle".to_owned()));
}

#[test]
fn a_rating_out_of_range_is_refused_with_a_warning() {
    logger::capture();
    let ratings = extract_all_ratings(&Document::parse("<p>Longevity 12.5 — 30 Ratings. Sillage 7.4 — 0 Ratings. Bottle 8.0 — 1000001 Ratings.</p>"));
    assert_eq!(ratings, Ratings::default());
    assert_eq!(
        logger::captured_at(Level::Warn),
        [
            "Invalid rating value for Longevity: 12.5 (must be 0-10)",
            "Invalid rating count for Sillage: 0 (must be 1-1000000)",
            "Invalid rating count for Bottle: 1000001 (must be 1-1000000)"
        ]
    );
}

#[test]
fn of_several_versions_the_rating_with_the_most_votes_is_the_perfume_s() {
    logger::capture();
    let rated = |year: u32, value: &str, votes: &str| {
        format!(
            "<div><a href=\"/Release_Years/{year}\"><span class=\"label_a\">{year}</span></a><div itemtype=\"https://schema.org/AggregateRating\"><b itemprop=\"ratingValue\">{value}</b><b itemprop=\"ratingCount\">{votes}</b></div></div>"
        )
    };
    let ratings = extract_all_ratings(&Document::parse(&[rated(1998, "7.9", "412"), rated(2004, "8.3", "2911"), rated(2011, "8.8", "1950")].concat()));
    assert_eq!((ratings.scent, ratings.total_ratings), (Some(8.3), Some(2911)));
    let debug = logger::captured_at(Level::Debug);
    assert_eq!(
        debug[..4],
        [
            "Found variant: year=1998, rating=7.9, votes=412",
            "Found variant: year=2004, rating=8.3, votes=2911",
            "Found variant: year=2011, rating=8.8, votes=1950",
            "Selected main product rating: 8.3 (2911 votes - highest count)"
        ]
    );
}

// Two things the Rust code keeps otherwise than JavaScript had them.

/// JavaScript carried a count that is no number along as NaN (`parseInt('')`, which passes
/// every comparison of the check). Here such a count is absent.
#[test]
fn a_count_that_is_no_number_is_absent() {
    logger::capture();
    let ratings = extract_all_ratings(&Document::parse("<p>Sillage 7.4 — , Ratings</p>"));
    assert_eq!((ratings.sillage, ratings.sillage_rating_count), (Some(7.4), None));
    let debug = logger::captured_at(Level::Debug);
    assert!(debug.contains(&"Extracted rating (separated): Sillage = 7.4, count = NaN".to_owned()), "{debug:?}");
    assert!(debug.contains(&"Extracted ratings: {\"sillage\":7.4}".to_owned()), "{debug:?}");
}

/// JavaScript read a run of digits of any length as a float. Here counts are whole
/// numbers: one that a float holds exactly is that number, one beyond the largest whole
/// number is the largest.
#[test]
fn a_count_too_long_for_a_whole_number_is_the_largest() {
    logger::capture();
    let doc = Document::parse(&format!(
        "<div itemtype=\"https://schema.org/AggregateRating\"><b itemprop=\"ratingValue\">7.5</b><b itemprop=\"ratingCount\">{}</b></div><p>{} fragrance photos, {} in-depth fragrance descriptions. Ranked {} in Men's Perfume</p>",
        "9".repeat(25),
        "8".repeat(30),
        "9007199254740993",
        "1".repeat(400)
    ));
    assert_eq!(extract_all_ratings(&doc).total_ratings, Some(i64::MAX));
    let stats = extract_community_stats(&doc);
    // (2^53 + 1 is no float: JavaScript had 2^53 here, too)
    assert_eq!((stats.photo_count, stats.review_count), (Some(i64::MAX), Some(9_007_199_254_740_992)));
    assert_eq!(extract_ranking(&doc).rank, Some(i64::MAX));
    assert!(logger::captured_at(Level::Debug).contains(&"Found variant: year=unknown, rating=7.5, votes=1e+25".to_owned()));
}
