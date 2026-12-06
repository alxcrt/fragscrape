//! The headers a source is asked with, when a request names none of its own.

/// The browser every request says it is.
pub const DEFAULT_USER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/120.0.0.0 Safari/537.36";

/// What a plain page request carries besides, in the order sent.
pub const DEFAULT_HEADERS: [(&str, &str); 2] =
    [("Accept-Language", "en-US,en;q=0.9"), ("Accept", "text/html,application/xhtml+xml,application/xml;q=0.9,image/webp,*/*;q=0.8")];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_headers_are_the_ones_the_sources_have_always_been_asked_with() {
        assert_eq!(DEFAULT_USER_AGENT, "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/120.0.0.0 Safari/537.36");
        assert_eq!(
            DEFAULT_HEADERS,
            [("Accept-Language", "en-US,en;q=0.9"), ("Accept", "text/html,application/xhtml+xml,application/xml;q=0.9,image/webp,*/*;q=0.8")]
        );
    }
}
