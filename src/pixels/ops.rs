//! What is done to pixels between decoding and encoding: channels, boxes, colours.

use std::sync::LazyLock;

use super::Image;
use crate::errors::{Error, Result};

impl Image {
    /// The picture with an alpha channel; one that had none is opaque (`.ensureAlpha()`).
    /// A picture that has one is handed back as it came.
    pub fn into_rgba(self) -> Image {
        let pixels = self.width * self.height;
        let data = match self.channels {
            4 => return self,
            3 => {
                let mut data = vec![0u8; pixels * 4];
                for (src, dst) in self.data.as_chunks::<3>().0.iter().zip(data.as_chunks_mut::<4>().0) {
                    *dst = [src[0], src[1], src[2], 255];
                }
                data
            }
            _ => {
                let mut data = vec![0u8; pixels * 4];
                for (&v, dst) in self.data.iter().zip(data.as_chunks_mut::<4>().0) {
                    *dst = [v, v, v, 255];
                }
                data
            }
        };
        Image { width: self.width, height: self.height, channels: 4, data }
    }

    /// The picture without its alpha channel, the colours as they are (`.removeAlpha()`);
    /// grey becomes RGB. To blend with a background instead, see [`Image::flatten`].
    pub fn into_rgb(self) -> Image {
        let pixels = self.width * self.height;
        let data = match self.channels {
            3 => return self,
            4 => {
                let mut data = vec![0u8; pixels * 3];
                for (src, dst) in self.data.as_chunks::<4>().0.iter().zip(data.as_chunks_mut::<3>().0) {
                    *dst = [src[0], src[1], src[2]];
                }
                data
            }
            _ => {
                let mut data = vec![0u8; pixels * 3];
                for (&v, dst) in self.data.iter().zip(data.as_chunks_mut::<3>().0) {
                    *dst = [v, v, v];
                }
                data
            }
        };
        Image { width: self.width, height: self.height, channels: 3, data }
    }

    /// One channel of the picture, a byte per pixel (`.extractChannel(index)`).
    pub fn channel(&self, index: usize) -> Result<Vec<u8>> {
        if index >= self.channels {
            return Err(Error::new(format!("A picture with {} channels has no channel {index}", self.channels)));
        }
        let data = match self.channels {
            1 => self.data.clone(),
            3 => self.data.as_chunks::<3>().0.iter().map(|p| p[index]).collect(),
            4 => self.data.as_chunks::<4>().0.iter().map(|p| p[index]).collect(),
            _ => self.data.iter().skip(index).step_by(self.channels).copied().collect(),
        };
        Ok(data)
    }

    /// The alpha of every pixel, a byte each; 255 throughout for a picture without an
    /// alpha channel (`.ensureAlpha().extractChannel(3)`).
    pub fn alpha(&self) -> Vec<u8> {
        if self.channels == 4 { self.data.as_chunks::<4>().0.iter().map(|p| p[3]).collect() } else { vec![255; self.pixels()] }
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
        let blend = |colour: u8, alpha: u32, back: u32| ((u32::from(colour) * alpha + back * (255 - alpha)) / 255) as u8;
        let (br, bg, bb) = (u32::from(background[0]), u32::from(background[1]), u32::from(background[2]));
        let mut data = vec![0u8; self.width * self.height * 3];
        for (p, dst) in self.data.as_chunks::<4>().0.iter().zip(data.as_chunks_mut::<3>().0) {
            let alpha = u32::from(p[3]);
            *dst = match alpha {
                255 => [p[0], p[1], p[2]],
                0 => background,
                _ => [blend(p[0], alpha, br), blend(p[1], alpha, bg), blend(p[2], alpha, bb)],
            };
        }
        Image { width: self.width, height: self.height, channels: 3, data }
    }

