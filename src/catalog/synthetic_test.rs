//! Synthetic studio photos and model masks, drawn from the scenes in the golden files
//! exactly as tools/golden/scenes.cjs draws them (whole numbers only, so both languages
//! get the same pixels). Shared by the tests of glass_seal and image_process.

use serde::Deserialize;
use serde_json::Value;
use sha2::{Digest, Sha256};

/// A scene as a golden file holds it: a size and a drawing step per line.
#[derive(Debug, Deserialize)]
pub struct Scene {
    pub name: String,
    pub width: usize,
    pub height: usize,
    ops: Vec<String>,
}

/// The photo (RGBA, opaque) and the mask of a scene.
pub struct Drawn {
    pub rgba: Vec<u8>,
    pub matte: Vec<u8>,
}

/// mulberry32, as in scenes.cjs.
struct Random(u32);

impl Random {
    fn next(&mut self) -> u32 {
        self.0 = self.0.wrapping_add(0x6d2b_79f5);
        let a = self.0;
        let mut t = (a ^ (a >> 15)).wrapping_mul(1 | a);
        t = t.wrapping_add((t ^ (t >> 7)).wrapping_mul(61 | t)) ^ t;
        t ^ (t >> 14)
    }
}

#[derive(Clone, Copy)]
struct Bounds {
    x0: i64,
    y0: i64,
    x1: i64,
    y1: i64,
}

fn int(value: &Value) -> i64 {
    value.as_i64().expect("a whole number in a scene")
}

fn clamp(v: i64) -> u8 {
    v.clamp(0, 255) as u8
}

fn colour_at(paint: &[Value], x: i64, y: i64, bounds: Bounds) -> [u8; 3] {
    match paint[0].as_str().expect("the kind of a paint") {
        "flat" => [clamp(int(&paint[1])), clamp(int(&paint[2])), clamp(int(&paint[3]))],
        kind @ ("vgrad" | "hgrad") => {
            let vertical = kind == "vgrad";
            let t = if vertical { y - bounds.y0 } else { x - bounds.x0 };
            let length = ((if vertical { bounds.y1 - bounds.y0 } else { bounds.x1 - bounds.x0 }) - 1).max(1);
            std::array::from_fn(|c| clamp(int(&paint[1 + c]) + ((int(&paint[4 + c]) - int(&paint[1 + c])) * t).div_euclid(length)))
        }
        "glassy" => {
            let v = clamp(int(&paint[1]) - ((x % int(&paint[2])) * int(&paint[3])).div_euclid(int(&paint[4])));
            [v, v, v]
        }
        "stripes" => {
            let chosen = if x % int(&paint[1]) < int(&paint[2]) { &paint[3] } else { &paint[4] };
            colour_at(chosen.as_array().expect("a paint"), x, y, bounds)
        }
        other => panic!("paint {other}"),
    }
}

fn box_blur(data: &[u8], width: usize, height: usize, channels: usize, stride: usize, r: i64) -> Vec<u8> {
    let pass = |src: &[u8], horizontal: bool| {
        let mut out = src.to_vec();
        for y in 0..height as i64 {
            for x in 0..width as i64 {
                for c in 0..channels {
                    let (mut sum, mut count) = (0u32, 0u32);
                    for d in -r..=r {
                        let (xx, yy) = if horizontal { (x + d, y) } else { (x, y + d) };
                        if xx < 0 || yy < 0 || xx >= width as i64 || yy >= height as i64 {
                            continue;
                        }
                        sum += u32::from(src[(yy as usize * width + xx as usize) * stride + c]);
                        count += 1;
                    }
                    out[(y as usize * width + x as usize) * stride + c] = (sum / count) as u8;
                }
            }
        }
        out
    };
    pass(&pass(data, true), false)
}

impl Scene {
    pub fn draw(&self) -> Drawn {
        let (width, height) = (self.width, self.height);
        let n = width * height;
        let mut rgba = vec![255u8; n * 4];
        let mut matte = vec![0u8; n];
        let put = |rgba: &mut [u8], matte: &mut [u8], x: i64, y: i64, paint: &Value, alpha: i64, bounds: Bounds| {
            if x < 0 || y < 0 || x >= width as i64 || y >= height as i64 {
                return;
            }
            let p = y as usize * width + x as usize;
            if let Some(paint) = paint.as_array() {
                rgba[p * 4..p * 4 + 3].copy_from_slice(&colour_at(paint, x, y, bounds));
            }
            if alpha >= 0 {
                matte[p] = alpha as u8;
            }
        };
        for line in &self.ops {
            let op: Vec<Value> = serde_json::from_str(line).expect("a drawing step");
            match op[0].as_str().expect("the name of a step") {
                "fill" => {
                    for pixel in rgba.as_chunks_mut::<4>().0 {
                        pixel[..3].copy_from_slice(&[clamp(int(&op[1])), clamp(int(&op[2])), clamp(int(&op[3]))]);
                    }
                }
                "rect" => {
                    let bounds = Bounds { x0: int(&op[1]), y0: int(&op[2]), x1: int(&op[3]), y1: int(&op[4]) };
                    for y in bounds.y0..bounds.y1 {
                        for x in bounds.x0..bounds.x1 {
                            put(&mut rgba, &mut matte, x, y, &op[5], int(&op[6]), bounds);
                        }
                    }
                }
                "ellipse" => {
                    let (cx, cy, rx, ry) = (int(&op[1]), int(&op[2]), int(&op[3]), int(&op[4]));
                    let bounds = Bounds { x0: cx - rx, y0: cy - ry, x1: cx + rx + 1, y1: cy + ry + 1 };
                    for y in bounds.y0..bounds.y1 {
                        for x in bounds.x0..bounds.x1 {
                            if (x - cx) * (x - cx) * ry * ry + (y - cy) * (y - cy) * rx * rx <= rx * rx * ry * ry {
                                put(&mut rgba, &mut matte, x, y, &op[5], int(&op[6]), bounds);
                            }
                        }
                    }
                }
                "noise" => {
                    let (amp, mode) = (int(&op[2]), int(&op[3]));
                    let mut random = Random(int(&op[1]) as u32);
                    for p in 0..n {
                        let v: [i64; 3] = std::array::from_fn(|_| i64::from(random.next() % (2 * amp as u32 + 1)) - amp);
                        if mode == 1 && matte[p] != 0 {
                            continue;
                        }
                        for c in 0..3 {
                            rgba[p * 4 + c] = clamp(i64::from(rgba[p * 4 + c]) + if mode == 2 { v[c] } else { v[0] });
                        }
                    }
                }
                "matteNoise" => {
                    let amp = int(&op[2]);
                    let mut random = Random(int(&op[1]) as u32);
                    for value in matte.iter_mut() {
                        let v = i64::from(random.next() % (2 * amp as u32 + 1)) - amp;
                        if *value > 0 && *value < 255 {
                            *value = clamp(i64::from(*value) + v);
                        }
                    }
                }
                "blurMatte" => matte = box_blur(&matte, width, height, 1, 1, int(&op[1])),
                "blurPhoto" => rgba = box_blur(&rgba, width, height, 3, 4, int(&op[1])),
                other => panic!("step {other}"),
            }
        }
        Drawn { rgba, matte }
    }
}

/// SHA-256 of a buffer, in hex: how the golden files hold a whole mask.
pub fn sha256(data: &[u8]) -> String {
    Sha256::digest(data).iter().map(|byte| format!("{byte:02x}")).collect()
}
