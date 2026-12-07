//! The public shape of a perfume in lists, and the links to its images.
//!
//! Owner A. `service.ts` 34–65 and 85–113 (`Item`, `cleanName`, `imageLink`, `toItem`).
//! The image state an item reports (`imageStatus`, `hasPhoto`, `renderEpoch`, 66–83) is
//! owner B's: [`super::image_state`].
//!
//! Ported by the integrator before the three owners started, since C's and B's tests read
//! records too. Its tests are owner A's (`service.test.ts`, `cleanName` and
//! `toItem image state`).

use std::fmt::Write as _;

use serde::Serialize;

use super::image_state::{IMAGE_VERSION, ImageStatus, image_status, render_epoch, rendered_ms};
use crate::catalog::catalog::{self, CatalogRow, ImageBounds};
use crate::catalog::cutout::ImageSize;
use crate::catalog::merge::merge_rating_values;
use crate::catalog::second::{self, SecondDetail};
use crate::clock;
use crate::errors::{Error, Result};
use crate::js;

/// The public shape of a perfume in lists.
///
/// The keys are in the order `toItem` sets them: `id`, `name`, `brand`, `imageStatus` and
/// `imageVersion` always, then each of the others when there is something to say. The two
/// keys of API 3.0 come last (`label`, `picture`): an answer of the TypeScript is this
/// one without them.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Item {
    pub id: i64,
    pub name: String,
    pub brand: String,
    pub image_status: ImageStatus,
    pub image_version: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub variant: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub year: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gender: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub image: Option<String>,
    /// The bottle alone, no empty space around it: fits a 240 px square
    #[serde(skip_serializing_if = "Option::is_none")]
    pub image_trimmed: Option<String>,
    /// Width / height of the trimmed image (ready images only)
    #[serde(skip_serializing_if = "Option::is_none")]
    pub image_aspect: Option<f64>,
    /// Opaque area of the cut-out as fractions of the image (ready images only)
    #[serde(skip_serializing_if = "Option::is_none")]
    pub image_bounds: Option<ImageBounds>,
    /// When the final image was rendered (ready images only)
    #[serde(skip_serializing_if = "Option::is_none")]
    pub image_updated_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rating: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub votes: Option<i64>,
    /// The perfume named in one line, for people: house, name, then the variant and the
    /// year in brackets where it has them ("Dior Homme Intense Eau de Parfum (2011)").
    /// Since API 3.0; the TypeScript has no such key.
    pub label: String,
    /// Everything about its picture in one place. Since API 3.0; the TypeScript has no
    /// such key.
    pub picture: Picture,
}

/// A perfume's picture as a client needs it to show and to cache it (API 3.0). It says
/// again, in one place, what `imageStatus`, `imageVersion`, `imageTrimmed`, `imageAspect`,
/// `imageUpdatedAt` and the `t` inside the image's address say between them.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Picture {
    pub status: ImageStatus,
    /// Whether this is the finished cut-out (`final`): the last word until it is rendered
    /// again. False for the plain photo shown meanwhile, and without a picture.
    #[serde(rename = "final")]
    pub is_final: bool,
    /// Which picture this is. For a finished cut-out, the time it was rendered, in seconds
    /// since 1970 (the `t` of its address): rendered again, it has a larger one. Otherwise
    /// the service's own image version, a small number.
    pub version: i64,
    /// The address of the picture, the bottle alone (`imageTrimmed`). For a finished
    /// cut-out the same address always answers the same picture. Left out without a picture.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// Width / height of the trimmed picture (finished cut-outs only)
    #[serde(skip_serializing_if = "Option::is_none")]
    pub aspect: Option<f64>,
    /// When the cut-out was rendered (finished cut-outs only)
    #[serde(skip_serializing_if = "Option::is_none")]
    pub updated_at: Option<String>,
}

/// A perfume named in one line: house, name, variant, and the year in brackets.
fn label_of(brand: &str, name: &str, variant: Option<&str>, year: Option<i64>) -> String {
    let mut label = String::with_capacity(brand.len() + name.len() + variant.map_or(0, str::len) + 9);
    label.push_str(brand);
    label.push(' ');
    label.push_str(name);
    if let Some(variant) = variant {
        label.push(' ');
        label.push_str(variant);
    }
    if let Some(year) = year {
        let _ = write!(label, " ({year})");
    }
    label
}

