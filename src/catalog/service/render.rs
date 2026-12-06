//! Making a cut-out, and the queue of perfumes that wait for theirs.
//!
//! Owner B. `service.ts` 1231–1256 (`renderImage`, `PRIORITY`), 1287–1356 (`draining`,
//! `restUntil`, `enqueueImage`, `nextJob`, `idleAfter`, `IDLE_PAUSE_MS`,
//! `NO_MASK_PAUSE_MS`, `drainImages`) and 1377–1380 (`prefetchImages`).
//!
//! Private to this file, to port here: `next_job() -> Result<Option<i64>>` (synchronous)
//! and `render_image` (an `async fn`; the pixel work goes through `rt::blocking`).
//!
//! What it is made with, all merged: `cutout::{ImageSize, Sizes, IMAGE_SIZES, aspect_of,
//! opaque_bounds, encode}` (`encode(&Image) -> Result<Sizes<Vec<u8>>>` is plain computing:
//! call it through `rt::blocking`), `image_ai::mask_needs_refine()`, and the worker's two
//! questions, asked of `image_worker_client` directly:
//! ```text
//! /// The model's mask, one byte per pixel; `None` when there is no model or its worker died.
//! /// The request is on its way when this returns.
//! pub fn matte_in_worker(image: Bytes, width: usize, height: usize) -> impl Future<Output = Option<Vec<u8>>>
//! /// The mask with clear glass repaired (glass_seal); `None` when that failed
//! pub async fn seal_in_worker(mask: Bytes, width: usize, height: usize, rgba: Bytes) -> Option<Vec<u8>>
//! ```
//!
//! The pixels of a photo go from one step to the next without being copied: decoded once
//! (on a thread for computing), lent to the glass repair as `Bytes`, taken back when it has
//! answered, given their alpha in place and encoded; they are dropped on the thread that
//! encoded them.

use std::cell::Cell;
use std::future;

use bytes::Bytes;

use super::image_state::{outdated, render_id};
use super::photos::{Original, Photo, original};
use crate::catalog::catalog::{self, ImageBounds};
use crate::catalog::cutout::{self, IMAGE_SIZES, Sizes, aspect_of, opaque_bounds};
use crate::catalog::image_ai::mask_needs_refine;
use crate::catalog::image_process::{refine_matte, white_border_ratio, with_alpha};
use crate::catalog::image_worker_client::{self, Ask, matte_in_worker, seal_in_worker};
use crate::errors::{Error, Result};
use crate::pixels::{self, Fit, Image, Kernel};
use crate::{clock, logger, rt};

/// How soon a queued image is cut out: one someone is looking at first, then the ones
/// about to be shown, then re-renders, then the catalog's most popular with no one asking.
/// The number is the job's priority in the stored queue (`catalog::enqueue_image_job`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Priority {
    Viewed = 2,
    Prefetch = 1,
    Upgrade = 0,
    Idle = -1,
}

/// After a job found no photo or no mask, nothing is queued by itself this long: with the
/// photo host or the model down, every job would only fail. A download that found no photo
/// is also kept this long ([`super::photos::original`]).
pub(super) const IDLE_PAUSE_MS: i64 = 10 * 60 * 1000;
/// After the model gave no mask (it is missing, or its worker died): the queue rests this long.
const NO_MASK_PAUSE_MS: i64 = 60 * 1000;

thread_local! {
    /// Whether the queue is being worked through just now
    static DRAINING: Cell<bool> = const { Cell::new(false) };
    /// Until when (ms since the epoch) the queue rests after the model gave no mask
    static REST_UNTIL: Cell<i64> = const { Cell::new(0) };
    /// Until when (ms since the epoch) nothing is queued by itself
    static IDLE_AFTER: Cell<i64> = const { Cell::new(0) };
}

/// A cut-out as it is stored: every size as WebP, and what was measured of it.
struct Rendered {
    sizes: Sizes<Vec<u8>>,
    bounds: Option<ImageBounds>,
    aspect: Option<f64>,
}

