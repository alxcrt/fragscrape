//! Runs mask inference in a low-priority child process (see image_worker.rs), and the
//! mask's glass repair on a thread for computing. The worker is restarted on the next
//! request if it dies, and also if it has ended by itself for having had nothing to do
//! (`BG_MODEL_IDLE_SECONDS`): the model's memory is held only while images are being made.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::future::Future;
use std::io;
use std::os::unix::process::ExitStatusExt;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::process::{ExitStatus, Stdio};
use std::rc::Rc;

use bytes::Bytes;
use futures::FutureExt;
use futures::future::LocalBoxFuture;
use rustix::process::{Pid, Signal};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};
use tokio::sync::mpsc::{self, UnboundedReceiver, UnboundedSender};

use crate::catalog::glass_seal;
use crate::catalog::image_worker::{self, HELLO, MAX_FRAME, Reply};
use crate::logger::{self, Level};
use crate::rt;

/// How much an executable may write before the worker in it speaks (nothing, but for the
/// test program that is the worker of the tests).
const MAX_PREAMBLE: usize = 64 << 10;

/// How many workers may end, idle, with the same request on its way to them before the
/// request is given up. One is rare: the request has to cross the worker's goodbye.
const MAX_CROSSED: u8 = 2;

/// What is asked of the worker: for a test that answers in its place ([`stand_in`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ask {
    /// [`matte_in_worker`]
    Matte { image: Bytes, width: usize, height: usize },
    /// [`seal_in_worker`]
    Seal { mask: Bytes, width: usize, height: usize, rgba: Bytes },
}

/// A request waiting for an answer, with the worker it was sent to
struct Waiting {
    worker: u64,
    image: Bytes,
    width: u32,
    height: u32,
    /// How many workers said goodbye with this request on its way to them
    crossed: u8,
    resolve: rt::Resolve<Option<Vec<u8>>>,
}

/// A request as it is written to the worker: the head of its frame, then the image as it is
struct Sending {
    head: [u8; 20],
    image: Bytes,
}

/// The worker that runs
struct Running {
    /// Which of the workers started on this thread it is, the first being 1
    number: u64,
    pid: Option<u32>,
    requests: UnboundedSender<Sending>,
}

struct State {
    child: Option<Running>,
    started: u64,
    next_id: u64,
    /// Requests waiting for an answer, oldest first
    pending: BTreeMap<u64, Waiting>,
}

type StandIn = Rc<dyn Fn(Ask) -> LocalBoxFuture<'static, Option<Vec<u8>>>>;

