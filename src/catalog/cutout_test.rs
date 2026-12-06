//! Tests of cutout against the TypeScript's answers (tools/golden/cutout.cjs). The
//! TypeScript had no Jest file for this module: its functions were exercised through the
//! service's and the pinning's tests.

use serde::Deserialize;
use sha2::{Digest, Sha256};

use super::*;
use crate::pixels::{decode, decode_rgba, metadata, psnr, ssim};

fn golden(name: &str) -> Vec<u8> {
    let path = format!("{}/tests/golden/{name}", env!("CARGO_MANIFEST_DIR"));
    std::fs::read(&path).unwrap_or_else(|err| panic!("{path}: {err}"))
}

#[test]
fn names_the_stored_sizes_and_their_widths() {
    assert_eq!(ImageSize::ALL.map(ImageSize::name), ["small", "large", "xl"]);
    assert_eq!(ImageSize::ALL.map(ImageSize::width), [240, 720, 1440]);
    assert_eq!((IMAGE_SIZES.small, IMAGE_SIZES.large, IMAGE_SIZES.xl), (240, 720, 1440));
    assert_eq!(ImageSize::named("xl"), Some(ImageSize::Xl));
    assert_eq!(ImageSize::named("large"), Some(ImageSize::Large));
    assert_eq!(ImageSize::named("small"), Some(ImageSize::Small));
    assert_eq!(ImageSize::named("XL"), None);
    assert_eq!(ImageSize::named(""), None);
    let sizes = Sizes { small: 'a', large: 'b', xl: 'c' };
    assert_eq!(sizes.iter().map(|(size, &value)| (size.name(), value)).collect::<Vec<_>>(), [("small", 'a'), ("large", 'b'), ("xl", 'c')]);
    assert_eq!(sizes.map(|letter| letter.to_ascii_uppercase()), Sizes { small: 'A', large: 'B', xl: 'C' });
    assert_eq!(*sizes.get(ImageSize::Large), 'b');
}

#[test]
fn measures_the_proportions_of_every_golden_box_as_the_typescript_does() {
    #[derive(Deserialize)]
    struct Case {
        input: (Option<ImageBounds>, usize, usize),
        output: Option<f64>,
    }
    let cases: Vec<Case> = serde_json::from_str(include_str!("../../tests/golden/cutout/aspect.json")).expect("the golden file");
    assert!(cases.len() >= 600);
    for Case { input: (bounds, width, height), output } in &cases {
        assert_eq!(aspect_of(bounds.as_ref(), *width, *height), *output, "{bounds:?} in {width}x{height}");
    }
    assert_eq!(aspect_of(None, 100, 100), None);
    assert_eq!(aspect_of(Some(&ImageBounds { x: 0.25, y: 0.1, w: 0.5, h: 0.8 }), 200, 300), Some(0.417));
}

#[derive(Deserialize)]
struct Drawing {
    width: usize,
    height: usize,
    rects: Vec<(i64, i64, i64, i64, u8)>,
    #[serde(default)]
    short: usize,
}

impl Drawing {
    /// As tools/golden/cutout.cjs draws it: rectangles of an alpha on nothing.
    fn rgba(&self) -> Vec<u8> {
        let mut rgba = vec![0u8; (self.width * self.height * 4).saturating_sub(self.short)];
        for &(x0, y0, x1, y1, alpha) in &self.rects {
            for y in y0.max(0)..y1.min(self.height as i64) {
                for x in x0.max(0)..x1.min(self.width as i64) {
                    if let Some(value) = rgba.get_mut((y as usize * self.width + x as usize) * 4 + 3) {
                        *value = alpha;
                    }
                }
            }
        }
        rgba
    }
}

#[test]
fn finds_the_box_of_every_golden_drawing_as_the_typescript_does() {
    #[derive(Deserialize)]
    struct Case {
        input: Drawing,
        output: Option<ImageBounds>,
    }
    let cases: Vec<Case> = serde_json::from_str(include_str!("../../tests/golden/cutout/bounds.json")).expect("the golden file");
    assert!(cases.len() >= 500);
    let mut found = 0;
    for (at, Case { input, output }) in cases.iter().enumerate() {
        assert_eq!(opaque_bounds(&input.rgba(), input.width, input.height), *output, "case {at}: {}x{} {:?}", input.width, input.height, input.rects);
        found += usize::from(output.is_some());
    }
    assert!(found >= 200 && found < cases.len(), "{found}");
}

#[test]
fn finds_no_box_where_nothing_shows() {
    assert_eq!(opaque_bounds(&[], 0, 0), None);
    assert_eq!(opaque_bounds(&[], 10, 10), None);
    assert_eq!(opaque_bounds(&[9, 9, 9, 31], 1, 1), None);
    assert_eq!(opaque_bounds(&[9, 9, 9, 32], 1, 1), Some(ImageBounds { x: 0.0, y: 0.0, w: 1.0, h: 1.0 }));
    // Colour is not looked at: only the fourth byte of each pixel
    assert_eq!(opaque_bounds(&[255, 255, 255, 0, 255, 255, 255, 0], 2, 1), None);
}

