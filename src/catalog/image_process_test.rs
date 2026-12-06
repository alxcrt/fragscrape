//! Tests of image_process: the Jest tests of tests/catalog/imageProcess.test.ts, and the
//! TypeScript's answers on synthetic photos (tools/golden/image_process.cjs).
//!
//! The arithmetic over masks is held to the bit. What goes through decoding and resampling
//! (`photo_stats`, `is_placeholder`) is held to the TypeScript's verdicts and to a tolerance
//! on its numbers: sharp and the kit resample alike, not identically.

use serde::Deserialize;

use super::*;

use crate::catalog::synthetic_test as synthetic;

/// The pictures of tests/golden/image_process/photos, rendered by sharp from the drawings
/// of the Jest tests and of tools/golden/photos.cjs.
macro_rules! photos {
    ($($name:literal),* $(,)?) => {
        &[$(($name, include_bytes!(concat!("../../tests/golden/image_process/photos/", $name)) as &[u8])),*]
    };
}

const PHOTOS: &[(&str, &[u8])] = photos![
    "bottle-800-outline.jpg",
    "bottle-800-washed.jpg",
    "bottle-500-outline.jpg",
    "bottle-1600-outline.jpg",
    "bottle-2400-outline.jpg",
    "boxed-800.jpg",
    "boxed-2400.jpg",
    "scene-800.jpg",
    "coming-soon.png",
    "coming-soon-300.jpg",
    "plain-bottle.jpg",
    "grey-400x600.png",
    "studio-amber-1200.jpg",
    "studio-clear-1000.jpg",
    "studio-rose-900x1200.jpg",
    "studio-tall-700x1400.webp",
    "studio-amber-160.jpg",
    "studio-grey.jpg",
    "cutout-rose-600.png",
    "coming-soon-cropped.webp",
    "white-200.png",
];

fn photo(name: &str) -> &'static [u8] {
    PHOTOS.iter().find(|(known, _)| *known == name).map_or_else(|| panic!("no photo {name}"), |(_, body)| *body)
}

mod white_border_ratio {
    use super::*;

    /// 20x20 white image with a red 10x10 square holding a white 4x4 centre (like a label).
    fn bottle() -> Vec<u8> {
        let w = 20;
        let mut buf = vec![255u8; w * w * 4];
        for y in 5..15 {
            for x in 5..15 {
                let i = (y * w + x) * 4;
                let label = (8..12).contains(&x) && (8..12).contains(&y);
                buf[i] = 255;
                buf[i + 1] = if label { 255 } else { 0 };
                buf[i + 2] = if label { 255 } else { 0 };
            }
        }
        buf
    }

    #[test]
    fn detects_white_studio_backgrounds() {
        assert_eq!(white_border_ratio(&bottle(), 20, 20), 1.0);
    }

    #[test]
    fn rejects_photos_with_coloured_backgrounds() {
        assert_eq!(white_border_ratio(&vec![40u8; 20 * 20 * 4], 20, 20), 0.0);
    }

    #[test]
    fn counts_nothing_in_a_picture_without_pixels() {
        assert_eq!(white_border_ratio(&[], 0, 0), 0.0);
        assert_eq!(white_border_ratio(&[], 0, 7), 0.0);
    }

    #[test]
    fn does_not_count_transparent_white() {
        // 3x3 white, the top row transparent: 5 of the 8 border pixels remain
        let mut rgba = vec![255u8; 3 * 3 * 4];
        for x in 0..3 {
            rgba[x * 4 + 3] = 0;
        }
        assert_eq!(white_border_ratio(&rgba, 3, 3), 5.0 / 8.0);
    }
}

mod refine_matte {
    use super::*;

    // 12x12 mask: outer ring background, solid bottle with a half-transparent "glass" hole in the middle
    const W: usize = 12;

    fn out() -> Vec<u8> {
        let mut mask = vec![0u8; W * W];
        for y in 2..10 {
            for x in 2..10 {
                mask[y * W + x] = 255;
            }
        }
        for y in 5..7 {
            for x in 5..7 {
                mask[y * W + x] = 90;
            }
        }
        mask[0] = 40; // faint shadow
        refine_matte(&mask, W, W, None)
    }

    #[test]
    fn removes_faint_shadows() {
        assert_eq!(out()[0], 0);
    }

    #[test]
    fn fills_half_transparent_holes_inside_the_product() {
        assert_eq!(out()[5 * W + 5], 255);
    }

