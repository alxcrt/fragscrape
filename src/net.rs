//! Requests to the web that are not a source's pages: photos, shops' pages, the price
//! search, the name search.
//!
//! (A source's pages are asked for with curl, see `catalog::upstream`: the sources tell
//! clients apart by how they connect.) Connections are kept open between requests.
//!
//! Everything goes through [`send`], so a test can answer in the network's place
//! ([`stand_in`]). A test that has given no stand-in reaches this machine and nothing else:
//! any other request is refused, and the test fails when it ends ([`fail_if_network_was_tried`],
//! which [`crate::rt::run`] calls), also when the code under test took the refusal for a
//! request that failed and carried on.

use std::cell::RefCell;
use std::future::Future;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use futures::FutureExt;
use futures::future::LocalBoxFuture;

use crate::errors::{Error, Result};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Method {
    Get,
    Post,
}

/// One request. Build it with [`Request::get`] or [`Request::post`] and the methods after.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Request {
    pub method: Method,
    pub url: String,
    /// In the order given; a later header of the same name replaces an earlier one
    pub headers: Vec<(String, String)>,
    pub body: Option<Vec<u8>>,
    /// For the whole exchange, the answer's body included
    pub timeout_ms: u64,
    /// Whether a redirect is followed (up to 20) or handed back as the answer
    pub follow_redirects: bool,
    /// Refuse a host that resolves to an address which is not on the public internet
    pub public_only: bool,
    /// An answer longer than this is an error
    pub max_bytes: usize,
}

impl Request {
    pub fn get(url: impl Into<String>) -> Self {
        Self {
            method: Method::Get,
            url: url.into(),
            headers: Vec::new(),
            body: None,
            timeout_ms: 30_000,
            follow_redirects: true,
            public_only: false,
            max_bytes: 32 * 1024 * 1024,
        }
    }

    pub fn post(url: impl Into<String>, body: impl Into<Vec<u8>>) -> Self {
        Self { method: Method::Post, body: Some(body.into()), ..Self::get(url) }
    }

    #[must_use]
    pub fn header(mut self, name: &str, value: impl Into<String>) -> Self {
        self.headers.retain(|(existing, _)| !existing.eq_ignore_ascii_case(name));
        self.headers.push((name.to_owned(), value.into()));
        self
    }

    #[must_use]
    pub const fn timeout_ms(mut self, ms: u64) -> Self {
        self.timeout_ms = ms;
        self
    }

    /// A redirect is the answer: its status, and where it points in the `location` header.
    #[must_use]
    pub const fn no_redirects(mut self) -> Self {
        self.follow_redirects = false;
        self
    }

    #[must_use]
    pub const fn public_only(mut self) -> Self {
        self.public_only = true;
        self
    }

    #[must_use]
    pub const fn max_bytes(mut self, bytes: usize) -> Self {
        self.max_bytes = bytes;
        self
    }

    /// The value of a header of the request (any case).
    pub fn header_value(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(existing, _)| existing.eq_ignore_ascii_case(name)).map(|(_, value)| value.as_str())
    }
}

/// The answer to a [`Request`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Response {
    pub status: u16,
    /// The address that answered: the request's, or where redirects led
    pub url: String,
    /// Names in lower case
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl Response {
    /// An answer made by hand, for a stand-in.
    pub fn new(status: u16, body: impl Into<Vec<u8>>) -> Self {
        Self { status, url: String::new(), headers: Vec::new(), body: body.into() }
    }

    #[must_use]
    pub fn with_header(mut self, name: &str, value: impl Into<String>) -> Self {
        self.headers.push((name.to_ascii_lowercase(), value.into()));
        self
    }

    #[must_use]
    pub fn at(mut self, url: impl Into<String>) -> Self {
        self.url = url.into();
        self
    }

    /// 200 to 299 (`res.ok`).
    pub const fn ok(&self) -> bool {
        self.status >= 200 && self.status < 300
    }

    /// The first header of this name (any case).
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(existing, _)| existing.eq_ignore_ascii_case(name)).map(|(_, value)| value.as_str())
    }

    /// The body as UTF-8, with U+FFFD for what is none.
    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }

    /// Consume the response and return its body as UTF-8 without copying when valid.
    pub fn into_text(self) -> String {
        String::from_utf8(self.body).unwrap_or_else(|err| String::from_utf8_lossy(err.as_bytes()).into_owned())
    }
}

type StandIn = Rc<dyn Fn(Request) -> LocalBoxFuture<'static, Result<Response>>>;

