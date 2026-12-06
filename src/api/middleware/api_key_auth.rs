//! The API key every `/api` request needs.

use std::rc::Rc;

use http::HeaderValue;
use http::header::{AUTHORIZATION, WWW_AUTHENTICATE};
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;

use crate::http::{Flow, Middleware, Request, Response};

static X_API_KEY: http::HeaderName = http::HeaderName::from_static("x-api-key");

fn digest(value: &[u8]) -> [u8; 32] {
    Sha256::digest(value).into()
}

/// Extract a key from `X-API-Key: <key>` or `Authorization: Bearer <key>`.
fn presented_key(req: &Request) -> Option<&[u8]> {
    if let Some(header) = req.headers().get(&X_API_KEY).filter(|header| !header.is_empty()) {
        return Some(header.as_bytes().trim_ascii());
    }
    // "Bearer", in any case, white space, and the key
    let auth = req.headers().get(AUTHORIZATION)?.as_bytes();
    let (scheme, rest) = auth.split_at_checked(6)?;
    if !scheme.eq_ignore_ascii_case(b"bearer") || !rest.first()?.is_ascii_whitespace() {
        return None;
    }
    Some(rest.trim_ascii())
}

/// Require a configured API key when API_KEYS is set (`keys`). With no keys configured
/// the API stays open (local development); set REQUIRE_API_KEY=true to refuse
/// to start without keys instead.
pub fn api_key_auth(keys: &[String]) -> Middleware {
    let key_digests: Vec<[u8; 32]> = keys.iter().map(|key| digest(key.as_bytes())).collect();
    Rc::new(move |req: &mut Request| {
        if key_digests.is_empty() {
            return Ok(Flow::Next);
        }
        if let Some(key) = presented_key(req).filter(|key| !key.is_empty()) {
            let candidate = digest(key);
            // Compare against every key so timing doesn't reveal which one matched
            let mut ok = subtle::Choice::from(0);
            for known in &key_digests {
                ok |= candidate.ct_eq(known);
            }
            if bool::from(ok) {
                return Ok(Flow::Next);
            }
        }
        let refusal = Response::failure("Missing or invalid API key (send X-API-Key or Authorization: Bearer)", 401);
        Ok(Flow::Answer(refusal.with(WWW_AUTHENTICATE, HeaderValue::from_static("Bearer realm=\"fragscrape\""))))
    })
}

#[cfg(test)]
#[path = "api_key_auth_test.rs"]
mod tests;
