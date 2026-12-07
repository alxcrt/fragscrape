//! So many requests per client in a stretch of time, and no more: express-rate-limit with
//! its memory store, as index.ts and simple.ts set it up.
//!
//! Each client has a window of its own, which opens with its first request and closes
//! `window_ms` later; within it `max` requests pass and the rest are answered 429 (and
//! still counted). Counting costs one look-up. Clients are kept in two maps that change
//! places once per window, so a client not heard of for a window or two is forgotten
//! without anything ever walking the map.

use std::cell::RefCell;
use std::collections::HashMap;
use std::collections::hash_map::Entry;
use std::net::IpAddr;
use std::rc::Rc;

use http::header::RETRY_AFTER;
use http::{HeaderName, HeaderValue};
use sha2::{Digest, Sha256};

use super::app::{Flow, Middleware};
use super::client::{ClientAddr, canonical};
use super::request::Request;
use super::response::Response;
use crate::clock;
use crate::errors::Result;

static X_RATELIMIT_LIMIT: HeaderName = HeaderName::from_static("x-ratelimit-limit");
static X_RATELIMIT_REMAINING: HeaderName = HeaderName::from_static("x-ratelimit-remaining");
static X_RATELIMIT_RESET: HeaderName = HeaderName::from_static("x-ratelimit-reset");
static RATELIMIT_POLICY: HeaderName = HeaderName::from_static("ratelimit-policy");
static RATELIMIT_LIMIT: HeaderName = HeaderName::from_static("ratelimit-limit");
static RATELIMIT_REMAINING: HeaderName = HeaderName::from_static("ratelimit-remaining");
static RATELIMIT_RESET: HeaderName = HeaderName::from_static("ratelimit-reset");

/// Maximum length stored verbatim in [`Key::Text`]; longer strings are folded into a
/// fixed 16-byte SHA-256 prefix so arbitrary untrusted header values cannot inflate memory.
const MAX_KEY_TEXT_BYTES: usize = 64;

/// Maximum distinct clients kept per window map so a distributed flood cannot grow memory
/// without bound.
const MAX_CLIENTS_PER_WINDOW: usize = 65_536;

/// Whom a limit counts: a client by its address, or by any other text.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Key {
    /// An address, written the one way
    Addr(IpAddr),
    /// Whatever else a client is known by
    Text(Box<str>),
    /// A long text key, folded to a fixed digest
    Hashed([u8; 16]),
}

impl Key {
    /// The client of a request, by its address (`req.ip`).
    pub fn client(request: &Request) -> Self {
        match request.ip() {
            ClientAddr::Addr(address) => Self::address(address),
            ClientAddr::Named(named) => Self::of(named),
        }
    }

    /// A client by what a header says of it. An address is the same client however it is
    /// written ("::ffff:10.0.0.1" and "10.0.0.1").
    pub fn of(text: &str) -> Self {
        match text.parse::<IpAddr>() {
            Ok(address) => Self::address(address),
            Err(_) if text.len() <= MAX_KEY_TEXT_BYTES => Self::Text(text.into()),
            Err(_) => {
                let digest = Sha256::digest(text.as_bytes());
                let mut prefix = [0u8; 16];
                prefix.copy_from_slice(&digest[..16]);
                Self::Hashed(prefix)
            }
        }
    }

    pub(crate) fn address(address: IpAddr) -> Self {
        match canonical(address) {
            IpAddr::V4(address) => Self::Addr(address.into()),
            IpAddr::V6(address) => Self::Addr(std::net::Ipv6Addr::from_bits(address.to_bits() & (u128::MAX << 64)).into()),
        }
    }
}

/// How a limit is set up (the options of `rateLimit({ ... })`).
#[derive(Debug, Clone, Copy)]
pub struct Options {
    /// How long a client's window lasts (`windowMs`)
    pub window_ms: u64,
    /// How many requests pass in a window (`max`)
    pub max: u32,
    /// Whether the `X-RateLimit-*` headers are sent beside the `RateLimit-*` ones
    /// (`legacyHeaders`, which express-rate-limit sends unless told not to)
    pub legacy_headers: bool,
    /// What a request over the limit is told (the `handler`'s `sendError(res, message, 429)`)
    pub message: &'static str,
}

/// A limit, with the clients it has counted.
pub struct RateLimit {
    window_ms: i64,
    max: u32,
    legacy_headers: bool,
    message: &'static str,
    key: Box<dyn Fn(&Request) -> Key>,
    skip: Option<Box<dyn Fn(&Request) -> Result<bool>>>,
    /// The headers that are the same for every request
    limit: HeaderValue,
    policy: HeaderValue,
    clients: RefCell<Clients>,
}

#[derive(Debug, Clone, Copy)]
struct Client {
    hits: u32,
    /// When the client's window closes (ms since 1970)
    reset_at: i64,
}

