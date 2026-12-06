//! Fragrance API: search, match, details, prices and background-removed bottle images.
//!
//! See ARCHITECTURE.md for how the pieces fit together.

pub mod api;
pub mod api_docs;
pub mod catalog;
pub mod cli;
pub mod clock;
pub mod config;
pub mod database;
pub mod errors;
pub mod html;
pub mod http;
pub mod js;
pub mod logger;
pub mod net;
pub mod pixels;
pub mod rt;
pub mod scrapers;
pub mod types;
pub mod utils;

#[cfg(test)]
mod hostile_input_test;
