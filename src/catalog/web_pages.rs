//! Reading shops' pages for the web price search: only public hosts, each redirect checked,
//! robots.txt obeyed for the name the reader gives, one request per host at a time with a
//! gap between them, and a day's rest for a host that refuses (webPages.ts).

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::future::Future;
use std::net::IpAddr;
use std::rc::Rc;
use std::sync::LazyLock;

use encoding_rs::Encoding;
use futures::FutureExt;
use futures::future::LocalBoxFuture;
use regex::Regex;
use serde::{Deserialize, Serialize};

use crate::catalog::catalog::raw_db;
use crate::catalog::upstream::{Pace, PageResponse, transport};
use crate::catalog::web_discovery::{address, hostname, joined};
use crate::errors::{Error, Result};
use crate::rt::Promise;
use crate::{clock, js, net, rt};

/// What reading a page gave: the page; that the shop says it is gone (404, 410), which is
/// the shop's own answer; or nothing that can be read (a wall, a refusal, robots, a
/// time-out, another error).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PageReading {
    Answered { address: String, html: String },
    Gone { address: String },
    Unread { address: String },
}

impl PageReading {
    /// The address read: where redirects led, or the one asked for when nothing was read.
    pub fn address(&self) -> &str {
        match self {
            Self::Answered { address, .. } | Self::Gone { address } | Self::Unread { address } => address,
        }
    }
}

/// The name this reader gives shops, and the one their robots.txt is read for. It says what
/// it is and no more: no contact address, which would name the service's owner to every shop.
pub const PAGE_AGENT: &str = "PriceCheck/1.0";
const ROBOTS_TOKEN: &str = "PriceCheck";
const MAX_PAGE_BYTES: usize = 6 * 1024 * 1024;
const DAY_MS: i64 = 86_400_000;
const GAP_MS: f64 = 2000.0;

type Lookup = Rc<dyn Fn(String) -> LocalBoxFuture<'static, Result<Vec<IpAddr>>>>;
type Get = Rc<dyn Fn(String, f64) -> LocalBoxFuture<'static, Result<PageResponse>>>;
type ReadPages = Rc<dyn Fn(Vec<String>) -> LocalBoxFuture<'static, Result<Vec<PageReading>>>>;

thread_local! {
    static LOOKUP: RefCell<Option<Lookup>> = const { RefCell::new(None) };
    static GET: RefCell<Option<Get>> = const { RefCell::new(None) };
    static READ_PAGES: RefCell<Option<ReadPages>> = const { RefCell::new(None) };
    /// The line of each host's requests
    static HOSTS: RefCell<HashMap<String, Rc<HostTurn>>> = RefCell::new(HashMap::new());
    /// The robots files being read now, by their key in the database
    static ROBOT_LOADS: RefCell<HashMap<String, Promise<Result<Rc<HeldRobots>>>>> = RefCell::new(HashMap::new());
}

// ---------- only public hosts ----------

/// From now on, on this thread, `answer` names a host's addresses in the resolver's place
/// (`network.lookup`). For tests.
pub fn lookup_stand_in<F, Fut>(answer: F)
where
    F: Fn(String) -> Fut + 'static,
    Fut: Future<Output = Result<Vec<IpAddr>>> + 'static,
{
    LOOKUP.set(Some(Rc::new(move |host| answer(host).boxed_local())));
}

/// Back to the resolver.
pub fn no_lookup_stand_in() {
    LOOKUP.set(None);
}

/// The addresses of a host, as the resolver names them (`network.lookup`).
async fn lookup(host: &str) -> Result<Vec<IpAddr>> {
    if let Some(answer) = LOOKUP.with_borrow(Clone::clone) {
        return answer(host.to_owned()).await;
    }
    if cfg!(test) {
        return Err(net::refused(&format!("the addresses of {host}")));
    }
    Ok(tokio::net::lookup_host((host, 0)).await?.map(|address| address.ip()).collect())
}

