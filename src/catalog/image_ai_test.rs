//! The TypeScript has no Jest tests for imageAi.ts. These hold its numbers
//! (tools/golden/image_ai.cjs): what `matte` gives the model and makes of its answer, got
//! from the TypeScript with a stand-in in ONNX Runtime's place, and the masks of ISNet
//! itself through onnxruntime-node, which are compared when the model's file is on this
//! machine.

use std::collections::BTreeMap;

use serde::Deserialize;
use sha2::{Digest, Sha256};

use super::*;
use crate::config::Config;
use crate::pixels::{decode, psnr};

fn golden(name: &str) -> Vec<u8> {
    let path = format!("{}/tests/golden/{name}", env!("CARGO_MANIFEST_DIR"));
    std::fs::read(&path).unwrap_or_else(|err| panic!("{path}: {err}"))
}

fn sha256(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().map(|byte| format!("{byte:02x}")).collect()
}

/// Bytes from a seed (mulberry32), as tools/golden/image_ai.cjs draws them.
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

/// What a model might answer, by name: the numbers of `answer` in tools/golden/image_ai.cjs.
fn answer(kind: &str) -> Vec<f32> {
    let n = SIZE * SIZE;
    let (name, seed) = kind.split_once(':').map_or((kind, None), |(name, seed)| (name, Some(seed.parse::<u32>().expect("a seed"))));
    let length = if name == "long" { 2 * n } else { n };
    let bytes = seed.map(|seed| noise(seed, length));
    (0..length)
        .map(|i| {
            let (x, y) = ((i % SIZE) as f64, ((i / SIZE) % SIZE) as f64);
            let value = match name {
                "flat" => 0.25,
                "ramp" => i as f64 / n as f64,
                "blob" => {
                    let (dx, dy) = ((x - 500.0) / 300.0, (y - 560.0) / 420.0);
                    (6.0 - 12.0 * (dx * dx + dy * dy).sqrt()).clamp(-1.0, 1.0)
                }
                _ => (f64::from(bytes.as_ref().expect("noise")[i]) - 128.0) / 16.0,
            };
            match (name, i) {
                ("nan", i) if i % 7 == 3 => f32::NAN,
                ("inf", 5) => f32::INFINITY,
                ("inf", 9) => f32::NEG_INFINITY,
                _ => value as f32,
            }
        })
        .collect()
}

#[derive(Deserialize)]
struct Hashed {
    sha256: String,
    #[serde(default)]
    samples: Vec<(usize, f32)>,
}

