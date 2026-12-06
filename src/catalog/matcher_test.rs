use std::sync::LazyLock;

use proptest::prelude::*;
use serde::Deserialize;

use super::*;
use crate::catalog::text_cases::{bits, check};

/// A perfume as the tests write one down: `{ brand, name, variant, votes }`.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
struct Perfume {
    brand: String,
    name: String,
    variant: Option<String>,
    votes: Option<i64>,
}

impl Candidate for Perfume {
    fn brand(&self) -> &str {
        &self.brand
    }

    fn name(&self) -> &str {
        &self.name
    }

    fn variant(&self) -> Option<&str> {
        self.variant.as_deref()
    }

    fn votes(&self) -> Option<i64> {
        self.votes
    }
}

/// `{ brand, name }`.
fn of(brand: &str, name: &str) -> Perfume {
    Perfume { brand: brand.to_owned(), name: name.to_owned(), variant: None, votes: None }
}

impl Perfume {
    fn variant(mut self, variant: &str) -> Self {
        self.variant = Some(variant.to_owned());
        self
    }

    fn votes(mut self, votes: i64) -> Self {
        self.votes = Some(votes);
        self
    }
}

fn aventus() -> Perfume {
    of("Creed", "Aventus").votes(8900)
}

fn aventus_cologne() -> Perfume {
    of("Creed", "Aventus Cologne").votes(1609)
}

fn br540_edp() -> Perfume {
    of("Maison Francis Kurkdjian", "Baccarat Rouge 540").variant("Eau de Parfum").votes(5442)
}

fn br540_extrait() -> Perfume {
    of("Maison Francis Kurkdjian", "Baccarat Rouge 540").variant("Extrait de Parfum").votes(3408)
}

fn baccante() -> Perfume {
    of("Alkemia", "Baccante").votes(23)
}

/// `scoreCandidate(text, candidate, 'match')`.
fn matched(text: &str, candidate: &Perfume) -> f64 {
    score_candidate(text, candidate, MatchMode::Match)
}

/// `scoreCandidate(text, candidate, 'autocomplete')`.
fn typed(text: &str, candidate: &Perfume) -> f64 {
    score_candidate(text, candidate, MatchMode::Autocomplete)
}

// --- tests/catalog/matcher.test.ts (its `describe('normalize')` is in normalize_test.rs) ---

// editDistance

#[test]
fn counts_transpositions_as_one_edit() {
    assert_eq!(edit_distance("aventus", "avnetus", 3), 1);
    assert_eq!(edit_distance("sauvage", "suavage", 3), 1);
}

// scoreCandidate

#[test]
fn ranks_prefix_suggestions_with_popularity() {
    let q = "bacc";
    assert!(typed(q, &br540_edp()) > typed(q, &baccante()));
}

#[test]
fn matches_partial_last_words_while_typing() {
    assert!(typed("creed av", &aventus()) > 0.8);
}

#[test]
fn matches_noisy_label_text_with_a_typo() {
    let text = "CREED AVNETUS eau de parfum 100ml vaporisateur spray";
    assert!(matched(text, &aventus()) > 0.8);
    assert!(matched(text, &aventus()) > matched(text, &aventus_cologne()));
}

#[test]
fn picks_the_right_variant_from_label_text() {
    let text = "MAISON FRANCIS KURKDJIAN PARIS BACCARAT ROUGE 540 EXTRAIT DE PARFUM 70ml";
    assert!(matched(text, &br540_extrait()) > matched(text, &br540_edp()));
}

#[test]
fn handles_words_merged_by_ocr() {
    assert!(matched("maison francis kurkdjian baccaratrouge 540", &br540_edp()) > 0.75);
}

#[test]
fn prefers_names_containing_weak_words_when_they_were_typed() {
    let mon_paris = of("Yves Saint Laurent", "Mon Paris").votes(2000);
    let mon_guerlain = of("Guerlain", "Mon Guerlain").votes(3000);
    assert!(typed("mon paris", &mon_paris) > typed("mon paris", &mon_guerlain));
    assert!(matched("one million paco", &of("Rabanne", "1 Million").votes(5000)) > 0.55);
}

#[test]
fn keeps_the_score_nonnegative_when_a_label_has_many_unexplained_words() {
    assert!(matched("CREED AVENTUS amber cedar rose musk jasmine citrus vanilla leather tobacco oud", &aventus()) >= 0.0);
}

