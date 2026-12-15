//! Names: when two entries, each from one of the sources, are the same perfume.
//!
//! The sources write names differently (the concentration in the name or beside it, a
//! release year after it, "pour Homme" or "Man"), and houses too ("Kilian", "By Kilian").
//! Everything here is strict on purpose: a wrong pairing would merge two perfumes' data,
//! while a missed one only leaves a perfume with one source.

use std::borrow::Cow;
use std::cell::OnceCell;

use serde::{Deserialize, Serialize};

use crate::catalog::matcher::edit_distance;
use crate::catalog::normalize::normalize_text;

/// A perfume as the second source's listing of its house has it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    pub sid: i64,
    pub path: String,
    pub name: String,
    pub year: Option<i64>,
    pub gender: Option<String>,
}

/// What a perfume is told by: its name (with what the source writes beside it), release year and wearer.
pub trait Named {
    /// The perfume's name, as the source writes it.
    fn name(&self) -> &str;
    /// What the source writes beside the name ("Eau de Parfum"), if anything.
    fn variant(&self) -> Option<&str> {
        None
    }
    /// The year it came out, when the source says.
    fn year(&self) -> Option<i64>;
    /// "male", "female" or "unisex", when the source says.
    fn gender(&self) -> Option<&str>;
}

impl<T: Named + ?Sized> Named for &T {
    fn name(&self) -> &str {
        (**self).name()
    }

    fn variant(&self) -> Option<&str> {
        (**self).variant()
    }

    fn year(&self) -> Option<i64> {
        (**self).year()
    }

    fn gender(&self) -> Option<&str> {
        (**self).gender()
    }
}

/// A perfume told by these alone: for one that is no entry of anything yet (an answer of a search).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Called<'a> {
    pub name: &'a str,
    pub variant: Option<&'a str>,
    pub year: Option<i64>,
    pub gender: Option<&'a str>,
}

impl Named for Called<'_> {
    fn name(&self) -> &str {
        self.name
    }

    fn variant(&self) -> Option<&str> {
        self.variant
    }

    fn year(&self) -> Option<i64> {
        self.year
    }

    fn gender(&self) -> Option<&str> {
        self.gender
    }
}

/// Identity of a perfume name ([`name_key`]).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct NameKey {
    /// The name's letters and digits
    pub key: String,
    /// The concentration it states: "extrait", "edp", "edt", "edc", "parfum", or "" for none
    pub conc: &'static str,
    /// A release year written after the name
    pub year: Option<i64>,
}

/// The words of a normalised name, where a word that has been set aside leaves a gap: what
/// stood on either side of it is not side by side.
struct Slots<'a>(Vec<Option<&'a str>>);

impl Slots<'_> {
    /// Whether `phrase` stands at `at`, word for word.
    fn has(&self, at: usize, phrase: &[&str]) -> bool {
        self.0.get(at..at + phrase.len()).is_some_and(|words| words.iter().zip(phrase).all(|(word, wanted)| *word == Some(*wanted)))
    }

    /// Set aside every run of words `found` finds (it says how many words stand at a place,
    /// 0 for none), left to right. Whether there was one.
    fn set_aside(&mut self, found: impl Fn(&Self, usize) -> usize) -> bool {
        let (mut at, mut any) = (0, false);
        while at < self.0.len() {
            let count = found(self, at);
            self.0[at..at + count].fill(None);
            any |= count > 0;
            at += count.max(1);
        }
        any
    }
}

