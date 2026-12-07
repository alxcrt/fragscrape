//! From pixels to the bytes of a file.
//!
//! The settings are the ones the TypeScript gave sharp, and so are the encoders: libwebp,
//! mozjpeg and libaom, each built from source into this program. WebP comes out as sharp's
//! file, byte for byte; JPEG as sharp's scans in a slightly leaner wrapping; PNG smaller.
//! AVIF comes from the same encoder tuned another way: see [`encode_avif`]. All of it is
//! measured against sharp in the tests of this module, and on larger pictures by
//! tools/bench/pixels-quality.cjs.

use super::Image;
use crate::errors::{Error, Result};

fn failed(format: &str, why: impl std::fmt::Display) -> Error {
    Error::new(format!("The picture cannot be written as {format}: {why}"))
}

fn size(image: &Image, format: &str) -> Result<(u32, u32)> {
    let side = |v: usize| u32::try_from(v).map_err(|_| failed(format, "it is too large"));
    Ok((side(image.width)?, side(image.height)?))
}

/// The picture with three or four channels: what every encoder here takes.
fn colour(image: &Image) -> std::borrow::Cow<'_, Image> {
    if image.channels == 1 { std::borrow::Cow::Owned(image.clone().into_rgb()) } else { std::borrow::Cow::Borrowed(image) }
}

/// The picture as lossy WebP (`.webp({ quality, alphaQuality, effort })`).
///
/// The encoder is libwebp, in the version sharp links, configured as libvips configures
/// it: the same pixels give the same file. An alpha channel is encoded on a second thread.
pub fn encode_webp(image: &Image, quality: u8, alpha_quality: u8, effort: u8) -> Result<Vec<u8>> {
    let (width, height) = size(image, "WebP")?;
    let image = colour(image);
    let config = webpx::EncoderConfig::new().quality(f32::from(quality.min(100))).alpha_quality(alpha_quality.min(100)).method(effort.min(6)).thread_level(1);
    let encoded = if image.channels == 4 {
        config.encode_rgba(&image.data, width, height, webpx::Unstoppable)
    } else {
        config.encode_rgb(&image.data, width, height, webpx::Unstoppable)
    };
    encoded.map_err(|err| failed("WebP", err))
}

/// The picture as AVIF (`.avif({ quality, effort })`), colour at full resolution (4:4:4)
/// as sharp writes it.
///
/// The encoder is libaom, as in sharp, reached through libavif where sharp goes through
/// libheif, and set up the same (every frame a key frame, `tune=ssim`, the same quantizer
/// for a quality): the picture in the file is sharp's to a hundredth of a decibel, the file
/// a per cent larger at most (30 bytes of it are the container's). A cut-out is written in
/// half of sharp's time. A photo full of grain takes two to three times sharp's: its libaom
/// is two releases newer (3.13), and faster on such pictures. The numbers are in the tests
/// and in tools/bench/pixels-quality.cjs.
///
/// A picture with an alpha channel in which nothing is transparent is written without it
/// (libavif leaves such a plane out; sharp's file has one, of a few hundred bytes).
pub fn encode_avif(image: &Image, quality: u8, effort: u8) -> Result<Vec<u8>> {
    let (width, height) = size(image, "AVIF")?;
    // libavif counts the bytes of a picture in 32 bits
    if u64::from(width) * u64::from(height) * 4 > u64::from(u32::MAX) {
        return Err(failed("AVIF", "it is too large"));
    }
    let image = colour(image);
    let (quality, alpha_quality, speed) = avif_settings(quality, effort);
    let pixels = libavif::RgbPixels::new(width, height, &image.data).map_err(|err| failed("AVIF", err))?;
    let planes = pixels.to_image(libavif::YuvFormat::Yuv444);
    let mut encoder = libavif::Encoder::new();
    encoder.set_quality(quality).set_alpha_quality(alpha_quality).set_speed(speed).set_max_threads(AVIF_THREADS);
    Ok(encoder.encode(&planes).map_err(|err| failed("AVIF", err))?.to_vec())
}

/// Threads libaom encodes the rows of a picture on. The number is part of the file (other
/// numbers give other bytes), so it is fixed and not the machine's.
const AVIF_THREADS: usize = 4;

/// sharp's AVIF `quality` and `effort` as libavif's quality, alpha quality and speed.
///
/// The qualities are sharp's own numbers: libavif 1.0 and sharp's libheif turn them into
/// the same quantizer, and both set libaom to `tune=ssim` on a still picture. The speed is
/// sharp's translation (libaom's `cpu-used` is 9 less the effort), but for 8: at that speed
/// this libaom (3.11) writes a grainy photo at twenty times the bytes, so effort 1 is run
/// as effort 2.
fn avif_settings(quality: u8, effort: u8) -> (u8, u8, u8) {
    let quality = quality.min(100);
    let speed = match 9 - effort.min(9) {
        8 => 7,
        speed => speed,
    };
    (quality, quality, speed)
}

