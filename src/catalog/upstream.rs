//! Paced, budgeted page requests to a data source.
//!
//! Both sources sit behind a bot filter that reacts to two things:
//! - the client: an ordinary HTTP client and older curl builds get a bot-check page, a
//!   current curl (the image's, from Debian 13) does not. So pages are fetched with curl.
//! - bursts: 61 lookups in one minute (one scanned shelf) got the server's address
//!   challenged on every request; about 60 pages in ten minutes got a 12-minute block.
//!
//! So each source has one queue: one request at a time, a minimum gap, and a budget over
//! rolling windows, with a share kept free for requests someone is waiting on. A refusal
//! opens a circuit breaker: no requests for a while (longer after each repeat), so we
//! neither dig deeper nor make callers wait on a source that will not answer. Budget and
//! breaker are stored, so restarts and deploys do not reset them.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::fmt;
use std::future::Future;
use std::ops::Deref;
use std::panic::AssertUnwindSafe;
use std::process::Stdio;
use std::rc::Rc;
use std::sync::LazyLock;

use futures::FutureExt;
use futures::future::LocalBoxFuture;
use regex::Regex;
use tokio::io::{AsyncRead, AsyncReadExt};
use url::Url;

use crate::catalog::catalog::raw_db;
use crate::catalog::headers::{DEFAULT_HEADERS, DEFAULT_USER_AGENT};
use crate::errors::{Error, ErrorKind, Result};
use crate::{clock, js, logger, net, rt};

/// Whether someone is waiting for the answer of a request, or it is work in the background:
/// a share of every window of a source's budget is kept for the first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Urgency {
    /// Someone is waiting for the answer
    Waiting,
    /// Work in the background, which may be put off
    Background,
}

/// One turn in a source's line: a request to make, or a place held for one (no work yet).
struct Turn {
    at: u64,
    /// The request to make at this turn, until it is taken to be made
    work: RefCell<Option<Work>>,
    /// A request was put here (and may have been made since)
    used: Cell<bool>,
    /// The place was given up: the line goes on past it
    given: Cell<bool>,
    /// What passes the place when it is neither used nor given up, once the line waits at it
    timer: RefCell<Option<rt::Timer>>,
}

/// A request waiting for its turn: making it, and answering whoever asked.
type Work = Box<dyn FnOnce() -> LocalBoxFuture<'static, ()>>;

impl Turn {
    fn clear_timer(&self) {
        if let Some(timer) = self.timer.take() {
            timer.clear();
        }
    }
}

/// A place in a source's line, held for a request to be made later ([`Upstream::hold`]):
/// the line waits there until a request uses it (made with it as its asker's place) or it
/// is given up ([`Upstream::release`]). Clones are the same place.
#[derive(Clone)]
pub struct Place(Rc<Turn>);

impl Place {
    /// Its number in the line: places and requests are numbered in the order they came.
    pub fn at(&self) -> u64 {
        self.0.at
    }
}

impl fmt::Debug for Place {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Place").field("at", &self.0.at).finish()
    }
}

/// A reading that asks for pages: its urgency is read when a request's turn comes, as it
/// can rise while the request waits in the line (someone came to wait for that reading).
/// It can carry a place held for it: its next request is made there instead of at the end
/// of the line.
#[derive(Debug)]
pub struct Reading {
    urgency: Cell<Urgency>,
    place: RefCell<Option<Place>>,
}

impl Reading {
    /// A reading for `urgency`, with a place held for its first request if there is one.
    pub fn new(urgency: Urgency, place: Option<Place>) -> Rc<Self> {
        Rc::new(Self { urgency: Cell::new(urgency), place: RefCell::new(place) })
    }

    /// For whom the reading is made now.
    pub fn urgency(&self) -> Urgency {
        self.urgency.get()
    }

    /// From now on the reading is made for `urgency`: its requests still in the line too.
    pub fn set_urgency(&self, urgency: Urgency) {
        self.urgency.set(urgency);
    }

    /// The place held for its next request, if any. A request takes it.
    pub fn place(&self) -> Option<Place> {
        self.place.borrow().clone()
    }

    /// Its next request is made at `place`.
    pub fn set_place(&self, place: Option<Place>) {
        *self.place.borrow_mut() = place;
    }
}

/// Who a request is for: an urgency, or a [`Reading`] whose urgency is read when its turn comes.
#[derive(Debug, Clone)]
pub enum Asker {
    /// A request by itself, for this urgency
    Urgency(Urgency),
    /// A request of a reading: for the reading's urgency when its turn comes, at the reading's place if it holds one
    Reading(Rc<Reading>),
}

impl Asker {
    /// For whom the request is made, as things stand now.
    pub fn urgency(&self) -> Urgency {
        match self {
            Self::Urgency(urgency) => *urgency,
            Self::Reading(reading) => reading.urgency(),
        }
    }
}

impl From<Urgency> for Asker {
    fn from(urgency: Urgency) -> Self {
        Self::Urgency(urgency)
    }
}

impl From<Rc<Reading>> for Asker {
    fn from(reading: Rc<Reading>) -> Self {
        Self::Reading(reading)
    }
}

/// The longest the line waits at a place held for a request that has not come. It is meant
/// to come within the same moment (the reading's next step, with no request between); this
/// only keeps a mistake from stopping a source.
const HOLD_MAX_MS: u64 = 10_000;

/// What a source answered: the status, the page, and where a redirect points ("" for none).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PageResponse {
    /// The HTTP status
    pub status: u16,
    /// The page, unpacked, as text
    pub body: String,
    /// Where a redirect points, as the source wrote it; "" for none
    pub redirect: String,
}

