//! The Jest tests of tests/catalog/imageVariant.test.ts, and the TypeScript's answers to
//! many more wishes and pictures (tools/golden/image_variant.cjs).
//!
//! The pictures the Jest tests draw with sharp are the files that script wrote with the
//! same calls (tests/golden/image_variant/files/).

use serde::Deserialize;

use super::*;
use crate::errors::ErrorKind;
use crate::pixels::{Image, decode, decode_rgba, metadata, psnr, ssim};

fn golden(name: &str) -> Vec<u8> {
    let path = format!("{}/tests/golden/{name}", env!("CARGO_MANIFEST_DIR"));
    std::fs::read(&path).unwrap_or_else(|err| panic!("{path}: {err}"))
}

/// A 400 x 400 cut-out: a red bottle 100 wide and 320 tall, transparent around it.
fn cutout() -> Vec<u8> {
    golden("image_variant/files/jest-cutout-400.webp")
}

const BOX: ImageBounds = ImageBounds { x: 0.25, y: 0.1, w: 0.25, h: 0.8 };

/// What an image file is: its size, its format, whether it has transparency.
fn size_of(image: &[u8]) -> (usize, usize, pixels::Format, bool) {
    let meta = metadata(image).expect("a picture");
    (meta.width, meta.height, meta.format, meta.has_alpha)
}

/// The query string of some parameters, as a browser writes it.
fn query_of(parameters: &[(&str, &str)]) -> String {
    parameters.iter().map(|(name, value)| format!("{name}={}", js::encode_uri_component(value))).collect::<Vec<_>>().join("&")
}

fn ask_as(parameters: &[(&str, &str)], extension: &str) -> Result<Option<Variant>> {
    parse_variant(Query::new(&query_of(parameters)), extension)
}

fn ask(parameters: &[(&str, &str)]) -> Result<Option<Variant>> {
    ask_as(parameters, "webp")
}

fn variant(parameters: &[(&str, &str)], extension: &str) -> Variant {
    ask_as(parameters, extension).expect("a wish that can be read").expect("a made image")
}

fn error(parameters: &[(&str, &str)], extension: &str) -> String {
    let err = ask_as(parameters, extension).expect_err("a wish that cannot be read");
    assert!(err.is(ErrorKind::Validation) && err.status() == Some(400), "{err:?}");
    err.message().to_owned()
}

mod what_an_image_url_asks_for {
    use super::*;

    #[test]
    fn is_the_stored_image_when_nothing_is_asked() {
        assert_eq!(ask(&[]), Ok(None));
        assert_eq!(ask(&[("size", "large"), ("v", "7"), ("t", "1795830000"), ("pending", "1")]), Ok(None));
        // padding and a square fit change nothing by themselves
        assert_eq!(ask(&[("fit", "square"), ("pad", "10")]), Ok(None));
    }

    #[test]
    fn reads_the_crop_the_width_the_margin_the_background_and_the_format() {
        assert_eq!(variant(&[("fit", "trim")], "webp"), Variant { width: 240, trim: true, pad: 0.0, bg: None, format: Format::Webp });
        let xl = variant(&[("trim", "1"), ("size", "xl")], "webp");
        assert_eq!((xl.width, xl.trim), (1440, true));
        assert_eq!(
            variant(&[("fit", "trim"), ("w", "500"), ("pad", "7.5"), ("bg", "F5F2EC")], "avif"),
            Variant { width: 640, trim: true, pad: 7.5, bg: Some("f5f2ec".into()), format: Format::Avif }
        );
        let png = variant(&[("bg", "abc")], "png");
        assert_eq!((png.bg.as_deref(), png.format, png.trim), (Some("aabbcc"), Format::Png, false));
        // a JPEG cannot be transparent
        let jpg = variant(&[], "jpg");
        assert_eq!((jpg.format, jpg.bg.as_deref(), jpg.width), (Format::Jpg, Some("ffffff"), 240));
        let wide = variant(&[("w", "720")], "webp");
        assert_eq!((wide.width, wide.trim, wide.format), (720, false, Format::Webp));
    }

    #[test]
    fn rounds_a_width_up_to_the_next_of_a_fixed_set_so_one_perfume_has_few_different_images() {
        assert_eq!([1, 96, 97, 250, 721, 1440, 5000].map(snap_width), [96, 96, 160, 320, 960, 1440, 1440]);
    }

    #[test]
    fn says_what_is_wrong_with_a_parameter() {
        assert!(error(&[("w", "big")], "webp").contains("w must"));
        assert!(error(&[("w", "0")], "webp").contains("w must"));
        assert!(error(&[("fit", "cover")], "webp").contains("fit must"));
        assert!(error(&[("fit", "trim"), ("pad", "40")], "webp").contains("pad must"));
        assert!(error(&[("bg", "red")], "webp").contains("bg must"));
        assert!(error(&[], "gif").contains("format"));
    }

