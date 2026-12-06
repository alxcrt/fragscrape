use std::sync::LazyLock;

use proptest::prelude::*;
use regex::Regex;
use serde::Deserialize;

use super::*;
use crate::catalog::text_cases::check;

// --- tests/catalog/normalize.test.ts ---

/// `photoBelongs(image, { path, name, brand })`.
fn belongs(image: Option<&str>, path: &str, name: &str, brand: &str) -> Belongs {
    photo_belongs(image, Some(path), name, brand)
}

#[test]
fn recognises_a_perfumes_own_photo_by_its_file_name() {
    assert_eq!(belongs(Some("perfumes/66/66dd48_aventus-creed_1200.jpg"), "Creed/aventus", "Aventus", "Creed"), Belongs::Yes);
    assert_eq!(
        belongs(
            Some("perfumes/fb/fbeede-tobacco-vanille-eau-de-parfum-tom-ford_1200.jpg"),
            "Tom_Ford/Tobacco_Vanille_Eau_de_Parfum",
            "Tobacco Vanille",
            "Tom Ford"
        ),
        Belongs::Yes
    );
    // accents, apostrophes, one-letter names and file names cut off in the middle of a word
    assert_eq!(
        belongs(Some("perfumes/62/627b65-orpheon-eau-de-parfum-diptyque_1200.jpg"), "Diptyque/orpheon-eau-de-parfum", "Orphéon", "Diptyque"),
        Belongs::Yes
    );
    assert_eq!(
        belongs(Some("perfumes/0b/0bf107-y-eau-de-parfum-yves-saint-laurent_1200.jpg"), "Yves_Saint_Laurent/Y_Eau_de_Parfum", "Y", "Yves Saint Laurent"),
        Belongs::Yes
    );
    assert_eq!(
        belongs(
            Some("perfumes/12/1287ba-la-nuit-de-l-homme-eau-de-toilette-yves-sai_1200.jpg"),
            "Yves_Saint_Laurent/La_Nuit_de_L_Homme_Eau_de_Toilette",
            "La Nuit de L'Homme",
            "Yves Saint Laurent"
        ),
        Belongs::Yes
    );
    assert_eq!(
        belongs(Some("perfumes/19/1985f8_rifaaqat-ume-paris-corner_1200.jpg"), "paris-corner/rifaaqat-ume", "Rifaaqat Ume", "Paris Corner"),
        Belongs::Yes
    );
}

#[test]
fn says_so_when_the_file_name_is_another_perfumes() {
    assert_eq!(belongs(Some("perfumes/0d/0d9e6c-ippi-patchouli-essence-de-parfum-carrement-belle_1200.jpg"), "Creed/aventus", "Aventus", "Creed"), Belongs::No);
    // sharing only "eau de parfum" is nothing in common
    assert_eq!(
        belongs(
            Some("perfumes/d1/d1c626-eternal-solid-blue-eau-de-parfum-risingwave_1200.jpg"),
            "Tom_Ford/Tobacco_Vanille_Eau_de_Parfum",
            "Tobacco Vanille",
            "Tom Ford"
        ),
        Belongs::No
    );
    // nor is a house word that is no name ("Parfums de ...")
    assert_eq!(
        belongs(Some("perfumes/80/800a3d-eau-de-parfum-les-parfums-de-rosine_1200.jpg"), "Parfums_de_Marly/Delina", "Delina", "Parfums de Marly"),
        Belongs::No
    );
    assert_eq!(belongs(Some("perfumes/48/48b07c-embrace-leighton-denny_1200.jpg"), "Byredo/Gypsy_Water_Eau_de_Parfum", "Gypsy Water", "Byredo"), Belongs::No);
}

