//! Combining the two sources into one record.
//!
//! Rule of thumb: what both sources agree on comes first, what only one of them says is
//! kept after it, and nothing is invented. The first source stays the identity (name,
//! brand, id); the second one confirms, fills gaps and adds its votes.

use std::collections::HashSet;

use indexmap::IndexMap;
use serde::{Deserialize, Serialize};

use crate::catalog::normalize::normalize_text;
use crate::catalog::second::{Accord, SecondDetail};
use crate::js;
use crate::types::NotePyramid;

/// A perfume's notes by level.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Notes {
    pub top: Vec<String>,
    pub heart: Vec<String>,
    pub base: Vec<String>,
    /// Notes known without a level; only when no source gives a pyramid
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub other: Option<Vec<String>>,
}

impl From<NotePyramid> for Notes {
    fn from(notes: NotePyramid) -> Self {
        Self { top: notes.top, heart: notes.heart, base: notes.base, other: None }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Level {
    Top,
    Heart,
    Base,
}

const LEVELS: [Level; 3] = [Level::Top, Level::Heart, Level::Base];

/// The three levels of some notes, top first.
fn levels<'a>(top: &'a [String], heart: &'a [String], base: &'a [String]) -> [(Level, &'a [String]); 3] {
    [(Level::Top, top), (Level::Heart, heart), (Level::Base, base)]
}

impl Notes {
    fn levels(&self) -> [(Level, &[String]); 3] {
        levels(&self.top, &self.heart, &self.base)
    }

    fn level(&mut self, level: Level) -> &mut Vec<String> {
        match level {
            Level::Top => &mut self.top,
            Level::Heart => &mut self.heart,
            Level::Base => &mut self.base,
        }
    }
}

/// Words that describe the form of an ingredient, not the ingredient.
fn is_note_qualifier(word: &str) -> bool {
    matches!(word, "absolute" | "essence" | "extract" | "oil" | "accord" | "note" | "notes" | "co2" | "seed" | "seeds")
}

/// Same ingredient under slightly different spellings ("Ambrette seed absolute", "Ambrette (Musk Mallow)").
pub fn note_key(note: &str) -> String {
    let normalized = if !note.contains(['(', '®', '™']) {
        normalize_text(note)
    } else {
        // What stands in brackets is a comment (`replace(/\([^)]*\)/g, ' ')`), and so are the trade marks
        let mut plain = String::with_capacity(note.len());
        let mut rest = note;
        while let Some(open) = rest.find('(') {
            let Some(close) = rest[open..].find(')') else { break };
            plain.push_str(&rest[..open]);
            plain.push(' ');
            rest = &rest[open + close + 1..];
        }
        plain.push_str(rest);
        plain.retain(|c| c != '®' && c != '™');
        normalize_text(&plain)
    };
    let mut key = String::with_capacity(normalized.len());
    for word in normalized.split(' ').filter(|word| !word.is_empty() && !is_note_qualifier(word)) {
        if !key.is_empty() {
            key.push(' ');
        }
        key.push_str(word);
    }
    key
}

/// Whether notes are a pyramid: at least two levels have notes.
fn has_pyramid(notes: [(Level, &[String]); 3]) -> bool {
    notes.iter().filter(|(_, names)| !names.is_empty()).count() >= 2
}

/// Each note's level and name by its key; a note listed twice counts where it stands first.
fn level_of(notes: [(Level, &[String]); 3]) -> IndexMap<String, (Level, &str)> {
    let mut map = IndexMap::new();
    for (level, names) in notes {
        for name in names {
            map.entry(note_key(name)).or_insert((level, name.as_str()));
        }
    }
    map
}

/// Notes from both sources.
/// - A note both sources list comes first in its level.
/// - When the sources put a note on different levels, the source with a real pyramid
///   decides; with two pyramids, the first source does.
/// - Notes only one source lists follow, on the level that source gave them.
/// - Notes the second source lists without a pyramid have no level and are never given
///   one: they confirm the first source's notes (those come first), and when there is no
///   pyramid at all they are returned as `other`.
///
/// `first_is_guess`: the first source had no pyramid and its levels were only estimated.
pub fn merge_notes(first: Option<&Notes>, second: Option<&SecondDetail>, first_is_guess: bool) -> Option<Notes> {
    let a = first.filter(|notes| notes.levels().iter().any(|(_, names)| !names.is_empty()));
    let b = second.and_then(|detail| detail.notes.as_ref()).filter(|notes| !(notes.top.is_empty() && notes.heart.is_empty() && notes.base.is_empty()));
    let flat = second.and_then(|detail| detail.flat_notes.as_deref()).unwrap_or_default();
    let (a, b) = match (a, b) {
        (None, None) => return (!flat.is_empty()).then(|| Notes { other: Some(flat.to_vec()), ..Notes::default() }),
        (Some(a), None) if !flat.is_empty() => {
            let confirmed: HashSet<String> = flat.iter().map(|note| note_key(note)).collect();
            let order = |list: &[String]| {
                let (mut first, mut rest) = (Vec::with_capacity(list.len()), Vec::new());
                for note in list {
                    if confirmed.contains(&note_key(note)) { &mut first } else { &mut rest }.push(note.clone());
                }
                first.append(&mut rest);
                first
            };
            return Some(Notes { top: order(&a.top), heart: order(&a.heart), base: order(&a.base), other: None });
        }
        (Some(a), None) => return Some(a.clone()),
        (None, Some(b)) => return Some(b.clone().into()),
        (Some(a), Some(b)) => (a, b),
    };

    let b_levels = levels(&b.top, &b.heart, &b.base);
    let (in_a, in_b) = (level_of(a.levels()), level_of(b_levels));
    // The second source decides the level only when the first one's levels are a guess
    let b_decides = (first_is_guess || !has_pyramid(a.levels())) && has_pyramid(b_levels);
    let (mut both, mut single) = (Notes::default(), Notes::default());
    for (key, &(level, name)) in &in_a {
        match in_b.get(key) {
            Some(&(other, _)) => both.level(if b_decides { other } else { level }).push(name.to_owned()),
            None => single.level(level).push(name.to_owned()),
        }
    }
    for (key, &(level, name)) in &in_b {
        if !in_a.contains_key(key) {
            single.level(level).push(name.to_owned());
        }
    }
    for level in LEVELS {
        let rest = std::mem::take(single.level(level));
        both.level(level).extend(rest);
    }
    Some(both)
}

/// An accord's name as both sources may write it: "Musk" and "Musky" are one.
fn accord_key(name: &str) -> String {
    let mut key = normalize_text(name);
    if key.ends_with('y') {
        key.pop();
    }
    key
}

/// How many accords [`merge_accords`] gives when nothing else is asked for.
pub const ACCORDS: usize = 8;

/// Accords from both sources, at most `limit` ([`ACCORDS`] where the TypeScript left it
/// out): those both sources name first (strongest first), then the remaining ones from
/// each source in turn. The second source's weak accords (strength under 25 of 100) are
/// left out unless the first source names them too.
pub fn merge_accords(first: &[String], second: &[Accord], limit: usize) -> Vec<String> {
    if second.is_empty() {
        return first.iter().take(limit).cloned().collect();
    }
    // Of two of the first source's names with one key, the later is the name given
    let first_keys: Vec<String> = first.iter().map(|name| accord_key(name)).collect();
    let mut keys_a: IndexMap<&str, &str> = IndexMap::with_capacity(first.len());
    for (key, name) in first_keys.iter().zip(first) {
        keys_a.insert(key.as_str(), name.as_str());
    }
    let second_keys: Vec<String> = second.iter().map(|accord| accord_key(&accord.name)).collect();
    let keys_b: HashSet<&str> = second_keys.iter().map(String::as_str).collect();
    let both = second_keys.iter().filter_map(|key| keys_a.get(key.as_str()).copied());
    let mut only_a = first.iter().zip(&first_keys).filter(|(_, key)| !keys_b.contains(key.as_str())).map(|(name, _)| name.as_str());
    let mut only_b = second
        .iter()
        .zip(&second_keys)
        .filter(|(accord, key)| !keys_a.contains_key(key.as_str()) && accord.strength >= 25.0)
        .map(|(accord, _)| accord.name.as_str());
    let mut merged: Vec<String> = both.take(limit).map(str::to_owned).collect();
    loop {
        let (a, b) = (only_a.next(), only_b.next());
        if (a.is_none() && b.is_none()) || merged.len() >= limit {
            break;
        }
        merged.extend(a.into_iter().chain(b).map(str::to_owned));
    }
    merged.truncate(limit);
    merged
}

/// A rating out of 10 and how many votes it stands on; either may be unknown.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize)]
pub struct Rated {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rating: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub votes: Option<i64>,
}

/// One rating out of 10 from both sources, weighted by how many people voted on each
/// (the second source rates out of 5). Votes are added up.
pub fn merge_rating(rating: Option<f64>, votes: Option<i64>, second: Option<&SecondDetail>) -> Rated {
    merge_rating_values(rating, votes, second.and_then(|detail| detail.rating), second.and_then(|detail| detail.votes))
}

/// [`merge_rating`] directly from the second source's rating and vote count.
pub(crate) fn merge_rating_values(rating: Option<f64>, votes: Option<i64>, second_rating: Option<f64>, second_votes: Option<i64>) -> Rated {
    let r1 = rating.filter(|rating| *rating > 0.0);
    let v1 = votes.filter(|votes| *votes > 0).unwrap_or(0);
    let r2 = second_rating.filter(|rating| *rating != 0.0 && !rating.is_nan()).map(|rating| rating * 2.0);
    let v2 = second_votes.unwrap_or(0);
    let (r1, r2) = match (r1, r2) {
        (None, None) => return Rated::default(),
        (r1, Some(r2)) if v2 != 0 => (r1, r2),
        (r1, _) => return Rated { rating: r1, votes: Some(v1).filter(|votes| *votes != 0) },
    };
    let Some(r1) = r1 else { return Rated { rating: Some(js::round(r2 * 10.0) / 10.0), votes: Some(v2) } };
    // A rating without a vote count still counts, as a single vote
    let w1 = if v1 == 0 { 1 } else { v1 };
    let (w1, w2) = (w1 as f64, v2 as f64);
    Rated { rating: Some(js::round(((r1 * w1 + r2 * w2) / (w1 + w2)) * 10.0) / 10.0), votes: Some(v1 + v2) }
}

/// A person's name, whichever way round it is written.
fn person_key(name: &str) -> String {
    let normalized = normalize_text(name);
    let mut words: Vec<&str> = normalized.split(' ').collect();
    words.sort_unstable();
    words.join(" ")
}

/// Perfumer names from both sources, without repeats.
pub fn merge_perfumers(first: Option<&str>, second: &[String]) -> Option<String> {
    // `split(/\s*,\s*/)`: the white space around a comma goes with it
    let pieces = first.unwrap_or_default().split(',');
    let last = pieces.clone().count() - 1;
    let mut names: Vec<&str> = pieces
        .enumerate()
        .map(|(at, piece)| {
            let piece = if at > 0 { js::trim_start(piece) } else { piece };
            if at < last { js::trim_end(piece) } else { piece }
        })
        .filter(|name| !name.is_empty())
        .collect();
    let mut seen: HashSet<String> = names.iter().map(|name| person_key(name)).collect();
    for name in second {
        if seen.insert(person_key(name)) {
            names.push(name);
        }
    }
    (!names.is_empty()).then(|| names.join(", "))
}

#[cfg(test)]
#[path = "merge_test.rs"]
mod tests;