/// The picture as PNG (`.png({ compressionLevel })`), `compression_level` from 0 to 9 as
/// zlib counts. Lossless, so only bytes and time differ from sharp's.
///
/// sharp filters no row unless asked. Filtering each row by what suits it is worth a
/// quarter of the bytes of a cut-out, and with it level 6 is smaller than sharp's 8 at
/// about the same time; levels 7 and 8 would cost twice that for one per cent, so they
/// are run as 6. A few pictures are better left unfiltered (grain on a white background):
/// both ways are tried on a sample of the rows, and the smaller one is used, unfiltered at
/// the level asked for, which is sharp's own way. Level 1 filters by the row above, or not
/// at all.
pub fn encode_png(image: &Image, compression_level: u8) -> Result<Vec<u8>> {
    use png::DeflateCompression::{Level, NoCompression};
    let (filtered, unfiltered) = match compression_level {
        0 => return write_png(image, NoCompression, png::Filter::NoFilter),
        1 => ((Level(1), png::Filter::Up), (Level(1), png::Filter::NoFilter)),
        level => ((Level(if level >= 9 { 9 } else { level.min(6) }), png::Filter::Adaptive), (Level(level.min(9)), png::Filter::NoFilter)),
    };
    let Some(sample) = png_sample(image) else {
        // A small picture is its own sample
        let (a, b) = (write_png(image, filtered.0, filtered.1)?, write_png(image, unfiltered.0, unfiltered.1)?);
        return Ok(if b.len() < a.len() { b } else { a });
    };
    let size = |(deflate, filter)| png_encoded_len(&sample, deflate, filter);
    let (deflate, filter) = if size(unfiltered)? < size(filtered)? { unfiltered } else { filtered };
    write_png(image, deflate, filter)
}

/// Sink that counts encoded bytes without allocating an output buffer (used to compare PNG filters).
struct CountingWriter(usize);

impl std::io::Write for CountingWriter {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0 += buf.len();
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn png_encoded_len(image: &Image, deflate: png::DeflateCompression, filter: png::Filter) -> Result<usize> {
    let mut counter = CountingWriter(0);
    encode_png_into(image, deflate, filter, &mut counter)?;
    Ok(counter.0)
}

/// Rows from all over a large picture, in bands of eight: enough to tell which filter suits it.
fn png_sample(image: &Image) -> Option<Image> {
    const BAND: usize = 8;
    const BANDS: usize = 8;
    if image.height < 4 * BAND * BANDS {
        return None;
    }
    let row = image.width * image.channels;
    let mut data = Vec::with_capacity(BAND * BANDS * row);
    for band in 0..BANDS {
        let top = band * (image.height - BAND) / (BANDS - 1);
        data.extend_from_slice(&image.data[top * row..(top + BAND) * row]);
    }
    Some(Image { width: image.width, height: BAND * BANDS, channels: image.channels, data })
}

fn encode_png_into(image: &Image, deflate: png::DeflateCompression, filter: png::Filter, out: impl std::io::Write) -> Result<()> {
    let (width, height) = size(image, "PNG")?;
    let mut encoder = png::Encoder::new(out, width, height);
    encoder.set_color(match image.channels {
        1 => png::ColorType::Grayscale,
        3 => png::ColorType::Rgb,
        _ => png::ColorType::Rgba,
    });
    encoder.set_depth(png::BitDepth::Eight);
    encoder.set_deflate_compression(deflate);
    encoder.set_filter(filter);
    let mut writer = encoder.write_header().map_err(|err| failed("PNG", err))?;
    writer.write_image_data(&image.data).map_err(|err| failed("PNG", err))?;
    writer.finish().map_err(|err| failed("PNG", err))
}

fn write_png(image: &Image, deflate: png::DeflateCompression, filter: png::Filter) -> Result<Vec<u8>> {
    let mut out = Vec::with_capacity(image.data.len() / 4 + 1024);
    encode_png_into(image, deflate, filter, &mut out)?;
    Ok(out)
}

/// The picture as JPEG (`.jpeg({ quality, mozjpeg: true })`): progressive, with trellis
/// quantisation, optimised scans and the quantisation tables sharp's `mozjpeg` switch
/// chooses, colour at half resolution (4:2:0) as sharp writes it at every quality.
/// JPEG has no transparency: an alpha channel is dropped, so flatten first.
///
/// The encoder is mozjpeg itself, in its "smallest file" profile, which is what sharp's
/// switch turns on one setting at a time: the scans are sharp's, byte for byte. The tables
/// before them are written together where sharp writes each on its own, and as sharp's
/// file this one has no JFIF segment: 8 bytes fewer than sharp's in all.
pub fn encode_jpeg(image: &Image, quality: u8) -> Result<Vec<u8>> {
    size(image, "JPEG")?;
    if image.width > JPEG_SIDE || image.height > JPEG_SIDE {
        return Err(failed("JPEG", "it is too large"));
    }
    let space = match image.channels {
        1 => mozjpeg::ColorSpace::JCS_GRAYSCALE,
        3 => mozjpeg::ColorSpace::JCS_RGB,
        // The fourth byte of a pixel is passed over
        _ => mozjpeg::ColorSpace::JCS_EXT_RGBX,
    };
    // libjpeg leaves what it cannot do by unwinding the stack: caught, it is an error
    let written = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| -> std::io::Result<Vec<u8>> {
        let mut compress = mozjpeg::Compress::new(space);
        compress.set_size(image.width, image.height);
        compress.set_quality(f32::from(quality.clamp(1, 100)));
        if image.channels != 1 {
            compress.set_chroma_sampling_pixel_sizes((2, 2), (2, 2));
        }
        let mut lines = compress.start_compress(Vec::with_capacity(image.data.len() / 16 + 1024))?;
        lines.write_scanlines(&image.data)?;
        lines.finish()
    }));
    let mut file = match written {
        Ok(file) => file.map_err(|err| failed("JPEG", err))?,
        Err(_) => return Err(failed("JPEG", "the encoder gave up")),
    };
    // The JFIF segment says nothing a reader needs (no density is set): sharp's files have none
    if let Some(&[0xFF, 0xE0, hi, lo]) = file.get(2..6) {
        let length = usize::from(u16::from_be_bytes([hi, lo]));
        file.drain(2..(4 + length).min(file.len()));
    }
    Ok(file)
}

/// The longest side a JPEG file can state.
const JPEG_SIDE: usize = 65_535;
