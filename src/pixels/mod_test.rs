//! Tests of the pixel kit against sharp (tools/golden/pixels.cjs made the files and the
//! answers, with the oracle's sharp 0.34.5 / libvips 8.17.3).
//!
//! What is lossless, or goes through the same library as sharp's, is held to the bit: PNG,
//! GIF and WebP decoding, flatten, the channel operations, extract, extend, threshold, the
//! sizes of `fit: 'inside'`, and the bytes of an encoded WebP. What goes through another
//! decoder or resampler is held to how close it is to sharp's pixels, by PSNR and SSIM, with
//! bounds a real fault breaks: a wrong kernel, a grid shifted by half a pixel, a missing
//! colour conversion or alpha handling all fall 10 dB or more below them.

use serde::Deserialize;
use serde_json::Value;
use sha2::{Digest, Sha256};

use super::*;

/// A file of tests/golden/pixels (the pictures are too many to compile in one by one).
fn file(name: &str) -> Vec<u8> {
    let path = format!("{}/tests/golden/pixels/{name}", env!("CARGO_MANIFEST_DIR"));
    std::fs::read(&path).unwrap_or_else(|err| panic!("{path}: {err}"))
}

/// sharp's pixels, kept as lossless WebP (whose decoding is itself held to the bit below).
fn expected(name: &str) -> Image {
    decode(&file(name)).expect("sharp's pixels")
}

fn sha256(data: &[u8]) -> String {
    Sha256::digest(data).iter().map(|byte| format!("{byte:02x}")).collect()
}

/// Bytes from a seed (mulberry32), as tools/golden/pixels.cjs draws them.
fn noise(seed: u32, length: usize) -> Vec<u8> {
    let mut state = seed;
    (0..length)
        .map(|_| {
            state = state.wrapping_add(0x6d2b_79f5);
            let mut t = (state ^ (state >> 15)).wrapping_mul(1 | state);
            t = t.wrapping_add((t ^ (t >> 7)).wrapping_mul(61 | t)) ^ t;
            (t ^ (t >> 14)) as u8
        })
        .collect()
}

fn largest_difference(a: &[u8], b: &[u8]) -> u8 {
    assert_eq!(a.len(), b.len());
    a.iter().zip(b).map(|(&x, &y)| x.abs_diff(y)).max().unwrap_or(0)
}

/// PSNR and SSIM of two pictures as they show. The colour of a pixel that is all but
/// transparent is whatever the division by its alpha gives (sharp's 255 for an alpha of
/// 1 where the kit has the colour next to it), and it shows on nothing: pictures with
/// transparency are compared on white, on black and by their alpha, and the worst counts.
fn closeness(ours: &Image, theirs: &Image) -> (f64, f64) {
    let measure = |a: &Image, b: &Image| (psnr(&a.data, &b.data), ssim(&a.data, &b.data, a.width, a.height, a.channels));
    if ours.channels != 4 {
        return measure(ours, theirs);
    }
    let alpha = |image: &Image| Image::from_raw(image.width, image.height, 1, image.alpha()).expect("a picture");
    [
        measure(&ours.clone().flatten([255, 255, 255]), &theirs.clone().flatten([255, 255, 255])),
        measure(&ours.clone().flatten([0, 0, 0]), &theirs.clone().flatten([0, 0, 0])),
        measure(&alpha(ours), &alpha(theirs)),
    ]
    .into_iter()
    .fold((f64::INFINITY, 1.0), |worst: (f64, f64), (psnr, ssim)| (worst.0.min(psnr), worst.1.min(ssim)))
}

mod decoding {
    use super::*;

    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Decoded {
        width: usize,
        height: usize,
        format: String,
        has_alpha: bool,
        orientation: u8,
        channels: Option<usize>,
        sha256: Option<String>,
        expected: Option<String>,
        turned_width: Option<usize>,
        turned_height: Option<usize>,
        turned_sha256: Option<String>,
        turned_expected: Option<String>,
    }

    #[derive(Deserialize)]
    struct Case {
        input: String,
        output: Decoded,
    }

    fn cases() -> Vec<Case> {
        serde_json::from_str(include_str!("../../tests/golden/pixels/decode.json")).expect("the golden file")
    }

    #[test]
    fn reads_from_the_head_of_every_file_what_sharp_reads() {
        let cases = cases();
        assert!(cases.len() >= 36);
        for Case { input: name, output: theirs } in &cases {
            let meta = metadata(&file(&format!("files/{name}"))).unwrap_or_else(|err| panic!("{name}: {err}"));
            let format = match meta.format {
                Format::Jpeg => "jpeg",
                Format::Png => "png",
                Format::Webp => "webp",
                Format::Gif => "gif",
                Format::Avif => "avif",
            };
            assert_eq!(
                (meta.width, meta.height, format, meta.has_alpha, meta.orientation),
                (theirs.width, theirs.height, theirs.format.as_str(), theirs.has_alpha, theirs.orientation),
                "{name}"
            );
        }
    }

    #[test]
    fn decodes_png_gif_and_webp_to_the_very_pixels_sharp_decodes() {
        let mut same = 0;
        for Case { input: name, output: theirs } in &cases() {
            let Some(hash) = &theirs.sha256 else { continue };
            let image = decode(&file(&format!("files/{name}"))).unwrap_or_else(|err| panic!("{name}: {err}"));
            assert_eq!((image.width, image.height, Some(image.channels)), (theirs.width, theirs.height, theirs.channels), "{name}");
            assert_eq!(&sha256(&image.data), hash, "{name}");
            same += 1;
        }
        // PNG in 8 and 16 bits, with a palette, grey, interlaced; WebP lossy and lossless; GIF
        assert!(same >= 23, "{same}");
    }

    /// A JPEG goes through the decoder sharp links (libjpeg-turbo, in mozjpeg): the very
    /// pixels. Where a colour profile is converted, moxcms and lcms2 interpolate its tables
    /// differently: a level or two a pixel. A CMYK file without a profile is converted by
    /// the plain formula, as browsers do; libvips uses a press profile of its own, which
    /// mutes the colours a little.
    #[test]
    fn decodes_jpeg_to_the_very_pixels_sharp_decodes_and_profiled_pictures_close_to_them() {
        let (mut same, mut close) = (0, 0);
        for Case { input: name, output: theirs } in &cases() {
            let Some(pixels) = &theirs.expected else { continue };
            let image = decode(&file(&format!("files/{name}"))).unwrap_or_else(|err| panic!("{name}: {err}"));
            let theirs_pixels = expected(pixels);
            assert_eq!((image.width, image.height, image.channels), (theirs.width, theirs.height, theirs_pixels.channels), "{name}");
            if name.ends_with(".avif") {
                continue;
            }
            let profiled = name.starts_with("p3.") || name == "cmyk.jpg";
            if name.ends_with(".jpg") && !profiled {
                assert!(image == theirs_pixels, "{name}: largest difference {}", largest_difference(&image.data, &theirs_pixels.data));
                same += 1;
                continue;
            }
            let (psnr, ssim, worst) = (
                psnr(&image.data, &theirs_pixels.data),
                ssim(&image.data, &theirs_pixels.data, image.width, image.height, image.channels),
                largest_difference(&image.data, &theirs_pixels.data),
            );
            let (least_psnr, least_ssim, most) = if name == "cmyk.jpg" { (30.0, 0.98, 40) } else { (50.0, 0.999, 6) };
            assert!(psnr >= least_psnr && ssim >= least_ssim && worst <= most, "{name}: {psnr:.2} dB, SSIM {ssim:.5}, largest difference {worst}");
            close += 1;
        }
        // Baseline, progressive, 4:4:4, written by mozjpeg, of odd size, grey, turned on its side
        assert_eq!(same, 7);
        assert!(close >= 4, "{close}");
    }

    /// AVIF is decoded by the library sharp decodes it with (libaom), and comes out the same.
    #[test]
    fn decodes_avif_to_the_very_pixels_sharp_decodes() {
        let mut read = 0;
        for Case { input: name, output: theirs } in cases().iter().filter(|case| case.input.ends_with(".avif")) {
            let image = decode(&file(&format!("files/{name}"))).unwrap_or_else(|err| panic!("{name}: {err}"));
            let theirs_pixels = expected(theirs.expected.as_ref().expect("sharp's pixels"));
            assert_eq!((image.width, image.height, image.channels), (theirs.width, theirs.height, theirs_pixels.channels), "{name}");
            assert_eq!(image.channels == 4, theirs.has_alpha, "{name}");
            // The golden pixels are kept as a lossless WebP, which does not keep the colour
            // of what is fully transparent: that is not compared here (tests/golden/pinned
            // compares it: the WebP made of this very file is sharp's, byte for byte)
            let shown = |image: &Image| {
                let mut shown = image.clone();
                if shown.channels == 4 {
                    shown.data.as_chunks_mut::<4>().0.iter_mut().filter(|pixel| pixel[3] == 0).for_each(|pixel| pixel.fill(0));
                }
                shown
            };
            let (ours, theirs_pixels) = (shown(&image), shown(&theirs_pixels));
            assert!(ours == theirs_pixels, "{name}: largest difference {}", largest_difference(&ours.data, &theirs_pixels.data));
            assert_eq!(decode_rgba(&file(&format!("files/{name}"))).expect("a picture"), image.into_rgba(), "{name}");
            read += 1;
        }
        // With transparency and without
        assert_eq!(read, 2);
    }

