//! What a perfume's page at the first source says (HtmlExtractor.ts).
//!
//! Every reader takes the parsed page and reads from it; none changes it. The text of
//! `<body>`, which half of them search, is a slice of the page, not a copy.
//!
//! On the patterns: the TypeScript's have the `i` flag, which for ASCII letters folds ASCII
//! letters only (`K` does not match the Kelvin sign): `(?i-u:...)` around the letters says
//! the same. `\s` is `[{js::SPACE}]`, `\d` is `[0-9]`, and `.` leaves out the four line
//! ends JavaScript's leaves out.

use std::sync::LazyLock;

use regex::Regex;
use serde::Serialize;

use crate::html::{Document, Node, Selector, selector};
use crate::types::{Gender, NotePyramid, ProductionStatus, SimilarFragrance};
use crate::{js, logger};

/// The ratings of a perfume, each with the number of votes behind it.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Ratings {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scent: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub total_ratings: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub longevity: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub longevity_rating_count: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sillage: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sillage_rating_count: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bottle: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bottle_rating_count: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub price_value: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub price_value_rating_count: Option<i64>,
}

/// How much the community wrote and showed of a perfume.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CommunityStats {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub review_count: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub statement_count: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub photo_count: Option<i64>,
}

/// A perfume's place among its kind ("Ranked 26 in Men's Perfume").
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Ranking {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rank: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rank_category: Option<String>,
}

fn pattern(source: &str) -> Regex {
    Regex::new(source).expect("a pattern")
}

/// A pattern in which `{S}` stands for the body of JavaScript's `\s` class and `{N}` for
/// what JavaScript's `.` leaves out.
macro_rules! pattern {
    ($name:ident, $source:expr) => {
        static $name: LazyLock<Regex> = LazyLock::new(|| pattern(&$source.replace("{S}", js::SPACE).replace("{N}", r"\n\r\u{2028}\u{2029}")));
    };
}

/// `$('body').text()`: a page has one `<body>` or (a frameset) none.
fn body_text(doc: &Document) -> &str {
    doc.select_first(selector!("body")).get(0).map_or("", Node::text)
}

/// `parseInt(digits, 10)` of a run of digits, as the number JavaScript makes of it (a run
/// too long for a whole number is rounded as a float is); NaN for no digits at all.
fn count_of(digits: &str) -> f64 {
    js::parse_float(digits)
}

/// A count as it is kept: none for NaN, which JavaScript carried along as a number.
fn kept(count: f64) -> Option<i64> {
    // (`as` stops at the ends of i64 for a number beyond them)
    (!count.is_nan()).then_some(count as i64)
}

/// Extract text from a selector: the text of the first element it finds, trimmed.
pub fn extract_text<'a>(doc: &'a Document, selector: &Selector) -> &'a str {
    doc.select_first(selector).get(0).map_or("", |node| js::trim(node.text()))
}

/// `el.contents().filter(text).first().text().trim()`: the first piece of text directly
/// inside the node.
fn first_text(node: Node<'_>) -> &str {
    node.contents().find(|child| child.is_text()).map_or("", |text| js::trim(text.data()))
}

/// The perfume's name: the first words of the page's heading, before the house and year
/// that stand in elements of their own.
pub fn extract_name(doc: &Document) -> Option<&str> {
    let Some(h1) = doc.select_first(selector!("h1")).get(0) else {
        logger::debug("extractName: no h1 element found");
        return None;
    };

    let first_text_node = first_text(h1);
    if !first_text_node.is_empty() {
        return Some(first_text_node);
    }

    if let Some(itemprop) = doc.select_first(selector!("[itemprop=\"name\"]")).get(0) {
        let itext = first_text(itemprop);
        if !itext.is_empty() {
            return Some(itext);
        }
    }

    logger::debug("extractName: no name found in h1 or itemprop");
    None
}