/// Which of a host's addresses a connection asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wanted {
    /// All of them, in the resolver's order
    All,
    /// The first, of whatever family
    First,
    /// The first of IPv4
    FirstV4,
    /// The first of IPv6
    FirstV6,
}

/// The addresses of a host a shop's page may be read at: none unless every one of them is
/// on the public internet. A name that also resolves into this machine or its network is
/// refused whole, whichever address would be connected to.
pub async fn public_lookup(host: &str, wanted: Wanted) -> Result<Vec<IpAddr>> {
    let addresses = lookup(host).await?;
    if addresses.is_empty() || !addresses.iter().all(|address| net::is_public(*address)) {
        return Err(Error::new("host is not public"));
    }
    let chosen = match wanted {
        Wanted::All => return Ok(addresses),
        Wanted::First => addresses.first(),
        Wanted::FirstV4 => addresses.iter().find(|address| address.is_ipv4()),
        Wanted::FirstV6 => addresses.iter().find(|address| address.is_ipv6()),
    };
    chosen.map(|address| vec![*address]).ok_or_else(|| Error::new("no address for family"))
}

// ---------- asking for a page ----------

/// The character set of a name (`new TextDecoder(label)`), or None for a name that is no
/// character set's.
fn encoding(label: &[u8]) -> Option<&'static Encoding> {
    // Node's `TextDecoder` has the encodings of the standard but two, "x-user-defined" and
    // ISO-8859-16: a page in either was not read, and is not read
    Encoding::for_label_no_replacement(label).filter(|encoding| *encoding != encoding_rs::X_USER_DEFINED && *encoding != encoding_rs::ISO_8859_16)
}

