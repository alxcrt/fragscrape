//! Basic records for several perfumes at once, with their notes where asked for, and the
//! reading ahead of the details those notes wait for.
//!
//! Owner A. `service.ts` 574–647: `BatchItem`, `BATCH_READ_AHEAD`, `READ_AHEAD_AGAIN_MS`,
//! `readingAhead`, `readAheadFailedAt`, `forgetReadAhead`, `detailsIdle`, `batch`,
//! `readAhead`.
//!
//! Private to this file: `read_ahead(row: &CatalogRow, from: DetailSource)` (synchronous:
//! starts the reading and keeps its end in [`READING_AHEAD`]).

use std::cell::RefCell;
use std::collections::HashMap;
use std::future::Future;
use std::sync::LazyLock;

use futures::future::join_all;
use serde::Serialize;

use super::details::{self, DetailSource, StoredNotes};
use super::image_state::ImageStatus;
use super::items::{self, Item, PrefetchedMeta};
use super::pages;
use crate::catalog::catalog::{self, CatalogRow, ImageBounds};
use crate::catalog::cutout::IMAGE_SIZES;
use crate::catalog::merge::Notes;
use crate::catalog::second::{self, SecondDetail};
use crate::catalog::source;
use crate::catalog::upstream::Urgency;
use crate::errors::{ErrorKind, Result};
use crate::types::NotePyramid;
use crate::{clock, config, database, js, logger, rt};

/// A record of a batch answer: with `include=notes`, the perfume's notes, or
/// `notesPending` while its details are still to be read.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BatchItem {
    #[serde(flatten)]
    pub item: Item,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub notes: Option<Notes>,
    /// Only ever `Some(true)` (`notesPending?: true`)
    #[serde(skip_serializing_if = "Option::is_none")]
    pub notes_pending: Option<bool>,
}

/// What [`batch`] answers: the records, and whether any of them still waits for its notes.
/// The route sends `items`; `pending` makes its answer one that is not the last word.
#[derive(Debug, Clone, PartialEq)]
pub struct Batch {
    pub items: Vec<BatchItem>,
    pub pending: bool,
}

/// At most this many perfumes are read ahead for batch answers at a time, however many
/// calls come: the rest come with later calls. Reading ahead is background work within the
/// sources' budgets, and a burst of it would queue in front of people waiting. A perfume
/// whose reading failed after asking (its page is gone, the source did not answer) is not
/// read ahead again for [`READ_AHEAD_AGAIN_MS`]; one the budget or a pause held back is
/// read at the next call.
const BATCH_READ_AHEAD: usize = 3;
const READ_AHEAD_AGAIN_MS: i64 = 15 * 60 * 1000;

thread_local! {
    /// The readings ahead under way, by catalog id: each ends when its reading has ended
    /// and what that meant has been noted
    static READING_AHEAD: RefCell<HashMap<i64, rt::Promise<()>>> = RefCell::new(HashMap::new());
    /// When (ms since the epoch) the reading ahead of a perfume last failed after asking
    static READ_AHEAD_FAILED_AT: RefCell<HashMap<i64, i64>> = RefCell::new(HashMap::new());
}

/// For tests: forget which readings ahead failed.
pub fn forget_read_ahead() {
    READ_AHEAD_FAILED_AT.with_borrow_mut(HashMap::clear);
}

/// For tests: resolves once no perfume page is being read, ahead or otherwise.
///
/// `async fn`: it only waits, again and again, for what is under way
/// (`details::detail_loads` and `READING_AHEAD`) until there is nothing.
pub async fn details_idle() {
    loop {
        // What waited for a reading that has just ended goes on first: it may start another
        // (someone who joined a reading that failed asks for themselves)
        rt::settle().await;
        let loads = details::detail_loads();
        let ahead: Vec<rt::Promise<()>> = READING_AHEAD.with_borrow(|ahead| ahead.values().cloned().collect());
        if loads.is_empty() && ahead.is_empty() {
            return;
        }
        join_all(loads).await;
        join_all(ahead).await;
    }
}

