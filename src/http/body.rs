//! Reading a request's body: JSON and forms, as `express.json()` and
//! `express.urlencoded({ extended: true })` read them into `req.body`.

use std::borrow::Cow;
use std::fmt;
use std::io::Read;

use flate2::read::{MultiGzDecoder, ZlibDecoder};

use http::HeaderMap;
use http::header::{CONTENT_ENCODING, CONTENT_LENGTH, CONTENT_TYPE, TRANSFER_ENCODING};
use serde_json::{Map, Value};

use super::input::{PARAMETER_LIMIT, Query};

/// The largest body that is read, in bytes (body-parser's "100kb")
pub const BODY_LIMIT: usize = 102_400;

/// Why a body was not read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BodyError {
    /// It says it is JSON and is not
    Malformed,
    /// It is longer than [`BODY_LIMIT`]
    TooLarge,
    /// A form with more than [`PARAMETER_LIMIT`] pairs
    TooManyParameters,
    /// Its character set is not supported for this body type
    Charset,
    /// Its content encoding is not supported
    Encoding,
    /// A supported decoder could not read the data
    Decompression,
}

impl BodyError {
    /// The status that says so in HTTP's own terms (and that body-parser means).
    pub const fn status(self) -> u16 {
        match self {
            Self::Malformed | Self::Decompression => 400,
            Self::TooLarge | Self::TooManyParameters => 413,
            Self::Charset | Self::Encoding => 415,
        }
    }
}

impl fmt::Display for BodyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Malformed => "the request's body is not JSON",
            Self::TooLarge => "request entity too large",
            Self::TooManyParameters => "too many parameters",
            Self::Charset => "unsupported charset",
            Self::Encoding => "unsupported content encoding",
            Self::Decompression => "the request's body could not be decompressed",
        })
    }
}

/// What kind of body the parsers read
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Json,
    Form,
}

#[derive(Clone, Copy)]
enum Encoding {
    Identity,
    Gzip,
    Deflate,
    Unsupported,
}

impl Encoding {
    fn from_headers(headers: &HeaderMap) -> Self {
        let encoding = headers.get(CONTENT_ENCODING).map_or(b"".as_slice(), http::HeaderValue::as_bytes);
        if encoding.is_empty() || encoding.eq_ignore_ascii_case(b"identity") {
            Self::Identity
        } else if encoding.eq_ignore_ascii_case(b"gzip") {
            Self::Gzip
        } else if encoding.eq_ignore_ascii_case(b"deflate") {
            Self::Deflate
        } else {
            Self::Unsupported
        }
    }
}

/// Allow framing overhead on compressed bodies while bounding the bytes read from the
/// connection. The decoded body has its own, smaller limit.
pub(crate) fn wire_limit(headers: &HeaderMap, limit: usize) -> usize {
    if matches!(Encoding::from_headers(headers), Encoding::Gzip | Encoding::Deflate) { limit.saturating_add(16 * 1024) } else { limit }
}

fn decompressed(reader: impl Read, limit: usize) -> Result<Vec<u8>, BodyError> {
    let mut body = Vec::new();
    reader.take((limit as u64).saturating_add(1)).read_to_end(&mut body).map_err(|_| BodyError::Decompression)?;
    if body.len() > limit {
        return Err(BodyError::TooLarge);
    }
    Ok(body)
}

