//! What something from outside can do to the service: a client of the API, the bytes of a
//! page or a photo from another server.
//!
//! Each test states what holds, and its head what the same input did before it held (a
//! review found them; the numbers are from then). Those that measure memory or time are
//! wrong beside other tests, so they are marked `#[ignore]` and run apart, one at a time:
//!
//! ```text
//! cargo test --lib hostile_input_test -- --ignored --nocapture --test-threads=1
//! ```
//!
//! None of them reaches another machine.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use http::HeaderMap;
use http::header::CONTENT_TYPE;

use crate::catalog::markets::Market;
use crate::catalog::prices::{Sold, own_offers, parse_offers};
use crate::catalog::upstream::{self, CurlEnd, CurlStart, Exit, Upstream, UpstreamOptions, Urgency};
use crate::catalog::{catalog, second};
use crate::html::Document;
use crate::scrapers::html_extractor;
use crate::{database, pixels, rt};

const MB: usize = 1024 * 1024;

// ---------- measuring ----------

/// The most memory this process has held at once, in bytes (`VmHWM`).
fn peak() -> usize {
    let status = std::fs::read_to_string("/proc/self/status").expect("Linux tells a process of itself");
    let line = status.lines().find(|line| line.starts_with("VmHWM:")).expect("the peak is told");
    line.split_whitespace().nth(1).and_then(|kb| kb.parse::<usize>().ok()).expect("in kB") * 1024
}

/// How much more memory the process held at its fullest during `work` than before it.
fn held_more<T>(work: impl FnOnce() -> T) -> (T, usize) {
    // "5" sets the peak back to what is held now (proc_pid_clear_refs(5))
    std::fs::write("/proc/self/clear_refs", "5").expect("the peak can be set back");
    let before = peak();
    let done = work();
    (done, peak().saturating_sub(before))
}

fn timed<T>(work: impl FnOnce() -> T) -> (T, Duration) {
    let start = Instant::now();
    let done = work();
    (done, start.elapsed())
}

/// How many times longer `work` takes for twice the input: about 2 for work that grows
/// with its input, 4 for work that grows with its square, 8 with its cube. Printed for
/// each size; the answer is that of the two largest. Each size is timed a few times and
/// its quickest run counted (the machine does other things too), and work that is over in
/// a few milliseconds at its largest is counted as growing with its input: there is
/// nothing to hold up, and too little to measure.
fn growth(what: &str, sizes: [usize; 3], work: impl Fn(usize)) -> f64 {
    let mut took = Vec::new();
    for size in sizes {
        let time = (0..5).map(|_| timed(|| work(size)).1).min().expect("timed five times");
        println!("{what}: {size} took {time:?}");
        took.push(time.as_secs_f64());
    }
    if took[2] < 0.005 { 2.0 } else { took[2] / took[1].max(1e-9) }
}

// ---------- photos: memory ----------

/// A GIF of 35 bytes whose head says it is `side` pixels wide and high, with one frame of
/// one pixel.
fn gif_claiming(side: u16) -> Vec<u8> {
    let mut gif = b"GIF89a".to_vec();
    gif.extend(side.to_le_bytes());
    gif.extend(side.to_le_bytes());
    // Two colours for all frames; then a frame of 1 x 1 at 0, 0 and its one pixel
    gif.extend([0x80, 0, 0, 0, 0, 0, 0xFF, 0xFF, 0xFF]);
    gif.extend([0x2C, 0, 0, 0, 0, 1, 0, 1, 0, 0]);
    gif.extend([0x02, 0x02, 0x4C, 0x01, 0x00, 0x3B]);
    gif
}