    #[test]
    fn names_each_variant_differently() {
        let keys: Vec<String> = [
            variant(&[("fit", "trim")], "webp"),
            variant(&[("fit", "trim"), ("w", "480")], "webp"),
            variant(&[("fit", "trim"), ("pad", "5")], "webp"),
            variant(&[("fit", "trim"), ("bg", "fff")], "webp"),
            variant(&[("fit", "trim")], "avif"),
            variant(&[("w", "240")], "webp"),
        ]
        .iter()
        .map(variant_key)
        .collect();
        assert_eq!(keys.iter().collect::<std::collections::HashSet<_>>().len(), keys.len());
    }

    #[derive(Deserialize)]
    struct Wish {
        query: String,
        extension: String,
    }

    #[derive(Deserialize)]
    struct Read {
        width: u32,
        trim: bool,
        pad: f64,
        bg: Option<String>,
        format: String,
    }

    #[derive(Deserialize)]
    struct Answer {
        error: Option<String>,
        variant: Option<Read>,
        key: Option<String>,
    }

    #[derive(Deserialize)]
    struct Case {
        input: Wish,
        output: Answer,
    }

    #[test]
    fn reads_every_golden_wish_and_names_it_as_the_typescript_does() {
        let cases: Vec<Case> = serde_json::from_str(include_str!("../../tests/golden/image_variant/parse.json")).expect("the golden file");
        assert!(cases.len() >= 1500);
        let (mut wrong, mut stored, mut made) = (0, 0, 0);
        for Case { input: Wish { query, extension }, output } in &cases {
            let what = format!("?{query} as .{extension}");
            match (parse_variant(Query::new(query), extension), &output.error, &output.variant) {
                (Err(err), Some(message), _) => {
                    assert_eq!(err.message(), message, "{what}");
                    assert!(err.is(ErrorKind::Validation), "{what}");
                    wrong += 1;
                }
                (Ok(None), None, None) => stored += 1,
                (Ok(Some(ours)), None, Some(theirs)) => {
                    assert_eq!(
                        (ours.width, ours.trim, ours.pad, ours.bg.as_deref(), ours.format.name()),
                        (theirs.width, theirs.trim, theirs.pad, theirs.bg.as_deref(), theirs.format.as_str()),
                        "{what}"
                    );
                    assert_eq!(Some(variant_key(&ours)), output.key, "{what}");
                    made += 1;
                }
                (ours, _, _) => panic!("{what}: {ours:?}, the TypeScript {:?} {:?}", output.error, output.key),
            }
        }
        assert!(wrong >= 300 && stored >= 50 && made >= 800, "{wrong} {stored} {made}");
    }

    #[test]
    fn snaps_every_golden_width_as_the_typescript_does() {
        #[derive(Deserialize)]
        struct Case {
            input: u32,
            output: u32,
        }
        let cases: Vec<Case> = serde_json::from_str(include_str!("../../tests/golden/image_variant/snap.json")).expect("the golden file");
        assert!(cases.len() >= 35);
        for Case { input, output } in cases {
            assert_eq!(snap_width(input), output, "{input}");
        }
    }

    #[test]
    fn knows_the_formats_by_their_extensions_and_how_each_is_sent() {
        assert_eq!(
            ["webp", "avif", "png", "jpg", "jpeg", "JPEG", "WebP"].map(Format::of_extension).map(|format| format.map(Format::name)),
            [Some("webp"), Some("avif"), Some("png"), Some("jpg"), Some("jpg"), Some("jpg"), Some("webp")]
        );
        assert_eq!(["gif", "", " webp", "webp ", "jp", "jpegs"].map(Format::of_extension), [None; 6]);
        assert_eq!([Format::Webp, Format::Avif, Format::Png, Format::Jpg].map(Format::content_type), ["image/webp", "image/avif", "image/png", "image/jpeg"]);
    }

    /// In the TypeScript the formats and the sizes are looked up in plain objects, where
    /// `constructor` and `toString` are found too (the functions every object has): an
    /// image "of format constructor" was then made as WebP under a key that names a
    /// function. Here such a name is what it is: no format, no size.
    #[test]
    fn takes_the_name_of_something_every_javascript_object_has_for_no_format_and_no_size() {
        for name in ["constructor", "toString", "__proto__", "hasOwnProperty", "valueOf"] {
            assert_eq!(error(&[("fit", "trim")], name), "Unknown image format");
            assert_eq!(variant(&[("fit", "trim"), ("size", name)], "webp").width, 240);
        }
    }

