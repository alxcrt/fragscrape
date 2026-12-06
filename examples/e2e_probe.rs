//! Whether this crate's two ways out reach the end-to-end harness's stand-in for the sources
//! (tools/e2e): curl, which reads pages, and the HTTP client, which downloads photos. Both
//! have to follow the proxy variables of the environment and trust the run's certificate
//! authority (CURL_CA_BUNDLE, SSL_CERT_FILE) without being told anything else.
//!
//!     cargo run --example e2e_probe -- page https://www.parfumo.com/Release_Years
//!     cargo run --example e2e_probe -- page https://www.parfumo.com/Release_Years http://127.0.0.1:PORT
//!     cargo run --example e2e_probe -- file https://media.parfumo.com/perfumes/...
//!     cargo run --example e2e_probe -- public-file https://media.parfumo.com/perfumes/...
//!
//! `page` asks with curl as the sources are asked (the second address is a proxy "in another
//! country", as OFFERS_EU_PROXY names one), `file` with the HTTP client, `public-file` with
//! the HTTP client told to reach public addresses alone (the proxy of the harness is on the
//! loopback interface, and a client that refused it could not be run there). Each prints one
//! line: `ok <status> <bytes>` or `failed <why>`. tools/e2e/verify-stub.cjs runs it
//! against the stand-in when given `--rust-probe <the built example>`.

use fragscrape::catalog::upstream::{PageRequest, transport};
use fragscrape::net;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (Some(way), Some(url)) = (args.first(), args.get(1)) else {
        eprintln!("usage: e2e_probe page <url> [proxy] | file <url> | public-file <url>");
        std::process::exit(2);
    };
    let said = fragscrape::rt::run(async {
        match way.as_str() {
            "page" => {
                let request = match args.get(2) {
                    Some(proxy) => PageRequest::new().proxy(proxy.clone()),
                    None => PageRequest::new(),
                };
                match transport::get(url, request).await {
                    Ok(page) => format!("ok {} {}", page.status, page.body.len()),
                    Err(err) => format!("failed {}", err.message()),
                }
            }
            "file" | "public-file" => {
                let request = net::Request::get(url.clone());
                match net::send(if way == "public-file" { request.public_only() } else { request }).await {
                    Ok(answer) => format!("ok {} {}", answer.status, answer.body.len()),
                    Err(err) => format!("failed {}", err.message()),
                }
            }
            other => format!("failed unknown way \"{other}\""),
        }
    });
    println!("{said}");
}