pattern!(TRAILING_YEAR, r"[{S}]*\(?[0-9]{4}\)?[{S}]*$");

/// The house: the first `<span>` of the page's heading, without the year after it.
pub fn extract_brand(doc: &Document) -> Option<&str> {
    let h1 = doc.select_first(selector!("h1")).get(0)?;

    let Some(span) = h1.find_first(selector!("span")).get(0) else {
        logger::debug("extractBrand: no span found in h1");
        return None;
    };

    let text = js::trim(span.text());
    // (the pattern ends at the end of the text: without what it finds is all before it)
    let brand = js::trim(TRAILING_YEAR.find(text).map_or(text, |year| &text[..year.start()]));
    (!brand.is_empty()).then_some(brand)
}

pattern!(FOR_EVERYONE, "(?i-u:for (women and men|men and women|both|everyone))");
pattern!(FOR_WOMEN, "(?i-u:for women|for her|women's perfume)");
pattern!(FOR_MEN, "(?i-u:for men|for him|men's perfume)");
pattern!(RANKED_UNISEX, "(?i-u:ranked [0-9]+ in unisex perfume)");
pattern!(RANKED_WOMEN, "(?i-u:ranked [0-9]+ in (women's|women) perfume)");
pattern!(RANKED_MEN, "(?i-u:ranked [0-9]+ in (men's|men) perfume)");

/// Extract gender from page content.
pub fn extract_gender(doc: &Document) -> Option<Gender> {
    // Strategy 1: Gender icon in .p_gender_big (most reliable)
    let gender_icon = doc.select(selector!(".p_gender_big i.fa"));
    if !gender_icon.is_empty() {
        if gender_icon.has_class("fa-venus-mars") {
            return Some(Gender::Unisex);
        }
        if gender_icon.has_class("fa-venus") {
            return Some(Gender::Female);
        }
        if gender_icon.has_class("fa-mars") {
            return Some(Gender::Male);
        }
    }

    // Strategy 2: Check description text
    let description = extract_text(doc, selector!("p, .description, .perfume-description, .main-description, p.desc"));

    if !description.is_empty() {
        // Prioritize "for women and men" (unisex) to avoid false positives
        if FOR_EVERYONE.is_match(description) {
            return Some(Gender::Unisex);
        }
        if FOR_WOMEN.is_match(description) {
            return Some(Gender::Female);
        }
        if FOR_MEN.is_match(description) {
            return Some(Gender::Male);
        }
    }

    // Strategy 3: Check ranking/link text
    let page_text = body_text(doc);
    if RANKED_UNISEX.is_match(page_text) {
        return Some(Gender::Unisex);
    }
    if RANKED_WOMEN.is_match(page_text) {
        return Some(Gender::Female);
    }
    if RANKED_MEN.is_match(page_text) {
        return Some(Gender::Male);
    }

    // Strategy 4: Legacy selector support
    let gender_text = extract_text(doc, selector!(".gender, .perfume-gender")).to_lowercase();
    if !gender_text.is_empty() {
        if gender_text.contains("women") || gender_text.contains("femme") || gender_text.contains("her") {
            return Some(Gender::Female);
        }
        if gender_text.contains("men") || gender_text.contains("homme") || gender_text.contains("him") {
            return Some(Gender::Male);
        }
        if gender_text.contains("unisex") || gender_text.contains("shared") {
            return Some(Gender::Unisex);
        }
    }

    None
}

pattern!(NOTE_FONT, "notefont([0-9])");

