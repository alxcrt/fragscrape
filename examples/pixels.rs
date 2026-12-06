//! The pixel kit from the command line: for measuring peak memory and for comparing its
//! output with sharp's (tools/bench/pixels.cjs, tools/bench/pixels-quality.cjs).
//!
//!   cargo build --release --example pixels
//!   /usr/bin/time -v target/release/examples/pixels cutout tools/bench/pixels/photo-1500.jpg tools/bench/pixels/matte-1024.png /tmp/cut
//!
//! Commands:
//!   info <in>                                  width, height, channels, format, alpha, orientation
//!   decode <in> <out.raw>                      the pixels as they are decoded
//!   resize <in> <width> <height> <out.raw>     decode for that size, then fit inside it
//!   encode <in> <webp|avif|png|jpeg> <quality or level> <effort> <out>
//!   variant <in> <width> <out.webp>            decode, fit inside width x width, WebP 85/95/4
//!   cutout <photo> <mask> <out> [seal]         the whole path from a photo and the model's mask to the stored
//!                                              cut-outs <out>-240.webp, -720.webp, -1440.webp; with "seal" the
//!                                              clear glass of the mask is repaired, without it the mask is refined
//!   render <stored> <width> <webp|avif|png|jpg> <out>
//!                                              an image made to order from a stored cut-out: trimmed to the
//!                                              bottle, fit inside width x width (image_variant.rs)
//!   matte <photo> <width> <height> [times]     the model's mask for a photo, computed in this process; the time
//!                                              of each and the memory held at the end
//!   worker <photo> <width> <height> <idle seconds> [times]
//!                                              the same through the image worker, as the service asks for it:
//!                                              this program started again as the worker. Prints the time of
//!                                              each mask and the memory the worker holds; then, with an idle
//!                                              time, waits for the worker to end by itself and asks once more
//!
//! The model of `matte` and `worker` is `BG_MODEL` (isnet when not set) with `BG_MODEL_THREADS`
//! threads (2), its file in `BG_MODEL_DIR` (~/.cache/fragscrape/models).

use std::process::ExitCode;
use std::time::{Duration, Instant};

use bytes::Bytes;
use fragscrape::catalog::cutout::opaque_bounds;
use fragscrape::catalog::glass_seal::seal_glass;
use fragscrape::catalog::image_ai;
use fragscrape::catalog::image_process::{refine_matte, white_border_ratio, with_alpha};
use fragscrape::catalog::image_variant::{Format, Variant, render_variant};
use fragscrape::catalog::image_worker;
use fragscrape::catalog::image_worker_client::{matte_in_worker, stop_image_worker};
use fragscrape::config::{self, BackgroundModel, Config};
use fragscrape::errors::{Error, Result};
use fragscrape::pixels::{self, Image, Kernel, fit_inside};
use fragscrape::{logger, rt};

fn read(path: &str) -> Result<Vec<u8>> {
    std::fs::read(path).map_err(|err| Error::new(format!("{path}: {err}")))
}

fn write(path: &str, data: &[u8]) -> Result<()> {
    std::fs::write(path, data).map_err(|err| Error::new(format!("{path}: {err}")))
}

fn number(text: &str) -> Result<usize> {
    text.parse().map_err(|_| Error::new(format!("{text} is not a number")))
}

fn describe(image: &Image) {
    println!("{} {} {}", image.width, image.height, image.channels);
}

