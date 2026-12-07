//! A perfume's full details: read once however many ask, stored, and answered from both
//! sources.
//!
//! Owner A. `service.ts` 326–356 (`Detail`, `DETAIL_FRESH_SECONDS`, `SECOND_WAIT_MS`,
//! `SECOND_ALONE_WAIT_MS`), 498–572 (`DetailLoad`, `detailLoads`, `readDetail`,
//! `refreshInBackground`, `warm`, `notesFrom`) and 649–722 (`storedNotes`, `detail`).
//!
//! Private to this file: `refresh_in_background(row)` (synchronous: starts a reading nobody
//! waits for and logs its failure), `notes_from(id, first, extra)`, and the three places
//! where a test's stand-in is asked first: `second_detail_for`, `similar_of`,
//! `stored_perfume` (at the end).

use std::cell::RefCell;
use std::collections::HashMap;
use std::future;
use std::rc::Rc;

use futures::FutureExt;
use futures::future::LocalBoxFuture;
use serde::Serialize;

use super::image_state::ImageStatus;
use super::items::{self, Item, Record};
use super::pages;
use crate::catalog::catalog::{self, CatalogRow, Similar};
use crate::catalog::cutout::ImageSize;
use crate::catalog::merge::{self, Notes};
use crate::catalog::second::{self, Linked, SecondDetail, StoredDetail};
use crate::catalog::source;
use crate::catalog::upstream::{Place, Reading, Upstream, Urgency};
use crate::database::{self, StoredPerfume};
use crate::errors::{Error, ErrorKind, Result};
use crate::types::{Gender, NotePyramid, Perfume, ProductionStatus};
use crate::{logger, rt};

/// How long stored details count as fresh. A perfume's notes, perfumer and description do
/// not change, and its rating moves slowly (the catalog entry's rating also comes with every
/// listing), so a month. Every refresh is a perfume page asked from the first source, and
/// the fewer of those, the longer the source keeps answering.
const DETAIL_FRESH_SECONDS: f64 = 30.0 * 24.0 * 60.0 * 60.0;
/// Longest a response waits for the second source the first time a perfume is opened.
const SECOND_WAIT_MS: u64 = 2500;
/// ...and when the first source cannot be asked, so the second source's data is the whole answer.
const SECOND_ALONE_WAIT_MS: u64 = 8000;

/// A perfume's place in a ranking of the first source.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Rank {
    pub position: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub category: Option<String>,
}

/// A perfume a detail page calls similar: its record, and how similar where the page says.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SimilarItem {
    #[serde(flatten)]
    pub item: Item,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub similarity: Option<f64>,
}

/// A perfume's full details.
///
/// The keys are in the order `detail` sets them: the record's ([`Item`]), `similar`, then
/// each of the others when there is something to say. A gender known only from the second
/// source is set after `similar` and so comes after it (`gender_from_second`); it is only
/// ever set when the record has none, so the answer never has the key twice.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Detail {
    #[serde(flatten)]
    pub item: Item,
    pub similar: Vec<SimilarItem>,
    /// The second source's word on whom the perfume is for, when the catalog entry has none
    #[serde(rename = "gender", skip_serializing_if = "Option::is_none")]
    pub gender_from_second: Option<Gender>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub image_large: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub image_xl: Option<String>,
    /// The bottle alone, to fit 720 px and up to 1440 px
    #[serde(skip_serializing_if = "Option::is_none")]
    pub image_trimmed_large: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub image_trimmed_xl: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub concentration: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub perfumer: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub notes: Option<Notes>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub accords: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub longevity: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sillage: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bottle: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rank: Option<Rank>,
    /// Never `ProductionStatus::Unknown`: that is left out
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status: Option<ProductionStatus>,
}

/// A perfume page being read: for whom now (`reading`, read by `Upstream` when a request's
/// turn comes), whether it was started in the background, and, once someone waiting joined
/// such a reading, what they all wait for.
struct DetailLoad {
    reading: Rc<Reading>,
    in_background: bool,
    load: rt::Promise<Result<Perfume>>,
    for_waiting: Option<rt::Promise<Result<Perfume>>>,
}

