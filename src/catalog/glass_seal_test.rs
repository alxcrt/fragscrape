//! Tests of the glass repair: the Jest tests of glassSeal.ts, scene for scene, and the
//! whole masks the TypeScript makes of the scenes in tests/golden/glass_seal.

use std::borrow::Cow;

use serde::Deserialize;

use super::seal_glass;

use crate::catalog::synthetic_test as synthetic;

const SIZE: usize = 240;
type Colour = [f64; 3];
const WHITE: Colour = [255.0, 255.0, 255.0];
const GOLD: Colour = [190.0, 150.0, 100.0];
const LIQUID: Colour = [240.0, 225.0, 150.0];
const GLASS: Colour = [247.0, 247.0, 247.0];

fn grey(v: f64) -> Colour {
    [v, v, v]
}

/// Clear glass as a photo shows it: light plays in it, so its grey is uneven.
fn glassy(x: usize, _y: usize) -> Colour {
    grey(249.0 - (x % 40) as f64 * 0.6)
}

/// A colour for every pixel of a rectangle: one colour, or a function of the pixel's place.
trait Paint {
    fn at(&self, x: usize, y: usize) -> Colour;
}

impl Paint for Colour {
    fn at(&self, _x: usize, _y: usize) -> Colour {
        *self
    }
}

impl<F: Fn(usize, usize) -> Colour> Paint for F {
    fn at(&self, x: usize, y: usize) -> Colour {
        self(x, y)
    }
}

/// A white studio photo and the model's mask for it, drawn with rectangles (x1 and y1 are exclusive).
struct Scene {
    rgba: Vec<u8>,
    matte: Vec<u8>,
}

fn scene() -> Scene {
    Scene { rgba: vec![255; SIZE * SIZE * 4], matte: vec![0; SIZE * SIZE] }
}

impl Scene {
    /// Paint the photo; `alpha` also sets the model's mask there.
    fn paint(mut self, x0: usize, y0: usize, x1: usize, y1: usize, colour: impl Paint, alpha: Option<u8>) -> Self {
        for y in y0..y1 {
            for x in x0..x1 {
                let p = y * SIZE + x;
                let c = colour.at(x, y);
                // A Buffer keeps the whole part of a number
                self.rgba[p * 4] = c[0] as u8;
                self.rgba[p * 4 + 1] = c[1] as u8;
                self.rgba[p * 4 + 2] = c[2] as u8;
                if let Some(alpha) = alpha {
                    self.matte[p] = alpha;
                }
            }
        }
        self
    }

    /// Set the model's mask only.
    fn mask(mut self, x0: usize, y0: usize, x1: usize, y1: usize, alpha: u8) -> Self {
        for y in y0..y1 {
            for x in x0..x1 {
                self.matte[y * SIZE + x] = alpha;
            }
        }
        self
    }

    /// JPEG noise all over the background, as in a photo that is not a clean studio shot.
    fn noisy(mut self) -> Self {
        for p in 0..SIZE * SIZE {
            if self.matte[p] != 0 || self.rgba[p * 4] != 255 || self.rgba[p * 4 + 1] != 255 {
                continue;
            }
            let v = (255 - ((p * 7 + (p / SIZE) * 13) % 5)) as u8;
            self.rgba[p * 4..p * 4 + 3].fill(v);
        }
        self
    }

    fn run(&self) -> Cow<'_, [u8]> {
        seal_glass(&self.matte, SIZE, SIZE, &self.rgba)
    }
}

fn at(mask: &[u8], x: usize, y: usize) -> u8 {
    mask[y * SIZE + x]
}

/// A bottle like the one this repair was written for: gold cap and label, and a heavy base
/// of slightly grey glass that runs to the bottom edge of the photo, darker towards its end.
fn bottle_with_glass_base() -> Scene {
    scene()
        .paint(100, 10, 140, 40, GOLD, Some(255))
        .paint(80, 40, 160, 140, GOLD, Some(255))
        .paint(80, 140, 160, 240, |_x: usize, y: usize| if y < 230 { GLASS } else { grey(247.0 - (y as f64 - 229.0) * 4.0) }, Some(255))
        .paint(80, 140, 82, 240, grey(215.0), Some(255))
        .paint(158, 140, 160, 240, grey(215.0), Some(255))
}

/// A body of clear glass under a gold cap, with a window in it that the model left out.
fn clear_body() -> Scene {
    scene().paint(100, 10, 140, 40, GOLD, Some(255)).paint(60, 40, 180, 220, grey(240.0), Some(255))
}