/// A photo's pixels as cut-outs and plain images are made from them: no larger than the
/// largest stored size, with an alpha channel
/// (`sharp(photo).resize(xl, xl, { fit: 'inside', withoutEnlargement: true }).ensureAlpha().raw()`).
/// Plain computing: call it on a thread for computing.
pub(super) fn photo_pixels(photo: &[u8]) -> Result<Image> {
    let max = IMAGE_SIZES.xl as usize;
    Ok(pixels::decode_for_resize(photo, max, max, Fit::Inside)?.resize_inside(max, max, true, Kernel::Lanczos3)?.into_rgba())
}

/// What a photo's pixels are given for their alpha.
enum Mask {
    /// Nothing: the photo is stored as it is (a lighter model, and no white studio shot)
    None,
    /// The model's mask, to be made a clean one here (`refine_matte`)
    Soft(Vec<u8>),
    /// The mask as it is used: BRIA's, with clear glass repaired
    Made(Vec<u8>),
}

/// Each pixel must have exactly one mask byte before it is used.
pub(super) fn check_mask(stage: &str, mask: &[u8], width: usize, height: usize) -> Result<()> {
    let expected = width.saturating_mul(height);
    if mask.len() != expected {
        return Err(Error::new(format!("{stage} returned {} mask bytes, expected {expected}", mask.len())));
    }
    Ok(())
}

/// Cut out the product with the AI model and encode every size as WebP.
/// Returns `None` when a white-background image could not be cut out (no model).
async fn render_image(source: Bytes) -> Result<Option<Rendered>> {
    let refine = mask_needs_refine();
    let photo = source.clone();
    // BRIA handles any background; the lighter models only cut out white studio shots
    let (picture, cut_out) = rt::blocking(move || -> Result<(Image, bool)> {
        let picture = photo_pixels(&photo)?;
        let cut_out = !refine || white_border_ratio(&picture.data, picture.width, picture.height) >= 0.5;
        Ok((picture, cut_out))
    })
    .await?;
    let Image { width, height, data, .. } = picture;
    let (data, mask) = if !cut_out {
        (data, Mask::None)
    } else {
        let Some(alpha) = matte_in_worker(source, width, height).await else { return Ok(None) };
        check_mask("Model", &alpha, width, height)?;
        if refine {
            (data, Mask::Soft(alpha))
        } else {
            // BRIA's mask is used as it is, apart from the repair of clear glass (glass_seal.rs).
            // The pixels are lent to the repair and are this job's alone again when it has answered
            let lent = Bytes::from(data);
            let Some(mask) = seal_in_worker(Bytes::from(alpha), width, height, lent.clone()).await else { return Ok(None) };
            check_mask("Glass repair", &mask, width, height)?;
            (Vec::from(lent), Mask::Made(mask))
        }
    };
    rt::blocking(move || {
        let data = match mask {
            Mask::None => data,
            Mask::Soft(alpha) => {
                let mask = refine_matte(&alpha, width, height, Some(&data));
                with_alpha(data, &mask)
            }
            Mask::Made(mask) => with_alpha(data, &mask),
        };
        let bounds = opaque_bounds(&data, width, height);
        let sizes = cutout::encode(&Image::from_raw(width, height, 4, data)?)?;
        Ok(Some(Rendered { sizes, bounds, aspect: aspect_of(bounds.as_ref(), width, height) }))
    })
    .await
}

/// Queue the background removal for an image (persisted, survives restarts), and start
/// the queue ([`drain_images`], not waited for). Nothing is queued for an image whose
/// cut-out is stored and not outdated ([`super::image_state::outdated`]).
pub(super) fn enqueue_image(id: i64, priority: Priority) -> Result<()> {
    if catalog::has_final_image(id, IMAGE_SIZES.small)? && !outdated(id)? {
        return Ok(());
    }
    catalog::enqueue_image_job(id, priority as i64)?;
    start_drain();
    Ok(())
}