#[test]
fn gives_unrelated_text_a_low_score() {
    assert!(matched("asdkjh qwerty", &aventus()) < 0.3);
}

// labels without a readable house

fn loren() -> Perfume {
    of("Al Ambra", "Loren").votes(48)
}

#[test]
fn matches_on_the_name_alone_below_the_level_of_a_label_read_in_full() {
    assert!(matched("Loren", &loren()) > 0.7);
    assert!(matched("Loren", &loren()) < 0.85);
    assert!(matched("Al Ambra Loren", &loren()) > 0.95);
}

#[test]
fn does_not_count_the_words_of_a_missing_house_against_the_perfume() {
    let oud_roses = of("Ahmed Al Maghribi", "Oud & Roses").variant("Eau de Parfum").votes(69);
    let roses_oud = of("Roses are Roses", "Roses & Oud");
    // "Oud & Roses" used to lose to "Roses & Oud": three unread house words against one
    assert!(matched("Oud & Roses", &oud_roses) > matched("Oud & Roses", &roses_oud));
    assert!(matched("OUD & ROSES EXTRAIT DE PARFUM 60 ml", &oud_roses) > matched("OUD & ROSES EXTRAIT DE PARFUM 60 ml", &roses_oud));
}

#[test]
fn prefers_the_name_in_the_labels_word_order() {
    let text = "Bade'e Al Oud Honor & Glory";
    assert!(matched(text, &of("Lattafa", "Honor & Glory").votes(1211)) > matched(text, &of("Lattafa", "Oud for Glory").votes(2782)));
}

#[test]
fn finds_the_perfume_behind_a_misread_or_wrong_house() {
    assert!(matched("Al Anbar Loren", &loren()) > 0.9);
    assert!(matched("Al Anbar Loren", &loren()) > matched("Al Anbar Loren", &of("Al-Muhib", "Anbar")) + 0.2);
    let malachite = of("Al-Jazeera", "Malachite").votes(16);
    assert!(matched("Al Jazeera Perfumes Loren", &loren()) > 0.55);
    assert!(matched("Al Jazeera Perfumes Loren", &malachite) < 0.45);
}

#[test]
fn allows_a_short_house_two_wrong_letters_only_as_it_does_a_single_word() {
    // "Mortal" is two letters from "Montale", but it is a six-letter word
    assert!(matched("Mortal Skin", &of("Montale", "Skin")) < 0.85);
    assert!(matched("Al Amber Black Forest", &of("Al Ambra", "Black Forest")) > 0.9);
}

#[test]
fn reads_initials_as_the_house() {
    assert!(matched("YSL Y", &of("Yves Saint Laurent", "Y").variant("Eau de Parfum")) > 0.9);
}

// a house alone is no match

#[test]
fn stays_under_the_match_level_when_no_word_of_the_name_was_read() {
    assert!(matched("Rayhaan Reef", &of("rayhaan", "Rayhaan Elixir").votes(105)) < 0.55);
    assert!(matched("Rayhaan", &of("rayhaan", "Aquatica").votes(1007)) < 0.55);
    assert!(matched("Al Jazeera Perfumes Zzyzx", &of("Al-Jazeera", "Sidra")) < 0.55);
}

#[test]
fn does_not_take_a_name_that_only_resembles_the_house_for_the_name() {
    assert!(matched("Valentino", &of("Valentino", "Valentina (2011)").votes(900)) < 0.55);
    assert!(matched("Jean Paul Gaultier", &of("Jean Paul Gaultier", "Gaultier² (2005)")) < 0.55);
    assert!(matched("Escentric Molecules", &of("Escentric Molecules", "Molecule 01")) < 0.55);
}

#[test]
fn does_not_find_a_house_through_one_shared_word() {
    // "Dubai" is half of the house "Sense Dubai", and all of the label's own name
    assert!(matched("Dubai Musk", &of("Al Ambra", "Dubai Musk").votes(696)) > matched("Dubai Musk", &of("Sense Dubai", "Musk").votes(10)));
}

