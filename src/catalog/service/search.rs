//! Finding a perfume by what was typed or read: suggestions while typing, and the best
//! match for a label.
//!
//! Owner A. `service.ts` 115–324: `Ranked`, `rankLocal`, `inflight`, `liveLookup`, `HELD`,
//! `NEAR_BEST`, `adopt`, `discover`, `TRUSTED_ANSWERS`, `Suggestions`, `suggest`,
//! `autocomplete`, `MATCH_LOOKUPS`, `match`.
//!
//! Private to this file:
//! - `live_lookup(phrase, urgency) -> Result<Lookup>`, a plain `fn`: its checks and the
//!   joining of [`INFLIGHT`] are made when it is called. What it answers says which check
//!   kept the phrase from being asked, so that `suggest` and `match`, which made the same
//!   checks before they called `liveLookup`, ask the store once.
//! - `adopt(hit) -> Result<Option<i64>>`, synchronous.
//! - `discover(text, mode, urgency) -> Result<Option<Vec<i64>>>`, an `async fn`.
//! - [`Catalogued`]: the catalog's own answer to a text, ranked again only when the store
//!   has been written since.

use std::cell::RefCell;
use std::collections::HashMap;

use super::details::warm;
use super::pages::put_in_catalog;
use crate::catalog::catalog::{self, CatalogRow};
use crate::catalog::matcher::{self, MatchMode, Score, Scorer};
use crate::catalog::name_search::{self, Hit};
use crate::catalog::names::{Called, counterpart, form_of};
use crate::catalog::normalize::{identity_tokens, normalize_text, search_phrase};
use crate::catalog::second;
use crate::catalog::source;
use crate::catalog::upstream::Urgency;
use crate::errors::{Error, Result};
use crate::types::Gender;
use crate::{js, logger, rt};

/// A catalog entry with how well it answers a text. `house_only`: nothing but the house
/// supports this entry (no word of its own name was found).
pub type Ranked = matcher::Ranked<CatalogRow>;

/// A score from which the catalog is taken to hold the perfume a text names in full.
const HELD: f64 = 0.9;
/// For a label, search answers this close to the best one are taken as what it could mean.
const NEAR_BEST: f64 = 0.15;
/// While typing, this many of the search's best answers are offered on its word alone.
const TRUSTED_ANSWERS: usize = 3;
/// Most live lookups at the first source for one text in `match`.
const MATCH_LOOKUPS: usize = 4;

thread_local! {
    /// The live lookups under way, by normalized phrase: a phrase asked for twice at once
    /// is looked up once, and both get the number of results.
    static INFLIGHT: RefCell<HashMap<String, rt::Promise<Result<usize>>>> = RefCell::new(HashMap::new());
}

/// What [`suggest`] answers: `complete` is false when something could not be looked up just now.
#[derive(Debug, Clone, PartialEq)]
pub struct Suggestions {
    pub ranked: Vec<Ranked>,
    pub complete: bool,
}

/// The catalog's own answer to a text: `matcher::rank` over `catalog::candidates(query)`.
/// Also asked by the web price search (owner C), to tell whether a shop's product name
/// names a perfume before any other the catalog knows.
pub(super) fn rank_local(query: &str, mode: MatchMode, limit: usize) -> Result<Vec<Ranked>> {
    Ok(matcher::rank(query, catalog::candidates(query, catalog::CANDIDATES)?, mode, limit))
}

/// How things stand with the store: it changes when anything is written to it. This
/// connection's count of changed rows, and SQLite's count of what other connections
/// committed.
type StoreVersion = (u64, i64);

fn store_version() -> Result<StoreVersion> {
    let db = catalog::raw_db();
    let by_others: i64 = db.get("PRAGMA data_version", [], |row| row.get(0))?.unwrap_or(0);
    Ok((db.conn().total_changes(), by_others))
}

