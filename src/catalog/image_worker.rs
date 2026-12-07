//! Child process that runs the background-removal model.
//! Kept separate (and at the lowest CPU priority) so it never slows down API requests,
//! and so a model crash or memory spike only takes this worker down.
//!
//! The worker is this same executable, started with [`COMMAND`] as its first argument
//! ([`main`]). The service (image_worker_client.rs) writes requests to its standard input
//! and reads answers from its standard output, in frames:
//!
//! ```text
//! every frame    u32 length of what follows, then that many bytes; numbers little-endian
//! a request      u64 id, u32 width, u32 height, the image file as it is
//! an answer      u8 kind, then
//!   1 a mask       u64 id, the mask: width x height bytes
//!   2 no mask      u64 id, why not, as text (empty when the model has nothing to say)
//!   3 a log line   u8 level (0 error, 1 warn, 2 info, 3 debug), the line
//!   4 goodbye      nothing
//! ```
//!
//! Before its first frame the worker writes [`HELLO`]; what comes before that is not the
//! worker's and is skipped by the reader.
//!
//! The model is loaded with the first request and stays in memory (BRIA: about 9 GB)
//! for as long as the worker lives. So the worker ends by itself when it has had no
//! request for a while (`BG_MODEL_IDLE_SECONDS`), and the service starts another with the
//! next request. It says goodbye before it goes: a request that was on its way then (in
//! the pipe, or read and not begun) is never answered by this worker, and the service,
//! which knows what it is still owed, asks the next worker. Without a goodbye the worker
//! has died, and what it owed is answered with "no mask".
//!
//! The glass repair of a mask ran in this worker too, in the TypeScript. Here it takes a
//! few hundredths of a second and runs in the service, on a thread for computing
//! (image_worker_client.rs, `seal_in_worker`).

use std::io::{self, BufReader, BufWriter, Read, Write};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::process::ExitCode;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::Duration;

use crate::catalog::image_ai;
use crate::config::BackgroundModel;
use crate::logger::{self, Level};

/// The first argument that makes the executable an image worker; after it come the
/// model's name, its folder, its threads, and the idle seconds after which the worker ends
/// (0: never).
pub const COMMAND: &str = "image-worker";

/// What the worker writes before its first frame.
pub(super) const HELLO: &[u8; 8] = b"fsimgw1\n";

/// No frame is longer: a photo is a few megabytes, a mask two at most.
pub(super) const MAX_FRAME: usize = 64 << 20;

/// The lowest CPU priority: API requests always get the CPU first.
const LOWEST_PRIORITY: i32 = 19;

/// A mask asked of the model.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Request {
    pub rid: u64,
    pub width: u32,
    pub height: u32,
    pub image: Vec<u8>,
}

/// What the worker says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Reply {
    Mask {
        rid: u64,
        mask: Vec<u8>,
    },
    NoMask {
        rid: u64,
        error: String,
    },
    Log {
        level: Level,
        message: String,
    },
    /// The worker has been idle and ends: it reads no more
    Bye,
}

/// The first 20 bytes of a request's frame; the image follows them as it is.
pub(super) fn request_head(rid: u64, width: u32, height: u32, image_length: usize) -> Option<[u8; 20]> {
    let length = u32::try_from(image_length.checked_add(16)?).ok().filter(|length| *length as usize <= MAX_FRAME)?;
    let mut head = [0; 20];
    head[..4].copy_from_slice(&length.to_le_bytes());
    head[4..12].copy_from_slice(&rid.to_le_bytes());
    head[12..16].copy_from_slice(&width.to_le_bytes());
    head[16..].copy_from_slice(&height.to_le_bytes());
    Some(head)
}

#[cfg(test)]
fn request_of(mut frame: Vec<u8>) -> Option<Request> {
    let (rid, rest) = frame.split_first_chunk::<8>()?;
    let (width, rest) = rest.split_first_chunk::<4>()?;
    let (height, _) = rest.split_first_chunk::<4>()?;
    let (rid, width, height) = (u64::from_le_bytes(*rid), u32::from_le_bytes(*width), u32::from_le_bytes(*height));
    frame.drain(..16);
    Some(Request { rid, width, height, image: frame })
}

const fn level_byte(level: Level) -> u8 {
    match level {
        Level::Error => 0,
        Level::Warn => 1,
        Level::Info => 2,
        Level::Debug => 3,
    }
}

