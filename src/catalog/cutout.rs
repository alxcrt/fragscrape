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
    // Across, down: the first and the last that show
    let mut found: Option<(usize, usize, usize, usize)> = None;
    if width > 0 {
        for (y, row) in rgba.chunks(width * 4).take(height).enumerate() {
            let shows = |pixel: &[u8; 4]| pixel[3] >= SHOWS;
            let pixels = row.as_chunks::<4>().0;
            let Some(first) = pixels.iter().position(shows) else { continue };
            let last = pixels.iter().rposition(shows).unwrap_or(first);
            found = Some(match found {
                None => (first, last, y, y),
                Some((min_x, max_x, min_y, _)) => (min_x.min(first), max_x.max(last), min_y, y),
            });
        }
    }
    let (min_x, max_x, min_y, max_y) = found?;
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
    let stored = |side: u32| -> Result<Vec<u8>> {
        let side = side as usize;
        let (width, height) = pixels::fit_inside(cutout.width, cutout.height, side, side, true);
        if (width, height) == (cutout.width, cutout.height) {
            return pixels::encode_webp(cutout, 85, 95, 5);
        }
        pixels::encode_webp(&cutout.resize(width, height, Kernel::Lanczos3)?, 85, 95, 5)
    };
    let stored = &stored;
    std::thread::scope(|scope| {
        let small = scope.spawn(move || stored(IMAGE_SIZES.small));
        let large = scope.spawn(move || stored(IMAGE_SIZES.large));
        let xl = stored(IMAGE_SIZES.xl);
        let joined =
            |made: std::thread::ScopedJoinHandle<'_, Result<Vec<u8>>>| made.join().unwrap_or_else(|_| Err(Error::new("The cut-out could not be encoded")));
        Ok(Sizes { small: joined(small)?, large: joined(large)?, xl: xl? })
    })
}

#[cfg(test)]
#[path = "cutout_test.rs"]
mod tests;
