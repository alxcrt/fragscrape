use serde_json::json;

use super::super::golden::{Differences, logged, logs, pages};
use super::*;
use crate::errors::ErrorKind;
use crate::logger::Level;

#[test]
fn every_page_is_taken_for_an_error_page_or_not_as_the_typescript_takes_it() {
    let mut differences = Differences::default();
    let mut error_pages = 0;
    for page in pages() {
        let doc = Document::parse(&page.html);
        let golden = &page.golden["errorPage"];
        let url = page.golden["details"][0]["url"].as_str().expect("an address");
        logger::capture();
        let got = match detect_error_page(&doc, url) {
            Ok(()) => json!(null),
            Err(err) => {
                error_pages += 1;
                assert_eq!(err.kind, ErrorKind::ErrorPage, "{}", page.name);
                json!({ "name": "ErrorPageError", "message": err.message(), "status": err.status() })
            }
        };
        let expected = golden.get("error").unwrap_or(&golden["out"]);
        differences.same(&page.name, &got, expected);
        differences.same(format_args!("{}, logged", page.name), &logged(), &logs(golden));
    }
    differences.none(700);
    assert!(error_pages >= 50, "{error_pages} error pages");
}

fn refused(html: &str) -> (String, Vec<String>) {
    logger::capture();
    let err = detect_error_page(&Document::parse(html), "https://www.parfumo.com/Perfumes/Dior/Sauvage").expect_err("an error page");
    assert_eq!((err.kind, err.status()), (ErrorKind::ErrorPage, Some(502)));
    (err.message().to_owned(), logger::captured_at(Level::Warn))
}

#[test]
fn a_page_is_refused_for_its_title_its_heading_its_first_words_or_for_having_no_mark_of_a_perfume() {
    let (message, warned) = refused("<title> This page isn’t working </title><body><div class=\"notes_list\"></div>");
    assert_eq!(message, "Error page detected: This page isn’t working");
    assert_eq!(warned, ["Error page detected via title: \"This page isn’t working\" at https://www.parfumo.com/Perfumes/Dior/Sauvage"]);

    let (message, warned) = refused("<title>Parfumo</title><h1>Error 503</h1>");
    assert_eq!(message, "Error page detected: Error 503");
    assert_eq!(warned, ["Error page detected via h1: \"Error 503\" at https://www.parfumo.com/Perfumes/Dior/Sauvage"]);

    let (message, warned) = refused("<h1 class=\"p_name_h1\">Name</h1><p>HTTP  ERROR 429</p>");
    assert_eq!(message, "Error page detected: HTTP  ERROR 429");
    assert_eq!(warned, ["Error page detected via body pattern: \"HTTP  ERROR 429\" at https://www.parfumo.com/Perfumes/Dior/Sauvage"]);

    let (message, warned) = refused("<html><body>Something else</body></html>");
    assert_eq!(message, "Error page detected: No Parfumo content markers found (no product, rating, notes, accords, or perfume heading)");
    assert_eq!(warned, ["No Parfumo content markers found at https://www.parfumo.com/Perfumes/Dior/Sauvage — likely an error or empty page"]);
}

#[test]
fn a_perfume_nobody_rated_or_described_yet_is_known_by_its_heading() {
    logger::capture();
    for html in [
        "<h1 class=\"p_name_h1\">Sauvage</h1>",
        "<div itemtype=\"https://schema.org/Product\"></div>",
        "<div itemtype=\"https://schema.org/AggregateRating\"></div>",
        "<div class=\"notes_list\"></div>",
        "<div class=\"s-circle-container\"></div>",
    ] {
        assert_eq!(detect_error_page(&Document::parse(html), "https://www.parfumo.com/Perfumes/Dior/Sauvage"), Ok(()), "{html}");
    }
    assert!(logger::captured().is_empty());
}

#[test]
fn only_the_first_two_thousand_code_units_of_the_page_s_text_are_searched() {
    let far = |lead: &str| format!("<h1 class=\"p_name_h1\">N</h1><p>{lead}HTTP ERROR 429</p>");
    let url = "https://www.parfumo.com/Perfumes/Dior/Sauvage";
    logger::capture();
    // "N", 1985 letters, and the 14 of the pattern: 2000
    assert!(detect_error_page(&Document::parse(&far(&"x".repeat(1985))), url).is_err());
    assert!(detect_error_page(&Document::parse(&far(&"x".repeat(1986))), url).is_ok());
    // A character outside the Basic Multilingual Plane counts for two
    assert!(detect_error_page(&Document::parse(&far(&"😀".repeat(992))), url).is_err());
    assert!(detect_error_page(&Document::parse(&far(&"😀".repeat(993))), url).is_ok());
    // ...and one counts for one, however many bytes it takes
    assert!(detect_error_page(&Document::parse(&far(&"香".repeat(1985))), url).is_err());
    assert!(detect_error_page(&Document::parse(&far(&"香".repeat(1986))), url).is_ok());
}