/// The catalog's own answer to one text ([`rank_local`]), as `suggest` and `match` ask for
/// it again after each thing they looked up. It is what the catalog holds: while nothing
/// was written to the store, the answer at hand is the answer, and no candidate is read
/// or scored again. (A search answered from stored answers, with every perfume it names
/// in the catalog already, writes nothing.)
struct Catalogued<'a> {
    text: &'a str,
    mode: MatchMode,
    limit: usize,
    ranked: Vec<Ranked>,
    as_of: Option<StoreVersion>,
}

impl<'a> Catalogued<'a> {
    const fn new(text: &'a str, mode: MatchMode, limit: usize) -> Self {
        Self { text, mode, limit, ranked: Vec::new(), as_of: None }
    }

    /// Rank again (`ranked = rankLocal(..)`): the answer is the catalog's as it stands now.
    fn rank(&mut self) -> Result<&[Ranked]> {
        let now = store_version()?;
        if self.as_of != Some(now) {
            self.ranked = rank_local(self.text, self.mode, self.limit)?;
            self.as_of = Some(now);
        }
        Ok(&self.ranked)
    }
}

/// What became of a phrase handed to [`live_lookup`].
enum Lookup {
    /// Shorter than two letters: never asked
    TooShort,
    /// Asked not long ago: what the source lists for it is in the catalog
    Recent,
    /// The source's share for this urgency is used up, or it rests
    NoBudget,
    /// Being looked up: how many perfumes the source listed, 0 when it could not be asked
    /// after all or failed
    Asked(rt::Promise<Result<usize>>),
}

/// A lookup under way ends, however it ends (the TypeScript's `finally`): its phrase is
/// free to be looked up again.
struct LookupEnds(String);

impl Drop for LookupEnds {
    fn drop(&mut self) {
        // (Not at the thread's end, when the lookups are gone already)
        let _ = INFLIGHT.try_with(|inflight| inflight.borrow_mut().remove(&self.0));
    }
}

/// Look a phrase up at the source once, add every result to the catalog.
/// When the source cannot be asked now, nothing happens (the phrase is tried again later).
///
/// A plain `fn`: the three checks (the phrase's length, whether it was asked not long ago,
/// the source's budget), the joining of a lookup of the same phrase that is under way, and
/// the request's place in the source's line are all made when it is called. The lookup
/// goes on to its end, and stores what it found, whether or not anyone waits.
fn live_lookup(phrase: &str, urgency: Urgency) -> Result<Lookup> {
    let key = normalize_text(phrase);
    if js::len(&key) < 2 {
        return Ok(Lookup::TooShort);
    }
    if catalog::recently_queried(&key)? {
        return Ok(Lookup::Recent);
    }
    if !source::upstream().budget_left(urgency)? {
        return Ok(Lookup::NoBudget);
    }
    if let Some(running) = INFLIGHT.with_borrow(|inflight| inflight.get(&key).cloned()) {
        return Ok(Lookup::Asked(running));
    }
    let listed = source::search_source(&key, urgency);
    let ends = LookupEnds(key.clone());
    let task = rt::Promise::new(async move {
        let ends = ends;
        let found = async {
            let items = listed.await?;
            put_in_catalog(&items)?;
            catalog::mark_queried(&ends.0, items.len() as i64)?;
            Ok(items.len())
        };
        Ok(found.await.unwrap_or_else(|err: Error| {
            if !err.is_source_busy() {
                logger::warn(format!("Live lookup failed for \"{}\": {}", ends.0, err.message()));
            }
            0
        }))
    });
    INFLIGHT.with_borrow_mut(|inflight| inflight.insert(key, task.clone()));
    Ok(Lookup::Asked(task))
}

