//! From the bytes of a file to pixels.
//!
//! What sharp does when it opens a file is done here once, in the decoder: an embedded
//! colour profile is converted to sRGB, CMYK and grey become RGB, 16 bits become 8. The
//! EXIF orientation is reported and not applied, as with sharp when `.rotate()` is not
//! called (the TypeScript never calls it); [`Image::oriented`] applies it.

use std::io::Cursor;

use image::ImageDecoder;
use image::metadata::Orientation;
use moxcms::{ColorProfile, DataColorSpace, Layout, RenderingIntent, TransformOptions};
use mozjpeg::{ColorSpace, Decompress, Marker};

use super::Image;
use crate::errors::{Error, Result};

/// The file formats pictures arrive in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    /// Baseline or progressive; grey, YCbCr, CMYK and YCCK
    Jpeg,
    /// Every colour type and bit depth, interlaced or not
    Png,
    /// Lossy and lossless, with or without alpha; of an animation, the first frame
    Webp,
    /// The first frame
    Gif,
    /// Recognised, and its size read; its pixels cannot be decoded (see [`decode`])
    Avif,
}

/// What the head of a file says about its picture (`sharp(bytes).metadata()`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Metadata {
    /// Width as stored, before any EXIF orientation
    pub width: usize,
    /// Height as stored, before any EXIF orientation
    pub height: usize,
    /// The format the bytes are in, by their signature
    pub format: Format,
    /// Whether the picture has an alpha channel (`hasAlpha`)
    pub has_alpha: bool,
    /// EXIF orientation, 1 to 8; 1 (upright) when the file says nothing
    pub orientation: u8,
}

/// A picture whose pixels would take more room than this is refused before any of them is
/// decoded. sharp refuses by the number of pixels alone (`limitInputPixels`, 268 million),
/// which lets through a file of a few kilobytes that decodes to gigabytes. The largest
/// picture made here is 1440 pixels wide; a photo of 170 million pixels still fits.
const MAX_DECODED_BYTES: usize = 512 << 20;

/// What a PNG may take beside its pixels: its colour profile once inflated, its text, the
/// decoder's rows. The profile of a file made for it inflates a thousandfold; the largest
/// profiles in use are a few megabytes. One beyond the bound is left out, as one that
/// cannot be used is, and the picture is read without it.
const PNG_SIDE_BYTES: u64 = 8 << 20;

fn unreadable(format: &str, why: impl std::fmt::Display) -> Error {
    Error::new(format!("The {format} picture cannot be read: {why}"))
}

/// The format of a file, by its first bytes.
fn format_of(bytes: &[u8]) -> Option<Format> {
    if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some(Format::Jpeg)
    } else if bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]) {
        Some(Format::Png)
    } else if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        Some(Format::Webp)
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        Some(Format::Gif)
    } else if bytes.len() >= 12 && &bytes[4..8] == b"ftyp" && matches!(&bytes[8..12], b"avif" | b"avis" | b"mif1" | b"msf1") {
        Some(Format::Avif)
    } else {
        None
    }
}

fn known_format(bytes: &[u8]) -> Result<Format> {
    format_of(bytes).ok_or_else(|| Error::new("The data is not a JPEG, PNG, WebP, GIF or AVIF picture"))
}

/// The size of a picture, when its pixels fit: `bytes_per_pixel` is what its decoder
/// writes for each (3 or 4; up to 8 in a PNG of 16 bits).
fn checked(width: usize, height: usize, bytes_per_pixel: usize) -> Result<(usize, usize)> {
    if width == 0 || height == 0 {
        return Err(Error::new("The picture is empty"));
    }
    if width.saturating_mul(height).saturating_mul(bytes_per_pixel) > MAX_DECODED_BYTES {
        return Err(Error::new("The picture exceeds the pixel limit"));
    }
    Ok((width, height))
}

/// Whether a JPEG is in four inks, which its decoder hands out as they are.
fn jpeg_is_cmyk<R>(decoder: &Decompress<R>) -> bool {
    matches!(decoder.color_space(), ColorSpace::JCS_CMYK | ColorSpace::JCS_YCCK)
}

/// A PNG's decoder, its head read. What it may take beside the pixels is bounded.
fn png_decoder(bytes: &[u8]) -> Result<image::codecs::png::PngDecoder<Cursor<&[u8]>>> {
    let mut limits = image::Limits::no_limits();
    limits.max_alloc = Some(PNG_SIDE_BYTES);
    image::codecs::png::PngDecoder::with_limits(Cursor::new(bytes), limits).map_err(|err| unreadable("PNG", err))
}

