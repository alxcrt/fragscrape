use super::*;

const KEY: &str = "test-key-0123456789abcdef";

fn load(keys: &[&str]) -> Middleware {
    api_key_auth(&keys.iter().map(|key| (*key).to_owned()).collect::<Vec<_>>())
}

fn req(headers: &[(&str, &str)]) -> Request {
    headers.iter().fold(Request::get("/api/stats"), |request, (name, value)| request.with_header(name, value))
}

/// Whether the request was let on (`next` was called); otherwise the status it was answered with.
fn passed(auth: &Middleware, mut request: Request) -> Result<(), Response> {
    match auth(&mut request).unwrap() {
        Flow::Next => Ok(()),
        Flow::Answer(response) => Err(response),
    }
}

#[test]
fn is_open_when_no_keys_are_configured() {
    let auth = load(&[]);
    assert!(passed(&auth, req(&[])).is_ok());
}

#[test]
fn rejects_a_missing_key_with_401() {
    let auth = load(&[KEY]);
    let refusal = passed(&auth, req(&[])).unwrap_err();
    assert_eq!(refusal.status, 401);
}

#[test]
fn rejects_a_wrong_key() {
    let auth = load(&[KEY]);
    let refusal = passed(&auth, req(&[("X-API-Key", "wrong-key-0123456789abcdef")])).unwrap_err();
    assert_eq!(refusal.status, 401);
}

#[test]
fn accepts_x_api_key() {
    let auth = load(&[KEY]);
    assert!(passed(&auth, req(&[("X-API-Key", KEY)])).is_ok());
}

#[test]
fn accepts_authorization_bearer_and_any_of_several_keys() {
    let auth = load(&["other-key-0123456789abcdef", KEY]);
    assert!(passed(&auth, req(&[("Authorization", &format!("Bearer {KEY}"))])).is_ok());
}

#[test]
fn a_refusal_says_how_to_ask() {
    crate::clock::mock(1_796_500_000_000);
    let refusal = passed(&load(&[KEY]), req(&[])).unwrap_err();
    assert_eq!(refusal.header(WWW_AUTHENTICATE), Some("Bearer realm=\"fragscrape\""));
    assert_eq!(
        refusal.text(),
        r#"{"success":false,"code":"unauthorized","error":"Missing or invalid API key (send X-API-Key or Authorization: Bearer)","timestamp":"2026-12-05T19:46:40.000Z"}"#
    );
}

#[test]
fn a_key_is_read_from_either_header_as_the_typescript_reads_it() {
    let auth = load(&[KEY]);
    let with = |name: &str, value: &str| passed(&auth, req(&[(name, value)])).is_ok();
    assert!(with("x-api-key", &format!("  {KEY}\t")));
    assert!(with("authorization", &format!("bearer {KEY}")));
    assert!(with("authorization", &format!("BEARER \t {KEY}  ")));
    assert!(!with("authorization", &format!("Bearer{KEY}")));
    assert!(!with("authorization", &format!("Basic {KEY}")));
    assert!(!with("authorization", &format!("Token Bearer {KEY}")));
    assert!(!with("authorization", KEY));
    assert!(!with("authorization", "Bearer "));
    assert!(!with("authorization", "Bearer    "));
    assert!(!with("authorization", "Bear"));
    assert!(!with("x-api-key", &format!("{KEY}x")));
    assert!(!with("x-api-key", &KEY[..KEY.len() - 1]));
    // A key in X-API-Key is the one that counts, also when it is wrong
    assert!(passed(&auth, req(&[("X-API-Key", "wrong-key-0123456789abcdef"), ("Authorization", &format!("Bearer {KEY}"))])).is_err());
    assert!(passed(&auth, req(&[("X-API-Key", "   "), ("Authorization", &format!("Bearer {KEY}"))])).is_err());
    // ... but an empty one is none
    assert!(passed(&auth, req(&[("X-API-Key", ""), ("Authorization", &format!("Bearer {KEY}"))])).is_ok());
}