    #[test]
    fn writes_the_margin_into_a_key_as_javascript_prints_the_number() {
        let key = |pad: &str| variant_key(&variant(&[("fit", "trim"), ("pad", pad)], "png"));
        assert_eq!(
            [key("0"), key("0.0"), key("5"), key("05"), key("7.5"), key("25.0"), key("0.5")],
            ["png-240-trim", "png-240-trim", "png-240-trim-p5", "png-240-trim-p5", "png-240-trim-p7.5", "png-240-trim-p25", "png-240-trim-p0.5"]
        );
        assert_eq!(variant_key(&Variant { width: 96, trim: false, pad: f64::NAN, bg: Some(String::new()), format: Format::Jpg }), "jpg-96");
    }
}

mod a_made_to_order_image {
    use super::*;

    #[test]
    fn is_the_bottle_alone_when_trimmed_to_fit_the_width_asked_for() {
        let out = render_variant(&cutout(), &variant(&[("fit", "trim")], "webp"), Some(&BOX)).expect("an image");
        let (width, height, format, _) = size_of(&out);
        assert_eq!((width, height, format), (75, 240, pixels::Format::Webp));
    }

    #[test]
    fn is_never_enlarged_beyond_what_is_stored() {
        let out = render_variant(&cutout(), &variant(&[("fit", "trim"), ("size", "xl")], "webp"), Some(&BOX)).expect("an image");
        let (width, height, ..) = size_of(&out);
        assert_eq!((width, height), (100, 320));
    }

    #[test]
    fn gets_a_margin_in_percent_of_the_bottles_longer_side() {
        let out = render_variant(&cutout(), &variant(&[("fit", "trim"), ("size", "xl"), ("pad", "10")], "webp"), Some(&BOX)).expect("an image");
        let (width, height, ..) = size_of(&out);
        assert_eq!((width, height), (164, 384));
        // the margin is transparent
        let data = decode_rgba(&out).expect("a picture").data;
        assert_eq!(data[3], 0);
    }

    #[test]
    fn keeps_the_photos_square_framing_when_not_trimmed() {
        let out = render_variant(&cutout(), &variant(&[("w", "96")], "webp"), None).expect("an image");
        let (width, height, ..) = size_of(&out);
        assert_eq!((width, height), (96, 96));
    }

    #[test]
    fn comes_on_a_background_colour_and_as_jpeg_png_or_avif() {
        let jpg =
            render_variant(&cutout(), &variant(&[("fit", "trim"), ("pad", "10"), ("size", "xl"), ("bg", "00ff00")], "jpg"), Some(&BOX)).expect("an image");
        let (width, _, format, alpha) = size_of(&jpg);
        assert_eq!((format, alpha, width), (pixels::Format::Jpeg, false, 164));
        let corner = decode(&jpg).expect("a picture").data;
        assert!(corner[0] < 40);
        assert!(corner[1] > 215);
        assert_eq!(size_of(&render_variant(&cutout(), &variant(&[("fit", "trim")], "png"), Some(&BOX)).expect("an image")).2, pixels::Format::Png);
        // sharp calls the file a "heif": an AVIF is one
        assert_eq!(size_of(&render_variant(&cutout(), &variant(&[("fit", "trim")], "avif"), Some(&BOX)).expect("an image")).2, pixels::Format::Avif);
    }

    #[test]
    fn is_left_uncropped_when_the_bottles_box_is_not_known() {
        let out = render_variant(&cutout(), &variant(&[("fit", "trim"), ("size", "xl")], "webp"), None).expect("an image");
        let (width, height, ..) = size_of(&out);
        assert_eq!((width, height), (400, 400));
    }

    #[derive(Deserialize)]
    struct Wish {
        source: String,
        query: String,
        extension: String,
        #[serde(rename = "box")]
        bounds: Option<ImageBounds>,
    }

    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Made {
        width: usize,
        height: usize,
        format: String,
        has_alpha: bool,
        bytes: usize,
        file: String,
    }

    #[derive(Deserialize)]
    struct Case {
        input: Wish,
        output: Made,
    }

    /// PSNR and SSIM of two pictures as they show: on white, and by their transparency.
    fn closeness(ours: &Image, theirs: &Image) -> (f64, f64) {
        let measure = |a: &Image, b: &Image| (psnr(&a.data, &b.data), ssim(&a.data, &b.data, a.width, a.height, a.channels));
        if ours.channels != 4 {
            return measure(ours, theirs);
        }
        let alpha = |image: &Image| Image::from_raw(image.width, image.height, 1, image.alpha()).expect("a picture");
        let (shown, mask) = (measure(&ours.clone().flatten([255, 255, 255]), &theirs.clone().flatten([255, 255, 255])), measure(&alpha(ours), &alpha(theirs)));
        (shown.0.min(mask.0), shown.1.min(mask.1))
    }

