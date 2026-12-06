//! Image delivery: one stored cut-out, served in the size, crop and format an app needs.
//!
//! The stored images keep the photo's framing (the bottle somewhere in a square, with
//! empty space around it), so that the plain photo shown first and the cut-out that
//! replaces it line up. That is right for a swap in place and wrong for everything else:
//! a list, a card or a share image wants the bottle to fill the frame. Instead of handing
//! every app the bottle's box to crop by, the image URL takes the wish:
//!
//! ```text
//! /images/42.webp?fit=trim            the bottle alone, no empty space
//! /images/42.webp?fit=trim&w=480      ...to fit 480 px (for srcset)
//! /images/42.avif?fit=trim&w=480      ...as AVIF
//! /images/42.jpg?fit=trim&pad=8&bg=f5f2ec   ...on a colour, with a margin (a share image)
//! ```
//!
//! Everything is made by the pixel kit from the largest stored cut-out when first asked
//! for, kept in memory for a while, and cached by the CDN in front for as long as any image.
//! Widths snap to a fixed ladder, so what an app asks for by a size is one of ten images.
//! A background colour and a margin are whatever the caller writes: the images one perfume
//! can be asked for are not few, and it is not their number that bounds the work. What
//! does: the route counts every image it has to make against the caller's address (so
//! many a minute, see the routes), and what is made is kept within a fixed size.

use std::cell::RefCell;

use bytes::Bytes;
use indexmap::IndexMap;

use crate::catalog::catalog::ImageBounds;
use crate::catalog::image_process::silhouette;
use crate::errors::{Error, Result};
use crate::http::Query;
use crate::js;
use crate::pixels::{self, Fit, Kernel};

/// The widths an image is made in; a requested width is rounded up to the next one.
const WIDTHS: [u32; 10] = [96, 160, 240, 320, 480, 640, 720, 960, 1200, 1440];
/// The widths the sizes of the stored images stand for (`size=`), when no width is given.
const SIZES: [(&str, u32); 3] = [("small", 240), ("large", 720), ("xl", 1440)];
const MAX_PAD: f64 = 25.0;

/// A format an image is delivered in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Format {
    Webp,
    Avif,
    Png,
    Jpg,
}

impl Format {
    /// The format an extension of an image URL asks for (`jpeg` is `jpg`), in any case of letters.
    pub fn of_extension(extension: &str) -> Option<Self> {
        match extension.to_lowercase().as_str() {
            "webp" => Some(Format::Webp),
            "avif" => Some(Format::Avif),
            "png" => Some(Format::Png),
            "jpg" | "jpeg" => Some(Format::Jpg),
            _ => None,
        }
    }

    /// The format's name in keys.
    pub const fn name(self) -> &'static str {
        match self {
            Format::Webp => "webp",
            Format::Avif => "avif",
            Format::Png => "png",
            Format::Jpg => "jpg",
        }
    }

    /// The `Content-Type` an image of the format is sent with (`CONTENT_TYPES[format]`).
    pub const fn content_type(self) -> &'static str {
        match self {
            Format::Webp => "image/webp",
            Format::Avif => "image/avif",
            Format::Png => "image/png",
            Format::Jpg => "image/jpeg",
        }
    }
}

/// An image made to order from a stored one.
#[derive(Debug, Clone, PartialEq)]
pub struct Variant {
    /// The image fits a square of this many pixels; it is never enlarged beyond its source
    pub width: u32,
    /// Cropped to the bottle
    pub trim: bool,
    /// Margin around a trimmed bottle, in percent of its longer side
    pub pad: f64,
    /// Background colour as six hex digits; `None` keeps the image transparent
    pub bg: Option<String>,
    pub format: Format,
}

/// The next width of the ladder that is at least `width` (the largest for anything above it).
pub fn snap_width(width: u32) -> u32 {
    WIDTHS.into_iter().find(|&w| w >= width).unwrap_or(WIDTHS[WIDTHS.len() - 1])
}