/// `pixels::metadata` is the first thing done with a downloaded photo ("from the head of
/// its file"). For a GIF it decoded the whole picture: four bytes for every pixel the head
/// claims, written through, whatever the frames hold: 256 MB for these 35 bytes, 1 GB for
/// the largest size that was let through.
#[test]
#[ignore = "measures memory: run apart (see the head of this file)"]
fn the_size_of_a_gif_is_read_without_room_for_its_pixels() {
    let gif = gif_claiming(8192);
    assert_eq!(gif.len(), 35);
    let ((read, took), more) = held_more(|| timed(|| pixels::metadata(&gif).map(|told| (told.width, told.height))));
    println!("metadata of a {}-byte GIF: {read:?}, {} MB more held, {took:?}", gif.len(), more / MB);
    assert!(more < 16 * MB, "{} MB were held to read the size of a {}-byte file", more / MB, gif.len());
}

/// A PNG of one pixel with an embedded colour profile (an `iCCP` chunk) of `profile_bytes`
/// zeros, which deflate packs about a thousand to one.
fn png_with_profile(profile_bytes: usize) -> Vec<u8> {
    let mut info = png::Info::with_size(1, 1);
    info.color_type = png::ColorType::Grayscale;
    info.bit_depth = png::BitDepth::Eight;
    info.icc_profile = Some(vec![0u8; profile_bytes].into());
    let mut file = Vec::new();
    let mut writer = png::Encoder::with_info(&mut file, info).expect("a PNG's head").write_header().expect("a PNG's head");
    writer.write_image_data(&[0]).expect("one pixel");
    writer.finish().expect("a PNG's end");
    file
}

/// The PNG decoder was opened with no limits, and it inflates an embedded colour profile
/// whole while it reads the file's head: 192 MB were held for this file of about 190 kB,
/// and a download of a few megabytes would have inflated to gigabytes.
#[test]
#[ignore = "measures memory: run apart (see the head of this file)"]
fn a_png_s_colour_profile_is_not_inflated_without_bound() {
    let png = png_with_profile(192 * MB);
    println!("the file is {} bytes", png.len());
    assert!(png.len() < MB, "the file itself is small");
    let ((read, took), more) = held_more(|| timed(|| pixels::metadata(&png).map(|told| (told.width, told.height))));
    println!("metadata of a {}-byte PNG: {read:?}, {} MB more held, {took:?}", png.len(), more / MB);
    assert!(more < 16 * MB, "{} MB were held to read the size of a {}-byte file of one pixel", more / MB, png.len());
}

/// The one bound on a picture's size was a number of pixels (268 million), for every
/// format. A PNG may have 8 bytes to the pixel (16-bit RGBA), so that bound let a decode of
/// 2.1 GB through, and the copy to 8 bits beside it; the file for it is a few megabytes of
/// deflated zeros. Here the bound itself is asked, on a head (no pixel is decoded): the
/// largest picture the service agrees to decode, in bytes of its decoded pixels.
#[test]
fn the_pixels_a_photo_may_claim_fit_in_memory_the_service_has() {
    fn crc(bytes: &[u8]) -> u32 {
        !bytes.iter().fold(!0u32, |crc, &byte| (0..8).fold(crc ^ u32::from(byte), |crc, _| if crc & 1 == 1 { (crc >> 1) ^ 0xEDB8_8320 } else { crc >> 1 }))
    }
    fn chunk(kind: &[u8; 4], data: &[u8]) -> Vec<u8> {
        let named = [&kind[..], data].concat();
        [&u32::try_from(data.len()).expect("short").to_be_bytes()[..], &named, &crc(&named).to_be_bytes()].concat()
    }
    // 16383 x 16383, 16 bits a sample, RGBA; then pixel data that holds nothing: the pixels are never asked for here
    let head = [&0x3FFF_u32.to_be_bytes()[..], &0x3FFF_u32.to_be_bytes(), &[16, 6, 0, 0, 0]].concat();
    let file =
        [&b"\x89PNG\r\n\x1a\n"[..], &chunk(b"IHDR", &head), &chunk(b"IDAT", &[0x78, 0x9C, 0x03, 0x00, 0x00, 0x00, 0x00, 0x01]), &chunk(b"IEND", &[])].concat();
    let told = pixels::metadata(&file).map(|told| (told.width, told.height));
    println!("a head of {} bytes: {told:?}", file.len());
    let decoded_bytes = told.as_ref().map_or(0, |(width, height)| width * height * 8);
    assert!(decoded_bytes <= 512 * MB, "the service takes a picture whose pixels are {} MB decoded", decoded_bytes / MB);
}