#[test]
fn still_matches_a_perfume_named_after_its_house_unless_the_label_names_something_else() {
    let divine = of("Divine", "Divine").variant("Eau de Parfum").votes(300);
    assert!(matched("Divine", &divine) > 0.9);
    assert!(matched("Divine Cherry", &of("Hamidi Oud & Perfumes", "Divine Cherry")) > matched("Divine Cherry", &divine));
    assert!(matched("Reef 33", &of("Reef", "Reef 33").variant("Eau de Parfum")) > 0.95);
    assert!(matched("Bleu de Chanel", &of("Chanel", "Bleu de Chanel").variant("Eau de Parfum")) > 0.95);
}

// versions of one name

fn sauvage() -> Perfume {
    of("Dior", "Sauvage").variant("Eau de Toilette").votes(9000)
}

fn eau_sauvage() -> Perfume {
    of("Dior", "Eau Sauvage").variant("Eau de Toilette").votes(3000)
}

#[test]
fn does_not_ask_for_the_year_the_source_adds_to_a_name() {
    assert!(matched("Dior Homme Intense", &of("Dior", "Dior Homme Intense (2011)")) > 0.95);
}

#[test]
fn lets_a_word_explain_one_word_of_the_label() {
    assert!(matched("Dior Eau Sauvage Eau de Toilette", &eau_sauvage()) > matched("Dior Eau Sauvage Eau de Toilette", &sauvage()));
    assert!(matched("Dior Sauvage Eau de Toilette", &sauvage()) > matched("Dior Sauvage Eau de Toilette", &eau_sauvage()));
}

#[test]
fn takes_a_concentration_word_inside_a_name_as_part_of_the_name() {
    assert!(matched("Eau Sauvage", &eau_sauvage()) > matched("Eau Sauvage", &sauvage()));
    assert!(matched("Sauvage Parfum", &of("Dior", "Sauvage Parfum")) > matched("Sauvage Parfum", &of("Dior", "Sauvage").variant("Eau de Parfum").votes(9000)));
}

#[test]
fn is_not_a_confident_match_for_an_entry_of_another_version() {
    // Only the Eau de Toilette is known: the label must still be looked up, not accepted as it
    assert!(matched("Dior Sauvage Elixir", &sauvage()) < 0.9);
    assert!(matched("Dior Sauvage Eau de Parfum", &sauvage()) < 0.9);
    assert!(matched("Dior Sauvage Eau de Toilette", &sauvage()) > 0.95);
    // An entry that states no concentration is not a different version of what the label prints
    assert!(matched("CREED AVENTUS eau de parfum 100ml", &of("Creed", "Aventus").votes(8900)) > 0.9);
    assert!(matched("Creed Aventus Absolu", &of("Creed", "Aventus").votes(8900)) < 0.9);
}

#[test]
fn keeps_a_typo_in_a_longer_name_ahead_of_the_shorter_name() {
    assert!(
        matched("Tom Ford noir exrteme", &of("Tom Ford", "Noir Extreme").variant("Eau de Parfum"))
            > matched("Tom Ford noir exrteme", &of("Tom Ford", "Noir").variant("Eau de Parfum"))
    );
}

// suggestions while typing

#[test]
fn puts_a_perfume_with_exactly_the_typed_name_before_more_popular_ones_that_only_start_with_it() {
    assert!(
        typed("loren", &of("Al Ambra", "Loren").votes(48)) > typed("loren", &of("Lorenzo Villoresi", "Teint de Neige").variant("Eau de Toilette").votes(817))
    );
}

#[test]
fn orders_a_houses_perfumes_by_popularity_not_by_how_short_their_names_are() {
    assert!(
        typed("lorenzo villoresi", &of("Lorenzo Villoresi", "Teint de Neige").variant("Eau de Toilette").votes(817))
            > typed("lorenzo villoresi", &of("Lorenzo Villoresi", "Yerbamate").votes(401))
    );
}

// rank

fn reefs() -> Vec<Perfume> {
    [33, 21, 29, 19, 31, 11].iter().zip(0..).map(|(n, i)| of("Reef", &format!("Reef {n}")).votes(80 - i)).collect()
}

fn rare_reef() -> Perfume {
    of("Afnan Perfumes", "Rare Reef").votes(420)
}

#[test]
fn offers_a_perfume_with_the_word_in_its_name_next_to_a_house_of_that_name() {
    let rows = [reefs(), vec![rare_reef()]].concat();
    let top = rank("Reef", &rows, MatchMode::Match, 5);
    assert!(top.iter().any(|ranked| ranked.row.name == "Rare Reef"));
    assert!(top[0].score < 0.55);
}

