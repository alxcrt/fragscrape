//! What is done to pixels between decoding and encoding: channels, boxes, colours.

use std::sync::LazyLock;

use super::Image;
use crate::errors::{Error, Result};

impl Image {
    /// The picture with an alpha channel; one that had none is opaque (`.ensureAlpha()`).
    /// A picture that has one is handed back as it came.
    pub fn into_rgba(self) -> Image {
        let data = match self.channels {
            4 => return self,
            3 => self.data.as_chunks::<3>().0.iter().flat_map(|p| [p[0], p[1], p[2], 255]).collect(),
            _ => self.data.iter().flat_map(|&v| [v, v, v, 255]).collect(),
        };
        Image { width: self.width, height: self.height, channels: 4, data }
    }

    /// The picture without its alpha channel, the colours as they are (`.removeAlpha()`);
    /// grey becomes RGB. To blend with a background instead, see [`Image::flatten`].
    pub fn into_rgb(self) -> Image {
        let data = match self.channels {
            3 => return self,
            4 => self.data.as_chunks::<4>().0.iter().flat_map(|p| [p[0], p[1], p[2]]).collect(),
            _ => self.data.iter().flat_map(|&v| [v, v, v]).collect(),
        };
        Image { width: self.width, height: self.height, channels: 3, data }
    }

    /// One channel of the picture, a byte per pixel (`.extractChannel(index)`).
    pub fn channel(&self, index: usize) -> Result<Vec<u8>> {
        if index >= self.channels {
            return Err(Error::new(format!("A picture with {} channels has no channel {index}", self.channels)));
        }
        Ok(self.data.iter().skip(index).step_by(self.channels).copied().collect())
    }

    /// The alpha of every pixel, a byte each; 255 throughout for a picture without an
    /// alpha channel (`.ensureAlpha().extractChannel(3)`).
    pub fn alpha(&self) -> Vec<u8> {
        if self.channels == 4 { self.data.iter().skip(3).step_by(4).copied().collect() } else { vec![255; self.pixels()] }
    }

    /// Whether no pixel is transparent at all (`stats()`: `isOpaque`, or the alpha
    /// channel's minimum being 255).
    pub fn is_opaque(&self) -> bool {
        self.channels != 4 || self.data.as_chunks::<4>().0.iter().all(|pixel| pixel[3] == 255)
    }

    /// The picture on a background colour, as RGB (`.flatten({ background })`). The
    /// rounding is libvips's: the blend is cut off, not rounded.
    pub fn flatten(self, background: [u8; 3]) -> Image {
        if self.channels != 4 {
            return self.into_rgb();
        }
        let blend = |colour: u8, alpha: u32, back: u8| ((u32::from(colour) * alpha + u32::from(back) * (255 - alpha)) / 255) as u8;
        let data = self
            .data
            .as_chunks::<4>()
            .0
            .iter()
            .flat_map(|p| {
                let alpha = u32::from(p[3]);
                [blend(p[0], alpha, background[0]), blend(p[1], alpha, background[1]), blend(p[2], alpha, background[2])]
            })
            .collect();
        Image { width: self.width, height: self.height, channels: 3, data }
    }

    /// The picture in grey, one channel (`.greyscale()`): the luminance of each pixel in
    /// linear light, by libvips's own arithmetic (its tables, its single precision, its
    /// interpolation), so the grey levels are sharp's. Alpha is dropped: flatten first.
    pub fn greyscale(self) -> Image {
        if self.channels == 1 {
            return self;
        }
        let Grey { linear, encoded } = &*GREY;
        let data = self
            .data
            .chunks_exact(self.channels)
            .map(|p| {
                let (r, g, b) = (linear[usize::from(p[0])], linear[usize::from(p[1])], linear[usize::from(p[2])]);
                // CIE linear luminance, on the scale of the table
                let y = ((0.2126 * f64::from(r) + 0.7152 * f64::from(g) + 0.0722 * f64::from(b)) as f32 * 255.0).clamp(0.0, 255.0);
                // Between the two nearest entries of the table
                let at = y as usize;
                let level = encoded[at] as f32 + (encoded[at + 1] - encoded[at]) as f32 * (y - at as f32);
                (f64::from(level) + 0.5) as u8
            })
            .collect();
        Image { width: self.width, height: self.height, channels: 1, data }
    }

    /// A box cut out of the picture (`.extract({ left, top, width, height })`).
    pub fn extract(&self, left: usize, top: usize, width: usize, height: usize) -> Result<Image> {
        let region = self.region(left, top, width, height)?;
        let c = self.channels;
        let mut data = Vec::with_capacity(width * height * c);
        for y in region.top..region.top + height {
            let start = (y * self.width + left) * c;
            data.extend_from_slice(&self.data[start..start + width * c]);
        }
        Ok(Image { width, height, channels: c, data })
    }