fn exif_orientation(exif: Option<&[u8]>) -> u8 {
    exif.and_then(Orientation::from_exif_chunk).map_or(1, Orientation::to_exif)
}

/// Size, format, alpha and orientation of a picture, from the head of its file
/// (`sharp(bytes).metadata()`).
pub fn metadata(bytes: &[u8]) -> Result<Metadata> {
    let format = known_format(bytes)?;
    // With each size, what a pixel takes once decoded: a picture too large to decode is refused here already
    let (width, height, bytes_per_pixel, has_alpha, orientation) = match format {
        Format::Jpeg => jpeg(|| {
            let decoder = Decompress::with_markers(&[EXIF]).from_mem(bytes).map_err(jpeg_failed)?;
            let exif = decoder.markers().find_map(|marker| marker.data.strip_prefix(b"Exif\0\0"));
            Ok((decoder.width(), decoder.height(), if jpeg_is_cmyk(&decoder) { 4 } else { 3 }, false, exif_orientation(exif)))
        })?,
        Format::Png => {
            let mut decoder = png_decoder(bytes)?;
            let (width, height) = decoder.dimensions();
            let orientation = decoder.orientation().map_or(1, Orientation::to_exif);
            let colour = decoder.color_type();
            (width as usize, height as usize, usize::from(colour.bytes_per_pixel()), colour.has_alpha(), orientation)
        }
        Format::Webp => {
            let info = webpx::ImageInfo::from_webp(webp_whole(bytes)?).map_err(|err| unreadable("WebP", err))?;
            (info.width as usize, info.height as usize, if info.has_alpha { 4 } else { 3 }, info.has_alpha, info.orientation.map_or(1, |o| o as u8))
        }
        Format::Gif => {
            // (What its pixels may take is looked at where its heads are read)
            let head = GifHead::read(bytes)?;
            (head.width, head.height, 4, head.has_alpha, 1)
        }
        Format::Avif => {
            let (width, height) = avif_size(bytes).ok_or_else(|| unreadable("AVIF", "no size"))?;
            (width, height, 4, avif_has_alpha(bytes), 1)
        }
    };
    let (width, height) = checked(width, height, bytes_per_pixel)?;
    Ok(Metadata { width, height, format, has_alpha, orientation })
}

/// The pixels of a picture as its file has them: RGB, or RGBA when it has an alpha channel
/// (`sharp(bytes).raw().toBuffer()`). Grey and CMYK pictures come as RGB, an embedded colour
/// profile is converted to sRGB, the EXIF orientation is not applied.
pub fn decode(bytes: &[u8]) -> Result<Image> {
    decode_as(bytes, false, None)
}

/// As [`decode`], always with an alpha channel (`.ensureAlpha()`): a picture without one
/// is decoded straight into RGBA, with no second pass over its pixels.
pub fn decode_rgba(bytes: &[u8]) -> Result<Image> {
    decode_as(bytes, true, None)
}

/// How a picture is going to be brought to a size (sharp's `fit`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fit {
    /// To exactly that size, whatever that does to its proportions ([`Image::resize`])
    Fill,
    /// To fit inside that size, keeping its proportions ([`Image::resize_inside`])
    Inside,
}

/// As [`decode`], for a picture that is brought to `width` x `height` right after
/// (`sharp(bytes).resize(width, height, { fit })`), by sharp's rules of "shrink on load":
///
/// - a JPEG that is going to be made at least three times smaller comes out of its
///   decoder at a half, a quarter or an eighth of its size, which costs a fraction of
///   decoding all of it, and the resize that follows starts from what sharp's starts from;
/// - a WebP that is going to be made smaller comes out of libwebp at the size asked for
///   (its own scaler: softer than the kernel, and what sharp hands out), so the resize
///   that follows finds nothing left to do.
///
/// Every other format is decoded whole.
pub fn decode_for_resize(bytes: &[u8], width: usize, height: usize, fit: Fit) -> Result<Image> {
    decode_as(bytes, false, Some((width.max(1), height.max(1), fit)))
}

/// By how much both sides of a picture shrink on the way to `width` x `height`.
fn shrink_towards(full_width: usize, full_height: usize, (width, height, fit): (usize, usize, Fit)) -> f64 {
    let (across, down) = (full_width as f64 / width as f64, full_height as f64 / height as f64);
    match fit {
        Fit::Fill => across.min(down),
        Fit::Inside => across.max(down),
    }
}

