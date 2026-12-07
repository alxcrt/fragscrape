//! AI background removal (salient object segmentation) with ONNX Runtime.
//! Default: BRIA RMBG-2.0 (CC BY-NC 4.0, non-commercial). Trained on product photos:
//! the only model that kept every clear-glass wall, cap and gap right in our tests.
//! Heavy: ~9 GB RAM, ~15-25 s per image on CPU; images are processed once and stored.
//! Full precision on purpose: INT8 quantization notched clear-glass edges.
//! BG_MODEL=isnet (ISNet general-use, Apache-2.0, ~1.5 GB, ~2 s) is the light fallback.
//!
//! The model is loaded once in a process, and that process is the image worker
//! (image_worker.rs): the service itself only asks for the model's name here
//! ([`model_id`], [`mask_needs_refine`]) and never loads it.

use std::path::Path;
use std::sync::{Mutex, PoisonError};

use ort::environment::Environment;
use ort::logging::LogLevel;
use ort::session::Session;
use ort::session::builder::GraphOptimizationLevel;
use ort::value::Tensor;

use crate::config::{self, BackgroundModel};
use crate::errors::{Error, Result};
use crate::pixels::{self, Fit, Image, Kernel};
use crate::{js, logger};

/// How a model is fed and read.
#[derive(Debug, PartialEq)]
struct ModelConfig {
    file: &'static str,
    mean: [f64; 3],
    std: [f64; 3],
    sigmoid: bool,
    refine: bool,
}

const MODELS: [(&str, ModelConfig); 3] = [
    // Product-trained (BiRefNet architecture); its mask is used as-is, like rembg does
    ("bria", ModelConfig { file: "bria-rmbg-2.0.onnx", mean: [0.485, 0.456, 0.406], std: [0.229, 0.224, 0.225], sigmoid: false, refine: false }),
    // Lighter fallbacks; their masks need refineMatte (clear glass, haze)
    ("isnet", ModelConfig { file: "isnet-general-use.onnx", mean: [0.5, 0.5, 0.5], std: [1.0, 1.0, 1.0], sigmoid: false, refine: true }),
    (
        "birefnet",
        ModelConfig {
            file: "BiRefNet-general-bb_swin_v1_tiny-epoch_232.onnx",
            mean: [0.485, 0.456, 0.406],
            std: [0.229, 0.224, 0.225],
            sigmoid: true,
            refine: true,
        },
    ),
];
const SIZE: usize = 1024;

/// The model `BG_MODEL` names, with the name it goes by; a name that is no model means "bria".
fn model_named(name: &str) -> (&'static str, &'static ModelConfig) {
    let (name, model) = MODELS.iter().find(|(known, _)| *known == name).unwrap_or(&MODELS[0]);
    (name, model)
}

/// Identifies renders made by the active model; images from another model get re-rendered.
pub fn model_id() -> &'static str {
    model_named(&config::get().background_model.name).0
}

/// Whether the active model's mask needs post-processing (refineMatte).
pub fn mask_needs_refine() -> bool {
    model_named(&config::get().background_model.name).1.refine
}