/// The character set a page says it is in: the one its `Content-Type` names, else the one
/// a `<meta>` among its first 4096 bytes names, else UTF-8. `Err` for a name that is no
/// character set's (the TypeScript's `TextDecoder` threw, and the page was not read).
fn charset(content_type: Option<&str>, bytes: &[u8]) -> Result<&'static Encoding> {
    // Of bytes, each read as the Latin-1 character of its number, as the TypeScript read the
    // header and the page's start: white space is what JavaScript's `\s` is among those
    const WS: &str = r"\t\n\x0B\x0C\r \xA0";
    static IN_HEADER: LazyLock<regex::bytes::Regex> =
        LazyLock::new(|| regex::bytes::Regex::new(&format!(r#"(?i-u)charset[{WS}]*=[{WS}]*["']?([^{WS};"']+)"#)).expect("the pattern is valid"));
    static IN_META: LazyLock<regex::bytes::Regex> =
        LazyLock::new(|| regex::bytes::Regex::new(&format!(r#"(?i-u)<meta\b[^>]*charset[{WS}]*=[{WS}]*["']?([^{WS};"'/>]+)"#)).expect("the pattern is valid"));
    let named = |label: &[u8]| encoding(label).ok_or_else(|| Error::new(format!("The \"{}\" encoding is not supported", String::from_utf8_lossy(label))));
    if let Some(label) = content_type.and_then(|header| IN_HEADER.captures(header.as_bytes())).and_then(|found| found.get(1)) {
        return named(label.as_bytes());
    }
    match IN_META.captures(&bytes[..bytes.len().min(4096)]).and_then(|found| found.get(1)) {
        Some(label) => named(label.as_bytes()),
        None => Ok(encoding_rs::UTF_8),
    }
}

/// A page's bytes as text, in the character set it says it is in ([`charset`]); what is no
/// character there is U+FFFD, and a byte order mark of that character set is left out.
fn decoded(content_type: Option<&str>, bytes: &[u8]) -> Result<String> {
    Ok(charset(content_type, bytes)?.decode_with_bom_removal(bytes).0.into_owned())
}

/// A header of an answer as the TypeScript's client gave it: all its values, one after the other.
fn header(answer: &net::Response, name: &str) -> Option<String> {
    let mut values = answer.headers.iter().filter(|(existing, _)| existing.eq_ignore_ascii_case(name)).map(|(_, value)| value.as_str());
    let first = values.next()?.to_owned();
    Some(values.fold(first, |all, value| all + ", " + value))
}

/// Ask a shop for a page, over the network: under the reader's own name, a redirect handed
/// back as the answer, at most six megabytes, within `seconds`, and only at a host on the
/// public internet (the connection resolves the name, and refuses it unless all its
/// addresses are public: `net`'s rule, which is [`public_lookup`]'s).
pub async fn fetch_page(url: &str, seconds: f64) -> Result<PageResponse> {
    // Where a test answers in the resolver's place, its answer is judged here: over the
    // network the connection itself resolves once, checks, and connects to what it checked
    let host = hostname(url);
    if LOOKUP.with_borrow(Option::is_some) && host.trim_matches(['[', ']']).parse::<IpAddr>().is_err() {
        public_lookup(&host, Wanted::All).await?;
    }
    let request = net::Request::get(url)
        .no_redirects()
        .public_only()
        .timeout_ms(js::round(seconds * 1000.0).max(0.0) as u64)
        .max_bytes(MAX_PAGE_BYTES)
        .header("User-Agent", PAGE_AGENT)
        .header("Accept", "text/html,application/xhtml+xml")
        .header("Accept-Language", "en-US,en;q=0.9,de;q=0.8");
    let answer = net::send(request).await.map_err(|err| if err.message() == "answer too large" { Error::new("page too large") } else { err })?;
    if answer.body.len() > MAX_PAGE_BYTES {
        return Err(Error::new("page too large"));
    }
    let body = decoded(header(&answer, "content-type").as_deref(), &answer.body)?;
    // Where a redirect points, each byte read as the Latin-1 character of its number, as
    // the TypeScript's client read headers: an address written in UTF-8 led it elsewhere
    // than it does a browser, and leads there still
    let redirect = header(&answer, "location").map_or_else(String::new, |location| location.bytes().map(char::from).collect());
    Ok(PageResponse { status: answer.status, body, redirect })
}

/// From now on, on this thread, `answer` is asked for every shop's page in the network's
/// place (`shopClient.get`): the address and the seconds allowed. For tests.
pub fn get_stand_in<F, Fut>(answer: F)
where
    F: Fn(String, f64) -> Fut + 'static,
    Fut: Future<Output = Result<PageResponse>> + 'static,
{
    GET.set(Some(Rc::new(move |url, seconds| answer(url, seconds).boxed_local())));
}

/// Back to the network.
pub fn no_get_stand_in() {
    GET.set(None);
}

/// How a shop's page is asked for (`shopClient.get`).
async fn get(url: &str, seconds: f64) -> Result<PageResponse> {
    match GET.with_borrow(Clone::clone) {
        Some(answer) => answer(url.to_owned(), seconds).await,
        None => fetch_page(url, seconds).await,
    }
}

// ---------- one request per host at a time ----------

/// A host's line: its requests are made one after the other, with a gap between them.
struct HostTurn {
    /// Over when the request made last is: the next one waits for it
    tail: RefCell<Promise<()>>,
    /// When the last request ended, in milliseconds
    ended: Cell<i64>,
    /// The milliseconds left between two requests: two seconds, or what the host's robots.txt asks for when that is more
    gap: Cell<f64>,
}

/// The request made last is over, however it ended.
struct Ended(Rc<HostTurn>);

impl Drop for Ended {
    fn drop(&mut self) {
        self.0.ended.set(clock::now_ms());
    }
}

/// The wall some shops put before their pages, answered with status 200: no page of theirs.
fn interstitial(body: &str) -> bool {
    static FRAME: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"(?i-u:<iframe)(?-u:\b)[^>]*(?i-u:src)=["'][^"']*/(?i-u:interstitial)/(?i-u:ic)\.(?i-u:html)["']"#).expect("the pattern is valid")
    });
    body.contains("/_sec/verify?provider=interstitial") && FRAME.is_match(body)
}

/// Ask for a page in its host's turn, by `deadline` (milliseconds). The place in the host's
/// line is taken when this is called; the request goes on whether or not anyone waits for it.
fn request(url: &str, deadline: i64) -> Promise<Result<PageResponse>> {
    let host = hostname(url);
    let turn = HOSTS.with_borrow_mut(|hosts| {
        hosts
            .entry(host.clone())
            .or_insert_with(|| Rc::new(HostTurn { tail: RefCell::new(Promise::resolved(())), ended: Cell::new(0), gap: Cell::new(GAP_MS) }))
            .clone()
    });
    let before = turn.tail.borrow().clone();
    let (url, line) = (url.to_owned(), turn.clone());
    let run = Promise::new(async move {
        before.await;
        let pace = Pace::new(format!("web-page:{host}"), Vec::new());
        if pace.paused()? {
            return Err(Error::new("host resting"));
        }
        let wait = if transport::no_gap() { 0.0 } else { line.ended.get() as f64 + line.gap.get() - clock::now_ms() as f64 };
        if wait > 0.0 {
            if clock::now_ms() as f64 + wait >= deadline as f64 {
                return Err(Error::new("page time limit"));
            }
            // A timer of Node's ends at the first whole millisecond that is not too early
            rt::sleep(wait.ceil() as u64).await;
        }
        let _ended = Ended(line);
        let seconds = (deadline - clock::now_ms()).div_euclid(1000).min(15);
        if seconds <= 0 {
            return Err(Error::new("page time limit"));
        }
        let answer = get(&url, seconds as f64).await?;
        if answer.status == 403 || answer.status == 429 || (answer.status == 200 && interstitial(&answer.body)) {
            pace.rest("refusal", DAY_MS, DAY_MS)?;
            return Err(Error::new("host refused"));
        }
        Ok(answer)
    });
    let over = run.clone();
    *turn.tail.borrow_mut() = Promise::new(async move {
        drop(over.await);
    });
    run
}

// ---------- robots.txt ----------

/// What a robots.txt says to one reader: the rules of the group that names it, or of the
/// group for everyone when none does. Decided as the package robots-parser 3.0.1 decides,
/// which the TypeScript asked (tests/golden/web_pages/robots.json asks the package).
#[derive(Debug, Default, PartialEq)]
struct RobotRules {
    /// The group of the reader's own name, when the file has one
    own: Option<Group>,
    /// The group of "*"
    any: Option<Group>,
}

/// The rules of one group of a robots.txt.
#[derive(Debug, Default, PartialEq)]
struct Group {
    /// Each path pattern with whether it allows; in the file's order
    rules: Vec<(String, bool)>,
    crawl_delay: Option<f64>,
}

/// A reader's name as robots files are compared by it: lower case, without a version
/// ("PriceCheck/1.0" is "pricecheck").
fn agent(name: &str) -> String {
    let lower = name.to_lowercase();
    js::trim(lower.split('/').next().unwrap_or("")).to_owned()
}

/// `%2a` as `%2A`: every escape with its digits in capitals.
fn escapes_in_capitals(path: &str) -> String {
    let bytes = path.as_bytes();
    let mut out = String::with_capacity(path.len());
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at] == b'%' && bytes.get(at + 1).is_some_and(u8::is_ascii_hexdigit) && bytes.get(at + 2).is_some_and(u8::is_ascii_hexdigit) {
            out.push('%');
            out.push(char::from(bytes[at + 1].to_ascii_uppercase()));
            out.push(char::from(bytes[at + 2].to_ascii_uppercase()));
            at += 3;
        } else {
            // Up to the next "%": whole characters
            let next = bytes[at + 1..].iter().position(|byte| *byte == b'%').map_or(bytes.len(), |found| at + 1 + found);
            out.push_str(&path[at..next]);
            at = next;
        }
    }
    out
}

/// A rule's pattern as it is compared: what an address cannot hold written as escapes
/// (`encodeURI`, with every "%" left as it stands), the escapes in capitals.
fn pattern(written: &str) -> String {
    let mut out = String::with_capacity(written.len());
    let mut utf8 = [0; 4];
    for c in written.chars() {
        if c.is_ascii_alphanumeric() || ";,/?:@&=+$-_.!~*'()#%".contains(c) {
            out.push(c);
        } else {
            for byte in c.encode_utf8(&mut utf8).bytes() {
                out.push_str(&format!("%{byte:02X}"));
            }
        }
    }
    escapes_in_capitals(&out)
}

/// Whether a pattern matches a path from its start: "*" is any run of characters, "$" at
/// the end is the path's end (the algorithm of Google's robots.txt reader, as the package has it).
fn matches(pattern: &[u8], path: &[u8], lengths: &mut Vec<usize>) -> bool {
    // The lengths of the path that match the pattern so far, the shortest first
    lengths.clear();
    lengths.push(0);
    for (at, &c) in pattern.iter().enumerate() {
        if c == b'$' && at + 1 == pattern.len() {
            return lengths.last() == Some(&path.len());
        }
        if c == b'*' {
            let shortest = lengths[0];
            lengths.clear();
            lengths.extend(shortest..=path.len());
        } else {
            let mut kept = 0;
            for i in 0..lengths.len() {
                let length = lengths[i];
                if path.get(length) == Some(&c) {
                    lengths[kept] = length + 1;
                    kept += 1;
                }
            }
            if kept == 0 {
                return false;
            }
            lengths.truncate(kept);
        }
    }
    true
}

impl RobotRules {
    /// Read a robots.txt for the reader named `token`: only its own group and the group of
    /// everyone are kept.
    fn parse(text: &str, token: &str) -> Self {
        let own_name = agent(token);
        let mut rules = Self::default();
        // Whether the group being read names this reader, and everyone
        let (mut own, mut any) = (false, false);
        let mut after_agents = true;
        for line in text.split(['\r', '\n']) {
            // Without a comment; a name, ":" and a value
            let line = line.split('#').next().unwrap_or("");
            let Some((key, value)) = line.split_once(':') else { continue };
            let (key, value) = (js::trim(key), js::trim(value));
            if key.is_empty() {
                continue;
            }
            let is = |name: &str| key.eq_ignore_ascii_case(name);
            if is("user-agent") {
                if after_agents {
                    (own, any) = (false, false);
                }
                if !value.is_empty() {
                    let named = agent(value);
                    own |= named == own_name;
                    any |= named == "*";
                }
            } else if is("disallow") || is("allow") || is("crawl-delay") {
                for (named, group) in [(own, &mut rules.own), (any, &mut rules.any)] {
                    if !named {
                        continue;
                    }
                    // A group that is named has rules, if none: it is the reader's, not everyone's
                    let group = group.get_or_insert_default();
                    if is("crawl-delay") {
                        // No value is 0, as JavaScript's `Number(null)` is
                        let delay = js::to_number(value);
                        if !delay.is_nan() {
                            group.crawl_delay = Some(delay);
                        }
                    } else if !value.is_empty() {
                        group.rules.push((pattern(value), is("allow")));
                    }
                }
            }
            after_agents = !is("user-agent");
        }
        rules
    }

    /// The group that speaks to the reader: its own, else everyone's.
    fn group(&self) -> Option<&Group> {
        self.own.as_ref().or(self.any.as_ref())
    }

    /// The seconds the file asks the reader to leave between two requests.
    fn crawl_delay(&self) -> Option<f64> {
        self.group().and_then(|group| group.crawl_delay)
    }

    /// Whether the reader may read the page at `url`, an address as [`address`] writes it:
    /// the longest pattern that matches its path decides, an allowing one of two as long.
    fn allowed(&self, url: &str) -> bool {
        let Some(group) = self.group() else { return true };
        // The path with what is asked (all after the host), without a "?" nothing follows
        let from = url.find("://").map_or(0, |scheme| scheme + 3);
        let path = url[from..].find('/').map_or("/", |start| &url[from + start..]);
        let path = match path.split_once('?') {
            Some((path, "")) => path,
            _ => path,
        };
        let path = escapes_in_capitals(path);
        let mut lengths = Vec::new();
        let mut decides: Option<&(String, bool)> = None;
        for rule in &group.rules {
            if !matches(rule.0.as_bytes(), path.as_bytes(), &mut lengths) {
                continue;
            }
            if decides.is_none_or(|found| rule.0.len() > found.0.len() || (rule.0.len() == found.0.len() && rule.1 && !found.1)) {
                decides = Some(rule);
            }
        }
        decides.is_none_or(|rule| rule.1)
    }
}

/// A host's robots.txt as it is remembered for a day (`upstream_state`, "web-robots:<host>"):
/// when it was read, and its text; no text when it could not be had, which refuses the host.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct HeldRobots {
    at: i64,
    text: Option<String>,
}

