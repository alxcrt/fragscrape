//! Telling an error page of the first source from a perfume page (errorDetection.ts).

use std::sync::LazyLock;

use regex::Regex;

use crate::errors::{Error, Result};
use crate::html::{Document, selector};
use crate::{js, logger};

/// A pattern of the TypeScript with its `i` flag, which for these patterns (ASCII letters)
/// folds ASCII letters only: `(?i-u:...)` around the letters says the same.
fn patterns(sources: &[&str]) -> Vec<Regex> {
    sources.iter().map(|source| Regex::new(source).expect("a pattern")).collect()
}

static ERROR_TITLE_PATTERNS: LazyLock<Vec<Regex>> = LazyLock::new(|| {
    patterns(&[
        // /this page isn['‘’'`]?t working/i
        "(?i-u:this page isn)['‘’`]?(?i-u:t working)",
        "(?i-u:page not found)",
        "(?i-u:error [0-9]{3})",
        "(?i-u:http error)",
        "(?i-u:access denied)",
        "(?i-u:service unavailable)",
    ])
});

static ERROR_BODY_PATTERNS: LazyLock<Vec<Regex>> = LazyLock::new(|| {
    let space = js::SPACE;
    patterns(&[&format!("(?i-u:HTTP)[{space}]*(?i-u:ERROR)[{space}]*[0-9]{{3}}"), "(?i-u:ERR_CONNECTION)", "(?i-u:ERR_TIMED_OUT)"])
});

/// Fails with [`Error::error_page`] when the page is no perfume's page: an error page by
/// its title, its heading or its first words, or a page with none of the marks of a
/// perfume page.
pub fn detect_error_page(doc: &Document, url: &str) -> Result<()> {
    let text_candidates =
        [("title", js::trim(&doc.select_first(selector!("title")).text()).to_owned()), ("h1", js::trim(&doc.select_first(selector!("h1")).text()).to_owned())];

    for (source, text) in &text_candidates {
        if ERROR_TITLE_PATTERNS.iter().any(|pattern| pattern.is_match(text)) {
            logger::warn(format!("Error page detected via {source}: \"{text}\" at {url}"));
            return Err(Error::error_page(text));
        }
    }

    // (a page has one <body> or none)
    let body = doc.select_first(selector!("body")).text();
    let body_text = js::prefix(&body, 2000);
    for pattern in ERROR_BODY_PATTERNS.iter() {
        if let Some(found) = pattern.find(body_text) {
            logger::warn(format!("Error page detected via body pattern: \"{}\" at {url}", found.as_str()));
            // (`match?.[0] || 'HTTP error pattern'`: what was found is never empty)
            return Err(Error::error_page(found.as_str()));
        }
    }

    // The marks of a perfume page: a product, a rating, notes, accords; a perfume nobody
    // rated or described yet has none of those, only its heading
    let marks = [
        selector!("[itemtype=\"https://schema.org/Product\"]"),
        selector!("[itemtype=\"https://schema.org/AggregateRating\"]"),
        selector!(".notes_list"),
        selector!(".s-circle-container"),
        selector!("h1.p_name_h1"),
    ];
    if marks.into_iter().all(|mark| doc.select_first(mark).is_empty()) {
        logger::warn(format!("No Parfumo content markers found at {url} — likely an error or empty page"));
        return Err(Error::error_page("No Parfumo content markers found (no product, rating, notes, accords, or perfume heading)"));
    }
    Ok(())
}

#[cfg(test)]
#[path = "error_detection_test.rs"]
mod tests;