/// service.ts's renderImage from the photo and the model's mask on, without the model (as
/// benches/pixels.rs and tools/bench/pixels.cjs time it): the photo at no more than 1440
/// pixels, the mask brought to its size and refined (or, with `seal`, its clear glass
/// repaired), and the cut-out stored as WebP in three sizes.
fn cutout(photo: &[u8], mask: &[u8], seal: bool) -> Result<[Vec<u8>; 3]> {
    let photo = pixels::decode(photo)?.resize_inside(1440, 1440, true, Kernel::Lanczos3)?.into_rgba();
    let (width, height) = (photo.width, photo.height);
    white_border_ratio(&photo.data, width, height);
    let mask = pixels::decode(mask)?;
    let mask = Image::from_raw(mask.width, mask.height, 1, mask.channel(0)?)?;
    let alpha = mask.resize(width, height, Kernel::Lanczos3)?;
    drop(mask);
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

/// The model the environment names, as the service's settings name it; ISNet from
/// ~/.cache/fragscrape/models on two threads when nothing is set.
fn model(idle_seconds: u64) -> Result<BackgroundModel> {
    let set = |name: &str| std::env::var(name).ok().filter(|value| !value.is_empty());
    Ok(BackgroundModel {
        name: set("BG_MODEL").unwrap_or_else(|| "isnet".to_owned()),
        directory: set("BG_MODEL_DIR").unwrap_or_else(|| format!("{}/.cache/fragscrape/models", std::env::var("HOME").unwrap_or_default())),
        threads: set("BG_MODEL_THREADS").map_or(Ok(2), |threads| number(&threads))?,
        idle_seconds,
    })
}

/// What a process holds in memory now and at its most, in MB.
fn memory(pid: u32) -> Option<(f64, f64)> {
    let status = std::fs::read_to_string(format!("/proc/{pid}/status")).ok()?;
    let mb = |name: &str| status.lines().find_map(|line| line.strip_prefix(name)?.trim().strip_suffix("kB")?.trim().parse::<f64>().ok()).map(|kb| kb / 1024.0);
    Some((mb("VmRSS:")?, mb("VmHWM:")?))
}

/// The processes this one has started and that still run.
fn children() -> Vec<u32> {
    let own = std::process::id().to_string();
    let started_here = |pid: &u32| {
        // "pid (name) state parent ...": the name may hold anything, a bracket too
        let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).unwrap_or_default();
        let mut after_name = stat.rsplit_once(") ").map_or("", |(_, rest)| rest).split(' ');
        after_name.next().is_some_and(|state| state != "Z") && after_name.next() == Some(own.as_str())
    };
    let processes = std::fs::read_dir("/proc").into_iter().flatten().flatten().filter_map(|entry| entry.file_name().to_str()?.parse().ok());
    processes.filter(started_here).collect()
}

fn say_memory(of: &str, pid: u32) {
    match memory(pid) {
        Some((now, most)) => println!("{of}\t{now:.1} MB now, {most:.1} MB at its most"),
        None => println!("{of}\tgone"),
    }
}

/// Masks through the image worker, as the service asks for them, and what the worker holds.
async fn worker(photo: Bytes, width: usize, height: usize, idle_seconds: u64, times: usize) -> Result<()> {
    let masks = |times: usize| {
        let photo = photo.clone();
        async move {
            for nth in 1..=times {
                let began = Instant::now();
                let mask = matte_in_worker(photo.clone(), width, height).await.ok_or_else(|| Error::new(format!("No mask: {:?}", logger::captured())))?;
                println!("mask {nth}\t{:.0} ms\t{} bytes", began.elapsed().as_secs_f64() * 1000.0, mask.len());
            }
            Ok::<(), Error>(())
        }
    };
    masks(times).await?;
    for pid in children() {
        say_memory(&format!("worker {pid}"), pid);
    }
    if idle_seconds > 0 {
        let began = Instant::now();
        while !children().is_empty() {
            if began.elapsed() > Duration::from_secs(idle_seconds + 60) {
                return Err(Error::new("The worker did not end by itself"));
            }
            rt::sleep(50).await;
        }
        println!("worker gone\t{:.1} s after its last mask: it holds nothing", began.elapsed().as_secs_f64());
        // The next request starts it again, and the model is loaded again
        masks(1).await?;
        for pid in children() {
            say_memory(&format!("worker {pid}"), pid);
        }
    }
    say_memory("service", std::process::id());
    stop_image_worker();
    for (level, line) in logger::captured() {
        println!("log\t{}\t{line}", level.name());
    }
    Ok(())
}