/// What an image URL asks for. `None` is the stored image as it is (the URLs the API has
/// always returned); an error (a validation error: status 400) says what is wrong with a
/// parameter.
pub fn parse_variant(query: Query<'_>, extension: &str) -> Result<Option<Variant>> {
    // A parameter given once, plainly, and not empty
    let text = |name: &str| query.text(name).filter(|value| !value.is_empty());
    let digits = |value: &str| !value.is_empty() && value.bytes().all(|byte| byte.is_ascii_digit());
    let Some(format) = Format::of_extension(extension) else { return Err(Error::validation("Unknown image format")) };

    let mut width = None;
    if let Some(w) = text("w") {
        // One to five digits, and not nothing
        match w.parse::<u32>() {
            Ok(pixels) if digits(&w) && w.len() <= 5 && pixels >= 1 => width = Some(snap_width(pixels)),
            _ => return Err(Error::validation("w must be a width in pixels")),
        }
    }
    let trim = match text("fit").as_deref() {
        Some("trim") => true,
        Some("square") => false,
        Some(_) => return Err(Error::validation("fit must be trim or square")),
        None => text("trim").as_deref() == Some("1"),
    };

    let mut pad = 0.0;
    if let Some(p) = text("pad") {
        // One or two digits, and perhaps one more after a point
        let (whole, tenth) = p.split_once('.').map_or((&*p, None), |(whole, tenth)| (whole, Some(tenth)));
        let written = digits(whole) && whole.len() <= 2 && tenth.is_none_or(|tenth| digits(tenth) && tenth.len() == 1);
        match p.parse::<f64>() {
            Ok(percent) if written && percent <= MAX_PAD => pad = if trim { percent } else { 0.0 },
            _ => return Err(Error::validation(format!("pad must be a percentage from 0 to {MAX_PAD}"))),
        }
    }
    let mut bg = None;
    if let Some(colour) = text("bg") {
        if !matches!(colour.len(), 3 | 6) || !colour.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return Err(Error::validation("bg must be a colour as 3 or 6 hex digits"));
        }
        let colour = colour.to_ascii_lowercase();
        bg = Some(if colour.len() == 3 { colour.chars().flat_map(|digit| [digit, digit]).collect() } else { colour });
    }
    // JPEG has no transparency
    if format == Format::Jpg && bg.is_none() {
        bg = Some("ffffff".to_owned());
    }

    if format == Format::Webp && width.is_none() && !trim && bg.is_none() {
        return Ok(None);
    }
    let width = width.unwrap_or_else(|| {
        let size = text("size");
        let size = size.as_deref().unwrap_or("small");
        SIZES.iter().find(|(name, _)| *name == size).map_or(SIZES[0].1, |&(_, width)| width)
    });
    Ok(Some(Variant { width, trim, pad, bg, format }))
}

/// A short, stable name for a variant: part of cache keys and ETags.
pub fn variant_key(v: &Variant) -> String {
    let mut key = format!("{}-{}", v.format.name(), v.width);
    if v.trim {
        key.push_str("-trim");
    }
    if v.pad != 0.0 && !v.pad.is_nan() {
        key.push_str("-p");
        key.push_str(&js::number_to_string(v.pad));
    }
    if let Some(bg) = v.bg.as_deref().filter(|bg| !bg.is_empty()) {
        key.push('-');
        key.push_str(bg);
    }
    key
}

/// The colour six hex digits stand for.
fn colour(hex: &str) -> Result<[u8; 3]> {
    let channel = |at: usize| hex.get(at..at + 2).and_then(|digits| u8::from_str_radix(digits, 16).ok());
    match (hex.len(), channel(0), channel(2), channel(4)) {
        (6, Some(r), Some(g), Some(b)) => Ok([r, g, b]),
        _ => Err(Error::new(format!("{hex} is not a colour of six hex digits"))),
    }
}

