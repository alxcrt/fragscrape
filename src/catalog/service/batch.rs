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

use futures::future::join_all;
use serde::Serialize;

use super::details::{self, DetailSource, StoredNotes};
use super::items::{self, Item};
use super::pages;
use crate::catalog::catalog::{self, CatalogRow};
use crate::catalog::merge::Notes;
use crate::catalog::second;
use crate::catalog::source;
use crate::catalog::upstream::Urgency;
use crate::errors::{ErrorKind, Result};
use crate::{clock, logger, rt};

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
/// Synchronous, as in the TypeScript: the readings ahead it starts are promises of their
/// own.
pub fn batch(ids: &[i64], base_url: &str, with_notes: bool) -> Result<Batch> {
    let rows = catalog::get_by_ids(ids)?;
    let mut items = Vec::with_capacity(rows.len());
    if !with_notes {
        for row in &rows {
            items.push(BatchItem { item: items::to_item(row, base_url)?, notes: None, notes_pending: None });
        }
        return Ok(Batch { items, pending: false });
    }
    let now = clock::now_ms();
    // Each source is asked once per answer whether it can be asked in the background now
    let (mut first, mut second) = (None, None);
    let mut can_ask = |from: DetailSource| -> Result<bool> {
        Ok(match from {
            DetailSource::First => match first {
                Some(can) => can,
                None => *first.insert(now >= pages::pages_off_until() && source::upstream().budget_left(Urgency::Background)?),
            },
            DetailSource::Second => match second {
                Some(can) => can,
                None => *second.insert(second::upstream().budget_left(Urgency::Background)?),
            },
        })
    };
    let mut pending = false;
    for row in &rows {
        // The second source's stored details, read once: for the record's rating and for the notes
        let stored = second::stored_detail(row.id)?;
        let item = items::record(row, base_url, Some(details::known(stored.as_ref())))?.item;
        let from = match details::stored_notes(row, stored.as_ref())? {
            StoredNotes::Known(notes) => {
                items.push(BatchItem { item, notes, notes_pending: None });
                continue;
            }
            StoredNotes::WaitsFor(from) => from,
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
