//! An answer: its status, its headers and its body, and the ways the API writes one.

use bytes::Bytes;
use http::header::{
    CACHE_CONTROL, CONTENT_LENGTH, CONTENT_TYPE, ETAG, IF_MODIFIED_SINCE, IF_NONE_MATCH, LAST_MODIFIED, LOCATION, RETRY_AFTER, TRANSFER_ENCODING,
};
use http::{HeaderMap, HeaderName, HeaderValue, Method, StatusCode};
use serde::Serialize;

use crate::errors::error_code;
use crate::utils::api_response::Incomplete;
use crate::{clock, js, logger};

static JSON: HeaderValue = HeaderValue::from_static("application/json; charset=utf-8");
static TEXT: HeaderValue = HeaderValue::from_static("text/plain; charset=utf-8");

/// An answer to a request.
#[derive(Debug, Clone)]
pub struct Response {
    /// The status (`res.statusCode`)
    pub status: StatusCode,
    /// The headers the answer sets itself; the security headers and what the middleware
    /// left for it are added when it is sent
    pub headers: HeaderMap,
    /// The body, whole
    pub body: Bytes,
}

/// `{ success: true, data, [incomplete, retryAfter, missing, pricingRevision,] timestamp }`,
/// written without a copy of the data in between. The keys stand in this order in every
/// answer; an answer of API 2.12 is this without `missing` and `pricingRevision` (the same
/// bytes as `utils::api_response::success`).
#[derive(Serialize)]
struct Success<'a, T: ?Sized> {
    success: bool,
    data: &'a T,
    #[serde(skip_serializing_if = "Option::is_none")]
    incomplete: Option<bool>,
    #[serde(rename = "retryAfter", skip_serializing_if = "Option::is_none")]
    retry_after: Option<i64>,
    #[serde(skip_serializing_if = "<[f64]>::is_empty")]
    missing: &'a [f64],
    #[serde(rename = "pricingRevision", skip_serializing_if = "Option::is_none")]
    pricing_revision: Option<i64>,
    timestamp: &'a str,
}

/// An answer of the API that is being put together ([`Response::answer`]): the data, and
/// what the envelope says beside it.
#[must_use = "an answer is nothing until it is sent (`send`)"]
pub struct Answer<'a, T: ?Sized> {
    data: &'a T,
    incomplete: Option<Incomplete>,
    missing: &'a [f64],
    pricing_revision: Option<i64>,
}

impl<'a, T: Serialize + ?Sized> Answer<'a, T> {
    /// Not the last word, when `incomplete` is given: `incomplete: true`, and `retryAfter`
    /// (seconds) when it says how long to wait, which the answer then says in its
    /// `Retry-After` header as well.
    pub const fn incomplete(mut self, incomplete: Option<Incomplete>) -> Self {
        self.incomplete = incomplete;
        self
    }

    /// The ids that were asked for and that the catalogue does not hold, in the order
    /// asked (`missing`); left out of the answer when there are none.
    pub const fn missing(mut self, ids: &'a [f64]) -> Self {
        self.missing = ids;
        self
    }

    /// The revision of the pricing the answer was made with (`pricingRevision`).
    pub const fn pricing_revision(mut self, revision: i64) -> Self {
        self.pricing_revision = Some(revision);
        self
    }

    /// The answer, 200.
    pub fn send(self) -> Response {
        let retry_after = self.incomplete.and_then(|incomplete| incomplete.retry_after);
        let timestamp = clock::now_iso_buf();
        let envelope = Success {
            success: true,
            data: self.data,
            incomplete: self.incomplete.map(|_| true),
            retry_after,
            missing: self.missing,
            pricing_revision: self.pricing_revision,
            timestamp: &timestamp,
        };
        let response = Response::json(200, &envelope);
        match retry_after {
            // What the envelope says, a client that reads only headers is told as well
            Some(seconds) => response.with(RETRY_AFTER, HeaderValue::from(seconds.max(0))),
            None => response,
        }
    }
}

/// `{ success: false, code, error, timestamp }`
#[derive(Serialize)]
struct Failure<'a> {
    success: bool,
    code: &'a str,
    error: &'a str,
    timestamp: &'a str,
}

impl Response {
    /// An answer without a body.
    pub fn new(status: StatusCode) -> Self {
        // Reserve enough for Content-Type + rate-limit headers (7) + security headers (12) without rehashing
        Self { status, headers: HeaderMap::with_capacity(24), body: Bytes::new() }
    }

