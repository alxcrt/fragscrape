//! Timings of the pixels part, comparable with tools/bench/pixels.cjs (the TypeScript on the same inputs).
//!
//! The pictures are tools/bench/pixels/ (written by tools/bench/pixels-inputs.cjs); the names
//! of the cases are the ones the script prints.
//!
//!   cargo bench --bench pixels
//!   cargo bench --bench pixels -- encode      the cases whose name contains "encode"
//!
//! `matte_isnet` is the model itself (ISNet, two threads, in this process) and is timed when
//! its file is there: ~/.cache/fragscrape/models/isnet-general-use.onnx, or the folder
//! FRAGSCRAPE_MODELS names (see src/catalog/image_ai_test.rs for where the file comes from).

use std::hint::black_box;
use std::path::Path;
use std::time::Duration;

use criterion::{Criterion, criterion_group, criterion_main};

use fragscrape::catalog::cutout::opaque_bounds;
use fragscrape::catalog::glass_seal::seal_glass;
use fragscrape::catalog::image_ai;
use fragscrape::catalog::image_process::{is_placeholder, photo_stats, refine_matte, white_border_ratio, with_alpha};
use fragscrape::catalog::image_variant::{Format, Variant, render_variant};
use fragscrape::config::BackgroundModel;
use fragscrape::errors::Result;
use fragscrape::pixels::{self, Fit, Image, Kernel, fit_inside};

fn input(name: &str) -> Vec<u8> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tools/bench/pixels").join(name);
    std::fs::read(&path).unwrap_or_else(|err| panic!("{}: {err}", path.display()))
}

/// service.ts's renderImage from the photo and the model's mask on, without the model: the
/// photo at no more than 1440 pixels, the mask brought to its size and refined (or its
/// clear glass repaired), and the cut-out stored as WebP in three sizes.
fn cutout(photo: &[u8], mask: &Image, seal: bool) -> Result<[Vec<u8>; 3]> {
    let photo = pixels::decode(photo)?.resize_inside(1440, 1440, true, Kernel::Lanczos3)?.into_rgba();
    let (width, height) = (photo.width, photo.height);
    black_box(white_border_ratio(&photo.data, width, height));
    let alpha = mask.resize(width, height, Kernel::Lanczos3)?;
    let refined =
        if seal { seal_glass(&alpha.data, width, height, &photo.data).into_owned() } else { refine_matte(&alpha.data, width, height, Some(&photo.data)) };
    drop(alpha);
    let cut = Image::from_raw(width, height, 4, with_alpha(photo.data, &refined))?;
    let stored = |side: usize| -> Result<Vec<u8>> {
        let (w, h) = fit_inside(width, height, side, side, true);
        if (w, h) == (width, height) { pixels::encode_webp(&cut, 85, 95, 5) } else { pixels::encode_webp(&cut.resize(w, h, Kernel::Lanczos3)?, 85, 95, 5) }
    };
    Ok([stored(240)?, stored(720)?, stored(1440)?])
}

fn timings(c: &mut Criterion) {
    let photo = input("photo-1500.jpg");
    let mask = pixels::decode(&input("matte-1024.png")).expect("the mask");
    let mask = Image::from_raw(mask.width, mask.height, 1, mask.channel(0).expect("its first channel")).expect("a grey picture");
    let glass = pixels::decode_rgba(&input("glass-1024.webp")).expect("the photo at the model's size");
    let stored = input("cutout-720.webp");
    let cut = pixels::decode(&stored).expect("the cut-out");
    let flat = cut.clone().flatten([255, 255, 255]);
    let bottle = opaque_bounds(&cut.data, cut.width, cut.height);

    let mut group = c.benchmark_group("pixels");
    group.sample_size(20).warm_up_time(Duration::from_secs(1)).measurement_time(Duration::from_secs(4));

    group.bench_function("decode_jpeg_1500", |b| b.iter(|| pixels::decode(black_box(&photo)).expect("decoded")));
    for width in [240, 720, 1440] {
        group.bench_function(format!("jpeg_1500_to_webp_{width}"), |b| {
            b.iter(|| {
                let image = pixels::decode_for_resize(black_box(&photo), width, width, Fit::Inside)
                    .and_then(|image| image.resize_inside(width, width, true, Kernel::Lanczos3))
                    .expect("resized");
                pixels::encode_webp(&image, 85, 95, 4).expect("encoded")
            });
        });
    }
    group.bench_function("seal_glass_1024", |b| b.iter(|| seal_glass(black_box(&mask.data), 1024, 1024, black_box(&glass.data)).into_owned()));
    group.bench_function("refine_matte_1024", |b| b.iter(|| refine_matte(black_box(&mask.data), 1024, 1024, Some(black_box(&glass.data)))));
    group.bench_function("cutout_refine_matte", |b| b.iter(|| cutout(black_box(&photo), &mask, false).expect("cut out")));
    group.bench_function("cutout_seal_glass", |b| b.iter(|| cutout(black_box(&photo), &mask, true).expect("cut out")));
    group.bench_function("photo_stats", |b| b.iter(|| photo_stats(black_box(&photo)).expect("measured")));
    group.bench_function("is_placeholder", |b| b.iter(|| is_placeholder(black_box(&photo)).expect("compared")));
    group.bench_function("encode_webp_effort_4", |b| b.iter(|| pixels::encode_webp(black_box(&cut), 85, 95, 4).expect("encoded")));
    group.bench_function("encode_webp_effort_5", |b| b.iter(|| pixels::encode_webp(black_box(&cut), 85, 95, 5).expect("encoded")));
    group.bench_function("encode_png_level_1", |b| b.iter(|| pixels::encode_png(black_box(&cut), 1).expect("encoded")));
    group.bench_function("encode_png_level_8", |b| b.iter(|| pixels::encode_png(black_box(&cut), 8).expect("encoded")));
    group.bench_function("encode_jpeg", |b| b.iter(|| pixels::encode_jpeg(black_box(&flat), 86).expect("encoded")));
    group.bench_function("encode_avif", |b| b.iter(|| pixels::encode_avif(black_box(&cut), 62, 3).expect("encoded")));
    // An image made to order from the stored cut-out: trimmed to the bottle, 480 pixels, in each format
    for format in [Format::Webp, Format::Avif, Format::Png, Format::Jpg] {
        let variant = Variant { width: 480, trim: true, pad: 0.0, bg: (format == Format::Jpg).then(|| "ffffff".to_owned()), format };
        group.bench_function(format!("variant_{}", format.name()), |b| {
            b.iter(|| render_variant(black_box(&stored), &variant, bottle.as_ref()).expect("rendered"));
        });
    }
    let models = std::env::var("FRAGSCRAPE_MODELS").unwrap_or_else(|_| format!("{}/.cache/fragscrape/models", std::env::var("HOME").unwrap_or_default()));
    if Path::new(&models).join("isnet-general-use.onnx").exists() {
        // The photo as the service sends it, the mask at the size the photo is cut out at
        let settings = BackgroundModel { name: "isnet".to_owned(), directory: models, threads: 2, idle_seconds: 0 };
        group.sample_size(10).measurement_time(Duration::from_secs(20));
        group.bench_function("matte_isnet", |b| b.iter(|| image_ai::matte(&settings, black_box(&photo), 1440, 1440).expect("a mask")));
    } else {
        eprintln!("matte_isnet: not timed, no isnet-general-use.onnx in {models}");
    }
    group.finish();
}

criterion_group!(benches, timings);
criterion_main!(benches);
