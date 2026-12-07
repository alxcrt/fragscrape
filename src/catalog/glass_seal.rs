//! Sealing glass: making a transparent bottle solid in its cut-out (glassSeal.ts).
//!
//! Clear-glass repair for the AI cut-out mask.
//!
//! On white studio photos, clear glass is as white as the background behind it, so the
//! model sometimes leaves part of a bottle out and the page background shows through.
//! Pixel colour alone cannot tell missing glass from a real see-through gap (the inside of
//! a ring cap, a heart-shaped stopper, a stiletto arch): both can be pure white in the
//! photo. Four kinds of gap are repaired, each on its own evidence.
//!
//! 1. Slivers: a "bite" between a faint outer glass outline and the bottle body. A hole is
//!    filled when it is
//!    - completely surrounded by the product (after sealing hairline cracks in the outline);
//!    - showing the photo's white background (dark or coloured details are left alone);
//!    - a sliver: not tiny (mesh, filigree) and not wide (the space between two parts);
//!    - framed by light, colourless pixels, i.e. clear glass. Real gaps are framed by
//!      metal, gold, ribbon or tinted glass.
//!
//! 2. Pieces: thick clear glass (a heavy base) is not white in the photo but slightly grey,
//!    and the model can leave a whole piece of it out, up to the bottle's outline or the
//!    edge of the photo. Such a piece is open on one side and far wider than a sliver, but
//!    on a clean studio background the photo itself says it is not background: no pixel in
//!    it has the background's colour. It is put back when it also sits inside the product,
//!    is clear glass framed by clear glass, and ends at an outline. A shadow, the other
//!    thing that is "not background", fades out instead, or is one even grey. In the base,
//!    between the product's walls, the piece may also be darker than clear glass: a thick
//!    base bends the light into dark lines.
//!
//! 3. Base interiors: the inside of a heavy base can be as white as the background, and
//!    the model then leaves a wide hole in it. Nothing in its pixels says glass, but where
//!    it sits does: a white region framed by clear glass at the very bottom of the product,
//!    closed in by the product or by the outline the photo shows below it, is the inside of
//!    the base. Real gaps framed by clear glass (hollow stoppers, rings, handles) sit
//!    higher up.
//!
//! 4. Plain surfaces: anywhere on the product, the model can give up in the middle of a
//!    surface as white as the background (pale liquid, a clear cap, a white lining), and
//!    leave a bite that reaches the bottle's outline or lies inside it. Its pixels say
//!    nothing, and neither does its place: a hollow stopper is white, framed by clear
//!    glass and high up too. But where a real gap meets the product, the photo shows an
//!    edge; where the model gave up, its mask ends for no reason the photo gives: the same
//!    colour on both sides and no line between them. A region with such a seam along a
//!    good part of its edge, closed towards the background by the product or its outline,
//!    is put back. (Of every region judged in the catalog, those restored have a seam
//!    along 38 to 90 percent of their edge; every real gap has one along 8 percent or
//!    less.)
//!
//! After a repair, the half-transparent haze the model left around the gap is made opaque
//! too, so the restored glass does not sit in a halo.
//!
//! Thresholds scale with the product's size. Every cut-out of the catalog was run against
//! its photo, each change looked at: 68 of 4,416 changed for kinds 2 and 3, and 6 of 4,816
//! for kind 4. Known to stay as the model drew them: a clear outer block missing along a
//! whole side, missing glass framed by coloured glass, and glass that ends in a soft edge
//! without an outline.
//!
//! The arithmetic is the TypeScript's, value for value (the tests compare whole masks
//! with its output); what differs is how the work is laid out: regions are slices of one
//! buffer instead of arrays of numbers, the pixels around a region are found by growing
//! its mask instead of by a set of numbers, and no pass walks a mask column by column.

use std::borrow::Cow;
use std::ops::Range;

use crate::js;

// 1. Slivers
/// Max channel difference from the photo's background colour
const BG_TOLERANCE: u8 = 8;
/// Luminance of "light" product pixels (clear glass, white labels)
const LIGHT: f64 = 200.0;
/// Max channel spread of colourless pixels
const NEUTRAL: u8 = 20;
/// Share of background-coloured pixels for a hole to be see-through
const WHITE_SHARE: f64 = 0.25;
/// Share of light pixels around a region for it to count as glass
const LIGHT_SHARE: f64 = 0.35;
/// Share of the product's size: thinner holes (mesh, filigree, corners) stay as the model drew them
const MIN_THICK: f64 = 0.0085;
/// Share of the product's size: wider white regions are real gaps between parts
const MAX_THICK: f64 = 0.026;
/// Share of the product's size: outline breaks up to ~2x this are sealed
const SEAL: f64 = 0.006;
// 2. and 3. Pieces and base interiors
/// Min channel difference from the background colour of a pixel that is surely not background
const TINT: u8 = 4;
/// A studio background is clean when nearly all of it is within this of its colour...
const CLEAN: u8 = 1;
/// ...and at most this share of it is not
const NOISE_SHARE: f64 = 0.1;
/// px: smaller regions are too small to judge
const MIN_AREA: usize = 80;
/// Share of light, colourless pixels for a region to be clear glass all through
const GLASS_SHARE: f64 = 0.9;
/// Share of a region's edge that must be the product
const CONTACT_SHARE: f64 = 0.3;
/// Share of light pixels in the product next to a region, whatever its outline adds
const FRAME_MIN: f64 = 0.2;
/// Share of pixels that are surely not background for a region to be judged by them
const TINTED_SHARE: f64 = 0.5;
/// Share of the product's height: a region reaching below this is in its base
const BASE: f64 = 0.88;
/// Channel difference from the background colour of a glass outline
const OUTLINE: u8 = 12;
/// Share of a region's edge away from the product that may fade into the background
const FADING_SHARE: f64 = 0.3;
/// Share of a region's edge that may end without an outline inside what the photo closes off...
const CUT_SHARE: f64 = 0.1;
/// ...and of the part of its edge that is not the product
const CUT_OPEN_SHARE: f64 = 0.3;
/// Share of pixels that are surely not background for a region to be tested for a shadow's even grey...
const EVEN_SHARE: f64 = 0.9;
/// ...where the darkest tenth is at most this much darker than the middle
const EVEN: f64 = 1.2;
// 4. Plain surfaces
/// Max change of the photo's colour across an edge of the mask for the photo to show nothing there
const SEAM: i32 = 8;
/// Share of a region's edge towards the product that must be such a seam
const SEAM_SHARE: f64 = 0.25;
// Haze
/// The model's mask below this is not fully opaque
const HAZE: u8 = 250;

