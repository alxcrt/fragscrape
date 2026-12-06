//! Golden files in the tests of the text core: the cases the TypeScript answered
//! (`tests/golden/<module>/`, written by `tools/golden/<module>.cjs`), asked again here.

use std::fmt::Debug;

use serde::Deserialize;
use serde::de::DeserializeOwned;

/// One case of a golden file: what was asked, and what the TypeScript answered.
#[derive(Debug, Deserialize)]
pub(crate) struct Case<I, O> {
    pub input: I,
    pub output: O,
}

/// The cases of a golden file.
pub(crate) fn read<I: DeserializeOwned, O: DeserializeOwned>(json: &str) -> Vec<Case<I, O>> {
    serde_json::from_str(json).expect("a golden file holds its cases as JSON")
}

/// Ask every case of a golden file again. All the answers that differ are told together
/// (the first of them in full), so one run shows how much is wrong. `at_least`: how many
/// cases the file must hold, so that an emptied file does not pass for a kept promise.
pub(crate) fn check<I: DeserializeOwned + Debug, O: DeserializeOwned + Debug + PartialEq>(json: &str, at_least: usize, mut answer: impl FnMut(&I) -> O) {
    let cases = read::<I, O>(json);
    assert!(cases.len() >= at_least, "the golden file holds {} cases, not the {at_least} it should", cases.len());
    let wrong: Vec<String> = cases
        .iter()
        .filter_map(|case| {
            let got = answer(&case.input);
            (got != case.output).then(|| format!("{:?}\n   here: {got:?}\n  there: {:?}", case.input, case.output))
        })
        .collect();
    assert!(
        wrong.is_empty(),
        "{} of {} answers differ from the TypeScript's, the first:\n{}",
        wrong.len(),
        cases.len(),
        wrong[..wrong.len().min(12)].join("\n")
    );
}

/// A number's 64 bits as the golden files write them: hex, and "nan" for any NaN (its bits
/// are not one pattern). Numbers are compared by this, to the last bit.
pub(crate) fn bits(x: f64) -> String {
    if x.is_nan() { "nan".to_owned() } else { format!("{:016x}", x.to_bits()) }
}