    /// Every image is the size, the format and as transparent as sharp's, and no larger a
    /// file to speak of. Where no resampling is needed, or libwebp does it while decoding
    /// (an image that is not trimmed, made from a WebP), the pixels are sharp's own. Where
    /// the kit's resampler does it, they are held to how close they are: it places a hard
    /// edge a few hundredths of a pixel from where libvips's places it, which is up to 40
    /// levels in the pixels of that edge when the image is hardly made smaller, and no more
    /// than a level or two elsewhere.
    #[test]
    fn makes_every_golden_image_as_sharp_makes_it() {
        let cases: Vec<Case> = serde_json::from_str(include_str!("../../tests/golden/image_variant/render.json")).expect("the golden file");
        assert_eq!(cases.len(), 40);
        let (mut same, mut close, mut avif) = (0, 0, 0);
        for Case { input, output } in &cases {
            let what = format!("{} ?{} as .{}", input.source, input.query, input.extension);
            let wish = parse_variant(Query::new(&input.query), &input.extension).expect("a wish").expect("a made image");
            let ours = render_variant(&golden(&input.source), &wish, input.bounds.as_ref()).unwrap_or_else(|err| panic!("{what}: {err}"));
            let (width, height, format, alpha) = size_of(&ours);
            let format = match format {
                pixels::Format::Avif => "heif",
                pixels::Format::Jpeg => "jpeg",
                pixels::Format::Png => "png",
                pixels::Format::Webp => "webp",
                pixels::Format::Gif => "gif",
            };
            assert_eq!((width, height, format), (output.width, output.height, output.format.as_str()), "{what}");
            let bytes = ours.len() as f64 / output.bytes as f64;
            if wish.format == Format::Avif {
                // Where nothing is transparent sharp's file has an alpha plane all the same;
                // libavif leaves it out, and a third of so small a file with it
                assert!(!alpha || output.has_alpha, "{what}");
                assert!((0.6..=1.2).contains(&bytes), "{what}: {bytes:.2} of sharp's bytes");
                let (ours, theirs) =
                    (decode(&ours).expect("our picture"), decode(&golden(&format!("image_variant/{}", output.file))).expect("sharp's picture"));
                let (psnr, ssim) = closeness(&ours.into_rgba(), &theirs.into_rgba());
                // Two files of the same encoder at the same settings: the same picture where
                // the same pixels went in, 37 to 52 dB apart where the resampler differs
                assert!(psnr >= 36.0 && ssim >= 0.99, "{what}: {psnr:.2} dB, SSIM {ssim:.5}");
                avif += 1;
                continue;
            }
            assert_eq!(alpha, output.has_alpha, "{what}");
            assert!(bytes <= 1.1, "{what}: {bytes:.2} of sharp's bytes");
            let (psnr, ssim) =
                closeness(&decode(&ours).expect("our picture"), &decode(&golden(&format!("image_variant/{}", output.file))).expect("sharp's picture"));
            if psnr.is_infinite() {
                same += 1;
            } else {
                // 35 to 61 dB
                assert!(psnr >= 34.0 && ssim >= 0.98, "{what}: {psnr:.2} dB, SSIM {ssim:.5}");
                close += 1;
            }
        }
        assert_eq!((same, close, avif), (16, 16, 8));
    }

    #[test]
    fn refuses_a_box_that_is_no_box_a_colour_that_is_none_and_what_is_no_picture() {
        let wish = variant(&[("fit", "trim")], "webp");
        let nowhere = ImageBounds { x: f64::NAN, y: 0.0, w: 1.0, h: 1.0 };
        assert_eq!(render_variant(&cutout(), &wish, Some(&nowhere)).expect_err("no image").message(), "The bottle's box is not a box");
        // A box that reaches outside the picture is cut to it
        let outside = ImageBounds { x: -1.0, y: 0.9, w: 5.0, h: 5.0 };
        assert_eq!(size_of(&render_variant(&cutout(), &variant(&[("fit", "trim"), ("size", "xl")], "webp"), Some(&outside)).expect("an image")).0, 400);
        let painted = Variant { bg: Some("red".into()), ..wish.clone() };
        assert!(render_variant(&cutout(), &painted, None).is_err());
        assert!(render_variant(b"not a picture", &wish, Some(&BOX)).is_err());
        assert!(render_variant(b"not a picture", &wish, None).is_err());
    }
}