/// How much of the shrinking a JPEG decoder does: 1, 2, 4 or 8 (sharp's
/// `jpegShrinkOnLoad`, pipeline.cc).
fn jpeg_shrink_on_load(shrink: f64) -> u8 {
    let factor: u8 = if shrink >= 8.0 {
        8
    } else if shrink >= 4.0 {
        4
    } else if shrink >= 2.0 {
        2
    } else {
        1
    };
    // sharp: "Lower shrink-on-load for known libjpeg rounding errors"; something is left
    // for the kernel to do
    if factor > 1 && shrink as u32 == u32::from(factor) { factor / 2 } else { factor }
}

fn decode_as(bytes: &[u8], rgba: bool, towards: Option<(usize, usize, Fit)>) -> Result<Image> {
    let image = match known_format(bytes)? {
        Format::Jpeg => decode_jpeg(bytes, rgba, towards)?,
        Format::Png => decode_png(bytes)?,
        Format::Webp => decode_webp(bytes, towards)?,
        Format::Gif => decode_gif(bytes)?,
        Format::Avif => decode_avif(bytes)?,
    };
    Ok(if rgba { image.into_rgba() } else { image })
}

/// Whether a JPEG file runs to its end-of-image marker. libjpeg decodes a file that was cut
/// short, grey from where it ends, and warns; sharp fails on that warning, and so does this:
/// a photo cut off on the way is not the photo. The file's segments are walked by their
/// lengths (so the end marker of a thumbnail inside its EXIF data does not count) and its
/// scans by their markers.
fn jpeg_is_whole(bytes: &[u8]) -> bool {
    let mut at = 2;
    loop {
        let Some(found) = memchr::memchr(0xFF, bytes.get(at..).unwrap_or_default()) else { return false };
        at += found;
        let Some(&marker) = bytes.get(at + 1) else { return false };
        match marker {
            // End of image
            0xD9 => return true,
            // A fill byte before a marker
            0xFF => at += 1,
            // In a scan: a data byte of 255, or a restart marker; markers without a length
            0x00 | 0x01 | 0xD0..=0xD8 => at += 2,
            _ => {
                let Some(length) = bytes.get(at + 2..at + 4) else { return false };
                at += 2 + usize::from(u16::from_be_bytes([length[0], length[1]])).max(2);
            }
        }
    }
}

/// The application segments read with a JPEG's head: EXIF, the colour profile, Adobe's note.
const EXIF: Marker = Marker::APP(1);
const ICC: Marker = Marker::APP(2);
const ADOBE: Marker = Marker::APP(14);

fn jpeg_failed(err: std::io::Error) -> Error {
    unreadable("JPEG", err)
}

/// Run a piece of JPEG work. libjpeg leaves a file it cannot go on with by unwinding the
/// stack (in C a `longjmp`, here a panic that is caught): that is an unreadable picture.
fn jpeg<T>(work: impl FnOnce() -> Result<T>) -> Result<T> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(work)).unwrap_or_else(|panic| {
        let why = panic.downcast_ref::<String>().map(String::as_str).or_else(|| panic.downcast_ref::<&str>().copied()).unwrap_or("it is damaged");
        Err(unreadable("JPEG", why.trim_start_matches("libjpeg fatal error: ")))
    })
}

/// The colour profile of a JPEG: it lies in one or more numbered segments.
fn jpeg_profile_bytes<R>(decoder: &Decompress<R>) -> Option<std::borrow::Cow<'_, [u8]>> {
    let mut parts: Vec<(u8, &[u8])> = decoder
        .markers()
        .filter(|marker| marker.marker == ICC)
        .filter_map(|marker| marker.data.strip_prefix(b"ICC_PROFILE\0"))
        .filter_map(|part| Some((*part.first()?, part.get(2..)?)))
        .collect();
    if parts.is_empty() {
        return None;
    }
    if parts.len() == 1 {
        return Some(std::borrow::Cow::Borrowed(parts[0].1));
    }
    parts.sort_by_key(|&(number, _)| number);
    let total: usize = parts.iter().map(|&(_, data)| data.len()).sum();
    let mut combined = Vec::with_capacity(total);
    for (_, data) in parts {
        combined.extend_from_slice(data);
    }
    Some(std::borrow::Cow::Owned(combined))
}