    /// The picture with a margin of `colour` around it (`.extend({ top, bottom, left,
    /// right, background })`). The colour is RGBA; a picture without an alpha channel
    /// takes its RGB, a grey one its first value.
    pub fn extend(&self, top: usize, bottom: usize, left: usize, right: usize, colour: [u8; 4]) -> Image {
        let c = self.channels;
        let (width, height) = (self.width + left + right, self.height + top + bottom);
        let mut data = colour[..c].repeat(width * height);
        for y in 0..self.height {
            let to = ((y + top) * width + left) * c;
            data[to..to + self.width * c].copy_from_slice(&self.data[y * self.width * c..(y + 1) * self.width * c]);
        }
        Image { width, height, channels: c, data }
    }

    /// The box of everything that differs from the picture's top left pixel by more than
    /// `threshold` in any channel, as (left, top, width, height): what `.trim({ threshold })`
    /// keeps. `None` when the whole picture is one colour.
    pub fn trim_box(&self, threshold: u8) -> Option<(usize, usize, usize, usize)> {
        let c = self.channels;
        let background = &self.data[..c];
        let (mut min_x, mut min_y, mut max_x, mut max_y) = (self.width, self.height, 0, 0);
        let mut any = false;
        for y in 0..self.height {
            let row = &self.data[y * self.width * c..(y + 1) * self.width * c];
            let differs = |pixel: &[u8]| pixel.iter().zip(background).any(|(&a, &b)| a.abs_diff(b) > threshold);
            let Some(first) = row.chunks_exact(c).position(differs) else { continue };
            let last = row.chunks_exact(c).rposition(differs).unwrap_or(first);
            any = true;
            min_x = min_x.min(first);
            max_x = max_x.max(last);
            min_y = min_y.min(y);
            max_y = y;
        }
        any.then(|| (min_x, min_y, max_x - min_x + 1, max_y - min_y + 1))
    }

    /// Lay `over` on this picture with its top left corner at (`left`, `top`), blending by
    /// its alpha (`.composite([{ input, left, top }])`). What falls outside is cut off.
    /// Both pictures are RGB or RGBA.
    pub fn composite(&mut self, over: &Image, left: isize, top: isize) -> Result<()> {
        if self.channels < 3 || over.channels < 3 {
            return Err(Error::new("Only RGB and RGBA pictures are laid over each other"));
        }
        let (c, oc) = (self.channels, over.channels);
        for oy in 0..over.height {
            let Some(y) = top.checked_add_unsigned(oy).and_then(|y| usize::try_from(y).ok()).filter(|&y| y < self.height) else { continue };
            for ox in 0..over.width {
                let Some(x) = left.checked_add_unsigned(ox).and_then(|x| usize::try_from(x).ok()).filter(|&x| x < self.width) else { continue };
                let source = &over.data[(oy * over.width + ox) * oc..][..oc];
                let target = &mut self.data[(y * self.width + x) * c..][..c];
                let alpha = if oc == 4 { u32::from(source[3]) } else { 255 };
                let under = if c == 4 { u32::from(target[3]) } else { 255 };
                // Source over destination, alpha not multiplied in, on a scale of 255 * 255
                let rest = under * (255 - alpha);
                let total = alpha * 255 + rest;
                if total == 0 {
                    target.fill(0);
                    continue;
                }
                for i in 0..3 {
                    target[i] = ((u32::from(source[i]) * alpha * 255 + u32::from(target[i]) * rest + total / 2) / total) as u8;
                }
                if c == 4 {
                    target[3] = ((total + 127) / 255) as u8;
                }
            }
        }
        Ok(())
    }