    /// libjpeg gives up on such a file by unwinding the stack: that arrives as an error.
    #[test]
    fn refuses_a_jpeg_whose_head_makes_no_sense() {
        let jpeg = file("files/baseline.jpg");
        // The frame header says the picture has no components
        let frame = jpeg.windows(2).position(|pair| pair == [0xFF, 0xC0]).expect("a baseline frame header");
        let mut damaged = jpeg.clone();
        damaged[frame + 9] = 0;
        assert!(decode(&damaged).expect_err("no picture").to_string().starts_with("The JPEG picture cannot be read: "));
        assert!(metadata(&damaged).is_err());
        // The same file with its scans cut out: a head, an end marker, and nothing between
        let scan = jpeg.windows(2).position(|pair| pair == [0xFF, 0xDA]).expect("a scan");
        let empty = [&jpeg[..scan], &[0xFF, 0xD9]].concat();
        assert!(decode(&empty).expect_err("no picture").to_string().contains("missing SOS marker"));
        assert!(metadata(&empty).is_err());
        // And after all that the decoder still works
        assert_eq!(decode(&jpeg).expect("a picture").width, 160);
    }

    #[test]
    fn decodes_a_jpeg_that_is_about_to_be_made_much_smaller_at_a_half_a_quarter_or_an_eighth_and_a_webp_at_its_new_size() {
        // 160 x 120
        let jpeg = file("files/baseline.jpg");
        let size = |width, height, fit| {
            let image = decode_for_resize(&jpeg, width, height, fit).expect("a picture");
            (image.width, image.height)
        };
        // Less than three times smaller: whole. sharp's rule takes a factor only when more
        // than it is asked for, so that the kernel has something left to do
        assert_eq!(size(81, 61, Fit::Inside), (160, 120));
        assert_eq!(size(80, 60, Fit::Inside), (160, 120));
        assert_eq!(size(60, 60, Fit::Inside), (160, 120));
        // Three to five times: a half
        assert_eq!(size(50, 50, Fit::Inside), (80, 60));
        assert_eq!(size(40, 30, Fit::Inside), (80, 60));
        // Five to nine times: a quarter
        assert_eq!(size(30, 30, Fit::Inside), (40, 30));
        assert_eq!(size(20, 15, Fit::Inside), (40, 30));
        // From there on: an eighth
        assert_eq!(size(16, 16, Fit::Inside), (20, 15));
        assert_eq!(size(1, 1, Fit::Inside), (20, 15));
        // Inside a box the side that shrinks more counts, filling it the one that shrinks less
        assert_eq!(size(70, 20, Fit::Inside), (40, 30));
        assert_eq!(size(70, 20, Fit::Fill), (160, 120));
        assert_eq!(size(40, 10, Fit::Fill), (80, 60));
        assert_eq!(size(0, 0, Fit::Fill), (20, 15));
        // A size that is no multiple of the factor is rounded up, as libjpeg rounds it
        let odd = decode_for_resize(&file("files/odd-157x113.jpg"), 50, 50, Fit::Inside).expect("a picture");
        assert_eq!((odd.width, odd.height), (79, 57));
        // A WebP comes out at the size asked for when that is smaller, whole when it is not
        let webp = file("files/lossy-alpha.webp");
        let whole = decode(&webp).expect("a picture");
        let small = decode_for_resize(&webp, whole.width / 2, whole.height, Fit::Inside).expect("a picture");
        assert_eq!((small.width, small.height, small.channels), (whole.width / 2, whole.height / 2, 4));
        assert_eq!(decode_for_resize(&webp, whole.width / 2, whole.height, Fit::Fill).expect("a picture"), whole);
        assert_eq!(decode_for_resize(&webp, whole.width * 2, whole.height * 2, Fit::Inside).expect("a picture"), whole);
        let tiny = decode_for_resize(&file("files/lossy.webp"), 1, 1, Fit::Inside).expect("a picture");
        assert_eq!((tiny.width.min(tiny.height), tiny.channels), (1, 3));
        // Other formats are decoded whole
        let png = file("files/rgb.png");
        assert_eq!(decode_for_resize(&png, 8, 8, Fit::Inside).expect("a picture"), decode(&png).expect("a picture"));
        // What comes out at a half is the whole picture, a little softer
        let (whole, half) = (decode(&jpeg).expect("a picture"), decode_for_resize(&jpeg, 50, 50, Fit::Inside).expect("a picture"));
        let shrunk = whole.resize(80, 60, Kernel::Lanczos3).expect("resized");
        assert!(psnr(&half.data, &shrunk.data) > 30.0, "{}", psnr(&half.data, &shrunk.data));
    }

    #[test]
    fn leaves_a_picture_as_stored_and_turns_it_by_its_exif_orientation_when_asked_as_sharp_does() {
        let mut turned = 0;
        for Case { input: name, output: theirs } in &cases() {
            let (Some(width), Some(height)) = (theirs.turned_width, theirs.turned_height) else { continue };
            let image = decode(&file(&format!("files/{name}"))).unwrap_or_else(|err| panic!("{name}: {err}"));
            // Decoding alone turns nothing: the TypeScript never called `.rotate()`
            assert_eq!((image.width, image.height), (theirs.width, theirs.height), "{name}");
            let image = image.oriented(theirs.orientation);
            assert_eq!((image.width, image.height), (width, height), "{name}");
            if let Some(hash) = &theirs.turned_sha256 {
                assert_eq!(&sha256(&image.data), hash, "{name}");
            }
            if let Some(pixels) = &theirs.turned_expected {
                assert!(psnr(&image.data, &expected(pixels).data) >= 50.0, "{name}");
            }
            turned += 1;
        }
        // Orientations 2 to 8, and one in a JPEG
        assert_eq!(turned, 8);
        let upright = decode(&file("files/orientation-1.webp")).expect("a picture");
        for orientation in [0, 1, 9, 200] {
            assert_eq!(upright.clone().oriented(orientation), upright);
        }
    }

    #[test]
    fn decodes_straight_to_rgba_what_ensure_alpha_would_give() {
        for Case { input: name, output: theirs } in &cases() {
            if theirs.channels.is_none() {
                continue;
            }
            let body = file(&format!("files/{name}"));
            let rgba = decode_rgba(&body).unwrap_or_else(|err| panic!("{name}: {err}"));
            assert_eq!(rgba.channels, 4, "{name}");
            assert_eq!(rgba, decode(&body).expect("a picture").into_rgba(), "{name}");
        }
    }

    #[test]
    fn refuses_a_file_cut_short_as_sharp_does() {
        for name in
            ["baseline.jpg", "progressive.jpg", "cmyk.jpg", "rgb.png", "interlaced.png", "lossy.webp", "lossless.webp", "lossy-alpha.webp", "opaque.gif"]
        {
            let body = file(&format!("files/{name}"));
            assert!(decode(&body).is_ok(), "{name}");
            for share in [30, 60, 90, 99] {
                assert!(decode(&body[..body.len() * share / 100]).is_err(), "{name} cut at {share}%");
                assert!(decode_rgba(&body[..body.len() * share / 100]).is_err(), "{name} cut at {share}%");
            }
        }
        // A JPEG without its end marker: libjpeg decodes it and warns, sharp fails on the warning
        let jpeg = file("files/baseline.jpg");
        assert!(decode(&jpeg[..jpeg.len() - 1]).is_err());
        assert!(decode(&jpeg[..jpeg.len() - 2]).is_err());
        // What follows the end marker is not read
        let mut longer = jpeg.clone();
        longer.extend_from_slice(b"\0\0appended by a camera");
        assert_eq!(decode(&longer).expect("a picture"), decode(&jpeg).expect("a picture"));
        // A PNG without the check sum of its last chunk is whole to sharp, and here
        let png = file("files/rgb.png");
        assert_eq!(decode(&png[..png.len() - 2]).expect("a picture"), decode(&png).expect("a picture"));
        // The head of a WebP says how long the file is
        let webp = file("files/lossy.webp");
        assert!(metadata(&webp[..webp.len() - 1]).is_err());
    }

    #[test]
    fn does_not_take_the_end_marker_of_an_embedded_thumbnail_for_the_end_of_a_jpeg() {
        let jpeg = file("files/baseline.jpg");
        // An application segment after the start marker, holding a small JPEG's end marker
        let mut with_thumbnail = jpeg[..2].to_vec();
        with_thumbnail.extend_from_slice(&[0xFF, 0xE1, 0x00, 0x08, 0xFF, 0xD8, 0xFF, 0xD9, 0x00, 0x00]);
        with_thumbnail.extend_from_slice(&jpeg[2..]);
        assert_eq!(decode(&with_thumbnail).expect("a picture"), decode(&jpeg).expect("a picture"));
        assert!(decode(&with_thumbnail[..with_thumbnail.len() - 2]).is_err());
        assert!(decode(&with_thumbnail[..with_thumbnail.len() / 2]).is_err());
    }