#[derive(Default)]
struct Clients {
    /// The clients heard of since the maps last changed places
    current: HashMap<Key, Client>,
    /// Those heard of in the stretch before that
    previous: HashMap<Key, Client>,
    turned_at: i64,
}

impl Clients {
    /// Count one request of `key` at `now`.
    fn hit(&mut self, key: Key, now: i64, window_ms: i64) -> Client {
        let since = now - self.turned_at;
        if since >= window_ms {
            // Who was not heard of for a whole stretch is forgotten
            self.previous = if since >= 2 * window_ms { HashMap::new() } else { std::mem::take(&mut self.current) };
            self.current = HashMap::new();
            self.turned_at = now;
        }
        let at_capacity = self.current.len() >= MAX_CLIENTS_PER_WINDOW;
        let client = match self.current.entry(key) {
            Entry::Occupied(known) => known.into_mut(),
            Entry::Vacant(new) => {
                let client = self.previous.remove(new.key()).unwrap_or(Client { hits: 0, reset_at: now + window_ms });
                if at_capacity {
                    // Under an extreme flood, still count this request cleanly without growing unboundedly
                    let mut counted = client;
                    if counted.reset_at <= now {
                        counted = Client { hits: 0, reset_at: now + window_ms };
                    }
                    counted.hits = counted.hits.saturating_add(1);
                    return counted;
                }
                new.insert(client)
            }
        };
        if client.reset_at <= now {
            *client = Client { hits: 0, reset_at: now + window_ms };
        }
        client.hits = client.hits.saturating_add(1);
        *client
    }
}

impl RateLimit {
    /// A limit per client address (`req.ip`).
    pub fn new(options: Options) -> Self {
        let window_ms = i64::try_from(options.window_ms).unwrap_or(i64::MAX / 4).max(1);
        Self {
            window_ms,
            max: options.max,
            legacy_headers: options.legacy_headers,
            message: options.message,
            key: Box::new(Key::client),
            skip: None,
            limit: HeaderValue::from(options.max),
            policy: HeaderValue::from_str(&format!("{};w={}", options.max, (window_ms + 999) / 1000)).unwrap_or(HeaderValue::from_static("")),
            clients: RefCell::default(),
        }
    }

    /// Counting by `key` instead of by the client's address (`keyGenerator`).
    pub fn key(mut self, key: impl Fn(&Request) -> Key + 'static) -> Self {
        self.key = Box::new(key);
        self
    }

    /// Not counting, and not limiting, the requests `skip` says yes to (`skip`). When it
    /// cannot say (it looked something up, and that failed), the request fails with that
    /// (`next(err)`), uncounted.
    pub fn skip(mut self, skip: impl Fn(&Request) -> Result<bool> + 'static) -> Self {
        self.skip = Some(Box::new(skip));
        self
    }

    /// Count `request` and say whether it passes. Its answer, whoever gives it, will say
    /// how much of the limit is left; a request over the limit is answered 429 here, with
    /// `Retry-After`: the whole seconds until its window closes.
    pub fn check(&self, request: &mut Request) -> Result<Flow> {
        if let Some(skip) = &self.skip
            && skip(request)?
        {
            return Ok(Flow::Next);
        }
        let now = clock::now_ms();
        let key = (self.key)(request);
        let client = self.clients.borrow_mut().hit(key, now, self.window_ms);
        // Whole seconds until the window closes, rounded up
        let reset_seconds = ((client.reset_at - now).max(0) + 999) / 1000;
        let remaining = HeaderValue::from(self.max.saturating_sub(client.hits));
        let headers = request.answer_headers_mut();
        headers.reserve(if self.legacy_headers { 8 } else { 5 });
        if self.legacy_headers {
            headers.insert(X_RATELIMIT_LIMIT.clone(), self.limit.clone());
            headers.insert(X_RATELIMIT_REMAINING.clone(), remaining.clone());
            headers.insert(X_RATELIMIT_RESET.clone(), HeaderValue::from((client.reset_at + 999).div_euclid(1000)));
        }
        headers.insert(RATELIMIT_POLICY.clone(), self.policy.clone());
        headers.insert(RATELIMIT_LIMIT.clone(), self.limit.clone());
        headers.insert(RATELIMIT_REMAINING.clone(), remaining);
        if reset_seconds > 0 {
            headers.insert(RATELIMIT_RESET.clone(), HeaderValue::from(reset_seconds));
        } else {
            headers.remove(&RATELIMIT_RESET);
        }
        if client.hits <= self.max {
            return Ok(Flow::Next);
        }
        headers.insert(RETRY_AFTER, HeaderValue::from(reset_seconds));
        Ok(Flow::Answer(Response::failure(self.message, 429)))
    }

    /// The limit as middleware (`app.use('/api', limiter)`, or before one route).
    pub fn middleware(self) -> Middleware {
        let limit = Rc::new(self);
        Rc::new(move |request| limit.check(request))
    }
}

#[cfg(test)]
#[path = "rate_limit_test.rs"]
mod tests;