/// The decoder is libjpeg-turbo in mozjpeg, the one sharp links: a file decodes to the
/// very pixels sharp hands out. It warns where sharp fails (a file cut short, data out of
/// place) and its warnings are not heard here, so a file cut short is found beforehand
/// ([`jpeg_is_whole`]); one damaged in the middle decodes to what libjpeg makes of it.
fn decode_jpeg(bytes: &[u8], rgba: bool, towards: Option<(usize, usize, Fit)>) -> Result<Image> {
    if !jpeg_is_whole(bytes) {
        return Err(unreadable("JPEG", "the file is cut short"));
    }
    jpeg(|| {
        let mut decoder = Decompress::with_markers(&[ICC, ADOBE]).from_mem(bytes).map_err(jpeg_failed)?;
        let cmyk = jpeg_is_cmyk(&decoder);
        let (full_width, full_height) = checked(decoder.width(), decoder.height(), if cmyk { 4 } else { 3 })?;
        let profile_bytes = jpeg_profile_bytes(&decoder).map(std::borrow::Cow::into_owned);
        // Adobe's programs store ink the wrong way round (255 is none), and say so by being there
        let inverted = decoder.markers().any(|marker| marker.marker == ADOBE && marker.data.starts_with(b"Adobe"));
        if let Some(towards) = towards {
            decoder.scale(8 / jpeg_shrink_on_load(shrink_towards(full_width, full_height, towards)));
        }
        // Only what is colour already is decoded straight into RGBA
        let (lines, channels) = if cmyk {
            (decoder.to_colorspace(ColorSpace::JCS_CMYK), 4)
        } else if rgba {
            (decoder.rgba(), 4)
        } else {
            (decoder.rgb(), 3)
        };
        let mut lines = lines.map_err(jpeg_failed)?;
        let (width, height) = (lines.width(), lines.height());
        let data: Vec<u8> = lines.read_scanlines().map_err(jpeg_failed)?;
        if data.len() != width * height * channels {
            return Err(unreadable("JPEG", "its pixels are not all there"));
        }
        let mut image = Image { width, height, channels, data };
        if cmyk {
            if !inverted {
                image.data.iter_mut().for_each(|ink| *ink = 255 - *ink);
            }
            // A CMYK picture with its profile is converted by the profile; without one, plainly
            let profile = profile_bytes.as_deref().and_then(|icc| ColorProfile::new_from_slice(icc).ok());
            return match profile.filter(|profile| profile.color_space == DataColorSpace::Cmyk) {
                Some(profile) => cmyk_to_srgb(image, &profile).ok_or_else(|| unreadable("JPEG", "its CMYK profile cannot be used")),
                None => Ok(cmyk_to_rgb(&image)),
            };
        }
        if let Some(icc) = profile_bytes.as_deref() {
            to_srgb_bytes(&mut image, icc);
        }
        Ok(image)
    })
}

fn decode_png(bytes: &[u8]) -> Result<Image> {
    use image::ColorType;
    let failed = |err| unreadable("PNG", err);
    let mut decoder = png_decoder(bytes)?;
    let (width, height) = decoder.dimensions();
    let colour = decoder.color_type();
    let (width, height) = checked(width as usize, height as usize, usize::from(colour.bytes_per_pixel()))?;
    let icc = decoder.icc_profile().ok().flatten();
    let mut raw = vec![0u8; usize::try_from(decoder.total_bytes()).map_err(|_| unreadable("PNG", "too large"))?];
    decoder.read_image(&mut raw).map_err(failed)?;
    let n = width * height;
    // 16 bits per sample become 8 by dropping the low byte, as libvips does
    let high = |raw: &[u8]| -> Vec<u8> { raw.as_chunks::<2>().0.iter().map(|sample| u16::from_ne_bytes([sample[0], sample[1]]).to_be_bytes()[0]).collect() };
    let (samples, raw) = match colour {
        ColorType::L8 => (1, raw),
        ColorType::La8 => (2, raw),
        ColorType::Rgb8 => (3, raw),
        ColorType::Rgba8 => (4, raw),
        ColorType::L16 => (1, high(&raw)),
        ColorType::La16 => (2, high(&raw)),
        ColorType::Rgb16 => (3, high(&raw)),
        ColorType::Rgba16 => (4, high(&raw)),
        other => return Err(unreadable("PNG", format!("{other:?} pixels"))),
    };
    if raw.len() != n * samples {
        return Err(unreadable("PNG", "its pixels are not all there"));
    }
    let mut image = match samples {
        // Grey becomes RGB, as sharp hands it out
        1 => {
            let mut data = vec![0u8; n * 3];
            for (&v, dst) in raw.iter().zip(data.as_chunks_mut::<3>().0) {
                *dst = [v, v, v];
            }
            Image { width, height, channels: 3, data }
        }
        2 => {
            let mut data = vec![0u8; n * 4];
            for (p, dst) in raw.as_chunks::<2>().0.iter().zip(data.as_chunks_mut::<4>().0) {
                *dst = [p[0], p[0], p[0], p[1]];
            }
            Image { width, height, channels: 4, data }
        }
        _ => Image { width, height, channels: samples, data: raw },
    };
    if let Some(icc) = icc.as_deref().filter(|_| samples >= 3) {
        to_srgb_bytes(&mut image, icc);
    }
    Ok(image)
}