    #[test]
    fn keeps_the_product_solid_and_softens_only_the_outer_edge() {
        let out = out();
        assert_eq!(out[4 * W + 4], 255);
        assert!(out[2 * W + 5] > 0);
        assert!(out[2 * W + 5] < 255);
    }

    #[test]
    fn keeps_highlights_in_a_product_cut_off_at_the_image_edge() {
        // dark cap touching the top edge, with a light highlight stripe the model left half-transparent
        let cw = 10;
        let (mut img, mut m) = (vec![255u8; cw * cw * 4], vec![0u8; cw * cw]);
        for y in 0..6 {
            for x in 3..7 {
                let i = (y * cw + x) * 4;
                let stripe = x == 5 && y < 5; // highlight ends inside the cap
                img[i..i + 3].fill(if stripe { 200 } else { 10 });
                m[y * cw + x] = if stripe { 60 } else { 255 };
            }
        }
        let res = refine_matte(&m, cw, cw, Some(&img));
        assert_eq!(res[5], 255);
        assert_eq!(res[3 * cw + 5], 255);
        assert_eq!(res[9 * cw], 0);
    }

    #[test]
    fn keeps_real_see_through_gaps_inside_the_product_transparent() {
        let cw = 10;
        let (mut img, mut m) = (vec![255u8; cw * cw * 4], vec![0u8; cw * cw]);
        for y in 1..9 {
            for x in 1..9 {
                let hole = (4..6).contains(&x) && (4..6).contains(&y);
                let i = (y * cw + x) * 4;
                if !hole {
                    img[i..i + 3].fill(30);
                    m[y * cw + x] = 255;
                }
            }
        }
        assert_eq!(refine_matte(&m, cw, cw, Some(&img))[4 * cw + 4], 0);
    }

    #[test]
    fn keeps_dark_product_pixels_the_model_hesitated_on_photo_not_on_pure_white() {
        let cw = 6;
        let (mut img, mut m) = (vec![240u8; cw * cw * 4], vec![0u8; cw * cw]);
        let i = (2 * cw + 2) * 4;
        img[i..i + 3].fill(20);
        m[2 * cw + 2] = 90;
        assert!(refine_matte(&m, cw, cw, Some(&img))[2 * cw + 2] > 100);
    }

    #[test]
    fn outlines_products_on_pure_white_from_the_photo_including_clear_glass() {
        // 32x32 pure white photo: a bottle (dark liquid + clear glass wall the model misses) and a stray speck
        let cw = 32;
        let (mut img, mut m) = (vec![255u8; cw * cw * 4], vec![0u8; cw * cw]);
        let mut set = |x: usize, y: usize, v: u8, mv: u8| {
            let i = (y * cw + x) * 4;
            img[i..i + 3].fill(v);
            m[y * cw + x] = mv;
        };
        for y in 10..22 {
            for x in 10..22 {
                set(x, y, 235, 0); // clear glass, model sees nothing
            }
        }
        for y in 13..19 {
            for x in 13..19 {
                set(x, y, 120, 255); // liquid, model sure
            }
        }
        set(28, 2, 200, 0); // JPEG speck in the background
        let out = refine_matte(&m, cw, cw, Some(&img));
        assert_eq!(out[11 * cw + 11], 255); // glass kept
        assert_eq!(out[0], 0); // background removed
        assert_eq!(out[2 * cw + 28], 0); // speck dropped
    }

    #[test]
    fn applies_the_mask_as_alpha_without_changing_colours() {
        let rgba = vec![10, 20, 30, 255, 40, 50, 60, 255];
        assert_eq!(with_alpha(rgba, &[0, 128]), [10, 20, 30, 0, 40, 50, 60, 128]);
    }

    #[test]
    fn hands_back_an_empty_mask_for_a_picture_without_pixels() {
        assert!(refine_matte(&[], 0, 0, None).is_empty());
        assert!(refine_matte(&[], 5, 0, Some(&[])).is_empty());
    }

    #[test]
    fn refines_masks_one_pixel_wide_or_high() {
        // The model's own measure, with no neighbours to either side: nothing to index out of
        assert_eq!(refine_matte(&[255], 1, 1, None), [255]);
        assert_eq!(refine_matte(&[0, 255, 255, 255, 0], 5, 1, None), [0, 128, 255, 128, 0]);
        assert_eq!(refine_matte(&[0, 255, 255, 255, 0], 1, 5, Some(&[255; 20])), refine_matte(&[0, 255, 255, 255, 0], 5, 1, Some(&[255; 20])));
    }
}

