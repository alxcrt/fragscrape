//! The load of the end-to-end harness (tools/e2e/measure.cjs): so many connections, each
//! sending the requests of a fixed list one after another for so many seconds, and how long
//! every answer took once the warm-up is over.
//!
//!     rustc --edition 2024 -C opt-level=3 examples/e2e_load.rs -o tools/e2e/out/e2e_load
//!     e2e_load <host:port> <requests file> <connections> <seconds> <warm-up seconds> [header]...
//!
//! (or `cargo run --release --example e2e_load -- ...`; it uses the standard library alone.)
//!
//! The requests file has one request per line, its parts separated by tabs:
//!
//!     GET <tab> /api/perfumes/12
//!     POST <tab> /api/match <tab> {"texts":["..."]}
//!     GET <tab> /images/7.webp?w=96&bg=00000a <tab> <tab> CF-Connecting-IP: 10.0.0.7
//!
//! (a body is sent as JSON; the fourth part is a header for this request alone). Connection
//! number n starts at the n-th share of the list and goes round it, so the same list, the same
//! number of connections and the same time ask the same things of whichever service listens.
//!
//! What is measured is a fixed stretch of time: the answers that arrive between the end of the
//! warm-up and the end of the run. A request still unanswered at the end is not waited for (an
//! endpoint that takes seconds under many connections would otherwise set the run's length);
//! it is counted as unfinished, and the caller gives the service time to get through them.
//!
//! Prints one line of JSON: requests answered in that time, requests per second, the median,
//! 95th and 99th of a hundred and the slowest answer in microseconds, how many answers were
//! not 200 (by status), bytes of bodies read, connections that broke, requests unfinished, and
//! the requests asked in all (answered at any time, the warm-up included, or unfinished).
//! Each connection is a thread with plain blocking sockets: nothing of the service is used.

use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::time::{Duration, Instant};

/// What one connection saw after the warm-up.
#[derive(Default)]
struct Seen {
    /// How long each answer took, in microseconds
    took: Vec<u32>,
    /// Answers that were not 200, by status
    other: BTreeMap<u16, u64>,
    bytes: u64,
    /// Times the connection had to be opened again
    broken: u64,
    /// A request was on its way when the time was up
    unfinished: u64,
    /// Requests the service was given in all: answered (the warm-up included) or unfinished
    asked: u64,
}

struct Reader {
    stream: TcpStream,
    unread: Vec<u8>,
    /// Nothing is waited for beyond this moment
    until: Instant,
}

impl Reader {
    fn open(address: &str, until: Instant) -> std::io::Result<Reader> {
        let stream = TcpStream::connect(address)?;
        stream.set_nodelay(true)?;
        // A read gives up every so often to look at the clock
        stream.set_read_timeout(Some(Duration::from_millis(20)))?;
        stream.set_write_timeout(Some(Duration::from_secs(10)))?;
        Ok(Reader { stream, unread: Vec::with_capacity(64 * 1024), until })
    }

    /// Read some more of the answer; `TimedOut` when the run's time is up before any comes.
    fn more(&mut self) -> std::io::Result<()> {
        let mut chunk = [0u8; 64 * 1024];
        loop {
            match self.stream.read(&mut chunk) {
                Ok(0) => return Err(std::io::ErrorKind::UnexpectedEof.into()),
                Ok(length) => {
                    self.unread.extend_from_slice(&chunk[..length]);
                    return Ok(());
                }
                Err(err) if matches!(err.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut | std::io::ErrorKind::Interrupted) => {
                    if Instant::now() >= self.until {
                        return Err(std::io::ErrorKind::TimedOut.into());
                    }
                }
                Err(err) => return Err(err),
            }
        }
    }

    /// Where `mark` ends in what is unread from `from` on, reading more until it is there.
    fn until(&mut self, from: usize, mark: &[u8]) -> std::io::Result<usize> {
        loop {
            if let Some(at) = self.unread[from.min(self.unread.len())..].windows(mark.len()).position(|window| window == mark) {
                return Ok(from + at + mark.len());
            }
            self.more()?;
        }
    }

    /// Send one request and read its whole answer: the status, the body's length, and whether the server keeps the connection.
    fn ask(&mut self, request: &[u8], head_only: bool) -> std::io::Result<(u16, u64, bool)> {
        self.stream.write_all(request)?;
        let head = self.until(0, b"\r\n\r\n")?;
        let told = String::from_utf8_lossy(&self.unread[..head]).to_ascii_lowercase();
        let status: u16 = told.split(' ').nth(1).and_then(|code| code.parse().ok()).unwrap_or(0);
        let field = |name: &str| told.lines().find_map(|line| line.strip_prefix(name)).map(|value| value.trim().to_owned());
        let keeps = field("connection:").as_deref() != Some("close");
        let mut end = head;
        let mut bytes = 0u64;
        if head_only || status == 204 || status == 304 {
            // No body, whatever the head says of its length
        } else if field("transfer-encoding:").is_some_and(|value| value.contains("chunked")) {
            loop {
                let line = self.until(end, b"\r\n")?;
                let size = usize::from_str_radix(String::from_utf8_lossy(&self.unread[end..line - 2]).split(';').next().unwrap_or("").trim(), 16)
                    .map_err(|_| std::io::ErrorKind::InvalidData)?;
                while self.unread.len() < line + size + 2 {
                    self.more()?;
                }
                end = line + size + 2;
                bytes += size as u64;
                if size == 0 {
                    break;
                }
            }
        } else {
            let length: usize = field("content-length:").and_then(|value| value.parse().ok()).unwrap_or(0);
            while self.unread.len() < head + length {
                self.more()?;
            }
            end = head + length;
            bytes = length as u64;
        }
        self.unread.drain(..end);
        Ok((status, bytes, keeps))
    }
}

