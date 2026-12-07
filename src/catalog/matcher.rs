//! Matching a free text to catalog entries: what a search finds and what a label means.
//!
//! The rules are those of [`Scorer::score`]. How they are computed is chosen for speed,
//! since every search and every match scores a few hundred entries: the text is tokenised
//! once for all of them, an entry's words are read into buffers that are kept from one
//! entry to the next, every pair of words is compared once (the rules ask for the same
//! pairs again and again), and two words are only measured letter by letter when the
//! letters they are made of leave it possible that they are close.

use std::cmp::Ordering;
use std::collections::HashMap;
use std::ops::Range;

use crate::catalog::normalize::{Word, normalize_onto, tokens_of};
use crate::js;

/// How a text is to be read.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MatchMode {
    /// The text is a prefix being typed (the last word may be partial)
    Autocomplete,
    /// The text is noisy text such as a label read from a photo; extra words are tolerated
    Match,
}

/// What a text is matched against: an entry of the catalog, or a perfume a source names.
pub trait Candidate {
    /// The house.
    fn brand(&self) -> &str;
    /// The perfume's name, as the source writes it.
    fn name(&self) -> &str;
    /// What the source writes beside the name ("Eau de Parfum"), if anything.
    fn variant(&self) -> Option<&str> {
        None
    }
    /// How many people rated it, if known.
    fn votes(&self) -> Option<i64> {
        None
    }
}

impl<T: Candidate + ?Sized> Candidate for &T {
    fn brand(&self) -> &str {
        (**self).brand()
    }

    fn name(&self) -> &str {
        (**self).name()
    }

    fn variant(&self) -> Option<&str> {
        (**self).variant()
    }

    fn votes(&self) -> Option<i64> {
        (**self).votes()
    }
}

/// Words up to this length are measured on the stack.
const SHORT: usize = 47;

/// Fast bounded Damerau-Levenshtein (OSA) distance for internal matching where only
/// `d <= max` matters (returns `> max` otherwise).
fn distance_bounded<T: PartialEq>(mut a: &[T], mut b: &[T], max: usize) -> usize {
    if a.len().abs_diff(b.len()) > max {
        return max + 1;
    }
    // Strip common prefix and suffix (exact for OSA Damerau-Levenshtein)
    let mut prefix = 0;
    let min_len = a.len().min(b.len());
    while prefix < min_len && a[prefix] == b[prefix] {
        prefix += 1;
    }
    a = &a[prefix..];
    b = &b[prefix..];
    let mut a_end = a.len();
    let mut b_end = b.len();
    while a_end > 0 && b_end > 0 && a[a_end - 1] == b[b_end - 1] {
        a_end -= 1;
        b_end -= 1;
    }
    a = &a[..a_end];
    b = &b[..b_end];
    // After stripping common prefix & suffix, distance 0 and 1 are decided in O(1)
    if a.is_empty() || b.is_empty() {
        return a.len().max(b.len());
    }
    if max == 0 {
        return 1;
    }
    if (a.len() == 1 && b.len() == 1) || (a.len() == 2 && b.len() == 2 && a[0] == b[1] && a[1] == b[0]) {
        return 1;
    }
    if max == 1 {
        return 2;
    }
    if b.len() <= SHORT && max < 254 {
        return distance_in_u8(a, b, max, &mut [[0u8; SHORT + 1]; 3]);
    }
    distance(a, b, max)
}

/// The exact distance of [`edit_distance`], row-by-row as the TypeScript counts it.
fn distance<T: PartialEq>(a: &[T], b: &[T], max: usize) -> usize {
    if a.len().abs_diff(b.len()) > max {
        return max + 1;
    }
    if b.len() <= SHORT {
        return distance_in(a, b, max, &mut [[0; SHORT + 1]; 3]);
    }
    let mut rows = vec![0usize; 3 * (b.len() + 1)];
    let (first, rest) = rows.split_at_mut(b.len() + 1);
    let (second, third) = rest.split_at_mut(b.len() + 1);
    distance_in(a, b, max, &mut [first, second, third])
}