/// Extract fragrance notes.
pub fn extract_notes(doc: &Document) -> Option<NotePyramid> {
    let mut notes = NotePyramid::default();

    for section in &doc.select(selector!(".notes_list")) {
        for elem in &section.find(selector!(".clickable_note_img")) {
            let note = js::trim(elem.text());
            if note.is_empty() {
                continue;
            }

            match elem.attr("data-nt") {
                Some("t") => notes.top.push(note.to_owned()),
                Some("m" | "h") => notes.heart.push(note.to_owned()),
                Some("b") => notes.base.push(note.to_owned()),
                Some("n") => {
                    // A page without a pyramid: the size of a note's letters says how much of it there is
                    let font_class = elem.attr("class").unwrap_or("");
                    let prominence = NOTE_FONT.captures(font_class).and_then(|found| js::parse_int(&found[1])).unwrap_or(3);
                    if prominence >= 4 {
                        notes.top.push(note.to_owned());
                    } else if prominence >= 2 {
                        notes.heart.push(note.to_owned());
                    } else {
                        notes.base.push(note.to_owned());
                    }
                }
                _ => {}
            }
        }
    }

    if notes.top.is_empty() && notes.heart.is_empty() && notes.base.is_empty() {
        return None;
    }

    Some(notes)
}

/// Extract accords.
pub fn extract_accords(doc: &Document) -> Vec<String> {
    let mut accords = Vec::new();

    for elem in &doc.select(selector!(".s-circle-container .text-xs")) {
        let accord = js::trim(elem.text());
        if !accord.is_empty() && !accord.contains('%') {
            accords.push(accord.to_owned());
        }
    }

    if accords.is_empty() {
        logger::warn("No accords found — Parfumo may have changed their DOM structure");
    }

    accords
}

/// One of the five things rated on a perfume's page.
#[derive(Clone, Copy)]
struct Metric {
    /// What the TypeScript called it: a word, or for the last a pattern (it is what the
    /// log lines show)
    label: &'static str,
    /// The `data-type` of the page's section for it. (The TypeScript looked the section up
    /// by the first word of the label: for the price that is "value", which no section
    /// has, so the price's is never found that way.)
    data_type: Option<&'static str>,
    separated: &'static LazyLock<Regex>,
    concatenated: &'static LazyLock<Regex>,
}

/// The label as it stands in a pattern, after the TypeScript's
/// `label.replace(/[-\s]/g, '[-\\s]*')`. For the price that replacement also reaches into
/// the label's own `[-\s]`, and `Price[-\s]*Value` becomes `Price[[-\s]*\s]*Value`: any
/// run of `[`, `-` and white space, then one white space, then any run of `]`.
const PRICE_LABEL: &str = r"(?:(?i-u:Value)[-{S}]*(?i-u:for)[-{S}]*(?i-u:money)|(?i-u:Price)[\[\-{S}]*[{S}]\]*(?i-u:Value)|(?i-u:Pricing))";

/// Format: "Label 8.6 3052 Ratings" or "Label\n8.6\n3052 Ratings". At least two things
/// that are no digits stand between rating and count (`[^\d]{2,}`, which counts UTF-16
/// code units: one character outside the Basic Multilingual Plane is two).
macro_rules! separated {
    ($name:ident, $label:expr) => {
        pattern!(
            $name,
            [$label, r"[^0-9]+([0-9]{1,2}\.[0-9]{1,2})(?:[^0-9\u{10000}-\u{10FFFF}][^0-9]|[\u{10000}-\u{10FFFF}])[^0-9]*([0-9,]+)[{S}]*(?i-u:Ratings?)"]
                .concat()
        );
    };
}

/// Integer part, decimal point, and all following digits: "Longevity6.02895 Ratings".
macro_rules! concatenated {
    ($name:ident, $label:expr) => {
        pattern!($name, [$label, r"[^0-9]*([0-9]{1,2})\.([0-9]+?)[{S}]*(?i-u:Ratings?)"].concat());
    };
}