/// An answer as its frame: stack-allocated header bytes + length, and the borrowed body.
fn reply_parts(reply: &Reply) -> ([u8; 13], usize, &[u8]) {
    let mut head = [0u8; 13];
    let (head_len, body): (usize, &[u8]) = match reply {
        Reply::Mask { rid, mask } => {
            head[4] = 1;
            head[5..13].copy_from_slice(&rid.to_le_bytes());
            (13, mask)
        }
        Reply::NoMask { rid, error } => {
            head[4] = 2;
            head[5..13].copy_from_slice(&rid.to_le_bytes());
            (13, error.as_bytes())
        }
        Reply::Log { level, message } => {
            head[4] = 3;
            head[5] = level_byte(*level);
            (6, message.as_bytes())
        }
        Reply::Bye => {
            head[4] = 4;
            (5, &[])
        }
    };
    let length = u32::try_from(head_len - 4 + body.len()).unwrap_or(u32::MAX);
    head[..4].copy_from_slice(&length.to_le_bytes());
    (head, head_len, body)
}

/// An answer read back from the body of its frame; `None` for what is no answer.
pub(super) fn reply_of(mut frame: Vec<u8>) -> Option<Reply> {
    let (&kind, rest) = frame.split_first()?;
    match kind {
        1 | 2 => {
            let rid = u64::from_le_bytes(*rest.first_chunk::<8>()?);
            frame.drain(..9);
            Some(if kind == 1 { Reply::Mask { rid, mask: frame } } else { Reply::NoMask { rid, error: String::from_utf8_lossy(&frame).into_owned() } })
        }
        3 => {
            let (&level, message) = rest.split_first()?;
            let level = [Level::Error, Level::Warn, Level::Info, Level::Debug].into_iter().find(|known| level_byte(*known) == level)?;
            Some(Reply::Log { level, message: String::from_utf8_lossy(message).into_owned() })
        }
        4 if rest.is_empty() => Some(Reply::Bye),
        _ => None,
    }
}

fn write_reply(output: &mut impl Write, reply: &Reply) -> io::Result<()> {
    let (head, head_len, body) = reply_parts(reply);
    if head_len - 4 + body.len() > MAX_FRAME {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "an answer too long for a frame"));
    }
    output.write_all(&head[..head_len])?;
    output.write_all(body)?;
    output.flush()
}

/// The next frame's body; `None` when the stream ended between two frames (used by tests).
#[cfg(test)]
fn read_frame(input: &mut impl Read) -> io::Result<Option<Vec<u8>>> {
    let mut length = [0; 4];
    let mut read = 0;
    while read < length.len() {
        match input.read(&mut length[read..]) {
            Ok(0) if read == 0 => return Ok(None),
            Ok(0) => return Err(io::ErrorKind::UnexpectedEof.into()),
            Ok(n) => read += n,
            Err(err) if err.kind() == io::ErrorKind::Interrupted => {}
            Err(err) => return Err(err),
        }
    }
    let length = u32::from_le_bytes(length) as usize;
    if length > MAX_FRAME {
        return Err(io::Error::new(io::ErrorKind::InvalidData, format!("a frame of {length} bytes")));
    }
    let mut frame = vec![0; length];
    input.read_exact(&mut frame)?;
    Ok(Some(frame))
}

/// Read the next request directly into its payload buffer without shifting the image bytes.
fn read_request(input: &mut impl Read) -> io::Result<Option<Request>> {
    let mut length = [0; 4];
    let mut read = 0;
    while read < length.len() {
        match input.read(&mut length[read..]) {
            Ok(0) if read == 0 => return Ok(None),
            Ok(0) => return Err(io::ErrorKind::UnexpectedEof.into()),
            Ok(n) => read += n,
            Err(err) if err.kind() == io::ErrorKind::Interrupted => {}
            Err(err) => return Err(err),
        }
    }
    let length = u32::from_le_bytes(length) as usize;
    if length > MAX_FRAME {
        return Err(io::Error::new(io::ErrorKind::InvalidData, format!("a frame of {length} bytes")));
    }
    if length < 16 {
        let mut discard = [0u8; 16];
        input.read_exact(&mut discard[..length])?;
        return Err(io::Error::new(io::ErrorKind::InvalidData, "a request too short"));
    }
    let mut head = [0u8; 16];
    input.read_exact(&mut head)?;
    let rid = u64::from_le_bytes(head[0..8].try_into().unwrap_or([0; 8]));
    let width = u32::from_le_bytes(head[8..12].try_into().unwrap_or([0; 4]));
    let height = u32::from_le_bytes(head[12..16].try_into().unwrap_or([0; 4]));
    let mut image = vec![0u8; length - 16];
    input.read_exact(&mut image)?;
    Ok(Some(Request { rid, width, height, image }))
}

/// What this thread has logged since the last time, as frames: the service writes the lines
/// into its own log.
fn forward_log(output: &mut impl Write) -> io::Result<()> {
    for (level, message) in logger::captured() {
        write_reply(output, &Reply::Log { level, message })?;
    }
    Ok(())
}

pub(super) fn panic_message(panic: &(dyn std::any::Any + Send)) -> String {
    panic
        .downcast_ref::<String>()
        .cloned()
        .or_else(|| panic.downcast_ref::<&str>().map(|text| (*text).to_owned()))
        .unwrap_or_else(|| "the model gave up".to_owned())
}

