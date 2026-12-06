use serde::Deserialize;

use super::*;
use crate::catalog::text_cases::{bits, check};

fn strings(list: &[&str]) -> Vec<String> {
    list.iter().map(|&text| text.to_owned()).collect()
}

/// `{ top, heart, base }`.
fn notes(top: &[&str], heart: &[&str], base: &[&str]) -> Notes {
    Notes { top: strings(top), heart: strings(heart), base: strings(base), other: None }
}

/// `detail({ notes: { top, heart, base } })`: what the second source's page says, with nothing else in it.
fn with_notes(top: &[&str], heart: &[&str], base: &[&str]) -> SecondDetail {
    SecondDetail { notes: Some(NotePyramid { top: strings(top), heart: strings(heart), base: strings(base) }), ..SecondDetail::default() }
}

/// `detail({ flatNotes })`.
fn with_flat_notes(flat: &[&str]) -> SecondDetail {
    SecondDetail { flat_notes: Some(strings(flat)), ..SecondDetail::default() }
}

/// `detail({ rating, votes })`.
fn rated(rating: f64, votes: i64) -> SecondDetail {
    SecondDetail { rating: Some(rating), votes: Some(votes), ..SecondDetail::default() }
}

fn accord(name: &str, strength: f64) -> Accord {
    Accord { name: name.to_owned(), strength }
}

fn first() -> Notes {
    notes(&["Bergamot", "Pear"], &["Jasmine"], &["Musk", "Moss"])
}

// --- tests/catalog/merge.test.ts ---

// noteKey

#[test]
fn treats_spelling_variants_of_an_ingredient_as_one() {
    assert_eq!(note_key("Ambrette seed absolute"), note_key("Ambrette (Musk Mallow)"));
    assert_eq!(note_key("Helvetolide®"), "helvetolide");
    assert_ne!(note_key("Jasmine"), note_key("Jasmine Sambac"));
}

// mergeNotes

#[test]
fn returns_the_only_source_that_has_notes() {
    assert_eq!(merge_notes(Some(&first()), None, false), Some(first()));
    assert_eq!(merge_notes(None, Some(&with_notes(&["Bergamot", "Pear"], &["Jasmine"], &["Musk", "Moss"])), false), Some(first()));
    assert_eq!(merge_notes(None, None, false), None);
}

#[test]
fn puts_notes_both_sources_list_first_and_keeps_the_rest() {
    let merged = merge_notes(Some(&first()), Some(&with_notes(&["Pear", "Citruses"], &["Jasmine"], &["Cedar", "Musk"])), false);
    assert_eq!(merged, Some(notes(&["Pear", "Bergamot", "Citruses"], &["Jasmine"], &["Musk", "Moss", "Cedar"])));
}

#[test]
fn keeps_the_first_source_level_when_both_have_a_pyramid() {
    let merged = merge_notes(Some(&first()), Some(&with_notes(&["Musk"], &["Rose"], &["Pear"])), false).unwrap();
    assert!(merged.top.contains(&"Pear".to_owned()));
    assert!(merged.base.contains(&"Musk".to_owned()));
}

#[test]
fn takes_the_second_source_levels_when_the_first_ones_are_estimated() {
    let merged = merge_notes(Some(&first()), Some(&with_notes(&["Musk"], &["Rose"], &["Pear"])), true);
    assert_eq!(merged, Some(notes(&["Musk", "Bergamot"], &["Jasmine", "Rose"], &["Pear", "Moss"])));
}

// mergeNotes with notes the second source lists without a pyramid

#[test]
fn returns_them_as_other_only_when_no_pyramid_is_known_and_never_gives_them_a_level() {
    assert_eq!(
        merge_notes(None, Some(&with_flat_notes(&["Vetiver", "Cedar"])), false),
        Some(Notes { other: Some(strings(&["Vetiver", "Cedar"])), ..Notes::default() })
    );
}

#[test]
fn uses_them_to_put_confirmed_notes_first() {
    let first = notes(&["Bergamot", "Pear"], &["Jasmine"], &["Musk", "Moss"]);
    assert_eq!(
        merge_notes(Some(&first), Some(&with_flat_notes(&["Moss", "Pear", "Vetiver"])), false),
        Some(notes(&["Pear", "Bergamot"], &["Jasmine"], &["Moss", "Musk"]))
    );
}

// mergeAccords

#[test]
fn lists_agreed_accords_first_then_each_source_in_turn_without_weak_ones() {
    let second = [accord("Musky", 100.0), accord("Amber", 74.0), accord("Woody", 51.0), accord("Fruity", 24.0), accord("Powdery", 21.0)];
    assert_eq!(
        merge_accords(&strings(&["Synthetic", "Fresh", "Woody", "Spicy", "Fruity"]), &second, ACCORDS),
        ["Woody", "Fruity", "Synthetic", "Musky", "Fresh", "Amber", "Spicy"]
    );
}

#[test]
fn matches_musk_with_musky_and_respects_the_limit() {
    assert_eq!(merge_accords(&strings(&["Musk", "Sweet"]), &[accord("Musky", 90.0)], 1), ["Musk"]);
    // (A list that is not there is an empty one: `mergeAccords(['Sweet'], undefined)`, `mergeAccords(undefined, undefined)`)
    assert_eq!(merge_accords(&strings(&["Sweet"]), &[], ACCORDS), ["Sweet"]);
    assert_eq!(merge_accords(&[], &[], ACCORDS), Vec::<String>::new());
}