/// Read a host's robots.txt, following its redirects, and remember it. `first` is the
/// request for it, already in the host's line.
async fn load_robots(key: String, mut at: String, first: Promise<Result<PageResponse>>, deadline: i64) -> Result<Rc<HeldRobots>> {
    let mut text = None;
    let mut asked = Some(first);
    for hop in 0..=3 {
        let answer = match asked.take() {
            Some(first) => first.await?,
            None => request(&at, deadline).await?,
        };
        if (300..400).contains(&answer.status) {
            let next = joined(&at, &answer.redirect).ok_or_else(|| Error::new("Invalid URL"))?;
            match address(&next) {
                Some(next) if hop < 3 => at = next,
                _ => break,
            }
            continue;
        }
        text = match answer.status {
            200 => Some(answer.body),
            404 | 410 => Some(String::new()),
            _ => None,
        };
        break;
    }
    let saved = HeldRobots { at: clock::now_ms(), text };
    raw_db().run("INSERT OR REPLACE INTO upstream_state (key, value) VALUES (?, ?)", (key, js::json(&saved)))?;
    Ok(Rc::new(saved))
}

/// What a robots.txt says to this reader ([`PAGE_AGENT`]) of the page at `url`, an address
/// as [`read_pages`] writes it: whether the page may be read, and the seconds the file asks
/// to be left between two requests. The decision made of every page read, from the file's
/// text alone (benches/web.rs times it).
pub fn robots_decision(text: &str, url: &str) -> (bool, Option<f64>) {
    let rules = RobotRules::parse(text, ROBOTS_TOKEN);
    (rules.allowed(url), rules.crawl_delay())
}