mod the_bottles_box_in_a_plain_photo {
    use super::*;

    /// A white photo of 300 x 300 with a bottle of one dark colour, 90 x 210 at (105, 60); or without.
    fn photo(bottle: bool) -> Vec<u8> {
        golden(if bottle { "image_variant/files/jest-photo-bottle.jpg" } else { "image_variant/files/jest-photo-empty.jpg" })
    }

    /// Jest's `toBeCloseTo(expected, 1)`.
    fn close_to(value: f64, expected: f64) -> bool {
        (value - expected).abs() < 0.05
    }

    #[test]
    fn is_what_the_background_does_not_reach_from_the_edge() {
        let found = photo_box(&photo(true)).expect("a picture").expect("a box");
        assert!(close_to(found.x, 0.35), "{found:?}");
        assert!(close_to(found.y, 0.2), "{found:?}");
        assert!(close_to(found.w, 0.3), "{found:?}");
        assert!(close_to(found.h, 0.7), "{found:?}");
    }

    #[test]
    fn is_not_known_when_there_is_nothing_but_background() {
        assert_eq!(photo_box(&photo(false)), Ok(None));
    }

    /// The photo is made small by another resampler than sharp's, so a pixel at the edge
    /// of the product may fall on the other side of the tolerance: a box may differ by a
    /// pixel of the 256 a side.
    #[test]
    fn finds_the_box_in_every_golden_photo_where_the_typescript_finds_it() {
        #[derive(Deserialize)]
        struct Case {
            input: String,
            output: Option<ImageBounds>,
        }
        let cases: Vec<Case> = serde_json::from_str(include_str!("../../tests/golden/image_variant/photo_box.json")).expect("the golden file");
        assert!(cases.len() >= 30);
        let (mut same, mut near) = (0, 0);
        for Case { input, output } in &cases {
            let ours = photo_box(&golden(input)).unwrap_or_else(|err| panic!("{input}: {err}"));
            match (ours, output) {
                (None, None) => same += 1,
                (Some(ours), Some(theirs)) => {
                    let off =
                        [ours.x - theirs.x, ours.y - theirs.y, ours.w - theirs.w, ours.h - theirs.h].into_iter().fold(0.0, |most: f64, by| most.max(by.abs()));
                    assert!(off <= 0.012, "{input}: {ours:?}, the TypeScript {theirs:?}");
                    if off == 0.0 { same += 1 } else { near += 1 }
                }
                (ours, theirs) => panic!("{input}: {ours:?}, the TypeScript {theirs:?}"),
            }
        }
        assert!(same >= 25, "{same} the same, {near} a pixel off");
    }

    #[test]
    fn refuses_what_is_not_a_picture() {
        assert!(photo_box(b"<html>").is_err());
        assert!(photo_box(&[]).is_err());
    }
}

mod made_images_kept_in_memory {
    use super::*;

    #[test]
    fn are_found_again_and_the_oldest_go_first_when_memory_is_full() {
        let big = || Bytes::from(vec![0u8; 40 * 1024 * 1024]);
        remember("a", big());
        remember("b", big());
        assert!(remembered("a").is_some());
        // a third does not fit beside two: the least recently used one goes
        remember("c", big());
        assert!(remembered("b").is_none());
        assert!(remembered("a").is_some());
        assert!(remembered("c").is_some());
        remember("a", Bytes::from_static(&[0]));
        remember("c", Bytes::from_static(&[0]));
    }

    #[test]
    fn hold_one_image_under_a_key_and_none_larger_than_all_the_memory() {
        assert_eq!(remembered("a"), None);
        remember("a", Bytes::from_static(b"first"));
        remember("a", Bytes::from_static(b"second"));
        assert_eq!(remembered("a"), Some(Bytes::from_static(b"second")));
        assert_eq!(MEMORY.with_borrow(|memory| (memory.images.len(), memory.held)), (1, 6));
        // One too large for the memory is not kept, and takes everything older with it
        remember("huge", Bytes::from(vec![0u8; MEMORY_BYTES + 1]));
        assert_eq!(remembered("huge"), None);
        assert_eq!(remembered("a"), None);
        assert_eq!(MEMORY.with_borrow(|memory| (memory.images.len(), memory.held)), (0, 0));
        // Exactly the limit is kept
        remember("full", Bytes::from(vec![0u8; MEMORY_BYTES]));
        assert!(remembered("full").is_some());
        remember("one more", Bytes::from_static(&[0]));
        assert_eq!((remembered("full").is_some(), remembered("one more").is_some()), (false, true));
    }
}