/// Answer the requests that come in on `input`, one at a time, with `matte` (the image
/// file, the width and the height the mask is wanted at). Ends when `input` ends, or,
/// after a goodbye, when no request has come for `idle`.
///
/// What `matte` logs on this thread goes out as log lines, before its answer, when the
/// thread's log is kept ([`logger::capture`]).
pub fn serve<R, W, M>(mut input: R, mut output: W, idle: Option<Duration>, mut matte: M) -> io::Result<()>
where
    R: Read + Send + 'static,
    W: Write,
    M: FnMut(&[u8], usize, usize) -> Option<Vec<u8>>,
{
    output.write_all(HELLO)?;
    output.flush()?;
    forward_log(&mut output)?;
    // Requests are read on a thread of their own, so that the time without one can be
    // measured, and so that the service never waits to write one while a mask is computed
    let (read, requests) = mpsc::sync_channel::<io::Result<Request>>(4);
    std::thread::Builder::new().name("image-worker-requests".to_owned()).spawn(move || {
        loop {
            let request = match read_request(&mut input) {
                Ok(None) => return,
                Ok(Some(req)) => Ok(req),
                Err(err) => Err(err),
            };
            let broken = request.is_err();
            if read.send(request).is_err() || broken {
                return;
            }
        }
    })?;
    loop {
        let next = match idle {
            None => requests.recv().ok(),
            Some(idle) => match requests.recv_timeout(idle) {
                Ok(next) => Some(next),
                Err(RecvTimeoutError::Disconnected) => None,
                Err(RecvTimeoutError::Timeout) => {
                    // Whatever is on its way now is asked again by the service, of the next worker
                    return write_reply(&mut output, &Reply::Bye);
                }
            },
        };
        // The service has closed the pipe: it has stopped, or it is gone
        let Some(next) = next else { return Ok(()) };
        let Request { rid, width, height, image } = next?;
        let answer = catch_unwind(AssertUnwindSafe(|| matte(&image, width as usize, height as usize)));
        drop(image);
        forward_log(&mut output)?;
        let reply = match answer {
            Ok(Some(mask)) => Reply::Mask { rid, mask },
            Ok(None) => Reply::NoMask { rid, error: String::new() },
            Err(panic) => Reply::NoMask { rid, error: panic_message(&*panic) },
        };
        write_reply(&mut output, &reply)?;
    }
}

/// The settings the worker is started with, from its arguments (those after [`COMMAND`]).
fn settings_of(arguments: &[String]) -> Option<BackgroundModel> {
    let [name, directory, threads, idle_seconds] = arguments else { return None };
    Some(BackgroundModel {
        name: name.clone(),
        directory: directory.clone(),
        threads: threads.parse().ok().filter(|threads| *threads > 0)?,
        idle_seconds: idle_seconds.parse().ok()?,
    })
}

/// The arguments a worker with these settings is started with, [`COMMAND`] first.
pub(super) fn arguments_of(settings: &BackgroundModel) -> Vec<String> {
    vec![COMMAND.to_owned(), settings.name.clone(), settings.directory.clone(), settings.threads.to_string(), settings.idle_seconds.to_string()]
}

/// Be the worker of this process: at the lowest priority, requests on standard input and
/// answers on standard output, until the service closes the pipe or, with `idle`, no
/// request has come for that long.
pub(super) fn work<M>(idle: Option<Duration>, matte: M) -> io::Result<()>
where
    M: FnMut(&[u8], usize, usize) -> Option<Vec<u8>>,
{
    // What is logged here goes to the service, which writes it into its log
    logger::capture();
    // Before any other thread is started: each thread has its own priority, and takes it
    // from the one that starts it
    if let Err(err) = rustix::process::setpriority_process(None, LOWEST_PRIORITY) {
        logger::warn(format!("Could not lower image worker priority: {err}"));
    }
    serve(BufReader::with_capacity(64 << 10, io::stdin()), BufWriter::with_capacity(64 << 10, io::stdout().lock()), idle, matte)
}

/// The image worker: what the executable does when its first argument is [`COMMAND`].
/// It ends when the service closes the pipe, or by itself when it has been idle for the
/// time it was started with.
pub fn main() -> ExitCode {
    let arguments: Vec<String> = std::env::args().skip(2).collect();
    let Some(settings) = settings_of(&arguments) else {
        eprintln!("usage: {COMMAND} <model> <folder of the models> <threads> <idle seconds, 0 for never>");
        return ExitCode::from(2);
    };
    let idle = (settings.idle_seconds > 0).then(|| Duration::from_secs(settings.idle_seconds));
    match work(idle, |image, width, height| image_ai::matte(&settings, image, width, height)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("Image worker: {err}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
#[path = "image_worker_test.rs"]
mod tests;