/// Make the variant from a stored image. `bounds` is the bottle's box as fractions of that
/// image (for a trimmed variant); without one the image is left uncropped.
///
/// Pure computing: the service calls it through `rt::blocking`. The steps are in the
/// order libvips runs them in, whatever order the TypeScript named them in: the box is cut
/// out, the margin added, the background laid under, and only then is the image made
/// smaller.
pub fn render_variant(source: &[u8], v: &Variant, bounds: Option<&ImageBounds>) -> Result<Vec<u8>> {
    let side = v.width.max(1) as usize;
    let mut image = match bounds.filter(|_| v.trim) {
        Some(bounds) => {
            let image = pixels::decode(source)?;
            let (width, height) = (image.width as f64, image.height as f64);
            let left = js::min(width - 1.0, js::max(0.0, (bounds.x * width).floor()));
            let top = js::min(height - 1.0, js::max(0.0, (bounds.y * height).floor()));
            let w = js::max(1.0, js::min(width - left, (bounds.w * width).ceil()));
            let h = js::max(1.0, js::min(height - top, (bounds.h * height).ceil()));
            if [left, top, w, h].iter().any(|v| v.is_nan()) {
                return Err(Error::new("The bottle's box is not a box"));
            }
            let (w, h) = (w as usize, h as usize);
            let image = image.extract(left as usize, top as usize, w, h)?;
            if v.pad > 0.0 {
                let margin = js::round(w.max(h) as f64 * v.pad / 100.0) as usize;
                image.into_rgba().extend(margin, margin, margin, margin, [0, 0, 0, 0])
            } else {
                image
            }
        }
        // Nothing is cut out first: a large JPEG may come out of its decoder smaller
        None => pixels::decode_for_resize(source, side, side, Fit::Inside)?,
    };
    if let Some(bg) = &v.bg {
        image = image.flatten(colour(bg)?);
    }
    let image = image.resize_inside(side, side, true, Kernel::Lanczos3)?;
    match v.format {
        Format::Avif => pixels::encode_avif(&image, 62, 3),
        Format::Png => pixels::encode_png(&image, 8),
        Format::Jpg => pixels::encode_jpeg(&image, 86),
        Format::Webp => pixels::encode_webp(&image, 85, 95, 4),
    }
}

const BOX_SIZE: usize = 256;
const BOX_TOLERANCE: u8 = 10;

/// The product's box in a plain studio photo, as fractions of the photo: what the
/// background (the colour of the photo's edge) cannot reach from the edge. Used while a
/// cut-out is not ready, so a trimmed image shows the same crop before and after.
/// `None` when the photo has no plain background to tell the product from; an error is a
/// picture that cannot be read.
pub fn photo_box(photo: &[u8]) -> Result<Option<ImageBounds>> {
    let small = pixels::decode_for_resize(photo, BOX_SIZE, BOX_SIZE, Fit::Inside)?.flatten([255, 255, 255]).resize_inside(
        BOX_SIZE,
        BOX_SIZE,
        false,
        Kernel::Lanczos3,
    )?;
    let (w, h) = (small.width, small.height);
    let Some(found) = silhouette(&small.data, w, h, BOX_TOLERANCE) else { return Ok(None) };
    // The whole photo: no background to crop away
    if found.min_x == 0 && found.min_y == 0 && found.max_x == w - 1 && found.max_y == h - 1 {
        return Ok(None);
    }
    let (width, height) = (w as f64, h as f64);
    Ok(Some(ImageBounds {
        x: found.min_x as f64 / width,
        y: found.min_y as f64 / height,
        w: (found.max_x - found.min_x + 1) as f64 / width,
        h: (found.max_y - found.min_y + 1) as f64 / height,
    }))
}

/// Made images, most recently used last; the oldest go when the total passes the limit.
const MEMORY_BYTES: usize = 96 * 1024 * 1024;

#[derive(Default)]
struct Memory {
    images: IndexMap<String, Bytes>,
    held: usize,
}

thread_local! {
    static MEMORY: RefCell<Memory> = RefCell::new(Memory::default());
}

/// A made image kept under `key`, if it is still there; it then counts as just used.
pub fn remembered(key: &str) -> Option<Bytes> {
    MEMORY.with_borrow_mut(|memory| {
        let (key, body) = memory.images.shift_remove_entry(key)?;
        memory.images.insert(key, body.clone());
        Some(body)
    })
}

/// Keep a made image under `key`. What was least recently used is dropped while more than
/// the limit is held (an image larger than the limit is not kept at all).
pub fn remember(key: &str, body: Bytes) {
    MEMORY.with_borrow_mut(|memory| {
        if let Some(before) = memory.images.shift_remove(key) {
            memory.held -= before.len();
        }
        memory.held += body.len();
        memory.images.insert(key.to_owned(), body);
        while memory.held > MEMORY_BYTES {
            let Some((_, oldest)) = memory.images.shift_remove_index(0) else { break };
            memory.held -= oldest.len();
        }
    });
}

#[cfg(test)]
#[path = "image_variant_test.rs"]
mod tests;
