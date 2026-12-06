use proptest::prelude::*;
use serde::Deserialize;

use super::*;
use crate::catalog::text_cases::check;

/// A perfume as the tests tell one: `{ name, variant, year, gender }`.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
struct Told {
    name: String,
    variant: Option<String>,
    year: Option<i64>,
    gender: Option<String>,
}

impl Named for Told {
    fn name(&self) -> &str {
        &self.name
    }

    fn variant(&self) -> Option<&str> {
        self.variant.as_deref()
    }

    fn year(&self) -> Option<i64> {
        self.year
    }

    fn gender(&self) -> Option<&str> {
        self.gender.as_deref()
    }
}

/// `one(name, year = null, variant = null)`.
fn one(name: &str, year: Option<i64>, variant: Option<&str>) -> Told {
    Told { name: name.to_owned(), variant: variant.map(str::to_owned), year, gender: None }
}

/// `{ ...perfume, gender }`.
fn worn_by(perfume: Told, gender: &str) -> Told {
    Told { gender: Some(gender.to_owned()), ..perfume }
}

/// `{ match: others[at], unsure: false }`.
fn the(others: &[Told], at: usize) -> Counterpart<'_, Told> {
    Counterpart { matched: Some(&others[at]), unsure: false }
}

/// `{ match: null, unsure }`.
const fn none<'a>(unsure: bool) -> Counterpart<'a, Told> {
    Counterpart { matched: None, unsure }
}

// --- tests/catalog/names.test.ts ---

// which entry of a house is the same perfume

#[test]
fn is_the_one_with_the_same_name_whatever_the_sources_write_beside_it() {
    let others =
        [one("Sauvage", Some(2015), Some("Eau de Toilette")), one("Sauvage", Some(2018), Some("Eau de Parfum")), one("Sauvage Elixir", Some(2021), None)];
    let found = counterpart(&one("Sauvage Eau de Parfum", Some(2018), None), &others);
    assert_eq!(found, the(&others, 1));
    // (`toEqual` takes any perfume that reads the same; it is that very one)
    assert!(std::ptr::eq(found.matched.unwrap(), &others[1]));
    assert_eq!(counterpart(&one("Sauvage Elixir (2021)", None, None), &others), the(&others, 2));
}

#[test]
fn is_none_of_them_for_another_version_or_release_that_is_a_perfume_they_lack() {
    assert_eq!(counterpart(&one("Concentra Eau de Parfum", Some(2018), None), &[one("Concentra", Some(2015), Some("Eau de Toilette"))]), none(false));
    assert_eq!(counterpart(&one("Something Else", Some(2020), None), &[one("Sauvage", Some(2015), None)]), none(false));
    // "Man" and "Woman" are two perfumes
    assert_eq!(counterpart(&one("Reflection Woman", Some(2007), None), &[one("Reflection Man", Some(2006), None)]), none(false));
    assert_eq!(
        counterpart(&worn_by(one("Reflection Woman", Some(2007), None), "female"), &[worn_by(one("Reflection Man", Some(2007), None), "male")]),
        none(false)
    );
}

#[test]
fn is_the_one_named_with_or_without_the_wearer_when_year_and_wearer_are_the_same_on_both_sides() {
    let man = [worn_by(one("Reflection 45 Man", Some(2020), None), "male")];
    assert_eq!(counterpart(&worn_by(one("Reflection 45", Some(2020), None), "male"), &man), the(&man, 0));
    // Not known on one side: not paired
    assert_eq!(counterpart(&one("Reflection 45", Some(2020), None), &man).matched, None);
}

#[test]
fn is_left_open_for_a_namesake_that_differs_in_nothing_but_the_year_the_sources_years_disagree() {
    // One Eau de Parfum, dated 1996 by one source and 2012 by the other
    assert_eq!(
        counterpart(
            &one("Philosykos Eau de Parfum", Some(1996), None),
            &[one("Philosykos", Some(1996), Some("Eau de Toilette")), one("Philosykos", Some(2012), Some("Eau de Parfum"))]
        ),
        none(true)
    );
    assert_eq!(counterpart(&one("Relance", Some(2021), None), &[one("Relance", Some(1975), None)]), none(true));
    assert_eq!(counterpart(&one("Dylan Turquoise", Some(2020), None), &[one("Dylan Turquoise", None, Some("Eau de Toilette"))]), none(true));
}

