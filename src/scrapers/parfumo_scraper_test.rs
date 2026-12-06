use serde_json::{Map, Value, json};

use super::super::golden::{Differences, logged, logs, page, pages, value};
use super::*;
use crate::config::Config;
use crate::errors::ErrorKind;
use crate::logger::Level;
use crate::types::ProductionStatus;

/// A perfume as the JSON JavaScript writes of the TypeScript's: the members that are
/// absent left out, and the time of reading too.
fn written(perfume: &Perfume) -> Value {
    let members = [
        ("id", json!(perfume.id)),
        ("name", json!(perfume.name)),
        ("brand", json!(perfume.brand)),
        ("year", json!(perfume.year)),
        ("url", json!(perfume.url)),
        ("imageUrl", json!(perfume.image_url)),
        ("concentration", json!(perfume.concentration)),
        ("gender", json!(perfume.gender)),
        ("description", json!(perfume.description)),
        ("notes", json!(perfume.notes)),
        ("accords", json!(perfume.accords)),
        ("rating", json!(perfume.rating)),
        ("totalRatings", json!(perfume.total_ratings)),
        ("longevity", json!(perfume.longevity)),
        ("longevityRatingCount", json!(perfume.longevity_rating_count)),
        ("sillage", json!(perfume.sillage)),
        ("sillageRatingCount", json!(perfume.sillage_rating_count)),
        ("bottleRating", json!(perfume.bottle_rating)),
        ("bottleRatingCount", json!(perfume.bottle_rating_count)),
        ("priceValue", json!(perfume.price_value)),
        ("priceValueRatingCount", json!(perfume.price_value_rating_count)),
        ("reviewCount", json!(perfume.review_count)),
        ("statementCount", json!(perfume.statement_count)),
        ("photoCount", json!(perfume.photo_count)),
        ("rank", json!(perfume.rank)),
        ("rankCategory", json!(perfume.rank_category)),
        ("perfumer", json!(perfume.perfumer)),
        ("productionStatus", json!(perfume.production_status)),
        ("similarFragrances", json!(perfume.similar_fragrances)),
    ];
    let present: Map<String, Value> = members.into_iter().filter(|(_, member)| !member.is_null()).map(|(name, member)| (name.to_owned(), member)).collect();
    value(&present)
}

#[test]
fn every_page_is_read_as_the_typescript_reads_it() {
    config::set(Config::defaults());
    let mut differences = Differences::default();
    let (mut read, mut refused) = (0, 0);
    for page in pages() {
        for golden in page.golden["details"].as_array().expect("the readings of a page") {
            let url = golden["url"].as_str().expect("an address");
            let what = format!("{} at {url:?}", page.name);
            let before = clock::now_ms();
            logger::capture();
            match parse_details_html(&page.html, url) {
                Ok(perfume) => {
                    read += 1;
                    assert!(before <= perfume.scraped_at && perfume.scraped_at <= clock::now_ms(), "{what}");
                    differences.same(&what, &written(&perfume), &golden["out"]);
                }
                Err(err) => {
                    refused += 1;
                    let name = if err.kind == ErrorKind::ErrorPage { "ErrorPageError" } else { "URIError" };
                    let mut failure = json!({ "name": name, "message": err.message() });
                    if let Some(status) = err.status() {
                        failure["status"] = json!(status);
                    }
                    differences.same(&what, &failure, golden.get("error").unwrap_or(&Value::Null));
                }
            }
            differences.same(format_args!("{what}, logged"), &logged(), &logs(golden));
        }
    }
    differences.none(750);
    assert!(read > 300 && refused > 50, "{read} read, {refused} refused");
}

#[test]
fn a_page_as_the_source_serves_it_is_read_in_full() {
    config::set(Config::defaults());
    logger::capture();
    let perfume =
        parse_details_html(&page("full-men-pyramid").html, "https://www.parfumo.com/Perfumes/Dior/Sauvage_Eau_de_Parfum_2018").expect("a perfume's page");
    assert_eq!((perfume.name.as_str(), perfume.brand.as_str(), perfume.year), ("Sauvage Eau de Parfum", "Dior", Some(2018)));
    assert_eq!(perfume.url, "https://www.parfumo.com/Perfumes/Dior/Sauvage_Eau_de_Parfum_2018");
    assert_eq!(
        perfume.image_url.as_deref(),
        Some("https://media.parfumo.com/perfumes/2c/2c1d5c_sauvage-eau-de-parfum-dior_1200.jpg?width=720&aspect_ratio=1:1")
    );
    assert_eq!(perfume.gender, Some(Gender::Male));
    let notes = perfume.notes.expect("notes");
    assert_eq!((notes.top.len(), notes.heart.len(), notes.base.len()), (1, 4, 2));
    assert_eq!(perfume.accords.as_deref(), Some(&["Spicy", "Fresh", "Sweet", "Woody", "Oriental"].map(str::to_owned)[..]));
    assert_eq!((perfume.rating, perfume.total_ratings), (Some(8.1), Some(21543)));
    assert_eq!((perfume.longevity, perfume.sillage, perfume.bottle_rating, perfume.price_value), (Some(8.3), Some(8.0), Some(8.4), Some(7.2)));
    assert_eq!((perfume.review_count, perfume.statement_count, perfume.photo_count), (Some(112), Some(1543), Some(254)));
    assert_eq!((perfume.rank, perfume.rank_category.as_deref()), (Some(26), Some("Men's Perfume")));
    assert_eq!(perfume.production_status, Some(ProductionStatus::InProduction));
    assert_eq!(perfume.similar_fragrances.map(|similar| similar.len()), Some(MAX_SIMILAR_FRAGRANCES));
    // The texts this reader looks for under classes of an older layout are empty, not absent
    assert_eq!((perfume.concentration.as_deref(), perfume.description.as_deref(), perfume.perfumer.as_deref()), (Some(""), Some(""), Some("")));
    assert_eq!(perfume.id, None);
    assert!(logger::captured_at(Level::Warn).is_empty());
}