/// Whether the host's robots.txt lets the reader read the page at `url`: read at most once
/// a day; a file that cannot be had lets nothing be read. Sets the gap the file asks for.
async fn robots(url: &str, deadline: i64) -> Result<bool> {
    let host = hostname(url);
    let origin = format!("https://{host}");
    let key = format!("web-robots:{host}");
    let row: Option<String> = raw_db().get("SELECT value FROM upstream_state WHERE key = ?", [&key], |row| row.get(0))?;
    let mut held: Option<Rc<HeldRobots>> = row.map(|value| serde_json::from_str::<HeldRobots>(&value).map(Rc::new)).transpose()?;
    let loading = ROBOT_LOADS.with_borrow(|loads| loads.get(&key).cloned());
    if let Some(loading) = loading {
        held = Some(loading.await?);
    } else if held.as_ref().is_none_or(|held| clock::now_ms() - held.at >= DAY_MS) {
        let at = format!("{origin}/robots.txt");
        // Its place in the host's line is taken now
        let first = request(&at, deadline);
        let (loads, loaded) = (key.clone(), key.clone());
        let pending = Promise::new(async move {
            let saved = load_robots(loaded, at, first, deadline).await;
            ROBOT_LOADS.with_borrow_mut(|loading| loading.remove(&loads));
            saved
        });
        ROBOT_LOADS.with_borrow_mut(|loading| loading.insert(key, pending.clone()));
        held = Some(pending.await?);
    }
    let Some(text) = held.as_ref().and_then(|held| held.text.as_deref()) else { return Ok(false) };
    let (allowed, delay) = robots_decision(text, url);
    if let Some(turn) = HOSTS.with_borrow(|hosts| hosts.get(&host).cloned()) {
        turn.gap.set(js::max(GAP_MS, delay.unwrap_or(0.0) * 1000.0));
    }
    Ok(allowed)
}

