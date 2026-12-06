use serde_json::json;

use super::super::golden::{Differences, cases};
use super::*;

#[test]
fn the_year_in_a_name_is_the_one_the_typescript_finds() {
    let mut differences = Differences::default();
    for case in cases(include_str!("../../tests/golden/scrapers/extract_year.json")) {
        let input = case["input"].as_str().expect("a name");
        let (cleaned, year) = extract_year(input);
        differences.same(format_args!("{input:?}"), &json!([cleaned, year]), &case["output"]);
    }
    differences.none(3500);
}

#[test]
fn a_name_is_cleaned_as_the_typescript_cleans_it() {
    let mut differences = Differences::default();
    for case in cases(include_str!("../../tests/golden/scrapers/clean_perfume_name.json")) {
        let input = case["input"].as_str().expect("a name");
        differences.same(format_args!("{input:?}"), &json!(clean_perfume_name(input)), &case["output"]);
    }
    differences.none(3500);
}

#[test]
fn a_name_from_an_address_is_processed_as_the_typescript_processes_it() {
    let mut differences = Differences::default();
    for case in cases(include_str!("../../tests/golden/scrapers/process_perfume_name.json")) {
        let input = case["input"].as_str().expect("a name");
        let (name, year) = process_perfume_name(input);
        differences.same(format_args!("{input:?}"), &json!([name, year]), &case["output"]);
    }
    differences.none(3500);
}

#[test]
fn an_address_is_read_as_the_typescript_reads_it() {
    let mut differences = Differences::default();
    for case in cases(include_str!("../../tests/golden/scrapers/parse_perfume_url.json")) {
        let input = case["input"].as_str().expect("an address");
        // Where decodeURIComponent throws, the golden data has the error's message
        let (got, expected) = match parse_perfume_url(input) {
            Ok(Some(parsed)) => (json!({ "brand": parsed.brand, "name": parsed.name, "year": parsed.year }), &case["output"]),
            Ok(None) => (json!(null), &case["output"]),
            Err(err) => (json!(err.message()), &case["error"]),
        };
        differences.same(format_args!("{input:?}"), &got, expected);
    }
    differences.none(700);
}

#[test]
fn a_year_is_taken_from_the_end_of_a_name() {
    assert_eq!(extract_year("Sauvage 2015"), ("Sauvage".to_owned(), Some(2015)));
    assert_eq!(extract_year("Sauvage"), ("Sauvage".to_owned(), None));
    // A year in the middle is found and stays where it is
    assert_eq!(extract_year("No5 1921 Edition"), ("No5 1921 Edition".to_owned(), Some(1921)));
    // The year found is the first, the one cut off the last four digits
    assert_eq!(extract_year("Name 2015 1234"), ("Name 2015".to_owned(), Some(2015)));
    // Not a year: other centuries, and digits that are part of a longer word
    assert_eq!(extract_year("Name 1899"), ("Name 1899".to_owned(), None));
    assert_eq!(extract_year("Name 20155"), ("Name 20155".to_owned(), None));
    assert_eq!(extract_year("Name_2015"), ("Name_2015".to_owned(), None));
}

#[test]
fn the_kind_of_perfume_is_cut_off_a_name_unless_an_article_makes_it_part_of_the_name() {
    assert_eq!(clean_perfume_name("Sauvage Eau de Parfum"), "Sauvage");
    assert_eq!(clean_perfume_name("sauvage EAU DE TOILETTE"), "Sauvage");
    assert_eq!(clean_perfume_name("Sauvage Parfum"), "Sauvage");
    // e.g., keep "Le Parfum" in "Le Mâle Le Parfum" but strip " Eau de Parfum"
    assert_eq!(clean_perfume_name("Le Mâle Le Parfum"), "Le Mâle Le Parfum");
    assert_eq!(clean_perfume_name("Le Mâle Le Parfum Eau de Parfum"), "Le Mâle Le Parfum");
    assert_eq!(clean_perfume_name("La Cologne"), "La Cologne");
    // The article is only looked for at the end of what stands before: any word ending so keeps it
    assert_eq!(clean_perfume_name("Chanel Cologne"), "Chanel Cologne");
    // Two spaces after the article: no longer "article, one space"
    assert_eq!(clean_perfume_name("Le  Parfum"), "Le");
}

#[test]
fn each_word_of_a_name_gets_a_capital_and_small_letters() {
    assert_eq!(clean_perfume_name("bleu DE chanel"), "Bleu De Chanel");
    assert_eq!(clean_perfume_name("élan vital"), "Élan Vital");
    // One letter that is two in capitals, and a capital sigma at a word's end
    assert_eq!(clean_perfume_name("ßtraße"), "SStraße");
    assert_eq!(clean_perfume_name("ΟΔΟΣ"), "Οδος");
    // Words are what single spaces part: two spaces part an empty word
    assert_eq!(clean_perfume_name("a  b"), "A  B");
    // JavaScript sees two halves in a character outside the Basic Multilingual Plane, and
    // neither half has another case
    assert_eq!(clean_perfume_name("𐐨deseret"), "𐐨deseret");
    assert_eq!(clean_perfume_name("𝒜STRAL"), "𝒜stral");
}

#[test]
fn an_address_gives_the_house_the_name_and_the_year() {
    let parsed = parse_perfume_url("https://www.parfumo.com/Perfumes/Jean_Paul_Gaultier/Le_M%C3%A2le_Le_Parfum_2020").expect("an address that can be read");
    assert_eq!(parsed, Some(ParsedUrl { brand: "Jean Paul Gaultier".to_owned(), name: "Le Mâle Le Parfum".to_owned(), year: Some(2020) }));
    assert_eq!(parse_perfume_url("https://www.parfumo.com/Perfumes/Dior"), Ok(None));
    assert_eq!(parse_perfume_url(""), Ok(None));
}

#[test]
fn an_address_with_a_broken_escape_fails_as_decode_uri_component_throws() {
    for url in
        ["https://www.parfumo.com/Perfumes/Dior/100%_Love", "https://www.parfumo.com/Perfumes/Dior%/Love", "https://www.parfumo.com/Perfumes/Dior/%E6%97"]
    {
        let err = parse_perfume_url(url).expect_err("a broken escape");
        assert_eq!(err.message(), "URI malformed", "{url}");
        assert_eq!(err.status(), None, "{url}");
    }
    // An escape beyond the name is never read
    assert!(parse_perfume_url("https://www.parfumo.com/Perfumes/Dior/Sauvage/%").is_ok());
}
