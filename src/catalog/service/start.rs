//! What the service does by itself from its start: the one-time repairs, the image queue,
//! the enrichment from the second source, and the filling of an empty catalog.
//!
//! Owner A. `service.ts` 1688–1730: `startEnrichment`, `seed`.
//!
//! Private to this file: `start_enrichment()` (synchronous: sets the first tick 20 s on;
//! each tick is `second::enrich_step(super::photos::choose_photo)` and sets the next one
//! 3 s on after a step that worked, 30 s after a photo choice, which downloads two photos,
//! 2 min while waiting, 30 min when idle), and `fill_from_rankings()`, the filling of an
//! empty catalog.

use std::future;

use futures::FutureExt;
use futures::future::LocalBoxFuture;

use super::upkeep::{RECHECK_GAP_MS, RECHECK_PAUSE_MS};
use super::{lists, photos, render, upkeep};
use crate::catalog::second::{self, Step};
use crate::catalog::upstream::Urgency;
use crate::catalog::{catalog, image_ai};
use crate::errors::Result;
use crate::{config, logger, rt};

/// The enrichment's first step is made this long after the start.
const FIRST_STEP_MS: u64 = 20 * 1000;
/// A catalog of this many perfumes is not filled from the rankings.
const SEEDED: i64 = 300;
/// The rankings an empty catalog is filled from, and how many pages of each.
const SEED_CATEGORIES: [&str; 3] = ["unisex", "mens", "womens"];
const SEED_PAGES: i64 = 5;
/// Between two pages of a ranking, also after one that failed.
const SEED_GAP_MS: u64 = 8000;

/// How long after a step of the enrichment the next one is made. A photo choice downloads
/// two photos: those are spaced out more than plain steps.
const fn pause_after(step: Step) -> u64 {
    match step {
        Step::Worked => 3000,
        Step::Chose => 30 * 1000,
        Step::Waiting => 2 * 60 * 1000,
        Step::Idle => 30 * 60 * 1000,
    }
}

/// Background enrichment from the second source, one small step at a time: links first
/// (free once a brand's listing is stored), then details, inside the request budget.
///
/// Its steps go on for as long as the service runs; none of its waits keeps the service
/// running. A step that fails has been logged where it failed (`second::enrich_step`) and
/// counts as one that waits.
fn start_enrichment() {
    rt::spawn(async {
        rt::sleep(FIRST_STEP_MS).await;
        loop {
            let step = second::enrich_step(photos::choose_photo).await;
            rt::sleep(pause_after(step)).await;
        }
    });
}

/// Fill a catalog of fewer than 300 perfumes from the rankings, slowly: a page every
/// eight seconds, asked in the background. When the source cannot be asked now it stops:
/// the catalog fills up through searches instead.
async fn fill_from_rankings() -> Result<()> {
    if catalog::count()? >= SEEDED {
        return Ok(());
    }
    for category in SEED_CATEGORIES {
        for page in 1..=SEED_PAGES {
            if let Err(err) = lists::rankings(category, page, "all", "all", Urgency::Background).await {
                logger::warn(format!("Seeding {category} page {page} failed: {}", err.message()));
                // The source cannot be asked now: the catalog fills up through searches instead
                if err.is_source_busy() {
                    return Ok(());
                }
            }
            rt::sleep(SEED_GAP_MS).await;
        }
    }
    logger::info(format!("Catalog seeded: {} perfumes", catalog::count()?));
    Ok(())
}

/// Fill an empty catalog with the most popular perfumes, slowly, in the background.
///
/// Before that, in this order: the one-time repairs of stored cut-outs
/// (`upkeep::migrate_int8_renders` when the model is `bria`,
/// `upkeep::redo_second_photo_choices`) and of links never found
/// (`upkeep::look_again_for_missing_counterparts`), the backfills
/// (`upkeep::backfill_image_meta`, [`super::upkeep::backfill_image_aspect`]) and,
/// when the model's mask is used as it is, the cleanup
/// (`upkeep::purge_uncut_images`), each waited for and its failure only logged;
/// then the image queue is started ([`super::render::drain_images`]) and the check of the
/// glass repair ([`super::upkeep::recheck_glass`]: it takes an hour or two for a full
/// catalog, so beside everything else, not before it), neither waited for; then the
/// enrichment, unless the second source is switched off (`config.second_source`).
///
/// A catalog of fewer than 300 perfumes is then filled from the rankings (`unisex`, `mens`,
/// `womens`, pages 1 to 5, asked in the background, 8 s apart). When the source cannot be
/// asked now it stops: the catalog fills up through searches instead.
///
/// A plain `fn`: index calls it without waiting (`void seedCatalog()`), and the
/// one-time repairs are made when it is called, before the world counts and the exchange
/// rates are started. The future is the rest; index spawns it.
pub fn seed() -> LocalBoxFuture<'static, Result<()>> {
    let repaired = (|| {
        if image_ai::model_id() == "bria" {
            upkeep::migrate_int8_renders()?;
        }
        upkeep::redo_second_photo_choices()?;
        upkeep::look_again_for_missing_counterparts()
    })();
    if let Err(err) = repaired {
        return future::ready(Err(err)).boxed_local();
    }
    async {
        if let Err(err) = upkeep::backfill_image_meta().await {
            logger::warn(format!("Image bounds backfill failed: {}", err.message()));
        }
        if let Err(err) = upkeep::backfill_image_aspect().await {
            logger::warn(format!("Image proportions backfill failed: {}", err.message()));
        }
        if !image_ai::mask_needs_refine()
            && let Err(err) = upkeep::purge_uncut_images().await
        {
            logger::warn(format!("Image cleanup failed: {}", err.message()));
        }
        // Started and left. The TypeScript had nothing to say when the queue failed (it
        // ended the process): here it is said, and the service goes on
        let draining = render::drain_images();
        rt::spawn(async move {
            if let Err(err) = draining.await {
                logger::error(format!("The image queue failed: {}", err.message()));
            }
        });
        // Takes an hour or two for a full catalog: beside everything else, not before it
        let checking = upkeep::recheck_glass(RECHECK_GAP_MS, RECHECK_PAUSE_MS);
        rt::spawn(async move {
            if let Err(err) = checking.await {
                logger::warn(format!("Glass check failed: {}", err.message()));
            }
        });
        if config::get().second_source {
            start_enrichment();
        }
        fill_from_rankings().await
    }
    .boxed_local()
}

#[cfg(test)]
#[path = "start_test.rs"]
mod tests;