/// What [`clean_name`] makes of a name: the name without its year, and the year.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CleanName<'a> {
    pub name: &'a str,
    pub year: Option<i64>,
}

/// Split a trailing "(2011)" disambiguation out of a name. A year the entry has already
/// stays; the one in the name is taken only when it has none.
pub fn clean_name(name: &str, year: Option<i64>) -> CleanName<'_> {
    // /^(.*\S)\s*\(((?:19|20)\d{2})\)$/
    let as_it_is = CleanName { name, year };
    let bytes = name.as_bytes();
    let Some(open) = bytes.len().checked_sub(6) else { return as_it_is };
    let in_brackets = bytes[open] == b'(' && bytes[open + 5] == b')' && bytes[open + 1..open + 5].iter().all(u8::is_ascii_digit);
    if !in_brackets || !matches!(&bytes[open + 1..open + 3], b"19" | b"20") {
        return as_it_is;
    }
    // `.` stops at the end of a line, and the name starts the text
    let before = js::trim_end(&name[..open]);
    if before.is_empty() || before.contains(['\n', '\r', '\u{2028}', '\u{2029}']) {
        return as_it_is;
    }
    let in_name = bytes[open + 1..open + 5].iter().fold(0, |year, digit| year * 10 + i64::from(digit - b'0'));
    CleanName { name: before, year: year.or(Some(in_name)) }
}

/// The address of a perfume's image:
/// `{base_url}/images/{id}.webp?[fit=trim&][size={size}&]v={IMAGE_VERSION}[&pending=1][&t={epoch}]`
/// (`size` is left out for the small one).
///
/// Pending images get their own URL, so clients fetch the cut-out once it is ready.
/// Final URLs carry the render time: a re-render always gets a new URL, so no cache keeps
/// an old copy. `rendered_at` is the stored render time when the caller has read it
/// already; without it, and for a ready image, it is read here
/// (`catalog::get_image_meta`). The TypeScript's default for `status` (`imageStatus(row)`)
/// is never used: both callers pass it.
fn format_image_link(id: i64, base_url: &str, size: ImageSize, status: ImageStatus, epoch: Option<i64>, trim: bool) -> String {
    let mut link = String::with_capacity(base_url.len() + 48);
    let _ = write!(link, "{base_url}/images/{id}.webp?");
    if trim {
        link.push_str("fit=trim&");
    }
    if size != ImageSize::Small {
        link.push_str("size=");
        link.push_str(size.name());
        link.push('&');
    }
    let _ = write!(link, "v={IMAGE_VERSION}");
    if status == ImageStatus::Pending {
        link.push_str("&pending=1");
    }
    if let Some(t) = epoch.filter(|t| *t != 0) {
        let _ = write!(link, "&t={t}");
    }
    link
}

pub(super) fn image_link(row: &CatalogRow, base_url: &str, size: ImageSize, status: ImageStatus, rendered_at: Option<&str>, trim: bool) -> Result<String> {
    let rendered = match status {
        ImageStatus::Ready => match rendered_at {
            Some(at) => render_epoch(Some(at)),
            None => render_epoch(catalog::get_image_meta(row.id)?.as_ref().map(|meta| meta.rendered_at.as_str())),
        },
        ImageStatus::Pending | ImageStatus::None => None,
    };
    Ok(format_image_link(row.id, base_url, size, status, rendered, trim))
}

/// A catalog entry as lists show it: its name without the year in brackets, the state of
/// its image and the links to it (`image_state::image_status`, read when this is
/// called), and one rating from both sources, weighted by votes (`merge::merge_rating` with
/// `second::known_detail`).
pub fn to_item(row: &CatalogRow, base_url: &str) -> Result<Item> {
    Ok(record(row, base_url, None)?.item)
}

/// A record, and what was read of the store to make it that its caller needs as well.
pub(super) struct Record {
    pub item: Item,
    /// When the perfume's cut-out was rendered, as stored; `None` unless its image is ready
    /// and its record says. With it, the larger images' addresses are written without the
    /// image's record being read once more for each ([`image_link`]).
    pub rendered_at: Option<String>,
}