separated!(SCENT_SEPARATED, "(?i-u:Scent)");
concatenated!(SCENT_CONCATENATED, "(?i-u:Scent)");
separated!(LONGEVITY_SEPARATED, "(?i-u:Longevity)");
concatenated!(LONGEVITY_CONCATENATED, "(?i-u:Longevity)");
separated!(SILLAGE_SEPARATED, "(?i-u:Sillage)");
concatenated!(SILLAGE_CONCATENATED, "(?i-u:Sillage)");
separated!(BOTTLE_SEPARATED, "(?i-u:Bottle)");
concatenated!(BOTTLE_CONCATENATED, "(?i-u:Bottle)");
separated!(PRICE_SEPARATED, PRICE_LABEL);
concatenated!(PRICE_CONCATENATED, PRICE_LABEL);

const SCENT: Metric = Metric { label: "Scent", data_type: Some("scent"), separated: &SCENT_SEPARATED, concatenated: &SCENT_CONCATENATED };
const LONGEVITY: Metric = Metric { label: "Longevity", data_type: Some("durability"), separated: &LONGEVITY_SEPARATED, concatenated: &LONGEVITY_CONCATENATED };
const SILLAGE: Metric = Metric { label: "Sillage", data_type: Some("sillage"), separated: &SILLAGE_SEPARATED, concatenated: &SILLAGE_CONCATENATED };
const BOTTLE: Metric = Metric { label: "Bottle", data_type: Some("bottle"), separated: &BOTTLE_SEPARATED, concatenated: &BOTTLE_CONCATENATED };
const PRICE_VALUE: Metric =
    Metric { label: r"(?:Value for money|Price[-\s]*Value|Pricing)", data_type: None, separated: &PRICE_SEPARATED, concatenated: &PRICE_CONCATENATED };

/// A rating and the number of votes, both as JavaScript's numbers.
#[derive(Clone, Copy)]
struct Rated {
    value: f64,
    count: f64,
}

/// Extract a rating metric using multiple strategies for robustness.
///
/// Strategies (in order of preference):
/// 1. DOM selectors with context (most reliable)
/// 2. Separated format with strict context (e.g., "Longevity 6.0 2895 Ratings")
/// 3. Concatenated format (e.g., "Longevity6.02895 Ratings")
fn extract_rating_metric<'a>(doc: &'a Document, metric: Metric, containers: &[Node<'a>], page_text: &mut Option<&'a str>) -> Option<Rated> {
    let label = metric.label;
    let found = |how: &str, rated: Rated| {
        logger::debug_with(|| {
            format!("Extracted rating ({how}): {label} = {}, count = {}", js::number_to_string(rated.value), js::number_to_string(rated.count))
        });
        Some(rated)
    };

    // Strategy 1: Try DOM-based extraction with context
    // Look for rating sections that contain the label and extract structured data
    if let Some(rated) = extract_rating_from_dom(containers, metric) {
        return found("DOM", rated);
    }

    // Strategy 2: Try regex on body text with STRICT separated format
    // This requires spaces/newlines between components to avoid ambiguity
    let page_text = *page_text.get_or_insert_with(|| body_text(doc));
    if let Some(rated) = extract_rating_separated(page_text, metric) {
        return found("separated", rated);
    }

    // Strategy 3: Try concatenated format (less reliable, use as last resort)
    if let Some(rated) = extract_rating_concatenated(page_text, metric) {
        return found("concatenated", rated);
    }

    logger::debug_with(|| format!("Failed to extract rating for: {label}"));
    None
}

pattern!(RATINGS_COUNT, "([0-9]+)[{S}]*(?i-u:Ratings?)");