fn run(args: &[String]) -> Result<()> {
    let arg = |at: usize| args.get(at).map(String::as_str).ok_or_else(|| Error::new("An argument is missing: see the head of examples/pixels.rs"));
    match arg(0)? {
        "info" => {
            let meta = pixels::metadata(&read(arg(1)?)?)?;
            println!("{} {} {:?} alpha={} orientation={}", meta.width, meta.height, meta.format, meta.has_alpha, meta.orientation);
        }
        "decode" => {
            let image = pixels::decode(&read(arg(1)?)?)?;
            describe(&image);
            write(arg(2)?, &image.data)?;
        }
        "resize" => {
            let (width, height) = (number(arg(2)?)?, number(arg(3)?)?);
            let image = pixels::decode(&read(arg(1)?)?)?.resize_inside(width, height, false, Kernel::Lanczos3)?;
            describe(&image);
            write(arg(4)?, &image.data)?;
        }
        "encode" => {
            let image = pixels::decode(&read(arg(1)?)?)?;
            let (quality, effort) = (number(arg(3)?)? as u8, number(arg(4)?)? as u8);
            let encoded = match arg(2)? {
                "webp" => pixels::encode_webp(&image, quality, 95, effort)?,
                "avif" => pixels::encode_avif(&image, quality, effort)?,
                "png" => pixels::encode_png(&image, quality)?,
                "jpeg" => pixels::encode_jpeg(&image.flatten([255, 255, 255]), quality)?,
                other => return Err(Error::new(format!("No format {other}"))),
            };
            write(arg(5)?, &encoded)?;
        }
        "variant" => {
            let width = number(arg(2)?)?;
            let image = pixels::decode(&read(arg(1)?)?)?.resize_inside(width, width, true, Kernel::Lanczos3)?;
            write(arg(3)?, &pixels::encode_webp(&image, 85, 95, 4)?)?;
        }
        "cutout" => {
            let sizes = cutout(&read(arg(1)?)?, &read(arg(2)?)?, args.get(4).is_some_and(|word| word == "seal"))?;
            for (side, body) in [240, 720, 1440].iter().zip(&sizes) {
                write(&format!("{}-{side}.webp", arg(3)?), body)?;
            }
        }
        "render" => {
            let stored = read(arg(1)?)?;
            let format = Format::of_extension(arg(3)?).ok_or_else(|| Error::new(format!("No format {}", args[3])))?;
            let cut = pixels::decode_rgba(&stored)?;
            let bottle = opaque_bounds(&cut.data, cut.width, cut.height);
            drop(cut);
            let variant = Variant { width: number(arg(2)?)? as u32, trim: true, pad: 0.0, bg: (format == Format::Jpg).then(|| "ffffff".to_owned()), format };
            write(arg(4)?, &render_variant(&stored, &variant, bottle.as_ref())?)?;
        }
        "matte" => {
            let photo = read(arg(1)?)?;
            let (width, height) = (number(arg(2)?)?, number(arg(3)?)?);
            let settings = model(0)?;
            logger::capture();
            for nth in 1..=args.get(4).map_or(Ok(1), |times| number(times))? {
                let began = Instant::now();
                let mask = image_ai::matte(&settings, &photo, width, height).ok_or_else(|| Error::new(format!("No mask: {:?}", logger::captured())))?;
                println!("mask {nth}\t{:.0} ms\t{} bytes", began.elapsed().as_secs_f64() * 1000.0, mask.len());
            }
            say_memory("process", std::process::id());
        }
        "worker" => {
            let photo = Bytes::from(read(arg(1)?)?);
            let (width, height, idle_seconds) = (number(arg(2)?)?, number(arg(3)?)?, number(arg(4)?)? as u64);
            let times = args.get(5).map_or(Ok(3), |times| number(times))?;
            let mut settings = Config::defaults();
            settings.background_model = model(idle_seconds)?;
            config::set(settings);
            logger::capture();
            rt::run(worker(photo, width, height, idle_seconds, times))?;
        }
        other => return Err(Error::new(format!("No command {other}"))),
    }
    Ok(())
}

fn main() -> ExitCode {
    // The image worker is this program started again: the line the service's main has too
    if std::env::args().nth(1).as_deref() == Some(image_worker::COMMAND) {
        return image_worker::main();
    }
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("{err}");
            ExitCode::FAILURE
        }
    }
}
