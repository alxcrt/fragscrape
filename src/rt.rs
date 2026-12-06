//! The one thread everything runs on, and what replaces JavaScript's promises and timers.
//!
//! The service's rules assume that nothing else runs between two `await`s: a budget is
//! checked and spent, a place in a line is taken, a reading is registered so the next
//! caller joins it. They were written for an event loop, and they stay correct here because
//! all of the service's logic runs on a single thread ([`run`]); only pure computing (image
//! work) leaves it ([`blocking`]). So state lives in `thread_local!`s and `Rc<RefCell<_>>`s,
//! needs no locks, and every test, which runs on a thread of its own, starts with fresh state.
//!
//! Two things differ from JavaScript, and matter when a rule is written down here:
//!
//! - A JavaScript `async` function runs at once, up to its first `await`. A Rust future
//!   does nothing until it is polled. Where the first, synchronous part of a function
//!   checks or changes state (`if (draining) return; draining = true`), write that part in
//!   a plain function and return the rest as a future.
//! - A JavaScript promise goes on whether or not anyone waits for it. A Rust future stops
//!   when it is dropped. Work that others may join, or that must finish once begun, is a
//!   [`Promise`] (or [`spawn`]): it runs as a task of its own.

use std::any::Any;
use std::cell::OnceCell;
use std::future::Future;
use std::panic::AssertUnwindSafe;
use std::pin::Pin;
use std::rc::Rc;
use std::task::{Context, Poll};
use std::time::Duration;

use futures::FutureExt;
use futures::future::{LocalBoxFuture, Shared};

/// Run `future` to its end on this thread, with everything it spawns: the service's main
/// loop, a command-line tool, or a test.
pub fn run<F: Future>(future: F) -> F::Output {
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().expect("the runtime starts");
    let out = tokio::task::LocalSet::new().block_on(&runtime, future);
    if cfg!(test) {
        crate::net::fail_if_network_was_tried();
    }
    out
}

/// As [`run`], for the executable: when `future` ends the process is about to, so what was
/// spawned is dropped and computing still under way on other threads ([`blocking`]) is not
/// waited for.
pub fn run_to_exit<F: Future>(future: F) -> F::Output {
    // Image decoding and encoding use buffers per job. Extra threads above the
    // CPU budget add peak and retained memory while they compete for the same cores.
    let computing_threads = std::thread::available_parallelism().map_or(2, |cores| cores.get().clamp(2, 4));
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().max_blocking_threads(computing_threads).build().expect("the runtime starts");
    let tasks = tokio::task::LocalSet::new();
    let out = tasks.block_on(&runtime, future);
    drop(tasks);
    runtime.shutdown_background();
    out
}

/// As [`run`], for a test with timers: the clock stands still until the test moves it
/// ([`advance`]), or until nothing is left to do but wait for a timer (then it jumps to that
/// timer). The time of day ([`crate::clock`]) moves with it, starting now. Not for a test
/// that waits for something real (a socket, a child process): the clock would run ahead of it.
#[cfg(test)]
pub fn run_paused<F: Future>(future: F) -> F::Output {
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().start_paused(true).build().expect("the runtime starts");
    let out = tokio::task::LocalSet::new().block_on(&runtime, async {
        crate::clock::timers_paused(true);
        crate::clock::mock_now();
        let out = future.await;
        crate::clock::unmock();
        crate::clock::timers_paused(false);
        out
    });
    crate::net::fail_if_network_was_tried();
    out
}

/// Move a paused clock on by `ms`, firing every timer that falls due on the way, each at
/// its own time and in order, and letting what it wakes run (`jest.advanceTimersByTimeAsync`).
/// What was started before the call gets to set its timers first.
#[cfg(test)]
pub async fn advance(ms: u64) {
    settle().await;
    tokio::time::sleep(Duration::from_millis(ms)).await;
    settle().await;
}

/// Let everything run that can run without the clock moving: what was spawned, and what
/// it spawned in turn (flushing the microtask queue, in JavaScript's terms).
pub async fn settle() {
    for _ in 0..64 {
        tokio::task::yield_now().await;
    }
}

/// Start `future` as a task of its own, not waited for (`void work()`). It begins when the
/// current task next waits, not at once.
pub fn spawn(future: impl Future<Output = ()> + 'static) {
    drop(tokio::task::spawn_local(future));
}