thread_local! {
    static STAND_IN: RefCell<Option<StandIn>> = const { RefCell::new(None) };
    static TRIED: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    /// One client per combination of following redirects and public hosts only
    static CLIENTS: RefCell<[Option<reqwest::Client>; 4]> = const { RefCell::new([None, None, None, None]) };
}

/// From now on, on this thread, `answer` is asked in the network's place. For tests.
pub fn stand_in<F, Fut>(answer: F)
where
    F: Fn(Request) -> Fut + 'static,
    Fut: Future<Output = Result<Response>> + 'static,
{
    STAND_IN.set(Some(Rc::new(move |request| answer(request).boxed_local())));
}

/// Back to the network.
pub fn no_stand_in() {
    STAND_IN.set(None);
}

/// The error for a request a test may not make, which is also remembered, so the test
/// fails when it ends. `what` names the request ("curl https://...").
pub fn refused(what: &str) -> Error {
    TRIED.with_borrow_mut(|tried| tried.push(what.to_owned()));
    Error::new(format!("no network in tests: {what}"))
}

/// Fail (panic) when something on this thread was [`refused`].
pub fn fail_if_network_was_tried() {
    let tried = TRIED.take();
    assert!(tried.is_empty(), "The test tried to reach the network ({}). Give it a stand-in for that request.", tried.join(", "));
}

/// Whether `url` is on this machine (which a test may reach).
pub fn is_here(url: &str) -> bool {
    url::Url::parse(url)
        .ok()
        .and_then(|url| url.host_str().map(|host| matches!(host.trim_start_matches('[').trim_end_matches(']'), "127.0.0.1" | "::1" | "localhost")))
        .unwrap_or(false)
}

/// Send `request` and wait for its whole answer.
pub async fn send(request: Request) -> Result<Response> {
    if let Some(answer) = STAND_IN.with_borrow(Clone::clone) {
        return answer(request).await;
    }
    if cfg!(test) && !is_here(&request.url) {
        return Err(refused(&request.url));
    }
    over_the_network(request).await
}

async fn over_the_network(request: Request) -> Result<Response> {
    let failed = |err: &dyn std::fmt::Display| Error::new(crate::js::take(&format!("request failed: {err}"), 180));
    let address = url::Url::parse(&request.url).map_err(|err| failed(&err))?;
    if request.public_only && !literal_is_public(&address) {
        return Err(Error::new("request failed: host is not public"));
    }
    let client = client(request.follow_redirects, request.public_only)?;
    let mut builder = match request.method {
        Method::Get => client.get(address),
        Method::Post => client.post(address),
    };
    builder = builder.timeout(Duration::from_millis(request.timeout_ms));
    for (name, value) in &request.headers {
        builder = builder.header(name, value);
    }
    if let Some(body) = request.body {
        builder = builder.body(body);
    }
    let timed_out = |err: &reqwest::Error| {
        if err.is_timeout() { Error::new(format!("timed out after {} s", request.timeout_ms.div_ceil(1000))) } else { failed(&root_cause(err)) }
    };
    let mut answer = builder.send().await.map_err(|err| timed_out(&err))?;
    if answer.content_length().is_some_and(|length| length > request.max_bytes as u64) {
        return Err(Error::new("answer too large"));
    }
    let status = answer.status().as_u16();
    let url = answer.url().to_string();
    let headers = answer.headers().iter().map(|(name, value)| (name.as_str().to_owned(), String::from_utf8_lossy(value.as_bytes()).into_owned())).collect();
    // Cap upfront allocation so an untrusted Content-Length header cannot force a multi-MB spike
    let initial = usize::try_from(answer.content_length().unwrap_or(0)).unwrap_or(0).min(request.max_bytes).min(256 * 1024);
    let mut body = Vec::with_capacity(initial);
    while let Some(chunk) = answer.chunk().await.map_err(|err| timed_out(&err))? {
        if chunk.len() > request.max_bytes - body.len() {
            return Err(Error::new("answer too large"));
        }
        body.extend_from_slice(&chunk);
    }
    Ok(Response { status, url, headers, body })
}

/// The innermost reason of an error: reqwest's own text says little ("error sending request").
fn root_cause(err: &dyn std::error::Error) -> String {
    let mut cause = err;
    while let Some(next) = cause.source() {
        cause = next;
    }
    cause.to_string()
}