/// Make sure the catalog holds the perfume a search answer names, and return its id.
///
/// An answer carries the perfume's page at the second source, so nothing is asked anywhere:
/// the entry already linked to that page, or the entry of the same house that is the same
/// perfume by the linking rules (`names`), or a new entry known from that source alone.
/// Its page at the first source is looked for when the perfume is opened
/// (`pages::resolve_path`). `None` when it gets no entry: a namesake of its house is in the
/// catalog and it cannot be told whether this is that perfume (a second entry for one
/// perfume would be worse than none), or it is another form of a perfume the catalog holds.
fn adopt(hit: &Hit) -> Result<Option<i64>> {
    let (Some(sid), Some(slug)) = (hit.sid.filter(|sid| *sid != 0), hit.slug.as_deref().filter(|slug| !slug.is_empty())) else { return Ok(None) };
    if let Some(known) = second::by_sid(sid)? {
        return Ok(Some(known));
    }
    let page = format!("/perfume/{slug}-{sid}.html");
    let mut house = catalog::candidates(&format!("{} {}", hit.brand, hit.name), 150)?;
    house.retain(|row| second::same_brand(&row.brand, &hit.brand));
    let gender = hit.gender.map(Gender::as_str);
    let found = counterpart(&Called { name: &hit.name, variant: None, year: hit.year, gender }, &house);
    if let Some(matched) = found.matched {
        if second::linked(matched.id)?.link().is_none() {
            second::set_link(matched.id, sid, &page)?;
        }
        return Ok(Some(matched.id));
    }
    // Another form of a perfume the catalog holds (its hair mist, its solid perfume) is no entry of its own
    if found.unsure || house.iter().any(|row| form_of(&hit.name, &row.name)) {
        return Ok(None);
    }
    // Under the house's name as the catalog has it ("D.S. & Durga", not "DS&Durga"): one house is one house in lists
    let house = catalog::house_at_first(&hit.brand, false)?;
    let brand = house.as_ref().map_or(hit.brand.as_str(), |house| house.name.as_str());
    let id = catalog::insert_from_search(&hit.name, brand, hit.year, gender)?;
    second::set_link(id, sid, &page)?;
    Ok(Some(id))
}

/// Ask the second source's search what a text could mean and put its answers in the
/// catalog. That search forgives typos, knows a name while it is still being typed, and
/// finds a perfume behind a misread house ("Al Anbar Loren"); the first source's search
/// does none of that, and lists a perfume called "Loren" under 13 pages of other houses.
/// No request goes to either site: the search is a hosted index.
///
/// Returns the catalog entries of its answers, best first; `None` when it could not be
/// asked just now (switched off, no key, pace limit, failure).
async fn discover(text: &str, mode: MatchMode, urgency: Urgency) -> Result<Option<Vec<i64>>> {
    // The answer is everyone's who asked for this text: it is read where it is, not copied
    let Some(hits) = name_search::search(text, urgency).await else { return Ok(None) };
    let mut scorer = Scorer::new(text, mode);
    let scores: Vec<f64> = hits.iter().map(|hit| scorer.score(hit).score).collect();
    // For a label, only what it could mean: the search also answers with perfumes that share
    // a single word with a noisy text. While typing, every answer the catalog's own scoring
    // would show, and the search's first few whatever that scoring says: it reads a typo in
    // a half-typed word ("vantex" for Vanextasy) where the scoring here sees nothing
    let best = scores.iter().copied().fold(0.0, f64::max);
    let (floor, trusted) = match mode {
        MatchMode::Autocomplete => (matcher::shown(MatchMode::Autocomplete), TRUSTED_ANSWERS),
        MatchMode::Match => ((best - NEAR_BEST).max(0.55), 0),
    };
    let mut ids = Vec::new();
    for (place, (hit, score)) in hits.iter().zip(scores).enumerate() {
        if (score >= floor || place < trusted)
            && let Some(id) = adopt(hit)?
            && !ids.contains(&id)
        {
            ids.push(id);
        }
    }
    Ok(Some(ids))
}

/// The first of the longest words (`[...words].sort((a, b) => b.length - a.length)[0]`).
fn longest(words: &[String]) -> Option<&str> {
    let mut longest: Option<(&str, usize)> = None;
    for word in words {
        let length = js::len(word);
        if longest.is_none_or(|(_, most)| length > most) {
            longest = Some((word, length));
        }
    }
    longest.map(|(word, _)| word)
}