/// Banded OSA Damerau-Levenshtein in `u8` stack rows for short words and small `max`.
fn distance_in_u8<T: PartialEq>(a: &[T], b: &[T], max: usize, rows: &mut [[u8; SHORT + 1]; 3]) -> usize {
    let cap = (max + 1) as u8;
    let m = b.len();
    for row in rows.iter_mut() {
        row[..=m].fill(cap);
    }
    let (mut before, mut last, mut current) = (0, 1, 2);
    for (j, cell) in rows[last][..=m.min(max)].iter_mut().enumerate() {
        *cell = j as u8;
    }
    for i in 1..=a.len() {
        let j_lo = i.saturating_sub(max).max(1);
        let j_hi = (i + max).min(m);
        let mut row_min = cap;
        if i <= max {
            rows[current][0] = i as u8;
            row_min = i as u8;
        } else {
            rows[current][0] = cap;
            if j_lo > 1 {
                rows[current][j_lo - 1] = cap;
            }
        }
        if j_hi < m {
            rows[current][j_hi + 1] = cap;
        }
        for j in j_lo..=j_hi {
            let cost = u8::from(a[i - 1] != b[j - 1]);
            let mut value = (rows[last][j].saturating_add(1)).min(rows[last][j - 1].saturating_add(cost)).min(rows[current][j - 1].saturating_add(1));
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                value = value.min(rows[before][j - 2].saturating_add(1));
            }
            let value = value.min(cap);
            rows[current][j] = value;
            row_min = row_min.min(value);
        }
        if usize::from(row_min) > max {
            return max + 1;
        }
        (before, last, current) = (last, current, before);
    }
    usize::from(rows[last][m])
}

/// [`distance`], in three rows that each hold `b.len() + 1` numbers.
fn distance_in<T: PartialEq, R: AsMut<[usize]>>(a: &[T], b: &[T], max: usize, rows: &mut [R; 3]) -> usize {
    // The row before the last, the last row and the one being filled, by their place in `rows`
    let (mut before, mut last, mut current) = (0, 1, 2);
    for (j, cell) in rows[last].as_mut()[..=b.len()].iter_mut().enumerate() {
        *cell = j;
    }
    for i in 1..=a.len() {
        let mut row_min = i;
        rows[current].as_mut()[0] = i;
        for j in 1..=b.len() {
            let cost = usize::from(a[i - 1] != b[j - 1]);
            let above = rows[last].as_mut();
            let mut value = (above[j] + 1).min(above[j - 1] + cost);
            value = value.min(rows[current].as_mut()[j - 1] + 1);
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                value = value.min(rows[before].as_mut()[j - 2] + 1);
            }
            rows[current].as_mut()[j] = value;
            row_min = row_min.min(value);
        }
        if row_min > max {
            return max + 1;
        }
        (before, last, current) = (last, current, before);
    }
    rows[last].as_mut()[b.len()]
}

/// Damerau-Levenshtein (optimal string alignment) distance, bounded for speed: the distance
/// when it is at most `max`, and some number above `max` otherwise. Letters are UTF-16 code
/// units, as the rules were written.
pub fn edit_distance(a: &str, b: &str, max: usize) -> usize {
    if a.is_ascii() && b.is_ascii() {
        return distance(a.as_bytes(), b.as_bytes(), max);
    }
    let (a, b): (Vec<u16>, Vec<u16>) = (a.encode_utf16().collect(), b.encode_utf16().collect());
    distance(&a, &b, max)
}

/// Which letters and digits a word is made of, one bit each.
fn letters(word: &str) -> u64 {
    word.bytes().fold(0, |seen, byte| match byte {
        b'a'..=b'z' => seen | 1 << (byte - b'a'),
        b'0'..=b'9' => seen | 1 << (26 + byte - b'0'),
        _ => seen,
    })
}

/// Whether two words made of these letters can be within `max` edits of each other.
/// Each edit removes at most one distinct letter from `a` and introduces at most one into `b`.
#[inline]
const fn can_be_within(a: u64, b: u64, max: u32) -> bool {
    (a & !b).count_ones() <= max && (b & !a).count_ones() <= max
}