thread_local! {
    /// The perfume pages being read, by catalog id
    static DETAIL_LOADS: RefCell<HashMap<i64, DetailLoad>> = RefCell::new(HashMap::new());
}

/// Whether the perfume's page is being read just now (`detailLoads.has(id)`). For `batch`,
/// which reads ahead no perfume that is being read already.
pub(super) fn reading_detail(id: i64) -> bool {
    DETAIL_LOADS.with_borrow(|loads| loads.contains_key(&id))
}

/// The readings of perfume pages under way (each `detailLoads` entry's `load`). For
/// `details_idle`, which waits for them.
pub(super) fn detail_loads() -> Vec<rt::Promise<Result<Perfume>>> {
    DETAIL_LOADS.with_borrow(|loads| loads.values().map(|under| under.load.clone()).collect())
}

/// The end of a reading, however it ends (the TypeScript's `finally`): the place held for
/// it is given up, and it is under way no more. Only its own entry is removed: a later
/// reading of the same perfume may have taken its place.
struct ReadingEnds {
    id: i64,
    reading: Rc<Reading>,
    source: Upstream,
    place: Option<Place>,
}

impl Drop for ReadingEnds {
    fn drop(&mut self) {
        if let Some(place) = &self.place {
            self.source.release(place);
        }
        // (Not at the thread's end, when the readings are gone already)
        let _ = DETAIL_LOADS.try_with(|loads| {
            let mut loads = loads.borrow_mut();
            if loads.get(&self.id).is_some_and(|under| Rc::ptr_eq(&under.reading, &self.reading)) {
                loads.remove(&self.id);
            }
        });
    }
}

/// A place held in the source's line for someone waiting who joined a reading, given up
/// when what they wait for has ended (nothing happens when a request used it).
struct HeldPlace {
    source: Upstream,
    place: Place,
}

impl Drop for HeldPlace {
    fn drop(&mut self) {
        self.source.release(&self.place);
    }
}

/// A perfume's page, read once however many ask for it at the same time
/// ([`super::pages::fetch_detail`]): a perfume warmed by a scan and then opened, or opened
/// on two screens, costs the source one request, not two.
///
/// Someone waiting who joins a reading in the background makes it theirs, as if they had
/// asked for it themselves when they came:
/// - its requests still to come are made for someone waiting (`Upstream` reads the urgency
///   when a request's turn comes), in the places they already hold in the source's line;
/// - their own place in the line is held for them (`Upstream::hold`): the reading's next
///   request is made there, ahead of requests that came after them;
/// - when the reading fails other than by finding no page (an error page, a time-out, a
///   refusal), they ask for themselves, also from that place. Nothing is spent while the
///   source rests.
///
/// Everyone waiting who joined shares that one answer. `place` is a place held for this
/// reading; it is released when the reading ends, or at once when a reading under way is
/// joined instead.
///
/// A plain `fn` that answers with a promise: the joining, the holding and releasing of
/// places and the entry in [`DETAIL_LOADS`] are made when it is called, others join the
/// reading, and it goes on to its end (and stores what it read) with nobody waiting.
pub(super) fn read_detail(entry: &CatalogRow, urgency: Urgency, place: Option<Place>) -> rt::Promise<Result<Perfume>> {
    let first = source::upstream();
    let under = DETAIL_LOADS
        .with_borrow(|loads| loads.get(&entry.id).map(|under| (Rc::clone(&under.reading), under.in_background, under.load.clone(), under.for_waiting.clone())));
    let Some((reading, in_background, load, for_waiting)) = under else {
        let reading = Reading::new(urgency, place.clone());
        // Whether the pages rest is looked at, and the page's address is found or its first
        // search takes its place in the line, now
        let fetching = pages::fetch_detail(entry, Rc::clone(&reading));
        let ends = ReadingEnds { id: entry.id, reading: Rc::clone(&reading), source: first, place };
        let load = rt::Promise::new(async move {
            let _ends = ends;
            fetching.await
        });
        DETAIL_LOADS.with_borrow_mut(|loads| {
            loads.insert(entry.id, DetailLoad { reading, in_background: urgency == Urgency::Background, load: load.clone(), for_waiting: None })
        });
        return load;
    };
    if let Some(place) = &place {
        first.release(place);
    }
    if urgency == Urgency::Background || !in_background {
        return load;
    }
    reading.set_urgency(Urgency::Waiting);
    if let Some(for_waiting) = for_waiting {
        return for_waiting;
    }
    let place = first.hold();
    reading.set_place(Some(place.clone()));
    let (id, entry) = (entry.id, entry.clone());
    let for_waiting = rt::Promise::new(async move {
        let held = HeldPlace { source: first, place };
        match load.await {
            Err(err) if !err.is_not_found() => {
                // They ask for themselves, from the place held for them. The reading that
                // failed is under way no more by now
                let entry = catalog::get_by_id(entry.id)?.unwrap_or(entry);
                read_detail(&entry, urgency, Some(held.place.clone())).await
            }
            answered => answered,
        }
    });
    DETAIL_LOADS.with_borrow_mut(|loads| {
        if let Some(under) = loads.get_mut(&id) {
            under.for_waiting = Some(for_waiting.clone());
        }
    });
    for_waiting
}

