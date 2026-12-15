//! Keeping the stored cut-outs in order: the one-time repairs and backfills made at the
//! start, and the check of cut-outs made by the glass repair as it was before.
//!
//! Owner B. `service.ts` 1358–1375 (`purgeUncutImages`) and 1493–1675
//! (`backfillImageAspect`, `backfillImageMeta`, `migrateInt8Renders`,
//! `redoSecondPhotoChoices`, the `RECHECK_*` constants, `MASK_DIFFERENCE`, `SAME_PHOTO`,
//! `recheckOne`, `rechecking`, `recheckGlass`), with `STALE` (1271–1272).
//!
//! Owner A's `seed` calls everything here, in the TypeScript's order.
//!
//! Private to this file: `recheck_one(id)` with `enum Verdict { Same, Changed, Unknown }`, a
//! plain `fn` that answers with the check on its way (what it reads, and its download's
//! place, are had when it is called).
//!
//! What it is made with, all merged: `cutout::{IMAGE_SIZES, aspect_of, opaque_bounds}`,
//! `image_ai::mask_needs_refine()`, `image_worker_client::seal_in_worker`, and the mark of a
//! cut-out the check found would come out differently (rendered again when its turn
//! comes), `pinned::STALE_MODEL` (`"stale"`): `const STALE: &str = pinned::STALE_MODEL;`

use std::cell::Cell;

use bytes::Bytes;
use futures::FutureExt;
use futures::future::{self, LocalBoxFuture};
use rusqlite::params;

use super::image_state::{earlier_recipe, outdated, render_id};
use super::photos::download;
use super::render::{Priority, check_mask, enqueue_image};
use crate::catalog::catalog;
use crate::catalog::cutout::{IMAGE_SIZES, aspect_of, opaque_bounds};
use crate::catalog::image_ai::mask_needs_refine;
use crate::catalog::image_worker_client::seal_in_worker;
use crate::catalog::normalize::{Belongs, photo_belongs};
use crate::catalog::pinned;
use crate::catalog::second;
use crate::catalog::source::image_url;
use crate::errors::Result;
use crate::pixels::{self, Fit, Kernel};
use crate::{clock, logger, rt};

/// Between two cut-outs checked, so the photo downloads are spaced out.
pub const RECHECK_GAP_MS: u64 = 700;
/// Before what could not be checked is tried once more at the end of a pass
const RECHECK_RETRY_MS: u64 = 60 * 1000;
/// After this many cut-outs in a row that could not be checked, the photo host or the worker is down...
const RECHECK_FAILURES: u32 = 5;
/// ...and the check waits this long, this many times, before it leaves the rest for the next start
pub const RECHECK_PAUSE_MS: u64 = 10 * 60 * 1000;
const RECHECK_PAUSES: u32 = 12;
/// A change of the mask by more than this is one to render again for (a new fill moves a pixel by 128 or more)
const MASK_DIFFERENCE: u8 = 40;
/// Mean colour difference per channel up to which a stored cut-out shows the photo it is compared with
const SAME_PHOTO: f64 = 8.0;
/// A cut-out that the check found would come out differently: rendered again when its turn comes.
const STALE: &str = pinned::STALE_MODEL;

thread_local! {
    /// Whether the glass check is under way
    static RECHECKING: Cell<bool> = const { Cell::new(false) };
}

/// One-time cleanup: images stored before every background was cut out (grey or
/// coloured studio backgrounds) have no transparency; drop them so they re-render.
/// Answers how many were dropped.
///
/// `async fn`: `seed` awaits it where it calls it, and it changes nothing before its first
/// await.
#[allow(dead_code)] // called by owner A's `seed` alone (start.rs)
pub(super) async fn purge_uncut_images() -> Result<usize> {
    let mut purged = 0;
    for id in catalog::final_image_ids(IMAGE_SIZES.small)? {
        let Some(image) = catalog::get_image(id, IMAGE_SIZES.small)? else { continue };
        if rt::blocking(move || pixels::decode(&image.data).map(|picture| picture.is_opaque())).await? {
            catalog::delete_final_images(id)?;
            purged += 1;
        }
    }
    if purged > 0 {
        logger::info(format!("Re-rendering {purged} images that kept their background"));
    }
    Ok(purged)
}