/// The body as a value: `None` when the request has no body or one of a kind that is not
/// read (`req.body` is then an empty object).
///
/// JSON is read strictly, as body-parser does: an object or a list, nothing else; an
/// empty body is an empty object. The decoded byte limit applies before text decoding.
/// JSON accepts UTF-8, UTF-16 and UTF-32. Forms use UTF-8.
pub(crate) fn parse(headers: &HeaderMap, raw: &[u8], limit: usize) -> Result<Option<Value>, BodyError> {
    if raw.is_empty() && !headers.contains_key(CONTENT_LENGTH) && !headers.contains_key(TRANSFER_ENCODING) {
        return Ok(None);
    }
    let Some(content_type) = headers.get(CONTENT_TYPE).and_then(|value| value.to_str().ok()) else { return Ok(None) };
    let (media, parameters) = content_type.split_once(';').unwrap_or((content_type, ""));
    let media = media.trim_matches(' ');
    let kind = if media.eq_ignore_ascii_case("application/json") {
        Kind::Json
    } else if media.eq_ignore_ascii_case("application/x-www-form-urlencoded") {
        Kind::Form
    } else {
        return Ok(None);
    };
    let charset = charset(parameters).unwrap_or("utf-8");
    let charset = if charset.eq_ignore_ascii_case("utf-8") { Cow::Borrowed("utf-8") } else { Cow::Owned(charset.to_ascii_lowercase()) };
    if charset != "utf-8" && (kind == Kind::Form || !matches!(&*charset, "utf-16" | "utf-16le" | "utf-16be" | "utf-32" | "utf-32le" | "utf-32be")) {
        return Err(BodyError::Charset);
    }
    let raw = match Encoding::from_headers(headers) {
        Encoding::Identity if raw.len() > limit => return Err(BodyError::TooLarge),
        Encoding::Identity => Cow::Borrowed(raw),
        Encoding::Gzip => Cow::Owned(decompressed(MultiGzDecoder::new(raw), limit)?),
        Encoding::Deflate => Cow::Owned(decompressed(ZlibDecoder::new(raw), limit)?),
        Encoding::Unsupported => return Err(BodyError::Encoding),
    };
    match kind {
        Kind::Json if charset == "utf-8" => json(&raw).map(Some),
        Kind::Json => json(unicode(&raw, &charset).as_bytes()).map(Some),
        Kind::Form => {
            let text = String::from_utf8_lossy(&raw);
            if text.split('&').count() > PARAMETER_LIMIT {
                return Err(BodyError::TooManyParameters);
            }
            Ok(Some(Query::new(&text).form()))
        }
    }
}

/// The `charset` parameter of a content type, without its quotes.
fn charset(parameters: &str) -> Option<&str> {
    parameters.split(';').find_map(|parameter| {
        let (name, value) = parameter.split_once('=')?;
        name.trim_matches(' ').eq_ignore_ascii_case("charset").then(|| value.trim_matches(' ').trim_matches('"'))
    })
}

fn unicode(raw: &[u8], charset: &str) -> String {
    if charset.starts_with("utf-16") {
        let big_endian = charset == "utf-16be" || (charset == "utf-16" && (raw.starts_with(b"\xfe\xff") || raw.starts_with(b"\0")));
        let encoding = if big_endian { encoding_rs::UTF_16BE } else { encoding_rs::UTF_16LE };
        return encoding.decode_with_bom_removal(raw).0.into_owned();
    }
    let big_endian = charset == "utf-32be" || (charset == "utf-32" && raw.starts_with(b"\0\0"));
    let (chunks, rest) = raw.as_chunks::<4>();
    let mut text: String = chunks
        .iter()
        .map(|&bytes| if big_endian { u32::from_be_bytes(bytes) } else { u32::from_le_bytes(bytes) })
        .map(|codepoint| char::from_u32(codepoint).unwrap_or(char::REPLACEMENT_CHARACTER))
        .collect();
    if !rest.is_empty() {
        text.push(char::REPLACEMENT_CHARACTER);
    }
    text
}

fn json(raw: &[u8]) -> Result<Value, BodyError> {
    if raw.is_empty() {
        return Ok(Value::Object(Map::new()));
    }
    let text = raw.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(raw);
    // Strictly: an object or a list (a bare number, text or null is refused)
    match text.iter().find(|byte| !matches!(byte, b' ' | b'\t' | b'\n' | b'\r')) {
        Some(b'{' | b'[') => serde_json::from_slice(text).map_err(|_| BodyError::Malformed),
        _ => Err(BodyError::Malformed),
    }
}

#[cfg(test)]
#[path = "body_test.rs"]
mod tests;