/// What a panic said (`panic!("...")`, or a failed `expect`), for a log line or an error.
pub fn panic_said(panic: &(dyn Any + Send)) -> String {
    panic
        .downcast_ref::<String>()
        .map(String::as_str)
        .or_else(|| panic.downcast_ref::<&str>().copied())
        .map_or_else(|| "a panic that said nothing".to_owned(), str::to_owned)
}

/// How a promise's work ended
#[derive(Clone)]
enum Outcome<T> {
    Done(T),
    /// It panicked, saying this
    Panicked(Rc<str>),
}

/// Work that has been started and whose result anyone may wait for, any number of times: a
/// JavaScript promise. It runs to its end whether or not anyone waits. Clones are the same
/// promise ([`Promise::same`]).
///
/// Work that panics has ended too ([`Promise::is_settled`]), without a result
/// ([`Promise::peek`] is `None`): everyone who waits for it, then or later, panics with
/// what the work's panic said. Whoever keeps promises in a map of work under way takes the
/// entry out with a drop guard inside the work, so that a panic does not leave it there.
pub struct Promise<T: Clone + 'static> {
    /// How the work ended, from the moment it does (whether or not anyone has waited yet)
    outcome: Rc<OnceCell<Outcome<T>>>,
    shared: Shared<LocalBoxFuture<'static, Outcome<T>>>,
}

impl<T: Clone + 'static> Promise<T> {
    /// Start `future` now (it begins when the current task next waits).
    pub fn new(future: impl Future<Output = T> + 'static) -> Self {
        let outcome = Rc::new(OnceCell::new());
        let slot = outcome.clone();
        let task = tokio::task::spawn_local(async move {
            let out = match AssertUnwindSafe(future).catch_unwind().await {
                Ok(value) => Outcome::Done(value),
                Err(panic) => Outcome::Panicked(panic_said(&*panic).into()),
            };
            let _ = slot.set(out.clone());
            out
        });
        let shared = async move {
            match task.await {
                Ok(out) => out,
                Err(err) if err.is_panic() => Outcome::Panicked(panic_said(&*err.into_panic()).into()),
                // The runtime is shutting down: nobody is answered any more
                Err(_) => futures::future::pending().await,
            }
        }
        .boxed_local()
        .shared();
        Self { outcome, shared }
    }

    /// A promise that already has its result (`Promise.resolve(value)`).
    pub fn resolved(value: T) -> Self {
        let out = Outcome::Done(value);
        Self { outcome: Rc::new(OnceCell::from(out.clone())), shared: futures::future::ready(out).boxed_local().shared() }
    }

    /// Its result, if the work has ended with one.
    pub fn peek(&self) -> Option<T> {
        match self.outcome.get() {
            Some(Outcome::Done(value)) => Some(value.clone()),
            Some(Outcome::Panicked(_)) | None => None,
        }
    }

    /// Whether the work has ended (with a result, or in a panic).
    pub fn is_settled(&self) -> bool {
        self.outcome.get().is_some()
    }

    /// Whether the two are one promise (`a === b`).
    pub fn same(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.outcome, &other.outcome)
    }
}

impl<T: Clone + 'static> Clone for Promise<T> {
    fn clone(&self) -> Self {
        Self { outcome: self.outcome.clone(), shared: self.shared.clone() }
    }
}

impl<T: Clone + 'static> Future for Promise<T> {
    type Output = T;

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<T> {
        match self.shared.poll_unpin(cx) {
            Poll::Ready(Outcome::Done(value)) => Poll::Ready(value),
            Poll::Ready(Outcome::Panicked(said)) => panic!("{said}"),
            Poll::Pending => Poll::Pending,
        }
    }
}

/// What a waiting task is given later, by someone else: `new Promise((resolve) => ...)`.
/// Dropping the [`Resolve`] without using it leaves the waiting task waiting for ever, as a
/// promise nobody resolves does.
pub fn deferred<T: 'static>() -> (Resolve<T>, impl Future<Output = T>) {
    let (sender, receiver) = tokio::sync::oneshot::channel();
    let waiting = async move {
        match receiver.await {
            Ok(value) => value,
            Err(_) => futures::future::pending().await,
        }
    };
    (Resolve(sender), waiting)
}

/// The giving end of [`deferred`].
pub struct Resolve<T>(tokio::sync::oneshot::Sender<T>);

impl<T> Resolve<T> {
    /// Give the value. Nothing happens when the waiting task is gone.
    pub fn resolve(self, value: T) {
        drop(self.0.send(value));
    }
}

/// Wait `ms` milliseconds.
pub async fn sleep(ms: u64) {
    tokio::time::sleep(Duration::from_millis(ms)).await;
}

