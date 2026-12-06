//! From a photo and its matte to the cut-out: trimming, bounds, compositing (imageProcess.ts).
//!
//! Helpers for cutting products out of white studio photos. The cut-out mask itself comes
//! from the AI model (imageAi.ts).
//!
//! Everything here is pure computing: the service calls it through
//! [`crate::rt::blocking`]. The arithmetic over masks is the TypeScript's, value for value.

use serde::Serialize;

use crate::errors::Result;
use crate::js;
use crate::pixels::{self, Fit, Kernel};

/// Whiteness distance treated as background white
const HARD: u8 = 18;

/// Distance from white for an RGB pixel, ignoring slight tints from JPEG noise.
#[inline]
fn distance(rgba: &[u8], p: usize) -> u8 {
    255 - rgba[p * 4].min(rgba[p * 4 + 1]).min(rgba[p * 4 + 2])
}

/// The pixels of the picture's border, in the order the TypeScript visits them (a pixel
/// of a picture one pixel wide or high is visited twice, and counts twice).
fn border(width: usize, height: usize) -> impl Iterator<Item = usize> {
    let rows = (0..width).flat_map(move |x| [x, (height - 1) * width + x]);
    let columns = (1..height.saturating_sub(1)).flat_map(move |y| [y * width, y * width + width - 1]);
    rows.chain(columns)
}

/// Share of border pixels that are near-white: only those images get their background removed.
pub fn white_border_ratio(rgba: &[u8], width: usize, height: usize) -> f64 {
    if width == 0 || height == 0 {
        return 0.0;
    }
    let (mut white, mut total) = (0usize, 0usize);
    for p in border(width, height) {
        total += 1;
        if distance(rgba, p) <= HARD && rgba[p * 4 + 3] > 0 {
            white += 1;
        }
    }
    if total != 0 { white as f64 / total as f64 } else { 0.0 }
}

