//! A load for a server of this machine, to time it: so many connections, each asking the
//! same thing again as soon as it is answered, for so many seconds.
//!
//!     cargo run --release --example http_load -- 127.0.0.1:3900 "/api/perfumes/9828?limit=5" 64 10 "X-API-Key: ..."
//!
//! Prints how many requests were answered per second, how long an answer took (the
//! median and the slowest of a hundred), and how many answers were not 200. Each
//! connection is a thread of its own with plain blocking sockets: nothing of the service
//! is used here, so the load is the same whichever server it is sent to.

use std::io::{Read, Write};
use std::net::TcpStream;
use std::time::{Duration, Instant};

/// What one connection saw: how long each answer took (microseconds), and how many were not 200.
fn connection(address: &str, request: &[u8], until: Instant) -> std::io::Result<(Vec<u32>, u64)> {
    let mut stream = TcpStream::connect(address)?;
    stream.set_nodelay(true)?;
    stream.set_read_timeout(Some(Duration::from_secs(10)))?;
    let mut took = Vec::with_capacity(1 << 16);
    let mut refused = 0;
    let mut unread: Vec<u8> = Vec::with_capacity(16 * 1024);
    let mut chunk = [0u8; 16 * 1024];
    while Instant::now() < until {
        let asked = Instant::now();
        stream.write_all(request)?;
        // The head, and then as much as it says the body has
        let head = loop {
            if let Some(end) = unread.windows(4).position(|window| window == b"\r\n\r\n") {
                break end + 4;
            }
            match stream.read(&mut chunk)? {
                0 => return Err(std::io::ErrorKind::UnexpectedEof.into()),
                length => unread.extend_from_slice(&chunk[..length]),
            }
        };
        let told = String::from_utf8_lossy(&unread[..head]).to_ascii_lowercase();
        let length: usize = told.lines().find_map(|line| line.strip_prefix("content-length:")).and_then(|value| value.trim().parse().ok()).unwrap_or(0);
        if !told.starts_with("http/1.1 200") {
            refused += 1;
        }
        while unread.len() < head + length {
            match stream.read(&mut chunk)? {
                0 => return Err(std::io::ErrorKind::UnexpectedEof.into()),
                read => unread.extend_from_slice(&chunk[..read]),
            }
        }
        unread.drain(..head + length);
        took.push(u32::try_from(asked.elapsed().as_micros()).unwrap_or(u32::MAX));
    }
    Ok((took, refused))
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (Some(address), Some(path)) = (args.first(), args.get(1)) else {
        return eprintln!("usage: http_load <host:port> <path> [connections] [seconds] [header]...");
    };
    let connections: usize = args.get(2).and_then(|n| n.parse().ok()).unwrap_or(64);
    let seconds: u64 = args.get(3).and_then(|n| n.parse().ok()).unwrap_or(10);
    let headers: String = args.iter().skip(4).map(|header| format!("{header}\r\n")).collect();
    let request = format!("GET {path} HTTP/1.1\r\nHost: localhost\r\n{headers}\r\n").into_bytes();
    let started = Instant::now();
    let until = started + Duration::from_secs(seconds);
    let threads: Vec<_> = (0..connections)
        .map(|_| {
            let (address, request) = (address.clone(), request.clone());
            std::thread::spawn(move || connection(&address, &request, until))
        })
        .collect();
    let mut took = Vec::new();
    let (mut refused, mut broken) = (0, 0);
    for thread in threads {
        match thread.join() {
            Ok(Ok((times, not_ok))) => {
                took.extend(times);
                refused += not_ok;
            }
            _ => broken += 1,
        }
    }
    let elapsed = started.elapsed().as_secs_f64();
    took.sort_unstable();
    let at = |part: f64| took.get(((took.len() as f64 * part) as usize).min(took.len().saturating_sub(1))).copied().unwrap_or(0);
    println!(
        "{:.0} requests/s ({} in {elapsed:.1} s over {connections} connections); median {} us, 99th of a hundred {} us; {refused} not 200, {broken} connections broken",
        took.len() as f64 / elapsed,
        took.len(),
        at(0.5),
        at(0.99),
    );
}
