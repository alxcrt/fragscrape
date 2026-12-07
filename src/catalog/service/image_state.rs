//! The state of a perfume's image as records report it, and whether a stored cut-out is
//! still the one that would be made today.
//!
//! Owner B. `service.ts` 34 (`ImageStatus`), 66–83 (`hasPhoto`, `imageStatus`,
//! `renderEpoch`), 1228–1229 (`IMAGE_VERSION`) and 1258–1286 (`renderId`, `EARLIER_RECIPE`,
//! `outdated`). `STALE` (1271–1272) is used by the glass check alone: [`super::upkeep`].
//!
//! Owner A's `to_item` and `image_link` call [`image_status`], [`render_epoch`] and
//! [`IMAGE_VERSION`]; nothing here calls into A's or C's files.
//!
//! Ported by the integrator before the three owners started, since every record goes
//! through it. Its tests are owner B's (`service.test.ts`, "cut-outs made before the glass
//! repair restored missing pieces" and what else reaches `outdated`).

use serde::Serialize;

use crate::catalog::catalog::{self, CatalogRow};
use crate::catalog::cutout::IMAGE_SIZES;
use crate::catalog::image_ai::{mask_needs_refine, model_id};
use crate::catalog::second;
use crate::clock;
use crate::errors::Result;

/// Whether a perfume's image is the final cut-out (`ready`), still the plain photo while
/// the cut-out is made (`pending`), or there is no photo of it (`none`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ImageStatus {
    Ready,
    Pending,
    None,
}

/// Bump to make clients and caches fetch freshly rendered images.
pub const IMAGE_VERSION: i64 = 7;

/// Whether there is a photo of this perfume: the first source's, or the second's for a linked
/// one, unless that was the second source's "coming soon" graphic not long ago.
pub(super) fn has_photo(row: &CatalogRow) -> Result<bool> {
    if row.image.as_deref().is_some_and(|image| !image.is_empty()) {
        return Ok(true);
    }
    Ok(second::linked(row.id)?.link().is_some_and(|link| !link.no_photo))
}

/// The state of a perfume's image: `None` without a photo ([`has_photo`]), `Ready` once
/// the small cut-out is stored (`catalog::has_final_image`), `Pending` until then.
pub(super) fn image_status(row: &CatalogRow) -> Result<ImageStatus> {
    if !has_photo(row)? {
        return Ok(ImageStatus::None);
    }
    Ok(if catalog::has_final_image(row.id, IMAGE_SIZES.small)? { ImageStatus::Ready } else { ImageStatus::Pending })
}

/// A stored render time ("2026-11-28 00:54:00", UTC) as seconds since the epoch: the `t`
/// of an image's address and an image answer's `version`. `None` without a time, and for
/// what is no time (not a number in the TypeScript, which every caller took as none).
pub(super) fn render_epoch(rendered_at: Option<&str>) -> Option<i64> {
    Some(rendered_ms(rendered_at.filter(|at| !at.is_empty())?)?.div_euclid(1000))
}

/// A stored render time in milliseconds since the epoch
/// (`Date.parse(renderedAt.replace(' ', 'T') + 'Z')`); `None` for what is no time.
pub(super) fn rendered_ms(rendered_at: &str) -> Option<i64> {
    let bytes = rendered_at.as_bytes();
    if bytes.len() <= 63 {
        let mut buf = [0u8; 64];
        buf[..bytes.len()].copy_from_slice(bytes);
        if let Some(pos) = buf[..bytes.len()].iter().position(|&b| b == b' ') {
            buf[pos] = b'T';
        }
        buf[bytes.len()] = b'Z';
        return std::str::from_utf8(&buf[..=bytes.len()]).ok().and_then(clock::parse);
    }
    clock::parse(&format!("{}Z", rendered_at.replacen(' ', "T", 1)))
}

/// Identifies how a cut-out was made: the model plus the post-processing applied to its mask
/// (the model's name alone when its mask is refined here, `{model}+glass3` when it is used
/// as it is). Stored cut-outs made another way get re-rendered.
pub(super) fn render_id() -> String {
    if mask_needs_refine() { model_id().to_owned() } else { format!("{}+glass3", model_id()) }
}

/// The recipe before this one (`{model}+glass2`). Nearly all of its cut-outs come out the
/// same today, so they stay current until each has been checked against its photo
/// ([`super::upkeep::recheck_glass`]).
pub(super) fn earlier_recipe() -> String {
    format!("{}+glass2", model_id())
}

/// Zero-allocation check whether `model` matches the current [`render_id`] or [`earlier_recipe`].
fn current_model(model: Option<&str>) -> bool {
    let Some(model) = model else { return false };
    let base = model_id();
    let Some(suffix) = model.strip_prefix(base) else { return false };
    if mask_needs_refine() { suffix.is_empty() || suffix == "+glass2" } else { matches!(suffix, "+glass3" | "+glass2") }
}

/// A stored cut-out that should be made again: by a different model or recipe (e.g. the
/// retired INT8 build), or from the other source's photo now that it was chosen (only a
/// made choice counts: while it is open, the cut-out stays as it is). Never one that was
/// put in by hand (pinned.ts): that one stays until it is unpinned. False without a stored
/// cut-out's record.
pub(super) fn outdated(id: i64) -> Result<bool> {
    let meta = catalog::get_image_meta(id)?;
    outdated_meta(id, meta.as_ref())
}

/// [`outdated`] when the caller already loaded `image_meta`.
pub(super) fn outdated_meta(id: i64, meta: Option<&catalog::ImageMeta>) -> Result<bool> {
    let Some(meta) = meta else { return Ok(false) };
    if meta.pinned.as_deref().is_some_and(|pinned| !pinned.is_empty()) {
        return Ok(false);
    }
    if !current_model(meta.model.as_deref()) {
        return Ok(true);
    }
    // Only a made choice counts: while it is open, the cut-out stays as it is
    let choice = second::linked(id)?.link().and_then(|link| link.photo);
    Ok(choice.is_some_and(|second| second != (meta.source.as_deref() == Some("second"))))
}

#[cfg(test)]
#[path = "image_state_test.rs"]
mod tests;