/// A WebP file, when all of it is there: its head says how long it is.
fn webp_whole(bytes: &[u8]) -> Result<&[u8]> {
    let stated = bytes.get(4..8).map_or(0, |size| u32::from_le_bytes([size[0], size[1], size[2], size[3]]) as usize);
    if bytes.len() < stated.saturating_add(8) {
        return Err(unreadable("WebP", "the file is cut short"));
    }
    Ok(bytes)
}

fn decode_webp(bytes: &[u8], towards: Option<(usize, usize, Fit)>) -> Result<Image> {
    let failed = |err| unreadable("WebP", err);
    let bytes = webp_whole(bytes)?;
    let info = webpx::ImageInfo::from_webp(bytes).map_err(failed)?;
    let channels = if info.has_alpha { 4 } else { 3 };
    let (width, height) = checked(info.width as usize, info.height as usize, channels)?;
    // sharp: "Avoid upscaling via webp"
    let shrink = towards.map_or(1.0, |towards| shrink_towards(width, height, towards));
    let mut image = if shrink > 1.0 {
        // The size is libvips's: each side times the scale, rounded to the nearest
        let scale = 1.0 / shrink;
        let side = |full: usize| (full as f64 * scale).round_ties_even().max(1.0) as u32;
        let decoder = webpx::Decoder::new(bytes).map_err(failed)?.scale(side(width), side(height));
        let (data, width, height) = if info.has_alpha { decoder.decode_rgba_raw() } else { decoder.decode_rgb_raw() }.map_err(failed)?;
        let (width, height) = (width as usize, height as usize);
        if data.len() != width * height * channels {
            return Err(unreadable("WebP", "its pixels are not all there"));
        }
        Image { width, height, channels, data }
    } else {
        let stride = u32::try_from(width * channels).map_err(|_| unreadable("WebP", "too wide"))?;
        let mut data = vec![0u8; width * height * channels];
        if info.has_alpha {
            webpx::decode_rgba_into(bytes, &mut data, stride).map_err(failed)?;
        } else {
            webpx::decode_rgb_into(bytes, &mut data, stride).map_err(failed)?;
        }
        Image { width, height, channels, data }
    };
    if let Ok(Some(icc)) = webpx::get_icc_profile(bytes) {
        to_srgb_bytes(&mut image, &icc);
    }
    Ok(image)
}

/// What the head of a GIF and the heads of its frames say. sharp (libvips) reads them all
/// before it decodes the first frame, and so is it done here.
struct GifHead {
    /// The picture's width: what the head says, or more when the first frame reaches beyond it
    width: usize,
    height: usize,
    /// Whether any frame names a transparent colour. The picture then has an alpha
    /// channel, whether or not a pixel of the first frame is in that colour; without one
    /// it has none, and what the first frame leaves uncovered is black
    has_alpha: bool,
}

fn gif_failed(err: gif::DecodingError) -> Error {
    unreadable("GIF", err)
}

fn gif_reader(bytes: &[u8]) -> Result<gif::Decoder<Cursor<&[u8]>>> {
    let mut options = gif::DecodeOptions::new();
    options.set_color_output(gif::ColorOutput::RGBA);
    options.read_info(Cursor::new(bytes)).map_err(gif_failed)
}

impl GifHead {
    /// Read from the heads alone: no pixel is decoded and no room is made for any,
    /// whatever size the file claims (35 bytes can claim 4 GB).
    fn read(bytes: &[u8]) -> Result<Self> {
        let mut reader = gif_reader(bytes)?;
        let (mut width, mut height) = (usize::from(reader.width()), usize::from(reader.height()));
        let (mut frames, mut has_alpha) = (0usize, false);
        while let Some(frame) = reader.next_frame_info().map_err(gif_failed)? {
            if frames == 0 {
                width = width.max(usize::from(frame.left) + usize::from(frame.width));
                height = height.max(usize::from(frame.top) + usize::from(frame.height));
            }
            has_alpha |= frame.transparent.is_some();
            frames += 1;
        }
        if frames == 0 {
            return Err(unreadable("GIF", "it has no frame"));
        }
        // While it is decoded, the first frame may be held beside the picture
        let (width, height) = checked(width, height, 8)?;
        Ok(Self { width, height, has_alpha })
    }
}