/// What [`Upstream::page`] read, and the address of the page actually read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Page {
    /// The HTTP status; 404 also for a redirect that was not followed
    pub status: u16,
    /// The page, unpacked, as text
    pub body: String,
    /// Where a redirect points; "" for none
    pub redirect: String,
    /// The address of the page actually read: the one asked for, or where its redirect led
    pub url: String,
}

impl Page {
    fn read(response: PageResponse, url: String) -> Self {
        Self { status: response.status, body: response.body, redirect: response.redirect, url }
    }

    fn not_found(url: String) -> Self {
        Self { status: 404, body: String::new(), redirect: String::new(), url }
    }
}

/// What to send instead of a plain page request: other headers, a body (which makes it a
/// POST), a shorter time limit. `PageRequest::default()` is the plain request.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PageRequest {
    /// Sent in place of the default headers, in this order
    pub headers: Option<Vec<(String, String)>>,
    /// Sent as the request's body, which makes it a POST
    pub body: Option<String>,
    /// For the whole request; 25 when not given
    pub timeout_seconds: Option<u64>,
    /// Send over a connection that stays open between requests (an API asked many times in a row)
    pub kept_open: bool,
    /// An HTTP proxy the request leaves through ("http://host:port"), for a page asked from another country
    pub proxy: Option<String>,
    /// The largest page this request takes, in bytes as read (unpacked); 6 MB when not given
    pub max_bytes: Option<usize>,
}

impl PageRequest {
    /// The plain request, to be changed with the methods after.
    pub fn new() -> Self {
        Self::default()
    }

    /// Send this header (and, from the first one on, none of the default headers). A later
    /// header of the same name replaces an earlier one.
    #[must_use]
    pub fn header(mut self, name: &str, value: impl Into<String>) -> Self {
        let headers = self.headers.get_or_insert_default();
        headers.retain(|(existing, _)| !existing.eq_ignore_ascii_case(name));
        headers.push((name.to_owned(), value.into()));
        self
    }

    /// Send this body, which makes the request a POST.
    #[must_use]
    pub fn body(mut self, body: impl Into<String>) -> Self {
        self.body = Some(body.into());
        self
    }

    /// Give the whole request this long instead of 25 seconds.
    #[must_use]
    pub const fn timeout_seconds(mut self, seconds: u64) -> Self {
        self.timeout_seconds = Some(seconds);
        self
    }

    /// Send over a connection that stays open between requests, not with curl.
    #[must_use]
    pub const fn kept_open(mut self) -> Self {
        self.kept_open = true;
        self
    }

    /// Leave through this HTTP proxy ("http://host:port").
    #[must_use]
    pub fn proxy(mut self, proxy: impl Into<String>) -> Self {
        self.proxy = Some(proxy.into());
        self
    }

    /// Take a page of up to this many bytes, unpacked, instead of 6 MB.
    #[must_use]
    pub const fn max_bytes(mut self, bytes: usize) -> Self {
        self.max_bytes = Some(bytes);
        self
    }

    /// The proxy to leave through; none for an empty address.
    fn way(&self) -> Option<&str> {
        self.proxy.as_deref().filter(|proxy| !proxy.is_empty())
    }
}

const MB: usize = 1024 * 1024;
const MAX_PAGE_BYTES: usize = 6 * MB;
/// Reaching the other end (the source, or the proxy) may take this long; the whole request has its own limit
const CONNECT_SECONDS: u64 = 10;

// ---------- curl ----------

/// What curl is started with: the one place a source's page request leaves the process.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CurlStart {
    /// The program: "curl"
    pub command: String,
    /// Its arguments, each one argument whatever it holds: no shell reads them
    pub args: Vec<String>,
    /// The process is stopped when it has written more than this, in bytes
    pub max_buffer: usize,
    /// The process is stopped when it has not ended after this long
    pub timeout_ms: u64,
}

/// How a started process ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Exit {
    /// By itself, with this exit code (0: all went well)
    Code(i32),
    /// Stopped from here: it wrote more than it may
    TooMuch,
    /// Without an exit code: stopped by a signal, from here at the time limit or from outside
    Stopped,
    /// It could not be started; the system's name for why ("ENOENT")
    NotStarted(String),
}

/// A process that has ended, and what it wrote until then.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CurlEnd {
    /// How it ended
    pub exit: Exit,
    /// What it wrote out: the page, then curl's own last line
    pub stdout: String,
    /// What it said of an error
    pub stderr: String,
}

type CurlStandIn = Rc<dyn Fn(CurlStart) -> LocalBoxFuture<'static, CurlEnd>>;
type RandomStandIn = Rc<dyn Fn(&mut [u8])>;

thread_local! {
    static CURL_STAND_IN: RefCell<Option<CurlStandIn>> = const { RefCell::new(None) };
    static RANDOM_STAND_IN: RefCell<Option<RandomStandIn>> = const { RefCell::new(None) };
}

/// From now on, on this thread, `answer` is asked in place of starting curl. For tests.
pub fn curl_stand_in<F, Fut>(answer: F)
where
    F: Fn(CurlStart) -> Fut + 'static,
    Fut: Future<Output = CurlEnd> + 'static,
{
    CURL_STAND_IN.set(Some(Rc::new(move |start| answer(start).boxed_local())));
}

/// Back to the system's curl.
pub fn no_curl_stand_in() {
    CURL_STAND_IN.set(None);
}

/// From now on, on this thread, `fill` gives the bytes that are otherwise random. For tests.
pub fn random_stand_in(fill: impl Fn(&mut [u8]) + 'static) {
    RANDOM_STAND_IN.set(Some(Rc::new(fill)));
}

/// Back to random bytes.
pub fn no_random_stand_in() {
    RANDOM_STAND_IN.set(None);
}