#[test]
fn is_unsure_when_only_the_name_or_only_the_house_is_in_the_file_name_or_it_cannot_be_read() {
    // a house that was renamed, a name spelt differently
    assert_eq!(
        belongs(Some("perfumes/37/37bfe0_baccarat-luxury-concept-perfumes_1200.jpg"), "fleur-de-grasse/baccarat", "Baccarat", "Fleur de Grasse"),
        Belongs::Partly
    );
    assert_eq!(belongs(Some("perfumes/e6/e66979_aurom-reef_1200.jpg"), "Reef/aurum", "Aurum", "Reef"), Belongs::Partly);
    // another perfume of the same house
    assert_eq!(
        belongs(
            Some("perfumes/49/49a8e0-foxcroft-perfume-solstice-scents_1200.jpg"),
            "Solstice_Scents/Black_Forest_Eau_de_Parfum",
            "Black Forest",
            "Solstice Scents"
        ),
        Belongs::Partly
    );
    assert_eq!(belongs(Some("somewhere/else.jpg"), "Creed/aventus", "Aventus", "Creed"), Belongs::Partly);
    assert_eq!(belongs(None, "Creed/aventus", "Aventus", "Creed"), Belongs::Partly);
}

// --- tests/catalog/matcher.test.ts, `describe('normalize')`: these are this module's ---

#[test]
fn strips_accents_punctuation_and_sizes() {
    assert_eq!(normalize_text("Le Mâle Élixir 125ml"), "le male elixir");
    assert_eq!(normalize_text("L'Homme 3.4 fl oz"), "lhomme");
}

#[test]
fn treats_n_degree_5_and_no_5_alike() {
    assert_eq!(normalize_text("Chanel N°5"), normalize_text("chanel no 5"));
    assert_eq!(normalize_text("No.5"), "no 5");
}

#[test]
fn expands_concentration_abbreviations() {
    assert_eq!(tokenize("Sauvage EDT"), ["sauvage", "eau", "de", "toilette"]);
}

#[test]
fn builds_live_search_phrases_from_the_words_as_written() {
    assert_eq!(search_phrase("CK One"), "ck one");
    assert_eq!(search_phrase("Not a Perfume"), "not a perfume");
    assert_eq!(search_phrase("CREED AVENTUS eau de parfum 100ml vaporisateur spray"), "creed aventus");
    assert_eq!(search_phrase("Sauvage EDT"), "sauvage");
}

#[test]
fn maps_number_words_to_digits() {
    assert_eq!(tokenize("One Million"), ["1", "million"]);
}

#[test]
fn keeps_weak_name_words_for_live_lookups() {
    assert_eq!(identity_tokens("Mon Paris"), ["mon", "paris"]);
    assert_eq!(identity_tokens("Not a Perfume"), ["not", "perfume"]);
}

#[test]
fn keeps_only_identity_words_for_live_lookups() {
    assert_eq!(identity_tokens("CREED AVENTUS eau de parfum 100ml vaporisateur spray"), ["creed", "aventus"]);
}

// --- the answers of the TypeScript (tools/golden/normalize.cjs) ---

#[test]
fn normalises_every_text_as_the_typescript_does() {
    check(include_str!("../../tests/golden/normalize/normalize_text.json"), 4000, |text: &String| normalize_text(text));
}

#[test]
fn tokenises_every_text_as_the_typescript_does() {
    check(include_str!("../../tests/golden/normalize/tokenize.json"), 4000, |text: &String| tokenize(text));
}

#[test]
fn keeps_the_identity_words_of_every_text_as_the_typescript_does() {
    check(include_str!("../../tests/golden/normalize/identity_tokens.json"), 1500, |text: &String| identity_tokens(text));
}

#[test]
fn builds_the_search_phrase_of_every_text_as_the_typescript_does() {
    check(include_str!("../../tests/golden/normalize/search_phrase.json"), 1500, |text: &String| search_phrase(text));
}

/// What the TypeScript says of one word.
#[derive(Debug, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
struct Said {
    is_variant_word: bool,
    is_flanker_word: bool,
    other_product: Option<String>,
    token_weight: f64,
}

