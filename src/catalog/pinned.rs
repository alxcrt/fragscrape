//! Cut-outs put in by hand.
//!
//! On a few bottles the pipeline's cut-out is wrong in a way its rules do not repair (white
//! or clear glass on a white background), while a whole one exists: the second source's own
//! cut-out, or a picture made elsewhere. Such a picture is looked at, then pinned: stored in
//! the same sizes as any cut-out and marked with where it came from. The pipeline leaves a
//! pinned cut-out alone, whatever model, recipe or photo choice comes later, until it is
//! unpinned. Nothing is pinned automatically (see second.cutoutUrl for why).

use rusqlite::params;

use crate::catalog::catalog::{self, ImageBounds};
use crate::catalog::cutout::{self, IMAGE_SIZES, Sizes};
use crate::errors::{Error, Result};
use crate::pixels::{self, Fit, Kernel};
use crate::rt;

/// `image_meta.model` of a pinned cut-out: no model made it.
const PINNED_MODEL: &str = "pinned";
/// `image_meta.model` that makes the pipeline render a cut-out again when its turn comes.
pub const STALE_MODEL: &str = "stale";

/// Alpha from which a pixel counts as solid. The second source writes 254 for opaque.
const SOLID: u8 = 250;
/// A cut-out shows a product on nothing: at least this share of it is clear, and this share solid.
const MIN_CLEAR: f64 = 0.03;
const MIN_SOLID: f64 = 0.03;

/// Whose photo a cut-out shows (the TypeScript's `'first' | 'second'`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PhotoSource {
    First,
    Second,
}

impl PhotoSource {
    /// The source as `image_meta.source` holds it.
    pub const fn name(self) -> &'static str {
        match self {
            PhotoSource::First => "first",
            PhotoSource::Second => "second",
        }
    }
}

/// What was stored of a cut-out put in by hand.
#[derive(Debug, Clone, PartialEq)]
pub struct Pinned {
    pub id: i64,
    /// The size of the largest stored picture, which is the picture's own unless it was
    /// larger than the largest stored size
    pub width: usize,
    pub height: usize,
    pub bounds: ImageBounds,
    pub aspect: Option<f64>,
    /// How many bytes each stored size takes
    pub bytes: Sizes<usize>,
}

/// The picture as it is stored: its sizes as WebP, and what was measured of it.
struct Made {
    width: usize,
    height: usize,
    bounds: ImageBounds,
    sizes: Sizes<Vec<u8>>,
}

/// Look at the picture and make its stored sizes. Pure computing.
fn make(image: &[u8]) -> Result<Made> {
    if !pixels::metadata(image)?.has_alpha {
        return Err(Error::new("The picture has no transparency: it is a photo, not a cut-out"));
    }
    let max = IMAGE_SIZES.xl as usize;
    let mut picture = pixels::decode_for_resize(image, max, max, Fit::Inside)?.resize_inside(max, max, true, Kernel::Lanczos3)?.into_rgba();
    let n = picture.width * picture.height;
    let (mut clear, mut solid) = (0usize, 0usize);
    for pixel in picture.data.as_chunks_mut::<4>().0 {
        if pixel[3] >= SOLID {
            pixel[3] = 255;
            solid += 1;
        } else if pixel[3] == 0 {
            clear += 1;
        }
    }
    if (clear as f64) < MIN_CLEAR * n as f64 {
        return Err(Error::new("Hardly any of the picture is transparent: its background was not removed"));
    }
    if (solid as f64) < MIN_SOLID * n as f64 {
        return Err(Error::new("Hardly any of the picture is solid: there is no product in it"));
    }
    let bounds = cutout::opaque_bounds(&picture.data, picture.width, picture.height).ok_or_else(|| Error::new("The picture is empty"))?;
    let sizes = cutout::encode(&picture)?;
    Ok(Made { width: picture.width, height: picture.height, bounds, sizes })
}

/// Store `image` (any format with transparency) as the perfume's cut-out and pin it.
/// `origin` says where the picture came from; `source` whose photo it shows, if either's.
/// Refused: a picture without transparency or with hardly any (a photo, its background still
/// there) and one with hardly anything solid in it. Whether the bottle is whole is not
/// judged here: that is what looking at the picture first is for.
pub async fn pin_cutout(id: i64, image: Vec<u8>, origin: &str, source: Option<PhotoSource>) -> Result<Pinned> {
    if catalog::get_by_id(id)?.is_none() {
        return Err(Error::new(format!("No perfume {id}")));
    }
    let origin = origin.trim();
    if origin.is_empty() {
        return Err(Error::new("A pinned cut-out needs an origin"));
    }
    let Made { width, height, bounds, sizes } = rt::blocking(move || make(&image)).await?;
    let aspect = cutout::aspect_of(Some(&bounds), width, height);
    catalog::raw_db().transaction(|| {
        for (size, stored) in sizes.iter() {
            catalog::set_image(id, size.width(), "image/webp", stored)?;
        }
        catalog::set_image_meta(id, Some(&bounds), Some(PINNED_MODEL), source.map(PhotoSource::name), aspect)?;
        catalog::set_image_pinned(id, Some(origin))?;
        catalog::finish_image_job(id)
    })?;
    Ok(Pinned { id, width, height, bounds, aspect, bytes: sizes.map(|stored| stored.len()) })
}

/// Hand a pinned cut-out back to the pipeline: it keeps being served, and is rendered again
/// from the photo when its turn comes. False when the perfume's cut-out was not pinned.
pub fn unpin_cutout(id: i64) -> Result<bool> {
    if catalog::get_image_meta(id)?.is_none_or(|meta| meta.pinned.is_none_or(|origin| origin.is_empty())) {
        return Ok(false);
    }
    let db = catalog::raw_db();
    db.transaction(|| {
        catalog::set_image_pinned(id, None)?;
        db.run("UPDATE image_meta SET model = ? WHERE id = ?", params![STALE_MODEL, id])?;
        catalog::enqueue_image_job(id, 0)
    })?;
    Ok(true)
}

#[cfg(test)]
#[path = "pinned_test.rs"]
mod tests;