/// PSNR and SSIM of two pictures as they show: on white, and by their transparency (the
/// colour under a transparent pixel is anything, and shows on nothing). The worse counts.
fn closeness(ours: &Image, theirs: &Image) -> (f64, f64) {
    let measure = |a: &Image, b: &Image| (psnr(&a.data, &b.data), ssim(&a.data, &b.data, a.width, a.height, a.channels));
    if ours.channels != 4 {
        return measure(ours, theirs);
    }
    let alpha = |image: &Image| Image::from_raw(image.width, image.height, 1, image.alpha()).expect("a picture");
    let (shown, mask) = (measure(&ours.clone().flatten([255, 255, 255]), &theirs.clone().flatten([255, 255, 255])), measure(&alpha(ours), &alpha(theirs)));
    (shown.0.min(mask.0), shown.1.min(mask.1))
}

#[derive(Deserialize)]
struct Stored {
    width: usize,
    height: usize,
    bytes: usize,
    sha256: String,
    resized: bool,
    file: Option<String>,
}

#[derive(Deserialize)]
struct EncodeCase {
    input: String,
    output: Sizes<Stored>,
}

// `Sizes` is read from a golden file only here
impl<'de, T: Deserialize<'de>> Deserialize<'de> for Sizes<T> {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        struct Named<T> {
            small: T,
            large: T,
            xl: T,
        }
        Named::deserialize(deserializer).map(|Named { small, large, xl }| Sizes { small, large, xl })
    }
}

/// A size that needs no resizing is the file sharp wrote (libwebp at the same settings on
/// the same pixels). One that is made smaller goes through another resampler than
/// libvips's: the same size, about the same bytes, and pixels a level or two from sharp's.
#[test]
fn stores_a_cut_out_in_the_sizes_and_the_files_the_typescript_stores() {
    let cases: Vec<EncodeCase> = serde_json::from_str(include_str!("../../tests/golden/cutout/encode.json")).expect("the golden file");
    assert_eq!(cases.len(), 5);
    let (mut same, mut close) = (0, 0);
    for EncodeCase { input, output } in &cases {
        let cutout = decode_rgba(&golden(input)).expect("a picture");
        let ours = encode(&cutout).unwrap_or_else(|err| panic!("{input}: {err}"));
        for (size, file) in ours.iter() {
            let theirs = output.get(size);
            let what = format!("{input} {}", size.name());
            let meta = metadata(file).expect("a head");
            assert_eq!((meta.width, meta.height, meta.has_alpha), (theirs.width, theirs.height, !cutout.is_opaque()), "{what}");
            assert!(meta.width <= size.width() as usize && meta.height <= size.width() as usize, "{what}");
            if !theirs.resized {
                assert_eq!((meta.width, meta.height), (cutout.width, cutout.height), "{what}");
                assert_eq!(file.len(), theirs.bytes, "{what}");
                assert_eq!(Sha256::digest(file).iter().map(|byte| format!("{byte:02x}")).collect::<String>(), theirs.sha256, "{what}");
                same += 1;
                continue;
            }
            let (ours, theirs_pixels) =
                (decode(file).expect("a picture"), decode(&golden(&format!("cutout/{}", theirs.file.as_ref().expect("sharp's file")))).expect("a picture"));
            assert_eq!(ours.channels, theirs_pixels.channels, "{what}");
            let (psnr, ssim) = closeness(&ours, &theirs_pixels);
            // 45 to 63 dB
            assert!(psnr >= 43.0 && ssim >= 0.993, "{what}: {psnr:.2} dB, SSIM {ssim:.5}");
            assert!(file.len() * 100 >= theirs.bytes * 85 && file.len() * 100 <= theirs.bytes * 115, "{what}: {} bytes, sharp {}", file.len(), theirs.bytes);
            close += 1;
        }
    }
    assert_eq!((same, close), (7, 8));
}

#[test]
fn stores_a_picture_without_transparency_and_a_grey_one_too() {
    let opaque = Image::filled(300, 200, &[200, 160, 40]).expect("a picture");
    let sizes = encode(&opaque).expect("encoded");
    let size = |file: &[u8]| metadata(file).map(|meta| (meta.width, meta.height, meta.has_alpha)).expect("a head");
    assert_eq!((size(&sizes.small), size(&sizes.large), size(&sizes.xl)), ((240, 160, false), (300, 200, false), (300, 200, false)));
    assert_eq!(sizes.large, sizes.xl);
    let grey = Image::filled(10, 500, &[128]).expect("a picture");
    assert_eq!(size(&encode(&grey).expect("encoded").small), (5, 240, false));
}