/// Basic records for several ids, in the order given (unknown ids left out). With
/// `with_notes`, each perfume's notes from its stored details, the same notes its full
/// answer gives, and no request made while the caller waits. A perfume whose details have
/// not been read yet has `notesPending` and no notes; a few are read in the background at a
/// time, so asking again later finds them. `pending`: whether any is.
///
/// Only a source that can be asked in the background now is read from: a perfume waiting
/// for one that cannot (it rests, or its background share is used up) takes no place from
/// the ones after it, and starts no reading a person's request for the same perfume would
/// join and fail with.
///
/// While the first source rests (after a refusal, or after foreign pages) a perfume's full
/// answer is what the second source says of it, and so are its notes here; with nothing
/// stored from the second, that is what is read ahead. Until 3.0.1 they were `notesPending`
/// for as long as the rest lasted, beside a full answer that had them. The first source's
/// page, once it is read, is announced by `changes` as any other.
///
/// Synchronous, as in the TypeScript: the readings ahead it starts are promises of their
/// own.
struct BatchRow {
    row: CatalogRow,
    has_final: bool,
    bounds: Option<ImageBounds>,
    rendered_at: Option<String>,
    aspect: Option<f64>,
    has_second_photo: bool,
    second_link_nowhere: bool,
    second_data: Option<String>,
    notes_estimated: bool,
    first_missing: bool,
    has_perfume_page: bool,
    notes_top: Option<String>,
    notes_heart: Option<String>,
    notes_base: Option<String>,
}