thread_local! {
    static STATE: RefCell<State> = const { RefCell::new(State { child: None, started: 0, next_id: 1, pending: BTreeMap::new() }) };
    static STAND_IN: RefCell<Option<StandIn>> = const { RefCell::new(None) };
    /// The worker of the tests: what the test program is started with to be it
    #[cfg(test)]
    static WORKER_OF_TESTS: RefCell<Option<Vec<(&'static str, String)>>> = const { RefCell::new(None) };
}

/// From now on, on this thread, `answer` is asked in the worker's place, for masks and
/// for their glass repair. For tests.
pub fn stand_in<F, Fut>(answer: F)
where
    F: Fn(Ask) -> Fut + 'static,
    Fut: Future<Output = Option<Vec<u8>>> + 'static,
{
    STAND_IN.set(Some(Rc::new(move |ask| answer(ask).boxed_local())));
}

/// Back to the worker.
pub fn no_stand_in() {
    STAND_IN.set(None);
}

/// What starts a worker: this executable again, as [`image_worker::main`].
#[cfg(not(test))]
fn command() -> io::Result<Command> {
    let mut command = Command::new(std::env::current_exe()?);
    command.args(image_worker::arguments_of(&crate::config::get().background_model)).stderr(Stdio::inherit());
    Ok(command)
}

/// What starts a worker in a test: the test program again, told to run the one "test"
/// that is the worker. A test that has not said so starts nothing.
#[cfg(test)]
fn command() -> io::Result<Command> {
    let Some(environment) = WORKER_OF_TESTS.with_borrow(Clone::clone) else {
        return Err(io::Error::other("a test asked the image worker, which it has to stand in for (image_worker_client::stand_in)"));
    };
    let mut command = Command::new(std::env::current_exe()?);
    command.args(["--exact", tests::WORKER, "--nocapture", "--test-threads=1"]).envs(environment).stderr(Stdio::null());
    Ok(command)
}

/// The worker requests go to: the one that runs, or a new one. `None` when none can be started.
fn worker() -> Option<(u64, UnboundedSender<Sending>)> {
    if let Some(running) = STATE.with_borrow(|state| state.child.as_ref().map(|child| (child.number, child.requests.clone()))) {
        return Some(running);
    }
    let started = command().and_then(|mut command| command.stdin(Stdio::piped()).stdout(Stdio::piped()).kill_on_drop(true).spawn());
    let mut child = match started {
        Ok(child) => child,
        Err(err) => {
            logger::warn(format!("Image worker failed: {err}"));
            return None;
        }
    };
    let (Some(stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
        logger::warn("Image worker failed: it has no pipes");
        return None;
    };
    let (requests, sending) = mpsc::unbounded_channel();
    let number = STATE.with_borrow_mut(|state| {
        state.started += 1;
        state.child = Some(Running { number: state.started, pid: child.id(), requests: requests.clone() });
        state.started
    });
    rt::spawn(send(stdin, sending));
    rt::spawn(receive(Reading(number), child, stdout));
    Some((number, requests))
}

/// Write the requests to the worker, one after the other. When the last one who could
/// ask is gone the pipe closes, which ends the worker.
async fn send(mut stdin: ChildStdin, mut sending: UnboundedReceiver<Sending>) {
    while let Some(Sending { head, image }) = sending.recv().await {
        let sent = async {
            stdin.write_all(&head).await?;
            stdin.write_all(&image).await?;
            stdin.flush().await
        };
        // Not sent (the worker is gone): no answer will come, which the one who reads
        // its answers sees, and answers for it
        if sent.await.is_err() {
            return;
        }
    }
}

/// Forgets the worker and answers for it when the task that reads its answers ends,
/// however it ends: also with the runtime, begun or not, in a test that is over.
struct Reading(u64);

impl Drop for Reading {
    fn drop(&mut self) {
        retire(self.0);
        give_up(self.0);
    }
}

/// Read what a worker says until it says no more, and settle what it leaves behind.
async fn receive(reading: Reading, mut child: Child, stdout: ChildStdout) {
    let number = reading.0;
    let mut stdout = BufReader::with_capacity(64 << 10, stdout);
    let goodbye = answers(&mut stdout).await;
    // No request goes to this worker any more
    retire(number);
    if goodbye {
        logger::info("Image worker stopped (idle); it starts again with the next job");
        // A request that was on its way when the worker ended is asked of the next one
        ask_again(number);
        let teardown = async {
            drop(tokio::io::copy(&mut stdout, &mut tokio::io::sink()).await);
            drop(child.wait().await);
        };
        if rt::timeout(5_000, teardown).await.is_none() {
            drop(child.start_kill());
            drop(child.wait().await);
        }
        return;
    }
    // It is gone, or what it says makes no sense any more
    drop(child.start_kill());
    let ended = match child.wait().await {
        Ok(status) => ending(status),
        Err(err) => err.to_string(),
    };
    logger::warn(format!("Image worker exited ({ended}); it restarts on the next job"));
    give_up(number);
}

/// The answers of a worker, each given to whoever waits for it, until the worker says
/// goodbye (`true`) or nothing more that can be read (`false`).
async fn answers(stdout: &mut (impl AsyncRead + Unpin)) -> bool {
    let mut last = [0; HELLO.len()];
    let mut skipped = 0;
    while last != *HELLO {
        let Ok(byte) = stdout.read_u8().await else { return false };
        last.rotate_left(1);
        last[HELLO.len() - 1] = byte;
        skipped += 1;
        if skipped > MAX_PREAMBLE {
            return false;
        }
    }
    loop {
        let Ok(length) = stdout.read_u32_le().await else { return false };
        let length = length as usize;
        if length == 0 || length > MAX_FRAME {
            return false;
        }
        let Ok(kind) = stdout.read_u8().await else { return false };
        let reply = match kind {
            1 | 2 if length >= 9 => {
                let Ok(rid) = stdout.read_u64_le().await else { return false };
                let mut payload = vec![0u8; length - 9];
                if stdout.read_exact(&mut payload).await.is_err() {
                    return false;
                }
                if kind == 1 {
                    Some(Reply::Mask { rid, mask: payload })
                } else {
                    Some(Reply::NoMask { rid, error: String::from_utf8_lossy(&payload).into_owned() })
                }
            }
            3 if length >= 2 => {
                let mut rest = vec![0u8; length];
                rest[0] = kind;
                if stdout.read_exact(&mut rest[1..]).await.is_err() {
                    return false;
                }
                image_worker::reply_of(rest)
            }
            4 if length == 1 => Some(Reply::Bye),
            _ => None,
        };
        match reply {
            Some(Reply::Mask { rid, mask }) => answer(rid, Some(mask)),
            Some(Reply::NoMask { rid, error }) => {
                if !error.is_empty() {
                    logger::warn(format!("Image worker: {error}"));
                }
                answer(rid, None);
            }
            Some(Reply::Log { level, message }) => match level {
                Level::Error => logger::error(message),
                Level::Warn => logger::warn(message),
                Level::Info => logger::info(message),
                Level::Debug => logger::debug(message),
            },
            Some(Reply::Bye) => return true,
            None => return false,
        }
    }
}

fn answer(rid: u64, mask: Option<Vec<u8>>) {
    let waiting = STATE.with_borrow_mut(|state| state.pending.remove(&rid));
    if let Some(request) = waiting {
        request.resolve.resolve(mask);
    }
}

/// How a worker ended: the signal that ended it, or the code it exited with.
fn ending(status: ExitStatus) -> String {
    match (status.signal(), status.code()) {
        (Some(signal), _) => {
            Signal::from_named_raw(signal).map_or_else(|| format!("signal {signal}"), |named| format!("{named:?}").trim_matches('"').replace("Signal::", "SIG"))
        }
        (None, Some(code)) => code.to_string(),
        (None, None) => status.to_string(),
    }
}

/// From now on requests go to another worker than this one.
fn retire(number: u64) {
    // The thread may be ending, and its state with it
    let _ = STATE.try_with(|state| {
        let mut state = state.borrow_mut();
        if state.child.as_ref().is_some_and(|child| child.number == number) {
            state.child = None;
        }
    });
}

/// The requests a worker was sent and has not answered, oldest first.
fn owed(number: u64) -> Vec<(u64, Waiting)> {
    STATE.try_with(|state| state.borrow_mut().pending.extract_if(.., |_, request| request.worker == number).collect()).unwrap_or_default()
}

/// Whatever this worker still owed is answered with "no mask"; requests already sent to
/// its successor are not touched
fn give_up(number: u64) {
    for (_, request) in owed(number) {
        request.resolve.resolve(None);
    }
}

/// What a worker that ended idle was still sent is asked of the next one: it said
/// goodbye, so it has not begun any of it.
fn ask_again(number: u64) {
    for (rid, mut request) in owed(number) {
        if request.crossed >= MAX_CROSSED {
            logger::warn(format!("Image worker: {} workers in a row stopped as a request reached them; it is given up", request.crossed + 1));
            request.resolve.resolve(None);
            continue;
        }
        request.crossed += 1;
        hand(rid, request);
    }
}

/// Send a request to the worker (a new one if none runs) and keep it until it is answered.
fn hand(rid: u64, mut request: Waiting) {
    let Some(head) = image_worker::request_head(rid, request.width, request.height, request.image.len()) else {
        logger::warn(format!("Image worker: a picture of {} bytes is more than it is sent", request.image.len()));
        request.resolve.resolve(None);
        return;
    };
    let Some((number, requests)) = worker() else {
        request.resolve.resolve(None);
        return;
    };
    request.worker = number;
    let sending = Sending { head, image: request.image.clone() };
    STATE.with_borrow_mut(|state| state.pending.insert(rid, request));
    // When the worker's pipe is gone already, the one who reads its answers answers for it
    drop(requests.send(sending));
}

fn ask(image: Bytes, width: usize, height: usize) -> LocalBoxFuture<'static, Option<Vec<u8>>> {
    let (Ok(width), Ok(height)) = (u32::try_from(width), u32::try_from(height)) else {
        return futures::future::ready(None).boxed_local();
    };
    let (resolve, waiting) = rt::deferred();
    let rid = STATE.with_borrow_mut(|state| {
        state.next_id += 1;
        state.next_id - 1
    });
    hand(rid, Waiting { worker: 0, image, width, height, crossed: 0, resolve });
    waiting.boxed_local()
}

/// Alpha mask (one byte per pixel) at width x height, or `None` on failure.
///
/// The request is on its way when this returns; the future only waits for the answer.
pub fn matte_in_worker(image: Bytes, width: usize, height: usize) -> impl Future<Output = Option<Vec<u8>>> + 'static {
    match STAND_IN.with_borrow(Clone::clone) {
        Some(stand_in) => stand_in(Ask::Matte { image, width, height }),
        None => ask(image, width, height),
    }
}

