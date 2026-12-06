//! What can go wrong, in one type.
//!
//! An [`Error`] carries its kind and its message. The kinds that answer a request with a
//! status of their own (not found, try again later, bad input) are the ones the API tells
//! its callers about; everything else is an internal error to a caller and a line in the log.
//! Errors are cheap to clone, because one failed reading is often the answer for everyone
//! who waited for it ([`crate::rt::Promise`]).

use std::fmt;
use std::sync::Arc;

/// What kind of failure an [`Error`] is. Code decides by kind, never by message.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ErrorKind {
    /// The request is wrong (400)
    Validation,
    /// The request's body is larger than is read (413)
    TooLarge,
    /// The request's body is in a form that is not read (415)
    UnsupportedMedia,
    /// There is no such thing (404)
    NotFound,
    /// The first source has no page for this perfume (404; also counts as [`ErrorKind::NotFound`])
    NotAtFirstSource,
    /// A source cannot be asked right now: its budget is used up, or it refused us recently (503)
    SourceBusy,
    /// The page that came is an error page of the source (502)
    ErrorPage,
    /// A request through a proxy failed before the source was reached
    Way,
    /// The database cannot be written just now: another connection holds it
    DatabaseBusy,
    /// Any other failure of the database
    Database,
    /// A web search for prices failed
    SearchFailed,
    /// Anything else
    Other,
}

/// A failure: its kind and what to say about it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Error {
    pub kind: ErrorKind,
    message: Arc<str>,
}

pub type Result<T, E = Error> = std::result::Result<T, E>;

/// What a caller is told when a source cannot be asked.
pub const SOURCE_BUSY: &str = "This perfume's data is not stored yet and cannot be fetched right now; try again later";

impl Error {
    pub fn of(kind: ErrorKind, message: impl Into<Arc<str>>) -> Self {
        Self { kind, message: message.into() }
    }

    /// A failure with nothing more to it than its message.
    pub fn new(message: impl Into<Arc<str>>) -> Self {
        Self::of(ErrorKind::Other, message)
    }

    pub fn validation(message: impl Into<Arc<str>>) -> Self {
        Self::of(ErrorKind::Validation, message)
    }

    /// "`resource` not found"
    pub fn not_found(resource: impl fmt::Display) -> Self {
        Self::of(ErrorKind::NotFound, format!("{resource} not found"))
    }

    /// The first source has no page for perfume `id`.
    pub fn not_at_first_source(id: i64) -> Self {
        Self::of(ErrorKind::NotAtFirstSource, format!("Details for perfume {id} not found"))
    }

    pub fn source_busy() -> Self {
        Self::of(ErrorKind::SourceBusy, SOURCE_BUSY)
    }

    pub fn source_busy_because(message: impl Into<Arc<str>>) -> Self {
        Self::of(ErrorKind::SourceBusy, message)
    }

    pub fn way(message: impl Into<Arc<str>>) -> Self {
        Self::of(ErrorKind::Way, message)
    }

    pub fn error_page(message: impl fmt::Display) -> Self {
        Self::of(ErrorKind::ErrorPage, format!("Error page detected: {message}"))
    }

    pub fn message(&self) -> &str {
        &self.message
    }

    /// The HTTP status this failure answers a request with; `None` for a failure that says
    /// nothing a caller should read (answered as 500, "Internal Server Error").
    pub const fn status(&self) -> Option<u16> {
        match self.kind {
            ErrorKind::Validation => Some(400),
            ErrorKind::TooLarge => Some(413),
            ErrorKind::UnsupportedMedia => Some(415),
            ErrorKind::NotFound | ErrorKind::NotAtFirstSource => Some(404),
            ErrorKind::SourceBusy => Some(503),
            ErrorKind::ErrorPage => Some(502),
            ErrorKind::Way | ErrorKind::DatabaseBusy | ErrorKind::Database | ErrorKind::SearchFailed | ErrorKind::Other => None,
        }
    }

    pub fn is(&self, kind: ErrorKind) -> bool {
        self.kind == kind
    }

    /// Not found, for whatever reason.
    pub fn is_not_found(&self) -> bool {
        matches!(self.kind, ErrorKind::NotFound | ErrorKind::NotAtFirstSource)
    }

    pub fn is_source_busy(&self) -> bool {
        self.kind == ErrorKind::SourceBusy
    }

    /// The database cannot be written just now. That is no failure of what was being
    /// stored, and the next write would only wait on the same lock again.
    pub fn is_database_busy(&self) -> bool {
        self.kind == ErrorKind::DatabaseBusy
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for Error {}

impl From<rusqlite::Error> for Error {
    fn from(err: rusqlite::Error) -> Self {
        use rusqlite::ffi::ErrorCode;
        let busy = matches!(
            &err,
            rusqlite::Error::SqliteFailure(failure, _) if matches!(failure.code, ErrorCode::DatabaseBusy | ErrorCode::DatabaseLocked)
        );
        Self::of(if busy { ErrorKind::DatabaseBusy } else { ErrorKind::Database }, err.to_string())
    }
}

impl From<serde_json::Error> for Error {
    fn from(err: serde_json::Error) -> Self {
        Self::new(err.to_string())
    }
}

impl From<std::io::Error> for Error {
    fn from(err: std::io::Error) -> Self {
        Self::new(err.to_string())
    }
}

/// Stable machine-readable code for an HTTP status.
pub const fn error_code(status: u16) -> &'static str {
    match status {
        400 => "invalid_request",
        401 => "unauthorized",
        403 => "forbidden",
        404 => "not_found",
        405 => "method_not_allowed",
        408 => "timeout",
        413 => "payload_too_large",
        415 => "unsupported_media_type",
        429 => "rate_limited",
        502 => "upstream_error",
        503 => "unavailable",
        _ if status >= 500 => "internal_error",
        _ => "error",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_statuses_to_stable_codes() {
        let codes: Vec<_> = [400, 401, 404, 429, 502, 500].into_iter().map(error_code).collect();
        assert_eq!(codes, ["invalid_request", "unauthorized", "not_found", "rate_limited", "upstream_error", "internal_error"]);
        assert_eq!(error_code(403), "forbidden");
        assert_eq!(error_code(503), "unavailable");
        assert_eq!(error_code(418), "error");
        let named: Vec<_> = [405, 408, 413, 415].into_iter().map(error_code).collect();
        assert_eq!(named, ["method_not_allowed", "timeout", "payload_too_large", "unsupported_media_type"]);
    }

    #[test]
    fn says_what_a_caller_may_read() {
        assert_eq!(Error::not_found("Perfume 7").to_string(), "Perfume 7 not found");
        assert_eq!(Error::not_found("Perfume 7").status(), Some(404));
        assert!(Error::not_at_first_source(7).is_not_found());
        assert_eq!(Error::source_busy().status(), Some(503));
        assert_eq!(Error::validation("q is required").status(), Some(400));
        assert_eq!(Error::new("boom").status(), None);
        assert_eq!(Error::way("proxy down").status(), None);
    }

    #[test]
    fn tells_a_locked_database_from_a_broken_one() {
        let locked = rusqlite::Error::SqliteFailure(rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_BUSY), None);
        assert!(Error::from(locked).is_database_busy());
        let broken = rusqlite::Error::SqliteFailure(rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_CORRUPT), None);
        assert!(Error::from(broken).is(ErrorKind::Database));
    }
}