/// Pre-fetched per-item image and rating metadata for batch item construction.
pub(super) struct PrefetchedMeta {
    pub status: ImageStatus,
    pub rendered_at: Option<String>,
    pub bounds: Option<ImageBounds>,
    pub aspect: Option<f64>,
    pub second_rating: Option<(Option<f64>, Option<i64>)>,
}

/// Build an [`Item`] directly from pre-fetched database columns without issuing extra queries.
pub(super) fn item_from_prefetched(row: &CatalogRow, base_url: &str, pre: PrefetchedMeta) -> Result<Item> {
    let CleanName { name, year } = clean_name(&row.name, row.year);
    let status = pre.status;
    let rendered_at = pre.rendered_at.as_deref().filter(|at| !at.is_empty());
    let rendered_ms_val = match rendered_at {
        Some(at) => Some(rendered_ms(at).ok_or_else(|| Error::new(format!("Invalid time value: the image of perfume {} was rendered at {at:?}", row.id)))?),
        None => None,
    };
    let epoch = rendered_ms_val.map(|ms| ms.div_euclid(1000));
    let (image, image_trimmed) = if status == ImageStatus::None {
        (None, None)
    } else {
        let link_epoch = if status == ImageStatus::Ready { epoch } else { None };
        (
            Some(format_image_link(row.id, base_url, ImageSize::Small, status, link_epoch, false)),
            Some(format_image_link(row.id, base_url, ImageSize::Small, status, link_epoch, true)),
        )
    };
    let image_updated_at = rendered_ms_val.map(clock::iso);
    let (s_rating, s_votes) = pre.second_rating.unwrap_or((None, None));
    let rated = merge_rating_values(row.rating, row.votes, s_rating, s_votes);
    let variant = row.variant.clone().filter(|variant| !variant.is_empty());
    let year = year.filter(|year| *year != 0);
    let image_aspect = pre.aspect.filter(|aspect| *aspect != 0.0 && !aspect.is_nan());
    let picture = Picture {
        status,
        is_final: status == ImageStatus::Ready,
        version: epoch.filter(|t| *t != 0).unwrap_or(IMAGE_VERSION),
        url: image_trimmed.clone(),
        aspect: image_aspect,
        updated_at: image_updated_at.clone(),
    };
    Ok(Item {
        id: row.id,
        name: name.to_owned(),
        brand: row.brand.clone(),
        image_status: status,
        image_version: IMAGE_VERSION,
        label: label_of(&row.brand, name, variant.as_deref(), year),
        variant,
        year,
        gender: row.gender.clone().filter(|gender| !gender.is_empty()),
        image,
        image_trimmed,
        image_aspect,
        image_bounds: pre.bounds,
        image_updated_at,
        rating: rated.rating.filter(|rating| *rating != 0.0 && !rating.is_nan()),
        votes: rated.votes.filter(|votes| *votes != 0),
        picture,
    })
}

/// [`to_item`], for a caller that has read the second source's stored details of the
/// perfume already (`known`: `Some(None)` when it has, and there are none) or needs the
/// render time afterwards. The record is `to_item`'s, and the store is asked in the same
/// order, without what the caller brought.
pub(super) fn record(row: &CatalogRow, base_url: &str, known: Option<Option<&SecondDetail>>) -> Result<Record> {
    let status = image_status(row)?;
    let meta = if status == ImageStatus::Ready { catalog::get_image_meta(row.id)? } else { None };
    let rendered_at = meta.as_ref().map(|meta| meta.rendered_at.clone());
    let second_rating = match known {
        Some(Some(detail)) => Some((detail.rating, detail.votes)),
        Some(None) => None,
        None => second::known_rating(row.id)?,
    };
    let item = item_from_prefetched(
        row,
        base_url,
        PrefetchedMeta {
            status,
            rendered_at: rendered_at.clone(),
            bounds: meta.as_ref().and_then(|meta| meta.bounds),
            aspect: meta.as_ref().and_then(|meta| meta.aspect),
            second_rating,
        },
    )?;
    Ok(Record { item, rendered_at })
}

#[cfg(test)]
#[path = "items_test.rs"]
mod tests;
