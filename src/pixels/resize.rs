//! Resizing.
//!
//! sharp's default kernel is lanczos3, and so is this one. As with libvips, the kernel is
//! for making a picture smaller: a direction in which the picture grows is interpolated
//! (bicubic for the cubic and Lanczos kernels), which rings less.
//!
//! A picture with transparency is resampled with its colours multiplied by alpha, as
//! libvips does: otherwise the colour hidden under transparent pixels leaks into the edge
//! and draws a dark or light halo. libvips does that in floating point; here it is done in
//! 16 bits (colour times alpha is exact in 16 bits, so nothing is lost before resampling),
//! with SIMD.
//!
//! One thing is not libvips's: it enlarges half a pixel of the result off centre (pixel
//! `x` of the result shows the picture at `x / scale`, not at `(x + 0.5) / scale - 0.5`),
//! so an enlarged mask sits half a pixel to the right of and below its photo. Here every
//! resize keeps the centres of the two pictures on each other.

use std::cell::RefCell;

use fast_image_resize as fir;
use fir::images::{TypedImage, TypedImageRef};
use fir::pixels::{U8, U8x3, U8x4, U16x4};
use fir::{FilterType, ResizeAlg, ResizeOptions, Resizer};

use super::Image;
use crate::errors::{Error, Result};

thread_local! {
    /// Reused per-thread resizer so its internal horizontal scratch buffers are not
    /// allocated and freed on every resize call.
    static RESIZER: RefCell<Resizer> = RefCell::new(Resizer::new());
}

const RESIZER_RESET_PIXELS: usize = 2048 * 2048;

fn with_resizer<T>(src_pixels: usize, work: impl FnOnce(&mut Resizer) -> T) -> T {
    RESIZER.with_borrow_mut(|resizer| {
        let out = work(resizer);
        if src_pixels > RESIZER_RESET_PIXELS {
            resizer.reset_internal_buffers();
        }
        out
    })
}

/// A premultiplied 16-bit RGBA image, reusable across multiple target sizes (e.g. small + large).
pub(crate) struct Premultiplied {
    width: usize,
    height: usize,
    pixels: Vec<U16x4>,
}

impl Premultiplied {
    /// Resize this premultiplied RGBA image into a straight 8-bit RGBA [`Image`].
    pub(crate) fn resize(&self, width: usize, height: usize, kernel: Kernel) -> Result<Image> {
        if width == 0 || height == 0 {
            return Err(Error::new("A picture cannot be resized to nothing"));
        }
        let failed = |err: &dyn std::fmt::Display| Error::new(format!("The picture cannot be resized: {err}"));
        let dimension = |v: usize| u32::try_from(v).map_err(|err| failed(&err));
        let (src_w, src_h, dst_w, dst_h) = (dimension(self.width)?, dimension(self.height)?, dimension(width)?, dimension(height)?);
        let len = width.checked_mul(height).and_then(|n| n.checked_mul(4)).ok_or_else(|| failed(&"size overflows"))?;
        let mut data = vec![0u8; len];
        let (across, down) = (kernel.along(width > self.width), kernel.along(height > self.height));
        let dst = with_resizer(self.width.saturating_mul(self.height), |resizer| -> Result<TypedImage<U16x4>> {
            let src = TypedImageRef::<U16x4>::new(src_w, src_h, &self.pixels).map_err(|err| failed(&err))?;
            if width == self.width || across == down {
                let options = ResizeOptions::new().resize_alg(down.algorithm()).use_alpha(false);
                let mut dst = TypedImage::<U16x4>::new(dst_w, dst_h);
                resizer.resize_typed(&src, &mut dst, &options).map_err(|err| failed(&err))?;
                Ok(dst)
            } else if height == self.height {
                let options = ResizeOptions::new().resize_alg(across.algorithm()).use_alpha(false);
                let mut dst = TypedImage::<U16x4>::new(dst_w, dst_h);
                resizer.resize_typed(&src, &mut dst, &options).map_err(|err| failed(&err))?;
                Ok(dst)
            } else {
                let opt_x = ResizeOptions::new().resize_alg(across.algorithm()).use_alpha(false);
                let mut mid = TypedImage::<U16x4>::new(dst_w, src_h);
                resizer.resize_typed(&src, &mut mid, &opt_x).map_err(|err| failed(&err))?;
                let opt_y = ResizeOptions::new().resize_alg(down.algorithm()).use_alpha(false);
                let mut dst = TypedImage::<U16x4>::new(dst_w, dst_h);
                resizer.resize_typed(&mid, &mut dst, &opt_y).map_err(|err| failed(&err))?;
                Ok(dst)
            }
        })?;
        for (out, pixel) in data.as_chunks_mut::<4>().0.iter_mut().zip(dst.pixels()) {
            *out = straight(pixel.0);
        }
        Ok(Image { width, height, channels: 4, data })
    }
}