/// Read a perfume's page again in the background, unless it is being read already. Nobody
/// waits for it: a failure is logged, but not that the source cannot be asked now, nor that
/// it has no page for the perfume.
fn refresh_in_background(row: &CatalogRow) {
    if reading_detail(row.id) {
        return;
    }
    let (id, load) = (row.id, read_detail(row, Urgency::Background, None));
    rt::spawn(async move {
        if let Err(err) = load.await
            && !err.is_source_busy()
            && !err.is(ErrorKind::NotAtFirstSource)
        {
            logger::warn(format!("Background refresh of {id} failed: {}", err.message()));
        }
    });
}

/// The stored page of an entry, however old; `None` for an entry without a page, or whose
/// page has not been read.
fn stored_page(row: &CatalogRow) -> Result<Option<StoredPerfume>> {
    match row.path.as_deref().filter(|path| !path.is_empty()) {
        Some(path) => stored_perfume(&source::perfume_url(path)),
        None => Ok(None),
    }
}

/// Fetch details ahead of time so the next request is instant: the first source's page
/// when none is stored, the stored one is old or its similar perfumes are unknown (in the
/// background, unless it is being read already), and the second source's details
/// (`detailFor(row, 0)`, not waited for). Nothing happens without an entry.
///
/// The TypeScript took an id and read its entry; its one caller ([`super::search::match`])
/// has the entry, as the catalog holds it at that moment, in its hand.
pub(super) fn warm(row: Option<&CatalogRow>) -> Result<()> {
    let Some(row) = row else { return Ok(()) };
    let old = stored_page_age(row)?.is_none_or(|age| age > DETAIL_FRESH_SECONDS);
    if old || similar_of(row.id)?.is_none() {
        refresh_in_background(row);
    }
    // All of it but the waiting is done by now; what it started goes on by itself. Only
    // what is stored and cannot be read fails, at once: the TypeScript left that unhandled
    if let Some(Err(err)) = second_detail_for(row, 0).now_or_never() {
        logger::error(format!("The second source's details of perfume {} could not be warmed: {}", row.id, err.message()));
    }
    Ok(())
}

/// Age in seconds of the stored first-source page, avoiding loading and parsing full JSON columns
/// unless a test stand-in is installed.
fn stored_page_age(row: &CatalogRow) -> Result<Option<f64>> {
    let Some(path) = row.path.as_deref().filter(|path| !path.is_empty()) else { return Ok(None) };
    let url = source::perfume_url(path);
    match STORED_PERFUME_STAND_IN.with_borrow(Clone::clone) {
        Some(answer) => Ok(answer(&url).map(|cached| cached.age_seconds)),
        None => database::get_perfume_age_by_url(&url),
    }
}

/// Whether a test stand-in for `stored_perfume` is currently installed.
pub(super) fn has_stored_perfume_stand_in() -> bool {
    STORED_PERFUME_STAND_IN.with_borrow(Option::is_some)
}