mod photo_stats_and_second_photo_is_better {
    use super::*;

    /// White square photo with a bottle: dark cap and label; the glass has an outline or none.
    fn bottle(size: usize, outline: bool) -> &'static [u8] {
        photo(&format!("bottle-{size}-{}.jpg", if outline { "outline" } else { "washed" }))
    }

    fn stats(size: usize, outline: bool) -> PhotoStats {
        photo_stats(bottle(size, outline)).expect("a picture that reads").expect("a product")
    }

    /// The same bottle, smaller, in front of its box: a white box with a grey outline and lettering.
    fn boxed(size: usize) -> &'static [u8] {
        photo(&format!("boxed-{size}.jpg"))
    }

    #[test]
    fn measures_the_product_size_and_how_complete_its_silhouette_is() {
        let clear = stats(800, true);
        let washed = stats(800, false);
        assert!(clear.product > 600.0);
        assert!(clear.solid > 0.8);
        // Without an outline only the cap and label remain
        assert!(washed.solid < 0.6);
    }

    #[test]
    fn replaces_a_washed_out_photo_but_keeps_a_fine_one() {
        let clear = stats(800, true);
        let washed = stats(800, false);
        assert!(second_photo_is_better(&washed, &clear, 1440.0));
        assert!(!second_photo_is_better(&clear, &washed, 1440.0));
        assert!(!second_photo_is_better(&clear, &clear, 1440.0));
    }

    #[test]
    fn takes_a_much_sharper_copy_of_the_same_photo_up_to_what_the_largest_size_shows() {
        let small = stats(500, true);
        let large = stats(1600, true);
        assert!(second_photo_is_better(&small, &large, 1440.0));
        assert!(!second_photo_is_better(&large, &small, 1440.0));
        // Both already exceed the largest output: nothing to gain
        let big = |product: f64| PhotoStats { product, solid: 0.8, aspect: 0.5, plain: 1.0 };
        assert!(!second_photo_is_better(&big(2000.0), &big(6000.0), 1440.0));
    }

    #[test]
    fn measures_the_shape_of_the_product_and_whether_the_photo_is_a_studio_shot() {
        let lone = stats(800, true);
        assert!(lone.aspect > 0.5);
        assert!(lone.aspect < 0.6);
        assert_eq!(lone.plain, 1.0);
        let in_box = photo_stats(boxed(800)).expect("a picture that reads").expect("a product");
        assert!(in_box.aspect > 0.7);
        // On a table in front of a wall: much of the photo's edge is not one background colour
        let scene = photo_stats(photo("scene-800.jpg")).expect("a picture that reads").expect("a product");
        assert!(scene.plain < 0.8);
    }

    #[test]
    fn keeps_the_first_photo_when_the_second_shows_the_bottle_in_front_of_its_box_however_large() {
        let first = stats(500, true);
        let in_box = photo_stats(boxed(2400)).expect("a picture that reads").expect("a product");
        // Larger and more solid by the old measure: the box made the "product"
        assert!(in_box.product > 1.5 * first.product);
        assert!(!second_photo_is_better(&first, &in_box, 1440.0));
        // The same bottle alone, as large, still wins
        assert!(second_photo_is_better(&first, &stats(2400, true), 1440.0));
    }

    #[test]
    fn keeps_the_first_photo_when_the_second_is_not_a_studio_shot() {
        let first = PhotoStats { product: 700.0, solid: 0.85, aspect: 0.45, plain: 0.88 };
        assert!(!second_photo_is_better(&first, &PhotoStats { product: 2000.0, solid: 0.85, aspect: 0.45, plain: 0.6 }, 1440.0));
        assert!(second_photo_is_better(&first, &PhotoStats { product: 2000.0, solid: 0.85, aspect: 0.45, plain: 0.95 }, 1440.0));
        // Neither is a studio shot: the plainer of the two may still win
        assert!(second_photo_is_better(&PhotoStats { plain: 0.5, ..first }, &PhotoStats { product: 2000.0, solid: 0.85, aspect: 0.45, plain: 0.6 }, 1440.0));
    }

    #[test]
    fn lets_a_narrower_second_photo_through_the_first_may_be_the_one_with_the_box() {
        let first = PhotoStats { product: 700.0, solid: 0.9, aspect: 0.8, plain: 0.9 };
        assert!(second_photo_is_better(&first, &PhotoStats { product: 2000.0, solid: 0.85, aspect: 0.45, plain: 1.0 }, 1440.0));
    }

    #[test]
    fn finds_no_product_in_a_picture_of_one_colour() {
        assert_eq!(photo_stats(photo("grey-400x600.png")).expect("a picture that reads"), None);
        assert_eq!(photo_stats(photo("white-200.png")).expect("a picture that reads"), None);
    }

    #[test]
    fn refuses_what_is_not_a_picture() {
        assert!(photo_stats(b"<html>not found</html>").is_err());
        assert!(photo_stats(&[]).is_err());
        // A photo cut short on the way
        let whole = photo("bottle-800-outline.jpg");
        assert!(photo_stats(&whole[..200]).is_err());
    }
}