#[test]
fn says_of_every_word_what_the_typescript_says() {
    check(include_str!("../../tests/golden/normalize/word.json"), 600, |word: &String| Said {
        is_variant_word: is_variant_word(word),
        is_flanker_word: is_flanker_word(word),
        other_product: other_product(word).map(|other| match other {
            OtherProduct::Other => "other".to_owned(),
            OtherProduct::Perhaps => "perhaps".to_owned(),
        }),
        token_weight: token_weight(word),
    });
}

#[test]
fn the_words_inside_the_crate_say_the_same_as_the_public_ones() {
    check(include_str!("../../tests/golden/normalize/word.json"), 600, |word: &String| {
        let known = Word::of(word);
        Said {
            is_variant_word: known.is_variant(),
            is_flanker_word: known.is_flanker(),
            other_product: other_product(word).map(|other| if other == OtherProduct::Other { "other".to_owned() } else { "perhaps".to_owned() }),
            token_weight: known.weight(),
        }
    });
}

#[derive(Debug, Deserialize)]
struct Spoken {
    text: String,
    bare: bool,
}

#[test]
fn hears_the_strength_of_every_text_as_the_typescript_does() {
    check(include_str!("../../tests/golden/normalize/strength.json"), 2000, |spoken: &Spoken| {
        strength(&spoken.text, spoken.bare).map(|heard| match heard {
            Strength::Light => "light".to_owned(),
            Strength::Strong => "strong".to_owned(),
        })
    });
}

#[derive(Debug, Deserialize)]
struct Photo {
    image: Option<String>,
    path: Option<String>,
    name: String,
    brand: String,
}

#[test]
fn judges_every_photo_as_the_typescript_does() {
    check(include_str!("../../tests/golden/normalize/photo_belongs.json"), 1800, |photo: &Photo| {
        match photo_belongs(photo.image.as_deref(), photo.path.as_deref(), &photo.name, &photo.brand) {
            Belongs::Yes => "yes".to_owned(),
            Belongs::Partly => "partly".to_owned(),
            Belongs::No => "no".to_owned(),
        }
    });
}

// --- what the TypeScript's tests did not say ---

#[test]
fn a_word_javascript_objects_know_is_a_word_like_any_other() {
    // `tokenize('Constructor')` throws in the TypeScript ("Spread syntax requires
    // ...iterable"): it looks the word up in an object, and every object has a
    // `constructor`. No text is refused here for one of its words
    assert_eq!(tokenize("Constructor"), ["constructor"]);
    assert_eq!(identity_tokens("The Constructor EDP"), ["constructor"]);
    assert_eq!(token_weight("constructor"), 1.0);
}

#[test]
fn writes_a_normalised_text_after_what_is_there() {
    let mut text = String::from(" ");
    normalize_onto("Creed  AVENTUS 100ml", &mut text);
    text.push(' ');
    normalize_onto("Élixir & Co", &mut text);
    assert_eq!(text, " creed aventus elixir and co");
    // Nothing kept of a text: nothing written, and no space of its own
    normalize_onto("100 ml", &mut text);
    normalize_onto("°", &mut text);
    assert_eq!(text, " creed aventus elixir and co");
}

#[test]
fn the_words_of_a_normalised_text_are_those_of_tokenize() {
    for text in ["Sauvage EDT", "One Million edp 100ml", "", "edc", "ten one eleven", "CK One"] {
        assert_eq!(tokens_of(&normalize_text(text)).collect::<Vec<_>>(), tokenize(text), "{text}");
    }
    assert_eq!(tokens_of("").count(), 0);
}

