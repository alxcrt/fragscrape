//! Text normalisation and token weighting shared by indexing and matching.
//!
//! Every search, every match and every stored `search_text` goes through
//! [`normalize_text`], so it is written to be exact first (each step below is one step of
//! the rules the matcher was tuned on, in their order) and then fast: one pass for a plain
//! ASCII name, no allocation beyond the answer, no regular expression.

use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hasher};
use std::sync::LazyLock;

use regex::Regex;
use unicode_normalization::UnicodeNormalization;

use crate::js;

/// Words that carry no identity (packaging, filler).
const STOPWORDS: &[&str] = &[
    "de",
    "du",
    "des",
    "la",
    "le",
    "les",
    "l",
    "d",
    "the",
    "by",
    "and",
    "of",
    "a",
    "an",
    "pour",
    "for",
    "et",
    "en",
    "spray",
    "vaporisateur",
    "vaporizer",
    "vapo",
    "natural",
    "naturel",
    "ml",
    "oz",
    "fl",
    "tester",
];

/// Common on labels but also part of real names ("Mon Paris", "Not a Perfume"): low weight, still searched.
const WEAK_WORDS: &[&str] = &[
    "paris",
    "london",
    "new",
    "york",
    "perfume",
    "perfumes",
    "fragrance",
    "fragrances",
    "parfums",
    "homme",
    "femme",
    "men",
    "women",
    "man",
    "woman",
    "him",
    "her",
];

// Words a product's name carries beside the perfume's own, by what they say. One list for
// the matcher (which version a label means) and for shop offers (which of them are
// another product, prices::own_offers).

/// How strong it is: a label prints it, a catalog entry often leaves it out
const CONCENTRATION: &[&str] = &["eau", "parfum", "toilette", "cologne", "extrait", "edp", "edt", "edc"];
/// Another perfume of the same line
const EDITION: &[&str] = &["elixir", "absolu", "concentree", "concentre", "intense"];
/// The scent as something other than perfume
const FORM: &[&str] = &["hair", "mist", "brume", "cheveux", "body", "lotion", "oil", "deodorant", "aftershave", "after", "shave"];
/// How an edition is marketed
const MARKETING: &[&str] = &["limited", "edition", "collector"];
/// What only a shop's page says, in the languages of the shops listed: the scent as a toiletry...
const TOILETRY: &[&str] = &["deo", "deodorant", "lotion", "aftershave", "shower", "gel", "balm", "soap", "cream"];
/// ...and the perfume sold other than as its retail bottle (a tester, a refill, a set)
const PACK: &[&str] =
    &["tester", "refill", "recharge", "recharges", "nachfullung", "nachfuellung", "set", "sets", "gift", "coffret", "reiseset", "geschenkset"];

/// Words of a live search that make an exact-phrase search fail.
const PACKAGING: &[&str] = &["spray", "vaporisateur", "vaporizer", "vapo", "natural", "naturel", "ml", "oz", "fl", "tester", "edp", "edt", "edc"];

/// What the word lists say of one word: the lists it is in, as bits.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct Word(u8);

impl Word {
    const STOP: u8 = 1;
    const WEAK: u8 = 1 << 1;
    /// Concentration/variant words: useful to pick a variant, weak for identity
    const VARIANT: u8 = 1 << 2;
    const CONCENTRATION: u8 = 1 << 3;
    /// A toiletry or a pack: never the perfume's retail bottle
    const NEVER_THE_BOTTLE: u8 = 1 << 4;
    /// An edition or a form that is neither
    const PERHAPS_ANOTHER: u8 = 1 << 5;
    const PACKAGING: u8 = 1 << 6;

    const fn is(self, list: u8) -> bool {
        self.0 & list != 0
    }

    /// What the word lists say of `token`.
    pub(crate) fn of(token: &str) -> Self {
        // No listed word is longer, and most words of a name are in no list
        if token.len() > 12 {
            return Self(0);
        }
        WORDS.get(token).copied().unwrap_or_default()
    }