mod is_placeholder {
    use super::*;

    #[test]
    fn recognises_the_graphic_also_shrunk_and_recompressed() {
        assert!(is_placeholder(photo("coming-soon.png")).expect("a picture that reads"));
        assert!(is_placeholder(photo("coming-soon-300.jpg")).expect("a picture that reads"));
    }

    #[test]
    fn takes_a_bottle_photo_or_a_plain_grey_picture_for_what_it_is() {
        assert!(!is_placeholder(photo("plain-bottle.jpg")).expect("a picture that reads"));
        assert!(!is_placeholder(photo("grey-400x600.png")).expect("a picture that reads"));
    }

    #[test]
    fn refuses_what_is_not_a_picture() {
        assert!(is_placeholder(b"<html>not found</html>").is_err());
        assert!(is_placeholder(&[]).is_err());
    }

    #[test]
    fn carries_the_typescripts_thumbnail_of_the_graphic() {
        #[derive(Deserialize)]
        struct Case {
            output: Vec<u8>,
        }
        let cases: Vec<Case> = serde_json::from_str(include_str!("../../tests/golden/image_process/placeholder.json")).expect("the golden file");
        assert_eq!(cases[0].output, PLACEHOLDER);
    }
}

mod golden {
    use super::*;

    /// A number as JavaScript prints it, read to the last bit.
    fn number(text: &str) -> f64 {
        text.parse().unwrap_or_else(|_| panic!("a number: {text}"))
    }

    #[derive(Deserialize)]
    struct Mask {
        sum: u64,
        solid: usize,
        sha256: String,
    }

    impl Mask {
        fn holds(&self, mask: &[u8], what: &str, scene: &str) {
            assert_eq!(mask.iter().map(|&v| u64::from(v)).sum::<u64>(), self.sum, "{what} of {scene}: sum");
            assert_eq!(mask.iter().filter(|&&v| v == 255).count(), self.solid, "{what} of {scene}: solid pixels");
            assert_eq!(synthetic::sha256(mask), self.sha256, "{what} of {scene}");
        }
    }

    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Mattes {
        white_border: String,
        white_border_cut: String,
        with_alpha: String,
        refined: Mask,
        refined_without_photo: Mask,
    }

    #[derive(Deserialize)]
    struct MatteCase {
        input: synthetic::Scene,
        output: Mattes,
    }

    #[test]
    fn refines_every_golden_mask_as_the_typescript_does() {
        let cases: Vec<MatteCase> = serde_json::from_str(include_str!("../../tests/golden/image_process/matte.json")).expect("the golden file");
        assert!(cases.len() >= 500, "{} cases", cases.len());
        let (mut studio, mut changed_by_photo) = (0, 0);
        for MatteCase { input: scene, output } in &cases {
            let synthetic::Drawn { rgba, matte } = scene.draw();
            let (width, height) = (scene.width, scene.height);
            assert_eq!(white_border_ratio(&rgba, width, height), number(&output.white_border), "white border of {}", scene.name);
            output.refined.holds(&refine_matte(&matte, width, height, Some(&rgba)), "refined mask", &scene.name);
            output.refined_without_photo.holds(&refine_matte(&matte, width, height, None), "mask refined without the photo", &scene.name);
            studio += usize::from(width * height > 0 && pure_white_border_ratio(&rgba, width, height) >= 0.5);
            changed_by_photo += usize::from(output.refined.sha256 != output.refined_without_photo.sha256);
            let cut = with_alpha(rgba, &matte);
            assert_eq!(synthetic::sha256(&cut), output.with_alpha, "cut-out of {}", scene.name);
            assert_eq!(white_border_ratio(&cut, width, height), number(&output.white_border_cut), "white border of the cut-out of {}", scene.name);
        }
        // Both ways of refining are well covered: the photo's own outline and the model's
        assert!(studio >= 100 && cases.len() - studio >= 100, "{studio} studio photos of {}", cases.len());
        assert!(changed_by_photo >= 400, "{changed_by_photo}");
    }