/// Similarity of one query token to one candidate token, 0..1. The letters are those of [`letters`].
fn token_similarity(q: &str, q_letters: u64, c: &str, c_letters: u64, allow_prefix: bool) -> f64 {
    if q == c {
        return 1.0;
    }
    if allow_prefix && !q.is_empty() && c.starts_with(q) {
        return 0.95;
    }
    if q.len() >= 4 && c.len() >= 4 {
        let max = if q.len().min(c.len()) >= 7 { 2 } else { 1 };
        if q.len().abs_diff(c.len()) <= max && can_be_within(q_letters, c_letters, max as u32) {
            let d = distance_bounded(q.as_bytes(), c.as_bytes(), max);
            if d <= 1 {
                return 0.85;
            }
            if max == 2 && d == 2 {
                return 0.75;
            }
        }
        // Typo in the part typed so far, e.g. "avnet" for "aventus"
        if allow_prefix && c.len() > q.len() && (q_letters & !c_letters).count_ones() <= 1 && distance_bounded(q.as_bytes(), &c.as_bytes()[..q.len()], 1) <= 1 {
            return 0.8;
        }
    }
    0.0
}

/// The name without a release year the source appends to tell versions apart
/// ("Dior Homme (2020)"); no bottle prints it. `replace(/\s*\((?:18|19|20)\d{2}\)\s*$/, '')`
fn without_trailing_year(name: &str) -> &str {
    let trimmed = js::trim_end(name);
    let bytes = trimmed.as_bytes();
    let Some(open) = bytes.len().checked_sub(6) else { return name };
    let year = bytes[open] == b'('
        && bytes[open + 5] == b')'
        && matches!(&bytes[open + 1..open + 3], b"18" | b"19" | b"20")
        && bytes[open + 3..open + 5].iter().all(u8::is_ascii_digit);
    if year { js::trim_end(&trimmed[..open]) } else { name }
}

/// Similarity given to a house read with this many wrong letters ("Al Anbar" for "Al Ambra").
const MISREAD_HOUSE: [f64; 3] = [0.95, 0.85, 0.75];

/// The most a perfume can score when the label states a version it is not.
const OTHER_VERSION: f64 = 0.89;

/// A score, and whether nothing but the house supports it (no word of the perfume's own name was found).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Score {
    pub score: f64,
    pub house_only: bool,
}

/// One word of a text: where it is in [`Words::text`], and what is known of it.
#[derive(Debug, Clone, Copy)]
struct Token {
    start: usize,
    end: usize,
    letters: u64,
    word: Word,
}

impl Token {
    const fn len(&self) -> usize {
        self.end - self.start
    }
}

/// The tokens of one or more texts, written one after the other without anything between
/// them: a run of tokens joined is a piece of `text`.
#[derive(Debug, Default)]
struct Words {
    text: String,
    tokens: Vec<Token>,
}

impl Words {
    fn clear(&mut self) {
        self.text.clear();
        self.tokens.clear();
    }

    /// Add the tokens of `input`; which ones they are. `normal` is room to work in.
    fn add(&mut self, input: &str, normal: &mut String) -> Range<usize> {
        let first = self.tokens.len();
        if !input.is_empty() {
            normal.clear();
            normalize_onto(input, normal);
            for token in tokens_of(normal) {
                let start = self.text.len();
                self.text.push_str(token);
                self.tokens.push(Token { start, end: self.text.len(), letters: letters(token), word: Word::of(token) });
            }
        }
        first..self.tokens.len()
    }

    fn word(&self, token: &Token) -> &str {
        &self.text[token.start..token.end]
    }

    /// The tokens `range` joined (`tokens.slice(..).join('')`).
    fn joined(&self, range: Range<usize>) -> &str {
        if range.is_empty() { "" } else { &self.text[self.tokens[range.start].start..self.tokens[range.end - 1].end] }
    }
}

/// How much of some words is found, by weight; `None` when none of them weighs anything.
/// Each word comes as its weight and how well it is found.
fn cover(words: impl Iterator<Item = (f64, f64)>) -> Option<f64> {
    let (mut weight, mut sum) = (0.0, 0.0);
    for (w, found) in words {
        weight += w;
        sum += w * found;
    }
    (weight > 0.0).then(|| sum / weight)
}