/// Where the `n`th row of an interlaced frame of `height` rows belongs: the file has
/// every eighth row from the first, then every eighth from the fifth, every fourth from
/// the third, and every second from the second.
pub(super) fn interlaced_row(n: usize, height: usize) -> usize {
    let mut n = n;
    for (first, step) in [(0, 8), (4, 8), (2, 4), (1, 2)] {
        let rows = if height > first { (height - first).div_ceil(step) } else { 0 };
        if n < rows {
            return first + n * step;
        }
        n -= rows;
    }
    height.saturating_sub(1)
}

/// The first frame of a GIF, as sharp hands it out: RGBA when a frame of the file names a
/// transparent colour, RGB otherwise.
fn decode_gif(bytes: &[u8]) -> Result<Image> {
    let head = GifHead::read(bytes)?;
    let (width, height) = (head.width, head.height);
    let mut reader = gif_reader(bytes)?;
    let frame = reader.next_frame_info().map_err(gif_failed)?.ok_or_else(|| unreadable("GIF", "it has no frame"))?;
    let (left, top, across, down) = (usize::from(frame.left), usize::from(frame.top), usize::from(frame.width), usize::from(frame.height));
    let interlaced = frame.interlaced;
    // What the frame does not cover stays clear, and so does a pixel in a colour the palette does not have
    let mut data = vec![0u8; width * height * 4];
    let cut_short = || unreadable("GIF", "its pixels are not all there");
    if left == 0 && top == 0 && across == width && down == height && !interlaced {
        if !reader.fill_buffer(&mut data).map_err(gif_failed)? {
            return Err(cut_short());
        }
    } else if across > 0 && down > 0 {
        // The frame is read whole, its rows in the order the file has them, and each row
        // is put where it belongs. (The reader does that itself when asked, a row at a
        // time: read so, some interlaced frames come up short of their last rows.)
        let mut rows = vec![0u8; across * down * 4];
        if !reader.fill_buffer(&mut rows).map_err(gif_failed)? {
            return Err(cut_short());
        }
        for (n, row) in rows.chunks_exact(across * 4).enumerate() {
            let y = top + if interlaced { interlaced_row(n, down) } else { n };
            let at = (y * width + left) * 4;
            data[at..at + row.len()].copy_from_slice(row);
        }
    }
    // A transparent pixel has no colour, as libvips hands it out
    data.as_chunks_mut::<4>().0.iter_mut().filter(|pixel| pixel[3] == 0).for_each(|pixel| pixel.fill(0));
    let image = Image { width, height, channels: 4, data };
    Ok(if head.has_alpha { image } else { image.into_rgb() })
}

/// AVIF through libavif and libaom, which are linked to write AVIF anyway (sharp reads it
/// through libheif and the same libaom). No source sends AVIF (they are asked without naming
/// a format); a cut-out put in by hand may be one. An embedded colour profile is not applied.
fn decode_avif(bytes: &[u8]) -> Result<Image> {
    // The size the head states is checked before anything is decoded
    let (width, height) = avif_size(bytes).ok_or_else(|| unreadable("AVIF", "no size"))?;
    checked(width, height, 4)?;
    let pixels = libavif::decode_rgb(bytes).map_err(|err| unreadable("AVIF", err))?;
    let (width, height) = checked(pixels.width() as usize, pixels.height() as usize, 4)?;
    let data = pixels.to_vec();
    if data.len() != width * height * 4 {
        return Err(unreadable("AVIF", "its pixels are not its size"));
    }
    let image = Image { width, height, channels: 4, data };
    Ok(if avif_has_alpha(bytes) { image } else { image.into_rgb() })
}

/// The size an AVIF file states (its `ispe` box), without decoding anything.
fn avif_size(bytes: &[u8]) -> Option<(usize, usize)> {
    let head = &bytes[..bytes.len().min(1 << 16)];
    let at = memchr::memmem::find(head, b"ispe")?;
    let size = head.get(at + 8..at + 16)?;
    let number = |b: &[u8]| u32::from_be_bytes([b[0], b[1], b[2], b[3]]) as usize;
    Some((number(&size[..4]), number(&size[4..])))
}