// ---------- the API: a form body ----------

/// The body is read before any rate limit or key is looked at (http/app.rs, `before`). A
/// form of `a[x]=1` and then `a[]=1` again and again made `put_in` look for "the first
/// place no field has" from 0 each time, comparing every candidate with every field: the
/// work grew with the cube of the number of pairs (0.35 s for the 1000 pairs of 6 kB).
#[test]
#[ignore = "measures time: run apart (see the head of this file)"]
fn a_form_body_is_read_in_time_that_grows_with_its_size() {
    let body = |pairs: usize| format!("a[x]=1{}", "&a[]=1".repeat(pairs - 1));
    let mut headers = HeaderMap::new();
    headers.insert(CONTENT_TYPE, "application/x-www-form-urlencoded".parse().expect("a header"));
    let read = |pairs: usize| {
        let body = body(pairs);
        assert!(matches!(crate::http::body::parse(&headers, body.as_bytes(), crate::http::body::BODY_LIMIT), Ok(Some(_))), "the form is read");
    };
    let grew = growth("a form of so many pairs", [250, 500, 1000], read);
    let ((), largest) = timed(|| read(1000));
    println!("{} bytes took {largest:?}; twice the pairs took {grew:.1} times as long", body(1000).len());
    assert!(grew < 3.0, "twice the pairs took {grew:.1} times as long to read");
}

// ---------- pages: where curl is sent ----------

/// What curl wrote, as the source's answer is read from it: the page, then the line the
/// `--write-out` argument asks for (its mark, the status, no proxy, no redirect).
fn curl_answers(start: &CurlStart) -> CurlEnd {
    let asked = start.args.iter().position(|arg| arg == "--write-out").and_then(|at| start.args.get(at + 1));
    let mark = asked.and_then(|format| format.trim_start().split(' ').next()).unwrap_or_default();
    CurlEnd { exit: Exit::Code(0), stdout: format!("page\n{mark} 200 000 "), stderr: String::new() }
}

/// What a request for `address` starts curl with, when the source lets it through.
fn curl_started_for(origin: &str, address: &str) -> Vec<CurlStart> {
    rt::run(async {
        let _db = database::initialize_in_memory();
        catalog::init_catalog().expect("the catalog's tables");
        upstream::transport::set_no_gap(true);
        let starts = Rc::new(RefCell::new(Vec::new()));
        let seen = starts.clone();
        upstream::curl_stand_in(move |start| {
            let end = curl_answers(&start);
            seen.borrow_mut().push(start);
            async move { end }
        });
        let source = Upstream::new("hostile", origin, UpstreamOptions::new(vec![(60, 99, 99)], 0, 1000, 1000));
        let answered = source.get(address, Urgency::Waiting, None).await;
        println!("{address} was answered: {:?}", answered.map(|page| page.status));
        upstream::no_curl_stand_in();
        starts.take()
    })
}

/// `Upstream::run` lets a request through when the `url` crate reads its origin as the
/// source's, and then handed curl the text as it came. The two read a backslash
/// differently: to the `url` crate (the URL standard) it is a slash, so the host of
/// `https://source.example\@127.0.0.1:1/x` is source.example; to curl it is part of a
/// user name, and the host is 127.0.0.1. So the check passes an address that curl takes
/// elsewhere. (No address made today has a backslash: second.rs builds them as
/// `{HOST}{stored path}` from paths it checked when it stored them. The guard is what
/// stands between a stored path that is wrong and any host the service can reach.)
#[test]
fn curl_is_given_the_address_that_was_checked() {
    let address = "https://source.example\\@127.0.0.1:1/x";
    let starts = curl_started_for("https://source.example", address);
    for start in &starts {
        let given = start.args.last().expect("the address is curl's last argument");
        println!("curl was given {given}");
        // The address as the check read it: what curl would have to be given
        let checked = url::Url::parse(address).expect("an address");
        assert_eq!(given.as_str(), checked.as_str(), "curl reads {given:?} its own way: the host after the @");
    }
}