/// `count` random bytes, written as hexadecimal digits (`randomBytes(count).toString('hex')`).
pub fn random_hex(count: usize) -> Result<String> {
    let mut bytes = vec![0u8; count];
    match RANDOM_STAND_IN.with_borrow(Clone::clone) {
        Some(fill) => fill(&mut bytes),
        None => getrandom::fill(&mut bytes).map_err(|err| Error::new(format!("no random bytes: {err}")))?,
    }
    let mut hex = String::with_capacity(count * 2);
    for byte in bytes {
        hex.push(char::from_digit(u32::from(byte >> 4), 16).unwrap_or('0'));
        hex.push(char::from_digit(u32::from(byte & 15), 16).unwrap_or('0'));
    }
    Ok(hex)
}

/// The arguments of a process that are addresses on another machine (which no test may reach).
fn addresses_elsewhere(start: &CurlStart) -> Vec<&str> {
    let starts_with = |word: &str, prefix: &str| word.get(..prefix.len()).is_some_and(|start| start.eq_ignore_ascii_case(prefix));
    start.args.iter().map(String::as_str).filter(|word| (starts_with(word, "http://") || starts_with(word, "https://")) && !net::is_here(word)).collect()
}

/// Start curl and wait for its end: the stand-in, when a test gave one, else the system's.
async fn start_curl(start: CurlStart) -> Result<CurlEnd> {
    if let Some(answer) = CURL_STAND_IN.with_borrow(Clone::clone) {
        return Ok(answer(start).await);
    }
    if cfg!(test) {
        let elsewhere = addresses_elsewhere(&start);
        if !elsewhere.is_empty() {
            return Err(net::refused(&format!("{} {}", start.command, elsewhere.join(" "))));
        }
    }
    Ok(run_process(&start).await)
}

/// What the system calls the reason a process could not be started.
fn system_name(err: &std::io::Error) -> String {
    use std::io::ErrorKind as Kind;
    match err.kind() {
        Kind::NotFound => "ENOENT".to_owned(),
        Kind::PermissionDenied => "EACCES".to_owned(),
        Kind::ArgumentListTooLong => "E2BIG".to_owned(),
        Kind::OutOfMemory => "ENOMEM".to_owned(),
        Kind::WouldBlock => "EAGAIN".to_owned(),
        _ => err.to_string(),
    }
}

/// Keep `chunk`, as far as `limit` bytes in all allow. Whether it was more than that.
fn keep(kept: &mut Vec<u8>, chunk: &[u8], limit: usize) -> bool {
    let room = limit.saturating_sub(kept.len());
    if chunk.len() > room {
        kept.extend_from_slice(&chunk[..room]);
        true
    } else {
        kept.extend_from_slice(chunk);
        false
    }
}

/// Read both of a process's outputs to their ends. Stops early, and says so, when one of
/// them is longer than `limit` bytes.
async fn read_outputs(
    out: &mut (impl AsyncRead + Unpin),
    err: &mut (impl AsyncRead + Unpin),
    stdout: &mut Vec<u8>,
    stderr: &mut Vec<u8>,
    limit: usize,
) -> bool {
    let mut out_chunk = vec![0u8; 64 * 1024];
    let mut err_chunk = vec![0u8; 4 * 1024];
    let (mut out_open, mut err_open) = (true, true);
    while out_open || err_open {
        tokio::select! {
            read = out.read(&mut out_chunk), if out_open => match read {
                Ok(count) if count > 0 => {
                    if keep(stdout, &out_chunk[..count], limit) {
                        return true;
                    }
                }
                _ => out_open = false,
            },
            read = err.read(&mut err_chunk), if err_open => match read {
                Ok(count) if count > 0 => {
                    if keep(stderr, &err_chunk[..count], limit) {
                        return true;
                    }
                }
                _ => err_open = false,
            },
        }
    }
    false
}

/// Bytes as text: UTF-8, with U+FFFD for what is none. No copy is made of what is UTF-8.
fn text(bytes: Vec<u8>) -> String {
    String::from_utf8(bytes).unwrap_or_else(|err| String::from_utf8_lossy(err.as_bytes()).into_owned())
}

/// Run a process to its end. No shell is involved. It is stopped when it writes more than
/// `max_buffer` bytes, or has not ended after `timeout_ms`; what it wrote until then is kept.
async fn run_process(start: &CurlStart) -> CurlEnd {
    let mut command = tokio::process::Command::new(&start.command);
    command.args(&start.args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(true);
    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(err) => return CurlEnd { exit: Exit::NotStarted(system_name(&err)), stdout: String::new(), stderr: String::new() },
    };
    let (mut stdout, mut stderr) = (Vec::new(), Vec::new());
    let (out, err) = (child.stdout.take(), child.stderr.take());
    let ended = rt::timeout(start.timeout_ms, async {
        let too_much = match (out, err) {
            (Some(mut out), Some(mut err)) => read_outputs(&mut out, &mut err, &mut stdout, &mut stderr, start.max_buffer).await,
            _ => false,
        };
        if too_much { None } else { Some(child.wait().await) }
    })
    .await;
    let exit = match ended {
        Some(Some(Ok(status))) => status.code().map_or(Exit::Stopped, Exit::Code),
        Some(Some(Err(_))) => Exit::Stopped,
        Some(None) => {
            drop(child.kill().await);
            Exit::TooMuch
        }
        None => {
            drop(child.kill().await);
            Exit::Stopped
        }
    };
    CurlEnd { exit, stdout: text(stdout), stderr: text(stderr) }
}