/// Two pillars of clear glass joined by a bar at the top: what lies between them is inside the product.
fn gate() -> Scene {
    scene().paint(60, 40, 180, 50, grey(240.0), Some(255)).paint(60, 50, 70, 220, grey(240.0), Some(255)).paint(170, 50, 180, 220, grey(240.0), Some(255))
}

mod pieces_of_glass_the_photo_shows {
    use super::*;

    #[test]
    fn restores_a_piece_of_the_base_the_model_left_out_up_to_the_edge_of_the_photo() {
        let scene = bottle_with_glass_base().mask(105, 200, 135, 240, 0);
        let out = scene.run();
        assert_eq!(at(&out, 120, 205), 255);
        assert_eq!(at(&out, 120, 239), 255);
        assert_eq!(at(&out, 106, 220), 255);
        // nothing else moves
        assert_eq!(at(&out, 20, 220), 0);
        assert_eq!(at(&out, 120, 100), 255);
    }

    #[test]
    fn needs_a_clean_background_to_read_a_few_grey_levels_as_glass() {
        let scene = bottle_with_glass_base().mask(105, 200, 135, 240, 0).noisy();
        assert_eq!(at(&scene.run(), 120, 220), 0);
    }

    #[test]
    fn restores_glass_seen_inside_the_product_and_leaves_a_drop_shadow_seen_through_a_gap() {
        let glass = clear_body().paint(100, 100, 140, 140, glassy, Some(0));
        assert_eq!(at(&glass.run(), 120, 120), 255);
        // a shadow drawn into the photo is one even grey
        let shadow = clear_body().paint(100, 100, 140, 140, grey(232.0), Some(0));
        assert_eq!(at(&shadow.run(), 120, 120), 0);
    }

    #[test]
    fn leaves_a_speck_alone_too_small_to_judge() {
        let scene = clear_body().paint(100, 100, 106, 106, |x: usize, _y: usize| grey(if x.is_multiple_of(3) { 225.0 } else { 245.0 }), Some(0));
        assert_eq!(at(&scene.run(), 103, 103), 0);
    }

    #[test]
    fn wants_clear_glass_around_the_piece_the_same_piece_in_a_gold_body_stays_out() {
        let scene = scene().paint(60, 40, 180, 220, GOLD, Some(255)).paint(100, 100, 140, 140, glassy, Some(0));
        assert_eq!(at(&scene.run(), 120, 120), 0);
    }

    #[test]
    fn leaves_alone_what_does_not_touch_the_product_even_between_its_parts() {
        // glass with its own outline, standing free between the pillars
        let scene = gate().paint(100, 100, 140, 140, grey(200.0), Some(0)).paint(102, 102, 138, 138, glassy, Some(0));
        assert_eq!(at(&scene.run(), 120, 120), 0);
    }

    #[test]
    fn leaves_a_shadow_that_fades_into_the_background() {
        // under the bar, between the pillars: darkest at the bar, gone 40 px further down
        let scene = gate().paint(70, 50, 170, 90, |_x: usize, y: usize| grey(225.0 + ((y as f64 - 50.0) * 0.65).floor()), Some(0));
        let out = scene.run();
        assert_eq!(at(&out, 120, 60), 0);
        assert_eq!(at(&out, 120, 85), 0);
    }

    #[test]
    fn leaves_alone_what_lies_in_a_hollow_of_the_side_or_below_the_product_whatever_it_looks_like() {
        let scene = scene()
            .paint(60, 20, 180, 40, grey(240.0), Some(255)) // wide cap
            .paint(110, 40, 130, 70, grey(240.0), Some(255)) // neck
            .paint(60, 70, 180, 220, grey(240.0), Some(255)) // body
            // next to the neck, under the cap: as glassy and as sharply outlined as glass, but
            // the product is on one side of it only
            .paint(80, 40, 110, 70, glassy, Some(0))
            .paint(80, 40, 82, 70, grey(200.0), Some(0))
            // on the floor
            .paint(70, 220, 170, 232, glassy, Some(0))
            .paint(70, 230, 170, 232, grey(200.0), Some(0));
        let out = scene.run();
        assert_eq!(at(&out, 95, 55), 0);
        assert_eq!(at(&out, 120, 225), 0);
    }