/// Record the trimmed image's proportions for cut-outs rendered before they were. One
/// unreadable image does not stop the rest.
///
/// `async fn`: `seed` and the tests await it where they call it, and it changes nothing
/// before its first await.
pub async fn backfill_image_aspect() -> Result<()> {
    for id in catalog::images_without_aspect()? {
        let image = match catalog::get_image(id, IMAGE_SIZES.small)? {
            Some(image) => Some(image),
            None => catalog::get_image(id, IMAGE_SIZES.large)?,
        };
        let bounds = catalog::get_image_meta(id)?.and_then(|meta| meta.bounds);
        let (Some(image), Some(bounds)) = (image, bounds) else { continue };
        // One unreadable image must not stop the rest
        let size = rt::blocking(move || pixels::metadata(&image.data).ok()).await.filter(|size| size.width != 0 && size.height != 0);
        let aspect = size.and_then(|size| aspect_of(Some(&bounds), size.width, size.height)).filter(|aspect| *aspect != 0.0 && !aspect.is_nan());
        if let Some(aspect) = aspect {
            catalog::set_image_aspect(id, aspect)?;
        }
    }
    Ok(())
}

/// Measure opaque bounds for images rendered before bounds were recorded.
///
/// `async fn`: `seed` awaits it where it calls it, and it changes nothing before its first
/// await.
#[allow(dead_code)] // called by owner A's `seed` alone (start.rs)
pub(super) async fn backfill_image_meta() -> Result<()> {
    for id in catalog::final_image_ids_without_meta(IMAGE_SIZES.large)? {
        let Some(image) = catalog::get_image(id, IMAGE_SIZES.large)? else { continue };
        let bounds = rt::blocking(move || pixels::decode_rgba(&image.data).map(|picture| opaque_bounds(&picture.data, picture.width, picture.height))).await?;
        let rendered_at = match catalog::image_rendered_at(id)? {
            Some(rendered_at) => rendered_at,
            None => clock::sql_datetime(clock::now_ms()),
        };
        catalog::set_image_bounds(id, bounds.as_ref(), &rendered_at)?;
    }
    Ok(())
}

/// One-time (28 Nov): cut-outs rendered by the retired INT8 build (from its deploy at
/// 00:54 UTC) notched clear-glass edges. Record each image's model and real render
/// time, and queue the INT8 ones for a full-precision re-render (served until replaced).
/// (`catalog::run_once("2026-11-28-int8-rerender", ..)`.)
#[allow(dead_code)] // called by owner A's `seed` alone (start.rs)
pub(super) fn migrate_int8_renders() -> Result<()> {
    let done = catalog::run_once("2026-11-28-int8-rerender", || {
        let db = catalog::raw_db();
        db.exec(
            "UPDATE image_meta SET
               rendered_at = COALESCE((SELECT fetched_at FROM image_cache_v4 i WHERE i.id = image_meta.id AND i.width = 240), rendered_at),
               model = CASE WHEN (SELECT fetched_at FROM image_cache_v4 i WHERE i.id = image_meta.id AND i.width = 240) >= '2026-11-28 00:54:00'
                            THEN 'bria-int8' ELSE 'bria' END",
        )?;
        db.exec(
            "INSERT OR IGNORE INTO image_jobs (id, priority)
             SELECT id, 0 FROM image_meta WHERE model = 'bria-int8'",
        )
    })?;
    if done {
        logger::info("Queued INT8 cut-outs for a full-precision re-render");
    }
    Ok(())
}