/// The ways a concentration is written, and what each is called in a [`NameKey`]. Each
/// function says how many words of that concentration stand at a place.
const CONCENTRATIONS: [(fn(&Slots<'_>, usize) -> usize, &str); 5] = [
    (
        |words, at| {
            if words.has(at, &["extrait", "de", "parfum"]) { 3 } else { usize::from(words.has(at, &["extrait"])) }
        },
        "extrait",
    ),
    (
        |words, at| {
            if words.has(at, &["eau", "de", "parfum"]) { 3 } else { usize::from(words.has(at, &["edp"])) }
        },
        "edp",
    ),
    (
        |words, at| {
            if words.has(at, &["eau", "de", "toilette"]) { 3 } else { usize::from(words.has(at, &["edt"])) }
        },
        "edt",
    ),
    (
        |words, at| {
            if words.has(at, &["eau", "de", "cologne"]) { 3 } else { usize::from(words.has(at, &["edc"]) || words.has(at, &["cologne"])) }
        },
        "edc",
    ),
    (
        // A "perfume oil" is no parfum
        |words, at| {
            let oil = matches!(words.0.get(at + 1), Some(Some(next)) if next.starts_with("oil"));
            usize::from(words.has(at, &["parfum"]) || (words.has(at, &["perfume"]) && !oil))
        },
        "parfum",
    ),
];

/// How many words for the wearer stand at a place.
fn gender_words(words: &Slots<'_>, at: usize) -> usize {
    const TWO: [[&str; 2]; 6] = [["pour", "homme"], ["pour", "femme"], ["for", "men"], ["for", "women"], ["for", "him"], ["for", "her"]];
    if TWO.iter().any(|phrase| words.has(at, phrase)) {
        2
    } else {
        usize::from(matches!(words.0[at], Some("homme" | "femme" | "man" | "men" | "woman" | "women")))
    }
}

/// Identity of a perfume name: letters and digits only, without the concentration
/// ("Eau de Parfum") and a trailing release year, which the sources write differently.
/// With `loose`, words for the wearer ("pour Homme", "Man") are set aside too.
pub fn name_key(text: &str, loose: bool) -> NameKey {
    let normalized = normalize_text(text);
    let mut words = Slots(normalized.split(' ').filter(|word| !word.is_empty()).map(Some).collect());
    let mut conc = "";
    for (written, id) in CONCENTRATIONS {
        if words.set_aside(written) && conc.is_empty() {
            conc = id;
        }
    }
    if loose {
        words.set_aside(gender_words);
    }
    let mut left: Vec<&str> = words.0.into_iter().flatten().collect();
    let mut year = None;
    if let [_, .., last] = left[..]
        && let [b'1', b'9', tens, ones] | [b'2', b'0', tens, ones] = last.as_bytes()
        && tens.is_ascii_digit()
        && ones.is_ascii_digit()
    {
        year = last.parse().ok();
        left.pop();
    }
    NameKey { key: left.concat(), conc, year }
}

fn brand_words(normalized: &str) -> impl Iterator<Item = &str> + Clone {
    normalized.split(' ').filter(|word| !word.is_empty() && *word != "and")
}

/// A house's name as its letters and digits alone, "and" left out: "DS&Durga" and "D.S. & Durga" are "dsdurga".
pub fn brand_key(brand: &str) -> String {
    brand_words(&normalize_text(brand)).collect()
}

/// Whether two spellings name the same brand: every word of the shorter one is a word of
/// the longer one ("Kilian" and "By Kilian", "Rabanne" and "Paco Rabanne"). Parts of
/// words do not count: "Lab" is not "Le Labo". The same letters spaced or dotted
/// differently are one spelling ("D.S. & Durga" and "DS&Durga").
pub fn same_brand(a: &str, b: &str) -> bool {
    same_brand_normalized(&normalize_text(a), &normalize_text(b))
}

/// [`same_brand`] for names that are normalised already ([`normalize_text`]).
pub(crate) fn same_brand_normalized(a: &str, b: &str) -> bool {
    let (a, b) = (brand_words(a), brand_words(b));
    // Of two that are as long, the first is the shorter
    let (short, long) = if a.clone().count() <= b.clone().count() { (a, b) } else { (b, a) };
    short.clone().next().is_some()
        && (short.clone().all(|word| long.clone().any(|other| other == word)) || short.flat_map(str::bytes).eq(long.flat_map(str::bytes)))
}

/// Names that are the same but for the year: how far apart the years the sources give may
/// be for the two to be one perfume still.
const SAME_NAME_YEAR_SLACK: u64 = 5;

/// A perfume as the rules below see it: its name's identity, strictly and with the wearer
/// set aside, and what else it is told by.
struct Told<'a> {
    text: Cow<'a, str>,
    strict: NameKey,
    loose: OnceCell<NameKey>,
    year: Option<i64>,
    gender: Option<&'a str>,
}

impl<'a> Told<'a> {
    fn new(text: Cow<'a, str>, year: Option<i64>, gender: Option<&'a str>) -> Self {
        // A year of 0 or a wearer of "" is none
        Self { strict: name_key(&text, false), loose: OnceCell::new(), text, year, gender: gender.filter(|gender| !gender.is_empty()) }
    }

    fn key(&self, loose: bool) -> &NameKey {
        if loose { self.loose.get_or_init(|| name_key(&self.text, true)) } else { &self.strict }
    }
}

/// The name and what stands beside it, as one text.
fn told<'a>(perfume: &'a (impl Named + ?Sized)) -> Told<'a> {
    let text = match perfume.variant() {
        Some(variant) => Cow::Owned(format!("{} {variant}", perfume.name())),
        None => Cow::Borrowed(perfume.name()),
    };
    Told::new(text, perfume.year(), perfume.gender())
}