    /// [`token_weight`]
    pub(crate) const fn weight(self) -> f64 {
        if self.is(Self::STOP) {
            0.0
        } else if self.is(Self::VARIANT | Self::WEAK) {
            0.3
        } else {
            1.0
        }
    }

    /// [`is_variant_word`]
    pub(crate) const fn is_variant(self) -> bool {
        self.is(Self::VARIANT)
    }

    /// [`is_flanker_word`]
    pub(crate) const fn is_flanker(self) -> bool {
        self.is(Self::VARIANT) && !self.is(Self::CONCENTRATION)
    }
}

/// FNV-1a: the listed words are a few letters long, and nobody chooses them to collide.
struct Fnv(u64);

impl Default for Fnv {
    fn default() -> Self {
        Self(0xcbf2_9ce4_8422_2325)
    }
}

impl Hasher for Fnv {
    fn write(&mut self, bytes: &[u8]) {
        for &byte in bytes {
            self.0 = (self.0 ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3);
        }
    }

    fn finish(&self) -> u64 {
        self.0
    }
}

static WORDS: LazyLock<HashMap<&'static str, Word, BuildHasherDefault<Fnv>>> = LazyLock::new(|| {
    let mut words: HashMap<&'static str, Word, BuildHasherDefault<Fnv>> = HashMap::default();
    let mut list = |listed: &[&'static str], bits: u8| {
        for word in listed {
            words.entry(word).or_default().0 |= bits;
        }
    };
    list(STOPWORDS, Word::STOP);
    list(WEAK_WORDS, Word::WEAK);
    list(CONCENTRATION, Word::VARIANT | Word::CONCENTRATION);
    list(EDITION, Word::VARIANT);
    list(FORM, Word::VARIANT);
    list(MARKETING, Word::VARIANT);
    list(TOILETRY, Word::NEVER_THE_BOTTLE);
    list(PACK, Word::NEVER_THE_BOTTLE);
    list(PACKAGING, Word::PACKAGING);
    for word in EDITION.iter().chain(FORM) {
        let listed = words.entry(word).or_default();
        if !listed.is(Word::NEVER_THE_BOTTLE) {
            listed.0 |= Word::PERHAPS_ANOTHER;
        }
    }
    words
});

/// Whether `\b` counts the byte as part of a word (`\w`): ASCII letters, digits and `_`.
const fn is_word(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

/// Where the white space (`\s*`) that begins at `at` ends. `at` is the start of a character.
fn spaces(text: &str, mut at: usize) -> usize {
    let bytes = text.as_bytes();
    loop {
        match bytes.get(at) {
            Some(b'\t' | b'\n' | 0x0B | 0x0C | b'\r' | b' ') => at += 1,
            Some(byte) if !byte.is_ascii() => match text[at..].chars().next() {
                Some(c) if js::is_space(c) => at += c.len_utf8(),
                _ => return at,
            },
            _ => return at,
        }
    }
}

/// "N°5", "Nº 5" become "no 5": `replace(/\bn\s*[°º]\s*/gi, 'no ')`.
fn number_signs(input: &str) -> Cow<'_, str> {
    if !input.contains(['°', 'º']) {
        return Cow::Borrowed(input);
    }
    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len() + 4);
    let (mut at, mut copied) = (0, 0);
    while at < bytes.len() {
        if matches!(bytes[at], b'n' | b'N') && (at == 0 || !is_word(bytes[at - 1])) {
            let sign = spaces(input, at + 1);
            if let Some(c @ ('°' | 'º')) = input[sign..].chars().next() {
                let end = spaces(input, sign + c.len_utf8());
                out.push_str(&input[copied..at]);
                out.push_str("no ");
                (at, copied) = (end, end);
                continue;
            }
        }
        at += 1;
    }
    out.push_str(&input[copied..]);
    Cow::Owned(out)
}