#[test]
fn lets_one_house_fill_only_three_places_when_nothing_but_its_name_was_read() {
    let others = vec![of("Coral", "Blue Reef Lagoon Water"), of("Atoll", "Night Reef Garden Mist")];
    let rows = [reefs(), others].concat();
    let top = rank("Reef", &rows, MatchMode::Match, 5);
    assert_eq!(top.iter().filter(|ranked| ranked.row.brand == "Reef").count(), 3);
    let mut rest: Vec<&str> = top[3..].iter().map(|ranked| ranked.row.brand.as_str()).collect();
    rest.sort_unstable();
    assert_eq!(rest, ["Atoll", "Coral"]);
}

#[test]
fn sorts_by_score_then_popularity_and_cuts_at_the_limit() {
    let rows = [reefs(), vec![rare_reef()]].concat();
    let top = rank("Reef 33", &rows, MatchMode::Match, 2);
    assert_eq!(top.len(), 2);
    assert_eq!(top[0].row.name, "Reef 33");
    // Same score to the last digit: the one more people voted on comes first
    // (`votes: null`, `votes: 0` and no votes at all)
    let twins = [of("Atelier A", "Zafira"), of("Atelier B", "Zafira").votes(0), of("Atelier C", "Zafira")];
    let [a, b, c] = twins.each_ref().map(|twin| matched("Zafira", twin));
    assert_eq!([a, b], [c, c]);
    let tied = rank("Zafira", [twins[0].clone(), twins[1].clone().votes(0), of("Atelier D", "Zafira").votes(0)], MatchMode::Match, 3);
    assert_eq!(tied.len(), 3);
}

#[test]
fn says_which_entries_nothing_but_the_house_supports() {
    let rows = [reefs(), vec![rare_reef()]].concat();
    let top = rank("Reef", &rows, MatchMode::Match, 5);
    assert!(!top.iter().find(|ranked| ranked.row.name == "Rare Reef").unwrap().house_only);
    assert!(top.iter().filter(|ranked| ranked.row.brand == "Reef").all(|ranked| ranked.house_only));
}

// a label that names a distinct edition (`it.each`: one test for each of the four texts)

fn ranks_the_named_edition_first_for(text: &str) {
    let profumo = of("Giorgio Armani", "Armani Code Profumo").votes(1087);
    let code = [
        of("Giorgio Armani", "Armani Code (2004)").variant("Eau de Toilette").votes(1715),
        of("Giorgio Armani", "Armani Code (2021)").variant("Eau de Parfum").votes(651),
        of("Giorgio Armani", "Armani Code (2024)").variant("Eau de Parfum").votes(524),
        profumo,
    ];
    assert!(std::ptr::eq(rank(text, &code, MatchMode::Match, 1)[0].row, &code[3]));
}

#[test]
fn ranks_the_named_edition_first_for_armani_code_profumo_110_ml_edp() {
    ranks_the_named_edition_first_for("Armani Code Profumo 110 ml edp");
}

#[test]
fn ranks_the_named_edition_first_for_giorgio_armani_armani_code_profumo_110_ml_edp() {
    ranks_the_named_edition_first_for("Giorgio Armani Armani Code Profumo 110 ml edp");
}

#[test]
fn ranks_the_named_edition_first_for_giorgio_armani_code_homme_profumo_eau_de_parfum_110_ml() {
    ranks_the_named_edition_first_for("GIORGIO ARMANI Code Homme Profumo - Eau de Parfum 110 ml");
}

#[test]
fn ranks_the_named_edition_first_for_giorgio_armani_code_profumo() {
    ranks_the_named_edition_first_for("Giorgio Armani Code Profumo");
}

// --- the answers of the TypeScript (tools/golden/matcher.cjs) ---

/// The perfumes the cases point into.
static ROWS: LazyLock<Vec<Perfume>> = LazyLock::new(|| serde_json::from_str(include_str!("../../tests/golden/matcher/rows.json")).unwrap());

#[derive(Debug, Deserialize)]
struct Pair {
    a: String,
    b: String,
    max: usize,
}

