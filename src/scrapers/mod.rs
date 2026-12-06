//! Reading the first source's pages.

pub mod error_detection;
pub mod html_extractor;
pub mod parfumo_scraper;
pub mod url_processor;

#[cfg(test)]
#[path = "golden_test.rs"]
mod golden;