/// Which of `entries` (by its place among them) is the perfume `row`, by the rules of [`match_entry`].
fn match_told(row: &Told<'_>, entries: &[&Told<'_>]) -> Option<usize> {
    // None: no entry has this name. Some(None): some do, but none is this perfume.
    let attempt = |loose: bool| -> Option<Option<usize>> {
        let want = row.key(loose);
        if want.key.is_empty() {
            return None;
        }
        // Without a year of its own, the one written after its name
        let year = row.year.or(want.year);
        let same: Vec<(usize, &Told<'_>, &NameKey)> =
            entries.iter().enumerate().map(|(at, entry)| (at, *entry, entry.key(loose))).filter(|(_, _, key)| key.key == want.key).collect();
        if same.is_empty() {
            return None;
        }
        type Same<'s, 't> = (usize, &'s Told<'t>, &'s NameKey);
        // How many years apart the two are, when both have a year
        let gap = |(_, entry, key): &Same<'_, '_>| match (year, entry.year.or(key.year)) {
            (Some(year), Some(other)) if year != 0 && other != 0 => Some(year.abs_diff(other)),
            _ => None,
        };
        // The only one, or the only one of the very same year
        let one = |list: Vec<&Same<'_, '_>>| -> Option<usize> {
            if let [only] = list[..] {
                return Some(only.0);
            }
            let mut exact_year = list.iter().filter(|entry| gap(entry) == Some(0));
            match (exact_year.next(), exact_year.next()) {
                (Some(only), None) => Some(only.0),
                _ => None,
            }
        };
        let near: Vec<&Same<'_, '_>> = same.iter().filter(|entry| gap(entry).unwrap_or(9) <= 1).collect();
        let unstated = |entry: &Same<'_, '_>| entry.2.conc.is_empty() || want.conc.is_empty();
        if loose {
            let gendered = || near.iter().copied().filter(|(_, entry, _)| row.gender.is_none() || entry.gender.is_none() || entry.gender == row.gender);
            let exact: Vec<_> = gendered().filter(|entry| entry.2.conc == want.conc).collect();
            return Some(one(if exact.is_empty() { gendered().filter(|entry| unstated(entry)).collect() } else { exact }));
        }
        if !near.is_empty() {
            let exact: Vec<_> = near.iter().copied().filter(|entry| entry.2.conc == want.conc).collect();
            if !exact.is_empty() {
                return Some(one(exact));
            }
            // When the source also lists this concentration by name (for another year), an
            // entry that leaves it unstated is the other concentration, unless it is from the
            // very same year: an Eau de Parfum of 2005 is not the unlabelled original of 2004
            let listed_by_name = !want.conc.is_empty() && same.iter().any(|entry| entry.2.conc == want.conc);
            let unlabelled: Vec<_> = near.iter().copied().filter(|entry| unstated(entry) && (!listed_by_name || gap(entry) == Some(0))).collect();
            if !unlabelled.is_empty() {
                return Some(one(unlabelled));
            }
        }
        Some(one(same.iter().filter(|entry| entry.2.conc == want.conc && gap(entry).unwrap_or(0) <= SAME_NAME_YEAR_SLACK).collect()))
    };
    // Wearer words are set aside only when nothing has the exact name: entries with the
    // exact name that were turned down must not come back through the looser comparison
    attempt(false).unwrap_or_else(|| attempt(true).flatten())
}

/// The counterpart of a catalog perfume among a brand's entries, or `None`.
///
/// Names must be equal. Among entries with the same name, the one from the same release
/// (year within one) wins, preferring the same concentration, then one that leaves the
/// concentration unstated (from the very same year, if the source lists the wanted
/// concentration under another year). Without a year match, only an entry with the same
/// concentration is accepted (an "Eau de Parfum" is never linked to the original
/// "Eau de Toilette"), and only when the years are unknown or at most five apart: the
/// sources often disagree by a few years on one perfume (1986 and 1990 for one Eau de
/// Parfum), while a relaunch decades later is another perfume. A tie means no link.
/// If nothing has the exact name, wearer words are set aside ("Reflection 45" and
/// "Reflection 45 Man") but then the release year and the gender must agree.
pub fn match_entry<'e>(row: &(impl Named + ?Sized), entries: &'e [Entry]) -> Option<&'e Entry> {
    let told_entries: Vec<Told<'_>> = entries.iter().map(|entry| Told::new(Cow::Borrowed(&entry.name), entry.year, entry.gender.as_deref())).collect();
    match_told(&told(row), &told_entries.iter().collect::<Vec<_>>()).map(|at| &entries[at])
}