/// One-time (2 December 2026): the second photo used to win when its "product" was larger,
/// and a photo of the bottle in front of its box, or in a scene, was larger. The choices
/// for the second photo are made again under the rule that it must show the same lone
/// bottle (`second_photo_is_better`); the enrichment does that in the background, most
/// popular first, and queues a new cut-out for each perfume whose choice changes.
/// (`catalog::run_once("2026-12-02-second-photo-same-bottle", ..)`.)
#[allow(dead_code)] // called by owner A's `seed` alone (start.rs)
pub(super) fn redo_second_photo_choices() -> Result<()> {
    let mut reopened = 0;
    catalog::run_once("2026-12-02-second-photo-same-bottle", || {
        reopened = second::reopen_second_photo_choices()?;
        Ok(())
    })?;
    if reopened > 0 {
        logger::info(format!("Choosing again between the photos of {reopened} perfumes"));
    }
    Ok(())
}

/// One-time (15 December 2026): a perfume was said to have no counterpart at the second source
/// for two weeks, also when its entry had gained its year since, or when the first source only
/// writes it differently (`names::match_entry_written_otherwise`). Those are looked for again.
/// (`catalog::run_once("2026-12-15-missing-counterparts", ..)`.)
pub(super) fn look_again_for_missing_counterparts() -> Result<()> {
    let mut forgotten = 0;
    catalog::run_once("2026-12-15-missing-counterparts", || {
        forgotten = second::forget_missing_counterparts()?;
        Ok(())
    })?;
    if forgotten > 0 {
        logger::info(format!("Looking again for {forgotten} perfumes at the second source"));
    }
    Ok(())
}

/// What the current glass repair makes of a stored cut-out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Verdict {
    Same,
    Changed,
    /// Its photo or the worker cannot be had right now
    Unknown,
}

/// A stored cut-out beside the photo it shows: the cut-out's mask, and the photo at the
/// cut-out's size (RGBA).
struct Compared {
    width: usize,
    height: usize,
    alpha: Vec<u8>,
    photo: Vec<u8>,
}

/// Lay a stored cut-out beside a photo. `None` when the cut-out does not show that photo:
/// where it is solid, its colours are not the photo's. Plain computing.
fn compare(stored: &[u8], photo: &[u8]) -> Result<Option<Compared>> {
    let cut_out = pixels::decode_rgba(stored)?;
    let (width, height) = (cut_out.width, cut_out.height);
    let photo = pixels::decode_for_resize(photo, width, height, Fit::Fill)?;
    let photo = if (photo.width, photo.height) == (width, height) { photo } else { photo.resize(width, height, Kernel::Lanczos3)? }.into_rgba();
    let mut alpha = Vec::with_capacity(width * height);
    let (mut opaque, mut off) = (0u64, 0u64);
    for (shown, taken) in cut_out.data.as_chunks::<4>().0.iter().zip(photo.data.as_chunks::<4>().0) {
        alpha.push(shown[3]);
        if shown[3] != 255 {
            continue;
        }
        opaque += 1;
        off += u64::from(shown[0].abs_diff(taken[0])) + u64::from(shown[1].abs_diff(taken[1])) + u64::from(shown[2].abs_diff(taken[2]));
    }
    // Not the photo this cut-out shows. Whatever the reason (the catalog entry may point at
    // the wrong photo), the cut-out that is stored is not replaced on that evidence
    if opaque == 0 || off as f64 / opaque as f64 / 3.0 > SAME_PHOTO {
        return Ok(None);
    }
    Ok(Some(Compared { width, height, alpha, photo: photo.data }))
}

/// A check of one cut-out, on its way.
type Checking = LocalBoxFuture<'static, Result<Verdict>>;