    #[test]
    fn refuses_what_is_not_a_picture_and_an_avif_that_is_only_a_head() {
        for data in [b"".as_slice(), b"GIF", b"<html></html>", &[0xFF, 0xD8, 0xFF], &[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A], b"RIFF\0\0\0\0WEBP"] {
            assert!(decode(data).is_err(), "{data:?}");
            assert!(metadata(data).is_err(), "{data:?}");
        }
        // An AVIF cut short: its size and alpha are known from its head, its pixels are not there
        let avif = file("files/alpha.avif");
        let head = &avif[..avif.len() / 2];
        assert!(metadata(head).is_ok());
        let error = decode(head).expect_err("half a file");
        assert!(error.to_string().starts_with("The AVIF picture cannot be read: "), "{error}");
        assert!(decode(b"\0\0\0\x1cftypavif\0\0\0\0avifmif1miaf").is_err());
    }

    // ---------- what a file may claim ----------

    /// One frame of a GIF made for a test: where it lies, its size, how many colours a
    /// palette of its own has (none: the picture's), its transparent colour, whether its
    /// rows are interlaced, and its pixels as colours of the palette.
    #[derive(Clone)]
    struct Frame {
        at: (u16, u16),
        size: (u16, u16),
        own_palette: Option<usize>,
        transparent: Option<u8>,
        interlaced: bool,
        colours: Vec<u8>,
    }

    fn palette_of(colours: usize, shade: usize) -> Vec<u8> {
        (0..colours * 3).map(|at| ((at + shade) * 37 % 256) as u8).collect()
    }

    /// A GIF of a picture of `screen` with a palette of `palette` colours (which the format
    /// rounds up to 2, 4, 8...) and the frames given.
    fn gif_frames(screen: (u16, u16), palette: usize, frames: &[Frame]) -> Vec<u8> {
        let mut file = Vec::new();
        let mut encoder = gif::Encoder::new(&mut file, screen.0, screen.1, &palette_of(palette, 0)).expect("a GIF's head");
        for frame in frames {
            let mut made = gif::Frame::default();
            (made.left, made.top, made.width, made.height) = (frame.at.0, frame.at.1, frame.size.0, frame.size.1);
            (made.transparent, made.interlaced) = (frame.transparent, frame.interlaced);
            made.palette = frame.own_palette.map(|colours| palette_of(colours, 5));
            made.buffer = std::borrow::Cow::Borrowed(&frame.colours);
            encoder.write_frame(&made).expect("a frame");
        }
        drop(encoder);
        file
    }

    /// A GIF of one frame.
    fn gif_of(screen: (u16, u16), at: (u16, u16), frame: (u16, u16), palette: usize, transparent: Option<u8>, interlaced: bool, colours: &[u8]) -> Vec<u8> {
        gif_frames(screen, palette, &[Frame { at, size: frame, own_palette: None, transparent, interlaced, colours: colours.to_vec() }])
    }

    /// A PNG of the pixels given, with an embedded colour profile if any.
    fn png_of(width: u32, height: u32, colour: png::ColorType, pixels: &[u8], profile: Option<Vec<u8>>) -> Vec<u8> {
        let mut info = png::Info::with_size(width, height);
        (info.color_type, info.bit_depth) = (colour, png::BitDepth::Eight);
        info.icc_profile = profile.map(Into::into);
        let mut file = Vec::new();
        let mut writer = png::Encoder::with_info(&mut file, info).expect("a PNG's head").write_header().expect("a PNG's head");
        writer.write_image_data(pixels).expect("its pixels");
        writer.finish().expect("its end");
        file
    }

    /// GIFs of every kind that a tool may write and sharp reads its own way, made by
    /// [`gif_frames`]: the corpus of tests/golden/pixels/gifs/. What sharp says of each is
    /// in gifs.json (tools/golden/gifs.cjs).
    fn gif_corpus() -> Vec<(String, Vec<u8>)> {
        let whole = |transparent: Option<u8>, colours: &[u8]| Frame {
            at: (0, 0),
            size: (3, 2),
            own_palette: None,
            transparent,
            interlaced: false,
            colours: colours.to_vec(),
        };
        let named = vec![
            // A transparent colour: named and used, named and not used, not named
            ("used_transparent", gif_frames((3, 2), 4, &[whole(Some(3), &[0, 1, 2, 0, 1, 3])])),
            ("unused_transparent", gif_frames((3, 2), 4, &[whole(Some(3), &[0, 1, 2, 0, 1, 2])])),
            ("no_transparent", gif_frames((3, 2), 4, &[whole(None, &[0, 1, 2, 0, 1, 2])])),
            // A pixel in a colour the palette does not have
            ("beyond_palette", gif_frames((3, 2), 4, &[whole(None, &[0, 1, 2, 0, 1, 7])])),
            ("beyond_palette_transparent", gif_frames((3, 2), 4, &[whole(Some(3), &[0, 1, 2, 0, 1, 7])])),
            ("own_palette", gif_frames((3, 2), 4, &[Frame { own_palette: Some(8), ..whole(Some(6), &[0, 1, 6, 7, 5, 2]) }])),
            // A first frame that does not cover the picture, and one that reaches beyond it
            ("uncovered_row", gif_of((3, 2), (0, 0), (3, 1), 4, None, false, &[0, 1, 2])),
            ("uncovered_column", gif_of((3, 2), (1, 0), (2, 2), 4, None, false, &[0, 1, 2, 3])),
            ("uncovered_transparent", gif_of((3, 3), (1, 1), (2, 1), 4, Some(1), false, &[0, 1])),
            ("frame_beyond_right", gif_of((3, 2), (1, 0), (3, 2), 4, None, false, &[0, 1, 2, 3, 0, 1])),
            ("frame_beyond_below", gif_of((3, 2), (0, 1), (3, 2), 4, Some(0), false, &[0, 1, 2, 3, 0, 1])),
            ("frame_far_beyond", gif_of((3, 2), (5, 4), (2, 2), 4, None, false, &[0, 1, 2, 3])),
            // What a later frame says counts for its transparent colour, and not for its place
            ("second_transparent", gif_frames((3, 2), 4, &[whole(None, &[0, 1, 2, 0, 1, 2]), whole(Some(1), &[1, 1, 1, 1, 1, 1])])),
            ("second_beyond", gif_frames((3, 2), 4, &[whole(None, &[0, 1, 2, 0, 1, 2]), Frame { at: (2, 1), ..whole(None, &[1, 1, 1, 1, 1, 1]) }])),
            (
                "second_far_and_transparent",
                gif_frames((3, 2), 4, &[whole(Some(2), &[0, 1, 2, 0, 1, 2]), Frame { at: (4, 3), ..whole(None, &[1, 1, 1, 1, 1, 1]) }]),
            ),
        ];
        let mut corpus: Vec<(String, Vec<u8>)> = named.into_iter().map(|(name, file)| (name.to_owned(), file)).collect();
        // Interlaced frames of every height that has its own order of rows
        for rows in [1u16, 2, 3, 4, 5, 8, 9, 17] {
            let colours: Vec<u8> = (0..3 * usize::from(rows)).map(|at| (at / 3 % 8) as u8).collect();
            corpus.push((format!("interlaced_{rows}_rows"), gif_of((3, rows), (0, 0), (3, rows), 8, None, true, &colours)));
        }
        // The frame that the gif crate, reading row by row, comes up short of (its last two rows)
        let short = [1u8, 1, 1, 0, 0, 9, 1, 0, 1, 0, 0, 0, 1, 0, 0, 0, 1, 1, 0, 1, 1, 1, 0, 0, 0, 0, 1];
        corpus.push(("interlaced_cut_by_the_reader".to_owned(), gif_of((3, 9), (0, 0), (3, 9), 3, Some(3), true, &short)));
        let grain: Vec<u8> = noise(11, 37 * 29).iter().map(|byte| byte % 16).collect();
        corpus.push(("interlaced_grain".to_owned(), gif_of((37, 29), (0, 0), (37, 29), 16, Some(5), true, &grain)));
        corpus.push(("interlaced_inside".to_owned(), gif_of((40, 33), (2, 3), (37, 29), 16, None, true, &grain)));
        corpus.push(("grain_inside".to_owned(), gif_of((40, 33), (2, 3), (37, 29), 16, Some(2), false, &grain)));
        corpus
    }

    #[test]
    #[ignore = "writes tests/golden/pixels/gifs/ anew; afterwards: mise exec node@22 -- node tools/golden/gifs.cjs"]
    fn write_the_gif_corpus() {
        let dir = format!("{}/tests/golden/pixels/gifs", env!("CARGO_MANIFEST_DIR"));
        std::fs::create_dir_all(&dir).expect("the corpus's place");
        for (name, body) in gif_corpus() {
            std::fs::write(format!("{dir}/{name}.gif"), body).expect("a file of the corpus");
        }
    }

