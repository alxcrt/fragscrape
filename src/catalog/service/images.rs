//! Answering an image request: the stored cut-out, the plain photo while there is none,
//! and images made to order.
//!
//! Owner B. `service.ts` 1119–1122 (the re-exports of `opaqueBounds` and `ImageSize`,
//! `ImageResult`) and 1382–1491 (`imageStored`, `image`, `imageVariant`,
//! `variantsInTheMaking`, `variantSource`, `variantCacheKey`, `imageVariantReady`,
//! `xlFromStoredMask`).
//!
//! Private to this file: `variant_source(id)` (an `async fn`, awaited where it is called;
//! it names the stored cut-out without reading it, so an image that is remembered is
//! answered without a read of the picture it was made from), `xl_from_stored_mask(id)` (a
//! plain `fn` that answers with a promise: what it reads and asks for before its first wait
//! is read and asked for when it is called), `cache_key(id, version, variant)`.
//!
//! What it is made with, all merged: `cutout::{ImageSize, IMAGE_SIZES, encode,
//! opaque_bounds}` and, for images made to order, `image_variant`:
//! ```text
//! pub struct Variant { pub width: u32, pub trim: bool, pub pad: f64, pub bg: Option<String>, pub format: Format }
//! impl Format { pub const fn content_type(self) -> &'static str }   // the TypeScript's CONTENT_TYPES
//! pub fn variant_key(v: &Variant) -> String
//! pub fn render_variant(source: &[u8], v: &Variant, bounds: Option<&ImageBounds>) -> Result<Vec<u8>>
//! pub fn photo_box(photo: &[u8]) -> Result<Option<ImageBounds>>
//! pub fn remember(key: &str, body: Bytes)
//! pub fn remembered(key: &str) -> Option<Bytes>
//! ```
//! `render_variant` and `photo_box` are plain computing here and were awaited in the
//! TypeScript: call them through `rt::blocking`, which keeps the await.
//!
//! Beyond the TypeScript: a perfume's plain photo, and its largest size built from a stored
//! mask, are made once however many ask for them at the same moment
//! (`PLAIN_IN_THE_MAKING`, `XL_IN_THE_MAKING`), as images made to order always were. The
//! TypeScript shared the download and then decoded, encoded and stored once per request.

use std::cell::RefCell;
use std::collections::HashMap;
use std::hash::Hash;
use std::thread::LocalKey;

use bytes::Bytes;
use futures::FutureExt;
use futures::future::{self, LocalBoxFuture};
use rusqlite::params;

use super::image_state::{has_photo, outdated, outdated_meta, render_epoch};
use super::photos::{PhotoSource, original};
use super::render::{Priority, enqueue_image, photo_pixels};
use crate::catalog::catalog::{self, ImageBounds, ImageMeta, StoredImage};
use crate::catalog::cutout::{self, IMAGE_SIZES, ImageSize, Sizes, opaque_bounds};
use crate::catalog::image_process::with_alpha;
use crate::catalog::image_variant::{Variant, has_remembered, photo_box, remember, remembered, render_variant, render_variant_image, variant_key};
use crate::errors::Result;
use crate::pixels::{self, Image, Kernel};
use crate::rt;

/// An image as it is answered. `version` is the cut-out's render time (the `t` in its URL);
/// a re-render changes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImageResult {
    pub body: Bytes,
    /// The content type (`type` in the TypeScript)
    pub content_type: String,
    /// Whether this is the cut-out (`final` in the TypeScript), not the plain photo
    /// shown until the cut-out is ready
    pub is_final: bool,
    pub version: Option<i64>,
}

/// What every stored size of an image is.
const WEBP: &str = "image/webp";

thread_local! {
    /// The images being made to order just now, by cache key: the same image asked for
    /// twice at once is made once
    static VARIANTS_IN_THE_MAKING: RefCell<HashMap<String, rt::Promise<Result<Bytes>>>> = RefCell::new(HashMap::new());
    /// The plain photos being brought to their stored sizes just now, by catalog id: a
    /// photo asked for by several at once is decoded, encoded and stored once
    static PLAIN_IN_THE_MAKING: RefCell<HashMap<i64, rt::Promise<Result<Option<Sizes<Bytes>>>>>> = RefCell::new(HashMap::new());
    /// The largest sizes being built from a stored mask just now, by catalog id
    static XL_IN_THE_MAKING: RefCell<HashMap<i64, rt::Promise<Result<Option<Bytes>>>>> = RefCell::new(HashMap::new());
}

