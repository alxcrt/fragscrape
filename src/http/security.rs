//! The headers every answer carries: what helmet sets with the options of index.ts (none),
//! by name and by value.

use http::header::Entry;
use http::header::{
    CONTENT_SECURITY_POLICY, REFERRER_POLICY, STRICT_TRANSPORT_SECURITY, X_CONTENT_TYPE_OPTIONS, X_DNS_PREFETCH_CONTROL, X_FRAME_OPTIONS, X_XSS_PROTECTION,
};
use http::{HeaderMap, HeaderName, HeaderValue};

/// `Cross-Origin-Resource-Policy`: who may embed an answer. `same-origin` on every answer;
/// the images say `cross-origin`, being made for other sites' `<img>` tags.
pub static CROSS_ORIGIN_RESOURCE_POLICY: HeaderName = HeaderName::from_static("cross-origin-resource-policy");

/// helmet's policy for what a page of this service may load
pub const CONTENT_SECURITY_POLICY_VALUE: &str = "default-src 'self';base-uri 'self';font-src 'self' https: data:;form-action 'self';frame-ancestors 'self';img-src 'self' data:;object-src 'none';script-src 'self';script-src-attr 'none';style-src 'self' https: 'unsafe-inline';upgrade-insecure-requests";

static HEADERS: [(HeaderName, HeaderValue); 12] = [
    (CONTENT_SECURITY_POLICY, HeaderValue::from_static(CONTENT_SECURITY_POLICY_VALUE)),
    (HeaderName::from_static("cross-origin-opener-policy"), HeaderValue::from_static("same-origin")),
    (HeaderName::from_static("cross-origin-resource-policy"), HeaderValue::from_static("same-origin")),
    (HeaderName::from_static("origin-agent-cluster"), HeaderValue::from_static("?1")),
    (REFERRER_POLICY, HeaderValue::from_static("no-referrer")),
    (STRICT_TRANSPORT_SECURITY, HeaderValue::from_static("max-age=15552000; includeSubDomains")),
    (X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff")),
    (X_DNS_PREFETCH_CONTROL, HeaderValue::from_static("off")),
    (HeaderName::from_static("x-download-options"), HeaderValue::from_static("noopen")),
    (X_FRAME_OPTIONS, HeaderValue::from_static("SAMEORIGIN")),
    (HeaderName::from_static("x-permitted-cross-domain-policies"), HeaderValue::from_static("none")),
    (X_XSS_PROTECTION, HeaderValue::from_static("0")),
];

/// Give an answer the security headers it does not set itself. (helmet runs before the
/// route, so a route's own header of the same name stands: the images' resource policy,
/// the documentation's content policy.)
pub(crate) fn apply(headers: &mut HeaderMap) {
    for (name, value) in &HEADERS {
        // One look-up for each: this runs for every answer
        if let Entry::Vacant(unset) = headers.entry(name) {
            unset.insert(value.clone());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_answer_gets_the_headers_helmet_sets() {
        let golden: serde_json::Map<String, serde_json::Value> = serde_json::from_str(include_str!("../../tests/golden/http/security_headers.json")).unwrap();
        let mut headers = HeaderMap::new();
        apply(&mut headers);
        assert_eq!(headers.len(), golden.len());
        for (name, value) in &golden {
            assert_eq!(headers.get(name.as_str()).and_then(|ours| ours.to_str().ok()), value.as_str(), "{name}");
        }
        // Express names itself in X-Powered-By, and helmet takes that out
        assert!(!headers.contains_key("x-powered-by"));
    }

    #[test]
    fn a_header_the_answer_set_itself_stands() {
        let mut headers = HeaderMap::new();
        headers.insert(CROSS_ORIGIN_RESOURCE_POLICY.clone(), HeaderValue::from_static("cross-origin"));
        apply(&mut headers);
        assert_eq!(headers.get(&CROSS_ORIGIN_RESOURCE_POLICY).unwrap(), "cross-origin");
        assert_eq!(headers.len(), 12);
    }
}