    /// What sharp says of a GIF and what it decodes it to: an alpha channel when any frame
    /// names a transparent colour, a picture as large as its head and its first frame
    /// need, black or clear where that frame does not cover it, rows put back in order.
    #[test]
    fn reads_every_kind_of_gif_as_sharp_does() {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Theirs {
            file: String,
            width: usize,
            height: usize,
            has_alpha: bool,
            channels: usize,
            pixels: String,
        }
        let cases: Vec<Theirs> = serde_json::from_str(include_str!("../../tests/golden/pixels/gifs.json")).expect("the golden file");
        let corpus = gif_corpus();
        assert_eq!(cases.len(), corpus.len(), "the corpus and what sharp said of it are not of one making");
        for theirs in &cases {
            let name = &theirs.file;
            let body = file(&format!("gifs/{name}.gif"));
            // (The file is what this test's own helper makes: the corpus is not from elsewhere)
            assert!(corpus.iter().any(|(made, file)| made == name && *file == body), "{name}");
            let meta = metadata(&body).unwrap_or_else(|err| panic!("{name}: {err}"));
            assert_eq!((meta.width, meta.height, meta.has_alpha, meta.orientation), (theirs.width, theirs.height, theirs.has_alpha, 1), "{name}");
            let image = decode(&body).unwrap_or_else(|err| panic!("{name}: {err}"));
            assert_eq!((image.width, image.height, image.channels), (theirs.width, theirs.height, theirs.channels), "{name}");
            let pixels: String = image.data.iter().map(|byte| format!("{byte:02x}")).collect();
            assert_eq!(pixels, theirs.pixels, "{name}");
        }
    }

    /// What is said of a GIF from its heads is what its decoded picture shows, for every
    /// small GIF there is, near enough; and a GIF cut short anywhere is refused or read,
    /// never a reason to stop.
    #[test]
    fn says_of_a_gif_from_its_heads_what_its_decoded_picture_shows() {
        let mut seed = 1u32;
        let mut next = |below: u32| {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 8) % below
        };
        let (mut clear, mut opaque) = (0, 0);
        for round in 0..3000 {
            // (A frame larger than a reader's buffers now and then)
            let large = round % 500 == 499;
            let screen = if large { (300, 300) } else { (1 + next(9) as u16, 1 + next(9) as u16) };
            let frames: Vec<Frame> = (0..1 + next(3))
                .map(|_| {
                    // Most frames are the whole picture; the others lie anywhere, some of them beyond it
                    let (at, size) =
                        if next(3) > 0 || large { ((0, 0), screen) } else { ((next(4) as u16, next(4) as u16), (1 + next(9) as u16, 1 + next(9) as u16)) };
                    // Mostly colours the palette has: now and then one it does not have
                    let colours = (0..usize::from(size.0) * usize::from(size.1)).map(|_| if next(40) == 0 { next(20) as u8 } else { next(2) as u8 }).collect();
                    Frame {
                        at,
                        size,
                        own_palette: (next(4) == 0).then_some(4),
                        transparent: (next(3) == 0).then(|| next(9) as u8),
                        interlaced: next(2) == 0,
                        colours,
                    }
                })
                .collect();
            let file = gif_frames(screen, [2, 3, 4, 7, 16][next(5) as usize], &frames);
            let first = &frames[0];
            let what = format!("round {round}: {screen:?}, first a frame of {:?} at {:?}, interlaced {}", first.size, first.at, first.interlaced);
            let meta = metadata(&file).unwrap_or_else(|err| panic!("{what}: {err}"));
            let image = decode(&file).unwrap_or_else(|err| panic!("{what}: {err}"));
            let named = frames.iter().any(|frame| frame.transparent.is_some());
            let size = (usize::from(screen.0.max(first.at.0 + first.size.0)), usize::from(screen.1.max(first.at.1 + first.size.1)));
            assert_eq!((meta.width, meta.height, meta.has_alpha), (size.0, size.1, named), "{what}");
            assert_eq!((image.width, image.height, image.has_alpha()), (size.0, size.1, named), "{what}");
            if named {
                clear += 1
            } else {
                opaque += 1
            }
            // Cut anywhere, it is read or refused
            if round % 50 == 0 {
                for end in 0..file.len() {
                    let _ = metadata(&file[..end]);
                    let _ = decode(&file[..end]);
                }
            }
        }
        assert!(clear > 500 && opaque > 500, "{clear} with a transparent colour, {opaque} without");
    }

    /// The rows of an interlaced frame are every row once, whatever its height.
    #[test]
    fn puts_every_row_of_an_interlaced_frame_in_a_place_of_its_own() {
        for height in 1..200 {
            let mut places: Vec<usize> = (0..height).map(|n| crate::pixels::decode::interlaced_row(n, height)).collect();
            assert!(places.windows(2).take(height.div_ceil(8).saturating_sub(1)).all(|pair| pair[1] == pair[0] + 8), "{height}: the first pass");
            places.sort_unstable();
            assert_eq!(places, (0..height).collect::<Vec<_>>(), "{height}");
        }
    }

    /// The size a file's head claims is believed only as far as its pixels fit: a head is
    /// a few bytes, and what it claims is made room for before a pixel is read.
    #[test]
    fn refuses_a_picture_whose_pixels_would_not_fit_whatever_its_file_holds() {
        let too_large = |file: &[u8], what: &str| {
            assert_eq!(metadata(file).expect_err(what).to_string(), "The picture exceeds the pixel limit", "{what}");
            assert_eq!(decode(file).expect_err(what).to_string(), "The picture exceeds the pixel limit", "{what}");
        };
        // A GIF of 16383 x 16383 (1 GB as it is decoded) from a head and a frame of one pixel
        too_large(&gif_of((16383, 16383), (0, 0), (1, 1), 2, None, false, &[0]), "a GIF");
        // ...while one of 8192 x 8192 may be decoded (256 MB), and its size costs nothing to read
        let large = gif_of((8192, 8192), (0, 0), (1, 1), 2, None, false, &[0]);
        assert_eq!(metadata(&large).map(|meta| (meta.width, meta.height, meta.has_alpha)).expect("a GIF"), (8192, 8192, false));
        // ...nor does a frame far outside a small picture make it larger than fits
        too_large(&gif_of((2, 2), (16000, 16000), (1, 1), 2, None, false, &[0]), "a GIF whose frame lies far outside it");
        // A JPEG whose head is rewritten to say 16383 x 16383 (800 MB as RGB): its frame header holds the height, then the width
        let mut jpeg = file("files/baseline.jpg");
        let frame = jpeg.windows(2).position(|pair| pair == [0xFF, 0xC0]).expect("a baseline frame header");
        jpeg[frame + 5..frame + 9].copy_from_slice(&[0x3F, 0xFF, 0x3F, 0xFF]);
        too_large(&jpeg, "a JPEG");
        // A PNG of 16-bit RGBA takes 8 bytes a pixel: 8192 x 8192 of them is as much as fits, a row more is too much
        let png_head = |width: u32, height: u32| {
            fn crc(bytes: &[u8]) -> u32 {
                !bytes
                    .iter()
                    .fold(!0u32, |crc, &byte| (0..8).fold(crc ^ u32::from(byte), |crc, _| if crc & 1 == 1 { (crc >> 1) ^ 0xEDB8_8320 } else { crc >> 1 }))
            }
            let chunk = |kind: &[u8; 4], data: &[u8]| {
                let named = [&kind[..], data].concat();
                [&(data.len() as u32).to_be_bytes()[..], &named, &crc(&named).to_be_bytes()].concat()
            };
            let head = [&width.to_be_bytes()[..], &height.to_be_bytes(), &[16, 6, 0, 0, 0]].concat();
            [&b"\x89PNG\r\n\x1a\n"[..], &chunk(b"IHDR", &head), &chunk(b"IDAT", &[0x78, 0x9C, 0x03, 0x00, 0x00, 0x00, 0x00, 0x01]), &chunk(b"IEND", &[])]
                .concat()
        };
        assert_eq!(metadata(&png_head(8192, 8192)).map(|meta| (meta.width, meta.height)).expect("a PNG's head"), (8192, 8192));
        too_large(&png_head(8192, 8193), "a PNG");
        // No side of nothing
        assert_eq!(metadata(&png_head(0, 5)).map(|meta| meta.width).ok(), None);
    }

    /// What a PNG takes beside its pixels is bounded (its colour profile is inflated while
    /// its head is read, and inflates a thousandfold): its pixels are not counted in that.
    #[test]
    fn reads_a_png_far_larger_than_what_it_may_take_beside_its_pixels_and_refuses_a_profile_that_is_too_large() {
        // 2048 x 2048 RGBA: 16 MB of pixels, twice the bound on the rest
        let pixels: Vec<u8> = (0..2048 * 2048 * 4usize).map(|at| (at % 251) as u8).collect();
        let large = png_of(2048, 2048, png::ColorType::Rgba, &pixels, None);
        assert_eq!(metadata(&large).map(|meta| (meta.width, meta.height, meta.has_alpha)).expect("a PNG"), (2048, 2048, true));
        assert!(decode(&large).expect("a PNG").data == pixels);
        // A profile of 1 MB that is no profile: read past, as one that cannot be used always was
        let odd = png_of(2, 1, png::ColorType::Rgb, &[1, 2, 3, 4, 5, 6], Some(vec![7; 1 << 20]));
        assert_eq!(decode(&odd).expect("a PNG").data, [1, 2, 3, 4, 5, 6]);
        // One of 16 MB, in a file of 16 kB: it is inflated no further than the bound and
        // left out, and the picture is read without it
        let bomb = png_of(2, 1, png::ColorType::Rgb, &[1, 2, 3, 4, 5, 6], Some(vec![0; 16 << 20]));
        assert!(bomb.len() < 64 << 10, "{}", bomb.len());
        assert_eq!(metadata(&bomb).map(|meta| (meta.width, meta.height)).expect("a PNG"), (2, 1));
        assert_eq!(decode(&bomb).expect("a PNG").data, [1, 2, 3, 4, 5, 6]);
    }
}