    /// The picture in grey, one channel (`.greyscale()`): the luminance of each pixel in
    /// linear light, by libvips's own arithmetic (its tables, its single precision, its
    /// interpolation), so the grey levels are sharp's. Alpha is dropped: flatten first.
    pub fn greyscale(self) -> Image {
        if self.channels == 1 {
            return self;
        }
        let Grey { linear_r, linear_g, linear_b, enc_f32, enc_diff } = &*GREY;
        let grey = |r: u8, g: u8, b: u8| -> u8 {
            let y = ((linear_r[usize::from(r)] + linear_g[usize::from(g)] + linear_b[usize::from(b)]) as f32 * 255.0).clamp(0.0, 255.0);
            let at = (y as usize).min(255);
            let level = enc_f32[at] + enc_diff[at] * (y - at as f32);
            (f64::from(level) + 0.5) as u8
        };
        let data: Vec<u8> = match self.channels {
            3 => self.data.as_chunks::<3>().0.iter().map(|p| grey(p[0], p[1], p[2])).collect(),
            4 => self.data.as_chunks::<4>().0.iter().map(|p| grey(p[0], p[1], p[2])).collect(),
            _ => self.data.chunks_exact(self.channels).map(|p| grey(p[0], p[1], p[2])).collect(),
        };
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
        let width = self.width.checked_add(left).and_then(|w| w.checked_add(right)).expect("extended width overflows");
        let height = self.height.checked_add(top).and_then(|h| h.checked_add(bottom)).expect("extended height overflows");
        let len = width.checked_mul(height).and_then(|n| n.checked_mul(c)).expect("extended buffer overflows");
        let mut data = vec![0u8; len];
        let fill = &colour[..c];
        let is_zero = fill.iter().all(|&b| b == 0);
        let row_bytes = width * c;
        let src_row_bytes = self.width * c;
        let left_bytes = left * c;
        let right_bytes = right * c;
        if !is_zero {
            let fill_span = |span: &mut [u8]| {
                for px in span.chunks_exact_mut(c) {
                    px.copy_from_slice(fill);
                }
            };
            // Top & bottom border bands
            fill_span(&mut data[..top * row_bytes]);
            fill_span(&mut data[(top + self.height) * row_bytes..]);
            for y in 0..self.height {
                let dst_row = &mut data[(y + top) * row_bytes..(y + top + 1) * row_bytes];
                fill_span(&mut dst_row[..left_bytes]);
                dst_row[left_bytes..left_bytes + src_row_bytes].copy_from_slice(&self.data[y * src_row_bytes..(y + 1) * src_row_bytes]);
                fill_span(&mut dst_row[row_bytes - right_bytes..]);
            }
        } else {
            for y in 0..self.height {
                let to = (y + top) * row_bytes + left_bytes;
                data[to..to + src_row_bytes].copy_from_slice(&self.data[y * src_row_bytes..(y + 1) * src_row_bytes]);
            }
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
        let ox_start = if left < 0 { left.unsigned_abs() } else { 0 };
        let oy_start = if top < 0 { top.unsigned_abs() } else { 0 };
        let dx_start = if left > 0 { left as usize } else { 0 };
        let dy_start = if top > 0 { top as usize } else { 0 };
        let copy_w = over.width.saturating_sub(ox_start).min(self.width.saturating_sub(dx_start));
        let copy_h = over.height.saturating_sub(oy_start).min(self.height.saturating_sub(dy_start));
        if copy_w == 0 || copy_h == 0 {
            return Ok(());
        }
        for row in 0..copy_h {
            let src_off = ((oy_start + row) * over.width + ox_start) * oc;
            let dst_off = ((dy_start + row) * self.width + dx_start) * c;
            let src_row = &over.data[src_off..src_off + copy_w * oc];
            let dst_row = &mut self.data[dst_off..dst_off + copy_w * c];
            for (source, target) in src_row.chunks_exact(oc).zip(dst_row.chunks_exact_mut(c)) {
                let alpha = if oc == 4 { u32::from(source[3]) } else { 255 };
                if alpha == 0 {
                    if c == 4 && target[3] == 0 {
                        target.fill(0);
                    }
                    continue;
                }
                if alpha == 255 {
                    target[0] = source[0];
                    target[1] = source[1];
                    target[2] = source[2];
                    if c == 4 {
                        target[3] = 255;
                    }
                    continue;
                }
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
fn blur_pass<T: Copy + Default, W: Copy + Default + std::ops::AddAssign>(
    source: &[T],
    (width, height, channels): (usize, usize, usize),
    along_x: bool,
    weights: &[W],
    weigh: impl Fn(W, T) -> W,
    settle: impl Fn(W) -> T,
) -> Vec<T> {
    let reach = weights.len() / 2;
    let mut out = vec![T::default(); source.len()];
    let row_len = width * channels;
    if along_x {
        for (src_row, dst_row) in source.chunks_exact(row_len).zip(out.chunks_exact_mut(row_len)) {
            for x in 0..width {
                let dst_px = &mut dst_row[x * channels..(x + 1) * channels];
                if x >= reach && x + reach < width {
                    let base = (x - reach) * channels;
                    for (channel, slot) in dst_px.iter_mut().enumerate() {
                        let mut sum = W::default();
                        for (k, &weight) in weights.iter().enumerate() {
                            sum += weigh(weight, src_row[base + k * channels + channel]);
                        }
                        *slot = settle(sum);
                    }
                } else {
                    for (channel, slot) in dst_px.iter_mut().enumerate() {
                        let mut sum = W::default();
                        for (k, &weight) in weights.iter().enumerate() {
                            let from = (x + k).saturating_sub(reach).min(width - 1);
                            sum += weigh(weight, src_row[from * channels + channel]);
                        }
                        *slot = settle(sum);
                    }
                }
            }
        }
    } else {
        // Row-major vertical pass for sequential cache-friendly writes & reads
        let mut sums = vec![W::default(); row_len];
        for y in 0..height {
            sums.fill(W::default());
            for (k, &weight) in weights.iter().enumerate() {
                let from_y = (y + k).saturating_sub(reach).min(height - 1);
                let src_row = &source[from_y * row_len..(from_y + 1) * row_len];
                for (sum, &val) in sums.iter_mut().zip(src_row) {
                    *sum += weigh(weight, val);
                }
            }
            let dst_row = &mut out[y * row_len..(y + 1) * row_len];
            for (slot, &sum) in dst_row.iter_mut().zip(&sums) {
                *slot = settle(sum);
            }
        }
    }
    out
}

/// Tables for [`Image::greyscale`], built as libvips builds them (calcul_tables in its
/// LabQ2sRGB.c): the linear light of each of the 256 levels (pre-scaled by CIE weights),
/// and the level each of 256 steps of linear light encodes to.
struct Grey {
    linear_r: [f64; 256],
    linear_g: [f64; 256],
    linear_b: [f64; 256],
    enc_f32: [f32; 256],
    enc_diff: [f32; 256],
}

static GREY: LazyLock<Grey> = LazyLock::new(|| {
    let mut linear = [0.0f32; 256];
    let mut encoded = [0i32; 257];
    for i in 0..256 {
        let f = f64::from(i as f32 / 255.0);
        linear[i] = if f <= 0.04045 { f / 12.92 } else { ((f + 0.055) / (1.0 + 0.055)).powf(2.4) } as f32;
        let v = if f <= 0.003_130_8 { 12.92 * f } else { (1.0 + 0.055) * f.powf(1.0 / 2.4) - 0.055 } as f32;
        encoded[i] = (f64::from(255.0 * v) + 0.5) as i32;
    }
    encoded[256] = encoded[255];
    Grey {
        linear_r: std::array::from_fn(|i| 0.2126 * f64::from(linear[i])),
        linear_g: std::array::from_fn(|i| 0.7152 * f64::from(linear[i])),
        linear_b: std::array::from_fn(|i| 0.0722 * f64::from(linear[i])),
        enc_f32: std::array::from_fn(|i| encoded[i] as f32),
        enc_diff: std::array::from_fn(|i| (encoded[i + 1] - encoded[i]) as f32),
    }
});
