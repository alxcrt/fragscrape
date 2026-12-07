//! Reading a perfume's page at the first source into a `Perfume` (parfumoScraper.ts).
//!
//! The reader is a function of the page's text and its address; fetching the page is not
//! its business (in the TypeScript, too, the catalog's service fetched and then called this).

use crate::errors::Result;
use crate::html::{Document, selector};
use crate::scrapers::error_detection::detect_error_page;
use crate::scrapers::html_extractor::{
    extract_accords, extract_all_ratings, extract_brand, extract_community_stats, extract_gender, extract_main_image, extract_name, extract_notes,
    extract_perfumer, extract_production_status, extract_ranking, extract_similar_fragrances, extract_text,
};
use crate::scrapers::url_processor::parse_perfume_url;
use crate::types::{Gender, Perfume};
use crate::{clock, config, logger};

/// How many of the perfumes a page calls similar are kept.
pub const MAX_SIMILAR_FRAGRANCES: usize = 10;

/// Parse a perfume's detail page.
///
/// Fails with [`crate::errors::Error::error_page`] for a page that is no perfume's page,
/// and as `decodeURIComponent` throws for an address with a broken `%` escape.
pub fn parse_details_html(html: &str, full_url: &str) -> Result<Perfume> {
    let doc = Document::parse(html);
    parse_details_doc(&doc, full_url)
}

/// Parse a perfume's detail page from an already-parsed [`Document`].
pub fn parse_details_doc(doc: &Document, full_url: &str) -> Result<Perfume> {
    detect_error_page(doc, full_url)?;

    let parsed = parse_perfume_url(full_url)?;
    let (url_brand, url_name, year) = parsed.map_or_else(|| (String::new(), String::new(), None), |parsed| (parsed.brand, parsed.name, parsed.year));

    let html_name = extract_name(doc);
    let html_brand = extract_brand(doc);
    let source = |found: bool| if found { "HTML" } else { "URL" };
    logger::debug_with(|| format!("Name source: {}, Brand source: {}", source(html_name.is_some()), source(html_brand.is_some())));
    let name = html_name.map_or(url_name, str::to_owned);
    let brand = html_brand.map_or(url_brand, str::to_owned);

    // Extract other information
    let concentration = extract_text(doc, selector!(".concentration, .perfume-concentration, .type"));
    let gender = extract_gender(doc);
    logger::debug_with(|| format!("Extracted gender for {brand} - {name}: {}", gender.map_or("undefined", Gender::as_str)));
    let description = extract_text(doc, selector!(".description, .perfume-description, .main-description, p.desc"));

    // Extract notes
    let notes = extract_notes(doc);

    // Extract accords
    let accords = extract_accords(doc);

    // Extract all rating dimensions
    let ratings = extract_all_ratings(doc);

    // (a rating of 0 counts as missing, as it did in the TypeScript)
    let missing = |rating: Option<f64>| rating.is_none_or(|rating| rating == 0.0);
    let (no_longevity, no_sillage, no_bottle, no_price_value) =
        (missing(ratings.longevity), missing(ratings.sillage), missing(ratings.bottle), missing(ratings.price_value));
    if no_longevity || no_sillage || no_bottle || no_price_value {
        logger::warn("⚠️  Rating extraction failed");
        let named = |missing: bool, name: &'static str| if missing { name } else { "" };
        logger::warn(format!(
            "Missing ratings: {}{}{}{}",
            named(no_longevity, "longevity "),
            named(no_sillage, "sillage "),
            named(no_bottle, "bottle "),
            named(no_price_value, "priceValue")
        ));
    }

    // Extract image
    let image_url = extract_main_image(doc, &config::get().scraper_base_url);

    // Extract similar fragrances
    let similar_fragrances = extract_similar_fragrances(doc, MAX_SIMILAR_FRAGRANCES);

    // Extract community stats
    let community_stats = extract_community_stats(doc);

    // Extract ranking
    let ranking = extract_ranking(doc);

    // Extract perfumer
    let perfumer = extract_perfumer(doc);

    // Extract production status
    let production_status = extract_production_status(doc);

    Ok(Perfume {
        id: None,
        name,
        brand,
        year,
        url: full_url.to_owned(),
        image_url,
        // (the three texts are empty, not absent, when the page has none)
        concentration: Some(concentration.to_owned()),
        gender,
        description: Some(description.to_owned()),
        notes,
        accords: Some(accords),
        rating: ratings.scent,
        total_ratings: ratings.total_ratings,
        longevity: ratings.longevity,
        longevity_rating_count: ratings.longevity_rating_count,
        sillage: ratings.sillage,
        sillage_rating_count: ratings.sillage_rating_count,
        bottle_rating: ratings.bottle,
        bottle_rating_count: ratings.bottle_rating_count,
        price_value: ratings.price_value,
        price_value_rating_count: ratings.price_value_rating_count,
        review_count: community_stats.review_count,
        statement_count: community_stats.statement_count,
        photo_count: community_stats.photo_count,
        rank: ranking.rank,
        rank_category: ranking.rank_category,
        perfumer: Some(perfumer.to_owned()),
        production_status: Some(production_status),
        similar_fragrances: Some(similar_fragrances),
        scraped_at: clock::now_ms(),
    })
}

#[cfg(test)]
#[path = "parfumo_scraper_test.rs"]
mod tests;