#[test]
fn measures_every_pair_of_words_as_the_typescript_does() {
    check(include_str!("../../tests/golden/matcher/edit_distance.json"), 2000, |pair: &Pair| edit_distance(&pair.a, &pair.b, pair.max));
}

fn mode(name: &str) -> MatchMode {
    match name {
        "match" => MatchMode::Match,
        "autocomplete" => MatchMode::Autocomplete,
        _ => panic!("no such mode: {name}"),
    }
}

#[derive(Debug, Deserialize)]
struct Asked {
    query: String,
    row: usize,
    mode: String,
}

/// A score as the golden files hold it: the 64 bits of the number, so not one may differ.
#[derive(Debug, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
struct Scored {
    bits: String,
    house_only: bool,
}

impl From<Score> for Scored {
    fn from(score: Score) -> Self {
        Self { bits: bits(score.score), house_only: score.house_only }
    }
}

#[test]
fn scores_every_text_and_perfume_as_the_typescript_does() {
    check(include_str!("../../tests/golden/matcher/score.json"), 6000, |asked: &Asked| -> Scored {
        score_detail(&asked.query, &ROWS[asked.row], mode(&asked.mode)).into()
    });
}

#[test]
fn a_scorer_that_has_scored_other_perfumes_gives_the_same_scores() {
    // What a scorer keeps from one perfume to the next (its buffers) must not show: one
    // scorer for each text, asked for every perfume the cases pair it with, and before
    // each of them for some other perfume
    let mut scorers: HashMap<(String, String), Scorer> = HashMap::new();
    let mut other = 0;
    check(include_str!("../../tests/golden/matcher/score.json"), 6000, |asked: &Asked| -> Scored {
        let scorer = scorers.entry((asked.query.clone(), asked.mode.clone())).or_insert_with(|| Scorer::new(&asked.query, mode(&asked.mode)));
        other = (other + 37) % ROWS.len();
        scorer.score(&ROWS[other]);
        scorer.score(&ROWS[asked.row]).into()
    });
}

#[derive(Debug, Deserialize)]
struct Ranking {
    query: String,
    mode: String,
    limit: usize,
    rows: Vec<usize>,
}

/// One of the ranked: its place in the list that was ranked, and its score.
#[derive(Debug, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
struct Placed {
    row: usize,
    bits: String,
    house_only: bool,
}

/// A perfume that knows its place in the list it is ranked in.
struct At<'a>(usize, &'a Perfume);

impl Candidate for At<'_> {
    fn brand(&self) -> &str {
        &self.1.brand
    }

    fn name(&self) -> &str {
        &self.1.name
    }

    fn variant(&self) -> Option<&str> {
        self.1.variant.as_deref()
    }

    fn votes(&self) -> Option<i64> {
        self.1.votes
    }
}

#[test]
fn ranks_every_list_as_the_typescript_does() {
    check(include_str!("../../tests/golden/matcher/rank.json"), 400, |ranking: &Ranking| -> Vec<Placed> {
        let rows = ranking.rows.iter().enumerate().map(|(place, &row)| At(place, &ROWS[row]));
        rank(&ranking.query, rows, mode(&ranking.mode), ranking.limit)
            .into_iter()
            .map(|ranked| Placed { row: ranked.row.0, bits: bits(ranked.score), house_only: ranked.house_only })
            .collect()
    });
}

// --- what the TypeScript's tests did not say ---

#[test]
fn a_candidate_is_offered_from_the_score_the_typescript_names() {
    // `SHOWN`
    assert_eq!(shown(MatchMode::Autocomplete), 0.4);
    assert_eq!(shown(MatchMode::Match), 0.3);
}

#[test]
fn a_perfume_with_fewer_votes_than_none_has_the_score_javascript_gives_it() {
    // No source says so, but the arithmetic is JavaScript's own: log10 of nothing and of less
    assert_eq!(matched("Creed Aventus", &of("Creed", "Aventus").votes(-1)), 0.0);
    assert!(matched("Creed Aventus", &of("Creed", "Aventus").votes(-5)).is_nan());
    assert_eq!(typed("Creed Aventus", &of("Creed", "Aventus").votes(-1)), f64::NEG_INFINITY);
    // Neither is offered
    let rows = [of("Creed", "Aventus").votes(-5), of("Creed", "Aventus").votes(-1), of("Creed", "Aventus")];
    assert_eq!(rank("Creed Aventus", &rows, MatchMode::Autocomplete, 5).len(), 1);
}