    #[test]
    fn restores_nothing_where_only_a_part_of_the_missing_glass_is_inside_the_product() {
        // glass runs on below the walls the model kept, too light to show a line where they
        // end: restoring the part between the walls would end in a straight cut
        let scene = scene()
            .paint(60, 40, 180, 160, grey(240.0), Some(255))
            .paint(60, 160, 180, 220, |x: usize, _y: usize| grey(250.0 - (x % 6) as f64), Some(0))
            .mask(60, 160, 66, 190, 255)
            .mask(174, 160, 180, 190, 255);
        let out = scene.run();
        assert_eq!(at(&out, 120, 175), 0);
        assert_eq!(at(&out, 120, 205), 0);
    }

    #[test]
    fn takes_darker_glass_for_glass_only_in_the_base_between_the_walls() {
        // a thick base bends the light into dark lines: a third of this glass is dark
        let lined = |x: usize, y: usize| if x % 6 < 2 { grey(150.0) } else { glassy(x, y) };
        let base = scene().paint(70, 60, 170, 180, LIQUID, Some(255)).paint(70, 180, 170, 220, grey(245.0), Some(255)).paint(76, 180, 164, 216, lined, Some(0));
        assert_eq!(at(&base.run(), 120, 200), 255);
        let higher = clear_body().paint(100, 60, 140, 100, lined, Some(0));
        assert_eq!(at(&higher.run(), 120, 80), 0);
    }
}

mod the_inside_of_a_base_as_white_as_the_background {
    use super::*;

    /// Liquid above; below it a base with glass walls and a white inside that the model left out.
    fn base(walls_to: usize) -> Scene {
        scene().paint(70, 60, 170, 180, LIQUID, Some(255)).paint(70, 180, 170, 220, WHITE, Some(0)).paint(70, 180, 76, walls_to, grey(245.0), Some(255)).paint(
            164,
            180,
            170,
            walls_to,
            grey(245.0),
            Some(255),
        )
    }

    #[test]
    fn is_restored_with_its_floor_when_the_photo_closes_it_with_an_outline() {
        let scene = base(220).paint(76, 214, 164, 218, grey(245.0), Some(0)).paint(76, 218, 164, 220, grey(160.0), Some(0));
        let out = scene.run();
        assert_eq!(at(&out, 120, 200), 255);
        assert_eq!(at(&out, 120, 216), 255);
        assert_eq!(at(&out, 120, 219), 255);
        assert_eq!(at(&out, 120, 225), 0);
    }

    #[test]
    fn is_restored_when_the_outline_lies_just_below_the_walls_the_model_kept() {
        let scene = base(214).paint(70, 214, 170, 216, grey(160.0), Some(0));
        assert_eq!(at(&scene.run(), 120, 200), 255);
    }

    #[test]
    fn is_restored_when_the_model_kept_the_outline_around_it_on_any_background() {
        let scene = base(220).paint(76, 216, 164, 220, grey(200.0), Some(255)).noisy();
        assert_eq!(at(&scene.run(), 120, 200), 255);
    }

    #[test]
    fn stays_open_when_nothing_in_the_photo_closes_it() {
        assert_eq!(at(&base(220).run(), 120, 200), 0);
    }
}

mod a_plain_surface_the_model_gave_up_in_the_middle_of {
    use super::*;

    const PALE: Colour = [253.0, 253.0, 253.0];

    /// A bottle of pale liquid, outlined all round, with a bite out of its upper half that
    /// reaches the top: the model's mask ends in the middle of the liquid, and where the
    /// bite meets the background the photo still draws the bottle's outline.
    fn bitten(outline: impl Fn(usize) -> Colour + Copy) -> Scene {
        scene()
            .paint(100, 10, 140, 40, GOLD, Some(255))
            .paint(60, 40, 180, 220, PALE, Some(255))
            .paint(60, 40, 64, 220, grey(200.0), Some(255))
            .paint(176, 40, 180, 220, grey(200.0), Some(255))
            .paint(60, 216, 180, 220, grey(200.0), Some(255))
            .paint(60, 40, 180, 44, move |_x: usize, y: usize| outline(y), Some(255))
            .paint(140, 40, 174, 110, move |_x: usize, y: usize| if y < 44 { outline(y) } else { PALE }, Some(0))
    }

    fn drawn(_y: usize) -> Colour {
        grey(200.0)
    }

    #[test]
    fn is_restored_up_to_the_outline_the_photo_closes_it_with() {
        let scene = bitten(drawn);
        let out = scene.run();
        assert_eq!(at(&out, 157, 75), 255);
        assert_eq!(at(&out, 157, 41), 255);
        // nothing else moves
        assert_eq!(at(&out, 157, 30), 0);
        assert_eq!(at(&out, 30, 75), 0);
    }