#[test]
fn the_address_gives_the_name_and_the_house_the_page_does_not() {
    config::set(Config::defaults());
    logger::capture();
    let html = "<div class=\"notes_list\"></div>";
    let perfume = parse_details_html(html, "https://www.parfumo.com/Perfumes/Jean_Paul_Gaultier/Le_M%C3%A2le_Le_Parfum_2020").expect("a perfume's page");
    assert_eq!((perfume.name.as_str(), perfume.brand.as_str(), perfume.year), ("Le Mâle Le Parfum", "Jean Paul Gaultier", Some(2020)));
    assert!(logger::captured_at(Level::Debug).contains(&"Name source: URL, Brand source: URL".to_owned()));
    // An address too short to hold them: both empty
    let perfume = parse_details_html(html, "https://www.parfumo.com/Perfumes").expect("a perfume's page");
    assert_eq!((perfume.name.as_str(), perfume.brand.as_str(), perfume.year), ("", "", None));
    // The page's own come first
    let perfume = parse_details_html("<h1 class=\"p_name_h1\">Tilia <span>Rimmel 1866</span></h1>", "https://www.parfumo.com/Perfumes/Dior/Sauvage_2018")
        .expect("a perfume's page");
    assert_eq!((perfume.name.as_str(), perfume.brand.as_str(), perfume.year), ("Tilia", "Rimmel", Some(2018)));
}

#[test]
fn missing_ratings_are_warned_of_by_name() {
    config::set(Config::defaults());
    logger::capture();
    let rated = |kind: &str, value: &str| {
        format!("<div data-type=\"{kind}\"><span class=\"text-lg bold\">{value}</span><span class=\"lightgrey text-2xs\">10 Ratings</span></div>")
    };
    let url = "https://www.parfumo.com/Perfumes/Dior/Sauvage";

    parse_details_html("<h1 class=\"p_name_h1\">Name</h1>", url).expect("a perfume's page");
    assert_eq!(
        logger::captured_at(Level::Warn),
        [
            "No accords found — Parfumo may have changed their DOM structure",
            "⚠️  Rating extraction failed",
            "Missing ratings: longevity sillage bottle priceValue"
        ]
    );

    // A rating of 0 counts as missing
    let page = format!(
        "<h1 class=\"p_name_h1\">Name</h1><div class=\"s-circle-container\"><i class=\"text-xs\">Woody</i></div>{}{}<p>Pricing — 6.5, 12 Ratings</p>",
        rated("durability", "0"),
        rated("sillage", "7")
    );
    let perfume = parse_details_html(&page, url).expect("a perfume's page");
    assert_eq!((perfume.longevity, perfume.sillage, perfume.bottle_rating, perfume.price_value), (Some(0.0), Some(7.0), None, Some(6.5)));
    assert_eq!(logger::captured_at(Level::Warn), ["⚠️  Rating extraction failed", "Missing ratings: longevity bottle "]);

    let page = format!("{page}{}{}", rated("bottle", "8"), rated("durability", "9")).replacen(&rated("durability", "0"), "", 1);
    parse_details_html(&page, url).expect("a perfume's page");
    assert!(logger::captured_at(Level::Warn).is_empty());
}

#[test]
fn an_error_page_is_refused_before_anything_is_read_of_it() {
    config::set(Config::defaults());
    logger::capture();
    // (the address's broken escape is never reached)
    let err = parse_details_html("<html><body>Something else</body></html>", "https://www.parfumo.com/Perfumes/Dior/100%_Love").expect_err("no perfume's page");
    assert_eq!((err.kind, err.status()), (ErrorKind::ErrorPage, Some(502)));
    assert_eq!(logger::captured().len(), 1);
    let err = parse_details_html("<h1 class=\"p_name_h1\">Name</h1>", "https://www.parfumo.com/Perfumes/Dior/100%_Love").expect_err("a broken address");
    assert_eq!((err.kind, err.message()), (ErrorKind::Other, "URI malformed"));
}

#[test]
fn the_pictures_address_is_completed_with_the_source_s_own() {
    config::set(Config { scraper_base_url: "https://source.example".to_owned(), ..Config::defaults() });
    logger::capture();
    let perfume = parse_details_html(
        "<h1 class=\"p_name_h1\">Name</h1><img class=\"p-main-img\" src=\"/media.parfumo.com/perfumes/ab/abc_1200.jpg\">",
        "https://source.example/Perfumes/A/B",
    )
    .expect("a perfume's page");
    assert_eq!(perfume.image_url.as_deref(), Some("https://source.example/media.parfumo.com/perfumes/ab/abc_1200.jpg"));
}