mod resizing {
    use super::*;

    #[derive(Deserialize)]
    struct PairCase {
        input: String,
        output: String,
    }

    #[test]
    fn sizes_a_picture_to_fit_inside_a_box_exactly_as_sharp_does() {
        let cases: Vec<PairCase> = serde_json::from_str(include_str!("../../tests/golden/pixels/fit_inside.json")).expect("the golden file");
        assert!(cases.len() >= 700);
        for case in &cases {
            let n: Vec<usize> = case.input.split(' ').map(|v| v.parse().expect("a number")).collect();
            let (width, height) = fit_inside(n[0], n[1], n[2], n[3], n[4] == 1);
            assert_eq!(format!("{width} {height}"), case.output, "{}", case.input);
        }
    }

    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Resize {
        name: String,
        file: String,
        fit: String,
        width: usize,
        height: usize,
        #[serde(default)]
        without_enlargement: bool,
        #[serde(rename = "box")]
        from: Option<[usize; 4]>,
        kernel: Option<String>,
        #[serde(default)]
        grey: bool,
    }

    #[derive(Deserialize)]
    struct Resized {
        width: usize,
        height: usize,
        channels: usize,
        expected: String,
    }

    #[derive(Deserialize)]
    struct ResizeCase {
        input: Resize,
        output: Resized,
    }

    /// The least PSNR (dB) and SSIM of each resize against sharp's.
    ///
    /// sharp shrinks a JPEG to a half, a quarter or an eighth while decoding it, a WebP with
    /// libwebp's own scaler, anything else by four or more with a box filter first, and only
    /// the rest with the kernel; the kit resamples once from every pixel, in 16 bits where
    /// there is transparency. The results agree to a level or two a pixel: 45 to 57 dB.
    fn bounds(name: &str) -> (f64, f64) {
        match name {
            // Decoded, and left as it is
            "photo-not-enlarged" => (50.0, 0.999),
            // libvips enlarges half a pixel of the result off centre, the kit on centre (see
            // resize.rs): the pictures are that far apart, and no further
            "photo-enlarged-320" | "mask-fill-200x150" => (34.0, 0.975),
            _ => (42.0, 0.995),
        }
    }

    #[test]
    fn resizes_close_to_sharp() {
        let cases: Vec<ResizeCase> = serde_json::from_str(include_str!("../../tests/golden/pixels/resize.json")).expect("the golden file");
        assert!(cases.len() >= 16);
        let mut wrong = Vec::new();
        for ResizeCase { input, output } in &cases {
            let name = &input.name;
            let mut image = decode(&file(&input.file)).unwrap_or_else(|err| panic!("{name}: {err}"));
            if input.grey {
                image = image.greyscale();
            }
            let kernel = match input.kernel.as_deref() {
                None | Some("lanczos3") => Kernel::Lanczos3,
                Some("nearest") => Kernel::Nearest,
                Some("linear") => Kernel::Linear,
                Some("cubic") => Kernel::Cubic,
                Some("mitchell") => Kernel::Mitchell,
                Some(other) => panic!("kernel {other}"),
            };
            let ours = match (&input.from, input.fit.as_str()) {
                (Some([left, top, width, height]), _) => image.resize_from(*left, *top, *width, *height, input.width, input.height, kernel),
                (None, "fill") => image.resize(input.width, input.height, kernel),
                _ => image.resize_inside(input.width, input.height, input.without_enlargement, kernel),
            }
            .unwrap_or_else(|err| panic!("{name}: {err}"));
            let mut theirs = expected(&output.expected);
            if input.grey {
                theirs = Image::from_raw(theirs.width, theirs.height, 1, theirs.channel(0).expect("a channel")).expect("a picture");
            }
            assert_eq!((ours.width, ours.height, ours.channels), (output.width, output.height, output.channels), "{name}");
            let (psnr, ssim) = closeness(&ours, &theirs);
            let (least_psnr, least_ssim) = bounds(name);
            if psnr < least_psnr || ssim < least_ssim {
                wrong.push(format!("{name}: {psnr:.2} dB, SSIM {ssim:.5}"));
            }
        }
        assert!(wrong.is_empty(), "{wrong:#?}");
    }

    /// A JPEG shrunk while it is decoded, by sharp's rule and in sharp's decoder, and then
    /// resized: what sharp does, so the result is closer to sharp's than the resize of the
    /// whole picture is. A WebP comes out of libwebp at the size asked for, as sharp's does.
    #[test]
    fn resizes_a_jpeg_or_webp_shrunk_on_load_closer_to_sharp_than_one_decoded_whole() {
        let cases: Vec<ResizeCase> = serde_json::from_str(include_str!("../../tests/golden/pixels/resize.json")).expect("the golden file");
        let mut shrunk = 0;
        for ResizeCase { input, output } in
            cases.iter().filter(|case| (case.input.file.ends_with(".jpg") || case.input.file.ends_with(".webp")) && case.input.fit == "inside")
        {
            let (name, bytes) = (&input.name, file(&input.file));
            let small = decode_for_resize(&bytes, input.width, input.height, Fit::Inside).unwrap_or_else(|err| panic!("{name}: {err}"));
            let whole = decode(&bytes).expect("a picture");
            let on_load = small.width < whole.width;
            let ours = small.resize_inside(input.width, input.height, input.without_enlargement, Kernel::Lanczos3).expect("resized");
            let theirs = expected(&output.expected);
            assert_eq!((ours.width, ours.height), (output.width, output.height), "{name}");
            let (psnr, ssim) = closeness(&ours, &theirs);
            if !on_load {
                continue;
            }
            shrunk += 1;
            if input.file.ends_with(".webp") {
                // libwebp's scaler in both: the very pixels
                assert!(ours == theirs, "{name}: {psnr:.2} dB");
                continue;
            }
            let (psnr_whole, _) =
                closeness(&whole.resize_inside(input.width, input.height, input.without_enlargement, Kernel::Lanczos3).expect("resized"), &theirs);
            // A level in a few pixels: 62 to 65 dB
            assert!(psnr >= 58.0 && ssim >= 0.9995 && psnr > psnr_whole, "{name}: {psnr:.2} dB, SSIM {ssim:.5}; decoded whole {psnr_whole:.2} dB");
        }
        assert_eq!(shrunk, 4);
    }

    #[test]
    fn keeps_the_colour_under_transparent_pixels_from_leaking_into_the_edge() {
        // Left half transparent with red underneath, right half opaque white
        let (w, h) = (64, 16);
        let mut data = Vec::with_capacity(w * h * 4);
        for _ in 0..h {
            for x in 0..w {
                data.extend_from_slice(if x < w / 2 { &[255, 0, 0, 0] } else { &[255, 255, 255, 255] });
            }
        }
        let image = Image::from_raw(w, h, 4, data).expect("a picture");
        for kernel in [Kernel::Linear, Kernel::Cubic, Kernel::Mitchell, Kernel::Lanczos3] {
            for (width, height) in [(20, 5), (33, 16), (150, 40)] {
                let small = image.resize(width, height, kernel).expect("a picture");
                let mut soft = 0;
                for pixel in small.data.as_chunks::<4>().0 {
                    // Whatever shows is white: no red has been mixed in
                    if pixel[3] >= 8 {
                        assert!(pixel[1] >= 250 && pixel[2] >= 250, "{kernel:?} to {width}x{height}: {pixel:?}");
                    }
                    soft += usize::from(pixel[3] > 0 && pixel[3] < 255);
                }
                // And the edge is blended, not cut
                assert!(soft > 0 || width == 20, "{kernel:?} to {width}x{height}");
            }
        }
        // A pixel that comes out transparent has no colour
        let small = image.resize(16, 4, Kernel::Lanczos3).expect("a picture");
        assert_eq!(small.data[..4], [0, 0, 0, 0]);
    }

    #[test]
    fn copies_nothing_when_a_picture_already_fits() {
        let image = Image::from_raw(40, 30, 3, noise(7, 40 * 30 * 3)).expect("a picture");
        let pointer = image.data.as_ptr();
        let same = image.resize_inside(720, 720, true, Kernel::Lanczos3).expect("a picture");
        assert_eq!((same.width, same.height), (40, 30));
        assert_eq!(same.data.as_ptr(), pointer);
        // Without the flag it is enlarged, as with sharp
        let larger = same.clone().resize_inside(80, 80, false, Kernel::Lanczos3).expect("a picture");
        assert_eq!((larger.width, larger.height), (80, 60));
        assert_eq!(same.resize(40, 30, Kernel::Lanczos3).expect("a picture"), same);
    }