/// Box dilation of a mask of zeros and ones with the given radius, in O(n).
pub(crate) fn dilate_into(mask: &[u8], width: usize, height: usize, r: usize, tmp: &mut Vec<u8>, out: &mut Vec<u8>) {
    let n = mask.len();
    tmp.resize(n, 0);
    out.resize(n, 0);
    if width == 0 || height == 0 {
        return;
    }
    let r_w = r.min(width);
    for (from, to) in mask.chunks_exact(width).zip(tmp.chunks_exact_mut(width)) {
        let mut count: u32 = from[..r_w].iter().map(|&v| u32::from(v)).sum();
        if width > 2 * r + 1 {
            for x in 0..=r {
                count += u32::from(from[x + r]);
                to[x] = u8::from(count > 0);
            }
            for ((to_x, &add), &sub) in to[r + 1..width - r].iter_mut().zip(&from[2 * r + 1..width]).zip(&from[..width - 2 * r - 1]) {
                count = count + u32::from(add) - u32::from(sub);
                *to_x = u8::from(count > 0);
            }
            for x in width - r..width {
                count -= u32::from(from[x - r - 1]);
                to[x] = u8::from(count > 0);
            }
        } else {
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
    }
    // One running count per column, so the rows are still walked in order
    let mut counts = vec![0u32; width];
    for row in tmp.chunks_exact(width).take(r.min(height)) {
        for (count, &v) in counts.iter_mut().zip(row) {
            *count += u32::from(v);
        }
    }
    for y in 0..height {
        let dst = &mut out[y * width..(y + 1) * width];
        match (y + r < height, y > r) {
            (true, true) => {
                let add = &tmp[(y + r) * width..(y + r + 1) * width];
                let sub = &tmp[(y - r - 1) * width..(y - r) * width];
                for (((count, to), &a), &s) in counts.iter_mut().zip(dst).zip(add).zip(sub) {
                    *count = *count + u32::from(a) - u32::from(s);
                    *to = u8::from(*count > 0);
                }
            }
            (true, false) => {
                let add = &tmp[(y + r) * width..(y + r + 1) * width];
                for ((count, to), &a) in counts.iter_mut().zip(dst).zip(add) {
                    *count += u32::from(a);
                    *to = u8::from(*count > 0);
                }
            }
            (false, true) => {
                let sub = &tmp[(y - r - 1) * width..(y - r) * width];
                for ((count, to), &s) in counts.iter_mut().zip(dst).zip(sub) {
                    *count -= u32::from(s);
                    *to = u8::from(*count > 0);
                }
            }
            (false, false) => {
                for (to, &count) in dst.iter_mut().zip(&counts) {
                    *to = u8::from(count > 0);
                }
            }
        }
    }
}

pub(crate) fn dilate(mask: &[u8], width: usize, height: usize, r: usize) -> Vec<u8> {
    let mut tmp = Vec::new();
    let mut out = Vec::new();
    dilate_into(mask, width, height, r, &mut tmp, &mut out);
    out
}

/// Box erosion of a binary (0/1) mask with radius `r`, directly without inverting twice.
fn erode_into(mask: &[u8], width: usize, height: usize, r: usize, tmp: &mut Vec<u8>, out: &mut Vec<u8>) {
    let n = mask.len();
    tmp.resize(n, 0);
    out.resize(n, 0);
    if width == 0 || height == 0 {
        return;
    }
    let r_w = r.min(width);
    for (from, to) in mask.chunks_exact(width).zip(tmp.chunks_exact_mut(width)) {
        let mut zeros: u32 = from[..r_w].iter().map(|&v| u32::from(v == 0)).sum();
        if width > 2 * r + 1 {
            for x in 0..=r {
                zeros += u32::from(from[x + r] == 0);
                to[x] = u8::from(zeros == 0);
            }
            for ((to_x, &add), &sub) in to[r + 1..width - r].iter_mut().zip(&from[2 * r + 1..width]).zip(&from[..width - 2 * r - 1]) {
                zeros = zeros + u32::from(add == 0) - u32::from(sub == 0);
                *to_x = u8::from(zeros == 0);
            }
            for x in width - r..width {
                zeros -= u32::from(from[x - r - 1] == 0);
                to[x] = u8::from(zeros == 0);
            }
        } else {
            for x in 0..width {
                if x + r < width {
                    zeros += u32::from(from[x + r] == 0);
                }
                if x > r {
                    zeros -= u32::from(from[x - r - 1] == 0);
                }
                to[x] = u8::from(zeros == 0);
            }
        }
    }
    let mut zeros = vec![0u32; width];
    for row in tmp.chunks_exact(width).take(r.min(height)) {
        for (z, &v) in zeros.iter_mut().zip(row) {
            *z += u32::from(v == 0);
        }
    }
    for y in 0..height {
        let dst = &mut out[y * width..(y + 1) * width];
        match (y + r < height, y > r) {
            (true, true) => {
                let add = &tmp[(y + r) * width..(y + r + 1) * width];
                let sub = &tmp[(y - r - 1) * width..(y - r) * width];
                for (((z, to), &a), &s) in zeros.iter_mut().zip(dst).zip(add).zip(sub) {
                    *z = *z + u32::from(a == 0) - u32::from(s == 0);
                    *to = u8::from(*z == 0);
                }
            }
            (true, false) => {
                let add = &tmp[(y + r) * width..(y + r + 1) * width];
                for ((z, to), &a) in zeros.iter_mut().zip(dst).zip(add) {
                    *z += u32::from(a == 0);
                    *to = u8::from(*z == 0);
                }
            }
            (false, true) => {
                let sub = &tmp[(y - r - 1) * width..(y - r) * width];
                for ((z, to), &s) in zeros.iter_mut().zip(dst).zip(sub) {
                    *z -= u32::from(s == 0);
                    *to = u8::from(*z == 0);
                }
            }
            (false, false) => {
                for (to, &z) in dst.iter_mut().zip(&zeros) {
                    *to = u8::from(z == 0);
                }
            }
        }
    }
}

/// A mask grown by `r` and shrunk again: breaks up to about twice `r` wide are closed.
fn close(mask: &[u8], width: usize, height: usize, r: usize) -> Vec<u8> {
    let mut tmp = Vec::new();
    let mut grown = Vec::new();
    dilate_into(mask, width, height, r, &mut tmp, &mut grown);
    let mut closed = Vec::new();
    erode_into(&grown, width, height, r, &mut tmp, &mut closed);
    closed
}

/// Median colour of the image border.
fn border_colour(rgba: &[u8], width: usize, height: usize) -> [u8; 3] {
    let mut counts = [[0u32; 256]; 3];
    let mut total = 0usize;
    let mut add = |p: usize| {
        for (c, channel) in counts.iter_mut().enumerate() {
            channel[usize::from(rgba[p * 4 + c])] += 1;
        }
        total += 1;
    };
    for x in 0..width {
        add(x);
        add((height - 1) * width + x);
    }
    for y in 1..height.saturating_sub(1) {
        add(y * width);
        add(y * width + width - 1);
    }
    // The value at the middle of the sorted list, read off the counts
    let middle = total >> 1;
    counts.map(|channel| {
        let mut seen = 0usize;
        for (value, &count) in channel.iter().enumerate() {
            seen += count as usize;
            if seen > middle {
                return value as u8;
            }
        }
        255
    })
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

/// Scanline flood fill from the image border over pixels accepted by `open`.
/// Eliminates per-pixel `% width` divisions and shrinks stack working memory.
fn flood_from_border(width: usize, height: usize, open: impl Fn(usize) -> bool, stack: &mut Vec<(usize, usize)>) -> Vec<u8> {
    let n = width * height;
    let mut seen = vec![0u8; n];
    stack.clear();
    let seed = |x: usize, y: usize, stack: &mut Vec<(usize, usize)>| {
        let p = y * width + x;
        if seen[p] == 0 && open(p) {
            stack.push((x, y));
        }
    };
    for x in 0..width {
        seed(x, 0, stack);
        if height > 1 {
            seed(x, height - 1, stack);
        }
    }
    for y in 1..height.saturating_sub(1) {
        seed(0, y, stack);
        if width > 1 {
            seed(width - 1, y, stack);
        }
    }
    while let Some((sx, y)) = stack.pop() {
        let row = y * width;
        if seen[row + sx] != 0 || !open(row + sx) {
            continue;
        }
        let mut left = sx;
        while left > 0 && seen[row + left - 1] == 0 && open(row + left - 1) {
            left -= 1;
        }
        let mut right = sx;
        while right + 1 < width && seen[row + right + 1] == 0 && open(row + right + 1) {
            right += 1;
        }
        seen[row + left..=row + right].fill(1);
        for ny in [y.checked_sub(1), (y + 1 < height).then_some(y + 1)].into_iter().flatten() {
            let nrow = ny * width;
            let mut in_span = false;
            for x in left..=right {
                if seen[nrow + x] == 0 && open(nrow + x) {
                    if !in_span {
                        stack.push((x, ny));
                        in_span = true;
                    }
                } else {
                    in_span = false;
                }
            }
        }
    }
    seen
}

/// 4-connected regions of a mask: the pixels of all of them in one list, and where each
/// region's pixels are in it.
struct Regions {
    pixels: Vec<u32>,
    each: Vec<Range<usize>>,
}

impl Regions {
    fn of(mask: &[u8], width: usize) -> Self {
        let n = mask.len();
        let height = n.checked_div(width).unwrap_or(0);
        let mut seen = vec![0u8; n];
        let mut pixels: Vec<u32> = Vec::new();
        let mut each = Vec::new();
        let mut stack: Vec<(usize, usize)> = Vec::new();
        for sy in 0..height {
            let srow = sy * width;
            for sx in 0..width {
                if mask[srow + sx] == 0 || seen[srow + sx] != 0 {
                    continue;
                }
                let start = pixels.len();
                stack.push((sx, sy));
                while let Some((x0, y)) = stack.pop() {
                    let row = y * width;
                    if seen[row + x0] != 0 || mask[row + x0] == 0 {
                        continue;
                    }
                    let mut left = x0;
                    while left > 0 && seen[row + left - 1] == 0 && mask[row + left - 1] != 0 {
                        left -= 1;
                    }
                    let mut right = x0;
                    while right + 1 < width && seen[row + right + 1] == 0 && mask[row + right + 1] != 0 {
                        right += 1;
                    }
                    seen[row + left..=row + right].fill(1);
                    for x in left..=right {
                        pixels.push((row + x) as u32);
                    }
                    for ny in [y.checked_sub(1), (y + 1 < height).then_some(y + 1)].into_iter().flatten() {
                        let nrow = ny * width;
                        let mut in_span = false;
                        for x in left..=right {
                            if seen[nrow + x] == 0 && mask[nrow + x] != 0 {
                                if !in_span {
                                    stack.push((x, ny));
                                    in_span = true;
                                }
                            } else {
                                in_span = false;
                            }
                        }
                    }
                }
                each.push(start..pixels.len());
            }
        }
        Self { pixels, each }
    }

    fn iter(&self) -> impl Iterator<Item = &[u32]> {
        self.each.iter().map(|range| &self.pixels[range.clone()])
    }
}

/// The columns and rows a region spans: (min x, min y, max x, max y).
fn span_of(comp: &[u32], width: usize, height: usize) -> (usize, usize, usize, usize) {
    let (mut min_x, mut min_y, mut max_x, mut max_y) = (width, height, 0, 0);
    for &p in comp {
        let (x, y) = (p as usize % width, p as usize / width);
        min_x = min_x.min(x);
        max_x = max_x.max(x);
        min_y = min_y.min(y);
        max_y = max_y.max(y);
    }
    (min_x, min_y, max_x, max_y)
}

/// Largest distance (in px, city-block) from a region pixel to the region's border.
fn thickness(comp: &[u32], width: usize, height: usize, d: &mut Vec<u16>) -> usize {
    let (min_x, min_y, max_x, max_y) = span_of(comp, width, height);
    let (w, h) = (max_x - min_x + 3, max_y - min_y + 3);
    d.clear();
    d.resize(w * h, 0);
    for &p in comp {
        let (x, y) = (p as usize % width, p as usize / width);
        d[(y - min_y + 1) * w + x - min_x + 1] = 65535;
    }
    for y in 1..h - 1 {
        for x in 1..w - 1 {
            let i = y * w + x;
            if d[i] != 0 {
                d[i] = u32::from(d[i]).min(u32::from(d[i - 1]) + 1).min(u32::from(d[i - w]) + 1) as u16;
            }
        }
    }
    let mut max = 0u16;
    for y in (1..h - 1).rev() {
        for x in (1..w - 1).rev() {
            let i = y * w + x;
            if d[i] != 0 {
                d[i] = u32::from(d[i]).min(u32::from(d[i + 1]) + 1).min(u32::from(d[i + w]) + 1) as u16;
                max = max.max(d[i]);
            }
        }
    }
    usize::from(max)
}

#[inline]
fn is_glass(rgba: &[u8], p: usize) -> bool {
    let (r, g, b) = (rgba[p * 4], rgba[p * 4 + 1], rgba[p * 4 + 2]);
    let hi = r.max(g).max(b);
    let lo = r.min(g).min(b);
    if hi - lo > NEUTRAL || hi < 200 {
        return false;
    }
    if lo >= 201 {
        return true;
    }
    // clear glass is light and colourless; gold, ribbons and tinted glass are not
    f64::from(r) * 0.299 + f64::from(g) * 0.587 + f64::from(b) * 0.114 >= LIGHT
}

/// Product pixels next to a region.
#[derive(Debug, Clone, Copy, Default)]
struct Frame {
    all: usize,
    light: usize,
}

/// The product pixels within `r` px of the region: how many, and how many of them are light.
fn frame_around(comp: &[u32], product: &[u8], rgba: &[u8], width: usize, height: usize, r: usize) -> Frame {
    // Within r px of the region is the region's mask grown by r: done on the box the
    // region spans, r px wider on every side
    let (min_x, min_y, max_x, max_y) = span_of(comp, width, height);
    let (x0, y0) = (min_x.saturating_sub(r), min_y.saturating_sub(r));
    let (x1, y1) = ((max_x + r).min(width - 1), (max_y + r).min(height - 1));
    let (w, h) = (x1 - x0 + 1, y1 - y0 + 1);
    let mut mask = vec![0u8; w * h];
    for &p in comp {
        let (x, y) = (p as usize % width, p as usize / width);
        mask[(y - y0) * w + x - x0] = 1;
    }
    let near = dilate(&mask, w, h, r);
    let mut frame = Frame::default();
    for (y, row) in near.chunks_exact(w).enumerate() {
        let start = (y + y0) * width + x0;
        for (x, &v) in row.iter().enumerate() {
            let k = start + x;
            if v != 0 && product[k] != 0 {
                frame.all += 1;
                if is_glass(rgba, k) {
                    frame.light += 1;
                }
            }
        }
    }
    frame
}

/// Share of light pixels among the product pixels within `r` px of the region.
fn light_share_around(comp: &[u32], product: &[u8], rgba: &[u8], width: usize, height: usize, r: usize) -> f64 {
    let frame = frame_around(comp, product, rgba, width, height, r);
    if frame.all != 0 { frame.light as f64 / frame.all as f64 } else { 0.0 }
}

const STEPS: [(isize, isize); 4] = [(-1, 0), (1, 0), (0, -1), (0, 1)];

/// How a region's edge is made up, in pixel edges.
#[derive(Debug, Clone, Copy, Default)]
struct Edge {
    /// Pixel edges towards the product (or the photo's edge)
    contact: usize,
    /// ...towards anything else
    open: usize,
    /// Open edges where the region ends at an outline
    outlined: usize,
    /// Open edges without an outline, towards the photo's background
    fading: usize,
    /// Open edges without an outline, towards more of what the photo closes off: the region was cut there
    cut: usize,
}

/// How a region ends where it does not touch the product. Glass ends at a line that is
/// clearly darker than the background; a shadow fades into it.
fn edge_of(comp: &[u32], in_comp: &[u8], product: &[u8], outside: &[u8], tint: &[u8], width: usize, height: usize, reach: usize) -> Edge {
    let (w, h) = (width as isize, height as isize);
    let inside = |x: isize, y: isize| x >= 0 && y >= 0 && x < w && y < h;
    let mut edge = Edge::default();
    for &p in comp {
        let (x, y) = ((p as usize % width) as isize, (p as usize / width) as isize);
        for (dx, dy) in STEPS {
            let (qx, qy) = (x + dx, y + dy);
            if !inside(qx, qy) {
                edge.contact += 1;
                continue;
            }
            let q = (qy * w + qx) as usize;
            if in_comp[q] != 0 {
                continue;
            }
            if product[q] != 0 {
                edge.contact += 1;
                continue;
            }
            edge.open += 1;
            // An outline is the region's first few pixels, walking in from its edge...
            let mut darkest = 0u8;
            let (mut px, mut py) = (x, y);
            for _ in 0..reach {
                if !inside(px, py) {
                    break;
                }
                let k = (py * w + px) as usize;
                if in_comp[k] == 0 {
                    break;
                }
                darkest = darkest.max(tint[k]);
                px -= dx;
                py -= dy;
            }
            // ...or the last few pixels beyond it, where the product stops a little short of the
            // outline (the floor of a base runs on under the walls the model kept)
            let mut background = false;
            let (mut px, mut py) = (qx, qy);
            for _ in 0..reach {
                if !inside(px, py) {
                    break;
                }
                let k = (py * w + px) as usize;
                if product[k] != 0 || in_comp[k] != 0 {
                    break;
                }
                if outside[k] != 0 {
                    background = true;
                    break;
                }
                darkest = darkest.max(tint[k]);
                px += dx;
                py += dy;
            }
            if darkest >= OUTLINE {
                edge.outlined += 1;
            } else if background {
                edge.fading += 1;
            } else {
                edge.cut += 1;
            }
        }
    }
    edge
}

/// A region's edges towards the product, and how many of them are seams.
#[derive(Debug, Clone, Copy, Default)]
struct Seam {
    edges: usize,
    seams: usize,
}

/// A region's edges towards the product, and how many of them are seams: the photo has the
/// same colour on both sides, `reach` px each way, and no line between them. The mask ends
/// there for no reason the photo gives.
fn seam_of(comp: &[u32], in_comp: &[u8], product: &[u8], rgba: &[u8], width: usize, height: usize, reach: usize) -> Seam {
    let (w, h) = (width as isize, height as isize);
    let inside = |x: isize, y: isize| x >= 0 && y >= 0 && x < w && y < h;
    let mut seam = Seam::default();
    for &p in comp {
        let (x, y) = ((p as usize % width) as isize, (p as usize / width) as isize);
        for (dx, dy) in STEPS {
            let (qx, qy) = (x + dx, y + dy);
            if !inside(qx, qy) {
                continue;
            }
            let q = (qy * w + qx) as usize;
            if in_comp[q] != 0 || product[q] == 0 {
                continue;
            }
            seam.edges += 1;
            let mut range = 0i32;
            let (mut lo, mut hi) = ([255i32; 3], [0i32; 3]);
            let mut take = |k: usize, range: &mut i32| {
                for c in 0..3 {
                    let v = i32::from(rgba[k * 4 + c]);
                    lo[c] = lo[c].min(v);
                    hi[c] = hi[c].max(v);
                    *range = (*range).max(hi[c] - lo[c]);
                }
            };
            let (mut px, mut py) = (x, y);
            for _ in 0..reach {
                if range > SEAM || !inside(px, py) {
                    break;
                }
                let k = (py * w + px) as usize;
                if in_comp[k] == 0 {
                    break;
                }
                take(k, &mut range);
                px -= dx;
                py -= dy;
            }
            let (mut px, mut py) = (qx, qy);
            for _ in 0..reach {
                if range > SEAM || !inside(px, py) {
                    break;
                }
                let k = (py * w + px) as usize;
                if product[k] == 0 {
                    break;
                }
                take(k, &mut range);
                px += dx;
                py += dy;
            }
            if range <= SEAM {
                seam.seams += 1;
            }
        }
    }
    seam
}

/// Sizes in pixels for one product: thresholds, and where it stands in the photo.
#[derive(Debug, Clone, Copy)]
struct Limits {
    min_thick: usize,
    max_thick: usize,
    seal: usize,
    /// How far around a region the product is looked at
    around: usize,
    /// The row its base starts at, its first row and its height
    base: f64,
    top: usize,
    span: usize,
}

/// What is measured of a region the photo closes off from its background.
#[derive(Debug, Clone, Copy)]
struct Region {
    size: usize,
    /// Largest distance from a pixel of it to its edge
    thick: usize,
    /// Its first and last row
    top: usize,
    bottom: usize,
    /// Pixels of it that are light and colourless in the photo
    glass: usize,
    /// Whether the product continues to the left and to the right of every pixel of it
    between: bool,
    /// Whether the region meets the product along a plain surface
    plain: bool,
    edge: Edge,
    /// Pixels that are surely not background, and how far from the background's colour: the middle one, and the darkest tenth
    tinted: usize,
    tint_middle: u8,
    tint_dark: u8,
}

/// Whether a light, colourless region inside the product is glass the model left out.
/// `frame_fn` is called lazily only after all cheaper geometric/tint checks pass.
fn is_missing_glass(r: &Region, lim: &Limits, frame_fn: impl FnOnce() -> Frame) -> bool {
    let n = |v: usize| v as f64;
    let plain = r.plain;
    let edge = &r.edge;
    // It is a part of the product: a good share of its edge is the product
    if n(edge.contact) < n(edge.contact + edge.open) * CONTACT_SHARE {
        return false;
    }
    // Mostly background-coloured: its pixels do not say glass. Either its place does: the
    // base's inside reaches down to the floor from the lower half, and a thin strip must be
    // the floor itself. Or its edge does: a plain surface. (Slivers higher up are filled
    // only when the product itself encloses them, see seal_glass.)
    let mostly_white = n(r.tinted) < n(r.size) * TINTED_SHARE;
    let in_base = n(r.bottom) >= lim.base;
    let lower_half = n(r.top) >= n(lim.top) + 0.5 * n(lim.span);
    let wide = r.thick > lim.max_thick;
    if mostly_white && !plain && !(in_base && (if wide { lower_half } else { n(r.top) >= lim.base })) {
        return false;
    }
    // Clear glass is light and colourless. Darker glass (the lines a thick base bends the
    // light into) counts only in the base, between the product's walls: a dark region has
    // no outline to be judged by, so its place has to say it all
    if n(r.glass) < n(r.size) * GLASS_SHARE && !(in_base && lower_half && r.between) {
        return false;
    }
    // A fading edge is a shadow's (a few stray pixels do not make one). Only the floor
    // under the inside of a base may be that faint
    if n(edge.fading) > n(lim.min_thick).max(n(edge.open) * FADING_SHARE) && !(mostly_white && in_base && wide) {
        return false;
    }
    // Ending in the middle of what the photo closes off, with no outline: only a part of
    // something larger was found to be inside the product. Restoring a part of it would
    // leave a straight cut, so it stays as the model drew it
    if edge.cut > lim.min_thick && (n(edge.cut) > n(edge.open + edge.contact) * CUT_SHARE || n(edge.cut) > n(edge.open) * CUT_OPEN_SHARE) {
        return false;
    }
    // One even grey all over is a drop shadow drawn into the photo; glass has light in it
    if n(r.tinted) >= n(r.size) * EVEN_SHARE && f64::from(r.tint_dark) <= f64::from(r.tint_middle) * EVEN {
        return false;
    }
    // What surrounds it must be clear glass: the product next to it, and its own outline
    // where it faces the background (as wide a band as is looked at on the product's side)
    let frame = frame_fn();
    let framed = n(frame.light + edge.outlined * lim.around) / n((frame.all + edge.open * lim.around).max(1));
    framed >= LIGHT_SHARE && n(frame.light) >= n(frame.all) * FRAME_MIN
}

/// Glass the model left out, found from the photo (2. and 3. at the top of this file): writes
/// restored pixels directly into `filled` and `product`, returning whether any were restored.
fn restore_pieces(
    product: &mut [u8],
    filled: &mut [u8],
    width: usize,
    height: usize,
    rgba: &[u8],
    bg: [u8; 3],
    lim: &Limits,
    stack: &mut Vec<(usize, usize)>,
) -> bool {
    let n = width * height;
    let tint: Vec<u8> = rgba.as_chunks::<4>().0.iter().map(|p| p[0].abs_diff(bg[0]).max(p[1].abs_diff(bg[1])).max(p[2].abs_diff(bg[2]))).collect();
    // Only a clean background tells glass from background by a few grey levels: with JPEG
    // noise or a gradient in it, nothing here is evidence. Measured on what is surely
    // background (reached from the photo's edge), so a piece at the edge does not count
    let background = flood_from_border(width, height, |p| product[p] == 0 && tint[p] < TINT, stack);
    let (mut reached, mut noisy) = (0usize, 0usize);
    for (&b, &t) in background.iter().zip(&tint) {
        if b != 0 {
            reached += 1;
            if t > CLEAN {
                noisy += 1;
            }
        }
    }
    if (reached as f64) < n as f64 * 0.05 || noisy as f64 > reached as f64 * NOISE_SHARE {
        return false;
    }
    drop(background);

    // What the photo closes off from its background, hairline breaks in an outline sealed
    let solid: Vec<u8> = product.iter().zip(&tint).map(|(&pr, &t)| u8::from(pr != 0 || t >= TINT)).collect();
    let sealed = close(&solid, width, height, lim.seal);
    drop(solid);
    let outside = flood_from_border(width, height, |p| sealed[p] == 0, stack);
    drop(sealed);

    // Inside the product: it continues to the left and to the right of the pixel, and above
    // or below it.
    let (mut row_min, mut row_max) = (vec![width as i32; height], vec![-1i32; height]);
    let (mut col_min, mut col_max) = (vec![height as i32; width], vec![-1i32; width]);
    for (y, row) in product.chunks_exact(width).enumerate() {
        let yi = y as i32;
        let (mut rmin, mut rmax) = (width as i32, -1i32);
        for (x, &v) in row.iter().enumerate() {
            if v != 0 {
                let xi = x as i32;
                if rmin == width as i32 {
                    rmin = xi;
                }
                rmax = xi;
                col_min[x] = col_min[x].min(yi);
                col_max[x] = col_max[x].max(yi);
            }
        }
        row_min[y] = rmin;
        row_max[y] = rmax;
    }
    // 1: between the product's sides, 2: only by the base's rule
    let mut candidates = vec![0u8; n];
    let mut any = false;
    for y in 0..height {
        let in_base_row = y as f64 >= lim.base;
        let rmin = row_min[y];
        let rmax = row_max[y];
        if rmin >= rmax && !in_base_row {
            continue;
        }
        let yi = y as i32;
        let row_start = y * width;
        let p_row = &product[row_start..row_start + width];
        let o_row = &outside[row_start..row_start + width];
        let c_row = &mut candidates[row_start..row_start + width];
        for x in 0..width {
            if p_row[x] != 0 || o_row[x] != 0 {
                continue;
            }
            let xi = x as i32;
            let (left, right, up, down) = (xi > rmin, xi < rmax, yi > col_min[x], yi < col_max[x]);
            let sides = u8::from(left) + u8::from(right) + u8::from(up) + u8::from(down);
            if sides < 3 {
                continue;
            }
            if left && right {
                c_row[x] = 1;
            } else if in_base_row {
                c_row[x] = 2;
            } else {
                continue;
            }
            any = true;
        }
    }
    if !any {
        return false;
    }

    let mut in_comp = vec![0u8; n];
    let mut found = false;
    let mut distances = Vec::new();
    let regions = Regions::of(&candidates, width);
    let mut restored_comps: Vec<usize> = Vec::new();
    for (comp_idx, comp) in regions.iter().enumerate() {
        // The model's soft edge leaves a thin band of such pixels around every product, and a
        // speck is too small to judge
        if comp.len() < MIN_AREA.max(lim.min_thick * lim.min_thick) {
            continue;
        }
        let thick = thickness(comp, width, height, &mut distances);
        if thick < lim.min_thick {
            continue;
        }
        let (mut glass, mut lowest, mut highest, mut between) = (0usize, 0usize, height, true);
        let mut tint_hist = [0u32; 256];
        let mut tinted = 0usize;
        for &p in comp {
            let p = p as usize;
            if is_glass(rgba, p) {
                glass += 1;
            }
            let t = tint[p];
            if t >= TINT {
                tint_hist[usize::from(t)] += 1;
                tinted += 1;
            }
            lowest = lowest.max(p);
            highest = highest.min(p / width);
            if candidates[p] == 2 {
                between = false;
            }
        }
        let quantile = |target: usize| -> u8 {
            if tinted == 0 || target >= tinted {
                return 0;
            }
            let mut seen = 0usize;
            for (v, &c) in tint_hist.iter().enumerate() {
                seen += c as usize;
                if seen > target {
                    return v as u8;
                }
            }
            0
        };
        let tint_middle = quantile(tinted >> 1);
        let tint_dark = quantile((tinted as f64 * 0.9).floor() as usize);
        comp.iter().for_each(|&p| in_comp[p as usize] = 1);
        let seam = seam_of(comp, &in_comp, product, rgba, width, height, lim.around * 2);
        let plain = seam.seams as f64 >= seam.edges as f64 * SEAM_SHARE;
        let edge_r = if plain { lim.around * 2 } else { lim.around };
        let edge = edge_of(comp, &in_comp, product, &outside, &tint, width, height, edge_r);
        comp.iter().for_each(|&p| in_comp[p as usize] = 0);
        let region = Region { size: comp.len(), thick, top: highest, bottom: lowest / width, glass, between, plain, edge, tinted, tint_middle, tint_dark };
        if !is_missing_glass(&region, lim, || frame_around(comp, product, rgba, width, height, lim.around)) {
            continue;
        }
        restored_comps.push(comp_idx);
        found = true;
    }
    if found {
        for comp_idx in restored_comps {
            for &p in &regions.pixels[regions.each[comp_idx].clone()] {
                let p = p as usize;
                filled[p] = 1;
                product[p] = 1;
            }
        }
    }
    found
}

/// The model's mask with missing clear glass made opaque. `rgba` is the photo at the
/// mask's size (`width` x `height`, a byte per pixel in `matte`, four in `rgba`).
///
/// A photo without a uniform light background, and a mask with no product in it, come
/// back as they are (borrowed, not copied); otherwise the answer is a new mask, in which
/// no pixel is more transparent than it was. Buffers that are not of the size given are
/// handed back untouched too.
pub fn seal_glass<'a>(matte: &'a [u8], width: usize, height: usize, rgba: &[u8]) -> Cow<'a, [u8]> {
    let Some(n) = width.checked_mul(height) else { return Cow::Borrowed(matte) };
    if n == 0 || n > u32::MAX as usize || matte.len() != n || n.checked_mul(4) != Some(rgba.len()) {
        return Cow::Borrowed(matte);
    }
    let bg = border_colour(rgba, width, height);
    if bg.into_iter().min().is_some_and(|darkest| darkest < 230) {
        return Cow::Borrowed(matte); // not a white studio shot
    }

    let scale = width.max(height) as f64 / 720.0;
    let around = (js::round(3.0 * scale) as usize).max(2);

    let mut product = vec![0u8; n];
    let (mut min_x, mut min_y, mut max_x, mut max_y) = (width, height, 0usize, 0usize);
    let mut any = false;
    for (y, (m_row, p_row)) in matte.chunks_exact(width).zip(product.chunks_exact_mut(width)).enumerate() {
        for (x, (&m, p)) in m_row.iter().zip(p_row).enumerate() {
            if m < 128 {
                continue;
            }
            *p = 1;
            any = true;
            min_x = min_x.min(x);
            max_x = max_x.max(x);
            min_y = min_y.min(y);
            max_y = max_y.max(y);
        }
    }
    if !any {
        return Cow::Borrowed(matte);
    }
    // Real gaps between parts scale with the product, not the photo
    let size = (max_x - min_x).max(max_y - min_y) as f64;
    let max_thick = js::round(MAX_THICK * size) as usize;
    let min_thick = (js::round(MIN_THICK * size) as usize).max(2);
    let bg_like = |p: usize| rgba[p * 4].abs_diff(bg[0]).max(rgba[p * 4 + 1].abs_diff(bg[1])).max(rgba[p * 4 + 2].abs_diff(bg[2])) <= BG_TOLERANCE;

    let mut stack: Vec<(usize, usize)> = Vec::new();
    let mut filled = vec![0u8; n];
    let seal = (js::round(SEAL * size) as usize).max(1);
    let span = (max_y - min_y).max(1);
    let base = min_y as f64 + BASE * span as f64;

    // What the photo shows to be glass first: a restored piece can be what closes a hole
    let limits = Limits { min_thick, max_thick, seal, around, base, top: min_y, span };
    let mut any_filled = restore_pieces(&mut product, &mut filled, width, height, rgba, bg, &limits, &mut stack);

    // Holes: parts the model left out that are surrounded by the product. A small closing
    // first seals hairline breaks in faint glass outlines, so a bite that leaks out through
    // a crack still counts as enclosed.
    let sealed = close(&product, width, height, seal);
    let outside = flood_from_border(width, height, |p| sealed[p] == 0, &mut stack);
    drop(sealed);
    let holes: Vec<u8> = product.iter().zip(&outside).map(|(&pr, &out)| u8::from(pr == 0 && out == 0)).collect();

    let mut distances = Vec::new();
    let regions = Regions::of(&holes, width);
    drop(holes);
    for hole in regions.iter() {
        // A gap you can see through shows the photo's background colour; a hole without any
        // is just a dark or coloured detail the model was unsure about, and stays as it is
        let (mut white, mut first, mut last) = (0usize, n, 0usize);
        for &p in hole {
            let p = p as usize;
            if bg_like(p) {
                white += 1;
            }
            first = first.min(p);
            last = last.max(p);
        }
        if (white as f64) < hole.len() as f64 * WHITE_SHARE {
            continue;
        }
        let t = thickness(hole, width, height, &mut distances);
        if t < min_thick {
            continue;
        }
        // A sliver anywhere; a wide hole only as the inside of a base (it reaches down into
        // the base from the product's lower half). A tall opening that happens to end low,
        // like the inside of a frame, is a real gap
        if t > max_thick && !((last / width) as f64 >= base && (first / width) as f64 >= min_y as f64 + 0.5 * span as f64) {
            continue;
        }
        if light_share_around(hole, &product, rgba, width, height, around) >= LIGHT_SHARE {
            hole.iter().for_each(|&p| filled[p as usize] = 1);
            any_filled = true;
        }
    }
    drop(regions);

    let mut out = matte.to_vec();
    if !any_filled {
        // Still return Cow::Owned for studio photos even when nothing changed (API/test contract)
        return Cow::Owned(out);
    }
    // Also make the model's half-transparent rim around a filled part opaque, so no faint
    // ring or seam is left where it was
    let rim = dilate(&filled, width, height, around);
    let mut seen = vec![0u8; n];
    let mut queue: Vec<u32> = Vec::new();
    for p in 0..n {
        if filled[p] != 0 || (rim[p] != 0 && (matte[p] >= 128 || outside[p] == 0)) {
            out[p] = 255;
            seen[p] = 1;
            queue.push(p as u32);
        }
    }
    if queue.is_empty() {
        return Cow::Owned(out);
    }

    // ...and the haze around it: the model fades out over a wide band before it gives up on
    // glass, so a restored part would sit in a half-transparent halo. Followed from the
    // filled part through half-transparent product that is clear glass in the photo,
    // staying clear of anything still transparent (the product's own soft outer edge is
    // not haze)
    let clear: Vec<u8> = out.iter().map(|&v| u8::from(v < 128)).collect();
    let near_clear = dilate(&clear, width, height, around);
    let mut head = 0;
    while head < queue.len() {
        let p = queue[head] as usize;
        head += 1;
        neighbours(p, width, n, |q| {
            if seen[q] != 0 || near_clear[q] != 0 || out[q] < 128 || out[q] >= HAZE || !is_glass(rgba, q) {
                return;
            }
            seen[q] = 1;
            out[q] = 255;
            queue.push(q as u32);
        });
    }
    Cow::Owned(out)
}

#[cfg(test)]
#[path = "glass_seal_test.rs"]
mod tests;
