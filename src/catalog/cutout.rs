//! A finished cut-out: the sizes it is stored in and what is measured of it. Shared by the
//! pipeline (service.rs) and by cut-outs put in by hand (pinned.rs), so both store the same.

use crate::catalog::catalog::ImageBounds;
use crate::errors::{Error, Result};
use crate::js;
use crate::pixels::{self, Image, Kernel};

/// A size a cut-out is stored in (the TypeScript's `'small' | 'large' | 'xl'`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ImageSize {
    Small,
    Large,
    Xl,
}

/// One value for each stored size (`Record<ImageSize, T>`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Sizes<T> {
    pub small: T,
    pub large: T,
    pub xl: T,
}

/// The side of the square each stored size fits in, in pixels.
pub const IMAGE_SIZES: Sizes<u32> = Sizes { small: 240, large: 720, xl: 1440 };

impl ImageSize {
    /// Every size, in the order they are made and stored (`Object.keys(IMAGE_SIZES)`).
    pub const ALL: [ImageSize; 3] = [ImageSize::Small, ImageSize::Large, ImageSize::Xl];

    /// The side of the square the size fits in (`IMAGE_SIZES[size]`).
    pub const fn width(self) -> u32 {
        *IMAGE_SIZES.get(self)
    }

    /// The size's name in URLs and answers.
    pub const fn name(self) -> &'static str {
        match self {
            ImageSize::Small => "small",
            ImageSize::Large => "large",
            ImageSize::Xl => "xl",
        }
    }

    /// The size of that name, if there is one.
    pub fn named(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|size| size.name() == name)
    }
}

impl<T> Sizes<T> {
    /// The value of one size.
    pub const fn get(&self, size: ImageSize) -> &T {
        match size {
            ImageSize::Small => &self.small,
            ImageSize::Large => &self.large,
            ImageSize::Xl => &self.xl,
        }
    }

    /// Each size with its value, smallest first (`Object.entries`).
    pub fn iter(&self) -> impl Iterator<Item = (ImageSize, &T)> {
        ImageSize::ALL.into_iter().map(|size| (size, self.get(size)))
    }

    /// The same sizes with each value changed.
    pub fn map<U>(self, mut change: impl FnMut(T) -> U) -> Sizes<U> {
        Sizes { small: change(self.small), large: change(self.large), xl: change(self.xl) }
    }
}

/// Width / height of the bottle's box in pixels, for an image of the given size.
pub fn aspect_of(bounds: Option<&ImageBounds>, width: usize, height: usize) -> Option<f64> {
    let bounds = bounds?;
    if bounds.w <= 0.0 || bounds.h <= 0.0 {
        return None;
    }
    Some(js::round((bounds.w * width as f64) / (bounds.h * height as f64) * 1000.0) / 1000.0)
}

/// Bounding box of pixels with alpha >= 32, as fractions of the image. Pixels the buffer
/// is too short for count as transparent.
pub fn opaque_bounds(rgba: &[u8], width: usize, height: usize) -> Option<ImageBounds> {
    const SHOWS: u8 = 32;
    let row_bytes = width.checked_mul(4)?;
    if width == 0 || height == 0 {
        return None;
    }
    let shows = |pixel: &[u8; 4]| pixel[3] >= SHOWS;
    let rows_avail = (rgba.len() / row_bytes).min(height);
    let has_tail = rows_avail < height && rgba.len() > rows_avail * row_bytes;
    let row_count = rows_avail + usize::from(has_tail);
    if row_count == 0 {
        return None;
    }
    let row_pixels = |y: usize| -> &[[u8; 4]] {
        let start = y * row_bytes;
        let end = (start + row_bytes).min(rgba.len());
        rgba[start..end].as_chunks::<4>().0
    };
    // Find top & bottom opaque rows first so horizontal scanning skips empty margins
    let min_y = (0..row_count).find(|&y| row_pixels(y).iter().any(shows))?;
    let max_y = (min_y..row_count).rev().find(|&y| row_pixels(y).iter().any(shows))?;
    let mut min_x = width;
    let mut max_x = 0usize;
    for y in min_y..=max_y {
        let pixels = row_pixels(y);
        if min_x > 0
            && let Some(first) = pixels[..min_x.min(pixels.len())].iter().position(shows)
        {
            min_x = first;
        }
        if max_x + 1 < pixels.len()
            && let Some(offset) = pixels[max_x + 1..].iter().rposition(shows)
        {
            max_x = max_x + 1 + offset;
        }
        if min_x == 0 && max_x + 1 >= width {
            break;
        }
    }
    // Single-column edge case: if max_x stayed 0, check if pixel 0 wasn't actually opaque (min_x > max_x)
    if min_x > max_x {
        max_x = min_x;
    }
    let r = |v: f64| js::round(v * 10000.0) / 10000.0;
    let (width, height) = (width as f64, height as f64);
    Some(ImageBounds {
        x: r(min_x as f64 / width),
        y: r(min_y as f64 / height),
        w: r((max_x - min_x + 1) as f64 / width),
        h: r((max_y - min_y + 1) as f64 / height),
    })
}

/// The stored sizes of a cut-out, as WebP. None is enlarged.
///
/// The three are made at the same time, each on its own thread: the largest takes as long
/// as the other two together. Pure computing; the service calls it through `rt::blocking`.
pub fn encode(cutout: &Image) -> Result<Sizes<Vec<u8>>> {
    let small_dim = pixels::fit_inside(cutout.width, cutout.height, IMAGE_SIZES.small as usize, IMAGE_SIZES.small as usize, true);
    let large_dim = pixels::fit_inside(cutout.width, cutout.height, IMAGE_SIZES.large as usize, IMAGE_SIZES.large as usize, true);
    let xl_dim = pixels::fit_inside(cutout.width, cutout.height, IMAGE_SIZES.xl as usize, IMAGE_SIZES.xl as usize, true);
    let resizes = [small_dim, large_dim, xl_dim].into_iter().filter(|&dim| dim != (cutout.width, cutout.height)).count();
    // Premultiply translucent RGBA once when 2+ target sizes need resampling
    let premul = if resizes >= 2 { cutout.premultiply() } else { None };
    let stored = |(width, height): (usize, usize)| -> Result<Vec<u8>> {
        if (width, height) == (cutout.width, cutout.height) {
            return pixels::encode_webp(cutout, 85, 95, 5);
        }
        let resized = match &premul {
            Some(premul) => premul.resize(width, height, Kernel::Lanczos3)?,
            None => cutout.resize(width, height, Kernel::Lanczos3)?,
        };
        pixels::encode_webp(&resized, 85, 95, 5)
    };
    let stored = &stored;
    std::thread::scope(|scope| {
        let small = scope.spawn(move || stored(small_dim));
        let large = scope.spawn(move || stored(large_dim));
        let xl = stored(xl_dim);
        let joined =
            |made: std::thread::ScopedJoinHandle<'_, Result<Vec<u8>>>| made.join().unwrap_or_else(|_| Err(Error::new("The cut-out could not be encoded")));
        Ok(Sizes { small: joined(small)?, large: joined(large)?, xl: xl? })
    })
}

#[cfg(test)]
#[path = "cutout_test.rs"]
mod tests;