    /// `status` as a status code; 500 when it is none.
    fn code(status: u16) -> StatusCode {
        StatusCode::from_u16(status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR)
    }

    /// An answer with `body` of the kind `content_type`.
    pub fn bytes(content_type: HeaderValue, body: impl Into<Bytes>) -> Self {
        let mut response = Self::new(StatusCode::OK);
        response.headers.insert(CONTENT_TYPE, content_type);
        response.body = body.into();
        response
    }

    /// `value` as JSON, as it is, without the API's envelope (`res.status(status).json(value)`).
    pub fn json(status: u16, value: &(impl Serialize + ?Sized)) -> Self {
        let mut response = Self::bytes(JSON.clone(), js::json_bytes(value));
        response.status = Self::code(status);
        response
    }

    /// An answer of the API to put together: `{ success: true, data, ..., timestamp }`, with
    /// what [`Answer`] adds to the envelope. This is the one place the envelope is written.
    pub const fn answer<T: Serialize + ?Sized>(data: &T) -> Answer<'_, T> {
        Answer { data, incomplete: None, missing: &[], pricing_revision: None }
    }

    /// The API's answer: `{ success: true, data, timestamp }` (`sendSuccess(res, data)`).
    pub fn success(data: &(impl Serialize + ?Sized)) -> Self {
        Self::answer(data).send()
    }

    /// The API's answer, which is not the last word when `incomplete` is given:
    /// `{ success: true, data, incomplete: true, [retryAfter,] timestamp }`
    /// (`sendSuccess(res, data, 200, { incomplete: true, retryAfter })`).
    pub fn success_so_far(data: &(impl Serialize + ?Sized), incomplete: Option<Incomplete>) -> Self {
        Self::answer(data).incomplete(incomplete).send()
    }

    /// The API's refusal: `{ success: false, code, error, timestamp }`, the code being the
    /// status's (`sendError(res, error, status)`).
    pub fn failure(error: &str, status: u16) -> Self {
        let timestamp = clock::now_iso_buf();
        Self::json(status, &Failure { success: false, code: error_code(status), error, timestamp: &timestamp })
    }

    /// "Go to `location` instead" (`res.redirect(location)`, 302).
    pub fn redirect(location: &str) -> Self {
        Self::elsewhere(StatusCode::FOUND, location)
    }

    /// "It is at `location`, now and from now on" (`res.redirect(301, location)`).
    pub fn moved(location: &str) -> Self {
        Self::elsewhere(StatusCode::MOVED_PERMANENTLY, location)
    }

    fn elsewhere(status: StatusCode, location: &str) -> Self {
        let mut response = Self::bytes(TEXT.clone(), format!("{}. Redirecting to {location}", status.canonical_reason().unwrap_or("Moved")));
        response.status = status;
        response.with(LOCATION, location)
    }

    /// With the header `name`, in place of one it has (`res.setHeader`). A value no header
    /// can hold is left out, and logged: it is a fault of the code that made it.
    pub fn with<V>(mut self, name: HeaderName, value: V) -> Self
    where
        V: TryInto<HeaderValue>,
    {
        match value.try_into() {
            Ok(value) => drop(self.headers.insert(name, value)),
            Err(_) => logger::error(format!("A value that no header can hold was given for {name}")),
        }
        self
    }

    /// With this `Cache-Control`.
    pub fn cache_control(self, value: &'static str) -> Self {
        self.with(CACHE_CONTROL, HeaderValue::from_static(value))
    }

    /// With this `ETag` (in its quotes). A `GET` that names it in `If-None-Match` is then
    /// answered 304 without the body, by itself.
    pub fn etag(self, tag: &str) -> Self {
        self.with(ETAG, tag)
    }

    /// With another status.
    pub fn status(mut self, status: u16) -> Self {
        self.status = Self::code(status);
        self
    }

    /// The value of a header, when it is text.
    pub fn header(&self, name: impl http::header::AsHeaderName) -> Option<&str> {
        self.headers.get(name)?.to_str().ok()
    }

    /// The body as text; empty when it is none.
    pub fn text(&self) -> &str {
        std::str::from_utf8(&self.body).unwrap_or("")
    }

    /// The body as JSON; `null` when it is none.
    pub fn body_json(&self) -> serde_json::Value {
        serde_json::from_slice(&self.body).unwrap_or(serde_json::Value::Null)
    }

    /// The answer without what a 304 does not carry: "what you have is still good".
    pub(crate) fn not_modified(&mut self) {
        self.status = StatusCode::NOT_MODIFIED;
        self.body = Bytes::new();
        for name in [CONTENT_TYPE, CONTENT_LENGTH, TRANSFER_ENCODING] {
            self.headers.remove(name);
        }
    }
}