/// Suggestions while typing.
///
/// 1. The catalog, when it answers the typed text well: nothing is asked anywhere.
/// 2. Otherwise the second source's search (`discover`): its answers are in the catalog a
///    moment later, typos and half-typed names included. They are ranked with everything
///    else; its best answers that the scoring here would not show fill the list's end.
/// 3. Only when that gives nothing, or cannot be asked: the first source's own search, for
///    the phrase as typed. It used to be asked on every keystroke, which used up its pace
///    limit after two or three names and then left every later search empty.
///
/// With a `brand`, a wider pool is ranked and that brand's perfumes are kept.
///
/// A `limit` of 0 is answered with nothing, and nothing is asked (the routes ask for one
/// at least; the TypeScript failed on its own empty list).
///
/// `async fn`: before its first await it only reads the catalog, and every caller (the
/// route, [`autocomplete`]) awaits it where it calls it; the lookups it starts are promises
/// of their own and end without it.
pub async fn suggest(q: &str, limit: usize, brand: Option<&str>) -> Result<Suggestions> {
    if limit == 0 {
        return Ok(Suggestions { ranked: Vec::new(), complete: true });
    }
    let brand = brand.filter(|brand| !brand.is_empty());
    let with_brand;
    let text = match brand {
        Some(brand) => {
            with_brand = format!("{brand} {q}");
            with_brand.as_str()
        }
        None => q,
    };
    let brand_key = brand.map(normalize_text).unwrap_or_default();
    // With a brand filter, rank a wider pool and keep that brand's perfumes
    let of_brand = |row: &CatalogRow| brand_key.is_empty() || normalize_text(&row.brand).contains(&brand_key);
    let mut pool = Catalogued::new(text, MatchMode::Autocomplete, if brand.is_some() { limit.saturating_mul(6) } else { limit });
    let mut rank_now = |answers: &[i64]| -> Result<Vec<Ranked>> {
        let mut list: Vec<Ranked> = pool.rank()?.iter().filter(|ranked| of_brand(&ranked.row)).take(limit).cloned().collect();
        for &id in answers {
            if list.len() >= limit {
                break;
            }
            if list.iter().any(|ranked| ranked.row.id == id) {
                continue;
            }
            if let Some(row) = catalog::get_by_id(id)?.filter(|row| of_brand(row)) {
                let Score { score, house_only } = matcher::score_detail(text, &row, MatchMode::Autocomplete);
                list.push(Ranked { row, score, house_only });
            }
        }
        Ok(list)
    };
    let ranked = rank_now(&[])?;
    let words = identity_tokens(text);
    let phrase = search_phrase(text);
    if js::len(&phrase) < 3 || words.is_empty() {
        return Ok(Suggestions { ranked, complete: true });
    }
    // A full list led by a good match, and not one that only a house's name speaks for
    // ("loren" lists the houses starting with it; the perfume called Loren is not among them)
    if ranked.len() >= limit && ranked[0].score >= 0.75 && !ranked.iter().all(|ranked| ranked.house_only) {
        return Ok(Suggestions { ranked, complete: true });
    }

    let found = discover(text, MatchMode::Autocomplete, Urgency::Waiting).await?;
    let asked = found.is_some();
    let answers = found.unwrap_or_default();
    let ranked = rank_now(&answers)?;
    if asked && !ranked.is_empty() {
        return Ok(Suggestions { ranked, complete: true });
    }

    // Typing sends many requests: they use the smaller share, so opening a perfume is never starved
    let look_up = async |attempt: &str| -> Result<(bool, usize)> {
        Ok(match live_lookup(attempt, Urgency::Background)? {
            Lookup::Recent => (true, 0),
            Lookup::NoBudget => (false, 0),
            Lookup::TooShort => (source::upstream().budget_left(Urgency::Background)?, 0),
            Lookup::Asked(lookup) => (true, lookup.await?),
        })
    };
    let (mut could, found) = look_up(&phrase).await?;
    // The source matches whole phrases only; retry with the longest word
    if could
        && found == 0
        && words.len() > 1
        && let Some(longest) = longest(&words).filter(|longest| js::len(longest) >= 4)
    {
        could = look_up(longest).await?.0;
    }
    Ok(Suggestions { ranked: rank_now(&answers)?, complete: asked || could })
}