    #[test]
    fn is_told_from_a_real_gap_by_the_edge_the_photo_shows_where_the_gap_meets_the_product() {
        // the same bite, but the photo draws a line around it: an opening in the bottle
        let scene = bitten(drawn)
            .paint(140, 44, 142, 110, grey(215.0), Some(255))
            .paint(172, 44, 174, 110, grey(215.0), Some(255))
            .paint(140, 108, 174, 110, grey(215.0), Some(255))
            .mask(142, 44, 172, 108, 0);
        assert_eq!(at(&scene.run(), 157, 75), 0);
    }

    #[test]
    fn needs_most_of_nothing_a_seam_along_a_small_part_of_its_edge_is_not_enough() {
        // a line on three of its four sides; only the wall side is plain
        let scene = bitten(drawn).paint(140, 44, 142, 110, grey(215.0), Some(255)).paint(140, 108, 174, 110, grey(215.0), Some(255)).mask(142, 44, 174, 108, 0);
        assert_eq!(at(&scene.run(), 157, 75), 0);
    }

    #[test]
    fn is_restored_when_a_small_photo_draws_the_outline_softly_a_few_pixels_in() {
        let soft = |y: usize| if y < 42 { grey(249.0) } else { grey(215.0) };
        assert_eq!(at(&bitten(soft).run(), 157, 75), 255);
    }

    #[test]
    fn stays_open_when_nothing_closes_it_towards_the_background() {
        let scene = bitten(|_y| WHITE);
        assert_eq!(at(&scene.run(), 157, 75), 0);
    }

    #[test]
    fn does_not_make_the_repair_look_further_for_an_outline_anywhere_else() {
        // glass between two pillars, darker than it is, so the photo shows an edge all round;
        // it ends below in a line: judged as before, by the outline at its very edge
        fn piece(line: impl Fn(usize) -> Colour) -> Scene {
            scene()
                .paint(60, 40, 180, 50, grey(215.0), Some(255))
                .paint(60, 50, 70, 220, grey(215.0), Some(255))
                .paint(170, 50, 180, 220, grey(215.0), Some(255))
                .paint(70, 50, 170, 100, glassy, Some(0))
                .paint(70, 96, 170, 100, |_x: usize, y: usize| line(y), Some(0))
        }
        assert_eq!(at(&piece(|_y| grey(215.0)).run(), 120, 70), 255);
        assert_eq!(at(&piece(|y| if y < 98 { grey(215.0) } else { grey(249.0) }).run(), 120, 70), 0);
    }
}

mod real_gaps {
    use super::*;

    #[test]
    fn keeps_a_hollow_stopper_framed_by_clear_glass_a_wide_hole_high_up() {
        let scene = scene().paint(100, 10, 140, 50, grey(245.0), Some(255)).paint(110, 20, 130, 40, WHITE, Some(0)).paint(60, 50, 180, 220, LIQUID, Some(255));
        assert_eq!(at(&scene.run(), 120, 30), 0);
    }

    #[test]
    fn keeps_the_opening_of_a_clear_glass_frame_though_it_ends_in_the_base() {
        let frame = || scene().paint(60, 20, 180, 230, grey(245.0), Some(255)).paint(80, 40, 160, 215, WHITE, Some(0));
        assert_eq!(at(&frame().run(), 120, 120), 0);
        assert_eq!(at(&frame().run(), 120, 210), 0);
        assert_eq!(at(&frame().noisy().run(), 120, 120), 0);
    }

    #[test]
    fn still_fills_a_sliver_between_the_glass_outline_and_the_body() {
        let scene = scene().paint(60, 40, 180, 220, grey(240.0), Some(255)).paint(64, 60, 70, 200, WHITE, Some(0));
        assert_eq!(at(&scene.run(), 67, 130), 255);
    }

    #[test]
    fn keeps_a_gap_framed_by_metal_however_thin() {
        let scene = scene().paint(60, 40, 180, 220, GOLD, Some(255)).paint(64, 60, 70, 200, WHITE, Some(0));
        assert_eq!(at(&scene.run(), 67, 130), 0);
    }
}

mod the_haze_the_model_leaves_around_what_it_gave_up_on {
    use super::*;

    fn hazy() -> Scene {
        bottle_with_glass_base()
            .mask(80, 130, 160, 240, 200) // the model fading out over the base and the label's last rows...
            .mask(105, 200, 135, 240, 0) // ...before it gives up
    }

    #[test]
    fn is_made_opaque_around_a_restored_piece() {
        let scene = hazy();
        let out = scene.run();
        assert_eq!(at(&out, 120, 220), 255);
        assert_eq!(at(&out, 95, 190), 255);
        assert_eq!(at(&out, 145, 235), 255);
    }