/// How pixels are interpolated; the names are sharp's.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Kernel {
    /// The nearest pixel: no colour that is not in the picture
    Nearest,
    /// Linear interpolation (a triangle)
    Linear,
    /// Catmull-Rom cubic
    Cubic,
    /// Mitchell-Netravali cubic
    Mitchell,
    /// sharp's default
    #[default]
    Lanczos3,
}

impl Kernel {
    /// The kernel for one direction: libvips enlarges with an interpolator, bicubic for
    /// every kernel that is not nearest or linear.
    fn along(self, enlarging: bool) -> Kernel {
        match self {
            Kernel::Mitchell | Kernel::Lanczos3 if enlarging => Kernel::Cubic,
            kernel => kernel,
        }
    }

    fn algorithm(self) -> ResizeAlg {
        match self {
            Kernel::Nearest => ResizeAlg::Nearest,
            Kernel::Linear => ResizeAlg::Convolution(FilterType::Bilinear),
            Kernel::Cubic => ResizeAlg::Convolution(FilterType::CatmullRom),
            Kernel::Mitchell => ResizeAlg::Convolution(FilterType::Mitchell),
            Kernel::Lanczos3 => ResizeAlg::Convolution(FilterType::Lanczos3),
        }
    }
}

/// The size a picture of `width` x `height` gets when it is made to fit inside
/// `max_width` x `max_height`, keeping its proportions (sharp's `fit: 'inside'`); with
/// `without_enlargement` a picture that already fits keeps its size. The arithmetic is
/// sharp's, so the sizes are the same to the pixel.
pub fn fit_inside(width: usize, height: usize, max_width: usize, max_height: usize, without_enlargement: bool) -> (usize, usize) {
    let (w, h) = (width as f64, height as f64);
    let mut shrink = (w / max_width as f64).max(h / max_height as f64);
    if without_enlargement {
        shrink = shrink.max(1.0);
    }
    // Never so much that a side would vanish
    let side = |length: f64| ((length / shrink.min(length) + 0.5).floor() as usize).max(1);
    (side(w), side(h))
}

/// A part of a picture, in its pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Region {
    pub left: usize,
    pub top: usize,
    pub width: usize,
    pub height: usize,
}

impl Image {
    /// The picture at exactly `width` x `height`, whatever that does to its proportions
    /// (`.resize(width, height, { fit: 'fill' })`).
    pub fn resize(&self, width: usize, height: usize, kernel: Kernel) -> Result<Image> {
        if width == 0 || height == 0 {
            return Err(Error::new("A picture cannot be resized to nothing"));
        }
        if (width, height) == (self.width, self.height) {
            return Ok(self.clone());
        }
        let (across, down) = (kernel.along(width > self.width), kernel.along(height > self.height));
        if width == self.width || across == down {
            return self.resample(width, height, down);
        }
        if height == self.height {
            return self.resample(width, height, across);
        }
        // Smaller one way and larger the other: each direction with its own kernel
        self.resample(width, self.height, across)?.resample(width, height, down)
    }

    /// The picture made to fit inside `max_width` x `max_height`
    /// (`.resize(w, h, { fit: 'inside', withoutEnlargement })`). A picture that keeps its
    /// size is handed back as it came, not copied.
    pub fn resize_inside(self, max_width: usize, max_height: usize, without_enlargement: bool, kernel: Kernel) -> Result<Image> {
        let (width, height) = fit_inside(self.width, self.height, max_width, max_height, without_enlargement);
        if (width, height) == (self.width, self.height) {
            return Ok(self);
        }
        self.resize(width, height, kernel)
    }

    /// A box of the picture at `width` x `height` (`.extract(box).resize(width, height,
    /// { fit: 'fill' })`). Nothing outside the box takes part: its edge is the picture's edge.
    pub fn resize_from(&self, left: usize, top: usize, box_width: usize, box_height: usize, width: usize, height: usize, kernel: Kernel) -> Result<Image> {
        self.extract(left, top, box_width, box_height)?.resize(width, height, kernel)
    }