    #[test]
    fn resizes_a_box_of_a_picture_as_the_box_cut_out_first() {
        for (channels, opaque) in [(1, true), (3, true), (4, true), (4, false)] {
            let mut data = noise(11, 60 * 50 * channels);
            if channels == 4 && opaque {
                data.as_chunks_mut::<4>().0.iter_mut().for_each(|pixel| pixel[3] = 255);
            }
            // Smooth enough to resample: noise averaged along the rows
            for i in channels * 4..data.len() {
                data[i] = ((u16::from(data[i]) + 3 * u16::from(data[i - channels])) / 4) as u8;
            }
            let image = Image::from_raw(60, 50, channels, data).expect("a picture");
            for kernel in [Kernel::Nearest, Kernel::Linear, Kernel::Lanczos3] {
                let direct = image.resize_from(7, 5, 40, 31, 20, 21, kernel).expect("a picture");
                let in_steps = image.extract(7, 5, 40, 31).expect("a box").resize(20, 21, kernel).expect("a picture");
                assert_eq!((direct.width, direct.height, direct.channels), (20, 21, channels));
                assert_eq!(direct, in_steps, "{channels} channels, opaque {opaque}, {kernel:?}");
            }
        }
    }

    #[test]
    fn keeps_only_colours_of_the_picture_with_the_nearest_kernel() {
        let image =
            Image::from_raw(8, 8, 3, (0..64).flat_map(|i| if (i + i / 8) % 2 == 0 { [10, 20, 30] } else { [200, 210, 220] }).collect()).expect("a picture");
        let larger = image.resize(20, 20, Kernel::Nearest).expect("a picture");
        assert!(larger.data.as_chunks::<3>().0.iter().all(|pixel| *pixel == [10, 20, 30] || *pixel == [200, 210, 220]));
        // Any other kernel blends them
        let blended = image.resize(20, 20, Kernel::Linear).expect("a picture");
        assert!(blended.data.as_chunks::<3>().0.iter().any(|pixel| *pixel != [10, 20, 30] && *pixel != [200, 210, 220]));
    }

    #[test]
    fn refuses_a_size_of_nothing_and_a_box_outside_the_picture() {
        let image = Image::from_raw(8, 6, 4, vec![9; 8 * 6 * 4]).expect("a picture");
        assert!(image.resize(0, 5, Kernel::Lanczos3).is_err());
        assert!(image.resize(5, 0, Kernel::Lanczos3).is_err());
        assert!(image.resize_from(4, 0, 5, 6, 3, 3, Kernel::Lanczos3).is_err());
        assert!(image.resize_from(0, 0, 0, 6, 3, 3, Kernel::Lanczos3).is_err());
        assert!(image.extract(0, 3, 8, 4).is_err());
        assert!(image.extract(usize::MAX, 0, 2, 2).is_err());
        assert_eq!(image.resize_from(0, 0, 8, 6, 4, 3, Kernel::Lanczos3).expect("a picture"), image.resize(4, 3, Kernel::Lanczos3).expect("a picture"));
        // One colour stays that colour at any size
        assert_eq!(image.resize(3, 17, Kernel::Lanczos3).expect("a picture").data, vec![9; 3 * 17 * 4]);
    }
}

mod operations {
    use super::*;

    #[derive(Deserialize)]
    struct Output {
        width: Option<usize>,
        height: Option<usize>,
        channels: Option<usize>,
        sha256: Option<String>,
        pixels: Option<String>,
        #[serde(rename = "box")]
        trimmed: Option<[usize; 4]>,
    }

    #[derive(Deserialize)]
    struct Case {
        input: String,
        output: Output,
    }

    fn number(input: &Value, key: &str) -> usize {
        input[key].as_u64().unwrap_or_else(|| panic!("{key} in {input}")) as usize
    }

    fn numbers<const N: usize>(input: &Value, key: &str) -> [usize; N] {
        let list = input[key].as_array().unwrap_or_else(|| panic!("{key} in {input}"));
        std::array::from_fn(|i| list[i].as_u64().expect("a number") as usize)
    }

    fn hex(text: &str) -> Vec<u8> {
        (0..text.len() / 2).map(|i| u8::from_str_radix(&text[i * 2..i * 2 + 2], 16).expect("hex")).collect()
    }

    /// The pixels as they are seen: a wholly transparent pixel has no colour.
    fn seen_bytes(data: &[u8], channels: usize) -> Vec<u8> {
        if channels != 4 {
            return data.to_vec();
        }
        data.as_chunks::<4>().0.iter().flat_map(|p| if p[3] == 0 { [0; 4] } else { [p[0], p[1], p[2], p[3]] }).collect()
    }

    fn seen(image: &Image) -> Vec<u8> {
        seen_bytes(&image.data, image.channels)
    }

    /// The picture an operation of ops.json starts from.
    fn source(input: &Value) -> Image {
        if let Some(name) = input["file"].as_str() {
            return decode(&file(name)).expect("a picture");
        }
        let (w, h, c, seed) = (number(input, "w"), number(input, "h"), number(input, "c"), number(input, "seed"));
        let mut data = noise(seed as u32, w * h * c);
        // Every level of alpha against every level of colour, in the first picture
        if seed == 1 && c == 4 {
            for i in 0..w * h {
                data[i * 4 + 3] = (i % 256) as u8;
                data[i * 4] = ((i * 7) % 256) as u8;
            }
        }
        Image::from_raw(w, h, c, data).expect("a picture")
    }

    #[test]
    fn does_to_noise_what_sharp_does_to_it() {
        let cases: Vec<Case> = serde_json::from_str(include_str!("../../tests/golden/pixels/ops.json")).expect("the golden file");
        let mut done = std::collections::BTreeMap::<String, usize>::new();
        for Case { input: line, output } in &cases {
            let input: Value = serde_json::from_str(line).expect("an operation");
            let op = input["op"].as_str().expect("the name of an operation");
            *done.entry(op.to_string()).or_default() += 1;
            if op == "trim" {
                continue;
            }
            let image = source(&input);
            let ours = match op {
                "flatten" => image.flatten(numbers::<3>(&input, "background").map(|v| v as u8)),
                "greyscale" => image.greyscale(),
                "ensureAlpha" => image.into_rgba(),
                "removeAlpha" => image.into_rgb(),
                "extractChannel" => {
                    let channel = image.channel(number(&input, "channel")).expect("a channel");
                    Image::from_raw(image.width, image.height, 1, channel).expect("a picture")
                }
                "extract" => {
                    let [left, top, width, height] = numbers(&input, "box");
                    image.extract(left, top, width, height).expect("a box")
                }
                "extend" => {
                    let [top, bottom, left, right] = numbers(&input, "margins");
                    image.extend(top, bottom, left, right, numbers::<4>(&input, "colour").map(|v| v as u8))
                }
                "threshold" => image.threshold(number(&input, "level") as u8),
                "composite" => {
                    let (ow, oh) = (number(&input, "ow"), number(&input, "oh"));
                    let over = Image::from_raw(ow, oh, 4, noise(number(&input, "over") as u32, ow * oh * 4)).expect("a picture");
                    let [left, top] = numbers(&input, "at");
                    let mut under = image;
                    under.composite(&over, left as isize, top as isize).expect("laid over");
                    under
                }
                "blur" => image.blur(input["sigma"].as_f64().expect("sigma") as f32),
                other => panic!("operation {other}"),
            };
            // sharp gives whatever it lays a picture over an alpha channel
            let ours = if op == "composite" { ours.into_rgba() } else { ours };
            assert_eq!((Some(ours.width), Some(ours.height), Some(ours.channels)), (output.width, output.height, output.channels), "{line}");
            if let Some(hash) = &output.sha256 {
                assert_eq!(&sha256(&ours.data), hash, "{line}");
            }
            if let Some(pixels) = &output.pixels {
                let theirs = hex(pixels);
                let worst = largest_difference(&ours.data, &theirs);
                match op {
                    // libvips's own arithmetic. Of all 16,777,216 colours 124 come out one level
                    // from sharp's: where the grey level falls exactly between two, by the last
                    // bit of a single-precision sum. One of them is in this noise
                    "greyscale" => {
                        let apart = ours.data.iter().zip(&theirs).filter(|(a, b)| a != b).count();
                        assert!(worst <= 1 && apart <= 1, "{line}: {apart} apart, by {worst}");
                    }
                    // sharp blends in floating point with alpha multiplied in, the whole picture
                    // and not only what is under the other: a level apart at most, and a pixel
                    // that is wholly transparent has lost its colour (the kit leaves it alone)
                    "composite" => {
                        let worst = largest_difference(&seen(&ours), &seen_bytes(&theirs, ours.channels));
                        assert!(worst <= 1, "{line}: {worst}");
                    }
                    // The same Gaussian as libvips's, which works it out in fixed point
                    _ => {
                        let theirs = Image::from_raw(ours.width, ours.height, ours.channels, theirs).expect("a picture");
                        let (psnr, ssim) = closeness(&ours, &theirs);
                        assert!(psnr >= 45.0 && ssim >= 0.995, "{line}: {psnr:.2} dB, SSIM {ssim:.5}");
                    }
                }
            }
        }
        for (op, least) in [
            ("flatten", 9),
            ("greyscale", 3),
            ("ensureAlpha", 6),
            ("removeAlpha", 3),
            ("extractChannel", 6),
            ("extract", 3),
            ("extend", 6),
            ("threshold", 6),
            ("composite", 6),
            ("blur", 4),
            ("trim", 40),
        ] {
            assert!(done.get(op).copied().unwrap_or(0) >= least, "{op}: {done:?}");
        }
    }