/// The counterpart of a perfume for which [`match_entry`] finds none, where the first source
/// only writes it differently or leaves something out. Asked after it, never instead of it:
///
/// - The house stands in front of the name ("Haramain Amber Oud Gold Edition" of "Al
///   Haramain"): without those words the same rules find it, if two words or more are left.
/// - It has a concentration and no year (a card of a "similar" strip), and the source has one
///   perfume of that name, without a concentration. That is this one only where the source
///   writes that concentration for no perfume of the house: where it does write it, the
///   perfume without it may well be another version.
///
/// The caller has to see to it that no other perfume of the house could be that entry.
pub fn match_entry_written_otherwise<'e>(row: &(impl Named + ?Sized), brand: &str, entries: &'e [Entry]) -> Option<&'e Entry> {
    let bare = without_house(row.name(), brand);
    let bare = bare.as_deref().map(|name| Called { name, variant: row.variant(), year: row.year(), gender: row.gender() });
    bare.as_ref()
        .and_then(|bare| match_entry(bare, entries))
        .or_else(|| lone_unstated(row, entries))
        .or_else(|| bare.as_ref().and_then(|bare| lone_unstated(bare, entries)))
}

/// A name without the words of its house that stand in front of it, when there are some and
/// two words or more are left ("Haramain Amber Oud"; not "Dior Homme").
fn without_house(name: &str, brand: &str) -> Option<String> {
    let (name, brand) = (normalize_text(name), normalize_text(brand));
    let words: Vec<&str> = name.split(' ').filter(|word| !word.is_empty()).collect();
    let house = words.iter().take_while(|word| brand_words(&brand).any(|of| of == **word)).count();
    (house > 0 && words.len() >= house + 2).then(|| words[house..].join(" "))
}

/// The one entry with the name of a perfume that has a concentration and no year, when
/// neither it nor any other entry of the house says anything of that concentration.
fn lone_unstated<'e>(row: &(impl Named + ?Sized), entries: &'e [Entry]) -> Option<&'e Entry> {
    let row = told(row);
    let want = &row.strict;
    if want.key.is_empty() || want.conc.is_empty() || row.year.or(want.year).is_some_and(|year| year != 0) {
        return None;
    }
    let mut lone = None;
    for entry in entries {
        let key = name_key(&entry.name, false);
        if key.conc == want.conc || (key.key == want.key && (!key.conc.is_empty() || lone.replace(entry).is_some())) {
            return None;
        }
    }
    lone
}

/// Names one letter apart count as one name only from this length up ("Liu" and "Lui" are two perfumes).
const NEAR_NAME_LENGTH: usize = 7;

/// What [`counterpart`] found.
#[derive(Debug, PartialEq, Eq)]
pub struct Counterpart<'a, T> {
    /// The one that is the same perfume (`match` in the TypeScript)
    pub matched: Option<&'a T>,
    /// None was chosen although it could be one of them
    pub unsure: bool,
}