/// Work entered in one of the maps of work under way, from when it is entered until it
/// ends, however it ends: the entry goes with it.
struct InTheMaking<K: Eq + Hash + 'static, V: 'static> {
    map: &'static LocalKey<RefCell<HashMap<K, V>>>,
    key: K,
}

impl<K: Eq + Hash + 'static, V: 'static> Drop for InTheMaking<K, V> {
    fn drop(&mut self) {
        // (The map is gone when the thread is ending)
        let made = self.map.try_with(|map| map.borrow_mut().remove(&self.key));
        drop(made);
    }
}

/// An answer to an image request, on its way.
type Answer = LocalBoxFuture<'static, Result<Option<ImageResult>>>;

fn answered(answer: Option<ImageResult>) -> Answer {
    future::ready(Ok(answer)).boxed_local()
}

/// A stored cut-out as it is answered, with its render time.
fn cut_out_with_meta(stored: StoredImage, meta: Option<&ImageMeta>) -> ImageResult {
    let version = render_epoch(meta.map(|meta| meta.rendered_at.as_str()));
    ImageResult { body: Bytes::from(stored.data), content_type: stored.content_type, is_final: true, version }
}

/// Whether the plain photo is stored at a width. (Asked without reading the picture, which
/// `catalog::get_plain_image` would: this is asked for every image request.)
fn has_plain_image(id: i64, width: u32) -> Result<bool> {
    catalog::raw_db().exists("SELECT 1 FROM image_plain WHERE id = ? AND width = ?", params![id, width])
}

/// Whether an image request for this id and size is answered from storage (no download, nothing queued).
pub fn image_stored(id: i64, size: ImageSize) -> Result<bool> {
    let width = size.width();
    if catalog::has_final_image(id, width)? {
        return Ok(!outdated(id)?);
    }
    Ok(has_plain_image(id, width)? && catalog::image_job_queued(id)?)
}

/// Image for a catalog id, never waiting for the model: the final cut-out when it
/// is stored, otherwise the plain product photo (and the cut-out is queued). `None` when
/// the catalog does not have the id, the perfume has no photo, or none downloaded.
///
/// An older model's cut-out keeps being served, but its re-render moves up the queue. A
/// cut-out rendered before the xl size existed gets that size built from the original
/// and the stored cut-out's mask.
///
/// A plain `fn`: what is stored is looked at and the cut-out is queued
/// (`render::enqueue_image`, before the photo is asked for) when this is called. A test
/// starts it, changes the catalog entry, and waits for it afterwards.
pub fn image(id: i64, size: ImageSize) -> LocalBoxFuture<'static, Result<Option<ImageResult>>> {
    begin_image(id, size).unwrap_or_else(|err| future::ready(Err(err)).boxed_local())
}

/// [`image`] up to its first wait.
fn begin_image(id: i64, size: ImageSize) -> Result<Answer> {
    if let Some(stored) = catalog::get_image(id, size.width())? {
        let meta = catalog::get_image_meta(id)?;
        // Keep serving an older model's cut-out, but move its re-render up the queue
        if outdated_meta(id, meta.as_ref())? {
            enqueue_image(id, Priority::Viewed)?;
        }
        return Ok(answered(Some(cut_out_with_meta(stored, meta.as_ref()))));
    }
    let Some(row) = catalog::get_by_id(id)? else { return Ok(answered(None)) };
    if !has_photo(&row)? {
        return Ok(answered(None));
    }

    // Rendered before the xl size existed: build it from the original and the stored cut-out's mask
    if size == ImageSize::Xl && catalog::has_final_image(id, IMAGE_SIZES.large)? && !outdated(id)? {
        let xl = xl_from_stored_mask(id)?;
        return Ok(async move {
            if let Some(body) = xl.await? {
                return Ok(Some(ImageResult { body, content_type: WEBP.to_owned(), is_final: true, version: None }));
            }
            plain_photo(id, size)?.await
        }
        .boxed_local());
    }
    plain_photo(id, size)
}

/// The plain photo of a perfume whose cut-out is not stored, in the size asked for. The
/// cut-out is queued, and the photo asked for unless its sizes are stored, when this is
/// called.
fn plain_photo(id: i64, size: ImageSize) -> Result<Answer> {
    enqueue_image(id, Priority::Viewed)?;
    let plain = |body| ImageResult { body, content_type: WEBP.to_owned(), is_final: false, version: None };
    if let Some(stored) = catalog::get_plain_image(id, size.width())? {
        return Ok(answered(Some(plain(Bytes::from(stored)))));
    }
    let sizes = plain_sizes(id);
    Ok(async move { Ok(sizes.await?.map(|sizes| plain(sizes.get(size).clone()))) }.boxed_local())
}