/// Start the queue and leave it to itself (`void drainImages()`). Should it fail (the store
/// could not be read or written), that is logged and the service goes on: the next image
/// that is queued starts it again.
fn start_drain() {
    let draining = drain_images();
    // Under way already, resting, or nothing to do: nothing to watch
    if draining.peek().is_some_and(|ended| ended.is_ok()) {
        return;
    }
    rt::spawn(async move {
        if let Err(err) = draining.await {
            logger::error(format!("The image queue stopped: {}", err.message()));
        }
    });
}

/// Next image to cut out. When nothing is requested, the most popular perfumes without a
/// cut-out are queued, so a perfume someone adds later usually has its image ready.
fn next_job() -> Result<Option<i64>> {
    if let Some(id) = catalog::next_image_job()? {
        return Ok(Some(id));
    }
    // Not right after a failure: with the photo host or the model down, every job would only fail
    if clock::now_ms() < IDLE_AFTER.get() {
        return Ok(None);
    }
    if catalog::enqueue_unrendered(10, Priority::Idle as i64)? > 0 { catalog::next_image_job() } else { Ok(None) }
}

/// The queue being worked through, from the call that began it until the work ends,
/// however it ends.
struct Draining;

impl Drop for Draining {
    fn drop(&mut self) {
        let _ = DRAINING.try_with(|draining| draining.set(false));
    }
}

/// A job of the queue whose photo has been asked for.
struct Cutting {
    id: i64,
    photo: Photo,
}

/// What became of a job of the queue.
enum Job {
    /// Dealt with (made, or given up): on to the next
    Done,
    /// The model gave no mask: the queue rests
    NoMask,
}

/// A job failed: that is logged and counted against it, and the queue goes on.
fn failed(id: i64, err: &Error) -> Result<()> {
    logger::warn(format!("Image {id} failed: {}", err.message()));
    catalog::fail_image_job(id, false)
}

/// Work through the queue as far as it goes without waiting: a job whose cut-out is stored
/// and current is dropped, and the first one that needs its photo has it asked for
/// ([`original`], which gives the download its place). `None` when nothing is left to do.
fn begin_next() -> Result<Option<Cutting>> {
    while let Some(id) = next_job()? {
        let begun = (|| -> Result<Option<Photo>> {
            if catalog::has_final_image(id, IMAGE_SIZES.small)? && !outdated(id)? {
                catalog::finish_image_job(id)?;
                return Ok(None);
            }
            Ok(Some(original(id)))
        })();
        match begun {
            Ok(Some(photo)) => return Ok(Some(Cutting { id, photo })),
            Ok(None) => {}
            Err(err) => failed(id, &err)?,
        }
    }
    Ok(None)
}

/// Process queued images one at a time in the low-priority worker.
///
/// When nothing is requested, the most popular perfumes without a cut-out are queued, ten
/// at a time, so a perfume someone adds later usually has its image ready (not right after
/// a failure). A job without a photo (the download failed, or the perfume has none) gives
/// up at once, since another try right away would get the same answer, and stays in the
/// queue so nothing queues it again; it gets new tries when asked for an hour later. A job
/// the model gave no mask for is one failed try for that image, then the whole queue rests
/// (`NO_MASK_PAUSE_MS`, and it starts again by itself 50 ms after that), so an outage of
/// the model does not use up every queued image's tries. Any other failure of a job is
/// logged and counted against it, and the queue goes on.
///
/// A plain `fn` that answers with a promise. What the TypeScript does before its first
/// `await` is done when this is called: whether the queue is being worked through, or
/// rests, is looked at; it is marked as being worked through (given back by a drop guard);
/// and the queue is worked as far as it goes without waiting ([`begin_next`]). So the job
/// that is first when the queue is started is the one that is begun, whatever is queued
/// right after. The work goes on with nobody waiting: `enqueue_image` and `seed` start it
/// and leave; the tests wait for it. Already under way, resting, or with nothing to wait
/// for: a promise that has ended.
pub fn drain_images() -> rt::Promise<Result<()>> {
    if DRAINING.get() || clock::now_ms() < REST_UNTIL.get() {
        return rt::Promise::resolved(Ok(()));
    }
    DRAINING.set(true);
    let draining = Draining;
    let first = match begin_next() {
        Ok(Some(first)) => first,
        ended => {
            drop(draining);
            return rt::Promise::resolved(ended.map(drop));
        }
    };
    rt::Promise::new(async move {
        let _draining = draining;
        let mut next = Some(first);
        while let Some(Cutting { id, photo }) = next {
            match cut_out(id, photo).await {
                Ok(Job::Done) => {}
                Ok(Job::NoMask) => break,
                Err(err) => failed(id, &err)?,
            }
            next = begin_next()?;
        }
        Ok(())
    })
}