/// "No.5" becomes "no 5": `replace(/\bno\.\s*(?=\d)/gi, 'no ')`.
fn number_dots(input: &str) -> Cow<'_, str> {
    let bytes = input.as_bytes();
    let mut out = String::new();
    let mut copied = 0;
    for dot in 2..bytes.len() {
        let no = bytes[dot] == b'.' && matches!(bytes[dot - 1], b'o' | b'O') && matches!(bytes[dot - 2], b'n' | b'N');
        // `dot - 2 >= copied`: the "no" is not part of the match before it (it cannot be: that one ends in white space)
        if !no || dot - 2 < copied || (dot > 2 && is_word(bytes[dot - 3])) {
            continue;
        }
        let end = spaces(input, dot + 1);
        if bytes.get(end).is_some_and(u8::is_ascii_digit) {
            out.push_str(&input[copied..dot - 2]);
            out.push_str("no ");
            copied = end;
        }
    }
    if copied == 0 {
        return Cow::Borrowed(input);
    }
    out.push_str(&input[copied..]);
    Cow::Owned(out)
}

/// The steps between those: `normalize('NFKD')`, combining marks dropped, lower case, "&" as
/// " and ", apostrophes dropped.
fn fold(text: &str, out: &mut String) {
    let mut keep = |c: char| match c {
        '&' => out.push_str(" and "),
        '\'' | '’' | '`' | '´' => {}
        _ => out.push(c),
    };
    if text.is_ascii() {
        for byte in text.bytes() {
            keep(byte.to_ascii_lowercase() as char);
        }
        return;
    }
    for c in text.nfkd() {
        match c {
            '\u{300}'..='\u{36f}' => {}
            _ if c.is_ascii() => keep(c.to_ascii_lowercase()),
            // What becomes of Σ at the end of a word does not show: no letter outside ASCII is kept
            _ => c.to_lowercase().for_each(&mut keep),
        }
    }
}

/// Where a size ("100ml", "3.4 fl oz", "50 ML") that begins at the digit at `start` ends:
/// `/\b\d+(?:[.,]\d+)?\s*(?:ml|mls|oz|fl\.?\s*oz|cl|g)\b/`, the `\b` before it already seen to.
fn size_end(text: &str, start: usize) -> Option<usize> {
    let bytes = text.as_bytes();
    let digits = |mut at: usize| {
        while bytes.get(at).is_some_and(u8::is_ascii_digit) {
            at += 1;
        }
        at
    };
    let mut at = digits(start);
    if matches!(bytes.get(at), Some(b'.' | b',')) {
        let fraction = digits(at + 1);
        if fraction > at + 1 {
            at = fraction;
        }
    }
    at = spaces(text, at);
    let unit = |at: usize, unit: &[u8]| bytes.get(at..at + unit.len()).is_some_and(|found| found.eq_ignore_ascii_case(unit));
    let ends = |at: usize| !bytes.get(at).copied().is_some_and(is_word);
    for name in [&b"ml"[..], b"mls", b"oz", b"cl", b"g"] {
        if unit(at, name) && ends(at + name.len()) {
            return Some(at + name.len());
        }
    }
    if unit(at, b"fl") {
        let mut ounce = at + 2;
        if bytes.get(ounce) == Some(&b'.') {
            ounce += 1;
        }
        ounce = spaces(text, ounce);
        if unit(ounce, b"oz") && ends(ounce + 2) {
            return Some(ounce + 2);
        }
    }
    None
}

/// The last steps: sizes dropped (they are packaging, not identity), then letters and
/// digits kept with single spaces between them. ASCII capitals count as their small
/// letters, so a text that needs none of the steps before is read as it is.
fn squash(text: &str, out: &mut String) {
    let bytes = text.as_bytes();
    let start = out.len();
    // `gap`: something was dropped since the last character kept. `in_word`: the character before is one `\b` counts as a word's
    let (mut at, mut gap, mut in_word) = (0, false, false);
    while at < bytes.len() {
        let byte = bytes[at];
        if byte.is_ascii_digit()
            && !in_word
            && let Some(end) = size_end(text, at)
        {
            // A size ends in a letter
            (at, gap, in_word) = (end, true, true);
            continue;
        }
        if byte.is_ascii_alphanumeric() {
            if gap && out.len() > start {
                out.push(' ');
            }
            out.push(byte.to_ascii_lowercase() as char);
            (gap, in_word) = (false, true);
        } else {
            (gap, in_word) = (true, byte == b'_');
        }
        at += 1;
    }
}