/// What is worked out anew for every candidate, in room that is kept.
#[derive(Debug, Default)]
struct Scratch {
    normal: String,
    words: Words,
    /// How similar each word of the text is to each word of the candidate, text word by text word
    sim: Vec<f64>,
    /// How well the text holds each word of the candidate
    best: Vec<f64>,
    /// Which words of the candidate have explained a word of the text
    used: Vec<bool>,
    /// Which words of the text are words of the house
    of_house: Vec<bool>,
    house_words: Vec<usize>,
    /// The text without the words of the house, joined
    own_joined: String,
}

/// Scores candidates against one text.
#[derive(Debug)]
pub struct Scorer {
    mode: MatchMode,
    query: Words,
    /// The words of the text that weigh something
    weighted: Vec<usize>,
    /// The letters the text is made of
    letters: u64,
    scratch: Scratch,
}

impl Scorer {
    /// Read `query` once, to score any number of candidates against it.
    pub fn new(query: &str, mode: MatchMode) -> Self {
        let mut scratch = Scratch::default();
        let mut words = Words::default();
        words.add(query, &mut scratch.normal);
        let weighted = (0..words.tokens.len()).filter(|&i| words.tokens[i].word.weight() > 0.0).collect();
        let letters = words.tokens.iter().fold(0, |all, token| all | token.letters);
        Self { mode, query: words, weighted, letters, scratch }
    }

    /// Score a candidate against the text, 0..1.
    ///
    /// In match mode the perfume's own name is what counts:
    /// - A label often shows no house at all, so a missing house costs a fixed amount, never
    ///   more for a house with a long name.
    /// - A house counts only when it is there as a whole (most of its words, or the whole name
    ///   with up to two wrong letters). One shared word ("Dubai" in "Sense Dubai") is no house.
    /// - A house alone identifies no perfume: such a candidate stays far below the level of a match.
    /// - The name in the label's own word order beats the same words in another order.
    /// - A label that states another version ("Elixir", or "Eau de Parfum" for an entry that is the
    ///   Eau de Toilette) is not a confident match for this one, however well the rest fits.
    pub fn score(&mut self, candidate: &(impl Candidate + ?Sized)) -> Score {
        self.score_with_floor(candidate, None).unwrap_or(Score { score: 0.0, house_only: false })
    }