#[derive(Deserialize)]
struct Resized {
    kind: String,
    width: usize,
    height: usize,
    file: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SessionOptions {
    file: String,
    intra_op_num_threads: usize,
    graph_optimization_level: String,
    enable_cpu_mem_arena: bool,
    enable_mem_pattern: bool,
    execution_mode: String,
    log_severity_level: u8,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Numbers {
    model_id: String,
    mask_needs_refine: bool,
    session: SessionOptions,
    tensors: BTreeMap<String, Hashed>,
    masks: BTreeMap<String, Hashed>,
    resized: Vec<Resized>,
}

#[derive(Deserialize)]
struct Case {
    /// `BG_MODEL` as set; the empty text for not set
    input: String,
    output: Numbers,
}

fn cases() -> Vec<Case> {
    serde_json::from_str(include_str!("../../tests/golden/image_ai/numbers.json")).expect("the golden file")
}

fn settings(name: &str, directory: &str) -> BackgroundModel {
    BackgroundModel { name: name.to_owned(), directory: directory.to_owned(), ..Config::defaults().background_model }
}

#[test]
fn names_the_model_that_is_set_and_bria_for_a_name_that_is_none() {
    let cases = cases();
    assert_eq!(cases.iter().map(|case| case.input.as_str()).collect::<Vec<_>>(), ["bria", "isnet", "birefnet", "no-such-model", ""]);
    for Case { input, output } in &cases {
        // An empty setting is no setting: config.rs makes "bria" of it
        let name = if input.is_empty() { "bria" } else { input };
        config::set(Config { background_model: settings(name, "/app/models"), ..Config::defaults() });
        assert_eq!((model_id(), mask_needs_refine()), (output.model_id.as_str(), output.mask_needs_refine), "{input:?}");
        // The file the TypeScript opens, and how: the settings `open` gives ONNX Runtime
        let options = &output.session;
        assert_eq!(model_named(name).1.file, options.file, "{input:?}");
        assert_eq!(
            (options.graph_optimization_level.as_str(), options.enable_cpu_mem_arena, options.enable_mem_pattern, options.execution_mode.as_str()),
            ("all", false, false, "sequential")
        );
        assert_eq!((options.intra_op_num_threads, options.log_severity_level), (3, 3));
    }
    assert_eq!(MODELS.map(|(name, _)| name), ["bria", "isnet", "birefnet"]);
    assert_eq!(MODELS.map(|(_, model)| model.refine), [false, true, true]);
}

/// A picture that is 1024 x 1024 already is not resized, so the model is given the very
/// numbers the TypeScript gives it: a double-precision `(level / 255 - mean) / deviation`
/// rounded to single precision.
#[test]
fn gives_the_model_the_very_numbers_the_typescript_gives_it() {
    let mut hashed = 0;
    for Case { input, output } in &cases() {
        let model = model_named(input).1;
        for (picture, theirs) in &output.tensors {
            let tensor = tensor_of(model, &golden(&format!("image_ai/files/{picture}"))).unwrap_or_else(|err| panic!("{picture}: {err}"));
            assert_eq!(tensor.len(), 3 * SIZE * SIZE);
            for &(at, value) in &theirs.samples {
                assert_eq!(tensor[at].to_bits(), value.to_bits(), "{input:?} {picture} at {at}: {} and {value}", tensor[at]);
            }
            let bytes: Vec<u8> = tensor.iter().flat_map(|value| value.to_le_bytes()).collect();
            assert_eq!(sha256(&bytes), theirs.sha256, "{input:?} {picture}");
            hashed += 1;
        }
    }
    // A photo as PNG and as JPEG, and a cut-out, whose transparency is dropped
    assert_eq!(hashed, 15);
}

#[test]
fn gives_the_model_a_picture_of_any_size_at_its_own() {
    let model = model_named("isnet").1;
    let tensor = tensor_of(model, &golden("image_process/photos/plain-bottle.jpg")).expect("a tensor");
    assert_eq!(tensor.len(), 3 * SIZE * SIZE);
    // White at the corner: (255 / 255 - 0.5) / 1
    assert_eq!((tensor[0], tensor[SIZE * SIZE], tensor[2 * SIZE * SIZE]), (0.5, 0.5, 0.5));
    assert!(tensor.iter().all(|value| (-0.5..=0.5).contains(value)));
    assert!(tensor_of(model, b"not a picture").is_err());
}

/// The answer spread over 0 to 255 as the TypeScript spreads it: `Math.round`, the range
/// 1 when all is one value, 0 for what is no number, and only the first 1024 x 1024 values
/// of a longer answer. With the sigmoid (birefnet) too: `exp` is the same in both here.
#[test]
fn makes_of_an_answer_the_very_mask_the_typescript_makes() {
    let mut hashed = 0;
    for Case { input, output } in &cases() {
        let model = model_named(input).1;
        for (kind, theirs) in &output.masks {
            let mask = mask_of(model, &answer(kind), SIZE, SIZE).unwrap_or_else(|err| panic!("{kind}: {err}"));
            assert_eq!(mask.len(), SIZE * SIZE);
            assert_eq!(sha256(&mask), theirs.sha256, "{input:?} {kind}");
            hashed += 1;
        }
    }
    assert_eq!(hashed, 40);
    // One value throughout: the range counts as 1, and every pixel is 0
    assert!(mask_of(model_named("bria").1, &answer("flat"), SIZE, SIZE).expect("a mask").iter().all(|&level| level == 0));
    // An answer that is too short is an error here (the TypeScript reads what is not there as no number)
    let short = mask_of(model_named("bria").1, &[0.5; 100], 8, 8).expect_err("too short");
    assert_eq!(short.message(), "the model answered 100 values, not 1024 x 1024");
}

/// At another size the mask goes through the kit's resampler, where the TypeScript's goes
/// through libvips's: a level or two apart at edges.
#[test]
fn brings_the_mask_to_the_size_asked_for_close_to_the_typescripts() {
    let mut resized = 0;
    for Case { input, output } in &cases() {
        let model = model_named(input).1;
        for Resized { kind, width, height, file } in &output.resized {
            let mask = mask_of(model, &answer(kind), *width, *height).expect("a mask");
            assert_eq!(mask.len(), width * height, "{file}");
            // Kept as a lossless WebP, grey: its three channels are the same
            let theirs: Vec<u8> =
                decode(&golden(&format!("image_ai/{file}"))).expect("a picture").data.as_chunks::<3>().0.iter().map(|pixel| pixel[0]).collect();
            let (psnr, worst) = (psnr(&mask, &theirs), mask.iter().zip(&theirs).map(|(a, b)| a.abs_diff(*b)).max().unwrap_or(0));
            assert!(psnr >= 45.0 && worst <= 12, "{file}: {psnr:.2} dB, largest difference {worst}");
            resized += 1;
        }
    }
    assert_eq!(resized, 4);
}

#[test]
fn takes_a_number_into_a_byte_as_a_buffer_does() {
    assert_eq!([0.0, 1.0, 255.0, 256.0, 257.0, -1.0, 300.7].map(to_uint8), [0, 1, 255, 0, 1, 255, 44]);
    assert_eq!([f64::NAN, f64::INFINITY, f64::NEG_INFINITY].map(to_uint8), [0, 0, 0]);
}

#[test]
fn has_no_model_where_its_file_is_not_and_says_so() {
    logger::capture();
    let directory = tempfile::tempdir().expect("a directory");
    let at = directory.path().to_str().expect("a path");
    assert!(matches!(load(&settings("isnet", at)), Loaded::Unavailable));
    assert_eq!(
        logger::captured_at(logger::Level::Warn),
        [format!("Background model not found at {at}/isnet-general-use.onnx; using edge-based background removal")]
    );
    // A name that is no model looks for bria's file
    assert!(matches!(load(&settings("no-such-model", at)), Loaded::Unavailable));
    assert_eq!(
        logger::captured_at(logger::Level::Warn),
        [format!("Background model not found at {at}/bria-rmbg-2.0.onnx; using edge-based background removal")]
    );
}

#[test]
fn has_no_model_when_its_file_is_none_and_says_why() {
    logger::capture();
    let directory = tempfile::tempdir().expect("a directory");
    std::fs::write(directory.path().join("isnet-general-use.onnx"), b"not a model").expect("a file");
    assert!(matches!(load(&settings("isnet", directory.path().to_str().expect("a path"))), Loaded::Unavailable));
    let warned = logger::captured_at(logger::Level::Warn);
    assert_eq!(warned.len(), 1);
    assert!(warned[0].starts_with("Could not load background model: "), "{warned:?}");
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Photo {
    file: String,
    /// The size the mask is asked for at
    width: usize,
    height: usize,
    photo_width: usize,
    photo_height: usize,
}

#[derive(Deserialize)]
struct Mask {
    mask: String,
    sha256: String,
    /// The share of the mask that is 128 or more
    solid: f64,
}

#[derive(Deserialize)]
struct IsnetCase {
    input: Photo,
    output: Mask,
}

/// Where the models are on this machine: `FRAGSCRAPE_MODELS`, or ~/.cache/fragscrape/models.
fn models() -> String {
    std::env::var("FRAGSCRAPE_MODELS").unwrap_or_else(|_| format!("{}/.cache/fragscrape/models", std::env::var("HOME").unwrap_or_default()))
}

/// What two masks differ by.
#[derive(Debug)]
struct Apart {
    psnr: f64,
    largest: u8,
    /// Pixels in a million that are more than two levels apart
    far: usize,
}

fn apart(ours: &[u8], theirs: &[u8]) -> Apart {
    assert_eq!(ours.len(), theirs.len());
    let far = ours.iter().zip(theirs).filter(|(a, b)| a.abs_diff(**b) > 2).count();
    Apart {
        psnr: psnr(ours, theirs),
        largest: ours.iter().zip(theirs).map(|(a, b)| a.abs_diff(*b)).max().unwrap_or(0),
        far: far * 1_000_000 / ours.len().max(1),
    }
}

/// ISNet through `ort` against ISNet through onnxruntime-node (the same ONNX Runtime, 1.31),
/// on drawn photos.
///
/// Where nothing is resampled (a picture of 1024 x 1024, its mask at that size) the masks
/// are the same, byte for byte: the runtime and all that `matte` does around it are the
/// TypeScript's.
///
/// Where the picture is made smaller for the model the kit's resampler gives the model a
/// picture a level or two from libvips's, and the masks are a few levels apart at edges.
///
/// Where a picture or a mask is enlarged, libvips puts the result half a pixel off centre
/// and the kit does not (see pixels/resize.rs), so an edge of the mask lies half a pixel
/// from where the TypeScript's lies, which is up to half its height in the pixels of that
/// edge; and of a drawing it is unsure of (a box behind a bottle) the model changes its
/// mind over half a pixel. Those are held only to showing the same thing.
///
/// Runs when the model's file is there (170 MB, not in the repository:
/// https://github.com/danielgatis/rembg/releases/download/v0.0.0/isnet-general-use.onnx).
#[test]
fn isnet_gives_the_masks_it_gives_the_typescript() {
    let directory = models();
    if !Path::new(&directory).join("isnet-general-use.onnx").exists() {
        eprintln!(
            "SKIPPED: no isnet-general-use.onnx in {directory} (set FRAGSCRAPE_MODELS to where it is): ISNet's masks are not compared with onnxruntime-node's"
        );
        return;
    }
    logger::capture();
    let cases: Vec<IsnetCase> = serde_json::from_str(include_str!("../../tests/golden/image_ai/isnet.json")).expect("the golden file");
    assert_eq!(cases.len(), 19);
    let settings = settings("isnet", &directory);
    let (mut same, mut reduced, mut enlarged) = (0, Vec::new(), Vec::new());
    for IsnetCase { input, output } in &cases {
        let what = format!("{} at {}x{}", input.file, input.width, input.height);
        let mask = matte(&settings, &golden(&input.file), input.width, input.height).unwrap_or_else(|| panic!("{what}: no mask ({:?})", logger::captured()));
        assert_eq!(mask.len(), input.width * input.height, "{what}");
        // Kept as a lossless WebP, grey: its three channels are the same
        let theirs: Vec<u8> =
            decode(&golden(&format!("image_ai/{}", output.mask))).expect("a picture").data.as_chunks::<3>().0.iter().map(|pixel| pixel[0]).collect();
        assert_eq!(sha256(&theirs), output.sha256, "{what}");
        let differs = apart(&mask, &theirs);
        let solid = mask.iter().filter(|&&level| level >= 128).count() as f64 / mask.len() as f64;
        let at_models_size = (input.width, input.height) == (SIZE, SIZE);
        if at_models_size && (input.photo_width, input.photo_height) == (SIZE, SIZE) {
            assert_eq!(sha256(&mask), output.sha256, "{what}");
            same += 1;
        } else if at_models_size && input.photo_width > SIZE && input.photo_height > SIZE {
            assert!(differs.psnr >= 55.0 && differs.largest <= 10 && differs.far <= 2000, "{what}: {differs:?}");
            assert!((solid - output.solid).abs() < 0.001, "{what}: {solid:.4} solid, the TypeScript {}", output.solid);
            reduced.push(differs);
        } else {
            assert!(differs.psnr >= 20.0, "{what}: {differs:?}");
            assert!((solid - output.solid).abs() < 0.05, "{what}: {solid:.4} solid, the TypeScript {}", output.solid);
            enlarged.push(differs);
        }
    }
    let summary = |kind: &str, differ: &[Apart]| {
        let (least, largest, far) =
            differ.iter().fold((f64::INFINITY, 0, 0), |(least, largest, far), d| (least.min(d.psnr), largest.max(d.largest), far.max(d.far)));
        eprintln!(
            "ISNet against onnxruntime-node, {} masks {kind}: PSNR {least:.2} dB at the least, largest difference {largest}, at most {far} pixels in a million more than 2 levels apart",
            differ.len()
        );
    };
    eprintln!("ISNet against onnxruntime-node, {same} masks with nothing resampled: the same bytes");
    summary("of a photo made smaller for the model", &reduced);
    summary("with an enlargement on the way", &enlarged);
    assert_eq!((same, reduced.len(), enlarged.len()), (3, 4, 12));
    assert_eq!(logger::captured_at(logger::Level::Warn), Vec::<String>::new());
}