#[test]
fn is_left_open_when_two_namesakes_fit_equally_well() {
    let twins = [one("Twin Note", Some(2015), Some("Eau de Parfum")), one("Twin Note", Some(2015), Some("Eau de Toilette"))];
    assert_eq!(counterpart(&one("Twin Note", Some(2015), None), &twins), none(true));
}

// a name one letter apart

#[test]
fn is_the_same_perfume_when_both_sources_give_the_same_year() {
    // As the two sources write them
    for (a, b, year) in [
        ("Vanextasy", "Vanexstasy", 2020),
        ("Azzure Oud", "Azzure Aoud", 2024),
        ("Roses Elixir", "Rose Elixir", 2010),
        ("Fiori d'Ambra", "Fiore d'Ambra", 2004),
    ] {
        let other = [one(b, Some(year), None)];
        assert_eq!(counterpart(&one(a, Some(year), None), &other), the(&other, 0), "{a}");
    }
}

#[test]
fn is_another_perfume_without_that_a_year_unknown_or_different() {
    assert_eq!(counterpart(&one("Vanextasy", Some(2020), None), &[one("Vanexstasy", Some(2021), None)]).matched, None);
    assert_eq!(counterpart(&one("Vanextasy", Some(2020), None), &[one("Vanexstasy", None, None)]).matched, None);
    assert_eq!(counterpart(&one("Vanextasy", None, None), &[one("Vanexstasy", Some(2020), None)]).matched, None);
}

#[test]
fn is_another_perfume_when_the_name_is_short_or_a_number_differs() {
    // Guerlain's Liu (1929) and Lui (2017) share their letters; Armaf's iDivo and iDiva are a pair
    assert_eq!(counterpart(&one("Lui", Some(2017), None), &[one("Liu", Some(2017), None)]).matched, None);
    assert_eq!(counterpart(&one("iDiva", Some(2019), None), &[one("iDivo", Some(2019), None)]).matched, None);
    assert_eq!(counterpart(&one("Hersh No 2", Some(2025), None), &[one("Hersh No 1", Some(2025), None)]).matched, None);
    assert_eq!(counterpart(&one("The Only One 2", Some(2019), None), &[one("The Only One", Some(2019), None)]).matched, None);
}

#[test]
fn is_not_weighed_at_all_when_a_namesake_is_there_and_is_left_open_between_two_look_alikes() {
    assert_eq!(
        counterpart(
            &one("Vanextasy", Some(2020), Some("Extrait")),
            &[one("Vanextasy", Some(2020), Some("Eau de Parfum")), one("Vanexstasy", Some(2020), None)]
        ),
        none(false)
    );
    assert_eq!(counterpart(&one("Vanextasy", Some(2020), None), &[one("Vanexstasy", Some(2020), None), one("Vanextazy", Some(2020), None)]), none(true));
}

// the same house

#[test]
fn is_one_written_longer_or_shorter_or_with_its_letters_spaced_differently() {
    assert!(same_brand("Maison Tahité – Officine Creative Profumi", "Maison Tahité"));
    assert!(same_brand("D.S. & Durga", "DS&Durga"));
    assert!(!same_brand("Le Labo", "Lab"));
    assert!(!same_brand("Dior", "Diptyque"));
}

// another form of a perfume

#[test]
fn is_its_name_followed_by_nothing_but_the_form() {
    assert!(form_of("Baccarat Rouge 540 Scented Hair Mist", "Baccarat Rouge 540"));
    assert!(form_of("Philosykos Solid Perfume", "Philosykos"));
    assert!(form_of("Debaser Pocket Perfume", "Debaser"));
    assert!(form_of("Aventus Oil", "Aventus"));
    assert!(form_of("Not a Perfume Hair & Body Mist", "Not a Perfume"));
}