/// The same with the system's curl, to see where it goes: the arguments the service would
/// start it with, and a listener on this machine in the place of "another host". Nothing
/// leaves the machine: host.invalid is answered by `--resolve`, added after the service's
/// own arguments.
#[test]
#[ignore = "starts the system's curl: run apart (see the head of this file)"]
fn curl_does_not_go_where_the_check_did_not_look() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("a port on this machine");
    let port = listener.local_addr().expect("its address").port();
    let (connected, was_connected) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        // Whoever connects is hung up on, so curl ends at once
        if let Ok((stream, _)) = listener.accept() {
            drop(stream);
            let _ = connected.send(());
        }
    });
    let address = format!("https://host.invalid\\@127.0.0.1:{port}/x");
    let starts = curl_started_for("https://host.invalid", &address);
    let Some(start) = starts.first() else { return };
    let ran =
        std::process::Command::new(&start.command).args(&start.args).args(["--resolve", "host.invalid:443:127.0.0.1"]).output().expect("curl is installed");
    println!("curl ended {:?}: {}", ran.status.code(), String::from_utf8_lossy(&ran.stderr).trim());
    let reached = was_connected.recv_timeout(Duration::from_millis(500)).is_ok();
    assert!(!reached, "curl connected to 127.0.0.1:{port}, which the origin check never saw");
}

// ---------- pages: time on the service's one thread ----------

/// A page is parsed on the thread that answers every request. html5ever asks, for every
/// tag that opens, whether a `<p>` is open in the "button scope", and walks the open
/// elements for it: the work grows with the square of the nesting (3 s for 40,000 deep).
/// A source page may be 6 MB (`MAX_PAGE_BYTES`): 1.2 million `<div>` deep.
#[test]
#[ignore = "measures time: run apart (see the head of this file)"]
fn a_page_is_parsed_in_time_that_grows_with_its_size() {
    let grew = growth("so many <div> inside each other", [10_000, 20_000, 40_000], |depth| {
        let page = "<div>".repeat(depth);
        let (document, parsing) = timed(|| Document::parse(&page));
        let (found, selecting) = timed(|| document.select(crate::html::selector!("div div")).len());
        println!("  a page of {} bytes: parsed in {parsing:?}, `div div` found {found} times in {selecting:?}", page.len());
        // A page so deep is read as far as a page may be deep, and to the end of the piece of text that went too deep
        assert!((256..2_000).contains(&found), "{found} of {depth} were read");
    });
    assert!(grew < 3.0, "twice the depth took {grew:.1} times as long to parse");
}