/// curl's own last line: the status, the proxy's answer to CONNECT, a redirect's target.
struct Written {
    status: u16,
    /// Whether the proxy's answer to CONNECT was 200: the connection to the source stood
    tunnel_stood: bool,
    redirect: String,
}

/// Read curl's last line, "<mark> <status> <the proxy's answer> <redirect target>". Only a
/// line that starts with this request's mark is curl's: a page may end in anything, also
/// in "404 000".
fn written(last: &str, mark: &str) -> Option<Written> {
    let rest = last.strip_prefix(mark)?.strip_prefix(' ')?;
    let bytes = rest.as_bytes();
    let digits = |from: usize| bytes.get(from..from + 3).is_some_and(|part| part.iter().all(u8::is_ascii_digit));
    if !digits(0) || bytes.get(3) != Some(&b' ') || !digits(4) {
        return None;
    }
    let redirect = match bytes.get(7) {
        None => "",
        Some(b' ') => &rest[8..],
        Some(_) => return None,
    };
    // A target is the rest of one line
    if redirect.contains(['\n', '\r', '\u{2028}', '\u{2029}']) {
        return None;
    }
    Some(Written { status: rest[..3].parse().ok()?, tunnel_stood: &rest[4..7] == "200", redirect: redirect.to_owned() })
}

/// One request with the system's curl. No shell is involved; redirects are not followed.
/// --disable: ignore any curlrc. --globoff: brackets in a URL are never expanded into
/// several requests.
async fn curl_get(url: &str, request: &PageRequest) -> Result<PageResponse> {
    let seconds = request.timeout_seconds.unwrap_or(25);
    // curl's own limit counts the bytes that arrive, packed; the page it writes out is unpacked
    // (a brand listing: 22 times larger), and only the buffer below holds that to the limit
    let limit = request.max_bytes.unwrap_or(MAX_PAGE_BYTES);
    // What curl writes after the page starts with a word made for this request, so that no
    // piece of a page can be taken for it
    let mark = random_hex(8)?;
    let mut args: Vec<String> =
        ["--disable", "--globoff", "--silent", "--show-error", "--compressed", "--proto", "=https", "--max-time"].map(String::from).into();
    args.push(seconds.to_string());
    args.push("--connect-timeout".to_owned());
    args.push(CONNECT_SECONDS.min(seconds).to_string());
    // IPv6 first, with IPv4 only if it cannot connect within 2 s: an address the source
    // has flagged in one family must not answer by winning a connection race
    args.extend(["--happy-eyeballs-timeout-ms", "2000", "--max-filesize"].map(String::from));
    args.push(limit.to_string());
    args.extend(["--user-agent", DEFAULT_USER_AGENT].map(String::from));
    match &request.headers {
        Some(headers) => args.extend(headers.iter().flat_map(|(name, value)| ["--header".to_owned(), format!("{name}: {value}")])),
        None => args.extend(DEFAULT_HEADERS.iter().flat_map(|(name, value)| ["--header".to_owned(), format!("{name}: {value}")])),
    }
    if let Some(body) = &request.body {
        args.extend(["--data-raw".to_owned(), body.clone()]);
    }
    // The proxy only carries the connection (CONNECT): the page is still asked for by this curl, over TLS
    if let Some(proxy) = request.way() {
        args.extend(["--proxy".to_owned(), proxy.to_owned()]);
    }
    // After the page, on a line of its own: the mark, the status, the proxy's answer to
    // CONNECT (000 without a proxy, or when none came), a redirect's target
    args.extend(["--write-out".to_owned(), format!("\n{mark} %{{http_code}} %{{http_connect}} %{{redirect_url}}"), url.to_owned()]);
    let ended = start_curl(CurlStart { command: "curl".to_owned(), args, max_buffer: limit + 4096, timeout_ms: (seconds + 5) * 1000 }).await?;
    read_curl(ended, &mark, limit, request.way().is_some())
}

/// What a curl that has ended says of its request.
fn read_curl(ended: CurlEnd, mark: &str, limit: usize, through_proxy: bool) -> Result<PageResponse> {
    let CurlEnd { exit, mut stdout, stderr } = ended;
    // curl's last line, when it got to write one: a request cut off from outside (the
    // answer too large for the buffer, the time limit of this process) ends in a piece of
    // the page instead, of which nothing is concluded
    let cut = stdout.rfind('\n');
    let written = written(cut.map_or(stdout.as_str(), |cut| &stdout[cut + 1..]), mark);
    if exit != Exit::Code(0) {
        // curl's own message ("curl: (28) Operation timed out...") says why. A page larger
        // than the buffer is stopped from here, and curl says nothing about that
        let message = if exit == Exit::TooMuch {
            format!("request failed: the page is larger than {} MB", js::round(limit as f64 / MB as f64))
        } else {
            let said = js::trim(&stderr).rsplit('\n').next().unwrap_or_default();
            let why = if said.is_empty() {
                match &exit {
                    Exit::Code(code) => format!("exit {code}"),
                    Exit::NotStarted(name) => format!("exit {name}"),
                    Exit::Stopped | Exit::TooMuch => "exit unknown".to_owned(),
                }
            } else {
                said.to_owned()
            };
            format!("request failed: {}", js::take(&why, 160))
        };
        // Through a proxy curl also says whether the connection to the source ever stood: the
        // proxy's answer to CONNECT. The same message ("Recv failure: Connection reset by
        // peer", "Connection timed out") comes before and after that point, so only this tells.
        let way_failed = through_proxy && written.as_ref().is_some_and(|written| !written.tunnel_stood);
        return Err(if way_failed { Error::way(message) } else { Error::new(message) });
    }
    let Some(written) = written else { return Err(Error::new("request failed: curl ended without a status")) };
    // The page is everything before curl's line
    stdout.truncate(cut.unwrap_or(0));
    Ok(PageResponse { status: written.status, body: stdout, redirect: written.redirect })
}