    pub(super) fn region(&self, left: usize, top: usize, width: usize, height: usize) -> Result<Region> {
        let fits = |start: usize, length: usize, side: usize| length > 0 && start.checked_add(length).is_some_and(|end| end <= side);
        if !fits(left, width, self.width) || !fits(top, height, self.height) {
            return Err(Error::new(format!("A box of {width}x{height} at {left},{top} is not inside a picture of {}x{}", self.width, self.height)));
        }
        Ok(Region { left, top, width, height })
    }

    /// Premultiply a translucent RGBA image once so multiple sizes can resample from it.
    /// Returns `None` when the picture is opaque or has fewer than 4 channels.
    pub(crate) fn premultiply(&self) -> Option<Premultiplied> {
        if self.channels != 4 || self.is_opaque() {
            return None;
        }
        Some(Premultiplied { width: self.width, height: self.height, pixels: self.premultiplied() })
    }

    fn resample(&self, width: usize, height: usize, kernel: Kernel) -> Result<Image> {
        let failed = |err: &dyn std::fmt::Display| Error::new(format!("The picture cannot be resized: {err}"));
        let dimension = |v: usize| u32::try_from(v).map_err(|err| failed(&err));
        let (src_w, src_h, dst_w, dst_h) = (dimension(self.width)?, dimension(self.height)?, dimension(width)?, dimension(height)?);
        let options = ResizeOptions::new().resize_alg(kernel.algorithm()).use_alpha(false);
        let len = width.checked_mul(height).and_then(|n| n.checked_mul(self.channels)).ok_or_else(|| failed(&"size overflows"))?;
        let mut data = vec![0u8; len];
        with_resizer(self.width.saturating_mul(self.height), |resizer| -> Result<()> {
            macro_rules! plain {
                ($pixel:ty) => {{
                    let src = TypedImageRef::<$pixel>::from_buffer(src_w, src_h, &self.data).map_err(|err| failed(&err))?;
                    let mut dst = TypedImage::<$pixel>::from_buffer(dst_w, dst_h, &mut data).map_err(|err| failed(&err))?;
                    resizer.resize_typed(&src, &mut dst, &options).map_err(|err| failed(&err))?;
                }};
            }
            match self.channels {
                1 => plain!(U8),
                3 => plain!(U8x3),
                // Nothing transparent, or nothing blended: no colour can leak
                _ if kernel == Kernel::Nearest || self.is_opaque() => plain!(U8x4),
                _ => {
                    let src = self.premultiplied();
                    let src = TypedImageRef::<U16x4>::new(src_w, src_h, &src).map_err(|err| failed(&err))?;
                    let mut dst = TypedImage::<U16x4>::new(dst_w, dst_h);
                    resizer.resize_typed(&src, &mut dst, &options).map_err(|err| failed(&err))?;
                    for (out, pixel) in data.as_chunks_mut::<4>().0.iter_mut().zip(dst.pixels()) {
                        *out = straight(pixel.0);
                    }
                }
            }
            Ok(())
        })?;
        Ok(Image { width, height, channels: self.channels, data })
    }

    /// The pixels with colour times alpha in 16 bits: both are on a scale of 0 to
    /// 255 * 255, so the products are exact.
    fn premultiplied(&self) -> Vec<U16x4> {
        self.data
            .as_chunks::<4>()
            .0
            .iter()
            .map(|pixel| {
                let alpha = u16::from(pixel[3]);
                U16x4::new([u16::from(pixel[0]) * alpha, u16::from(pixel[1]) * alpha, u16::from(pixel[2]) * alpha, alpha * 255])
            })
            .collect()
    }
}

/// From colour times alpha (both on a scale of 0 to 255 * 255) back to plain RGBA.
/// A pixel that comes out transparent has no colour, as with libvips.
#[inline]
fn straight([r, g, b, a]: [u16; 4]) -> [u8; 4] {
    const FULL: u32 = 255 * 255;
    let a = u32::from(a);
    if a == FULL {
        // Exact fast path for fully opaque pixels (avoids 3 runtime divisions)
        let c = |v: u16| ((u32::from(v) + 127) / 255).min(255) as u8;
        return [c(r), c(g), c(b), 255];
    }
    let alpha = (a.min(FULL) + 127) / 255;
    if alpha == 0 {
        return [0, 0, 0, 0];
    }
    let colour = |v: u16| ((u32::from(v) * 255 + a / 2) / a).min(255) as u8;
    [colour(r), colour(g), colour(b), alpha as u8]
}
