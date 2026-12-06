//! Pin a cut-out by hand (catalog/pinned.rs): `src/cli/pin.ts`. Run inside the service's
//! container, beside the running service:
//!
//! ```text
//! fragscrape pin second <id>...    the second source's own cut-out of each perfume
//! fragscrape pin file <id> [origin] < cutout.png
//! fragscrape pin unpin <id>...     back to the pipeline's cut-out
//! fragscrape pin list
//! fragscrape pin photo <id> first|second|auto
//!                                  which source's photo the pipeline cuts out
//! ```
//!
//! Look at a picture before pinning it: nothing here judges whether it is whole. `photo`
//! is for a perfume whose two photos show different things (a travel spray, a box, another
//! edition) where the rules choose the wrong one: the pipeline renders the chosen photo
//! when the image is next asked for, and keeps the choice until `auto` hands it back.
//!
//! It ends with 0 when everything asked was done, 1 when something was not (or the
//! arguments name no perfume), 2 when the command is none of these.

use std::future::Future;
use std::io::{self, Read, Write};
use std::process::ExitCode;

use url::Url;

use crate::catalog::pinned::{PhotoSource, Pinned, pin_cutout, unpin_cutout};
use crate::catalog::{catalog, changes, second};
use crate::config::{self, Config};
use crate::errors::{Error, Result};
use crate::{database, js, net, rt};

/// The largest picture that is fetched
const MAX_BYTES: usize = 25 * 1024 * 1024;

/// How long the second source may take to hand over a picture (ms)
const FETCH_TIMEOUT_MS: u64 = 30_000;

/// What is printed when the command is none of them
pub const USAGE: &str = "Usage: fragscrape pin second <id>... | file <id> [origin] < cutout.png | unpin <id>... | list | photo <id> first|second|auto";

/// The second source's cut-out of a perfume, as it is fetched: an answer that is one
/// picture, from where it was asked for.
async fn fetch_cutout(url: &str) -> Result<Vec<u8>> {
    let answer = match net::send(net::Request::get(url).timeout_ms(FETCH_TIMEOUT_MS).max_bytes(MAX_BYTES)).await {
        Ok(answer) => answer,
        Err(err) if err.message() == "answer too large" => return Err(Error::new("the picture is empty or too large")),
        Err(err) => return Err(err),
    };
    if !answer.ok() {
        return Err(Error::new(format!("the picture answered {}", answer.status)));
    }
    // `new URL(res.url).host`: the name, and the port when it is not the scheme's own
    let host = |at: &str| Url::parse(at).ok().and_then(|at| Some((at.host_str()?.to_owned(), at.port())));
    if host(&answer.url).is_none() || host(&answer.url) != host(url) {
        return Err(Error::new("the picture is somewhere else now"));
    }
    if !answer.header("content-type").unwrap_or("").starts_with("image/") {
        return Err(Error::new("the answer is not a picture"));
    }
    if answer.body.is_empty() || answer.body.len() > MAX_BYTES {
        return Err(Error::new("the picture is empty or too large"));
    }
    Ok(answer.body)
}

/// The perfumes the arguments name (`args.map(Number)`, each a whole number above 0).
fn ids(arguments: &[String]) -> Result<Vec<i64>> {
    const LARGEST: f64 = 9_007_199_254_740_991.0;
    let named: Option<Vec<i64>> = arguments
        .iter()
        .map(|argument| Some(js::to_number(argument)).filter(|id| id.fract() == 0.0 && (1.0..=LARGEST).contains(id)).map(|id| id as i64))
        .collect();
    named.filter(|ids| !ids.is_empty()).ok_or_else(|| Error::new("Give one or more perfume ids"))
}

/// The one perfume a command is about: the first argument.
fn one_id(arguments: &[String]) -> Result<i64> {
    ids(arguments.get(..1).unwrap_or_default())?.first().copied().ok_or_else(|| Error::new("Give one or more perfume ids"))
}

fn pinned_line(id: i64, pinned: &Pinned) -> String {
    format!("{id}: pinned, {}x{}, {} bytes at the largest size", pinned.width, pinned.height, pinned.bytes.xl)
}