// ---------- the kept-open connection ----------

/// A failure of a kept-open request, said as every failed request is: "request failed: ...".
fn request_failed(err: Error) -> Error {
    if err.message().starts_with("request failed: ") { err } else { Error::of(err.kind, js::take(&format!("request failed: {err}"), 180)) }
}

/// One request over a connection kept open between requests: for an API that is asked
/// several times while someone types, where a new process and a new TLS handshake for
/// every question tripled the wait (about 450 ms against 140 ms from the server). Not for
/// the sources' pages: those tell clients apart by how they connect, and curl is the one
/// they accept. Redirects are not followed. A connection the other side has closed
/// meanwhile is not used again: the client sends the request on a new one.
async fn kept_open_get(url: &str, request: &PageRequest) -> Result<PageResponse> {
    let seconds = request.timeout_seconds.unwrap_or(25);
    let at = Url::parse(url).map_err(|_| Error::new("Invalid URL"))?;
    if at.scheme() != "https" {
        return Err(Error::new("request failed: not https"));
    }
    let mut ask = match &request.body {
        None => net::Request::get(url),
        Some(body) => net::Request::post(url, body.as_bytes()),
    }
    .no_redirects()
    .timeout_ms(seconds * 1000)
    .max_bytes(request.max_bytes.unwrap_or(MAX_PAGE_BYTES))
    .header("User-Agent", DEFAULT_USER_AGENT);
    match &request.headers {
        Some(headers) => {
            for (name, value) in headers {
                ask = ask.header(name, value);
            }
        }
        None => {
            for (name, value) in DEFAULT_HEADERS {
                ask = ask.header(name, value);
            }
        }
    }
    let answer = net::send(ask).await.map_err(request_failed)?;
    Ok(PageResponse { status: answer.status, body: answer.text(), redirect: answer.header("location").unwrap_or_default().to_owned() })
}

// ---------- the transport ----------

/// How a page is asked for. Replaceable in tests ([`transport::stand_in`]);
/// [`transport::set_no_gap`] skips the pause between requests.
pub mod transport {
    use super::*;

    type StandIn = Rc<dyn Fn(String, PageRequest) -> LocalBoxFuture<'static, Result<PageResponse>>>;

    thread_local! {
        static STAND_IN: RefCell<Option<StandIn>> = const { RefCell::new(None) };
        static NO_GAP: Cell<bool> = const { Cell::new(false) };
    }

    /// Ask for the page at `url`: with curl, or over the kept-open connection when the
    /// request says so. Redirects are not followed.
    pub async fn get(url: &str, request: PageRequest) -> Result<PageResponse> {
        if let Some(answer) = STAND_IN.with_borrow(Clone::clone) {
            return answer(url.to_owned(), request).await;
        }
        if request.kept_open { kept_open_get(url, &request).await } else { curl_get(url, &request).await }
    }

    /// From now on, on this thread, `answer` is asked for every page in the sources' place. For tests.
    pub fn stand_in<F, Fut>(answer: F)
    where
        F: Fn(String, PageRequest) -> Fut + 'static,
        Fut: Future<Output = Result<PageResponse>> + 'static,
    {
        STAND_IN.set(Some(Rc::new(move |url, request| answer(url, request).boxed_local())));
    }

    /// Back to curl and the kept-open connection.
    pub fn no_stand_in() {
        STAND_IN.set(None);
    }

    /// Whether the pause between requests is skipped.
    pub fn no_gap() -> bool {
        NO_GAP.get()
    }

    /// Skip the pause between requests from now on, on this thread, or keep it again. For tests.
    pub fn set_no_gap(no_gap: bool) {
        NO_GAP.set(no_gap);
    }
}

// ---------- the pace ----------

/// The first 2000 characters of a page, counted as JavaScript counts them (UTF-16 units).
fn head(body: &str, units: usize) -> &str {
    if body.len() <= units {
        return body;
    }
    let mut count = 0;
    for (index, c) in body.char_indices() {
        count += c.len_utf16();
        if count > units {
            return &body[..index];
        }
    }
    body
}

/// The bot-check page served in place of the content, should it arrive with status 200.
/// Only its title identifies it: normal pages of these sites carry the same protection
/// script, so the script says nothing.
fn is_bot_check(body: &str) -> bool {
    static TITLE: LazyLock<Regex> = LazyLock::new(|| Regex::new(&format!("(?i-u:<title>)[{}]*(?i-u:Just a moment)", js::SPACE)).expect("the pattern is valid"));
    TITLE.is_match(head(body, 2000))
}

const MINUTE: i64 = 60 * 1000;

/// How a way through a proxy rests after a request on it failed before the source was
/// reached (a failure of kind `Way`): two minutes, doubling with each repeat up to half an
/// hour. The request is worth making again once the way is back.
const WAY_REST_MS: i64 = 2 * MINUTE;
const WAY_REST_MAX_MS: i64 = 30 * MINUTE;

fn refused_by_default(res: &PageResponse) -> bool {
    res.status == 429 || res.status == 403 || (res.status == 200 && is_bot_check(&res.body))
}

/// Which answers mean "stop asking".
pub type Refused = Rc<dyn Fn(&PageResponse) -> bool>;

/// How a source is asked.
#[derive(Clone)]
pub struct UpstreamOptions {
    /// The requests allowed per rolling window
    pub budget: Budget,
    /// The least time between the starts of two requests
    pub gap_ms: i64,
    /// First pause after a refusal; doubles with each repeat up to `max_pause_ms`
    pub pause_ms: i64,
    /// The longest pause after a refusal
    pub max_pause_ms: i64,
    /// Which answers mean "stop asking". Default: 429, 403, or the bot-check page
    pub refused: Option<Refused>,
    /// An HTTP proxy every request of this source leaves through ([`PageRequest::proxy`])
    pub proxy: Option<String>,
}