thread_local! {
    /// Where a text that needs folding is folded: kept, so only the answer is allocated
    static FOLDED: RefCell<String> = const { RefCell::new(String::new()) };
}

/// [`normalize_text`], written after what `out` holds.
pub(crate) fn normalize_onto(input: &str, out: &mut String) {
    // One look says which steps this text needs: most names need none but the last
    let (mut ascii, mut plain, mut dot) = (true, true, false);
    for &byte in input.as_bytes() {
        ascii &= byte.is_ascii();
        plain &= !matches!(byte, b'&' | b'\'' | b'`');
        dot |= byte == b'.';
    }
    if ascii && plain {
        if dot {
            squash(&number_dots(input), out);
        } else {
            squash(input, out);
        }
        return;
    }
    let text = if ascii { Cow::Borrowed(input) } else { number_signs(input) };
    let text = if dot { number_dots(&text) } else { Cow::Borrowed(&*text) };
    FOLDED.with_borrow_mut(|folded| {
        folded.clear();
        fold(&text, folded);
        squash(folded, out);
    });
}

/// Lowercase, strip accents and punctuation; keep letters, digits and single spaces.
///
/// "N°5", "Nº 5", "No.5" all become "no 5". Sizes such as 100ml, 3.4 fl oz, 50 ML are
/// packaging, not identity, and are left out.
pub fn normalize_text(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    normalize_onto(input, &mut out);
    out
}

/// A word as the matcher compares it: an abbreviated concentration written out, a number
/// word as its digits (so "One Million" matches "1 Million"). The second number says how
/// many of the three are words.
fn written_out(word: &str) -> ([&str; 3], usize) {
    if (3..=5).contains(&word.len()) {
        let digits = match word {
            "edp" => return (["eau", "de", "parfum"], 3),
            "edt" => return (["eau", "de", "toilette"], 3),
            "edc" => return (["eau", "de", "cologne"], 3),
            "one" => "1",
            "two" => "2",
            "three" => "3",
            "four" => "4",
            "five" => "5",
            "six" => "6",
            "seven" => "7",
            "eight" => "8",
            "nine" => "9",
            "ten" => "10",
            _ => word,
        };
        return ([digits, "", ""], 1);
    }
    ([word, "", ""], 1)
}

/// The tokens of a text that is normalised already ([`normalize_text`]).
pub(crate) fn tokens_of(normalized: &str) -> impl Iterator<Item = &str> {
    normalized.split(' ').filter(|word| !word.is_empty()).flat_map(|word| {
        let (words, count) = written_out(word);
        words.into_iter().take(count)
    })
}

/// The words of a text as the matcher compares them: normalised, "edp" as "eau de parfum",
/// "one" as "1".
pub fn tokenize(input: &str) -> Vec<String> {
    tokens_of(&normalize_text(input)).map(str::to_owned).collect()
}

/// Concentration or product-form word ("parfum", "elixir", "mist").
pub fn is_variant_word(token: &str) -> bool {
    Word::of(token).is_variant()
}

/// A variant word that names another product ("elixir", "intense", "hair mist"), unlike a plain
/// concentration, which a label prints and a catalog entry often leaves out.
pub fn is_flanker_word(token: &str) -> bool {
    Word::of(token).is_flanker()
}

/// What a word in a shop's page address says of an offer filed under a perfume.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OtherProduct {
    /// It is not that perfume's bottle, whatever else: a tester, a refill, a set, a
    /// deodorant, a lotion
    Other,
    /// It may be another edition or form ("intense", "elixir", "mist"), or just how this
    /// perfume is sold: the other shops' pages tell (prices::own_offers)
    Perhaps,
}

/// What a word in a shop's page address says of an offer filed under a perfume; `None` when
/// it says nothing. How an edition is marketed ("limited edition") is one of these.
pub fn other_product(token: &str) -> Option<OtherProduct> {
    let word = Word::of(token);
    if word.is(Word::NEVER_THE_BOTTLE) {
        Some(OtherProduct::Other)
    } else if word.is(Word::PERHAPS_ANOTHER) {
        Some(OtherProduct::Perhaps)
    } else {
        None
    }
}