    #[test]
    fn stays_where_it_is_the_soft_outer_edge_of_the_product_and_where_it_is_not_clear_glass() {
        let scene = hazy();
        let out = scene.run();
        assert_eq!(at(&out, 80, 190), 200);
        assert_eq!(at(&out, 159, 190), 200);
        assert_eq!(at(&out, 120, 135), 200);
    }

    #[test]
    fn stays_when_nothing_was_restored() {
        let scene = bottle_with_glass_base().mask(80, 180, 160, 240, 200);
        assert_eq!(at(&scene.run(), 120, 220), 200);
    }
}

#[test]
fn never_makes_a_pixel_more_transparent() {
    let s = bottle_with_glass_base().mask(90, 180, 150, 240, 200).mask(105, 200, 135, 240, 0);
    let before = s.matte.clone();
    let out = s.run();
    for p in 0..out.len() {
        assert!(out[p] >= before[p], "pixel {p}");
    }
    // The mask handed in is only read (the TypeScript's was a buffer that could have been written to)
    assert_eq!(s.matte, before);
}

#[test]
fn returns_the_mask_untouched_for_a_photo_that_is_not_a_white_studio_shot() {
    let s = scene().paint(0, 0, SIZE, SIZE, grey(180.0), None).paint(80, 40, 160, 220, GOLD, Some(255)).mask(100, 100, 140, 140, 0);
    let out = s.run();
    // The very mask that was handed in, not a copy of it
    assert!(matches!(out, Cow::Borrowed(_)));
    assert!(std::ptr::eq(out.as_ref(), s.matte.as_slice()));
}

// What the TypeScript tests did not cover

#[test]
fn hands_back_a_mask_with_no_product_in_it_and_a_picture_without_pixels() {
    let s = scene();
    assert!(matches!(s.run(), Cow::Borrowed(_)));
    assert!(matches!(seal_glass(&[], 0, 0, &[]), Cow::Borrowed(_)));
    assert!(matches!(seal_glass(&[], 0, 7, &[]), Cow::Borrowed(_)));
}

#[test]
fn hands_back_buffers_that_are_not_of_the_size_given() {
    let s = bottle_with_glass_base().mask(105, 200, 135, 240, 0);
    assert!(matches!(seal_glass(&s.matte, SIZE, SIZE - 1, &s.rgba), Cow::Borrowed(_)));
    assert!(matches!(seal_glass(&s.matte[1..], SIZE, SIZE, &s.rgba), Cow::Borrowed(_)));
}

#[test]
fn makes_a_new_mask_for_a_studio_photo_even_when_nothing_is_repaired() {
    let s = clear_body();
    let out = s.run();
    assert!(matches!(out, Cow::Owned(_)));
    assert_eq!(out.as_ref(), s.matte.as_slice());
}

#[derive(Deserialize)]
struct Case {
    input: synthetic::Scene,
    output: Sealed,
}

#[derive(Deserialize)]
struct Sealed {
    untouched: bool,
    changed: usize,
    sum: u64,
    sha256: String,
}

/// Every mask is the TypeScript's, byte for byte.
#[test]
fn seals_every_golden_scene_as_the_typescript_does() {
    let cases: Vec<Case> = serde_json::from_str(include_str!("../../tests/golden/glass_seal/seal_glass.json")).expect("the golden file");
    assert!(cases.len() >= 500, "{} scenes", cases.len());
    let mut wrong = Vec::new();
    for case in &cases {
        let scene = &case.input;
        let drawn = scene.draw();
        let sealed = seal_glass(&drawn.matte, scene.width, scene.height, &drawn.rgba);
        let changed = sealed.iter().zip(&drawn.matte).filter(|(a, b)| a != b).count();
        let sum: u64 = sealed.iter().map(|&v| u64::from(v)).sum();
        let untouched = matches!(sealed, Cow::Borrowed(_));
        if synthetic::sha256(&sealed) != case.output.sha256 || untouched != case.output.untouched {
            wrong.push(format!(
                "{}: {changed} pixels changed (the TypeScript: {}), sum {sum} ({}), untouched {untouched} ({})",
                scene.name, case.output.changed, case.output.sum, case.output.untouched
            ));
        }
    }
    assert!(wrong.is_empty(), "{} of {} scenes differ:\n{}", wrong.len(), cases.len(), wrong.join("\n"));
    // The scenes are worth their name only if the repair does something in many of them
    assert!(cases.iter().filter(|case| case.output.changed > 0).count() >= 100);
}