/// `editDistance` as the TypeScript writes it, row by row: slow, and plainly the same.
fn row_by_row(a: &[u16], b: &[u16], max: usize) -> usize {
    if a.len().abs_diff(b.len()) > max {
        return max + 1;
    }
    let mut prev2 = vec![0; b.len() + 1];
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    for i in 1..=a.len() {
        let mut cur = vec![i];
        let mut row_min = i;
        for j in 1..=b.len() {
            let cost = usize::from(a[i - 1] != b[j - 1]);
            let mut v = (prev[j] + 1).min(cur[j - 1] + 1).min(prev[j - 1] + cost);
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                v = v.min(prev2[j - 2] + 1);
            }
            cur.push(v);
            row_min = row_min.min(v);
        }
        if row_min > max {
            return max + 1;
        }
        prev2.clone_from(&prev);
        prev = cur;
    }
    prev[b.len()]
}

/// `tokenSimilarity` as the TypeScript writes it: every pair measured, whatever its letters.
fn similarity_measured(q: &str, c: &str, allow_prefix: bool) -> f64 {
    if q == c {
        return 1.0;
    }
    if allow_prefix && !q.is_empty() && c.starts_with(q) {
        return 0.95;
    }
    if q.len() >= 4 && c.len() >= 4 {
        let d = edit_distance(q, c, 2);
        if d <= 1 {
            return 0.85;
        }
        if d == 2 && q.len().min(c.len()) >= 7 {
            return 0.75;
        }
        if allow_prefix && c.len() > q.len() && edit_distance(q, &c[..q.len()], 1) <= 1 {
            return 0.8;
        }
    }
    0.0
}

/// A word as the matcher compares them (letters and digits), and the same word after a few
/// slips of the hand, or another word altogether.
fn two_plain_words() -> impl Strategy<Value = (String, String)> {
    let word = "[a-e0-2]{0,12}";
    let slips = proptest::collection::vec((0usize..4, any::<prop::sample::Index>(), "[a-e0-2]"), 0..4);
    prop_oneof![
        3 => (word, slips).prop_map(|(word, slips)| {
            let mut other: Vec<char> = word.chars().collect();
            for (kind, at, letter) in slips {
                let letter = letter.chars().next().unwrap_or('a');
                match kind {
                    _ if other.is_empty() => other.push(letter),
                    0 => other.insert(at.index(other.len() + 1), letter),
                    1 => drop(other.remove(at.index(other.len()))),
                    2 => {
                        let place = at.index(other.len());
                        other[place] = letter;
                    }
                    _ if other.len() > 1 => {
                        let first = at.index(other.len() - 1);
                        other.swap(first, first + 1);
                    }
                    _ => {}
                }
            }
            (word, other.into_iter().collect())
        }),
        1 => (word, word),
    ]
}

/// Two words of any letters: accents, and letters that are two units of UTF-16.
fn two_words() -> impl Strategy<Value = (String, String)> {
    prop_oneof![
        3 => two_plain_words(),
        1 => ("[a-cà-ã😀-😂]{0,10}", "[a-cà-ã😀-😂]{0,10}"),
    ]
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(20000))]

    #[test]
    fn the_distance_is_the_one_the_typescript_counts_row_by_row((a, b) in two_words(), max in 0usize..5) {
        let (wide_a, wide_b): (Vec<u16>, Vec<u16>) = (a.encode_utf16().collect(), b.encode_utf16().collect());
        prop_assert_eq!(edit_distance(&a, &b, max), row_by_row(&wide_a, &wide_b, max));
    }

    #[test]
    fn words_within_reach_of_each_other_are_never_ruled_out_by_their_letters((a, b) in two_plain_words(), max in 1u32..3) {
        if distance(a.as_bytes(), b.as_bytes(), max as usize) <= max as usize {
            prop_assert!(can_be_within(letters(&a), letters(&b), max));
        }
    }

    #[test]
    fn two_words_are_as_alike_as_when_every_pair_is_measured((q, c) in two_plain_words(), allow_prefix: bool) {
        prop_assert_eq!(token_similarity(&q, letters(&q), &c, letters(&c), allow_prefix), similarity_measured(&q, &c, allow_prefix));
    }
}