    #[derive(Deserialize)]
    struct PairCase {
        input: String,
        output: bool,
    }

    #[test]
    fn chooses_between_every_golden_pair_of_photos_as_the_typescript_does() {
        let cases: Vec<PairCase> = serde_json::from_str(include_str!("../../tests/golden/image_process/second_photo.json")).expect("the golden file");
        assert!(cases.len() >= 1000, "{} cases", cases.len());
        let mut better = 0;
        for case in &cases {
            let n: Vec<f64> = case.input.split(' ').map(number).collect();
            let [first, second] = [0, 4].map(|at| PhotoStats { product: n[at], solid: n[at + 1], aspect: n[at + 2], plain: n[at + 3] });
            assert_eq!(second_photo_is_better(&first, &second, n[8]), case.output, "{}", case.input);
            better += usize::from(case.output);
        }
        assert!(better >= 150 && cases.len() - better >= 150, "{better} better of {}", cases.len());
    }

    #[derive(Deserialize)]
    struct Stats {
        product: f64,
        solid: f64,
        aspect: f64,
        plain: f64,
    }

    #[derive(Deserialize)]
    struct Measured {
        width: usize,
        height: usize,
        stats: Option<Stats>,
        placeholder: bool,
        difference: f64,
    }

    #[derive(Deserialize)]
    struct PhotoCase {
        input: String,
        output: Measured,
    }

    /// sharp and the kit decode and resample alike, not identically: a silhouette measured on
    /// a 256-pixel thumbnail may gain or lose a pixel of its outline (a whole column of one,
    /// for the WebP photo, which sharp shrinks with libwebp's own scaler and the kit with
    /// Lanczos). These bounds are what that allows; another kernel, a missing flatten or a
    /// grid shifted by half a pixel breaks them.
    #[test]
    fn measures_the_golden_photos_as_the_typescript_does() {
        let cases: Vec<PhotoCase> = serde_json::from_str(include_str!("../../tests/golden/image_process/photos.json")).expect("the golden file");
        assert_eq!(cases.len(), PHOTOS.len());
        let mut wrong = Vec::new();
        for PhotoCase { input: name, output: theirs } in &cases {
            let body = photo(name);
            let meta = pixels::metadata(body).expect("a picture that reads");
            assert_eq!((meta.width, meta.height), (theirs.width, theirs.height), "{name}");
            let ours = photo_stats(body).expect("a picture that reads");
            match (&ours, &theirs.stats) {
                (None, None) => {}
                (Some(ours), Some(theirs)) => {
                    // One pixel of the thumbnail stands for this many of the photo
                    let pixel = meta.width.max(meta.height) as f64 / 256.0;
                    let mut held = |what: &str, ours: f64, theirs: f64, within: f64| {
                        if (ours - theirs).abs() > within {
                            wrong.push(format!("{name}: {what} {ours} for {theirs}"));
                        }
                    };
                    held("product", ours.product, theirs.product, pixel.max(1.0));
                    held("solid", ours.solid, theirs.solid, 0.035);
                    held("aspect", ours.aspect, theirs.aspect, 0.01);
                    held("plain", ours.plain, theirs.plain, 0.01);
                }
                _ => wrong.push(format!("{name}: {ours:?}, the TypeScript {}", if theirs.stats.is_some() { "found a product" } else { "found none" })),
            }
            let difference = placeholder_difference(body).expect("a picture that reads");
            if is_placeholder(body).expect("a picture that reads") != theirs.placeholder {
                wrong.push(format!("{name}: placeholder {}", !theirs.placeholder));
            }
            if (difference - theirs.difference).abs() > 0.75 {
                wrong.push(format!("{name}: difference {difference} for {}", theirs.difference));
            }
        }
        assert!(wrong.is_empty(), "{wrong:#?}");
    }
}
