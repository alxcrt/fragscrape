//! The corpus of first-source pages (tests/golden/scrapers/pages/) and what the TypeScript
//! answered for each (pages.json, written by tools/golden/scrapers.cjs), for the tests of
//! the modules here.

use std::fmt::Display;

use serde::Serialize;
use serde_json::{Value, json};

use crate::{js, logger};

/// A page of the corpus and the TypeScript's answers for it.
pub struct Page {
    pub name: String,
    pub html: String,
    pub golden: Value,
}

/// Every page of the corpus, in the order of their names.
pub fn pages() -> Vec<Page> {
    let golden: Vec<Value> = serde_json::from_str(include_str!("../../tests/golden/scrapers/pages.json")).expect("golden data");
    golden
        .into_iter()
        .map(|golden| {
            let name = golden["page"].as_str().expect("a page's name").to_owned();
            let file = format!("{}/tests/golden/scrapers/pages/{name}.html", env!("CARGO_MANIFEST_DIR"));
            let html = std::fs::read_to_string(&file).unwrap_or_else(|err| panic!("{file}: {err}"));
            Page { name, html, golden }
        })
        .collect()
}

/// The page of that name.
pub fn page(name: &str) -> Page {
    pages().into_iter().find(|page| page.name == name).unwrap_or_else(|| panic!("no page {name}"))
}

/// The cases of a golden file: `[{ "input": ..., "output": ... }, ...]`.
pub fn cases(golden: &str) -> Vec<Value> {
    serde_json::from_str(golden).expect("golden data")
}

/// A value as the JSON JavaScript writes of it: 8 for 8.0, nothing for a member that is absent.
pub fn value(of: &(impl Serialize + ?Sized)) -> Value {
    serde_json::from_str(&js::json(of)).expect("JSON")
}

/// What this thread logged since it was last asked, as the golden data has it:
/// `[[level, message], ...]`.
pub fn logged() -> Value {
    logger::captured().into_iter().map(|(level, message)| json!([level.name(), message])).collect()
}

/// The lines an answer of the golden data says were logged (no lines are not written).
pub fn logs(answer: &Value) -> Value {
    answer.get("logs").cloned().unwrap_or_else(|| json!([]))
}

/// What differs from the golden data, gathered over all of it: a test fails once, with
/// every difference.
#[derive(Default)]
pub struct Differences {
    compared: usize,
    found: Vec<String>,
}

impl Differences {
    pub fn same(&mut self, what: impl Display, got: &Value, expected: &Value) {
        self.compared += 1;
        if got != expected {
            self.found.push(format!("{what}:\n   here       {got}\n   TypeScript {expected}"));
        }
    }

    /// Fails with all that differed; `at_least` guards against a test that compared nothing.
    pub fn none(self, at_least: usize) {
        assert!(self.compared >= at_least, "only {} comparisons were made", self.compared);
        assert!(self.found.is_empty(), "{} of {} differ:\n{}", self.found.len(), self.compared, self.found.join("\n"));
    }
}