/// Whether an AVIF file carries an alpha plane: an auxiliary image of that type is named in its head.
fn avif_has_alpha(bytes: &[u8]) -> bool {
    let head = &bytes[..bytes.len().min(1 << 16)];
    [b"auxiliary:alpha".as_slice(), b"hevc:2015:auxid:1"].iter().any(|name| memchr::memmem::find(head, name).is_some())
}

fn options() -> TransformOptions {
    TransformOptions { rendering_intent: RenderingIntent::Perceptual, ..TransformOptions::default() }
}

static SRGB_PROFILE: std::sync::LazyLock<ColorProfile> = std::sync::LazyLock::new(ColorProfile::new_srgb);

static PROBE_GRID: std::sync::LazyLock<[u8; 9 * 9 * 9 * 3]> = std::sync::LazyLock::new(|| {
    const STEPS: [u8; 9] = [0, 32, 64, 96, 128, 160, 192, 224, 255];
    let mut grid = [0u8; 9 * 9 * 9 * 3];
    let mut i = 0;
    for &r in &STEPS {
        for &g in &STEPS {
            for &b in &STEPS {
                grid[i] = r;
                grid[i + 1] = g;
                grid[i + 2] = b;
                i += 3;
            }
        }
    }
    grid
});

type IccTransform = std::sync::Arc<dyn moxcms::TransformExecutor<u8> + Send + Sync>;

enum CachedIcc {
    Skip,
    Transform { rgb: IccTransform, rgba: Option<IccTransform> },
}

/// Bounded cache of parsed ICC profiles keyed by SHA-256 of the raw ICC bytes.
/// Most catalog photos share a handful of standard sRGB / Display P3 / Adobe RGB profiles.
static ICC_CACHE: std::sync::LazyLock<std::sync::Mutex<std::collections::HashMap<[u8; 32], CachedIcc>>> =
    std::sync::LazyLock::new(|| std::sync::Mutex::new(std::collections::HashMap::new()));

const MAX_CACHED_PROFILES: usize = 64;

fn icc_digest(icc: &[u8]) -> [u8; 32] {
    use sha2::{Digest, Sha256};
    Sha256::digest(icc).into()
}

fn cached_srgb_transform(icc: &[u8], channels: usize) -> Option<IccTransform> {
    let key = icc_digest(icc);
    if let Ok(cache) = ICC_CACHE.lock()
        && let Some(entry) = cache.get(&key)
    {
        return match entry {
            CachedIcc::Skip => None,
            CachedIcc::Transform { rgb, rgba } => {
                if channels == 4 {
                    rgba.clone()
                } else {
                    Some(std::sync::Arc::clone(rgb))
                }
            }
        };
    }
    let built = (|| -> Option<CachedIcc> {
        let profile = ColorProfile::new_from_slice(icc).ok()?;
        if profile.color_space != DataColorSpace::Rgb {
            return Some(CachedIcc::Skip);
        }
        let srgb = &*SRGB_PROFILE;
        let rgb = profile.create_transform_8bit(Layout::Rgb, srgb, Layout::Rgb, options()).ok()?;
        let mut converted = [0u8; 9 * 9 * 9 * 3];
        if rgb.transform(&*PROBE_GRID, &mut converted).is_err() {
            return Some(CachedIcc::Skip);
        }
        if PROBE_GRID.iter().zip(&converted).all(|(&a, &b)| a.abs_diff(b) <= 1) {
            return Some(CachedIcc::Skip);
        }
        let rgba = profile.create_transform_8bit(Layout::Rgba, srgb, Layout::Rgba, options()).ok();
        Some(CachedIcc::Transform { rgb, rgba })
    })()
    .unwrap_or(CachedIcc::Skip);
    let result = match &built {
        CachedIcc::Skip => None,
        CachedIcc::Transform { rgb, rgba } => {
            if channels == 4 {
                rgba.clone()
            } else {
                Some(std::sync::Arc::clone(rgb))
            }
        }
    };
    if let Ok(mut cache) = ICC_CACHE.lock() {
        if cache.len() >= MAX_CACHED_PROFILES {
            cache.clear();
        }
        cache.insert(key, built);
    }
    result
}