/// What a request says about the copy its sender holds.
#[derive(Debug, Clone, Default)]
pub(crate) struct Conditions {
    none_match: Option<HeaderValue>,
    modified_since: Option<HeaderValue>,
    no_cache: bool,
}

impl Conditions {
    /// The conditions of a request; `None` when it has none that a 304 could answer.
    ///
    /// A header sent in several lines is read as Node hands it to Express: the lines of
    /// `If-None-Match` and of `Cache-Control` are one list, and of several
    /// `If-Modified-Since` the first counts.
    pub(crate) fn of(method: &Method, headers: &HeaderMap) -> Option<Self> {
        if method != Method::GET && method != Method::HEAD {
            return None;
        }
        let none_match = one_list(headers, &IF_NONE_MATCH);
        let modified_since = headers.get(IF_MODIFIED_SINCE).filter(|value| !value.is_empty()).cloned();
        if none_match.is_none() && modified_since.is_none() {
            return None;
        }
        // Cache-Control: no-cache asks for the thing itself, whatever copy there is
        let no_cache =
            headers.get_all(CACHE_CONTROL).iter().any(|line| line.as_bytes().split(|byte| *byte == b',').any(|part| without_blanks(part) == b"no-cache"));
        Some(Self { none_match, modified_since, no_cache })
    }

    /// Whether the copy the sender holds is still good, so that 304 can answer in place
    /// of an answer with this status and these headers (Express's `req.fresh`).
    pub(crate) fn fresh(&self, status: StatusCode, answer: &HeaderMap) -> bool {
        if !(status.is_success() || status == StatusCode::NOT_MODIFIED) || self.no_cache {
            return false;
        }
        if let Some(none_match) = &self.none_match
            && none_match.as_bytes() != b"*"
        {
            let Some(etag) = answer.get(ETAG).map(HeaderValue::as_bytes).filter(|etag| !etag.is_empty()) else { return false };
            // A weak tag ("W/...") and the strong one of the same name are the same here
            let same = |candidate: &[u8]| candidate == etag || candidate.strip_prefix(b"W/") == Some(etag) || etag.strip_prefix(b"W/") == Some(candidate);
            if !none_match.as_bytes().split(|byte| *byte == b',').any(|tag| same(without_spaces(tag))) {
                return false;
            }
        }
        if let Some(modified_since) = &self.modified_since {
            let date = |value: &HeaderValue| value.to_str().ok().and_then(|text| httpdate::parse_http_date(text).ok());
            match (answer.get(LAST_MODIFIED).and_then(date), date(modified_since)) {
                (Some(modified), Some(since)) if modified <= since => {}
                _ => return false,
            }
        }
        true
    }
}

/// The lines of the header `name` as the one list they are (joined with ", ", as Node
/// joins them); `None` when it was not sent, or says nothing.
fn one_list(headers: &HeaderMap, name: &HeaderName) -> Option<HeaderValue> {
    let mut lines = headers.get_all(name).iter();
    let first = lines.next()?;
    let Some(second) = lines.next() else {
        // Nearly always: one line, which is not copied
        return Some(first).filter(|line| !line.is_empty()).cloned();
    };
    let mut joined = first.as_bytes().to_vec();
    for line in std::iter::once(second).chain(lines) {
        joined.extend_from_slice(b", ");
        joined.extend_from_slice(line.as_bytes());
    }
    HeaderValue::from_bytes(&joined).ok()
}

/// `part` without the blanks around it: what `\s` is among the bytes a header can hold (a
/// header is read byte for character, so 0xA0 is the space that does not break).
fn without_blanks(mut part: &[u8]) -> &[u8] {
    const BLANK: [u8; 3] = [b' ', b'\t', 0xA0];
    while let [first, rest @ ..] = part
        && BLANK.contains(first)
    {
        part = rest;
    }
    while let [rest @ .., last] = part
        && BLANK.contains(last)
    {
        part = rest;
    }
    part
}

/// `tag` without the spaces around it.
fn without_spaces(mut tag: &[u8]) -> &[u8] {
    while let Some(rest) = tag.strip_prefix(b" ") {
        tag = rest;
    }
    while let Some(rest) = tag.strip_suffix(b" ") {
        tag = rest;
    }
    tag
}

#[cfg(test)]
#[path = "response_test.rs"]
mod tests;