fn client(follow_redirects: bool, public_only: bool) -> Result<reqwest::Client> {
    let slot = usize::from(follow_redirects) * 2 + usize::from(public_only);
    if let Some(client) = CLIENTS.with_borrow(|clients| clients[slot].clone()) {
        return Ok(client);
    }
    let redirects = if !follow_redirects {
        reqwest::redirect::Policy::none()
    } else if public_only {
        reqwest::redirect::Policy::custom(|attempt| {
            if attempt.previous().len() >= 20 {
                attempt.error("too many redirects")
            } else if literal_is_public(attempt.url()) {
                attempt.follow()
            } else {
                attempt.error("host is not public")
            }
        })
    } else {
        reqwest::redirect::Policy::limited(20)
    };
    let mut builder = reqwest::Client::builder()
        .redirect(redirects)
        .connect_timeout(Duration::from_secs(15))
        .pool_max_idle_per_host(4)
        .pool_idle_timeout(Duration::from_secs(60));
    if public_only {
        builder = builder.dns_resolver(Arc::new(PublicOnly));
    }
    let client = builder.build().map_err(|err| Error::new(format!("request failed: {err}")))?;
    CLIENTS.with_borrow_mut(|clients| clients[slot] = Some(client.clone()));
    Ok(client)
}

/// False for an address written as a number that is not on the public internet. A name is
/// judged when it is resolved ([`PublicOnly`]).
fn literal_is_public(url: &url::Url) -> bool {
    match url.host() {
        Some(url::Host::Ipv4(ip)) => is_public(IpAddr::V4(ip)),
        Some(url::Host::Ipv6(ip)) => is_public(IpAddr::V6(ip)),
        Some(url::Host::Domain(_)) => true,
        None => false,
    }
}

/// Resolves a name, and refuses it when any of its addresses is not public: a shop's
/// address must not lead into this machine or its network.
struct PublicOnly;

impl reqwest::dns::Resolve for PublicOnly {
    fn resolve(&self, name: reqwest::dns::Name) -> reqwest::dns::Resolving {
        Box::pin(async move {
            let addresses: Vec<SocketAddr> = tokio::net::lookup_host((name.as_str(), 0)).await?.collect();
            if addresses.is_empty() || !addresses.iter().all(|address| is_public(address.ip())) {
                return Err("host is not public".into());
            }
            Ok(Box::new(addresses.into_iter()) as reqwest::dns::Addrs)
        })
    }
}

const fn v4(a: u8, b: u8, c: u8, d: u8, bits: u32) -> (u32, u32) {
    (u32::from_be_bytes([a, b, c, d]), bits)
}

/// IPv4 ranges that are not the public internet: this network, private, shared, loopback,
/// link-local, protocol assignments, documentation, benchmarking, multicast, reserved.
const PRIVATE_V4: [(u32, u32); 14] = [
    v4(0, 0, 0, 0, 8),
    v4(10, 0, 0, 0, 8),
    v4(100, 64, 0, 0, 10),
    v4(127, 0, 0, 0, 8),
    v4(169, 254, 0, 0, 16),
    v4(172, 16, 0, 0, 12),
    v4(192, 0, 0, 0, 24),
    v4(192, 0, 2, 0, 24),
    v4(192, 168, 0, 0, 16),
    v4(198, 18, 0, 0, 15),
    v4(198, 51, 100, 0, 24),
    v4(203, 0, 113, 0, 24),
    v4(224, 0, 0, 0, 4),
    v4(240, 0, 0, 0, 4),
];

/// Of IPv6's global range (2000::/3), what is not the public internet: protocol
/// assignments (2001::/23), documentation (2001:db8::/32), 6to4 (2002::/16).
const PRIVATE_V6: [(u128, u32); 3] = [(0x2001_0000 << 96, 23), (0x2001_0db8 << 96, 32), (0x2002_0000 << 96, 16)];

/// Whether `ip` is an address on the public internet.
pub fn is_public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => public_v4(ip),
        IpAddr::V6(ip) => public_v6(ip),
    }
}

fn public_v4(ip: Ipv4Addr) -> bool {
    let ip = u32::from(ip);
    !PRIVATE_V4.iter().any(|&(net, bits)| (ip ^ net) >> (32 - bits) == 0)
}

fn public_v6(ip: Ipv6Addr) -> bool {
    let ip = u128::from(ip);
    ip >> 125 == 0b001 && !PRIVATE_V6.iter().any(|&(net, bits)| (ip ^ net) >> (128 - bits) == 0)
}

#[cfg(test)]
#[path = "net_test.rs"]
mod tests;