/// A brand page of the second source may be 48 MB (`LISTING_MAX_BYTES`), and is read on
/// the service's thread. For each link, `Front::of` tried every front part of the title's
/// words as the house's name, and normalised that whole part anew each time: the work
/// grew with the square of the words of one title (5 s for 20,000 words).
#[test]
#[ignore = "measures time: run apart (see the head of this file)"]
fn a_brand_page_is_read_in_time_that_grows_with_its_size() {
    let grew = growth("a title of so many words", [5_000, 10_000, 20_000], |words| {
        let page = format!(r#"<a href="/perfume/House/name-1.html" title="{} unisex">x</a>"#, "w ".repeat(words));
        assert_eq!(second::parse_brand_page(&page, None).len(), 1);
    });
    assert!(grew < 3.0, "twice the words took {grew:.1} times as long to read");
}

/// Every rating on a perfume page of the first source was given a year "for the log",
/// whether or not anything is logged: up to ten elements around it are each searched
/// whole for a link. With the ratings side by side, each search is the whole page (7 s
/// for 8,000 ratings). It is looked for now when the line is kept (debug logging).
#[test]
#[ignore = "measures time: run apart (see the head of this file)"]
fn the_ratings_of_a_page_are_read_in_time_that_grows_with_its_size() {
    let rating = r#"<p itemtype="https://schema.org/AggregateRating"><b itemprop="ratingValue">8</b><b itemprop="ratingCount">9</b></p>"#;
    let grew = growth("so many ratings", [2_000, 4_000, 8_000], |ratings| {
        // Eight elements around them all: ten in all with <body> and <html>
        let page = format!("{}{}", "<div>".repeat(8), rating.repeat(ratings));
        let document = Document::parse(&page);
        let ((), took) = timed(|| {
            html_extractor::extract_all_ratings(&document);
        });
        println!("  of which reading the ratings: {took:?}");
    });
    assert!(grew < 3.0, "twice the ratings took {grew:.1} times as long to read");
}

/// The offers of a perfume are judged against each other (`own_offers`): for every word of
/// every shop's page address that may name another edition, every other page was searched
/// until one is found without it. When all carry it, that is every page for every page
/// (0.65 s for 8,000 offers; a page holds 30,000). A page is read as far as 2,000 offers.
#[test]
#[ignore = "measures time: run apart (see the head of this file)"]
fn the_offers_of_a_page_are_judged_in_time_that_grows_with_its_size() {
    let card = r#"<a class="card" href="https://go.example/?url=https%3A%2F%2Fshop.example%2Fa-b-c-d-e-f-g-h-intense"><img class="prog_img" alt="shop"><i class="price-int">9</i><b class="price"><i class="label_a">50 ml</i></b><i class="price-cur">$</i></a>"#;
    let sold = Sold { house: "House".to_owned(), name: "Name".to_owned(), version: None };
    let grew = growth("so many offers", [500, 1_000, 2_000], |offers| {
        let page = format!(r#"<div class="prices-grid">{}</div>"#, card.repeat(offers));
        let read = parse_offers(&page, Market::Us);
        assert_eq!(read.len(), offers);
        let (own, took) = timed(|| own_offers(&read, &sold, false));
        println!("  of which judging them: {took:?} ({} kept)", own.len());
    });
    assert!(grew < 3.0, "twice the offers took {grew:.1} times as long to judge");
}

// ---------- what held up ----------

/// The pieces a client's text is cut into never cut a character in two, and the words
/// that go into SQL are letters and digits only (catalog.rs `candidates` slices words by
/// bytes and writes them into an FTS expression and a LIKE pattern: sound, because
/// `normalize_text` keeps ASCII letters and digits and nothing else).
#[test]
fn what_a_client_types_reaches_the_index_as_letters_and_digits() {
    for typed in ["парфюм №5", "香水 100ml", "a\"b OR c*", "50% _off_", "N°5 \u{feff}\u{202e}é\u{301}", "ǅ ﬃ İ ß", "\u{10ffff}\0\n"] {
        let normal = crate::catalog::normalize::normalize_text(typed);
        assert!(normal.bytes().all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b' '), "{typed:?} became {normal:?}");
    }
    rt::run(async {
        let _db = database::initialize_in_memory();
        catalog::init_catalog().expect("the catalog's tables");
        for typed in ["парфюм №5", "a\"b OR c*", "\"\"\" NEAR( ^", "50% _off_ %%%", "é\u{301}\u{301}x\u{0}y"] {
            assert!(catalog::candidates(typed, 10).is_ok(), "{typed:?}");
        }
    });
}

/// Sizes in a text are found from byte offsets (prices.rs): no offset falls inside a character.
#[test]
fn sizes_are_found_in_any_text_without_cutting_a_character() {
    use crate::catalog::prices::{size_in_ml, sizes_in_text};
    for text in [
        "１００ml",
        "100\u{a0}мл",
        "5\u{2009}ml é",
        "3.4 fl.\u{3000}oz",
        ".5\u{feff}oz€",
        "1 u.ß. fl oz",
        "9 u\u{301}s fl oz",
        "7 fl\u{a0}é",
        "1,000 ml",
        "2 µl",
    ] {
        drop(sizes_in_text(text, true));
        let _ = size_in_ml(text);
    }
}