/// Only the stored first-source note pyramid, avoiding loading full perfume rows when no stand-in is set.
fn stored_page_notes(row: &CatalogRow) -> Result<Option<Option<NotePyramid>>> {
    let Some(path) = row.path.as_deref().filter(|path| !path.is_empty()) else { return Ok(None) };
    let url = source::perfume_url(path);
    match STORED_PERFUME_STAND_IN.with_borrow(Clone::clone) {
        Some(answer) => Ok(answer(&url).map(|cached| cached.perfume.notes)),
        None => Ok(database::get_perfume_notes_by_url(&url)?.map(Some)),
    }
}

/// A perfume's notes from the two sources' details, as its full answer and a batch answer
/// give them. `first` is the first source's (the stored page's), `extra` the second's.
///
/// Whether the first source's levels are only estimated decides something only where both
/// sources give levels (`merge::merge_notes`): it is read from the catalog only then.
fn notes_from(id: i64, first: Option<NotePyramid>, extra: Option<&SecondDetail>) -> Result<Option<Notes>> {
    let given = |notes: &NotePyramid| !(notes.top.is_empty() && notes.heart.is_empty() && notes.base.is_empty());
    let both = first.as_ref().is_some_and(given) && extra.and_then(|extra| extra.notes.as_ref()).is_some_and(given);
    let first_is_guess = both && catalog::notes_estimated(id)?;
    Ok(merge::merge_notes(first.map(Notes::from).as_ref(), extra, first_is_guess))
}

/// [`notes_from`] when `notes_estimated` was already loaded by the caller.
pub(super) fn notes_from_prefetched(first: Option<NotePyramid>, extra: Option<&SecondDetail>, notes_estimated: bool) -> Option<Notes> {
    let given = |notes: &NotePyramid| !(notes.top.is_empty() && notes.heart.is_empty() && notes.base.is_empty());
    let both = first.as_ref().is_some_and(given) && extra.and_then(|extra| extra.notes.as_ref()).is_some_and(given);
    merge::merge_notes(first.map(Notes::from).as_ref(), extra, both && notes_estimated)
}

/// What [`stored_notes`] knows of a perfume's notes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum StoredNotes {
    /// Its details are read: these are its notes, `None` when the sources list none
    Known(Option<Notes>),
    /// Its details are still to be read, from this source
    WaitsFor(DetailSource),
}

/// One of the two sources of a perfume's details.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum DetailSource {
    First,
    Second,
}

/// A perfume's notes from stored details only, decided as its full answer decides them:
/// `Known(None)` when the sources list none; while its details are still to be read, which
/// source they wait for. When the first source has no page for it, the second source's
/// details are the whole answer, once they are read or when it has none.
///
/// `stored` is what the second source's stored details of it are (`second::stored_detail`),
/// which its caller has read for the perfume's record as well: read once, they answer both
/// `knownDetail` and `storedDetail` of the TypeScript.
pub(super) fn stored_notes(row: &CatalogRow, stored: Option<&StoredDetail>) -> Result<StoredNotes> {
    let extra = known(stored);
    if let Some(first_notes) = stored_page_notes(row)? {
        return Ok(StoredNotes::Known(notes_from(row.id, first_notes, extra)?));
    }
    // The first source has no page for it: the second source's details are the whole
    // answer, once they are read or when it has none
    if row.path.as_deref().is_some_and(|path| !path.is_empty()) || !catalog::missing_at_first(row.id)? {
        return Ok(StoredNotes::WaitsFor(DetailSource::First));
    }
    if stored.is_some() || second::linked(row.id)? == Linked::Nowhere {
        return Ok(StoredNotes::Known(notes_from(row.id, None, extra)?));
    }
    Ok(StoredNotes::WaitsFor(DetailSource::Second))
}

/// The second source's stored details that can be used (`second::known_detail`, of what
/// was read already): not those of a page that could not be read.
pub(super) fn known(stored: Option<&StoredDetail>) -> Option<&SecondDetail> {
    stored.map(|stored| &stored.detail).filter(|detail| !detail.empty)
}