/// How strong a perfume is, as far as offers tell it apart.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Strength {
    /// Eau de toilette, eau de cologne
    Light,
    /// Eau de parfum, parfum, extrait
    Strong,
}

/// Whether `text` has `phrase` as whole words (`/\bphrase\b/`), at a place `allowed` (given
/// what stands before it) lets count.
fn has_words(text: &str, phrase: &str, allowed: impl Fn(&str) -> bool) -> bool {
    let bytes = text.as_bytes();
    let mut from = 0;
    while let Some(found) = text[from..].find(phrase) {
        let (start, end) = (from + found, from + found + phrase.len());
        if (start == 0 || !is_word(bytes[start - 1])) && !bytes.get(end).copied().is_some_and(is_word) && allowed(&text[..start]) {
            return true;
        }
        // The phrases begin with an ASCII letter, so the next byte begins a character
        from = start + 1;
    }
    false
}

/// How strong a text says the perfume is: light (eau de toilette, eau de cologne) or
/// strong (eau de parfum, parfum, extrait); `None` when it says neither or both. Only the
/// two are told apart: shops write "eau de parfum", "parfum" and "extrait" for one
/// another, but an eau de toilette is another product than the parfum of the same name.
/// `text` is normalised words ("edt" already written out, as [`tokenize`] does). A bare
/// "parfum" or "cologne" counts only with `bare`: in a perfume's own version it is the
/// concentration, in a shop's page address it is often just the word for perfume.
pub fn strength(text: &str, bare: bool) -> Option<Strength> {
    let anywhere = |_: &str| true;
    let not_after_eau_de = |before: &str| !before.ends_with("eau de ");
    let light =
        has_words(text, "eau de toilette", anywhere) || has_words(text, "eau de cologne", anywhere) || (bare && has_words(text, "cologne", not_after_eau_de));
    let strong = has_words(text, "eau de parfum", anywhere) || has_words(text, "extrait", anywhere) || (bare && has_words(text, "parfum", not_after_eau_de));
    match (light, strong) {
        (true, false) => Some(Strength::Light),
        (false, true) => Some(Strength::Strong),
        _ => None,
    }
}

/// What a word counts for when texts are compared: nothing for packaging and filler, little
/// for a concentration or a word common on labels, 1 for a word of a name.
pub fn token_weight(token: &str) -> f64 {
    Word::of(token).weight()
}

/// Tokens worth sending to a live search: identity words plus weak name words, no packaging or concentration.
pub fn identity_tokens(input: &str) -> Vec<String> {
    tokens_of(&normalize_text(input))
        .filter(|token| {
            let word = Word::of(token);
            word.weight() == 1.0 || word.is(Word::WEAK)
        })
        .map(str::to_owned)
        .collect()
}

/// Phrase for a live search: the words as written (no digit mapping, small words
/// kept, so "Not a Perfume" and "CK One" search well), minus sizes, packaging and
/// concentration phrases that make exact-phrase search fail.
pub fn search_phrase(input: &str) -> String {
    let normalized = normalize_text(input);
    let words: Vec<&str> = normalized.split(' ').filter(|word| !word.is_empty()).collect();
    let mut out = String::with_capacity(normalized.len());
    let mut at = 0;
    while at < words.len() {
        let phrase = match words[at..] {
            ["eau", "de", "parfum" | "toilette" | "cologne", ..] | ["extrait", "de", "parfum", ..] => 3,
            ["eau", "fraiche", ..] | ["parfum", "intense", ..] => 2,
            _ => 0,
        };
        if phrase > 0 {
            at += phrase;
            continue;
        }
        if !Word::of(words[at]).is(Word::PACKAGING) {
            if !out.is_empty() {
                out.push(' ');
            }
            out.push_str(words[at]);
        }
        at += 1;
    }
    out
}