    /// Score a candidate, returning `None` early when `min_score` is `Some(floor)` (`>= 0.25`)
    /// and no token matches by similarity, merged substring, initials, or misread house.
    fn score_with_floor(&mut self, candidate: &(impl Candidate + ?Sized), min_score: Option<f64>) -> Option<Score> {
        let Self { mode, query, weighted, letters: q_letters, scratch } = self;
        let Scratch { normal, words, sim, best, used, of_house, house_words, own_joined } = scratch;
        let autocomplete = *mode == MatchMode::Autocomplete;

        words.clear();
        let brand = words.add(candidate.brand(), normal);
        let mut name = words.add(without_trailing_year(candidate.name()), normal);
        if name.is_empty() {
            name = words.add(candidate.name(), normal);
        }
        let variant = words.add(candidate.variant().unwrap_or_default(), normal);
        let (q, c) = (&query.tokens[..], &words.tokens[..]);
        let (nq, nc) = (q.len(), c.len());
        if nq == 0 || nc == 0 {
            return min_score.is_none_or(|floor| 0.0 >= floor).then_some(Score { score: 0.0, house_only: false });
        }
        let q_word = |i: usize| query.word(&q[i]);
        let c_word = |j: usize| words.word(&c[j]);
        let c_weight = |j: usize| c[j].word.weight();

        // While typing, a word may be the start of the word meant: the last one, and any of three letters or more
        sim.clear();
        let mut any_sim = false;
        for (i, token) in q.iter().enumerate() {
            let prefix = autocomplete && (i == nq - 1 || token.len() >= 3);
            let text = query.word(token);
            for other in c {
                let s = token_similarity(text, token.letters, words.word(other), other.letters, prefix);
                if s > 0.0 {
                    any_sim = true;
                }
                sim.push(s);
            }
        }
        let sim = |i: usize, j: usize| sim[i * nc + j];
        let q_joined = query.text.as_str();

        // Fast-path reject for ranking when no token pair had similarity > 0
        if !any_sim && min_score.is_some_and(|floor| floor >= 0.25) {
            let any_c_merged = (0..nc).any(|j| c[j].len() >= 5 && c[j].letters & !*q_letters == 0 && q_joined.contains(c_word(j)));
            if !any_c_merged {
                let c_letters = c.iter().fold(0, |all, token| all | token.letters);
                let any_q_merged = q
                    .iter()
                    .enumerate()
                    .any(|(i, token)| token.word.weight() > 0.0 && token.len() >= 5 && token.letters & !c_letters == 0 && words.text.contains(q_word(i)));
                if !any_q_merged {
                    let has_initials = brand.len() >= 3
                        && (0..nq).any(|i| {
                            let qw = q_word(i);
                            qw.len() >= 3
                                && (brand.clone().map(|j| c_word(j).as_bytes()[0]).eq(qw.bytes())
                                    || brand.clone().filter(|&j| c_weight(j) > 0.0).map(|j| c_word(j).as_bytes()[0]).eq(qw.bytes()))
                        });
                    let has_misread_house = if !autocomplete && !has_initials {
                        let house_joined = words.joined(brand.clone());
                        if house_joined.len() >= 5 {
                            let house_letters = c[brand.clone()].iter().fold(0, |all, token| all | token.letters);
                            let sizes = [brand.len(), 1];
                            sizes[..if brand.len() == 1 { 1 } else { 2 }].iter().any(|&size| {
                                size <= nq
                                    && (0..=nq - size).any(|i| {
                                        let read = query.joined(i..i + size);
                                        let tolerance = if read.len().min(house_joined.len()) >= 7 { 2 } else { 1 };
                                        if read.len().abs_diff(house_joined.len()) > tolerance {
                                            return false;
                                        }
                                        let read_letters = q[i..i + size].iter().fold(0, |all, token| all | token.letters);
                                        can_be_within(read_letters, house_letters, tolerance as u32)
                                            && distance_bounded(read.as_bytes(), house_joined.as_bytes(), tolerance) <= tolerance
                                    })
                            })
                        } else {
                            false
                        }
                    } else {
                        false
                    };
                    if !has_initials && !has_misread_house {
                        // With zero matches across all channels, max possible score is 0.16 (autocomplete)
                        // or 0.0704 (match), both strictly below min_score >= 0.25.
                        return None;
                    }
                }
            }
        }

        // A word of the text that is a word of the candidate is the one similar to it by 1
        of_house.clear();
        let mut has_house_word = false;
        if any_sim {
            for i in 0..nq {
                let hit = brand.clone().any(|j| sim(i, j) == 1.0);
                has_house_word |= hit;
                of_house.push(hit);
            }
        } else {
            of_house.resize(nq, false);
        }

        // How well the text holds each word. Words merged or split by OCR, e.g. "baccaratrouge"
        // or "aven tus", are found in the text's words joined
        best.clear();
        best.extend((0..nc).map(|j| {
            let found = if any_sim { (0..nq).fold(0.0, |found, i| f64::max(found, sim(i, j))) } else { 0.0 };
            let merged = found < 0.85 && c[j].len() >= 5 && c[j].letters & !*q_letters == 0 && q_joined.contains(c_word(j));
            if merged { 0.85 } else { found }
        }));
        let best = |j: usize| best[j];

        // The words that make the house: each one once, so a house that repeats a word ("Roses are Roses")
        // is not found through that word alone
        let once = |j: usize| !(brand.start..j).any(|earlier| c_word(earlier) == c_word(j));
        house_words.clear();
        house_words.extend(brand.clone().filter(|&j| c_weight(j) == 1.0 && once(j)));
        if house_words.is_empty() {
            house_words.extend(brand.clone().filter(|&j| c_weight(j) > 0.0 && once(j)));
        }

        // The house in another form: read with a wrong letter or two ("Al Anbar" for "Al Ambra"; compared
        // as a whole, so short words count too), or as its initials ("YSL")
        let mut as_house = 0..0;
        let mut other_form = 0.0;
        if house_words.iter().any(|&j| best(j) < 0.75) {
            let found_initials = if brand.len() >= 3 {
                (0..nq).find(|&i| {
                    let qw = q_word(i);
                    qw.len() >= 3
                        && (brand.clone().map(|j| c_word(j).as_bytes()[0]).eq(qw.bytes())
                            || brand.clone().filter(|&j| c_weight(j) > 0.0).map(|j| c_word(j).as_bytes()[0]).eq(qw.bytes()))
                })
            } else {
                None
            };
            if let Some(at) = found_initials {
                other_form = 0.9;
                as_house = at..at + 1;
            } else if !autocomplete {
                let house_joined = words.joined(brand.clone());
                if house_joined.len() >= 5 {
                    let house_letters = c[brand.clone()].iter().fold(0, |all, token| all | token.letters);
                    let sizes = [brand.len(), 1];
                    for &size in &sizes[..if brand.len() == 1 { 1 } else { 2 }] {
                        let mut i = 0;
                        while i + size <= nq && as_house.is_empty() {
                            let read = query.joined(i..i + size);
                            // The same allowance as for one word: two wrong letters only from seven letters up
                            let tolerance = if read.len().min(house_joined.len()) >= 7 { 2 } else { 1 };
                            if read.len().abs_diff(house_joined.len()) <= tolerance {
                                let read_letters = q[i..i + size].iter().fold(0, |all, token| all | token.letters);
                                if can_be_within(read_letters, house_letters, tolerance as u32) {
                                    let d = distance_bounded(read.as_bytes(), house_joined.as_bytes(), tolerance);
                                    if d <= tolerance {
                                        other_form = MISREAD_HOUSE[d];
                                        as_house = i..i + size;
                                    }
                                }
                            }
                            i += 1;
                        }
                    }
                }
            }
        }
        let house_similarity = |j: usize| f64::max(best(j), other_form);
        let house_found =
            !house_words.is_empty() && house_words.iter().filter(|&&j| house_similarity(j) >= 0.75).count() as f64 / house_words.len() as f64 >= 0.6;

        // How much of the text this perfume explains. A word explains one word: "Sauvage Eau de Toilette"
        // does not explain both "eau" of "Eau Sauvage Eau de Toilette"
        used.clear();
        used.resize(nc, false);
        let c_letters = c.iter().fold(0, |all, token| all | token.letters);
        let has_variant = variant.clone().any(|j| c_weight(j) > 0.0);
        let (mut q_weight, mut q_score, mut named, mut explained, mut other_version) = (0.0, 0.0, 0_u32, 0_u32, false);
        for (i, token) in q.iter().enumerate() {
            let w = token.word.weight();
            if w == 0.0 {
                continue;
            }
            let mut s = if as_house.contains(&i) { other_form } else { 0.0 };
            if any_sim && let Some(same) = (0..nc).find(|&j| sim(i, j) == 1.0 && !used[j]) {
                s = 1.0;
                used[same] = true;
            } else {
                if any_sim {
                    s = (0..nc).map(|j| sim(i, j)).filter(|&similar| similar != 1.0).fold(s, f64::max);
                }
                if s == 0.0 && token.len() >= 5 && token.letters & !c_letters == 0 && words.text.contains(q_word(i)) {
                    s = 0.85;
                }
            }
            q_weight += w;
            q_score += w * s;
            if w == 1.0 {
                named += 1;
                if s >= 0.75 {
                    explained += 1;
                }
            }
            // A version word this entry does not have. A plain concentration counts only against an
            // entry that states its own: most entries state none, and most labels print one
            if s < 0.75 && (token.word.is_flanker() || (has_variant && token.word.is_variant())) {
                other_version = true;
            }
        }
        let query_coverage = if q_weight > 0.0 { q_score / q_weight } else { 0.0 };

        // The perfume's own words, found in text that is not the house's name. A perfume named after
        // its house ("Divine" by Divine) is the one meant only when the text names nothing else
        let own_word = |j: usize| !brand.clone().any(|house| c_word(house) == c_word(j));
        let own = if !has_house_word {
            // When no query token is a house word, `found_alone(j)` is identical to `best(j)`
            cover(name.clone().filter(|&j| own_word(j)).map(|j| (c_weight(j), best(j))))
        } else {
            own_joined.clear();
            let mut own_letters = 0u64;
            for i in 0..nq {
                if !of_house[i] {
                    own_joined.push_str(q_word(i));
                    own_letters |= q[i].letters;
                }
            }
            let own_text = own_joined.as_str();
            let found_alone = |j: usize| {
                let found = (0..nq).filter(|&i| !of_house[i]).fold(0.0, |found, i| f64::max(found, sim(i, j)));
                let merged = found < 0.85 && c[j].len() >= 5 && c[j].letters & !own_letters == 0 && own_text.contains(c_word(j));
                if merged { 0.85 } else { found }
            };
            cover(name.clone().filter(|&j| own_word(j)).map(|j| (c_weight(j), found_alone(j))))
        }
        .unwrap_or_else(|| {
            let whole = cover(name.clone().map(|j| (c_weight(j), best(j))))
                .unwrap_or_else(|| name.clone().fold(0.0, |sum, j| sum + best(j)) / name.len().max(1) as f64);
            whole * if named > 0 { f64::from(explained) / f64::from(named) } else { 1.0 }
        });

        let votes = candidate.votes().unwrap_or(0);
        let popularity = if votes == 0 {
            0.0
        } else if votes >= 9999 {
            1.0
        } else {
            js::min(js::log10(votes as f64 + 1.0), 4.0) / 4.0
        };
        let round = |score: f64| js::min(1.0, js::round(score * 1000.0) / 1000.0);
        let house_only = own < 0.25;

        if autocomplete {
            // Typing: every typed word must match, the rest of the name may still be missing.
            // With only a house typed, all its perfumes are equally complete: popularity orders them
            let candidate_coverage = if house_only && house_found { 0.5 } else { cover((0..nc).map(|j| (c_weight(j), best(j)))).unwrap_or(0.0) };
            let base = 0.9 * query_coverage + 0.1 * candidate_coverage;
            let brand = if house_found && candidate_coverage > 0.5 { 1.0 } else { 0.0 };
            // The typed text is a perfume's whole name: it goes before perfumes that merely start with it
            let whole_name = if name.len() == nq && name.zip(0..nq).all(|(j, i)| sim(i, j) == 1.0) { 1.0 } else { 0.0 };
            let score = round(0.78 * base + 0.06 * brand + 0.16 * popularity + 0.08 * whole_name);
            return min_score.is_none_or(|floor| score >= floor).then_some(Score { score, house_only });
        }

        // The words appear in the text together and in this order (small words and typos aside)
        let together = |words: Range<usize>| {
            let count = words.clone().filter(|&j| c_weight(j) > 0.0).count();
            if count < 2 {
                return true;
            }
            (0..(weighted.len() + 1).saturating_sub(count))
                .any(|at| words.clone().filter(|&j| c_weight(j) > 0.0).zip(&weighted[at..]).all(|(j, &i)| sim(i, j) >= 0.75))
        };

        // Label text: the perfume's own words must all be present; extra label words are noise
        let name_found = own * if together(name.clone()) { 1.0 } else { 0.93 };
        let house = if house_found { cover(brand.clone().map(|j| (c_weight(j), house_similarity(j)))).unwrap_or(1.0) } else { 0.0 };
        // The concentration picks between versions of one perfume, and only when the label states one
        // ("Eau" in "Eau Sauvage" is part of that name, not a concentration)
        let stated = (0..nq).any(|i| q[i].word.is_variant() && !name.clone().any(|j| sim(i, j) == 1.0));
        let variant_found = if stated {
            cover(variant.clone().map(|j| (c_weight(j), best(j)))).map_or(0.5, |found| found * if together(variant.clone()) { 1.0 } else { 0.5 })
        } else {
            1.0
        };
        let candidate_coverage = 0.7 * name_found + 0.22 * house + 0.08 * variant_found;
        let base = 0.7 * candidate_coverage + 0.3 * query_coverage;
        let brand = if house_found && name_found >= 0.6 { 1.0 } else { 0.0 };
        let unexplained = 0.05 * f64::from(named - explained);
        // Popularity is only a tie-breaker here
        let score = round(js::max(0.0, 0.9 * base + 0.08 * brand + 0.02 * popularity - unexplained));
        let score = if other_version { js::min(score, OTHER_VERSION) } else { score };
        min_score.is_none_or(|floor| score >= floor).then_some(Score { score, house_only })
    }
}