    #[test]
    fn finds_the_box_sharp_trims_a_picture_to() {
        let cases: Vec<Case> = serde_json::from_str(include_str!("../../tests/golden/pixels/ops.json")).expect("the golden file");
        let mut found = 0;
        for Case { input: line, output } in &cases {
            let input: Value = serde_json::from_str(line).expect("an operation");
            if input["op"] != "trim" {
                continue;
            }
            let (w, h, c) = (number(&input, "w"), number(&input, "h"), number(&input, "c"));
            let ground: Vec<u8> = input["ground"].as_array().expect("a colour").iter().map(|v| v.as_u64().expect("a level") as u8).collect();
            let mut image = Image::filled(w, h, &ground).expect("a picture");
            let [x0, y0, x1, y1] = numbers(&input, "rect");
            let (channel, strength) = (number(&input, "channel"), number(&input, "strength") as i32);
            let level = i32::from(ground[channel]);
            for y in y0..y1 {
                for x in x0..x1 {
                    image.data[(y * w + x) * c + channel] = (level + if level > 128 { -strength } else { strength }).clamp(0, 255) as u8;
                }
            }
            let ours = image.trim_box(number(&input, "threshold") as u8);
            let theirs = output.trimmed.map(|[left, top, width, height]| (left, top, width, height));
            assert_eq!(ours, theirs, "{line}");
            found += usize::from(ours.is_some());
        }
        assert!(found >= 15, "{found}");
    }

    #[test]
    fn makes_a_picture_of_raw_pixels_only_when_they_are_all_there() {
        assert!(Image::from_raw(2, 2, 3, vec![0; 12]).is_ok());
        assert!(Image::from_raw(2, 2, 3, vec![0; 11]).is_err());
        assert!(Image::from_raw(2, 2, 2, vec![0; 8]).is_err());
        assert!(Image::from_raw(0, 2, 3, vec![]).is_err());
        assert!(Image::from_raw(usize::MAX, 2, 4, vec![0; 8]).is_err());
        let filled = Image::filled(3, 2, &[1, 2, 3, 4]).expect("a picture");
        assert_eq!((filled.width, filled.height, filled.channels), (3, 2, 4));
        assert!(filled.data.as_chunks::<4>().0.iter().all(|pixel| *pixel == [1, 2, 3, 4]));
        assert!(filled.has_alpha());
        assert!(Image::filled(3, 2, &[1, 2]).is_err());
    }

    #[test]
    fn tells_whether_anything_is_transparent() {
        let mut image = Image::filled(4, 4, &[9, 9, 9, 255]).expect("a picture");
        assert!(image.is_opaque());
        assert_eq!(image.alpha(), vec![255; 16]);
        image.data[7] = 254;
        assert!(!image.is_opaque());
        assert_eq!(image.alpha()[1], 254);
        let rgb = Image::filled(4, 4, &[9, 9, 9]).expect("a picture");
        assert!(rgb.is_opaque() && !rgb.has_alpha());
        assert_eq!(rgb.alpha(), vec![255; 16]);
        assert!(rgb.channel(3).is_err());
        assert_eq!(rgb.channel(2).expect("a channel"), vec![9; 16]);
    }

    #[test]
    fn hands_back_what_needs_no_change() {
        let rgb = Image::from_raw(5, 4, 3, noise(3, 60)).expect("a picture");
        let pointer = rgb.data.as_ptr();
        // No alpha to blend, no alpha to drop, nothing to turn: the same buffer
        let same = rgb.flatten([1, 2, 3]).into_rgb().oriented(1);
        assert_eq!(same.data.as_ptr(), pointer);
        let grey = same.clone().greyscale();
        assert_eq!(grey.channels, 1);
        let pointer = grey.data.as_ptr();
        assert_eq!(grey.greyscale().data.as_ptr(), pointer);
        let rgba = same.into_rgba();
        let pointer = rgba.data.as_ptr();
        assert_eq!(rgba.into_rgba().data.as_ptr(), pointer);
    }

    #[test]
    fn lays_a_picture_over_another_cutting_off_what_falls_outside() {
        let mut under = Image::filled(6, 5, &[10, 20, 30]).expect("a picture");
        let over = Image::filled(4, 4, &[200, 100, 50, 255]).expect("a picture");
        under.composite(&over, -2, 3).expect("laid over");
        for y in 0..5 {
            for x in 0..6 {
                let covered = x < 2 && y >= 3;
                assert_eq!(under.data[(y * 6 + x) * 3..][..3], if covered { [200, 100, 50] } else { [10, 20, 30] }, "{x},{y}");
            }
        }
        // Wholly outside: nothing changes
        let before = under.clone();
        under.composite(&over, 6, 0).expect("laid over");
        under.composite(&over, 0, -4).expect("laid over");
        under.composite(&over, isize::MAX, isize::MIN).expect("laid over");
        assert_eq!(under, before);
        // Transparent over transparent stays transparent, and without colour
        let mut clear = Image::filled(2, 2, &[7, 7, 7, 0]).expect("a picture");
        clear.composite(&Image::filled(2, 2, &[90, 90, 90, 0]).expect("a picture"), 0, 0).expect("laid over");
        assert_eq!(clear.data, vec![0; 16]);
        // Grey pictures are not laid over each other
        let mut grey = Image::filled(2, 2, &[7]).expect("a picture");
        assert!(grey.composite(&over, 0, 0).is_err());
    }

    #[test]
    fn blurs_without_letting_colour_out_of_transparent_pixels() {
        let mut data = Vec::new();
        for i in 0..20 * 20 {
            data.extend_from_slice(if i % 20 < 10 { &[255, 0, 0, 0] } else { &[0, 0, 255, 255] });
        }
        let blurred = Image::from_raw(20, 20, 4, data).expect("a picture").blur(2.0);
        for pixel in blurred.data.as_chunks::<4>().0.iter().filter(|pixel| pixel[3] > 0) {
            assert!(pixel[0] <= 2 && pixel[2] >= 253, "{pixel:?}");
        }
        assert!(blurred.data.as_chunks::<4>().0.iter().any(|pixel| pixel[3] > 0 && pixel[3] < 255));
        // No blur at all hands the picture back as it is
        let image = Image::from_raw(5, 4, 3, noise(3, 60)).expect("a picture");
        assert_eq!(image.blur(0.0), image);
        assert_eq!(image.blur(f32::NAN), image);
        // One colour stays that colour
        assert_eq!(Image::filled(9, 7, &[40, 50, 60]).expect("a picture").blur(3.0).data, [40, 50, 60].repeat(63));
    }

    #[test]
    fn finds_nothing_to_trim_in_a_picture_of_one_colour() {
        assert_eq!(Image::filled(9, 7, &[40, 50, 60]).expect("a picture").trim_box(10), None);
        let mut image = Image::filled(9, 7, &[40, 50, 60, 255]).expect("a picture");
        image.data[(3 * 9 + 4) * 4 + 3] = 0;
        assert_eq!(image.trim_box(10), Some((4, 3, 1, 1)));
    }
}

mod encoding {
    use super::*;

    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Settings {
        file: String,
        format: String,
        quality: Option<u8>,
        alpha_quality: Option<u8>,
        effort: Option<u8>,
        compression_level: Option<u8>,
    }

    #[derive(Deserialize)]
    struct Encoded {
        bytes: usize,
        psnr: Option<f64>,
        sha256: Option<String>,
    }

    #[derive(Deserialize)]
    struct Case {
        input: Settings,
        output: Encoded,
    }

    fn cases() -> Vec<Case> {
        serde_json::from_str(include_str!("../../tests/golden/pixels/encode.json")).expect("the golden file")
    }

    #[test]
    fn writes_the_same_webp_file_as_sharp_byte_for_byte() {
        let mut same = 0;
        for Case { input, output } in cases().iter().filter(|case| case.input.format == "webp") {
            let image = decode(&file(&input.file)).expect("a picture");
            let ours = encode_webp(&image, input.quality.expect("quality"), input.alpha_quality.expect("alpha quality"), input.effort.expect("effort"))
                .expect("a WebP file");
            assert_eq!(ours.len(), output.bytes, "{} effort {:?}", input.file, input.effort);
            assert_eq!(Some(sha256(&ours)), output.sha256, "{} effort {:?}", input.file, input.effort);
            same += 1;
        }
        // Cut-outs and opaque pictures, at both of the service's efforts
        assert_eq!(same, 8);
    }