/// Do what the arguments ask, on this thread's database: `say` is given every line for
/// the standard output, `stdin` is waited for only by `file`, whose picture it is. The answer is the
/// code the command ends with; a failure is what is written to the standard error (code 1).
pub async fn run(arguments: &[String], stdin: impl Future<Output = io::Result<Vec<u8>>>, mut say: impl FnMut(String)) -> Result<u8> {
    let (command, arguments) = match arguments.split_first() {
        Some((command, arguments)) => (command.as_str(), arguments),
        None => ("", arguments),
    };
    let mut failed = 0;
    match command {
        "second" => {
            for id in ids(arguments)? {
                let pinned = async {
                    let Some(sid) = second::linked(id)?.link().map(|link| link.sid).filter(|sid| *sid != 0) else {
                        return Err(Error::new("no page at the second source is linked"));
                    };
                    pin_cutout(id, fetch_cutout(&second::cutout_url(sid)).await?, "second-cutout", Some(PhotoSource::Second)).await
                };
                match pinned.await {
                    Ok(pinned) => say(pinned_line(id, &pinned)),
                    Err(err) => {
                        failed += 1;
                        say(format!("{id}: not pinned, {}", err.message()));
                    }
                }
            }
        }
        "file" => {
            let id = one_id(arguments)?;
            let picture = stdin.await.map_err(|err| Error::new(format!("The picture could not be read from the standard input: {err}")))?;
            let pinned = pin_cutout(id, picture, arguments.get(1).map_or("file", String::as_str), None).await?;
            say(pinned_line(id, &pinned));
        }
        "unpin" => {
            for id in ids(arguments)? {
                let done = if unpin_cutout(id)? { "unpinned; the pipeline renders it again when the image is next asked for" } else { "was not pinned" };
                say(format!("{id}: {done}"));
            }
        }
        "photo" => {
            let id = one_id(arguments)?;
            let use_second = match arguments.get(1).map(String::as_str) {
                Some("first") => Some(false),
                Some("second") => Some(true),
                Some("auto") => None,
                _ => return Err(Error::new("Say first, second or auto")),
            };
            if !second::choose_photo_by_hand(id, use_second)? {
                return Err(Error::new(format!("{id}: no page at the second source is linked, so there is no choice to make")));
            }
            if catalog::get_image_meta(id)?.is_some_and(|meta| meta.pinned.is_some_and(|origin| !origin.is_empty())) {
                say(format!("{id}: its cut-out is pinned, so the choice counts only once it is unpinned"));
            } else {
                catalog::enqueue_image_job(id, 0)?;
            }
            let chosen = match use_second {
                None => "the rules choose the photo again".to_owned(),
                Some(second) => format!("cut out from the {} source's photo", if second { "second" } else { "first" }),
            };
            say(format!("{id}: {chosen}; rendered when the image is next asked for"));
        }
        "list" => {
            for row in catalog::pinned_images()? {
                say(format!("{}\t{}\t{}\t{} {}", row.id, row.pinned, row.rendered_at, row.brand, row.name));
            }
        }
        _ => {
            say(USAGE.to_owned());
            return Ok(2);
        }
    }
    Ok(u8::from(failed > 0))
}

/// `fragscrape pin ...`: the command, on the service's database (`arguments` are those
/// after `pin`).
pub fn main(config: &Config, arguments: &[String]) -> ExitCode {
    config::set(config.clone());
    let done = rt::run_to_exit(async {
        database::initialize(&config.database_path)?;
        catalog::init_catalog()?;
        // What is pinned here is a change of a perfume's picture, like any the service makes
        changes::init()?;
        // Read whole, and off the thread everything else runs on
        let stdin = rt::blocking(|| {
            let mut picture = Vec::new();
            io::stdin().lock().read_to_end(&mut picture).map(|_| picture)
        });
        let code = run(arguments, stdin, |line| drop(writeln!(io::stdout(), "{line}"))).await;
        database::close();
        code
    });
    drop(io::stdout().flush());
    match done {
        Ok(code) => ExitCode::from(code),
        Err(err) => {
            eprintln!("{}", err.message());
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
#[path = "pin_test.rs"]
mod tests;