impl UpstreamOptions {
    /// The options every source has; the others are set with the methods after.
    pub fn new(budget: Budget, gap_ms: i64, pause_ms: i64, max_pause_ms: i64) -> Self {
        Self { budget, gap_ms, pause_ms, max_pause_ms, refused: None, proxy: None }
    }

    /// The source's own rule for which answers mean "stop asking".
    #[must_use]
    pub fn refused(mut self, refused: impl Fn(&PageResponse) -> bool + 'static) -> Self {
        self.refused = Some(Rc::new(refused));
        self
    }

    /// Every request leaves through this HTTP proxy.
    #[must_use]
    pub fn proxy(mut self, proxy: impl Into<String>) -> Self {
        self.proxy = Some(proxy.into());
        self
    }
}

/// Allowed requests per rolling window: (window in seconds, total, share usable by background work)
pub type Budget = Vec<(i64, i64, i64)>;

/// `first` doubled `times` times, as far as a number holds it.
fn doubled(first: i64, times: i64) -> i64 {
    match times {
        ..=0 => first,
        1..=61 => first.saturating_mul(1 << times),
        _ => first.saturating_mul(i64::MAX),
    }
}

/// How often something outside may be asked: a budget of requests over rolling windows,
/// with a share kept free for requests someone is waiting on, and a rest after it refused
/// or could not be reached (longer after each repeat of the same cause). Both are stored,
/// so restarts and deploys do not reset them.
///
/// Every method reads or writes the database and fails when that does: with a locked
/// database, as a failure that [`Error::is_database_busy`] tells.
#[derive(Debug, Clone)]
pub struct Pace {
    name: String,
    budget: Budget,
}

impl Pace {
    /// A pace named `name`: what it spends and how it rests is stored under the name, so
    /// two paces of one name are one.
    pub fn new(name: impl Into<String>, budget: Budget) -> Self {
        Self { name: name.into(), budget }
    }

    /// The name its requests and its rests are stored under.
    pub fn name(&self) -> &str {
        &self.name
    }

    fn state(&self, key: &str) -> Result<i64> {
        let stored = raw_db().get("SELECT value FROM upstream_state WHERE key = ?", [format!("{}:{key}", self.name)], |row| row.get::<_, String>(0))?;
        Ok(stored.and_then(|value| js::parse_int(&value)).unwrap_or(0))
    }

    fn set_state(&self, key: &str, value: i64) -> Result<()> {
        raw_db().run("INSERT OR REPLACE INTO upstream_state (key, value) VALUES (?, ?)", (format!("{}:{key}", self.name), value.to_string()))?;
        Ok(())
    }

    /// It refused us recently, or the way to it failed: no requests until the rest ends.
    pub fn paused(&self) -> Result<bool> {
        Ok(clock::now_ms() < self.state("paused_until")?)
    }

    /// For how many more seconds no request is made (0 when it is not paused)
    pub fn paused_for(&self) -> Result<i64> {
        let left = self.state("paused_until")?.saturating_sub(clock::now_ms());
        // Whole seconds, a begun one counted
        Ok((left.div_euclid(1000) + i64::from(left.rem_euclid(1000) != 0)).max(0))
    }

    fn allowed(urgency: Urgency, total: i64, background: i64) -> i64 {
        match urgency {
            Urgency::Waiting => total,
            Urgency::Background => background,
        }
    }

    /// Whether a request may be made now without exceeding any window.
    pub fn budget_left(&self, urgency: Urgency) -> Result<bool> {
        if self.paused()? {
            return Ok(false);
        }
        let db = raw_db();
        let now = clock::now_seconds();
        for &(window, total, background) in &self.budget {
            let made: i64 =
                db.get("SELECT COUNT(*) FROM upstream_requests WHERE source = ? AND at > ?", (&self.name, now - window), |row| row.get(0))?.unwrap_or(0);
            if made >= Self::allowed(urgency, total, background) {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// In how many seconds a request may be made again as far as the budget goes (0: now).
    /// A window is free again once the request that fills it has left it.
    pub fn free_in(&self, urgency: Urgency) -> Result<i64> {
        let db = raw_db();
        let now = clock::now_seconds();
        let mut wait = 0;
        for &(window, total, background) in &self.budget {
            let allowed = Self::allowed(urgency, total, background);
            let filling: Option<i64> = db.get(
                "SELECT at FROM upstream_requests WHERE source = ? AND at > ? ORDER BY at DESC LIMIT 1 OFFSET ?",
                (&self.name, now - window, (allowed - 1).max(0)),
                |row| row.get(0),
            )?;
            if let Some(at) = filling {
                wait = wait.max(at + window - now);
            }
        }
        Ok(wait)
    }

    /// Count one request, made now.
    pub fn spend(&self) -> Result<()> {
        let db = raw_db();
        db.run("INSERT INTO upstream_requests (source, at) VALUES (?, ?)", (&self.name, clock::now_seconds()))?;
        db.run("DELETE FROM upstream_requests WHERE at < ?", [clock::now_seconds() - 2 * 24 * 60 * 60])?;
        Ok(())
    }

    /// No requests for a while: `first` milliseconds, twice as long with each repeat of the
    /// same `cause` (counted until [`Pace::over`]), `longest` at most. Returns how long.
    pub fn rest(&self, cause: &str, first: i64, longest: i64) -> Result<i64> {
        let repeats = self.state(cause)?.saturating_add(1);
        let rest = doubled(first, repeats - 1).min(longest);
        self.set_state(cause, repeats)?;
        self.set_state("paused_until", clock::now_ms().saturating_add(rest))?;
        Ok(rest)
    }

    /// A cause of rests is over: the next rest for it starts short again.
    pub fn over(&self, cause: &str) -> Result<()> {
        if self.state(cause)? > 0 {
            self.set_state(cause, 0)?;
        }
        Ok(())
    }
}

// ---------- a source ----------

struct Inner {
    pace: Pace,
    origin: String,
    options: UpstreamOptions,
    /// Requests are made one at a time, in the order their turns were taken: the order of
    /// `line` (`at` numbers them).
    line: RefCell<VecDeque<Rc<Turn>>>,
    turns: Cell<u64>,
    busy: Cell<bool>,
    last_request: Cell<i64>,
}

/// A request is under way; over when this is dropped, however the request ended.
struct UnderWay<'a>(&'a Cell<bool>);

impl Drop for UnderWay<'_> {
    fn drop(&mut self) {
        self.0.set(false);
    }
}

/// A source: its pace ([`Pace`], whose methods it has), and the line its requests are made
/// in, one at a time. Clones are the same source.
#[derive(Clone)]
pub struct Upstream {
    inner: Rc<Inner>,
}

impl Deref for Upstream {
    type Target = Pace;