fn load_batch_rows(ids: &[i64], with_notes: bool, use_perfume_join: bool) -> Result<HashMap<i64, BatchRow>> {
    if ids.is_empty() {
        return Ok(HashMap::new());
    }
    let json = js::json(ids);
    let mut rows = HashMap::with_capacity(ids.len());
    if with_notes && use_perfume_join {
        static SQL: LazyLock<String> = LazyLock::new(|| {
            format!(
                "SELECT {cols},
                        EXISTS(SELECT 1 FROM image_cache_v4 ic WHERE ic.id = c.id AND ic.width = {small}),
                        m.bounds, m.rendered_at, m.aspect,
                        sl.sid, sl.path, sl.checked_at,
                        (sl.photo_none_at IS NOT NULL AND sl.photo_none_at >= datetime('now', '-{photo_none} days')),
                        sd.data,
                        c.notes_estimated,
                        (fm.id IS NOT NULL),
                        (p.id IS NOT NULL), p.notes_top, p.notes_heart, p.notes_base
                 FROM catalog c
                 LEFT JOIN image_meta m ON m.id = c.id
                 LEFT JOIN second_link sl ON sl.id = c.id
                 LEFT JOIN (SELECT id, data FROM second_detail) sd ON sd.id = c.id
                 LEFT JOIN first_missing fm ON fm.id = c.id
                 LEFT JOIN perfumes p ON c.path IS NOT NULL AND c.path != '' AND p.url = (?2 || c.path)
                 WHERE c.id IN (SELECT value FROM json_each(?1))",
                cols = catalog::ROW_OF_C,
                small = IMAGE_SIZES.small,
                photo_none = second::PHOTO_NONE_DAYS,
            )
        });
        let prefix = format!("{}/Perfumes/", config::get().scraper_base_url);
        let fetched = catalog::raw_db().all(&SQL, (&json, &prefix), |row| {
            let catalog_row = catalog::catalog_row(row)?;
            let has_final = row.get::<_, i64>(11)? != 0;
            let bounds: Option<String> = row.get(12)?;
            let rendered_at: Option<String> = row.get(13)?;
            let aspect = catalog::real(row, 14)?;
            let sl_sid: Option<i64> = row.get(15)?;
            let sl_path: Option<String> = row.get(16)?;
            let sl_checked_at: Option<String> = row.get(17)?;
            let sl_no_photo: Option<i64> = row.get(18)?;
            let second_data: Option<String> = row.get(19)?;
            let notes_estimated = catalog::whole(row, 20)? == Some(1);
            let first_missing = row.get::<_, i64>(21)? != 0;
            let has_perfume_page = row.get::<_, i64>(22)? != 0;
            let notes_top: Option<String> = row.get(23)?;
            let notes_heart: Option<String> = row.get(24)?;
            let notes_base: Option<String> = row.get(25)?;
            Ok((
                catalog_row,
                has_final,
                bounds,
                rendered_at,
                aspect,
                sl_sid,
                sl_path,
                sl_checked_at,
                sl_no_photo,
                second_data,
                notes_estimated,
                first_missing,
                has_perfume_page,
                notes_top,
                notes_heart,
                notes_base,
            ))
        })?;
        for (
            row,
            has_final,
            bounds,
            rendered_at,
            aspect,
            sl_sid,
            sl_path,
            sl_checked_at,
            sl_no_photo,
            second_data,
            notes_estimated,
            first_missing,
            has_perfume_page,
            notes_top,
            notes_heart,
            notes_base,
        ) in fetched
        {
            let has_link = sl_sid.is_some_and(|s| s != 0) && sl_path.as_deref().is_some_and(|p| !p.is_empty());
            let has_second_photo = has_link && sl_no_photo != Some(1);
            let second_link_nowhere = !has_link && sl_checked_at.as_deref().is_some_and(|at| second::age_days(at) < f64::from(second::RECHECK_DAYS));
            let parsed_bounds = if has_final { catalog::parse_image_bounds(bounds.as_deref())? } else { None };
            rows.insert(
                row.id,
                BatchRow {
                    row,
                    has_final,
                    bounds: parsed_bounds,
                    rendered_at: if has_final { rendered_at } else { None },
                    aspect: if has_final { aspect } else { None },
                    has_second_photo,
                    second_link_nowhere,
                    second_data,
                    notes_estimated,
                    first_missing,
                    has_perfume_page,
                    notes_top,
                    notes_heart,
                    notes_base,
                },
            );
        }
    } else {
        static SQL: LazyLock<String> = LazyLock::new(|| {
            format!(
                "SELECT {cols},
                        EXISTS(SELECT 1 FROM image_cache_v4 ic WHERE ic.id = c.id AND ic.width = {small}),
                        m.bounds, m.rendered_at, m.aspect,
                        sl.sid, sl.path,
                        (sl.photo_none_at IS NOT NULL AND sl.photo_none_at >= datetime('now', '-{photo_none} days')),
                        sd.data
                 FROM catalog c
                 LEFT JOIN image_meta m ON m.id = c.id
                 LEFT JOIN second_link sl ON sl.id = c.id
                 LEFT JOIN (SELECT id, data FROM second_detail) sd ON sd.id = c.id
                 WHERE c.id IN (SELECT value FROM json_each(?1))",
                cols = catalog::ROW_OF_C,
                small = IMAGE_SIZES.small,
                photo_none = second::PHOTO_NONE_DAYS,
            )
        });
        let fetched = catalog::raw_db().all(&SQL, [&json], |row| {
            let catalog_row = catalog::catalog_row(row)?;
            let has_final = row.get::<_, i64>(11)? != 0;
            let bounds: Option<String> = row.get(12)?;
            let rendered_at: Option<String> = row.get(13)?;
            let aspect = catalog::real(row, 14)?;
            let sl_sid: Option<i64> = row.get(15)?;
            let sl_path: Option<String> = row.get(16)?;
            let sl_no_photo: Option<i64> = row.get(17)?;
            let second_data: Option<String> = row.get(18)?;
            Ok((catalog_row, has_final, bounds, rendered_at, aspect, sl_sid, sl_path, sl_no_photo, second_data))
        })?;
        for (row, has_final, bounds, rendered_at, aspect, sl_sid, sl_path, sl_no_photo, second_data) in fetched {
            let has_link = sl_sid.is_some_and(|s| s != 0) && sl_path.as_deref().is_some_and(|p| !p.is_empty());
            let has_second_photo = has_link && sl_no_photo != Some(1);
            let parsed_bounds = if has_final { catalog::parse_image_bounds(bounds.as_deref())? } else { None };
            rows.insert(
                row.id,
                BatchRow {
                    row,
                    has_final,
                    bounds: parsed_bounds,
                    rendered_at: if has_final { rendered_at } else { None },
                    aspect: if has_final { aspect } else { None },
                    has_second_photo,
                    second_link_nowhere: false,
                    second_data,
                    notes_estimated: false,
                    first_missing: false,
                    has_perfume_page: false,
                    notes_top: None,
                    notes_heart: None,
                    notes_base: None,
                },
            );
        }
    }
    Ok(rows)
}