// ---------- reading pages ----------

/// Read one page, within fifteen seconds: its redirects followed (three at most), each
/// address checked and asked of its host's robots.txt.
async fn read_page(start: &str) -> Result<PageReading> {
    let deadline = clock::now_ms() + 15_000;
    let unread = || PageReading::Unread { address: start.to_owned() };
    let read = async {
        let mut at = address(start);
        for _hop in 0..=3 {
            let Some(here) = at.take() else { break };
            if !robots(&here, deadline).await? {
                break;
            }
            let answer = request(&here, deadline).await?;
            if (300..400).contains(&answer.status) {
                let next = joined(&here, &answer.redirect).ok_or_else(|| Error::new("Invalid URL"))?;
                at = address(&next);
                continue;
            }
            return Ok(Some(match answer.status {
                200 => PageReading::Answered { address: here, html: answer.body },
                404 | 410 => PageReading::Gone { address: here },
                _ => PageReading::Unread { address: here },
            }));
        }
        Ok::<_, Error>(None)
    };
    match read.await {
        Ok(reading) => Ok(reading.unwrap_or_else(unread)),
        Err(err) if err.is_database_busy() => Err(err),
        Err(_) => Ok(unread()),
    }
}

/// From now on, on this thread, `answer` reads pages in [`read_pages`]' place. For tests.
pub fn read_pages_stand_in<F, Fut>(answer: F)
where
    F: Fn(Vec<String>) -> Fut + 'static,
    Fut: Future<Output = Result<Vec<PageReading>>> + 'static,
{
    READ_PAGES.set(Some(Rc::new(move |addresses| answer(addresses).boxed_local())));
}

