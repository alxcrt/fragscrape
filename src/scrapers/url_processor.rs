//! Addresses of the first source (UrlProcessor.ts).

use std::sync::LazyLock;

use regex::Regex;

use crate::errors::{Error, Result};
use crate::js;

/// What the address of a perfume's page says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedUrl {
    pub brand: String,
    pub name: String,
    pub year: Option<i64>,
}

/// `/\b(19|20)\d{2}\b/`
static YEAR: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?-u:\b)(19|20)[0-9]{2}(?-u:\b)").expect("a pattern"));

/// `/\s*\d{4}\s*$/`
static TRAILING_YEAR: LazyLock<Regex> = LazyLock::new(|| Regex::new(&format!(r"[{S}]*[0-9]{{4}}[{S}]*$", S = js::SPACE)).expect("a pattern"));

/// `/\s+(Eau de Parfum|Eau de Toilette|Extrait de Parfum)$/i`
static CONCENTRATION: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(&format!(r"[{S}]+(?i-u:Eau de Parfum|Eau de Toilette|Extrait de Parfum)$", S = js::SPACE)).expect("a pattern"));

/// Extract year from perfume name if present. Returns the cleaned name and the year.
pub fn extract_year(name: &str) -> (String, Option<i64>) {
    match YEAR.find(name) {
        Some(year) => {
            let cleaned = TRAILING_YEAR.replace(name, "");
            (js::trim(&cleaned).to_owned(), js::parse_int(year.as_str()))
        }
        None => (name.to_owned(), None),
    }
}

/// Whether `text` ends in `word` (given in lower case), whatever the case of its ASCII
/// letters: what the `i` flag does for an ASCII pattern.
fn ends_with_word(text: &str, word: &str) -> bool {
    text.len() >= word.len() && text.as_bytes()[text.len() - word.len()..].eq_ignore_ascii_case(word.as_bytes())
}

/// `.replace(/(?<!(?:Le|La|The|Il|El|Das|De)\s)(Parfum|Cologne|Extrait)$/i, '')`: the name
/// without such a word at its end, unless what stands before the word ends in one of the
/// articles and one white space.
fn without_bare_type(name: &str) -> &str {
    let Some(word) = ["parfum", "cologne", "extrait"].into_iter().find(|word| ends_with_word(name, word)) else { return name };
    // The word is ASCII, so this cut is between characters
    let before = &name[..name.len() - word.len()];
    if let Some(space) = before.chars().next_back().filter(|c| js::is_space(*c)) {
        let article = &before[..before.len() - space.len_utf8()];
        if ["le", "la", "the", "il", "el", "das", "de"].into_iter().any(|word| ends_with_word(article, word)) {
            return name;
        }
    }
    before
}

/// `word.charAt(0).toUpperCase() + word.slice(1).toLowerCase()`
fn capitalized(word: &str, out: &mut String) {
    let mut chars = word.chars();
    let Some(first) = chars.next() else { return };
    if first.len_utf16() == 2 {
        // JavaScript takes half of such a character for the first and half for the rest:
        // neither half has an upper or a lower case, so it stays as it is
        out.push(first);
    } else {
        out.extend(first.to_uppercase());
    }
    let rest = chars.as_str();
    if rest.is_ascii() {
        out.extend(rest.bytes().map(|b| b.to_ascii_lowercase() as char));
    } else {
        out.push_str(&rest.to_lowercase());
    }
}

/// Clean and capitalize perfume name.
pub fn clean_perfume_name(name: &str) -> String {
    // Remove concentration types, but not when preceded by articles that make them part of the name
    // e.g., keep "Le Parfum" in "Le Mâle Le Parfum" but strip " Eau de Parfum"
    let cleaned = CONCENTRATION.replace(name, "");
    let cleaned = js::trim(without_bare_type(&cleaned));

    // Capitalize first letter of each word
    let mut out = String::with_capacity(cleaned.len());
    for (at, word) in cleaned.split(' ').enumerate() {
        if at > 0 {
            out.push(' ');
        }
        capitalized(word, &mut out);
    }
    out
}

/// Process raw name from URL: extract year, clean, and capitalize. Returns the cleaned
/// name and the year.
pub fn process_perfume_name(raw_name: &str) -> (String, Option<i64>) {
    let name = raw_name.replace('_', " ");
    let (name_without_year, year) = extract_year(&name);
    (clean_perfume_name(&name_without_year), year)
}

/// The house, name and year in the address of a perfume's page
/// (`https://host/Perfumes/House/Name_2010`); `None` for an address with fewer parts.
///
/// Fails, as `decodeURIComponent` throws, on a house or a name with a broken `%` escape.
pub fn parse_perfume_url(url: &str) -> Result<Option<ParsedUrl>> {
    let mut parts = url.split('/').skip(4);
    let (Some(brand), Some(name)) = (parts.next(), parts.next()) else { return Ok(None) };
    let decoded = |part: &str| js::decode_uri_component(part).ok_or_else(|| Error::new("URI malformed"));
    let brand = decoded(brand)?.replace('_', " ");
    let (name, year) = process_perfume_name(&decoded(name)?);
    Ok(Some(ParsedUrl { brand, name, year }))
}

#[cfg(test)]
#[path = "url_processor_test.rs"]
mod tests;