#[test]
fn is_not_a_version_a_flanker_or_another_perfume() {
    assert!(!form_of("Sauvage Parfum", "Sauvage"));
    assert!(!form_of("Sauvage Elixir", "Sauvage"));
    assert!(!form_of("Aventus Cologne", "Aventus"));
    assert!(!form_of("Philosykos Limited Edition", "Philosykos"));
    assert!(!form_of("Oil Fiction", "Oil"));
    assert!(!form_of("Aventus", "Aventus"));
    assert!(!form_of("Body Kouros", "Kouros"));
}

// --- the answers of the TypeScript (tools/golden/names.cjs) ---

#[derive(Debug, Deserialize)]
struct Keyed {
    text: String,
    loose: bool,
}

#[derive(Debug, Deserialize, PartialEq)]
struct Key {
    key: String,
    conc: String,
    year: Option<i64>,
}

#[test]
fn keys_every_name_as_the_typescript_does() {
    check(include_str!("../../tests/golden/names/name_key.json"), 3500, |keyed: &Keyed| {
        let NameKey { key, conc, year } = name_key(&keyed.text, keyed.loose);
        Key { key, conc: conc.to_owned(), year }
    });
}

#[test]
fn keys_every_house_as_the_typescript_does() {
    check(include_str!("../../tests/golden/names/brand_key.json"), 600, |brand: &String| brand_key(brand));
}

#[derive(Debug, Deserialize)]
struct Two {
    a: String,
    b: String,
}

#[test]
fn tells_the_same_house_as_the_typescript_does() {
    check(include_str!("../../tests/golden/names/same_brand.json"), 2000, |two: &Two| same_brand(&two.a, &two.b));
}

#[test]
fn houses_already_normalised_are_told_the_same_way() {
    check(include_str!("../../tests/golden/names/same_brand.json"), 2000, |two: &Two| same_brand_normalized(&normalize_text(&two.a), &normalize_text(&two.b)));
}

#[derive(Debug, Deserialize)]
struct Listed {
    row: Told,
    entries: Vec<Entry>,
}

#[test]
fn links_every_perfume_to_the_entry_the_typescript_links_it_to() {
    check(include_str!("../../tests/golden/names/match_entry.json"), 900, |listed: &Listed| {
        match_entry(&listed.row, &listed.entries).map(|found| listed.entries.iter().position(|entry| std::ptr::eq(entry, found)).unwrap())
    });
}

#[derive(Debug, Deserialize)]
struct Family {
    one: Told,
    others: Vec<Told>,
}

#[derive(Debug, Deserialize, PartialEq)]
struct Found {
    r#match: Option<usize>,
    unsure: bool,
}