/// `future`'s result, or `None` when it takes longer than `ms` milliseconds (it is dropped then).
pub async fn timeout<T>(ms: u64, future: impl Future<Output = T>) -> Option<T> {
    tokio::time::timeout(Duration::from_millis(ms), future).await.ok()
}

/// Give way to everything else that is ready to run (`await new Promise(setImmediate)`).
pub async fn immediate() {
    tokio::task::yield_now().await;
}

/// A timer that was set and can be called off (`clearTimeout`). Dropping it does not call
/// it off.
#[derive(Debug)]
pub struct Timer(tokio::task::AbortHandle);

impl Timer {
    /// Call the timer off. Nothing happens when it has fired already.
    pub fn clear(&self) {
        self.0.abort();
    }
}

/// Call `f` in `ms` milliseconds from now (`setTimeout`). No timer keeps the service
/// running: all are dropped when the main task ends.
pub fn set_timeout(ms: u64, f: impl FnOnce() + 'static) -> Timer {
    let due = tokio::time::Instant::now() + Duration::from_millis(ms);
    Timer(
        tokio::task::spawn_local(async move {
            tokio::time::sleep_until(due).await;
            f();
        })
        .abort_handle(),
    )
}

/// Call `f` every `ms` milliseconds, the first time `ms` from now (`setInterval`). A call
/// that panics is logged and the next one is made in its time: what is done every hour
/// must not end for good at one fault.
pub fn set_interval(ms: u64, mut f: impl FnMut() + 'static) -> Timer {
    let every = Duration::from_millis(ms.max(1));
    let first = tokio::time::Instant::now() + every;
    Timer(
        tokio::task::spawn_local(async move {
            let mut ticks = tokio::time::interval_at(first, every);
            ticks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            loop {
                ticks.tick().await;
                if let Err(panic) = std::panic::catch_unwind(AssertUnwindSafe(&mut f)) {
                    crate::logger::error(format!("What is done every {ms} ms panicked: {}", panic_said(&*panic)));
                }
            }
        })
        .abort_handle(),
    )
}