/// What the current glass repair makes of a stored cut-out: [`Verdict::Same`],
/// [`Verdict::Changed`], or [`Verdict::Unknown`] when its photo or the worker cannot be
/// had right now. The stored mask already carries the earlier repair, so only what the
/// repair newly restores shows as a change (the haze it clears around a restored part
/// comes with it; haze around a part the earlier repair had already filled is cleared only
/// when the cut-out is rendered again for another reason).
///
/// A plain `fn`: what is stored of the cut-out is read, and its photo's download given its
/// place, when this is called (the TypeScript's part before its first `await`).
fn recheck_one(id: i64) -> Checking {
    let begin = || -> Result<Checking> {
        let meta = catalog::get_image_meta(id)?;
        let stored = match catalog::get_image(id, IMAGE_SIZES.xl)? {
            Some(stored) => Some(stored),
            None => catalog::get_image(id, IMAGE_SIZES.large)?,
        };
        let known = |verdict| Ok(future::ready(Ok(verdict)).boxed_local());
        // Nothing stored to compare: the next view renders it afresh anyway
        let (Some(meta), Some(stored)) = (meta, stored) else { return known(Verdict::Same) };
        // Rendered again anyway, from the other source's photo
        if outdated(id)? {
            return known(Verdict::Changed);
        }
        // The photo this cut-out was made from, and only that one: no photo is chosen here
        let row = catalog::get_by_id(id)?;
        let sid = second::linked(id)?.link().map(|link| link.sid).filter(|sid| *sid != 0);
        let url = if meta.source.as_deref() == Some("second") {
            sid.map(second::photo_url)
        } else {
            row.as_ref().and_then(|row| {
                let image = row.image.as_deref().filter(|image| !image.is_empty())?;
                (photo_belongs(Some(image), row.path.as_deref(), &row.name, &row.brand) != Belongs::No).then(|| image_url(image, 1200))
            })
        };
        let Some(url) = url else { return known(Verdict::Unknown) };
        let photo = download(&url);
        Ok(async move {
            let Some(body) = photo.await else { return Ok(Verdict::Unknown) };
            let Some(Compared { width, height, alpha, photo }) = rt::blocking(move || compare(&stored.data, &body)).await? else { return Ok(Verdict::Unknown) };
            let alpha = Bytes::from(alpha);
            let Some(repaired) = seal_in_worker(alpha.clone(), width, height, Bytes::from(photo)).await else { return Ok(Verdict::Unknown) };
            check_mask("Glass repair", &repaired, width, height)?;
            let changed = repaired.iter().zip(alpha.iter()).any(|(now, before)| now.abs_diff(*before) > MASK_DIFFERENCE);
            Ok(if changed { Verdict::Changed } else { Verdict::Same })
        }
        .boxed_local())
    };
    begin().unwrap_or_else(|err| future::ready(Err(err)).boxed_local())
}

/// The glass check, from the call that began it until it ends, however it ends.
struct Rechecking;

impl Drop for Rechecking {
    fn drop(&mut self) {
        let _ = RECHECKING.try_with(|rechecking| rechecking.set(false));
    }
}

/// A pass of the glass check: what it is told to do, and what it has found so far.
struct Pass {
    gap_ms: u64,
    pause_ms: u64,
    /// The recipe whose cut-outs are checked
    earlier: String,
    same: usize,
    changed: usize,
}

impl Pass {
    /// One round over `ids`: those that could not be checked, or `None` when the round was
    /// given up. `begun` is the check of the first of them, when it is under way already.
    async fn round(&mut self, ids: &[i64], patient: bool, mut begun: Option<Checking>) -> Result<Option<Vec<i64>>> {
        let mut unknown = Vec::new();
        let (mut failures, mut pauses) = (0, 0);
        for &id in ids {
            let checking = begun.take().unwrap_or_else(|| recheck_one(id));
            let verdict = checking.await.unwrap_or_else(|err| {
                logger::warn(format!("Glass check of image {id} failed: {}", err.message()));
                Verdict::Unknown
            });
            if verdict == Verdict::Unknown {
                unknown.push(id);
                if patient {
                    failures += 1;
                    if failures >= RECHECK_FAILURES {
                        pauses += 1;
                        if pauses > RECHECK_PAUSES {
                            logger::warn("Glass repair: the stored cut-outs still cannot be checked; the rest waits for the next start");
                            return Ok(None);
                        }
                        failures = 0;
                        rt::sleep(self.pause_ms).await;
                    }
                }
            } else {
                failures = 0;
                // Marked only if it still has the earlier recipe: it may have been rendered anew meanwhile
                let model = if verdict == Verdict::Same { render_id() } else { STALE.to_owned() };
                let marked = catalog::raw_db().run("UPDATE image_meta SET model = ? WHERE id = ? AND model = ?", params![model, id, self.earlier])? > 0;
                if verdict == Verdict::Same {
                    self.same += 1;
                } else if marked {
                    enqueue_image(id, Priority::Upgrade)?;
                    self.changed += 1;
                }
            }
            if self.gap_ms > 0 {
                rt::sleep(self.gap_ms).await;
            }
        }
        Ok(Some(unknown))
    }
}