fn smoothstep(x: f64, lo: f64, hi: f64) -> f64 {
    let t = ((x - lo) / (hi - lo)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Turn the model's soft mask into a clean cut-out mask (one byte per pixel):
/// 1. Contrast curve: faint shadows and haze become transparent, the product solid.
///    Clearly dark pixels are kept solid (the model can hesitate on glossy black).
/// 2. Fill holes: everything inside the bottle's outline is solid, so clear glass the
///    model left half-transparent does not let the page background show through.
///    "Outside" grows only from border pixels that are clearly background (transparent
///    to the model and white in the photo), so a product cut off at the image edge
///    (e.g. a cap touching the top) keeps its highlights.
/// 3. Soft 1 px trim of the outer edge, which removes the white fringe from the photo.
///
/// No colour un-mixing: dividing by small alpha values amplified JPEG noise into speckles.
/// Photos on pure white use the photo's own outline instead (studio matte).
///
/// `rgba` is the photo at the mask's size, when there is one.
pub fn refine_matte(matte: &[u8], width: usize, height: usize, rgba: Option<&[u8]>) -> Vec<u8> {
    if width == 0 || height == 0 {
        return Vec::new();
    }
    match rgba {
        Some(rgba) if pure_white_border_ratio(rgba, width, height) >= 0.5 => studio_matte(matte, width, height, rgba),
        _ => model_matte(matte, width, height, rgba),
    }
}

/// Photos cut out on pure white: the background is within this of 255
const PURE: u8 = 4;
/// px: breaks in faint outlines narrower than ~2x this are sealed
const SEAL: usize = 3;

/// Box dilation of a binary mask with the given radius, in O(n).
fn dilate(mask: &[u8], width: usize, height: usize, r: usize) -> Vec<u8> {
    let mut tmp = vec![0u8; mask.len()];
    for (from, to) in mask.chunks_exact(width).zip(tmp.chunks_exact_mut(width)) {
        let mut count: u32 = from[..r.min(width)].iter().map(|&v| u32::from(v)).sum();
        for x in 0..width {
            if x + r < width {
                count += u32::from(from[x + r]);
            }
            if x > r {
                count -= u32::from(from[x - r - 1]);
            }
            to[x] = u8::from(count > 0);
        }
    }
    let mut out = vec![0u8; mask.len()];
    let mut counts = vec![0u32; width];
    for row in tmp.chunks_exact(width).take(r.min(height)) {
        counts.iter_mut().zip(row).for_each(|(count, &v)| *count += u32::from(v));
    }
    for y in 0..height {
        if y + r < height {
            counts.iter_mut().zip(&tmp[(y + r) * width..]).for_each(|(count, &v)| *count += u32::from(v));
        }
        if y > r {
            counts.iter_mut().zip(&tmp[(y - r - 1) * width..]).for_each(|(count, &v)| *count -= u32::from(v));
        }
        out[y * width..(y + 1) * width].iter_mut().zip(&counts).for_each(|(to, &count)| *to = u8::from(count > 0));
    }
    out
}

fn pure_white_border_ratio(rgba: &[u8], width: usize, height: usize) -> f64 {
    let (mut white, mut total) = (0usize, 0usize);
    for p in border(width, height) {
        total += 1;
        if distance(rgba, p) <= PURE {
            white += 1;
        }
    }
    if total != 0 { white as f64 / total as f64 } else { 0.0 }
}

/// The four neighbours of a pixel that lie inside the picture.
#[inline]
fn neighbours(p: usize, width: usize, n: usize, mut visit: impl FnMut(usize)) {
    let x = p % width;
    if x > 0 {
        visit(p - 1);
    }
    if x < width - 1 {
        visit(p + 1);
    }
    if p >= width {
        visit(p - width);
    }
    if p < n - width {
        visit(p + width);
    }
}

/// The pixels of the border from which a flood starts, in the TypeScript's order.
fn seeds(width: usize, height: usize) -> impl Iterator<Item = usize> {
    let rows = (0..width).flat_map(move |x| [x, (height - 1) * width + x]);
    let columns = (0..height).flat_map(move |y| [y * width, y * width + width - 1]);
    rows.chain(columns)
}

/// Studio photos on pure white: the photo itself outlines the product more precisely
/// than the model, especially clear glass (slightly grey, never pure white).
/// - outside = pure white connected to the border
/// - product = everything else that is connected to what the model sees as product
///   (drops stray JPEG specks in the background)
/// - enclosed pure-white areas the model is sure are background stay transparent (ring caps)
/// - anti-aliased outline from the pixel's distance to white
fn studio_matte(matte: &[u8], width: usize, height: usize, rgba: &[u8]) -> Vec<u8> {
    let n = width * height;
    let dist: Vec<u8> = (0..n).map(|p| distance(rgba, p)).collect();

    // Morphological closing: thicken the product's outline before the flood so small breaks
    // in faint glass outlines are sealed, then give the margin back to the white background.
    // The model's view helps where the photo has no outline at all (very clear glass walls)
    let non_white: Vec<u8> = (0..n).map(|p| u8::from(dist[p] > PURE || matte[p] > 80)).collect();
    let barrier = dilate(&non_white, width, height, SEAL);
    drop(non_white);

    let mut outside = vec![0u8; n];
    let mut queue: Vec<u32> = Vec::with_capacity(n);
    for p in seeds(width, height) {
        if outside[p] == 0 && barrier[p] == 0 {
            outside[p] = 1;
            queue.push(p as u32);
        }
    }
    let mut head = 0;
    while head < queue.len() {
        let p = queue[head] as usize;
        head += 1;
        neighbours(p, width, n, |q| {
            if outside[q] == 0 && barrier[q] == 0 {
                outside[q] = 1;
                queue.push(q as u32);
            }
        });
    }
    drop(barrier);
    // Grow back over the sealing margin, through background white only
    let mut frontier: Vec<u32> = (0..n).filter(|&p| outside[p] != 0).map(|p| p as u32).collect();
    for _ in 0..=SEAL {
        let mut next = Vec::new();
        for &p in &frontier {
            neighbours(p as usize, width, n, |q| {
                if outside[q] == 0 && dist[q] <= PURE {
                    outside[q] = 1;
                    next.push(q as u32);
                }
            });
        }
        frontier = next;
    }

    // Keep only regions connected to the model's product (strong matte), drop specks
    let mut keep = vec![0u8; n];
    queue.clear();
    for p in 0..n {
        if outside[p] == 0 && matte[p] > 128 {
            keep[p] = 1;
            queue.push(p as u32);
        }
    }
    let mut head = 0;
    while head < queue.len() {
        let p = queue[head] as usize;
        head += 1;
        neighbours(p, width, n, |q| {
            if keep[q] == 0 && outside[q] == 0 {
                keep[q] = 1;
                queue.push(q as u32);
            }
        });
    }

    let mut out = vec![0u8; n];
    for p in 0..n {
        if keep[p] == 0 {
            continue;
        }
        if dist[p] <= PURE && matte[p] < 20 {
            continue; // real see-through gap
        }
        let mut edge = false;
        neighbours(p, width, n, |q| edge |= keep[q] == 0);
        out[p] = if edge {
            js::round(255.0 * smoothstep(f64::from(dist[p]), f64::from(PURE), f64::from(PURE) + 24.0).max(f64::from(matte[p]) / 255.0)) as u8
        } else {
            255
        };
    }
    out
}

fn model_matte(matte: &[u8], width: usize, height: usize, rgba: Option<&[u8]>) -> Vec<u8> {
    let n = width * height;
    // The TypeScript keeps these in a Float32Array: every value is rounded to 32 bits when
    // it is stored, and compared and combined as a 64-bit number when it is read
    let mut a: Vec<f32> = (0..n)
        .map(|p| {
            let mut v = smoothstep(f64::from(matte[p]) / 255.0, 0.25, 0.75) as f32;
            // On a white studio background, clearly dark pixels are product even where the model
            // hesitates (glossy black caps); light shadows stay below this range
            if let Some(rgba) = rgba {
                v = f64::from(v).max(smoothstep(f64::from(distance(rgba, p)), 70.0, 120.0)) as f32;
            }
            v
        })
        .collect();

    let mut outside = vec![0u8; n];
    let mut queue: Vec<u32> = Vec::with_capacity(n);
    for p in seeds(width, height) {
        if f64::from(a[p]) > 0.02 {
            continue;
        }
        if rgba.is_some_and(|rgba| distance(rgba, p) > HARD) {
            continue;
        }
        if outside[p] == 0 && f64::from(a[p]) < 0.5 {
            outside[p] = 1;
            queue.push(p as u32);
        }
    }
    let mut head = 0;
    while head < queue.len() {
        let p = queue[head] as usize;
        head += 1;
        neighbours(p, width, n, |q| {
            if outside[q] == 0 && f64::from(a[q]) < 0.5 {
                outside[q] = 1;
                queue.push(q as u32);
            }
        });
    }
    for p in 0..n {
        if outside[p] != 0 {
            continue;
        }
        let mut edge = false;
        neighbours(p, width, n, |q| edge |= outside[q] != 0);
        // Real see-through gaps (ring caps, a stiletto arch) are white and the model is sure
        // they are background: leave those transparent
        let real_gap = matte[p] < 20 && rgba.is_none_or(|rgba| distance(rgba, p) <= HARD);
        if !edge && !real_gap {
            a[p] = 1.0;
        }
    }

    // The smallest of each pixel and its eight neighbours: first along the rows, then
    // along the columns (the smallest of nine is the smallest of three smallest of three)
    let mut along_rows = vec![0f32; n];
    for (from, to) in a.chunks_exact(width).zip(along_rows.chunks_exact_mut(width)) {
        for x in 0..width {
            let mut min = from[x];
            if x > 0 {
                min = min.min(from[x - 1]);
            }
            if x + 1 < width {
                min = min.min(from[x + 1]);
            }
            to[x] = min;
        }
    }
    let mut out = vec![0u8; n];
    for y in 0..height {
        for x in 0..width {
            let p = y * width + x;
            let mut min = along_rows[p].min(1.0);
            if y > 0 {
                min = min.min(along_rows[p - width]);
            }
            if y + 1 < height {
                min = min.min(along_rows[p + width]);
            }
            out[p] = js::round(255.0 * (0.5 * f64::from(a[p]) + 0.5 * f64::from(min))) as u8;
        }
    }
    out
}

/// Set the alpha channel of an RGBA image from a one-byte-per-pixel mask. The picture is
/// changed in place and handed back: the TypeScript copied it, and never used the
/// original again.
pub fn with_alpha(mut rgba: Vec<u8>, mask: &[u8]) -> Vec<u8> {
    rgba.as_chunks_mut::<4>().0.iter_mut().zip(mask).for_each(|(pixel, &alpha)| pixel[3] = alpha);
    rgba
}

/// What a studio photo shows of its product.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct PhotoStats {
    /// Longest side of the product, in pixels of the original photo
    pub product: f64,
    /// Share of the product's bounding box covered by its silhouette (outline and everything inside it)
    pub solid: f64,
    /// Width over height of the product's bounding box
    pub aspect: f64,
    /// Share of the photo's edge that is its background colour: about 1 for a product on a
    /// studio background, low for a scene or for a product that runs off the photo
    pub plain: f64,
}

const STATS_SIZE: usize = 256;
const STATS_TOLERANCE: u8 = 10;

/// How large and how readable the product is in a studio photo; `None` when nothing in
/// it stands out from its background.
/// The silhouette is everything the background (the border colour) cannot reach from the
/// edge of the photo. Overexposed clear glass has no outline, so the background floods
/// into the bottle and its silhouette shrinks to the cap and label: a low `solid`.
///
/// An error is a picture that cannot be read.
pub fn photo_stats(image: &[u8]) -> Result<Option<PhotoStats>> {
    let meta = pixels::metadata(image)?;
    // A large JPEG comes out of its decoder at a fraction of its size, as with sharp
    let small = pixels::decode_for_resize(image, STATS_SIZE, STATS_SIZE, Fit::Inside)?.flatten([255, 255, 255]).resize_inside(
        STATS_SIZE,
        STATS_SIZE,
        false,
        Kernel::Lanczos3,
    )?;
    let (w, h) = (small.width, small.height);
    let scale = meta.width.max(meta.height) as f64 / w.max(h) as f64;
    Ok(stats_of(&small.data, w, h, scale))
}

/// What the background of a small photo cannot reach from its edge: the product's
/// silhouette, by its box (first and last column and row) and its area in pixels.
pub(super) struct Silhouette {
    pub min_x: usize,
    pub min_y: usize,
    pub max_x: usize,
    pub max_y: usize,
    pub area: usize,
    /// How many of the border's pixels are background
    pub plain: usize,
    /// How many pixels the border has (as the TypeScript counts them)
    pub edge: usize,
}

/// The silhouette in a photo given as RGB pixels: the background is the colour in the
/// middle of the border's colours (channel by channel), a pixel is background when no
/// channel is further than `tolerance` from it, and the background floods in from the
/// border. `None` when it reaches everything.
pub(super) fn silhouette(data: &[u8], w: usize, h: usize, tolerance: u8) -> Option<Silhouette> {
    let n = w * h;
    let edge: Vec<usize> = border(w, h).collect();
    let mut bg = [0u8; 3];
    for (c, median) in bg.iter_mut().enumerate() {
        let mut values: Vec<u8> = edge.iter().map(|&p| data[p * 3 + c]).collect();
        values.sort_unstable();
        *median = values[values.len() >> 1];
    }
    let is_background = |p: usize| data[p * 3].abs_diff(bg[0]).max(data[p * 3 + 1].abs_diff(bg[1])).max(data[p * 3 + 2].abs_diff(bg[2])) <= tolerance;
    let plain = edge.iter().filter(|&&p| is_background(p)).count();
    let mut reached = vec![0u8; n];
    let mut queue: Vec<u32> = Vec::with_capacity(n);
    for p in seeds(w, h) {
        if reached[p] == 0 && is_background(p) {
            reached[p] = 1;
            queue.push(p as u32);
        }
    }
    let mut head = 0;
    while head < queue.len() {
        let p = queue[head] as usize;
        head += 1;
        neighbours(p, w, n, |q| {
            if reached[q] == 0 && is_background(q) {
                reached[q] = 1;
                queue.push(q as u32);
            }
        });
    }
    let (mut min_x, mut min_y, mut max_x, mut max_y, mut area) = (w, h, 0usize, 0usize, 0usize);
    for y in 0..h {
        for x in 0..w {
            if reached[y * w + x] != 0 {
                continue;
            }
            area += 1;
            min_x = min_x.min(x);
            max_x = max_x.max(x);
            min_y = min_y.min(y);
            max_y = max_y.max(y);
        }
    }
    (area != 0).then_some(Silhouette { min_x, min_y, max_x, max_y, area, plain, edge: edge.len() })
}

/// [`photo_stats`] of a photo already made small: RGB pixels, and how many pixels of the
/// original one of them stands for.
fn stats_of(data: &[u8], w: usize, h: usize, scale: f64) -> Option<PhotoStats> {
    let Silhouette { min_x, min_y, max_x, max_y, area, plain, edge } = silhouette(data, w, h, STATS_TOLERANCE)?;
    let (box_w, box_h) = ((max_x - min_x + 1) as f64, (max_y - min_y + 1) as f64);
    Some(PhotoStats {
        product: js::round(box_w.max(box_h) * scale),
        solid: area as f64 / (box_w * box_h),
        aspect: box_w / box_h,
        plain: plain as f64 / edge as f64,
    })
}

/// A second photo whose product is this much wider, for its height, than the first's shows
/// more than the bottle: its box beside or behind it, a second bottle, a stand. Measured on
/// the 863 pairs where the second photo had been chosen (2 December 2026): each of the ten
/// second photos with a box or a tin was at 1.43 or more; photos of the same bottle alone
/// with a soft shadow beside it reach 1.38, so a few of those keep the first photo too.
const WIDER: f64 = 1.3;
/// Below this share of a plain edge a photo is not a studio shot (a scene, a shelf, a
/// backdrop with a horizon, a product running off the photo). First-source photos, cropped
/// tight around the bottle, measure 0.74 or more in 99 cases of 100 (the lowest 0.65), so
/// the second photo need only be as plain as the first one is.
const PLAIN: f64 = 0.8;

/// Whether the second source's photo should replace the first one's.
/// Most pairs are the same manufacturer photo at different sizes, so the first photo
/// stays unless the second shows the same lone bottle on a studio background (its product
/// no wider for its height than the first's, by more than WIDER; its edge plain) and is
/// clearly better:
/// - much sharper (the product is at least 1.5x larger, counting only pixels the largest
///   output size can show) and not washed out compared with the first; or
/// - the first is washed out (its silhouette is under 3/4 of the second's) and the second
///   is not noticeably smaller.
///
/// Without these checks a photo of the bottle in front of its box won: the box made the
/// "product" larger and more solid.
pub fn second_photo_is_better(first: &PhotoStats, second: &PhotoStats, max_output: f64) -> bool {
    if second.aspect > first.aspect * WIDER {
        return false;
    }
    if second.plain < PLAIN.min(first.plain) {
        return false;
    }
    let shown = |s: &PhotoStats| s.product.min(max_output);
    let sharper = shown(second) / shown(first).max(1.0);
    if sharper >= 1.5 && second.solid >= 0.8 * first.solid {
        return true;
    }
    first.solid < 0.75 * second.solid && sharper >= 0.85
}

/// The second source's "image coming soon" graphic, which it serves as the photo of some
/// perfumes it has no photo of yet: a grey bottle outline on light grey. Kept as its grey
/// thumbnail (PLACEHOLDER_WIDTH x PLACEHOLDER_HEIGHT), taken from the graphic on 2 December 2026.
const PLACEHOLDER: [u8; PLACEHOLDER_WIDTH * PLACEHOLDER_HEIGHT] = [
    238, 238, 238, 238, 238, 238, 238, 238, 238, 238, 238, 238, 238, 238, 238, 238, 238, 238, 238, 238, 238, 238, 239, 241, 241, 239, 238, 238, 238, 238, 238,
    238, 238, 238, 238, 238, 238, 239, 233, 226, 226, 233, 239, 238, 238, 238, 238, 238, 238, 238, 238, 238, 237, 241, 202, 193, 194, 202, 241, 237, 238, 238,
    238, 238, 238, 238, 238, 238, 237, 242, 201, 189, 189, 201, 242, 237, 238, 238, 238, 238, 238, 238, 238, 238, 238, 236, 203, 187, 187, 203, 235, 238, 238,
    238, 238, 238, 238, 238, 238, 237, 240, 231, 189, 191, 191, 189, 229, 240, 237, 238, 238, 238, 238, 238, 238, 241, 239, 218, 198, 199, 199, 198, 217, 239,
    241, 238, 238, 238, 238, 238, 238, 220, 193, 179, 179, 178, 178, 179, 179, 192, 219, 238, 238, 238, 238, 240, 228, 180, 178, 182, 178, 183, 184, 178, 182,
    178, 180, 228, 240, 238, 238, 240, 227, 182, 182, 180, 215, 246, 246, 215, 180, 181, 182, 227, 240, 238, 238, 240, 228, 183, 177, 205, 254, 254, 255, 255,
    206, 177, 183, 228, 240, 238, 238, 240, 229, 183, 175, 224, 240, 205, 221, 235, 225, 176, 183, 229, 240, 238, 238, 240, 230, 183, 176, 212, 255, 222, 188,
    230, 218, 175, 183, 230, 240, 238, 238, 240, 230, 183, 180, 183, 230, 255, 237, 226, 183, 180, 183, 230, 240, 238, 238, 239, 231, 183, 181, 181, 180, 193,
    195, 181, 180, 181, 183, 231, 239, 238, 238, 239, 232, 183, 178, 180, 180, 177, 176, 179, 180, 178, 183, 232, 239, 238, 238, 239, 232, 185, 196, 196, 193,
    196, 198, 193, 196, 196, 187, 232, 239, 238, 238, 239, 233, 184, 185, 185, 184, 186, 185, 185, 185, 185, 185, 233, 239, 238, 238, 239, 235, 182, 178, 179,
    179, 179, 179, 179, 179, 178, 182, 235, 239, 238, 238, 238, 239, 206, 184, 186, 186, 186, 186, 186, 186, 185, 206, 239, 238, 238, 238, 238, 238, 239, 236,
    236, 236, 236, 236, 236, 236, 236, 239, 238, 238, 238, 238, 238, 238, 238, 239, 239, 239, 239, 239, 239, 239, 239, 238, 238, 238, 238, 238, 238, 238, 238,
    238, 238, 238, 238, 238, 238, 238, 238, 238, 238, 238, 238,
];
const PLACEHOLDER_WIDTH: usize = 16;
const PLACEHOLDER_HEIGHT: usize = 24;
/// Mean grey difference to that thumbnail up to which a photo is the graphic. Copies of it
/// shrunk, recompressed or cropped by a few per cent measure 1.7 to 3.1; of 1,726 real
/// photos of both sources the nearest measured 17.
const PLACEHOLDER_DIFFERENCE: f64 = 6.0;

/// How many times the thumbnail's size a large photo is brought to before it is made grey.
const PLACEHOLDER_NEAR: usize = 8;

/// Whether a photo is the second source's "image coming soon" graphic: no photo at all.
/// An error is a picture that cannot be read.
pub fn is_placeholder(image: &[u8]) -> Result<bool> {
    Ok(placeholder_difference(image)? <= PLACEHOLDER_DIFFERENCE)
}

/// Mean grey difference between a photo's thumbnail and the graphic's.
fn placeholder_difference(image: &[u8]) -> Result<f64> {
    // A large JPEG comes out of its decoder at as little as an eighth of its size, as with sharp
    let photo = pixels::decode_for_resize(image, PLACEHOLDER_WIDTH, PLACEHOLDER_HEIGHT, Fit::Fill)?.flatten([255, 255, 255]);
    // A photo still large (no JPEG) is made small in colour first: turning it grey is the
    // slow step, and the graphic is grey to begin with
    let (near_width, near_height) = (PLACEHOLDER_WIDTH * PLACEHOLDER_NEAR, PLACEHOLDER_HEIGHT * PLACEHOLDER_NEAR);
    let photo = if photo.width > near_width * 2 && photo.height > near_height * 2 { photo.resize(near_width, near_height, Kernel::Lanczos3)? } else { photo };
    let small = photo.greyscale().resize(PLACEHOLDER_WIDTH, PLACEHOLDER_HEIGHT, Kernel::Lanczos3)?;
    let difference: u32 = small.data.iter().zip(&PLACEHOLDER).map(|(&a, &b)| u32::from(a.abs_diff(b))).sum();
    Ok(f64::from(difference) / PLACEHOLDER.len() as f64)
}

#[cfg(test)]
#[path = "image_process_test.rs"]
mod tests;