/// Extract rating from DOM structure with context.
/// Uses precise data-type containers collected in a single DOM pass.
fn extract_rating_from_dom(containers: &[Node<'_>], metric: Metric) -> Option<Rated> {
    if metric.data_type.is_none() || containers.is_empty() {
        return None;
    }

    // Extract value from: <span class="text-lg bold [color]">VALUE</span>
    let value_span = containers.iter().find_map(|c| c.find_first(selector!("span.text-lg.bold")).get(0))?;
    let value_text = js::trim(value_span.text());

    if value_text.is_empty() {
        return None;
    }

    let value = js::parse_float(value_text);
    if value.is_nan() {
        return None;
    }

    // Extract count from: <span class="lightgrey text-2xs upper">COUNT Ratings</span>
    let count_span = containers.iter().find_map(|c| c.find_first(selector!("span.lightgrey.text-2xs")).get(0))?;
    let count_match = RATINGS_COUNT.captures(js::trim(count_span.text()))?;

    let count = count_of(&count_match[1]);

    // Validate before accepting
    validate_rating(value, count, metric.label).then_some(Rated { value, count })
}

/// Extract rating using separated format (spaces between components).
fn extract_rating_separated(page_text: &str, metric: Metric) -> Option<Rated> {
    let found = metric.separated.captures(page_text)?;
    let value = js::parse_float(&found[1]);
    let raw_count = &found[2];
    let count = if raw_count.contains(',') { count_of(&raw_count.replace(',', "")) } else { count_of(raw_count) };

    validate_rating(value, count, metric.label).then_some(Rated { value, count })
}

/// Extract rating using concatenated format (last resort).
fn extract_rating_concatenated(page_text: &str, metric: Metric) -> Option<Rated> {
    let found = metric.concatenated.captures(page_text)?;
    let (integer_part, decimal_digits) = (&found[1], &found[2]);
    // The digits after the point are those of the rating and, with nothing between, of the count
    let split = |decimals: usize| {
        let value = js::parse_float(&format!("{integer_part}.{}", &decimal_digits[..decimals]));
        let count = count_of(&decimal_digits[decimals..]);
        validate_rating(value, count, metric.label).then_some(Rated { value, count })
    };

    // Analyze digit count to determine structure
    match decimal_digits.len() {
        // 4 digits: 1-decimal + 3-digit count
        4 => split(1),
        // Could be: 1-dec + 4-digit count OR 2-dec + 3-digit count
        5 => split(if count_of(&decimal_digits[1..]) >= 1000.0 { 1 } else { 2 }),
        // 6+ digits: 2-decimal + 4+ digit count
        6.. => split(2),
        _ => None,
    }
}

/// Validate extracted rating values for sanity.
fn validate_rating(value: f64, count: f64, label: &str) -> bool {
    // Ratings must be between 0 and 10
    if !(0.0..=10.0).contains(&value) && !value.is_nan() {
        logger::warn(format!("Invalid rating value for {label}: {} (must be 0-10)", js::number_to_string(value)));
        return false;
    }

    // Count must be positive and reasonable (less than 1 million)
    if count <= 0.0 || count > 1_000_000.0 {
        logger::warn(format!("Invalid rating count for {label}: {} (must be 1-1000000)", js::number_to_string(count)));
        return false;
    }

    true
}

pattern!(DIGITS, "([0-9]+)");

/// The year of the variant a rating belongs to, for the log: the first link to a year of
/// release in what stands around the rating, looking up to ten elements outwards.
fn variant_year(container: Node<'_>) -> Option<i64> {
    for parent in container.parents().take(10) {
        let year_link = parent.find_first(selector!("a[href*=\"/Release_Years/\"]"));
        if !year_link.is_empty() {
            let year_text = year_link.find(selector!(".label_a")).text();
            let year_text = js::trim(&year_text);
            if !year_text.is_empty()
                && let Some(year) = js::parse_int(year_text)
                && year > 1900
                && year < 2100
            {
                return Some(year);
            }
        }
    }
    None
}

/// Extract all ratings from the page.
pub fn extract_all_ratings(doc: &Document) -> Ratings {
    let mut ratings = Ratings::default();

    // Extract main scent rating using structured data
    // If multiple ratings exist (product variants), select the one with highest vote count (main product)
    let mut max_vote_count = 0.0;
    let mut selected: Option<Rated> = None;

    for container in &doc.select(selector!("[itemtype=\"https://schema.org/AggregateRating\"]")) {
        let rating_value_text = container.find(selector!("[itemprop=\"ratingValue\"]")).text();
        let rating_value_text = js::trim(&rating_value_text);
        let rating_count_text = container.find(selector!("[itemprop=\"ratingCount\"]")).text();
        let rating_count_text = js::trim(&rating_count_text);

        if !rating_value_text.is_empty() && !rating_count_text.is_empty() {
            let rating_value = js::parse_float(rating_value_text);

            if !rating_value.is_nan()
                && let Some(count_match) = DIGITS.find(rating_count_text)
            {
                let count = count_of(count_match.as_str());

                // The year of this variant is for the log alone: it is looked for when the line is kept
                logger::debug_with(|| {
                    let year = variant_year(container).map_or_else(|| "unknown".to_owned(), |year| year.to_string());
                    format!("Found variant: year={year}, rating={}, votes={}", js::number_to_string(rating_value), js::number_to_string(count))
                });

                // Select the rating with the highest vote count (main product, not variant)
                if count > max_vote_count {
                    max_vote_count = count;
                    selected = Some(Rated { value: rating_value, count });
                }
            }
        }
    }

    if let Some(Rated { value, count }) = selected {
        ratings.scent = Some(value);
        ratings.total_ratings = kept(count);
        logger::debug_with(|| format!("Selected main product rating: {} ({} votes - highest count)", js::number_to_string(value), js::number_to_string(count)));
    }

    // Gather all four data-type rating containers in one DOM walk
    let mut scent_nodes = Vec::new();
    let mut durability_nodes = Vec::new();
    let mut sillage_nodes = Vec::new();
    let mut bottle_nodes = Vec::new();
    for node in &doc.select(selector!("[data-type=\"scent\"], [data-type=\"durability\"], [data-type=\"sillage\"], [data-type=\"bottle\"]")) {
        match node.attr("data-type") {
            Some("scent") => scent_nodes.push(node),
            Some("durability") => durability_nodes.push(node),
            Some("sillage") => sillage_nodes.push(node),
            Some("bottle") => bottle_nodes.push(node),
            _ => {}
        }
    }
    let mut page_text: Option<&str> = None;

    // Fallback: Try DOM/regex extraction for scent rating if structured data extraction failed
    // (`!ratings.scent`: a rating of 0 counts as none)
    if ratings.scent.is_none_or(|scent| scent == 0.0)
        && let Some(scent) = extract_rating_metric(doc, SCENT, &scent_nodes, &mut page_text)
    {
        ratings.scent = Some(scent.value);
        ratings.total_ratings = kept(scent.count);
    }

    let logged = |name: &str, rated: Rated| {
        logger::debug_with(|| {
            format!("Extracted rating - label: {name}, value: {}, count: {}", js::number_to_string(rated.value), js::number_to_string(rated.count))
        });
    };

    if let Some(longevity) = extract_rating_metric(doc, LONGEVITY, &durability_nodes, &mut page_text) {
        ratings.longevity = Some(longevity.value);
        ratings.longevity_rating_count = kept(longevity.count);
        logged("longevity", longevity);
    }

    if let Some(sillage) = extract_rating_metric(doc, SILLAGE, &sillage_nodes, &mut page_text) {
        ratings.sillage = Some(sillage.value);
        ratings.sillage_rating_count = kept(sillage.count);
        logged("sillage", sillage);
    }

    if let Some(bottle) = extract_rating_metric(doc, BOTTLE, &bottle_nodes, &mut page_text) {
        ratings.bottle = Some(bottle.value);
        ratings.bottle_rating_count = kept(bottle.count);
        logged("bottle", bottle);
    }

    if let Some(price_value) = extract_rating_metric(doc, PRICE_VALUE, &[], &mut page_text) {
        ratings.price_value = Some(price_value.value);
        ratings.price_value_rating_count = kept(price_value.count);
        logged("price-value", price_value);
    }

    logger::debug_with(|| format!("Extracted ratings: {}", js::json(&ratings)));
    ratings
}

pattern!(REVIEWS, "([0-9]+)[{S}]*(?i-u:in-depth)[{S}]+(?i-u:fragrance)[{S}]+(?i-u:descriptions?)");
pattern!(STATEMENTS, "([0-9]+)[{S}]*(?i-u:short)[{S}]+(?i-u:views?)[{S}]+(?i-u:on)[{S}]+(?i-u:the)[{S}]+(?i-u:fragrance)");
pattern!(PHOTOS, "([0-9]+)[{S}]*(?i-u:fragrance)[{S}]+(?i-u:photos?)");

/// Extract community statistics.
pub fn extract_community_stats(doc: &Document) -> CommunityStats {
    let review_text = body_text(doc);
    let counted = |pattern: &Regex| pattern.captures(review_text).and_then(|found| kept(count_of(&found[1])));

    let stats = CommunityStats { review_count: counted(&REVIEWS), statement_count: counted(&STATEMENTS), photo_count: counted(&PHOTOS) };

    logger::debug_with(|| format!("Extracted community stats: {}", js::json(&stats)));
    stats
}

pattern!(RANKED, r"(?i-u:Ranked)[{S}]+#?([0-9]+)[{S}]+(?i-u:in)[{S}]+([^\n.]+)");
pattern!(TRAILING_NUMBER, "[{S}]+[0-9]+$");

/// Extract ranking information.
pub fn extract_ranking(doc: &Document) -> Ranking {
    let mut ranking = Ranking::default();

    if let Some(rank_match) = RANKED.captures(body_text(doc)) {
        ranking.rank = kept(count_of(&rank_match[1]));
        ranking.rank_category = Some(TRAILING_NUMBER.replace(js::trim(&rank_match[2]), "").into_owned());
    }

    logger::debug_with(|| format!("Extracted ranking: {}", js::json(&ranking)));
    ranking
}

pattern!(PERFUMER, r"(?i-u:Perfumer:)[{S}]*([^,\n]+)");

/// Extract perfumer information: the name after "Perfumer:", or else the text of the
/// element marked as the perfumer; empty when the page has neither.
pub fn extract_perfumer(doc: &Document) -> &str {
    let mut perfumer = "";

    // Strategy 1: Look for "Perfumer:" label
    //
    // The TypeScript asked every element below <body> in turn for its text. The text of an
    // element holds the text of all inside it, so the first to have the label is one of
    // those directly inside <body>, and what the pattern does not find in it, it finds in
    // nothing inside it: asking those few gives the same answer.
    if let Some(body) = doc.select_first(selector!("body")).get(0) {
        for elem in body.children() {
            let text = elem.text();
            if text.contains("Perfumer:")
                && let Some(found) = PERFUMER.captures(text)
            {
                perfumer = js::trim(found.get(1).map_or("", |name| name.as_str()));
                break;
            }
        }
    }

    // Strategy 2: Look for specific perfumer class or attribute
    if perfumer.is_empty() {
        perfumer = extract_text(doc, selector!(".perfumer, [itemprop=\"creator\"]"));
    }

    logger::debug_with(|| format!("Extracted perfumer: {}", if perfumer.is_empty() { "undefined" } else { perfumer }));
    perfumer
}

pattern!(STILL_MADE, "(?i-u:still in production)");
pattern!(NO_LONGER_MADE, "(?i-u:production was)[^{N}]*(?i-u:discontinued)");

/// Whether the perfume is still made, as its description (or failing that the page) says.
pub fn extract_production_status(doc: &Document) -> ProductionStatus {
    let check = |text: &str| {
        if STILL_MADE.is_match(text) {
            Some(ProductionStatus::InProduction)
        } else if NO_LONGER_MADE.is_match(text) {
            Some(ProductionStatus::Discontinued)
        } else {
            None
        }
    };
    if let Some(status) = check(&doc.select(selector!(".p_details_desc")).text()) {
        return status;
    }
    if let Some(status) = check(&doc.select(selector!("[itemprop=\"description\"]")).text()) {
        return status;
    }
    check(body_text(doc)).unwrap_or(ProductionStatus::Unknown)
}

/// `$(img).attr('src') || $(img).attr('data-src')`
fn image_source(img: Node<'_>) -> Option<&str> {
    img.attr("src").filter(|src| !src.is_empty()).or_else(|| img.attr("data-src")).filter(|src| !src.is_empty())
}

/// Extract main image URL.
pub fn extract_main_image(doc: &Document, base_url: &str) -> Option<String> {
    let perfume_photo = |src: &str| src.contains("media.parfumo.com/perfumes");

    // The page's own picture decides. A perfume without a photo shows a placeholder there,
    // and the first perfume photo further down then belongs to another perfume of the house
    if let Some(main) = doc.select_first(selector!("img.p-main-img")).get(0) {
        return image_source(main).filter(|src| perfume_photo(src)).and_then(|src| normalize_image_url(Some(src), base_url));
    }

    doc.select(selector!("img"))
        .iter()
        .find_map(|elem| image_source(elem).filter(|src| perfume_photo(src)))
        .and_then(|src| normalize_image_url(Some(src), base_url))
}

/// Extract image URL from element.
pub fn extract_image_url(url: Option<&str>, base_url: &str) -> Option<String> {
    normalize_image_url(url, base_url)
}

/// Normalize image URL to absolute format.
fn normalize_image_url(url: Option<&str>, base_url: &str) -> Option<String> {
    let url = url.filter(|url| !url.is_empty())?;
    Some(if url.starts_with("http") {
        url.to_owned()
    } else if url.starts_with("//") {
        format!("https:{url}")
    } else if url.starts_with('/') {
        format!("{base_url}{url}")
    } else {
        url.to_owned()
    })
}

pattern!(NAME_BY_BRAND, "^([^{N}]+)[{S}]+by[{S}]+([^{N}]+)$");

/// Extract similar fragrances: at most `limit` (the TypeScript's default was 10).
pub fn extract_similar_fragrances(doc: &Document, limit: usize) -> Vec<SimilarFragrance> {
    let mut similar = Vec::new();

    for elem in &doc.select(selector!(".sim_item")) {
        if similar.len() >= limit {
            break;
        }

        let alt = elem.find_first(selector!("img")).attr("alt").unwrap_or("");
        let bar = elem.find_first(selector!(".fill[data-percentage]"));
        let percentage = js::parse_float(bar.attr("data-percentage").filter(|share| !share.is_empty()).unwrap_or("0"));

        let (name, brand) = match NAME_BY_BRAND.captures(alt) {
            Some(by_match) => (js::trim(by_match.get(1).map_or("", |m| m.as_str())), Some(js::trim(by_match.get(2).map_or("", |m| m.as_str())).to_owned())),
            None => (js::trim(alt), None),
        };

        if !name.is_empty() && percentage > 0.0 {
            similar.push(SimilarFragrance { name: name.to_owned(), brand, url: None, similarity: percentage });
        }
    }

    if !similar.is_empty() {
        return similar;
    }

    for elem in &doc.select(selector!(".similar-perfume, .similar-fragrance, [class*=\"similar\"] a")) {
        if similar.len() >= limit {
            break;
        }
        let name = js::trim(elem.text());
        if !name.is_empty() && !name.eq_ignore_ascii_case("my suggestion") {
            similar.push(SimilarFragrance { name: name.to_owned(), brand: None, url: None, similarity: 0.0 });
        }
    }

    similar
}

pattern!(RATING, r"([0-9]+\.?[0-9]*)");

/// Parse rating from text.
pub fn parse_rating(text: &str) -> Option<f64> {
    RATING.find(text).map(|found| js::parse_float(found.as_str()))
}

#[cfg(test)]
#[path = "html_extractor_test.rs"]
mod tests;