fn batch_image_status(row: &BatchRow) -> ImageStatus {
    let has_photo = row.row.image.as_deref().is_some_and(|image| !image.is_empty()) || row.has_second_photo;
    if !has_photo {
        ImageStatus::None
    } else if row.has_final {
        ImageStatus::Ready
    } else {
        ImageStatus::Pending
    }
}

pub fn batch(ids: &[i64], base_url: &str, with_notes: bool) -> Result<Batch> {
    if !with_notes && ids.is_empty() {
        return Ok(Batch { items: Vec::new(), pending: false });
    }
    let use_perfume_join = with_notes && !details::has_stored_perfume_stand_in();
    let loaded = load_batch_rows(ids, with_notes, use_perfume_join)?;
    let mut items = Vec::with_capacity(ids.len());
    if !with_notes {
        for &id in ids {
            let Some(entry) = loaded.get(&id) else { continue };
            let status = batch_image_status(entry);
            let second_rating = match entry.second_data.as_deref() {
                Some(data) => second::parse_rating_only(data)?,
                None => None,
            };
            let item = items::item_from_prefetched(
                &entry.row,
                base_url,
                PrefetchedMeta {
                    status,
                    rendered_at: if status == ImageStatus::Ready { entry.rendered_at.clone() } else { None },
                    bounds: if status == ImageStatus::Ready { entry.bounds } else { None },
                    aspect: if status == ImageStatus::Ready { entry.aspect } else { None },
                    second_rating,
                },
            )?;
            items.push(BatchItem { item, notes: None, notes_pending: None });
        }
        return Ok(Batch { items, pending: false });
    }
    let now = clock::now_ms();
    // Each source is asked once per answer whether it can be asked in the background now
    let (mut first, mut second_budget) = (None, None);
    let mut can_ask = |from: DetailSource| -> Result<bool> {
        Ok(match from {
            DetailSource::First => match first {
                Some(can) => can,
                None => *first.insert(now >= pages::pages_off_until() && source::upstream().budget_left(Urgency::Background)?),
            },
            DetailSource::Second => match second_budget {
                Some(can) => can,
                None => *second_budget.insert(second::upstream().budget_left(Urgency::Background)?),
            },
        })
    };
    // ...and whether the first rests: then it is asked for nobody, not even someone waiting
    let mut resting = None;
    let mut first_rests = || -> Result<bool> {
        Ok(match resting {
            Some(rests) => rests,
            None => *resting.insert(now < pages::pages_off_until() || source::upstream().paused()?),
        })
    };
    let mut pending = false;
    for &id in ids {
        let Some(entry) = loaded.get(&id) else { continue };
        let row = &entry.row;
        let status = batch_image_status(entry);
        let parsed_detail: Option<SecondDetail> = match entry.second_data.as_deref() {
            Some(data) => Some(serde_json::from_str(data)?),
            None => None,
        };
        let extra = parsed_detail.as_ref().filter(|detail| !detail.empty);
        let item = items::item_from_prefetched(
            row,
            base_url,
            PrefetchedMeta {
                status,
                rendered_at: if status == ImageStatus::Ready { entry.rendered_at.clone() } else { None },
                bounds: if status == ImageStatus::Ready { entry.bounds } else { None },
                aspect: if status == ImageStatus::Ready { entry.aspect } else { None },
                second_rating: extra.map(|detail| (detail.rating, detail.votes)),
            },
        )?;
        let stored_notes = if use_perfume_join {
            if entry.has_perfume_page {
                let first_notes = NotePyramid {
                    top: database::parse_stored_names(entry.notes_top.as_deref(), "notes_top")?,
                    heart: database::parse_stored_names(entry.notes_heart.as_deref(), "notes_heart")?,
                    base: database::parse_stored_names(entry.notes_base.as_deref(), "notes_base")?,
                };
                StoredNotes::Known(details::notes_from_prefetched(Some(first_notes), extra, entry.notes_estimated))
            } else if row.path.as_deref().is_some_and(|path| !path.is_empty()) || !entry.first_missing {
                StoredNotes::WaitsFor(DetailSource::First)
            } else if parsed_detail.is_some() || entry.second_link_nowhere {
                StoredNotes::Known(details::notes_from_prefetched(None, extra, entry.notes_estimated))
            } else {
                StoredNotes::WaitsFor(DetailSource::Second)
            }
        } else {
            let stored_detail = parsed_detail.clone().map(|detail| second::StoredDetail { detail, fresh: true });
            details::stored_notes(row, stored_detail.as_ref())?
        };
        let from = match stored_notes {
            StoredNotes::Known(notes) => {
                items.push(BatchItem { item, notes, notes_pending: None });
                continue;
            }
            StoredNotes::WaitsFor(from) => from,
        };
        // While the first source rests the second's word is the answer, as in the full answer
        let from = if from == DetailSource::First && first_rests()? {
            if let Some(notes) = details::notes_from_prefetched(None, extra, entry.notes_estimated) {
                items.push(BatchItem { item, notes: Some(notes), notes_pending: None });
                continue;
            }
            // (Read already, or known to have no such perfume: there is only the first to wait for)
            if parsed_detail.is_some() || second::linked(row.id)? == second::Linked::Nowhere { DetailSource::First } else { DetailSource::Second }
        } else {
            from
        };
        items.push(BatchItem { item, notes: None, notes_pending: Some(true) });
        pending = true;
        let (reading, already) = READING_AHEAD.with_borrow(|ahead| (ahead.len(), ahead.contains_key(&row.id)));
        if reading < BATCH_READ_AHEAD
            && !already
            && !details::reading_detail(row.id)
            && READ_AHEAD_FAILED_AT.with_borrow(|failed| failed.get(&row.id).is_none_or(|at| now - at >= READ_AHEAD_AGAIN_MS))
            && can_ask(from)?
        {
            read_ahead(row, from);
        }
    }
    READ_AHEAD_FAILED_AT.with_borrow_mut(|failed| {
        if failed.len() > FAILURES_KEPT {
            failed.retain(|_, at| now - *at < READ_AHEAD_AGAIN_MS);
        }
    });
    Ok(Batch { items, pending })
}