fn connection(address: &str, requests: &[(Vec<u8>, bool)], first: usize, measured_from: Instant, until: Instant) -> Seen {
    let mut seen = Seen { took: Vec::with_capacity(1 << 16), ..Seen::default() };
    let mut reader: Option<Reader> = None;
    let mut next = first;
    while Instant::now() < until {
        let Some(open) = reader.as_mut() else {
            match Reader::open(address, until) {
                Ok(opened) => reader = Some(opened),
                Err(_) => {
                    seen.broken += 1;
                    std::thread::sleep(Duration::from_millis(20));
                }
            }
            continue;
        };
        let (request, head_only) = &requests[next % requests.len()];
        next += 1;
        let asked = Instant::now();
        match open.ask(request, *head_only) {
            Ok((status, bytes, keeps)) => {
                seen.asked += 1;
                // What counts is when the answer came: within the measured time
                let answered = Instant::now();
                if answered >= measured_from && answered <= until {
                    seen.took.push(u32::try_from(asked.elapsed().as_micros()).unwrap_or(u32::MAX));
                    seen.bytes += bytes;
                    if status != 200 {
                        *seen.other.entry(status).or_default() += 1;
                    }
                }
                if !keeps {
                    reader = None;
                }
            }
            Err(err) => {
                if err.kind() == std::io::ErrorKind::TimedOut && Instant::now() >= until {
                    seen.unfinished += 1;
                    seen.asked += 1;
                } else if Instant::now() >= measured_from {
                    seen.broken += 1;
                }
                reader = None;
            }
        }
    }
    seen
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (Some(address), Some(file)) = (args.first(), args.get(1)) else {
        eprintln!("usage: e2e_load <host:port> <requests file> [connections] [seconds] [warm-up seconds] [header]...");
        std::process::exit(2);
    };
    let connections: usize = args.get(2).and_then(|n| n.parse().ok()).unwrap_or(8);
    let seconds: f64 = args.get(3).and_then(|n| n.parse().ok()).unwrap_or(5.0);
    let warm_up: f64 = args.get(4).and_then(|n| n.parse().ok()).unwrap_or(1.0);
    let headers: String = args.iter().skip(5).map(|header| format!("{header}\r\n")).collect();
    let list = std::fs::read_to_string(file).unwrap_or_else(|err| {
        eprintln!("{file}: {err}");
        std::process::exit(2);
    });
    let requests: Vec<(Vec<u8>, bool)> = list
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| {
            let mut parts = line.split('\t');
            let (method, path) = (parts.next().unwrap_or("GET"), parts.next().unwrap_or("/"));
            let body = parts.next().unwrap_or("");
            let own = parts.next().map(|header| format!("{header}\r\n")).unwrap_or_default();
            let about_body = if body.is_empty() && method == "GET" {
                String::new()
            } else {
                format!("Content-Type: application/json\r\nContent-Length: {}\r\n", body.len())
            };
            (format!("{method} {path} HTTP/1.1\r\nHost: localhost\r\n{headers}{own}{about_body}\r\n{body}").into_bytes(), method == "HEAD")
        })
        .collect();
    if requests.is_empty() {
        eprintln!("{file}: no requests");
        std::process::exit(2);
    }
    let requests = std::sync::Arc::new(requests);
    let started = Instant::now();
    let measured_from = started + Duration::from_secs_f64(warm_up);
    let until = measured_from + Duration::from_secs_f64(seconds);
    let threads: Vec<_> = (0..connections)
        .map(|n| {
            let (address, requests) = (address.clone(), requests.clone());
            let first = n * requests.len() / connections;
            std::thread::spawn(move || connection(&address, &requests, first, measured_from, until))
        })
        .collect();
    let mut took: Vec<u32> = Vec::new();
    let mut other: BTreeMap<u16, u64> = BTreeMap::new();
    let (mut bytes, mut broken, mut unfinished, mut asked) = (0u64, 0u64, 0u64, 0u64);
    for thread in threads {
        match thread.join() {
            Ok(seen) => {
                took.extend(seen.took);
                bytes += seen.bytes;
                broken += seen.broken;
                unfinished += seen.unfinished;
                asked += seen.asked;
                for (status, count) in seen.other {
                    *other.entry(status).or_default() += count;
                }
            }
            Err(_) => broken += 1,
        }
    }
    let measured = seconds;
    took.sort_unstable();
    let of_hundred =
        |share: f64| took.get(((took.len() as f64 * share).ceil() as usize).saturating_sub(1).min(took.len().saturating_sub(1))).copied().unwrap_or(0);
    let mean = if took.is_empty() { 0.0 } else { took.iter().map(|&t| f64::from(t)).sum::<f64>() / took.len() as f64 };
    let not_200: Vec<String> = other.iter().map(|(status, count)| format!("\"{status}\":{count}")).collect();
    println!(
        "{{\"connections\":{connections},\"seconds\":{measured:.3},\"requests\":{},\"per_second\":{:.1},\"p50_us\":{},\"p95_us\":{},\"p99_us\":{},\"max_us\":{},\"mean_us\":{mean:.0},\"not_200\":{{{}}},\"bytes\":{bytes},\"broken\":{broken},\"unfinished\":{unfinished},\"asked\":{asked}}}",
        took.len(),
        took.len() as f64 / measured,
        of_hundred(0.50),
        of_hundred(0.95),
        of_hundred(0.99),
        took.last().copied().unwrap_or(0),
        not_200.join(","),
    );
}