// mergeRating

#[test]
fn weights_both_ratings_by_their_votes_on_a_10_point_scale() {
    assert_eq!(merge_rating(Some(7.5), Some(1266), Some(&rated(4.01, 9925))), Rated { rating: Some(8.0), votes: Some(11191) });
    assert_eq!(merge_rating(Some(8.0), Some(100), Some(&rated(4.0, 100))), Rated { rating: Some(8.0), votes: Some(200) });
}

#[test]
fn uses_whichever_source_has_a_rating() {
    assert_eq!(merge_rating(Some(7.5), Some(1266), None), Rated { rating: Some(7.5), votes: Some(1266) });
    assert_eq!(merge_rating(None, None, Some(&rated(4.2, 50))), Rated { rating: Some(8.4), votes: Some(50) });
    assert_eq!(merge_rating(None, None, Some(&SecondDetail::default())), Rated::default());
    // (`{}`: neither is there, and neither is written)
    assert_eq!(crate::js::json(&merge_rating(None, None, Some(&SecondDetail::default()))), "{}");
}

// mergePerfumers

#[test]
fn joins_names_without_repeats() {
    assert_eq!(merge_perfumers(Some("Nathalie Lorson"), &strings(&["Nathalie Lorson", "Jane Doe"])).as_deref(), Some("Nathalie Lorson, Jane Doe"));
    assert_eq!(merge_perfumers(None, &strings(&["Jane Doe"])).as_deref(), Some("Jane Doe"));
    assert_eq!(merge_perfumers(None, &[]), None);
}

// --- the answers of the TypeScript (tools/golden/merge.cjs) ---

#[test]
fn keys_every_note_as_the_typescript_does() {
    check(include_str!("../../tests/golden/merge/note_key.json"), 600, |note: &String| note_key(note));
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct TwoSources {
    first: Option<Notes>,
    second: Option<SecondDetail>,
    first_is_guess: bool,
}

#[test]
fn merges_the_notes_of_every_two_sources_as_the_typescript_does() {
    check(include_str!("../../tests/golden/merge/merge_notes.json"), 700, |sources: &TwoSources| {
        merge_notes(sources.first.as_ref(), sources.second.as_ref(), sources.first_is_guess)
    });
}

#[derive(Debug, Deserialize)]
struct TwoLists {
    first: Vec<String>,
    second: Vec<Accord>,
    limit: usize,
}

#[test]
fn merges_the_accords_of_every_two_sources_as_the_typescript_does() {
    check(include_str!("../../tests/golden/merge/merge_accords.json"), 600, |lists: &TwoLists| merge_accords(&lists.first, &lists.second, lists.limit));
}

#[derive(Debug, Deserialize)]
struct TwoRatings {
    rating: Option<f64>,
    votes: Option<i64>,
    second: Option<SecondDetail>,
}

/// A merged rating as the golden file holds it: the 64 bits of the number, so not one may differ.
#[derive(Debug, Deserialize, PartialEq)]
struct MergedRating {
    bits: Option<String>,
    votes: Option<i64>,
}

#[test]
fn merges_the_ratings_of_every_two_sources_as_the_typescript_does() {
    check(include_str!("../../tests/golden/merge/merge_rating.json"), 600, |ratings: &TwoRatings| {
        let Rated { rating, votes } = merge_rating(ratings.rating, ratings.votes, ratings.second.as_ref());
        MergedRating { bits: rating.map(bits), votes }
    });
}

#[derive(Debug, Deserialize)]
struct TwoCredits {
    first: Option<String>,
    second: Vec<String>,
}

#[test]
fn merges_the_perfumers_of_every_two_sources_as_the_typescript_does() {
    check(include_str!("../../tests/golden/merge/merge_perfumers.json"), 400, |credits: &TwoCredits| {
        merge_perfumers(credits.first.as_deref(), &credits.second)
    });
}

// --- what the TypeScript's tests did not say ---

#[test]
fn notes_are_written_as_the_typescript_writes_them() {
    // `other` only when it is there
    assert_eq!(crate::js::json(&first()), r#"{"top":["Bergamot","Pear"],"heart":["Jasmine"],"base":["Musk","Moss"]}"#);
    let flat = Notes { other: Some(strings(&["Vetiver"])), ..Notes::default() };
    assert_eq!(crate::js::json(&flat), r#"{"top":[],"heart":[],"base":[],"other":["Vetiver"]}"#);
    assert_eq!(serde_json::from_str::<Notes>(r#"{"top":[],"heart":[],"base":[],"other":["Vetiver"]}"#).unwrap(), flat);
    let rated = Rated { rating: Some(8.4), votes: Some(50) };
    assert_eq!(crate::js::json(&rated), r#"{"rating":8.4,"votes":50}"#);
}

#[test]
fn a_pyramid_of_the_second_source_becomes_notes_as_it_is() {
    let pyramid = NotePyramid { top: strings(&["Pear"]), heart: vec![], base: strings(&["Musk"]) };
    assert_eq!(Notes::from(pyramid), notes(&["Pear"], &[], &["Musk"]));
}