/// Score a candidate against free text, 0..1 ([`Scorer::score`]). For more than one
/// candidate, make a [`Scorer`] and ask it for each.
pub fn score_detail(query: &str, candidate: &(impl Candidate + ?Sized), mode: MatchMode) -> Score {
    Scorer::new(query, mode).score(candidate)
}

/// The score of [`score_detail`] alone.
pub fn score_candidate(query: &str, candidate: &(impl Candidate + ?Sized), mode: MatchMode) -> f64 {
    score_detail(query, candidate, mode).score
}

/// The score from which a candidate is offered at all.
pub const fn shown(mode: MatchMode) -> f64 {
    match mode {
        MatchMode::Autocomplete => 0.4,
        MatchMode::Match => 0.3,
    }
}

/// Most entries of one house, among those offered, that only the house speaks for.
const HOUSE_ONLY_SHARE: usize = 3;

/// A candidate with its score.
#[derive(Debug, Clone, PartialEq)]
pub struct Ranked<T> {
    pub row: T,
    pub score: f64,
    pub house_only: bool,
}

/// The best candidates for a text, best first.
/// For label text, a house with many perfumes cannot fill the whole list with entries that
/// only its name supports: after three of them the other candidates get their turn.
pub fn rank<T: Candidate>(query: &str, rows: impl IntoIterator<Item = T>, mode: MatchMode, limit: usize) -> Vec<Ranked<T>> {
    if limit == 0 {
        return Vec::new();
    }
    let threshold = shown(mode);
    let mut scorer = Scorer::new(query, mode);
    let mut scored: Vec<(usize, Ranked<T>)> = rows
        .into_iter()
        .enumerate()
        .filter_map(|(idx, row)| {
            let Score { score, house_only } = scorer.score_with_floor(&row, Some(threshold))?;
            Some((idx, Ranked { row, score, house_only }))
        })
        .collect();
    let cmp = |a: &(usize, Ranked<T>), b: &(usize, Ranked<T>)| {
        b.1.score
            .partial_cmp(&a.1.score)
            .unwrap_or(Ordering::Equal)
            .then_with(|| b.1.row.votes().unwrap_or(0).cmp(&a.1.row.votes().unwrap_or(0)))
            .then_with(|| a.0.cmp(&b.0))
    };
    if mode == MatchMode::Autocomplete {
        if scored.len() > limit {
            scored.select_nth_unstable_by(limit, cmp);
            scored.truncate(limit);
        }
        scored.sort_unstable_by(cmp);
        return scored.into_iter().map(|(_, ranked)| ranked).collect();
    }
    // Equal ones stay in the order they came in
    scored.sort_unstable_by(cmp);
    let mut first = Vec::with_capacity(scored.len().min(limit));
    let mut later = Vec::new();
    let mut per_house: HashMap<String, usize> = HashMap::new();
    let mut norm_buf = String::new();
    let mut key_buf = String::new();
    for (_, ranked) in scored {
        if !ranked.house_only {
            first.push(ranked);
            if first.len() == limit {
                return first;
            }
            continue;
        }
        norm_buf.clear();
        normalize_onto(ranked.row.brand(), &mut norm_buf);
        key_buf.clear();
        for (i, tok) in tokens_of(&norm_buf).enumerate() {
            if i > 0 {
                key_buf.push(' ');
            }
            key_buf.push_str(tok);
        }
        let seen = if let Some(seen) = per_house.get_mut(key_buf.as_str()) { seen } else { per_house.entry(key_buf.clone()).or_insert(0) };
        if *seen >= HOUSE_ONLY_SHARE {
            if later.len() < limit {
                later.push(ranked);
            }
        } else {
            *seen += 1;
            first.push(ranked);
            if first.len() == limit {
                return first;
            }
        }
    }
    first.extend(later.into_iter().take(limit - first.len()));
    first
}

#[cfg(test)]
#[path = "matcher_test.rs"]
mod tests;