/// How `detail` begins, when it is called. One is made per call and moved straight into the
/// answer's future: a box around the stored page would be an allocation for nothing.
#[allow(clippy::large_enum_variant)]
enum Begun {
    /// The page is stored, with its similar perfumes: the second source's details are
    /// asked for already
    Stored(Perfume, LocalBoxFuture<'static, Result<Option<SecondDetail>>>),
    /// The page is being read for someone waiting
    Reading(rt::Promise<Result<Perfume>>),
}

/// Full details for a catalog id: served from storage, refreshed in the background when
/// old.
///
/// Stored details answer when the similar perfumes are stored too; otherwise the page is
/// read now (`read_detail`, for someone waiting). When the first source cannot be asked
/// now, or does not have this perfume, the second may. The second source: stored data at
/// once; a first lookup may wait briefly (`SECOND_WAIT_MS`), then arrives on a later
/// call. With nothing from the first source it is all there is, and worth a longer wait
/// (`SECOND_ALONE_WAIT_MS`). With nothing from either the answer is
/// `Error::source_busy()` ("try again later"), unless the first source has no such perfume
/// and the second has been read or has none either: then what the catalog entry says is
/// all there is. An id the catalog does not have is `Error::not_found("Perfume {id}")`.
///
/// A plain `fn`: what is stored is looked at, and the reading is joined or started (which
/// takes its place in the source's line), when this is called. The tests start it, do
/// something else, and wait for it afterwards.
pub fn detail(id: i64, base_url: &str) -> LocalBoxFuture<'static, Result<Detail>> {
    let begun = (|| {
        let row = catalog::get_by_id(id)?.ok_or_else(|| Error::not_found(format!("Perfume {id}")))?;
        let begun = match stored_page(&row)? {
            Some(cached) if similar_of(id)?.is_some() => {
                if cached.age_seconds > DETAIL_FRESH_SECONDS {
                    refresh_in_background(&row);
                }
                Begun::Stored(cached.perfume, second_detail_for(&row, SECOND_WAIT_MS))
            }
            _ => Begun::Reading(read_detail(&row, Urgency::Waiting, None)),
        };
        Ok((row, begun))
    })();
    let (mut row, begun) = match begun {
        Ok(begun) => begun,
        Err(err) => return future::ready(Err(err)).boxed_local(),
    };
    let base_url = base_url.to_owned();
    async move {
        let mut absent = false;
        let (perfume, extra) = match begun {
            Begun::Stored(perfume, extra) => (Some(perfume), extra.await?),
            Begun::Reading(reading) => {
                let perfume = match reading.await {
                    Ok(perfume) => {
                        // What the page said of the entry is in the catalog now
                        row = catalog::get_by_id(id)?.ok_or_else(|| Error::not_found(format!("Perfume {id}")))?;
                        Some(perfume)
                    }
                    // The first source cannot be asked now, or does not have this perfume: the second may
                    Err(err) if err.is(ErrorKind::NotAtFirstSource) => {
                        absent = true;
                        None
                    }
                    Err(err) if err.is_source_busy() => None,
                    Err(err) => return Err(err),
                };
                // Second source: stored data at once; a first lookup may wait briefly, then arrives on a later call.
                // With nothing from the first source it is all there is, and worth a longer wait
                let wait_ms = if perfume.is_some() { SECOND_WAIT_MS } else { SECOND_ALONE_WAIT_MS };
                (perfume, second_detail_for(&row, wait_ms).await?)
            }
        };
        let perfume = match perfume {
            Some(perfume) => perfume,
            None => {
                // Nothing yet: "try again later", unless the first source has no such perfume and the
                // second has been read or has none either (then what the catalog entry says is all there is)
                if extra.is_none() && !(absent && (second::stored_detail(id)?.is_some() || second::linked(id)? == Linked::Nowhere)) {
                    return Err(Error::source_busy());
                }
                Perfume {
                    name: row.name.clone(),
                    brand: row.brand.clone(),
                    url: row.path.as_deref().filter(|path| !path.is_empty()).map(source::perfume_url).unwrap_or_default(),
                    ..Perfume::default()
                }
            }
        };
        answer(id, &row, &base_url, perfume, extra.as_ref())
    }
    .boxed_local()
}