/// Convert an RGB or RGBA picture from its embedded profile bytes to sRGB, as sharp does when it
/// opens a file. A profile that cannot be used is ignored, as there. A profile that is
/// sRGB under another name (most are) changes no pixel by more than one level, and is
/// skipped.
fn to_srgb_bytes(image: &mut Image, icc: &[u8]) {
    let Some(transform) = cached_srgb_transform(icc, image.channels) else { return };
    // In rows, through a small buffer: the picture is never held twice
    let row = image.width * image.channels;
    let mut out = vec![0u8; row];
    for line in image.data.chunks_exact_mut(row) {
        if transform.transform(line, &mut out).is_err() {
            return;
        }
        line.copy_from_slice(&out);
    }
}

/// A CMYK picture without a profile to RGB: each colour is what its ink and the black
/// leave of white. The picture comes with 255 for no ink.
fn cmyk_to_rgb(image: &Image) -> Image {
    let part = |ink: u8, black: u8| ((u16::from(ink) * u16::from(black) + 127) / 255) as u8;
    let mut data = vec![0u8; image.width * image.height * 3];
    for (&[c, m, y, k], dst) in image.data.as_chunks::<4>().0.iter().zip(data.as_chunks_mut::<3>().0) {
        *dst = [part(c, k), part(m, k), part(y, k)];
    }
    Image { width: image.width, height: image.height, channels: 3, data }
}

/// A CMYK picture (255 for no ink, as JPEG keeps it since Photoshop wrote it so) to sRGB
/// through its own profile.
fn cmyk_to_srgb(mut image: Image, profile: &ColorProfile) -> Option<Image> {
    let transform = profile.create_transform_8bit(Layout::Rgba, &SRGB_PROFILE, Layout::Rgb, options()).ok()?;
    image.data.iter_mut().for_each(|ink| *ink = 255 - *ink);
    let mut data = vec![0u8; image.pixels() * 3];
    transform.transform(&image.data, &mut data).ok()?;
    Some(Image { width: image.width, height: image.height, channels: 3, data })
}

impl Image {
    /// Turn the picture the way its EXIF orientation (1 to 8, [`Metadata::orientation`])
    /// says it is meant to be seen (`.rotate()` without an angle).
    pub fn oriented(self, orientation: u8) -> Image {
        if !(2..=8).contains(&orientation) {
            return self;
        }
        let (w, h, c) = (self.width, self.height, self.channels);
        let swap = orientation >= 5;
        let (width, height) = if swap { (h, w) } else { (w, h) };
        let mut data = vec![0u8; self.data.len()];
        match orientation {
            4 => {
                // Vertical flip: copy whole rows
                let row = w * c;
                for y in 0..h {
                    let src_y = h - 1 - y;
                    data[y * row..(y + 1) * row].copy_from_slice(&self.data[src_y * row..(src_y + 1) * row]);
                }
            }
            2 => {
                for y in 0..h {
                    for x in 0..w {
                        let (from, to) = ((y * w + (w - 1 - x)) * c, (y * w + x) * c);
                        data[to..to + c].copy_from_slice(&self.data[from..from + c]);
                    }
                }
            }
            3 => {
                for y in 0..h {
                    let sy = h - 1 - y;
                    for x in 0..w {
                        let (from, to) = ((sy * w + (w - 1 - x)) * c, (y * w + x) * c);
                        data[to..to + c].copy_from_slice(&self.data[from..from + c]);
                    }
                }
            }
            5 => {
                for y in 0..height {
                    for x in 0..width {
                        let (from, to) = ((x * w + y) * c, (y * width + x) * c);
                        data[to..to + c].copy_from_slice(&self.data[from..from + c]);
                    }
                }
            }
            6 => {
                for y in 0..height {
                    for x in 0..width {
                        let (from, to) = (((h - 1 - x) * w + y) * c, (y * width + x) * c);
                        data[to..to + c].copy_from_slice(&self.data[from..from + c]);
                    }
                }
            }
            7 => {
                for y in 0..height {
                    let sx = w - 1 - y;
                    for x in 0..width {
                        let (from, to) = (((h - 1 - x) * w + sx) * c, (y * width + x) * c);
                        data[to..to + c].copy_from_slice(&self.data[from..from + c]);
                    }
                }
            }
            _ => {
                for y in 0..height {
                    let sx = w - 1 - y;
                    for x in 0..width {
                        let (from, to) = ((x * w + sx) * c, (y * width + x) * c);
                        data[to..to + c].copy_from_slice(&self.data[from..from + c]);
                    }
                }
            }
        }
        Image { width, height, channels: c, data }
    }
}
