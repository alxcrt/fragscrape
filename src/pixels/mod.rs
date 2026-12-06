//! Pixels: decoding, resizing, compositing and encoding images without leaving the process.
//!
//! The TypeScript did its image work with sharp (libvips), chaining pipelines and often
//! encoding to PNG and decoding again between two steps. Here an [`Image`] is a plain buffer
//! of 8-bit pixels, and every step is a function over it: nothing is encoded before the
//! last step, a step that changes nothing copies nothing, and resizing is SIMD.
//!
//! Everything here is pure computing over owned data. The service calls it through
//! [`crate::rt::blocking`], never on its own thread.
//!
//! What replaces which sharp call:
//!
//! | sharp | here |
//! | --- | --- |
//! | `sharp(bytes).metadata()` | [`metadata`] (reads the header only) |
//! | `sharp(bytes)…raw().toBuffer()` | [`decode`]; with `.ensureAlpha()` [`decode_rgba`] |
//! | `sharp(bytes).resize(…)` of a photo much larger than the result | [`decode_for_resize`], then the resize |
//! | `.rotate()` (never called by the TypeScript) | [`Image::oriented`] with [`Metadata::orientation`] |
//! | `sharp(raw, { raw: { width, height, channels } })` | [`Image::from_raw`] |
//! | `.ensureAlpha()` / `.removeAlpha()` | [`Image::into_rgba`] / [`Image::into_rgb`] |
//! | `.extractChannel(3)` after `.ensureAlpha()` | [`Image::alpha`]; any channel: [`Image::channel`] |
//! | `.flatten({ background })` | [`Image::flatten`] |
//! | `.greyscale()` | [`Image::greyscale`] |
//! | `.resize(w, h, { fit: 'fill' })` | [`Image::resize`] |
//! | `.resize(w, h, { fit: 'inside', withoutEnlargement })` | [`Image::resize_inside`]; the size alone: [`fit_inside`] |
//! | `.extract(box)` | [`Image::extract`]; followed by `.resize(…)`: [`Image::resize_from`] |
//! | `.extend({ top, bottom, left, right, background })` | [`Image::extend`] |
//! | `.stats()` → `isOpaque`, `channels[3].min` | [`Image::is_opaque`] |
//! | `.webp({ quality, alphaQuality, effort })` | [`encode_webp`] |
//! | `.avif({ quality, effort })` | [`encode_avif`] |
//! | `.png({ compressionLevel })` | [`encode_png`] |
//! | `.jpeg({ quality, mozjpeg: true })` | [`encode_jpeg`] |
//! | (not used by the TypeScript, offered) | [`Image::trim_box`], [`Image::composite`], [`Image::blur`], [`Image::threshold`] |
//!
//! How close a picture is to another (to sharp's, in the tests and timings): [`psnr`], [`ssim`].

mod decode;
mod encode;
mod metrics;
mod ops;
mod resize;

pub use decode::{Fit, Format, Metadata, decode, decode_for_resize, decode_rgba, metadata};
pub use encode::{encode_avif, encode_jpeg, encode_png, encode_webp};
pub use metrics::{psnr, ssim};
pub use resize::{Kernel, fit_inside};

use crate::errors::{Error, Result};

/// A picture in memory: 8 bits per channel, rows from the top, channels interleaved.
/// One channel is grey, three are RGB, four are RGBA with alpha not multiplied in.
/// Colours are sRGB.
#[derive(Clone, PartialEq, Eq)]
pub struct Image {
    /// Pixels in a row
    pub width: usize,
    /// Rows
    pub height: usize,
    /// Bytes per pixel: 1, 3 or 4
    pub channels: usize,
    /// `width * height * channels` bytes
    pub data: Vec<u8>,
}

impl std::fmt::Debug for Image {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Image({}x{}, {} channels)", self.width, self.height, self.channels)
    }
}

impl Image {
    /// Raw pixels as a picture (`sharp(data, { raw: { width, height, channels } })`).
    pub fn from_raw(width: usize, height: usize, channels: usize, data: Vec<u8>) -> Result<Self> {
        if !matches!(channels, 1 | 3 | 4) {
            return Err(Error::new(format!("A picture has 1, 3 or 4 channels, not {channels}")));
        }
        if width == 0 || height == 0 {
            return Err(Error::new("A picture has at least one pixel"));
        }
        if width.checked_mul(height).and_then(|n| n.checked_mul(channels)) != Some(data.len()) {
            return Err(Error::new(format!("{} bytes are not a picture of {width}x{height} with {channels} channels", data.len())));
        }
        Ok(Self { width, height, channels, data })
    }

    /// A picture of one colour (`sharp({ create: … })`); the colour has one value per channel.
    pub fn filled(width: usize, height: usize, colour: &[u8]) -> Result<Self> {
        let Some(pixels) = width.checked_mul(height).filter(|pixels| pixels.checked_mul(colour.len()).is_some()) else {
            return Err(Error::new(format!("A picture of {width}x{height} is too large")));
        };
        Self::from_raw(width, height, colour.len(), colour.repeat(pixels))
    }

    /// Whether the picture has an alpha channel.
    pub fn has_alpha(&self) -> bool {
        self.channels == 4
    }

    pub(crate) fn pixels(&self) -> usize {
        self.width * self.height
    }
}

#[cfg(test)]
#[path = "mod_test.rs"]
mod tests;