/// The full answer for an entry, from what the two sources say of it. Nothing is waited
/// for from here on: the record reports the image as it is now.
fn answer(id: i64, row: &CatalogRow, base_url: &str, mut perfume: Perfume, extra: Option<&SecondDetail>) -> Result<Detail> {
    let Record { item, rendered_at } = items::record(row, base_url, None)?;
    let status = item.image_status;
    // The image's record has been read for the entry's own record: the time it gives is at hand
    let larger = |size: ImageSize, trim: bool| -> Result<Option<String>> {
        if status == ImageStatus::None {
            return Ok(None);
        }
        items::image_link(row, base_url, size, status, Some(rendered_at.as_deref().unwrap_or_default()), trim).map(Some)
    };
    let filled = |text: Option<String>| text.filter(|text| !text.is_empty());
    let number = |number: Option<f64>| number.filter(|number| *number != 0.0 && !number.is_nan());
    let notes = notes_from(id, perfume.notes.take(), extra)?;
    let accords =
        merge::merge_accords(perfume.accords.as_deref().unwrap_or_default(), extra.map(|extra| extra.accords.as_slice()).unwrap_or_default(), merge::ACCORDS);
    let similar_links = similar_of(id)?.unwrap_or_default();
    let similar = if similar_links.is_empty() {
        Vec::new()
    } else {
        let sim_ids: Vec<i64> = similar_links.iter().map(|s| s.id).collect();
        let entries: HashMap<i64, CatalogRow> = catalog::get_by_ids(&sim_ids)?.into_iter().map(|row| (row.id, row)).collect();
        let mut out = Vec::with_capacity(similar_links.len());
        for Similar { id, similarity } in similar_links {
            if let Some(entry) = entries.get(&id) {
                out.push(SimilarItem { item: items::to_item(entry, base_url)?, similarity });
            }
        }
        out
    };
    Ok(Detail {
        gender_from_second: if item.gender.is_none() { extra.and_then(|extra| extra.gender) } else { None },
        image_large: larger(ImageSize::Large, false)?,
        image_xl: larger(ImageSize::Xl, false)?,
        image_trimmed_large: larger(ImageSize::Large, true)?,
        image_trimmed_xl: larger(ImageSize::Xl, true)?,
        item,
        similar,
        perfumer: merge::merge_perfumers(perfume.perfumer.as_deref(), extra.map(|extra| extra.perfumers.as_slice()).unwrap_or_default()),
        notes,
        concentration: filled(perfume.concentration),
        description: filled(perfume.description),
        accords: Some(accords).filter(|accords| !accords.is_empty()),
        longevity: number(perfume.longevity),
        sillage: number(perfume.sillage),
        bottle: number(perfume.bottle_rating),
        value: number(perfume.price_value),
        rank: perfume.rank.filter(|position| *position != 0).map(|position| Rank { position, category: filled(perfume.rank_category) }),
        status: perfume.production_status.filter(|status| *status != ProductionStatus::Unknown),
    })
}

// ---------- stand-ins for tests ----------
//
// Three things the service's tests answer themselves. Each is asked through one private
// function of this file, which asks the test's stand-in first.

type SecondDetailStandIn = Rc<dyn Fn(&CatalogRow, u64) -> Result<Option<SecondDetail>>>;
type SimilarStandIn = Rc<dyn Fn(i64) -> Option<Vec<Similar>>>;
type StoredPerfumeStandIn = Rc<dyn Fn(&str) -> Option<StoredPerfume>>;

thread_local! {
    static SECOND_DETAIL_STAND_IN: RefCell<Option<SecondDetailStandIn>> = const { RefCell::new(None) };
    static SIMILAR_STAND_IN: RefCell<Option<SimilarStandIn>> = const { RefCell::new(None) };
    static STORED_PERFUME_STAND_IN: RefCell<Option<StoredPerfumeStandIn>> = const { RefCell::new(None) };
}

