//! The catalog and everything that fills it: the two sources, search and matching, prices
//! and images.

pub mod catalog;
pub mod changes;
pub mod cutout;
pub mod glass_seal;
pub mod headers;
pub mod image_ai;
pub mod image_process;
pub mod image_variant;
pub mod image_worker;
pub mod image_worker_client;
/// The stage the scenarios of the name search and of the statistics are played on
#[cfg(test)]
pub(crate) mod index_stage_test;
pub mod markets;
pub mod matcher;
pub mod merge;
pub mod name_search;
pub mod names;
pub mod normalize;
pub mod pinned;
pub mod prices;
pub mod readings;
pub mod second;
pub mod service;
pub mod source;
pub mod stats;
/// Photos and masks drawn from a list of steps, for the golden tests of the image modules
#[cfg(test)]
mod synthetic_test;
#[cfg(test)]
pub(crate) mod text_cases;
pub mod upstream;
pub mod web_discovery;
pub mod web_offers;
pub mod web_pages;
pub mod web_prices;
pub mod web_products;
pub mod web_snippets;