/// Back to reading the pages.
pub fn no_read_pages_stand_in() {
    READ_PAGES.set(None);
}

/// Read the pages at `addresses`, three at a time: a reading for each, in their order.
/// Fails only when the database cannot be read or written now.
pub fn read_pages(addresses: &[String]) -> LocalBoxFuture<'static, Result<Vec<PageReading>>> {
    if let Some(answer) = READ_PAGES.with_borrow(Clone::clone) {
        return answer(addresses.to_vec());
    }
    let addresses: Rc<[String]> = addresses.into();
    let next = Rc::new(Cell::new(0));
    let results: Rc<RefCell<Vec<Option<PageReading>>>> = Rc::new(RefCell::new(vec![None; addresses.len()]));
    // Each reader goes on to its end whether or not the others fail: a page begun is read
    let readers: Vec<Promise<Result<()>>> = (0..addresses.len().min(3))
        .map(|_| {
            let (addresses, next, results) = (addresses.clone(), next.clone(), results.clone());
            Promise::new(async move {
                while next.get() < addresses.len() {
                    let i = next.replace(next.get() + 1);
                    let reading = read_page(&addresses[i]).await?;
                    results.borrow_mut()[i] = Some(reading);
                    // Readers that can go on at this same moment do so before this one takes
                    // its next page (in the TypeScript, ending a page took turns of the queue)
                    tokio::task::yield_now().await;
                }
                Ok(())
            })
        })
        .collect();
    async move {
        futures::future::try_join_all(readers).await?;
        let read = results.take();
        Ok(read
            .into_iter()
            .zip(addresses.iter())
            .map(|(reading, address)| reading.unwrap_or_else(|| PageReading::Unread { address: address.clone() }))
            .collect())
    }
    .boxed_local()
}

#[cfg(test)]
#[path = "web_pages_test.rs"]
mod tests;