/// Compute `f` on another thread and wait for its result: for pure computing that would
/// hold up everything else (decoding, resizing and encoding images). It must not touch the
/// service's state, which lives on the main thread.
pub async fn blocking<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> T {
    match tokio::task::spawn_blocking(f).await {
        Ok(value) => value,
        Err(err) if err.is_panic() => std::panic::resume_unwind(err.into_panic()),
        Err(_) => futures::future::pending().await,
    }
}

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};
    use std::rc::Rc;

    use super::*;

    #[test]
    fn a_promise_runs_without_anyone_waiting_and_answers_everyone_who_does() {
        run(async {
            let runs = Rc::new(Cell::new(0));
            let counted = runs.clone();
            let promise = Promise::new(async move {
                counted.set(counted.get() + 1);
                7
            });
            assert_eq!(promise.peek(), None);
            settle().await;
            assert_eq!(runs.get(), 1);
            assert_eq!(promise.peek(), Some(7));
            let other = promise.clone();
            assert!(other.same(&promise));
            assert_eq!((promise.await, other.await), (7, 7));
            assert_eq!(runs.get(), 1);
            assert!(!Promise::resolved(7).same(&Promise::resolved(7)));
        });
    }

    #[test]
    fn a_promise_goes_on_when_the_one_who_waited_is_gone() {
        run(async {
            let done = Rc::new(Cell::new(false));
            let flag = done.clone();
            let promise = Promise::new(async move {
                sleep(5).await;
                flag.set(true);
            });
            assert_eq!(timeout(1, promise).await, None);
            sleep(20).await;
            assert!(done.get());
        });
    }

    #[test]
    fn timers_fire_in_order_and_a_cleared_one_never() {
        run_paused(async {
            let log = Rc::new(RefCell::new(Vec::new()));
            let (a, b, c) = (log.clone(), log.clone(), log.clone());
            set_timeout(200, move || a.borrow_mut().push("second"));
            set_timeout(100, move || b.borrow_mut().push("first"));
            let cleared = set_timeout(150, move || c.borrow_mut().push("never"));
            cleared.clear();
            let before = crate::clock::now_ms();
            advance(100).await;
            assert_eq!(*log.borrow(), ["first"]);
            advance(100).await;
            assert_eq!(*log.borrow(), ["first", "second"]);
            assert_eq!(crate::clock::now_ms() - before, 200);
        });
    }

    #[test]
    fn a_timer_set_by_a_timer_fires_at_its_own_time() {
        run_paused(async {
            let log = Rc::new(RefCell::new(Vec::new()));
            let seen = log.clone();
            let start = crate::clock::now_ms();
            // Started, not yet running: its first timer still counts from here
            let chain = Promise::new(async move {
                for _ in 0..3 {
                    sleep(100).await;
                    seen.borrow_mut().push(crate::clock::now_ms() - start);
                }
            });
            advance(250).await;
            assert_eq!(*log.borrow(), [100, 200]);
            assert!(!chain.is_settled());
            advance(50).await;
            assert_eq!(*log.borrow(), [100, 200, 300]);
            assert!(chain.is_settled());
            // Waiting for a timer moves the clock by itself when nothing else can run
            sleep(60_000).await;
            assert_eq!(crate::clock::now_ms() - start, 60_300);
        });
    }

    #[test]
    fn an_interval_keeps_firing_until_cleared() {
        run_paused(async {
            let count = Rc::new(Cell::new(0));
            let counted = count.clone();
            let every = set_interval(1000, move || counted.set(counted.get() + 1));
            advance(999).await;
            assert_eq!(count.get(), 0);
            advance(1).await;
            assert_eq!(count.get(), 1);
            advance(3000).await;
            assert_eq!(count.get(), 4);
            every.clear();
            advance(5000).await;
            assert_eq!(count.get(), 4);
        });
    }

    #[test]
    fn an_interval_goes_on_after_a_call_that_panicked() {
        run_paused(async {
            crate::logger::capture();
            let count = Rc::new(Cell::new(0));
            let counted = count.clone();
            let every = set_interval(1000, move || {
                counted.set(counted.get() + 1);
                assert!(counted.get() != 2, "the second call breaks");
            });
            advance(5000).await;
            assert_eq!(count.get(), 5);
            assert_eq!(crate::logger::captured_at(crate::logger::Level::Error), ["What is done every 1000 ms panicked: the second call breaks"]);
            every.clear();
        });
    }

    #[test]
    fn a_promise_whose_work_panics_has_ended_and_tells_everyone_who_waits_what_the_panic_said() {
        run(async {
            let promise: Promise<u32> = Promise::new(async {
                sleep(1).await;
                panic!("a fault of the code")
            });
            assert!(!promise.is_settled());
            // Whoever waits when it happens, and whoever comes later, each get the panic's own words
            for waiting in [promise.clone(), promise.clone()] {
                let ended = AssertUnwindSafe(waiting).catch_unwind().await;
                assert_eq!(ended.err().map(|panic| panic_said(&*panic)), Some("a fault of the code".to_owned()));
            }
            assert!(promise.is_settled());
            assert_eq!(promise.peek(), None);
            // ...and one nobody waited for has ended as well
            let alone: Promise<u32> = Promise::new(async { panic!("{} of the code", "another fault") });
            settle().await;
            assert!(alone.is_settled());
            assert_eq!(alone.peek(), None);
        });
    }

    #[test]
    fn what_a_panic_said_is_its_words_whichever_way_they_were_given() {
        let said = |panic: Box<dyn Any + Send>| panic_said(&*panic);
        assert_eq!(said(std::panic::catch_unwind(|| panic!("plain words")).unwrap_err()), "plain words");
        assert_eq!(said(std::panic::catch_unwind(|| panic!("{} words", "made")).unwrap_err()), "made words");
        assert_eq!(said(std::panic::catch_unwind(|| std::panic::panic_any(7)).unwrap_err()), "a panic that said nothing");
    }

    #[test]
    fn the_executable_s_run_does_not_wait_for_computing_that_nobody_waits_for() {
        let begun = std::time::Instant::now();
        let out = run_to_exit(async {
            // Left behind: a task that never ends, and computing that takes long
            spawn(futures::future::pending());
            spawn(async { blocking(|| std::thread::sleep(Duration::from_secs(20))).await });
            settle().await;
            7
        });
        assert_eq!(out, 7);
        assert!(begun.elapsed() < Duration::from_secs(10), "{:?}", begun.elapsed());
    }

    #[test]
    fn a_deferred_value_arrives_when_it_is_given() {
        run(async {
            let (resolve, waiting) = deferred::<&str>();
            spawn(async move {
                sleep(1).await;
                resolve.resolve("given");
            });
            assert_eq!(waiting.await, "given");
        });
    }

    #[test]
    fn computing_elsewhere_gives_its_result() {
        run(async {
            assert_eq!(blocking(|| (1..=10).sum::<u32>()).await, 55);
        });
    }
}
