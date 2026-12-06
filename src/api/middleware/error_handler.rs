//! What a request is answered with when no route answers it, or the route fails.
//!
//! The error classes of errorHandler.ts are the kinds of [`crate::errors::Error`]; a
//! handler that fails needs no `asyncHandler` around it, its `Err` comes here by itself.

use crate::errors::Error;
use crate::http::{Request, Response};
use crate::logger;

/// A failure as an answer: its own status and words when it has them (bad input, not
/// found, try again later), and for everything else 500 "Internal Server Error", the
/// failure itself going to the log and not to the caller.
pub fn error_handler(err: &Error) -> Response {
    match err.status() {
        Some(status) => Response::failure(err.message(), status),
        None => {
            logger::error(format!("Unhandled error: {err}"));
            Response::failure("Internal Server Error", 500)
        }
    }
}

/// The answer to a path that has no route.
pub fn not_found_handler(req: &Request) -> Response {
    Response::failure(&format!("Route {} not found", req.original_url()), 404)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::errors::ErrorKind;
    use crate::{clock, logger};

    fn said(response: &Response) -> (u16, serde_json::Value) {
        (response.status.as_u16(), response.body_json())
    }

    #[test]
    fn a_failure_that_speaks_to_the_caller_is_answered_with_its_status_and_its_words() {
        clock::mock(1_796_500_000_000);
        logger::capture();
        let timestamp = "2026-12-05T19:46:40.000Z";
        for (error, status, code) in [
            (Error::validation("q is required"), 400, "invalid_request"),
            (Error::not_found("Perfume 7"), 404, "not_found"),
            (Error::not_at_first_source(7), 404, "not_found"),
            (Error::source_busy(), 503, "unavailable"),
            (Error::error_page("blocked"), 502, "upstream_error"),
        ] {
            let response = error_handler(&error);
            assert_eq!(said(&response), (status, json!({ "success": false, "code": code, "error": error.message(), "timestamp": timestamp })));
            assert_eq!(response.header("content-type"), Some("application/json; charset=utf-8"));
        }
        assert!(logger::captured().is_empty());
    }

    #[test]
    fn any_other_failure_is_logged_and_answered_without_its_words() {
        logger::capture();
        for error in [
            Error::new("the disk is full"),
            Error::way("proxy down"),
            Error::of(ErrorKind::Database, "no such table"),
            Error::of(ErrorKind::SearchFailed, "429"),
        ] {
            let response = error_handler(&error);
            let (status, body) = said(&response);
            assert_eq!(status, 500);
            assert_eq!((&body["code"], &body["error"]), (&json!("internal_error"), &json!("Internal Server Error")));
            assert_eq!(logger::captured_at(logger::Level::Error), [format!("Unhandled error: {error}")]);
        }
    }

    #[test]
    fn a_path_without_a_route_is_named_with_its_query() {
        let (status, body) = said(&not_found_handler(&Request::get("/nope?x=1")));
        assert_eq!(status, 404);
        assert_eq!(body["code"], "not_found");
        assert_eq!(body["error"], "Route /nope?x=1 not found");
        assert_eq!(body["success"], false);
    }
}