    fn deref(&self) -> &Pace {
        &self.inner.pace
    }
}

/// The origin of an address, as a source is given it: "https://www.example.com"
/// (`new URL(url).origin`).
pub fn origin_of(url: &str) -> Result<String> {
    Ok(Url::parse(url).map_err(|_| Error::new("Invalid URL"))?.origin().ascii_serialization())
}

/// Whether an address is at `origin` to anyone who reads it, curl among them: it begins
/// with the origin as written, its path, query or fragment follows at once, and nothing
/// in it is a character that readers treat differently.
///
/// [`origin_of`] reads an address by the URL standard, and curl is given the text as it
/// is. The two do not read every text alike: "https://source.example\@other.example/" is
/// the source's by the standard (a backslash is a slash) and other.example's to curl (it
/// is part of a user name). An address the two could take for different hosts is not
/// asked for.
///
/// A blank after the origin is no such character: it cannot move where the host ends, and
/// curl either refuses the address (as every curl of the last years does) or asks for it
/// as it is written.
fn plainly_at(url: &str, origin: &str) -> bool {
    let Some((head, rest)) = url.split_at_checked(origin.len()) else { return false };
    head.eq_ignore_ascii_case(origin)
        && (rest.is_empty() || rest.starts_with(['/', '?', '#']))
        && !url.bytes().any(|byte| byte == b'\\' || byte.is_ascii_control())
}

impl Upstream {
    /// A source named `name` (its budget and rests are stored under the name) whose pages
    /// are all at `origin` ("https://www.example.com", see [`origin_of`]).
    pub fn new(name: impl Into<String>, origin: impl Into<String>, options: UpstreamOptions) -> Self {
        Self {
            inner: Rc::new(Inner {
                pace: Pace::new(name, options.budget.clone()),
                origin: origin.into(),
                options,
                line: RefCell::new(VecDeque::new()),
                turns: Cell::new(0),
                busy: Cell::new(false),
                last_request: Cell::new(0),
            }),
        }
    }

    fn turn(&self, work: Option<Work>) -> Rc<Turn> {
        let at = self.inner.turns.get();
        self.inner.turns.set(at + 1);
        Rc::new(Turn { at, used: Cell::new(work.is_some()), work: RefCell::new(work), given: Cell::new(false), timer: RefCell::new(None) })
    }

    /// One request, when its turn has come.
    async fn run(&self, url: &str, asker: &Asker, request: Option<PageRequest>) -> Result<PageResponse> {
        let inner = &*self.inner;
        if origin_of(url)? != inner.origin || !plainly_at(url, &inner.origin) {
            return Err(Error::new("request outside the source"));
        }
        if !self.budget_left(asker.urgency())? {
            return Err(Error::source_busy());
        }
        let wait = if transport::no_gap() { 0 } else { inner.last_request.get() + inner.options.gap_ms - clock::now_ms() };
        if wait > 0 {
            rt::sleep(wait.unsigned_abs()).await;
        }
        self.spend()?;
        inner.last_request.set(clock::now_ms());
        let proxy = inner.options.proxy.as_deref().filter(|proxy| !proxy.is_empty());
        let request = match proxy {
            Some(proxy) => PageRequest { proxy: Some(proxy.to_owned()), ..request.unwrap_or_default() },
            None => request.unwrap_or_default(),
        };
        let res = match transport::get(url, request).await {
            Ok(res) => res,
            Err(err) if err.is(ErrorKind::Way) => {
                let rest = self.rest("way_failures", WAY_REST_MS, WAY_REST_MAX_MS)?;
                logger::warn(format!(
                    "The way to source \"{}\" failed ({err}); no requests on it for {} min",
                    self.name(),
                    js::round(rest as f64 / MINUTE as f64)
                ));
                return Err(Error::source_busy());
            }
            Err(err) => return Err(err),
        };
        if proxy.is_some() {
            self.over("way_failures")?;
        }
        let refused = inner.options.refused.as_ref().map_or_else(|| refused_by_default(&res), |refused| refused(&res));
        if refused {
            let pause = self.rest("refusals", inner.options.pause_ms, inner.options.max_pause_ms)?;
            logger::warn(format!(
                "Source \"{}\" refused a request ({}); no requests for {} min",
                self.name(),
                res.status,
                js::round(pause as f64 / MINUTE as f64)
            ));
            return Err(Error::source_busy());
        }
        if res.status == 200 {
            self.over("refusals")?;
        }
        Ok(res)
    }