/// The model in this process: not asked for yet, not to be had, or loaded.
enum Loaded {
    NotYet,
    Unavailable,
    Ready { session: Session, model: &'static ModelConfig },
}

/// One model in a process, and one inference at a time: whoever holds this runs.
static MODEL: Mutex<Loaded> = Mutex::new(Loaded::NotYet);

/// ONNX Runtime's environment: a process may make one, once.
static ENVIRONMENT: Mutex<Option<Environment>> = Mutex::new(None);

fn environment() -> ort::Result<Environment> {
    let mut made = ENVIRONMENT.lock().unwrap_or_else(PoisonError::into_inner);
    match &*made {
        Some(environment) => Ok(environment.clone()),
        None => Ok(made.insert(ort::init().with_name("fragscrape").build()?).clone()),
    }
}

fn open(file: &str, threads: usize) -> ort::Result<Session> {
    Session::builder(&environment()?)?
        // Without these, the arena kept each image's buffers and grew past 11 GB on the
        // second BRIA run (container OOM); now memory is returned after every inference
        .with_execution_providers([ort::ep::CPU::default().with_arena_allocator(false).build()])?
        .with_memory_pattern(false)?
        .with_intra_threads(threads)?
        .with_optimization_level(GraphOptimizationLevel::All)?
        .with_parallel_execution(false)?
        .with_log_level(LogLevel::Error)?
        .commit_from_file(file)
}

fn load(settings: &BackgroundModel) -> Loaded {
    let (name, model) = model_named(&settings.name);
    let file = format!("{}/{}", settings.directory, model.file);
    if !Path::new(&file).exists() {
        logger::warn(format!("Background model not found at {file}; using edge-based background removal"));
        return Loaded::Unavailable;
    }
    match open(&file, settings.threads) {
        Ok(session) => {
            logger::info(format!("Background model loaded: {name}"));
            Loaded::Ready { session, model }
        }
        Err(err) => {
            logger::warn(format!("Could not load background model: {err}"));
            Loaded::Unavailable
        }
    }
}

/// `value` as a byte of a `Buffer` takes it: its whole part, wrapped around at 256, and
/// 0 for what is no number.
fn to_uint8(value: f64) -> u8 {
    if value.is_finite() { (value.trunc() as i64).rem_euclid(256) as u8 } else { 0 }
}

/// What the model is given of a picture: its colours at 1024 x 1024, each less the model's
/// mean and divided by its deviation, one plane a channel.
fn tensor_of(model: &ModelConfig, image: &[u8]) -> Result<Vec<f32>> {
    let raw = pixels::decode_for_resize(image, SIZE, SIZE, Fit::Fill)?.resize(SIZE, SIZE, Kernel::Lanczos3)?.into_rgb();
    let plane_len = SIZE * SIZE;
    let mut input = vec![0f32; 3 * plane_len];
    // The JavaScript computes in double precision and stores into a Float32Array
    let lut: [[f32; 256]; 3] = std::array::from_fn(|c| std::array::from_fn(|level| ((level as f64 / 255.0 - model.mean[c]) / model.std[c]) as f32));
    let (r_plane, rest) = input.split_at_mut(plane_len);
    let (g_plane, b_plane) = rest.split_at_mut(plane_len);
    for (i, pixel) in raw.data.as_chunks::<3>().0.iter().enumerate() {
        r_plane[i] = lut[0][usize::from(pixel[0])];
        g_plane[i] = lut[1][usize::from(pixel[1])];
        b_plane[i] = lut[2][usize::from(pixel[2])];
    }
    Ok(input)
}

/// The mask of what the model answered: its values spread over 0 to 255, at the size asked for.
fn mask_of(model: &ModelConfig, pred: &[f32], width: usize, height: usize) -> Result<Vec<u8>> {
    let Some(pred) = pred.get(..SIZE * SIZE) else {
        return Err(Error::new(format!("the model answered {} values, not {SIZE} x {SIZE}", pred.len())));
    };
    let (mut min, mut max) = (f64::INFINITY, f64::NEG_INFINITY);
    let mask: Vec<u8> = if model.sigmoid {
        let values: Vec<f32> = pred
            .iter()
            .map(|&p| {
                let v = 1.0 / (1.0 + (-f64::from(p)).exp());
                if v < min {
                    min = v;
                }
                if v > max {
                    max = v;
                }
                v as f32
            })
            .collect();
        let range = match max - min {
            range if range == 0.0 || range.is_nan() => 1.0,
            range => range,
        };
        values.iter().map(|&value| to_uint8(js::round(((f64::from(value) - min) / range) * 255.0))).collect()
    } else {
        // Avoid allocating a 4 MB copy of `pred` for models without sigmoid (bria, isnet)
        for &p in pred {
            let v = f64::from(p);
            if v < min {
                min = v;
            }
            if v > max {
                max = v;
            }
        }
        let range = match max - min {
            range if range == 0.0 || range.is_nan() => 1.0,
            range => range,
        };
        pred.iter().map(|&value| to_uint8(js::round(((f64::from(value) - min) / range) * 255.0))).collect()
    };
    Ok(Image::from_raw(SIZE, SIZE, 1, mask)?.resize(width, height, Kernel::Lanczos3)?.data)
}

fn run(session: &mut Session, model: &ModelConfig, image: &[u8], width: usize, height: usize) -> Result<Vec<u8>> {
    let failed = |err: ort::Error| Error::new(err.to_string());
    let input = Tensor::from_array(([1usize, 3, SIZE, SIZE], tensor_of(model, image)?)).map_err(failed)?;
    let out = session.run(ort::inputs![input]).map_err(failed)?;
    let (_, first) = out.iter().next().ok_or_else(|| Error::new("the model returned no output tensor"))?;
    let (_, pred) = first.try_extract_tensor::<f32>().map_err(failed)?;
    mask_of(model, pred, width, height)
}

/// Alpha matte (one byte per pixel) for an image at the given output size,
/// or `None` when the model is unavailable. Runs one inference at a time.
///
/// `settings` say which model, where its file is and how many threads it computes on;
/// they count the first time, when the model is loaded. Pure computing that takes seconds:
/// the image worker calls it, nothing on the service's thread does.
pub fn matte(settings: &BackgroundModel, image: &[u8], width: usize, height: usize) -> Option<Vec<u8>> {
    let mut loaded = MODEL.lock().unwrap_or_else(PoisonError::into_inner);
    if matches!(*loaded, Loaded::NotYet) {
        *loaded = load(settings);
    }
    let Loaded::Ready { session, model } = &mut *loaded else { return None };
    match run(session, model, image, width, height) {
        Ok(mask) => Some(mask),
        Err(err) => {
            logger::warn(format!("Background model failed: {}", err.message()));
            None
        }
    }
}

#[cfg(test)]
#[path = "image_ai_test.rs"]
mod tests;