/// The perfume's photo in every stored size, made and stored; `None` without a photo. The
/// making under way is joined, or a new one begun (which asks for the photo), when this
/// is called.
fn plain_sizes(id: i64) -> rt::Promise<Result<Option<Sizes<Bytes>>>> {
    if let Some(making) = PLAIN_IN_THE_MAKING.with_borrow(|making| making.get(&id).cloned()) {
        return making;
    }
    let photo = original(id);
    let entered = InTheMaking { map: &PLAIN_IN_THE_MAKING, key: id };
    let making = rt::Promise::new(async move {
        let _entered = entered;
        let Some(source) = photo.await? else { return Ok(None) };
        // The decoded photo lives on the thread that encodes it, and no longer
        let encoded = rt::blocking(move || cutout::encode(&photo_pixels(&source.body)?)).await?;
        for (stored, picture) in encoded.iter() {
            catalog::set_plain_image(id, stored.width(), picture)?;
        }
        Ok(Some(encoded.map(Bytes::from)))
    });
    PLAIN_IN_THE_MAKING.with_borrow_mut(|under_way| under_way.insert(id, making.clone()));
    making
}

/// What an image made to order is made from.
struct VariantSource {
    picture: Picture,
    /// Whether it is the cut-out, not the plain photo
    is_final: bool,
    version: Option<i64>,
    bounds: Option<ImageBounds>,
}

/// A source picture: in hand, or still in the store.
enum Picture {
    /// The cut-out stored at this width. It is read only when something is made from it:
    /// an image that is remembered, or being made, is answered without it
    Stored(u32),
    InHand(Bytes),
}

/// An image in the size, crop and format the URL asks for (image_variant), made from the
/// largest stored cut-out; while that is not ready, from the plain photo. Never waits for
/// the model, and starts nothing a plain image request would not start. A plain photo's
/// variant is not kept: the cut-out replaces it within seconds to minutes.
///
/// `async fn`: both callers (the route, the tests) await it where they call it, and its
/// first part is `variant_source`'s; the making it joins or starts
/// (VARIANTS_IN_THE_MAKING, looked at and entered with no await between) is a promise
/// others share.
pub async fn image_variant(id: i64, variant: &Variant) -> Result<Option<ImageResult>> {
    let Some(VariantSource { picture, is_final, version, bounds: recorded_bounds }) = variant_source(id).await? else { return Ok(None) };
    let key = if is_final { cache_key(id, version, variant) } else { format!("{id}:plain:{}", variant_key(variant)) };
    let answer = |body| Ok(Some(ImageResult { body, content_type: variant.format.content_type().to_owned(), is_final, version }));
    if let Some(known) = remembered(&key) {
        return answer(known);
    }
    // The same image asked for twice at once is made once
    let making = match VARIANTS_IN_THE_MAKING.with_borrow(|making| making.get(&key).cloned()) {
        Some(making) => making,
        None => {
            let recorded = if variant.trim && is_final { recorded_bounds } else { None };
            let body = match picture {
                Picture::InHand(body) => body,
                Picture::Stored(width) => match catalog::get_image(id, width)? {
                    Some(stored) => Bytes::from(stored.data),
                    // (Taken away by another program since it was looked for a moment ago)
                    None => return Ok(None),
                },
            };
            let variant = variant.clone();
            let entered = InTheMaking { map: &VARIANTS_IN_THE_MAKING, key: key.clone() };
            let making = rt::Promise::new(async move {
                let entered = entered;
                let made = rt::blocking(move || {
                    if variant.trim && is_final && recorded.is_none() {
                        // Rendered before boxes were recorded: decode once to measure and render
                        let picture = pixels::decode_rgba(&body)?;
                        let bounds = opaque_bounds(&picture.data, picture.width, picture.height);
                        return render_variant_image(picture, &variant, bounds.as_ref());
                    }
                    let bounds = if !variant.trim {
                        None
                    } else if !is_final {
                        photo_box(&body)?
                    } else {
                        recorded
                    };
                    render_variant(&body, &variant, bounds.as_ref())
                })
                .await?;
                let made = Bytes::from(made);
                // A plain photo is replaced by the cut-out within seconds to minutes: not worth keeping
                if is_final {
                    remember(&entered.key, made.clone());
                }
                Ok(made)
            });
            VARIANTS_IN_THE_MAKING.with_borrow_mut(|under_way| under_way.insert(key, making.clone()));
            making
        }
    };
    answer(making.await?)
}