    #[test]
    fn writes_png_that_reads_back_the_same_in_fewer_bytes_than_sharp() {
        let mut written = 0;
        for Case { input, output } in cases().iter().filter(|case| case.input.format == "png") {
            let image = decode(&file(&input.file)).expect("a picture");
            let level = input.compression_level.expect("a level");
            let ours = encode_png(&image, level).expect("a PNG file");
            assert_eq!(decode(&ours).expect("a picture"), image, "{} level {level}", input.file);
            assert!(ours.len() <= output.bytes, "{} level {level}: {} bytes, sharp {}", input.file, ours.len(), output.bytes);
            written += 1;
        }
        assert_eq!(written, 8);
    }

    #[test]
    fn writes_png_at_every_level_and_of_grey_pictures() {
        let image = decode(&file("files/rgba.png")).expect("a picture");
        let sizes: Vec<usize> = (0..=9)
            .map(|level| {
                let encoded = encode_png(&image, level).expect("a PNG file");
                assert_eq!(decode(&encoded).expect("a picture"), image, "level {level}");
                encoded.len()
            })
            .collect();
        // Not compressed at all, then smaller
        assert!(sizes[0] > image.data.len());
        assert!(sizes[1] < sizes[0] / 4 && sizes[6] < sizes[1] && sizes[9] <= sizes[6], "{sizes:?}");
        let grey = Image::from_raw(image.width, image.height, 1, image.alpha()).expect("a picture");
        // A grey PNG is read back as RGB, as sharp hands it out
        assert_eq!(decode(&encode_png(&grey, 6).expect("a PNG file")).expect("a picture"), grey.into_rgb());
    }

    /// The encoder is the one sharp links and is set up the same: the scans are sharp's.
    /// The file is 8 bytes shorter (its tables share their segments) and decodes to the
    /// pixels sharp's file decodes to, which is what the same PSNR to nine places says.
    #[test]
    fn writes_the_jpeg_sharp_writes_with_mozjpeg_in_eight_bytes_fewer() {
        let mut written = 0;
        for Case { input, output } in cases().iter().filter(|case| case.input.format == "jpeg") {
            let image = decode(&file(&input.file)).expect("a picture");
            let ours = encode_jpeg(&image, input.quality.expect("quality")).expect("a JPEG file");
            let back = decode(&ours).expect("a picture");
            let (ours_psnr, theirs_psnr) = (psnr(&back.data, &image.data), output.psnr.expect("sharp's PSNR"));
            assert_eq!(ours.len() + 8, output.bytes, "{}", input.file);
            assert!((ours_psnr - theirs_psnr).abs() < 1e-9, "{}: {ours_psnr} dB, sharp {theirs_psnr}", input.file);
            assert_eq!(metadata(&ours).expect("a head").format, Format::Jpeg);
            // As sharp's file: no JFIF segment, the tables first
            assert_eq!(ours[..4], [0xFF, 0xD8, 0xFF, 0xDB], "{}", input.file);
            written += 1;
        }
        assert_eq!(written, 2);
        // No transparency in JPEG: the alpha channel is dropped (the same file as of the
        // picture without it); grey stays grey
        let cut = decode(&file("files/rgba.png")).expect("a picture");
        let jpeg = encode_jpeg(&cut, 86).expect("a JPEG file");
        assert_eq!(decode(&jpeg).expect("a picture").channels, 3);
        assert_eq!(jpeg, encode_jpeg(&cut.clone().into_rgb(), 86).expect("a JPEG file"));
        let grey = Image::from_raw(cut.width, cut.height, 1, cut.alpha()).expect("a picture");
        let back = decode(&encode_jpeg(&grey, 86).expect("a JPEG file")).expect("a picture");
        assert!(psnr(&back.data, &grey.clone().into_rgb().data) > 30.0);
        // A side too long for the format is an error, not a crash
        let wide = Image::filled(70_000, 1, &[0, 0, 0]).expect("a picture");
        assert!(encode_jpeg(&wide, 86).is_err());
    }

    /// The encoder is sharp's (libaom) and is set up as sharp's: the file shows the picture
    /// at least as well as sharp's does (PSNR against the picture, both on white, to a
    /// tenth of a decibel) in sharp's bytes, the container's 30 and a per cent or two. More
    /// pictures and sizes are measured by tools/bench/pixels-quality.cjs.
    #[test]
    fn writes_avif_in_about_the_bytes_of_sharp_that_shows_the_picture_as_well() {
        let mut written = 0;
        for Case { input, output } in cases().iter().filter(|case| case.input.format == "avif") {
            let image = decode(&file(&input.file)).expect("a picture");
            let ours = encode_avif(&image, input.quality.expect("quality"), input.effort.expect("effort")).expect("an AVIF file");
            let meta = metadata(&ours).expect("a head");
            assert_eq!((meta.format, meta.width, meta.height, meta.has_alpha), (Format::Avif, image.width, image.height, image.has_alpha()), "{}", input.file);
            assert!(
                ours.len() <= output.bytes + output.bytes / 50 + 30 && ours.len() * 100 >= output.bytes * 98,
                "{}: {} bytes, sharp {}",
                input.file,
                ours.len(),
                output.bytes
            );
            let white = [255, 255, 255];
            let (ours_psnr, theirs_psnr) =
                (psnr(&decode(&ours).expect("a picture").flatten(white).data, &image.clone().flatten(white).data), output.psnr.expect("sharp's PSNR"));
            // 49.06 dB in 4342 bytes where sharp has 48.99 in 4281; 43.76 in 1096 where sharp has 43.77 in 1067.
            // No worse than sharp's, then, and not another picture either: a newer libaom than the
            // one built in (3.15 through LIB_AOM_STATIC_LIB_PATH) shows the first at 49.19 dB
            assert!(ours_psnr > theirs_psnr - 0.1 && ours_psnr < theirs_psnr + 0.5, "{}: {ours_psnr:.2} dB, sharp {theirs_psnr:.2}", input.file);
            // The same picture gives the same file
            assert_eq!(ours, encode_avif(&image, input.quality.expect("quality"), input.effort.expect("effort")).expect("an AVIF file"));
            written += 1;
        }
        assert_eq!(written, 2);
    }

    #[test]
    fn spends_more_bytes_on_more_quality() {
        let image = decode(&file("files/rgb.png")).expect("a picture");
        let webp = |quality| encode_webp(&image, quality, 95, 4).expect("a WebP file");
        let (low, high) = (webp(30), webp(95));
        assert!(low.len() < high.len());
        let close = |encoded: &[u8]| psnr(&decode(encoded).expect("a picture").data, &image.data);
        assert!(close(&low) < close(&high));
        assert!(close(&high) > 33.0, "{}", close(&high));
        let jpeg = |quality| encode_jpeg(&image, quality).expect("a JPEG file");
        assert!(jpeg(40).len() < jpeg(95).len());
        assert!(close(&jpeg(40)) < close(&jpeg(95)));
        let avif = |quality| encode_avif(&image, quality, 0).expect("an AVIF file").len();
        assert!(avif(30) < avif(90));
        // A grey picture is written as its colour picture would be
        let grey = image.clone().greyscale();
        assert_eq!(decode(&encode_webp(&grey, 85, 95, 4).expect("a WebP file")).expect("a picture").channels, 3);
    }
}

mod measuring {
    use super::*;

    #[test]
    fn measures_identical_pictures_as_identical() {
        let a = noise(5, 32 * 24 * 3);
        assert_eq!(psnr(&a, &a), f64::INFINITY);
        assert_eq!(ssim(&a, &a, 32, 24, 3), 1.0);
    }

    #[test]
    fn measures_psnr_in_decibels() {
        // Every sample one level off: 10 log10(255^2) dB
        let a = vec![100u8; 3000];
        let b = vec![101u8; 3000];
        assert!((psnr(&a, &b) - 48.1308).abs() < 1e-3);
        // Ten levels off: 20 dB less
        assert!((psnr(&a, &vec![110u8; 3000]) - 28.1308).abs() < 1e-3);
    }

    #[test]
    fn measures_lost_structure_as_worse_than_a_shift_of_brightness() {
        let (w, h) = (48, 48);
        let picture: Vec<u8> = (0..w * h).map(|i| if (i % w / 4 + i / w / 4) % 2 == 0 { 60 } else { 190 }).collect();
        let brighter: Vec<u8> = picture.iter().map(|&v| v + 6).collect();
        let flat = vec![125u8; w * h];
        let (shifted, lost) = (ssim(&picture, &brighter, w, h, 1), ssim(&picture, &flat, w, h, 1));
        assert!(shifted > 0.98, "{shifted}");
        assert!(lost < 0.2, "{lost}");
        // Smaller than a window, and not a whole number of windows
        assert_eq!(ssim(&picture[..15], &picture[..15], 5, 3, 1), 1.0);
        assert!(ssim(&picture[..w * 13], &flat[..w * 13], w, 13, 1) < 0.3);
    }
}
