//! The schemas of the routes (src/api/routes.rs) as the JSON the TypeScript's schemas read
//! into, so the two can be laid side by side (tests/golden/validate/routes.json). They are
//! the routes' own schemas: what is compared here is what a request is read by.

use serde::Serialize;
use serde_json::Value;

use super::routes;
use super::validation::Rule;
use crate::js;

/// What was read, as JavaScript would write it.
fn read<T: Serialize>(read: T) -> Value {
    serde_json::from_slice(&js::json_bytes(&read)).expect("what a schema reads is written as JSON")
}

/// `autocompleteQuery`
pub fn autocomplete_query() -> impl Rule<Out = Value> {
    routes::autocomplete_query().map(read)
}

/// `matchInput`
pub fn match_input() -> impl Rule<Out = Value> {
    routes::match_input().map(read)
}

/// `matchBody`: one text, or several
pub fn match_body() -> impl Rule<Out = Value> {
    routes::match_body().map(read)
}

/// `idsQuery`
pub fn ids_query() -> impl Rule<Out = Value> {
    routes::ids_query().map(read)
}

/// `positiveIntParam('id')`, of the path
pub fn id_params() -> impl Rule<Out = Value> {
    routes::id_params().map(read)
}

/// `pricesQuery`
pub fn prices_query() -> impl Rule<Out = Value> {
    routes::prices_query().map(read)
}

/// `pricesBody`
pub fn prices_body() -> impl Rule<Out = Value> {
    routes::prices_body().map(read)
}

/// The path of `GET /api/brands/:name`
pub fn brand_params() -> impl Rule<Out = Value> {
    routes::brand_params().map(read)
}

/// The query of `GET /api/brands/:name`
pub fn brand_query() -> impl Rule<Out = Value> {
    routes::brand_query().map(read)
}

/// `rankingsQuery`
pub fn rankings_query() -> impl Rule<Out = Value> {
    routes::rankings_query().map(read)
}