/// The mask with missing clear glass made opaque (glass_seal.rs), or `None` on failure.
/// `rgba` is the photo at the mask's size. The repair takes a few hundredths of a second
/// of computing for a large photo: it ran in the worker when it took a second or two, and
/// now runs here, on a thread for computing.
pub async fn seal_in_worker(mask: Bytes, width: usize, height: usize, rgba: Bytes) -> Option<Vec<u8>> {
    if let Some(stand_in) = STAND_IN.with_borrow(Clone::clone) {
        return stand_in(Ask::Seal { mask, width, height, rgba }).await;
    }
    let sealed = rt::blocking(move || {
        catch_unwind(AssertUnwindSafe(|| match glass_seal::seal_glass(&mask, width, height, &rgba) {
            std::borrow::Cow::Owned(repaired) => repaired,
            std::borrow::Cow::Borrowed(_) => Vec::from(mask),
        }))
    })
    .await;
    match sealed {
        Ok(mask) => Some(mask),
        Err(panic) => {
            logger::warn(format!("Image worker: {}", image_worker::panic_message(&*panic)));
            None
        }
    }
}

/// Stop the worker, if one runs. What it still owed is answered with "no mask", and the
/// next request starts another.
pub fn stop_image_worker() {
    let Some(child) = STATE.with_borrow_mut(|state| state.child.take()) else { return };
    // Its exit is seen, and logged, by the one who reads its answers
    if let Some(pid) = child.pid.and_then(|pid| i32::try_from(pid).ok()).and_then(Pid::from_raw) {
        let _ = rustix::process::kill_process(pid, Signal::TERM);
    }
}

#[cfg(test)]
#[path = "image_worker_client_test.rs"]
mod tests;