/// The largest stored cut-out; while there is none, the plain photo (which starts what any image request starts).
async fn variant_source(id: i64) -> Result<Option<VariantSource>> {
    let largest: Option<u32> = catalog::raw_db()
        .get(
            "SELECT MAX(width) FROM image_cache_v4 WHERE id = ? AND width IN (?, ?, ?)",
            params![id, IMAGE_SIZES.xl, IMAGE_SIZES.large, IMAGE_SIZES.small],
            |row| row.get::<_, Option<u32>>(0),
        )?
        .flatten();
    if let Some(width) = largest {
        let meta = catalog::get_image_meta(id)?;
        if outdated_meta(id, meta.as_ref())? {
            enqueue_image(id, Priority::Viewed)?;
        }
        let version = render_epoch(meta.as_ref().map(|meta| meta.rendered_at.as_str()));
        let bounds = meta.and_then(|meta| meta.bounds);
        return Ok(Some(VariantSource { picture: Picture::Stored(width), is_final: true, version, bounds }));
    }
    Ok(image(id, ImageSize::Xl).await?.map(|ImageResult { body, is_final, version, .. }| VariantSource {
        picture: Picture::InHand(body),
        is_final,
        version,
        bounds: None,
    }))
}

/// The key a made image is kept under: the perfume, the render time of the cut-out it was
/// made from ("final" for one without, "plain" for the plain photo) and the variant.
fn cache_key(id: i64, version: Option<i64>, variant: &Variant) -> String {
    match version {
        Some(version) => format!("{id}:{version}:{}", variant_key(variant)),
        None => format!("{id}:final:{}", variant_key(variant)),
    }
}

/// Whether this variant is answered from memory: nothing to compute.
pub fn image_variant_ready(id: i64, variant: &Variant) -> Result<bool> {
    if !catalog::has_final_image(id, IMAGE_SIZES.small)? {
        return Ok(false);
    }
    let version = render_epoch(catalog::get_image_meta(id)?.as_ref().map(|meta| meta.rendered_at.as_str()));
    Ok(has_remembered(&cache_key(id, version, variant)))
}

/// The largest size of a cut-out rendered before that size existed, built from the photo
/// and the mask of the stored large size, and stored. `None` when it cannot be built: no
/// large size, no photo, or a photo of the other source than the cut-out was made from.
///
/// A plain `fn` that answers with a promise: the building under way is joined, or the
/// stored size read and the photo asked for, when this is called.
fn xl_from_stored_mask(id: i64) -> Result<rt::Promise<Result<Option<Bytes>>>> {
    if let Some(making) = XL_IN_THE_MAKING.with_borrow(|making| making.get(&id).cloned()) {
        return Ok(making);
    }
    let large = catalog::get_image(id, IMAGE_SIZES.large)?;
    let photo = original(id);
    let entered = InTheMaking { map: &XL_IN_THE_MAKING, key: id };
    let making = rt::Promise::new(async move {
        let _entered = entered;
        let source = photo.await?;
        let (Some(large), Some(source)) = (large, source) else { return Ok(None) };
        // The stored mask only fits the photo it was made from
        let of_second = catalog::get_image_meta(id)?.is_some_and(|meta| meta.source.as_deref() == Some("second"));
        if (source.source == PhotoSource::Second) != of_second {
            return Ok(None);
        }
        let body = rt::blocking(move || {
            let Image { width, height, data, .. } = photo_pixels(&source.body)?;
            let alpha = {
                let cut_out = pixels::decode(&large.data)?;
                Image::from_raw(cut_out.width, cut_out.height, 1, cut_out.alpha())?
            };
            let alpha = if (alpha.width, alpha.height) == (width, height) { alpha } else { alpha.resize(width, height, Kernel::Lanczos3)? };
            pixels::encode_webp(&Image::from_raw(width, height, 4, with_alpha(data, &alpha.data))?, 85, 95, 5)
        })
        .await?;
        catalog::set_image(id, IMAGE_SIZES.xl, WEBP, &body)?;
        Ok(Some(Bytes::from(body)))
    });
    XL_IN_THE_MAKING.with_borrow_mut(|under_way| under_way.insert(id, making.clone()));
    Ok(making)
}

#[cfg(test)]
#[path = "images_test.rs"]
mod tests;