/// Words in a photo's file name that say nothing about which perfume it is.
fn is_photo_filler(word: &str) -> bool {
    matches!(
        word,
        "eau"
            | "de"
            | "parfum"
            | "parfums"
            | "perfume"
            | "perfumes"
            | "toilette"
            | "cologne"
            | "extrait"
            | "edp"
            | "edt"
            | "edc"
            | "the"
            | "of"
            | "and"
            | "pour"
            | "la"
            | "le"
            | "les"
            | "du"
            | "des"
            | "l"
            | "d"
            | "by"
            | "for"
            | "a"
    )
}

/// The words of a file name, or of a name as a file name would spell it.
fn photo_words(text: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut word = String::new();
    let mut keep = |c: char, words: &mut Vec<String>| {
        if c.is_ascii_lowercase() || c.is_ascii_digit() {
            word.push(c);
        } else if !word.is_empty() {
            words.push(std::mem::take(&mut word));
        }
    };
    for c in text.nfd().filter(|c| !('\u{300}'..='\u{36f}').contains(c)).flat_map(char::to_lowercase) {
        match c {
            'ß' => {
                keep('s', &mut words);
                keep('s', &mut words);
            }
            '&' => {
                keep(' ', &mut words);
                words.push("and".to_owned());
            }
            _ => keep(c, &mut words),
        }
    }
    keep(' ', &mut words);
    words
}

/// The part of a photo's address that names its perfume: "perfumes/66/66dd48_aventus-creed_1200.jpg".
static PHOTO_FILE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i-u:perfumes/[0-9a-f]{2}/[0-9a-f]{6})[-_]([^\n\r\u{2028}\u{2029}]+?)(?:_[0-9]+)?\.(?i-u:jpe?g|png|webp)$").expect("the pattern is valid")
});

/// Whether a photo belongs to a perfume, as far as its file name tells.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Belongs {
    /// The file name has a word of the perfume's name and a word of its house
    Yes,
    /// One of the two (houses are renamed, names misspelt), or a file name that cannot be read
    Partly,
    /// Nothing in common. That photo shows another perfume
    No,
}

/// Whether a photo of the first source belongs to a perfume, judged by its file name.
///
/// The source names every photo after its perfume ("perfumes/66/66dd48_aventus-creed_1200.jpg").
/// Since 28 November 2026 its perfume pages sometimes show another perfume's photo as their
/// main image (a different one on every request), so a photo address is not taken on trust.
/// Checked on the catalog: of 3,972 addresses stored before the decoys began, 3,969 are
/// [`Belongs::Yes`] and 3 [`Belongs::Partly`]; all 26 decoys that had been stored are [`Belongs::No`].
///
/// `path`, `name` and `brand` are the perfume's: its page address at the first source
/// ("Creed/aventus"), when it has one, and its name and house.
pub fn photo_belongs(image: Option<&str>, path: Option<&str>, name: &str, brand: &str) -> Belongs {
    let slug = image.and_then(|image| PHOTO_FILE.captures(image)).map(|file| photo_words(&file[1])).unwrap_or_default();
    // Long file names are cut off, so the last word may be the start of one
    let Some(last) = slug.last() else { return Belongs::Partly };
    let has = |word: &String| {
        slug.contains(word)
            || (word.len() >= 4 && slug.iter().any(|s| s.len() >= 4 && (s.starts_with(word.as_str()) || word.starts_with(s.as_str()))))
            || (last.len() >= 2 && word.starts_with(last.as_str()))
    };
    // The path is the source's own spelling of house and name ("Creed/aventus")
    let mut parts = path.unwrap_or("/").split('/');
    let (path_brand, path_name) = (parts.next().unwrap_or_default(), parts.next().unwrap_or_default());
    let telling = |written: &str, in_path: &str| {
        let mut words = photo_words(written);
        words.extend(photo_words(in_path));
        let all_filler = words.iter().all(|word| is_photo_filler(word));
        words.iter().filter(|word| all_filler || !is_photo_filler(word)).any(has)
    };
    match (telling(name, path_name), telling(brand, path_brand)) {
        (true, true) => Belongs::Yes,
        (false, false) => Belongs::No,
        _ => Belongs::Partly,
    }
}

#[cfg(test)]
#[path = "normalize_test.rs"]
mod tests;