/// From this many remembered failures on, those that no longer hold anything back are forgotten.
const FAILURES_KEPT: usize = 5000;

/// A reading ahead ends, however it ends (the TypeScript's `finally`): another may be
/// started in its place.
struct ReadAheadEnds(i64);

impl Drop for ReadAheadEnds {
    fn drop(&mut self) {
        // (Not at the thread's end, when the readings are gone already)
        let _ = READING_AHEAD.try_with(|ahead| ahead.borrow_mut().remove(&self.0));
    }
}

/// Read in the background the one source a perfume's notes wait for. The reading is
/// started when this is called, and its end is kept in [`READING_AHEAD`] until then.
fn read_ahead(row: &CatalogRow, from: DetailSource) {
    let settled = match from {
        DetailSource::First => rt::Promise::new(noted(row.id, details::read_detail(row, Urgency::Background, None))),
        DetailSource::Second => rt::Promise::new(noted(row.id, second::fetch_detail(row, Urgency::Background))),
    };
    READING_AHEAD.with_borrow_mut(|ahead| ahead.insert(row.id, settled));
}

/// The end of a reading ahead, and what it meant: a reading that failed after asking is
/// remembered and logged; one for which nothing was asked (the budget, a pause), or which
/// found that the first source has no page, is not: the next call goes on.
fn noted<T: Clone + 'static>(id: i64, reading: rt::Promise<Result<T>>) -> impl Future<Output = ()> {
    let ends = ReadAheadEnds(id);
    async move {
        let _ends = ends;
        if let Err(err) = reading.await
            && !err.is_source_busy()
            && !err.is(ErrorKind::NotAtFirstSource)
        {
            READ_AHEAD_FAILED_AT.with_borrow_mut(|failed| failed.insert(id, clock::now_ms()));
            logger::warn(format!("Reading ahead the details of {id} failed: {}", err.message()));
        }
    }
}

#[cfg(test)]
#[path = "batch_test.rs"]
mod tests;