/// Suggestions while typing, best first (see [`suggest`]).
///
/// `async fn`: it is `suggest` and nothing more.
pub async fn autocomplete(q: &str, limit: usize, brand: Option<&str>) -> Result<Vec<Ranked>> {
    Ok(suggest(q, limit, brand).await?.ranked)
}

/// The phrases `match` looks a text up by at the first source, in order: the text as read,
/// its words, the first pairs of them, then its longest words; each once, four at the most.
fn attempts_for(text: &str) -> (String, Vec<String>) {
    let mut words = identity_tokens(text);
    words.truncate(8);
    let phrase = search_phrase(text);
    let mut attempts: Vec<String> = Vec::with_capacity(MATCH_LOOKUPS + 2);
    if !phrase.is_empty() {
        attempts.push(phrase.clone());
    }
    if !words.is_empty() {
        attempts.push(words.join(" "));
    }
    for pair in words.windows(2) {
        if attempts.len() >= 3 {
            break;
        }
        attempts.push(format!("{} {}", pair[0], pair[1]));
    }
    let mut by_length: Vec<&String> = words.iter().collect();
    // (A stable sort: of words equally long, the earlier first)
    by_length.sort_by_key(|word| std::cmp::Reverse(js::len(word)));
    for word in by_length {
        if js::len(word) >= 4 && attempts.len() < MATCH_LOOKUPS {
            attempts.push(word.clone());
        }
    }
    let mut queue: Vec<String> = Vec::with_capacity(MATCH_LOOKUPS);
    for attempt in attempts {
        if !queue.contains(&attempt) {
            queue.push(attempt);
        }
    }
    queue.truncate(MATCH_LOOKUPS);
    (phrase, queue)
}

/// Best match for noisy text such as a label read from a photo (`match` in the TypeScript).
///
/// Below a confident match (`HELD`) the text is looked up live too: first what it could
/// mean by name (the second source's search, no request to either site), then the text as
/// read and its parts at the first source, at most `MATCH_LOOKUPS` of them and none once
/// the pace limit is reached, for as long as the catalog does not hold it. The best match
/// is warmed (`details::warm`) so that opening it is instant.
///
/// `async fn`: its one caller awaits it where it calls it; what it starts (`warm`, the live
/// lookups) are promises of their own and end without it.
pub async fn r#match(text: &str, limit: usize) -> Result<Vec<Ranked>> {
    // Below a confident match, look the text up live too: quality first, the extra lookups take ~0.2 s each
    let held = |ranked: &[Ranked]| ranked.first().is_some_and(|best| best.score >= HELD);
    let mut local = Catalogued::new(text, MatchMode::Match, limit);
    if !held(local.rank()?) {
        let (phrase, queue) = attempts_for(text);
        // First what the text could mean by name (no request to either site), then the text as
        // read and its parts at the first source, for as long as the catalog does not hold it
        if js::len(&phrase) >= 3 {
            discover(text, MatchMode::Match, Urgency::Waiting).await?;
            local.rank()?;
        }
        // A scanned shelf sends many texts at once: a few lookups each, and none once the pace limit is reached
        for attempt in &queue {
            if held(&local.ranked) {
                break;
            }
            // A phrase asked not long ago costs no request and no turn
            if let Lookup::Asked(lookup) = live_lookup(attempt, Urgency::Waiting)? {
                lookup.await?;
                local.rank()?;
            }
        }
    }
    // The best match is the entry as the catalog holds it now: nothing was waited for since it was ranked
    let ranked = local.ranked;
    warm(ranked.first().map(|best| &best.row))?;
    Ok(ranked)
}

#[cfg(test)]
#[path = "search_test.rs"]
mod tests;