/// The steps of the TypeScript's `normalizeText`, each the regular expression it is there:
/// slow, and plainly the same. What is tested here is that the single pass of this module
/// gives what these steps give.
fn step_by_step(input: &str) -> String {
    static SIGN: LazyLock<Regex> = LazyLock::new(|| Regex::new(&format!(r"(?-u:\b)[nN][{0}]*[°º][{0}]*", js::SPACE)).unwrap());
    static DOT: LazyLock<Regex> = LazyLock::new(|| Regex::new(&format!(r"(?-u:\b)[nN][oO]\.[{0}]*", js::SPACE)).unwrap());
    static SIZE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(&format!(r"(?-u:\b)[0-9]+(?:[.,][0-9]+)?[{0}]*(?:ml|mls|oz|fl\.?[{0}]*oz|cl|g)(?-u:\b)", js::SPACE)).unwrap());
    static OTHER: LazyLock<Regex> = LazyLock::new(|| Regex::new("[^a-z0-9]+").unwrap());
    let signs = SIGN.replace_all(input, "no ");
    // `/\bno\.\s*(?=\d)/gi`: the look-ahead is asked of what follows each find
    let mut dots = String::with_capacity(signs.len());
    let mut copied = 0;
    for found in DOT.find_iter(&signs) {
        if signs[found.end()..].starts_with(|c: char| c.is_ascii_digit()) {
            dots.push_str(&signs[copied..found.start()]);
            dots.push_str("no ");
            copied = found.end();
        }
    }
    dots.push_str(&signs[copied..]);
    let plain: String = js::nfkd(&dots).chars().filter(|c| !('\u{300}'..='\u{36f}').contains(c)).collect();
    let lower = plain.to_lowercase().replace('&', " and ").replace(['\'', '’', '`', '´'], "");
    let sized = SIZE.replace_all(&lower, " ");
    let spaced = OTHER.replace_all(&sized, " ");
    js::collapse_spaces(js::trim(&spaced))
}

#[test]
fn the_steps_of_the_typescript_give_its_answers() {
    // The steps above are themselves checked against the TypeScript, so that what the
    // made-up texts below are compared with is known to be right
    check(include_str!("../../tests/golden/normalize/normalize_text.json"), 4000, |text: &String| step_by_step(text));
}

/// The pieces a made-up text is put together from: what the rules look at, and what they must leave alone.
const PIECES: &[&str] = &[
    "a",
    "b",
    "e",
    "g",
    "l",
    "m",
    "n",
    "o",
    "s",
    "z",
    "f",
    "c",
    "N",
    "O",
    "M",
    "L",
    "G",
    "Z",
    "F",
    "C",
    "x",
    "X",
    "0",
    "1",
    "5",
    "9",
    "12",
    " ",
    " ",
    " ",
    "  ",
    "\t",
    "\n",
    "\u{a0}",
    "\u{2009}",
    "\u{1680}",
    "\u{feff}",
    "\u{200b}",
    "°",
    "º",
    ".",
    ",",
    "&",
    "'",
    "’",
    "`",
    "´",
    "-",
    "_",
    "/",
    "(",
    ")",
    "é",
    "É",
    "ß",
    "ı",
    "İ",
    "\u{301}",
    "\u{308}",
    "ﬁ",
    "²",
    "½",
    "１",
    "ｍ",
    "ｌ",
    "＆",
    "я",
    "Σ",
    "ς",
    "ع",
    "香",
    "😀",
    "™",
    "№",
    "K",
    "ml",
    " ml",
    "mls",
    "oz",
    " fl oz",
    "fl.",
    "fl",
    "cl",
    " g",
    "no.",
    "No. ",
    "n°",
    "N º ",
    "edp",
    " eau de parfum",
    "100ml",
    "3.4 fl. oz",
    "1,5",
    "one",
];

fn made_up() -> impl Strategy<Value = String> {
    prop_oneof![
        4 => proptest::collection::vec(proptest::sample::select(PIECES), 0..16).prop_map(|pieces| pieces.concat()),
        1 => any::<String>(),
    ]
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(20000))]

    #[test]
    fn one_pass_gives_what_the_steps_give(text in made_up()) {
        prop_assert_eq!(normalize_text(&text), step_by_step(&text));
    }

    #[test]
    fn a_normalised_text_is_letters_digits_and_single_spaces(text in made_up()) {
        // Letters, digits and single spaces only, none at either end
        let normalized = normalize_text(&text);
        prop_assert!(normalized.bytes().all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b' '));
        prop_assert!(!normalized.starts_with(' ') && !normalized.ends_with(' ') && !normalized.contains("  "));
    }
}