/// Cut-outs made by the glass repair as it was before its last change: check each one's
/// stored mask against its photo, and render again only those the repair now changes (a
/// few dozen of some 4,800 each time so far). The rest are marked as current. One photo
/// download per cut-out, the most popular perfumes first, spaced out (`gap_ms`). What could
/// not be checked in passing (a download refused, the worker busy) is tried once more at
/// the end; a cut-out whose photo cannot be had stays as it is and is tried again after
/// the next start. When nothing can be checked (the photo host or the worker is down) the
/// check waits (`pause_ms`, up to twelve times) instead of running through the catalog.
///
/// The TypeScript's defaults are [`RECHECK_GAP_MS`] and [`RECHECK_PAUSE_MS`] (`seed`); the
/// tests pass `0` for the gap.
///
/// A plain `fn` that answers with a promise. What the TypeScript does before its first
/// `await` is done when this is called: whether a check is under way is looked at, and it
/// is marked as under way (given back by a drop guard); the cut-outs to check are listed;
/// and the first one's check is begun ([`recheck_one`]). `seed` starts it and leaves; the
/// tests wait for it. Under way already, nothing to check, or the model's mask is refined
/// here: a promise that has ended.
pub fn recheck_glass(gap_ms: u64, pause_ms: u64) -> rt::Promise<Result<()>> {
    if mask_needs_refine() || RECHECKING.get() {
        return rt::Promise::resolved(Ok(()));
    }
    RECHECKING.set(true);
    let rechecking = Rechecking;
    let earlier = earlier_recipe();
    let listed: Result<Vec<i64>> = catalog::raw_db().all(
        "SELECT m.id FROM image_meta m LEFT JOIN catalog c ON c.id = m.id
         WHERE m.model = ? ORDER BY c.votes DESC",
        [&earlier],
        |row| row.get(0),
    );
    let ids = match listed {
        Ok(ids) if !ids.is_empty() => ids,
        ended => {
            drop(rechecking);
            return rt::Promise::resolved(ended.map(drop));
        }
    };
    let first = recheck_one(ids[0]);
    rt::Promise::new(async move {
        let _rechecking = rechecking;
        let mut pass = Pass { gap_ms, pause_ms, earlier, same: 0, changed: 0 };
        let mut unknown = pass.round(&ids, true, Some(first)).await?;
        // Once more for what failed in passing. Not when nothing at all could be checked: then
        // the photo host or the worker is down, and asking again changes nothing
        if let Some(again) = unknown.as_deref().filter(|unknown| !unknown.is_empty() && pass.same + pass.changed > 0) {
            if gap_ms > 0 {
                rt::sleep(RECHECK_RETRY_MS).await;
            }
            unknown = pass.round(again, false, None).await?;
        }
        let left = match &unknown {
            Some(unknown) if unknown.is_empty() => "0 could not be checked".to_owned(),
            Some(unknown) => {
                let first: Vec<String> = unknown.iter().take(20).map(i64::to_string).collect();
                format!("{} could not be checked ({}{})", unknown.len(), first.join(", "), if unknown.len() > 20 { ", ..." } else { "" })
            }
            None => "the rest could not be checked".to_owned(),
        };
        logger::info(format!(
            "Glass repair: of {} stored cut-outs, {} are unchanged, {} are queued for a re-render, {left}",
            ids.len(),
            pass.same,
            pass.changed
        ));
        Ok(())
    })
}

#[cfg(test)]
#[path = "upkeep_test.rs"]
mod tests;