    /// The picture blurred with a Gaussian of the given `sigma`, in pixels
    /// (`.blur(sigma)`). The Gaussian is libvips's: cut off where it falls under a fifth of
    /// its height, in whole numbers of twentieths, so it blurs less than a true Gaussian of
    /// that sigma (at sigma 1 it is three pixels wide). Colours are weighted by alpha, so
    /// nothing leaks out of transparent pixels.
    pub fn blur(&self, sigma: f32) -> Image {
        if sigma.is_nan() || sigma <= 0.0 {
            return self.clone();
        }
        let taps = gaussian(f64::from(sigma));
        let scale: u32 = taps.iter().sum();
        let size = (self.width, self.height, self.channels);
        let data = if self.channels == 4 {
            // Colour times alpha, in floating point, as libvips blurs a picture with alpha
            let mut plane: Vec<f32> = self.data.iter().map(|&v| f32::from(v)).collect();
            plane.as_chunks_mut::<4>().0.iter_mut().for_each(|p| (0..3).for_each(|i| p[i] *= p[3] / 255.0));
            let weights: Vec<f32> = taps.iter().map(|&tap| tap as f32).collect();
            for along_x in [true, false] {
                plane = blur_pass(&plane, size, along_x, &weights, |weight, value| weight * value, |sum| sum / scale as f32);
            }
            plane.as_chunks_mut::<4>().0.iter_mut().for_each(|p| (0..3).for_each(|i| p[i] = if p[3] > 0.0 { p[i] * 255.0 / p[3] } else { 0.0 }));
            plane.iter().map(|&v| v.clamp(0.0, 255.0) as u8).collect()
        } else {
            // Whole numbers, rounded after each direction
            let mut plane = self.data.clone();
            for along_x in [true, false] {
                plane = blur_pass(&plane, size, along_x, &taps, |weight, value| weight * u32::from(value), |sum| ((sum + scale / 2) / scale) as u8);
            }
            plane
        };
        Image { width: self.width, height: self.height, channels: self.channels, data }
    }

    /// Black and white: 255 where a colour channel is at least `level`, 0 elsewhere,
    /// channel by channel (`.threshold(level, { greyscale: false })`; on a grey picture,
    /// plain `.threshold(level)`). Alpha is left as it is.
    pub fn threshold(&self, level: u8) -> Image {
        let mut out = self.clone();
        let colours = if self.channels == 4 { 3 } else { self.channels };
        for pixel in out.data.chunks_exact_mut(self.channels) {
            for value in &mut pixel[..colours] {
                *value = if *value >= level { 255 } else { 0 };
            }
        }
        out
    }
}

/// The weights of libvips's Gaussian blur (its gaussmat with the settings sharp gives it:
/// a least amplitude of 0.2, whole numbers): the bell is cut off before the first pixel
/// where it is under a fifth of its height, and each weight is a whole number of twentieths.
fn gaussian(sigma: f64) -> Vec<u32> {
    let bell = |x: usize| (-((x * x) as f64) / (2.0 * sigma * sigma)).exp();
    let furthest = (8.0 * sigma).clamp(0.0, 5000.0) as usize;
    let reach = (0..furthest).find(|&x| bell(x) < 0.2).unwrap_or(furthest).saturating_sub(1);
    (0..=2 * reach).map(|at| (20.0 * bell(at.abs_diff(reach))).round_ties_even() as u32).collect()
}

/// One direction of a blur: every value becomes the weighted sum of the values around it
/// in its row (`along_x`) or its column. Beyond the edge the edge pixel repeats.
fn blur_pass<T: Copy, W: Copy + Default + std::ops::AddAssign>(
    source: &[T],
    (width, height, channels): (usize, usize, usize),
    along_x: bool,
    weights: &[W],
    weigh: impl Fn(W, T) -> W,
    settle: impl Fn(W) -> T,
) -> Vec<T> {
    let reach = weights.len() / 2;
    let (length, lines) = if along_x { (width, height) } else { (height, width) };
    let index = |line: usize, at: usize| if along_x { (line * width + at) * channels } else { (at * width + line) * channels };
    let mut out = source.to_vec();
    for line in 0..lines {
        for at in 0..length {
            for channel in 0..channels {
                let mut sum = W::default();
                for (k, &weight) in weights.iter().enumerate() {
                    let from = (at + k).saturating_sub(reach).min(length - 1);
                    sum += weigh(weight, source[index(line, from) + channel]);
                }
                out[index(line, at) + channel] = settle(sum);
            }
        }
    }
    out
}

/// Tables for [`Image::greyscale`], built as libvips builds them (calcul_tables in its
/// LabQ2sRGB.c): the linear light of each of the 256 levels, and the level each of 256
/// steps of linear light encodes to. The last entry is repeated: the interpolation reads
/// one past the step it is at.
struct Grey {
    linear: [f32; 256],
    encoded: [i32; 257],
}

static GREY: LazyLock<Grey> = LazyLock::new(|| {
    let mut grey = Grey { linear: [0.0; 256], encoded: [0; 257] };
    for i in 0..256 {
        let f = f64::from(i as f32 / 255.0);
        grey.linear[i] = if f <= 0.04045 { f / 12.92 } else { ((f + 0.055) / (1.0 + 0.055)).powf(2.4) } as f32;
        let v = if f <= 0.003_130_8 { 12.92 * f } else { (1.0 + 0.055) * f.powf(1.0 / 2.4) - 0.055 } as f32;
        grey.encoded[i] = (f64::from(255.0 * v) + 0.5) as i32;
    }
    grey.encoded[256] = grey.encoded[255];
    grey
});