/// Which of `others`, all of the same house, is the perfume `one`.
///
/// `matched` is chosen by the linking rules above. When none of them carries the name at
/// all, one whose name differs by a single letter is taken for the same perfume if both
/// sources give the same release year: the sources do spell names differently ("Vanextasy"
/// and "Vanexstasy", "Azzure Oud" and "Azzure Aoud"). Never for short names, and never when
/// a digit differs ("Hersh 1" and "Hersh 2").
///
/// `unsure`: none was chosen although it could be one of them: two namesakes fit it
/// equally well, or a namesake differs from it in nothing but the year (the sources give
/// one perfume years a decade apart, so that is no proof of a relaunch). Then it is not a
/// perfume the others lack, only one that cannot be told apart. A namesake that states
/// another concentration is another version, and does not make it unsure.
pub fn counterpart<'a, T: Named>(one: &(impl Named + ?Sized), others: &'a [T]) -> Counterpart<'a, T> {
    let row = told(one);
    let entries: Vec<Told<'_>> = others.iter().map(told).collect();
    let want = &row.strict;
    // As written, wearer words included: "Reflection Man" and "Reflection Woman" are two perfumes.
    // The linking rules pair names that differ only in such words when year and wearer agree;
    // here the wearer must be known on both sides for that, not merely not known to differ
    let fits = |among: &[&Told<'_>], first: usize| -> Option<usize> {
        let found = first + match_told(&row, among)?;
        let other = &entries[found];
        (other.strict.key == want.key || (row.gender.is_some() && row.gender == other.gender)).then_some(found)
    };
    if let Some(found) = fits(&entries.iter().collect::<Vec<_>>(), 0) {
        return Counterpart { matched: Some(&others[found]), unsure: false };
    }
    // Nothing to tell it by, or several that each would be it if the others were not there
    if want.key.is_empty() || entries.iter().enumerate().any(|(at, entry)| fits(&[entry], at).is_some()) {
        return Counterpart { matched: None, unsure: true };
    }
    let stated_alike = |key: &NameKey| key.conc == want.conc || key.conc.is_empty() || want.conc.is_empty();
    // Namesakes, turned down by the rules above: a look-alike name is not weighed against them
    let mut namesakes = entries.iter().filter(|entry| entry.strict.key == want.key).peekable();
    if namesakes.peek().is_some() {
        return Counterpart { matched: None, unsure: namesakes.any(|entry| stated_alike(&entry.strict)) };
    }
    let year = one.year().or(want.year);
    let mut near = others.iter().zip(&entries).filter(|(other, entry)| {
        let key = &entry.strict;
        year.is_some()
            && other.year().or(key.year) == year
            && key.key.len().min(want.key.len()) >= NEAR_NAME_LENGTH
            && key.key.bytes().filter(u8::is_ascii_digit).eq(want.key.bytes().filter(u8::is_ascii_digit))
            && stated_alike(key)
            && edit_distance(&key.key, &want.key, 1) == 1
    });
    match (near.next(), near.next()) {
        (Some((only, _)), None) => Counterpart { matched: Some(only), unsure: false },
        (first, _) => Counterpart { matched: None, unsure: first.is_some() },
    }
}

/// Words for another form of a perfume, as the sources add them to its name.
fn is_form(word: &str) -> bool {
    matches!(
        word,
        "solid"
            | "hair"
            | "mist"
            | "scented"
            | "body"
            | "spray"
            | "oil"
            | "pocket"
            | "travel"
            | "size"
            | "lotion"
            | "shower"
            | "gel"
            | "cream"
            | "creme"
            | "deodorant"
            | "deo"
            | "stick"
            | "soap"
            | "candle"
            | "refill"
            | "rollerball"
            | "roll"
            | "on"
            | "set"
            | "coffret"
            | "aftershave"
            | "after"
            | "shave"
            | "balm"
            | "brume"
            | "cheveux"
            | "huile"
            | "savon"
            | "bougie"
            | "powder"
            | "talc"
    )
}

/// ...and the words that may stand with them ("Pocket Perfume", "Hair & Body Mist").
fn is_form_filler(word: &str) -> bool {
    matches!(word, "perfume" | "parfum" | "and" | "de" | "pour" | "le" | "la")
}

/// Whether `name` is another form of the perfume called `base`: that name followed by
/// nothing but words like "Hair Mist", "Solid Perfume" or "Oil". The second source lists
/// such products as perfumes of their own; the first lists them under the perfume.
/// A concentration alone ("Sauvage Parfum") is a version, not a form.
pub fn form_of(name: &str, base: &str) -> bool {
    let (name, base) = (normalize_text(name), normalize_text(base));
    // The words of the one begin with all the words of the other, and go on
    let Some(rest) = name.strip_prefix(base.as_str()).filter(|rest| rest.starts_with(' ') && !base.is_empty()) else { return false };
    let mut rest = rest.split(' ').filter(|word| !word.is_empty());
    rest.clone().all(|word| is_form(word) || is_form_filler(word)) && rest.any(is_form)
}

#[cfg(test)]
#[path = "names_test.rs"]
mod tests;