#[test]
fn finds_every_counterpart_the_typescript_finds() {
    check(include_str!("../../tests/golden/names/counterpart.json"), 900, |family: &Family| {
        let found = counterpart(&family.one, &family.others);
        Found { r#match: found.matched.map(|matched| family.others.iter().position(|other| std::ptr::eq(other, matched)).unwrap()), unsure: found.unsure }
    });
}

#[derive(Debug, Deserialize)]
struct Form {
    name: String,
    base: String,
}

#[test]
fn tells_every_form_of_a_perfume_as_the_typescript_does() {
    check(include_str!("../../tests/golden/names/form_of.json"), 1000, |form: &Form| form_of(&form.name, &form.base));
}

// --- what the TypeScript's tests did not say ---

#[test]
fn a_perfume_told_by_its_name_alone_is_named_too() {
    let others = [one("Sauvage", Some(2018), Some("Eau de Parfum"))];
    let called = Called { name: "Sauvage Eau de Parfum", year: Some(2018), ..Called::default() };
    assert_eq!(counterpart(&called, &others), the(&others, 0));
    let entries = [Entry { sid: 7, path: "Dior/Sauvage".to_owned(), name: "Sauvage Eau de Parfum".to_owned(), year: Some(2018), gender: None }];
    assert_eq!(match_entry(&called, &entries), Some(&entries[0]));
    assert_eq!(match_entry(&Called { name: "Eau Sauvage", ..called }, &entries), None);
}

#[test]
fn an_entry_is_stored_as_the_typescript_stores_it() {
    // `second_brand.entries` holds these as JSON, and rows written by either are read by both
    let entry = Entry { sid: 12, path: "Dior/Sauvage".to_owned(), name: "Sauvage".to_owned(), year: None, gender: Some("male".to_owned()) };
    let json = r#"{"sid":12,"path":"Dior/Sauvage","name":"Sauvage","year":null,"gender":"male"}"#;
    assert_eq!(crate::js::json(&entry), json);
    assert_eq!(serde_json::from_str::<Entry>(json).unwrap(), entry);
}

/// `nameKey` as the TypeScript writes it: one regular expression after the other on the
/// normalised name. Slow, and plainly the same; the word-by-word reading of this module
/// must give what it gives.
fn key_by_expressions(text: &str, loose: bool) -> Key {
    use std::sync::LazyLock;

    use fancy_regex::Regex;

    static CONCENTRATIONS: LazyLock<[(Regex, &str); 5]> = LazyLock::new(|| {
        [
            (r"\bextrait de parfum\b|\bextrait\b", "extrait"),
            (r"\beau de parfum\b|\bedp\b", "edp"),
            (r"\beau de toilette\b|\bedt\b", "edt"),
            (r"\beau de cologne\b|\bedc\b|\bcologne\b", "edc"),
            (r"\bparfum\b|\bperfume\b(?! oil)", "parfum"),
        ]
        .map(|(expression, id)| (Regex::new(expression).unwrap(), id))
    });
    static GENDER_WORDS: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\b(?:pour homme|pour femme|for men|for women|for him|for her|homme|femme|man|men|woman|women)\b").unwrap());
    static YEAR: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(.+) ((?:19|20)[0-9]{2})$").unwrap());
    let mut s = normalize_text(text);
    let mut conc = "";
    for (expression, id) in CONCENTRATIONS.iter() {
        if expression.is_match(&s).unwrap() {
            if conc.is_empty() {
                conc = id;
            }
            s = expression.replace_all(&s, " ").into_owned();
        }
    }
    if loose {
        s = GENDER_WORDS.replace_all(&s, " ").into_owned();
    }
    s = crate::js::collapse_spaces(crate::js::trim(&s));
    let mut year = None;
    let dated = YEAR.captures(&s).unwrap().map(|found| (found.get(1).unwrap().as_str().to_owned(), found.get(2).unwrap().as_str().parse().ok()));
    if let Some((name, written)) = dated {
        (s, year) = (name, written);
    }
    Key { key: s.replace(' ', ""), conc: conc.to_owned(), year }
}

#[test]
fn the_expressions_of_the_typescript_give_its_keys() {
    // What the made-up names below are compared with is itself known to be right
    check(include_str!("../../tests/golden/names/name_key.json"), 3500, |keyed: &Keyed| key_by_expressions(&keyed.text, keyed.loose));
}

/// The words a made-up name is put together from: those the rules look for, and their parts.
const WORDS: &[&str] = &[
    "eau", "de", "parfum", "toilette", "cologne", "extrait", "edp", "edt", "edc", "perfume", "oil", "pour", "homme", "femme", "for", "men", "women", "him",
    "her", "man", "woman", "sauvage", "x", "45", "2015", "1999", "2100", "19", "20", "intense",
];

proptest! {
    #![proptest_config(ProptestConfig::with_cases(20000))]

    #[test]
    fn a_name_read_word_by_word_has_the_key_the_expressions_give(words in proptest::collection::vec(proptest::sample::select(WORDS), 0..9), loose: bool) {
        let text = words.join(" ");
        let NameKey { key, conc, year } = name_key(&text, loose);
        prop_assert_eq!(Key { key, conc: conc.to_owned(), year }, key_by_expressions(&text, loose));
    }
}