    /// Fetch one page of this source. Fails as source-busy ([`Error::is_source_busy`]) when
    /// the budget is used up or the source refuses; other failures (timeouts, a locked
    /// database) are failures of their own. A status other than 200 is an answer, not a failure.
    ///
    /// The request takes its place in the line when this is called, not when the answer is
    /// first waited for, and it is made whether or not anyone waits.
    pub fn get(&self, url: &str, asker: impl Into<Asker>, request: Option<PageRequest>) -> LocalBoxFuture<'static, Result<PageResponse>> {
        let asker = asker.into();
        let (answer, answered) = rt::deferred();
        // A reading's place is used once: its next request goes to the end of the line
        let held = match &asker {
            Asker::Urgency(_) => None,
            Asker::Reading(reading) => reading.place.take(),
        };
        let (this, url) = (self.clone(), url.to_owned());
        let work: Work = Box::new(move || {
            async move {
                // A request that panics has failed, as one that fails in any other way:
                // whoever asked is told, and the line goes on behind it
                let made = AssertUnwindSafe(this.run(&url, &asker, request)).catch_unwind().await;
                answer.resolve(made.unwrap_or_else(|panic| Err(Error::new(format!("the request broke off: {}", rt::panic_said(&*panic))))));
            }
            .boxed_local()
        });
        let held = held.filter(|held| !held.0.given.get() && !held.0.used.get() && self.inner.line.borrow().iter().any(|turn| Rc::ptr_eq(turn, &held.0)));
        match held {
            Some(held) => {
                *held.0.work.borrow_mut() = Some(work);
                held.0.used.set(true);
                held.0.clear_timer();
            }
            None => {
                let turn = self.turn(Some(work));
                self.inner.line.borrow_mut().push_back(turn);
            }
        }
        self.soon_next();
        answered.boxed_local()
    }

    /// A place in the line, now, for a request to be made later: one made with it (as its
    /// asker's place) goes there, ahead of requests that came after it. Give it up with
    /// [`Upstream::release`] once it will not be used.
    pub fn hold(&self) -> Place {
        let turn = self.turn(None);
        self.inner.line.borrow_mut().push_back(turn.clone());
        Place(turn)
    }

    /// A held place will not be used: the line goes on past it. Nothing when it was used.
    pub fn release(&self, place: &Place) {
        let turn = &place.0;
        if turn.used.get() || turn.given.get() {
            return;
        }
        turn.given.set(true);
        turn.clear_timer();
        self.soon_next();
    }

    /// Look at the line once whoever changed it has finished what they are doing.
    fn soon_next(&self) {
        let this = self.clone();
        rt::spawn(async move { this.next().await });
    }

    /// The request whose turn it is, unless one is under way or the line waits at a held place.
    fn take_turn(&self) -> Option<Work> {
        let inner = &*self.inner;
        if inner.busy.get() {
            return None;
        }
        let mut line = inner.line.borrow_mut();
        while line.front().is_some_and(|turn| turn.given.get()) {
            line.pop_front();
        }
        let head = line.front()?.clone();
        let Some(work) = head.work.take() else {
            let mut timer = head.timer.borrow_mut();
            if timer.is_none() {
                let (this, held) = (self.clone(), Place(head.clone()));
                *timer = Some(rt::set_timeout(HOLD_MAX_MS, move || {
                    logger::warn(format!(
                        "Source \"{}\": a place held in its line was neither used nor given up within {} s; the line goes on",
                        this.name(),
                        HOLD_MAX_MS / 1000
                    ));
                    this.release(&held);
                }));
            }
            return None;
        };
        line.pop_front();
        inner.busy.set(true);
        Some(work)
    }

    /// Makes the requests of the line, one after the other, until one is under way already
    /// (whoever makes that one goes on with the line), the line waits at a held place, or
    /// it is empty.
    async fn next(&self) {
        while let Some(work) = self.take_turn() {
            let under_way = UnderWay(&self.inner.busy);
            work().await;
            // Whoever waited for the answer hears it before the next request starts
            rt::immediate().await;
            drop(under_way);
        }
    }

    /// Fetch a page, following one redirect, and only to this source's own host and only if
    /// `follow` accepts the target. Any other redirect reads as "not found" (status 404).
    /// `url` in the result is the page actually read. `request` applies to both requests.
    ///
    /// As with [`Upstream::get`], the first request takes its place in the line when this
    /// is called.
    pub fn page(
        &self,
        url: &str,
        asker: impl Into<Asker>,
        follow: impl Fn(&Url) -> bool + 'static,
        request: Option<PageRequest>,
    ) -> LocalBoxFuture<'static, Result<Page>> {
        let asker = asker.into();
        let first = self.get(url, asker.clone(), request.clone());
        let (this, url) = (self.clone(), url.to_owned());
        async move {
            let res = first.await?;
            if res.status < 300 || res.status >= 400 {
                return Ok(Page::read(res, url));
            }
            // An unreadable target is no target
            let next = Url::parse(&url).and_then(|base| base.join(&res.redirect)).ok();
            let Some(next) = next.filter(|next| next.origin().ascii_serialization() == this.inner.origin && follow(next)) else {
                return Ok(Page::not_found(url));
            };
            let second = this.get(next.as_str(), asker, request).await?;
            Ok(if (300..400).contains(&second.status) { Page::not_found(url) } else { Page::read(second, next.into()) })
        }
        .boxed_local()
    }
}

#[cfg(test)]
#[path = "upstream_test.rs"]
mod tests;