/// One job of the queue, from when its photo was asked for: the perfume's cut-out, made
/// and stored.
async fn cut_out(id: i64, photo: Photo) -> Result<Job> {
    let Some(Original { body, source }) = photo.await? else {
        // No photo (the download failed, or the perfume has none). The job gives up at
        // once, since another try right away would get the same answer, and stays in the
        // queue so nothing queues it again; it gets new tries when asked for an hour later
        IDLE_AFTER.set(clock::now_ms() + IDLE_PAUSE_MS);
        catalog::fail_image_job(id, true)?;
        return Ok(Job::Done);
    };
    let Some(rendered) = render_image(body).await? else {
        // No mask: one failed try for this image, then the whole queue rests, so an
        // outage of the model does not use up every queued image's tries
        IDLE_AFTER.set(clock::now_ms() + IDLE_PAUSE_MS);
        REST_UNTIL.set(clock::now_ms() + NO_MASK_PAUSE_MS);
        catalog::fail_image_job(id, false)?;
        drop(rt::set_timeout((NO_MASK_PAUSE_MS + 50).unsigned_abs(), start_drain));
        return Ok(Job::NoMask);
    };
    catalog::raw_db().transaction(|| {
        // Pinning may have happened in another process while this job was rendering.
        if !catalog::get_image_meta(id)?.is_some_and(|meta| meta.pinned.is_some_and(|origin| !origin.is_empty())) {
            for (size, picture) in rendered.sizes.iter() {
                catalog::set_image(id, size.width(), "image/webp", picture)?;
            }
            catalog::set_image_meta(id, rendered.bounds.as_ref(), Some(&render_id()), Some(source.as_str()), rendered.aspect)?;
        }
        catalog::finish_image_job(id)
    })?;
    Ok(Job::Done)
}

/// Queue images for items about to be shown, behind images people are viewing.
pub fn prefetch_images(ids: &[i64]) -> Result<()> {
    for &id in ids {
        enqueue_image(id, Priority::Prefetch)?;
    }
    Ok(())
}

// ---------- the image worker's stand-in for tests ----------

/// For tests: `matte(image, width, height)` and `seal(mask, width, height, rgba)` answer in
/// place of the image worker (`jest.mock('../../src/catalog/imageWorkerClient')`), through
/// `image_worker_client::stand_in`. The service's tests have no model and repair glass in
/// the test itself:
/// `image_worker_stand_in(|_, _, _| None, |mask, w, h, rgba| Some(seal_glass(mask, w, h, rgba).into_owned()))`,
/// with a `seal` that answers `None` while the test's worker is "down".
pub fn image_worker_stand_in(
    matte: impl Fn(&[u8], usize, usize) -> Option<Vec<u8>> + 'static,
    seal: impl Fn(&[u8], usize, usize, &[u8]) -> Option<Vec<u8>> + 'static,
) {
    image_worker_client::stand_in(move |ask| {
        future::ready(match ask {
            Ask::Matte { image, width, height } => matte(&image, width, height),
            Ask::Seal { mask, width, height, rgba } => seal(&mask, width, height, &rgba),
        })
    });
}

/// For tests: the image worker answers again.
pub fn no_image_worker_stand_in() {
    image_worker_client::no_stand_in();
}

#[cfg(test)]
#[path = "render_test.rs"]
mod tests;