/// For tests: `answer(row, wait_ms)` is what the second source's details are, in place of
/// `second::detail_for` (`jest.spyOn(secondSource, 'detailFor').mockResolvedValue(..)`).
/// A test sets it before it opens a perfume: `second_detail_stand_in(|_, _| Ok(None))`.
pub fn second_detail_stand_in(answer: impl Fn(&CatalogRow, u64) -> Result<Option<SecondDetail>> + 'static) {
    SECOND_DETAIL_STAND_IN.set(Some(Rc::new(answer)));
}

/// For tests: the second source's details are `second::detail_for`'s again.
pub fn no_second_detail_stand_in() {
    SECOND_DETAIL_STAND_IN.set(None);
}

/// The second source's details of a perfume, waited for up to `wait_ms`
/// (`second::detail_for`, which does all but the waiting when it is called): the test's
/// stand-in when there is one. Asked by `warm` (not waited for) and `detail`.
fn second_detail_for(row: &CatalogRow, wait_ms: u64) -> LocalBoxFuture<'static, Result<Option<SecondDetail>>> {
    match SECOND_DETAIL_STAND_IN.with_borrow(Clone::clone) {
        Some(answer) => future::ready(answer(row, wait_ms)).boxed_local(),
        None => second::detail_for(row, wait_ms),
    }
}

/// For tests: `answer(id)` is what is stored of a perfume's similar perfumes, in place of
/// `catalog::get_similar` (`jest.spyOn(catalog, 'getSimilar').mockReturnValue([])`). A test
/// that opens perfumes without their pages being read sets `similar_stand_in(|_| Some(Vec::new()))`.
pub fn similar_stand_in(answer: impl Fn(i64) -> Option<Vec<Similar>> + 'static) {
    SIMILAR_STAND_IN.set(Some(Rc::new(answer)));
}

/// For tests: the similar perfumes are the stored ones again.
pub fn no_similar_stand_in() {
    SIMILAR_STAND_IN.set(None);
}

/// The stored similar perfumes of a perfume (`catalog::get_similar`); `None` while its
/// page has not been read: the test's stand-in when there is one. Asked by `warm` and `detail`.
fn similar_of(id: i64) -> Result<Option<Vec<Similar>>> {
    match SIMILAR_STAND_IN.with_borrow(Clone::clone) {
        Some(answer) => Ok(answer(id)),
        None => catalog::get_similar(id),
    }
}

/// For tests: `answer(url)` is what is stored of the perfume page at `url`, in place of
/// `database::get_perfume_by_url_any_age` (the tests' `jest.mock` of the database answers
/// every address with a fresh, empty perfume:
/// `stored_perfume_stand_in(|_| Some(StoredPerfume { perfume: Perfume::default(), age_seconds: 0.0 }))`).
/// What a reading saves is still saved in the database (`database::save_perfume`): the
/// tests' `saved` is what is in its table.
pub fn stored_perfume_stand_in(answer: impl Fn(&str) -> Option<StoredPerfume> + 'static) {
    STORED_PERFUME_STAND_IN.set(Some(Rc::new(answer)));
}

/// For tests: stored perfume pages are the database's again.
pub fn no_stored_perfume_stand_in() {
    STORED_PERFUME_STAND_IN.set(None);
}

/// The stored details of the perfume page at `url`, however old
/// (`database::get_perfume_by_url_any_age`): the test's stand-in when there is one. Asked
/// by `warm`, `stored_notes` and `detail`.
fn stored_perfume(url: &str) -> Result<Option<StoredPerfume>> {
    match STORED_PERFUME_STAND_IN.with_borrow(Clone::clone) {
        Some(answer) => Ok(answer(url)),
        None => database::get_perfume_by_url_any_age(url),
    }
}

/// What the tests of this owner's files are made of.
#[cfg(test)]
#[path = "kit_test.rs"]
pub(super) mod kit;

#[cfg(test)]
#[path = "details_test.rs"]
mod tests;

/// The search and the details against the TypeScript, scenario by scenario.
#[cfg(test)]
#[path = "replay_test.rs"]
mod replay;
