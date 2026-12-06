//! The queue of background readings by itself: what is read when, what stays, what is dropped.
//! No test here has a database: the queue touches none.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::rc::Rc;
use std::task::{Context, Poll};

use super::*;
use crate::clock;
use crate::errors::ErrorKind;
use crate::logger::Level;

const MINUTE: u64 = 60 * 1000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum K {
    A,
    B,
}
use K::{A, B};

thread_local! {
    /// How many more times the log cannot be written: naming a kind for it fails
    static LOG_FULL: Cell<u32> = const { Cell::new(0) };
}

impl K {
    const fn letter(self) -> &'static str {
        match self {
            A => "a",
            B => "b",
        }
    }
}

impl fmt::Display for K {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if LOG_FULL.get() > 0 {
            LOG_FULL.set(LOG_FULL.get() - 1);
            panic!("log full");
        }
        f.write_str(self.letter())
    }
}

fn tag(id: i64, kind: K) -> String {
    format!("{}:{id}", kind.letter())
}

/// A reading that waits until it is let go
struct Gate {
    wait: rt::Promise<()>,
    open: RefCell<Option<rt::Resolve<()>>>,
}

impl Gate {
    fn new() -> Self {
        let (open, wait) = rt::deferred();
        Self { wait: rt::Promise::new(wait), open: RefCell::new(Some(open)) }
    }

    fn wait(&self) -> rt::Promise<()> {
        self.wait.clone()
    }

    fn open(&self) {
        if let Some(open) = self.open.take() {
            open.resolve(());
        }
    }
}

/// What the readings of a test did, and what the test tells them to do.
struct Seen {
    made: RefCell<Vec<String>>,
    tried: RefCell<Vec<String>>,
    tries: Cell<u32>,
    others: Cell<u32>,
    at_once: Cell<u32>,
    most: Cell<u32>,
    /// The readings cannot be made (busy, held, broken: what that means is the test's)
    stuck: Cell<bool>,
    outcomes: RefCell<VecDeque<&'static str>>,
    gate: Gate,
    late: Gate,
    /// The queue itself, for a reading that asks for another
    queue: RefCell<Option<ReadingQueue<K>>>,
}

impl Seen {
    fn new() -> Rc<Self> {
        Rc::new(Self {
            made: RefCell::default(),
            tried: RefCell::default(),
            tries: Cell::new(0),
            others: Cell::new(0),
            at_once: Cell::new(0),
            most: Cell::new(0),
            stuck: Cell::new(false),
            outcomes: RefCell::default(),
            gate: Gate::new(),
            late: Gate::new(),
            queue: RefCell::new(None),
        })
    }

    fn make(&self, id: i64, kind: K) {
        self.made.borrow_mut().push(tag(id, kind));
    }

    fn try_it(&self, id: i64, kind: K) {
        self.tried.borrow_mut().push(tag(id, kind));
    }

    /// One more try; how many that makes.
    fn count(&self) -> u32 {
        self.tries.set(self.tries.get() + 1);
        self.tries.get()
    }

    fn enter(&self) {
        self.at_once.set(self.at_once.get() + 1);
        self.most.set(self.most.get().max(self.at_once.get()));
    }

    fn leave(&self) {
        self.at_once.set(self.at_once.get() - 1);
    }

    fn outcomes(&self, outcomes: &[&'static str]) {
        *self.outcomes.borrow_mut() = outcomes.iter().copied().collect();
    }

    fn next_outcome(&self) -> Option<&'static str> {
        self.outcomes.borrow_mut().pop_front()
    }
}

/// As a JavaScript async function: what a reading does before it first waits is done when
/// it is asked for.
fn eager(future: impl Future<Output = Result<()>> + 'static) -> LocalBoxFuture<'static, Result<()>> {
    let mut future = future.boxed_local();
    match future.as_mut().poll(&mut Context::from_waker(futures::task::noop_waker_ref())) {
        Poll::Ready(outcome) => futures::future::ready(outcome).boxed_local(),
        Poll::Pending => future,
    }
}

/// A reading function over what the test sees of it.
fn reading<F, Fut>(seen: &Rc<Seen>, read: F) -> impl Fn(i64, K) -> LocalBoxFuture<'static, Result<()>> + 'static
where
    F: Fn(Rc<Seen>, i64, K) -> Fut + 'static,
    Fut: Future<Output = Result<()>> + 'static,
{
    let seen = seen.clone();
    move |id, kind| eager(read(seen.clone(), id, kind))
}

fn options<F, Fut>(max: usize, read: F) -> ReadingQueueOptions<K>
where
    F: Fn(i64, K) -> Fut + 'static,
    Fut: Future<Output = Result<()>> + 'static,
{
    ReadingQueueOptions::new("things", max, MINUTE, read)
}

fn queue_of<F, Fut>(read: F) -> ReadingQueue<K>
where
    F: Fn(i64, K) -> Fut + 'static,
    Fut: Future<Output = Result<()>> + 'static,
{
    ReadingQueue::new(&[A, B], options(5, read))
}

fn queue_up_to<F, Fut>(max: usize, read: F) -> ReadingQueue<K>
where
    F: Fn(i64, K) -> Fut + 'static,
    Fut: Future<Output = Result<()>> + 'static,
{
    ReadingQueue::new(&[A, B], options(max, read))
}

/// A queue that takes a locked database for what it is: nothing can be read just now.
fn halting<F, Fut>(read: F) -> ReadingQueue<K>
where
    F: Fn(i64, K) -> Fut + 'static,
    Fut: Future<Output = Result<()>> + 'static,
{
    ReadingQueue::new(&[A, B], options(5, read).halts(Error::is_database_busy))
}

fn locked() -> Error {
    Error::of(ErrorKind::DatabaseBusy, "database is locked")
}

fn busy() -> Error {
    Error::source_busy()
}

/// The looks that are set and have not come (`jest.getTimerCount()`).
fn looks(queue: &ReadingQueue<K>) -> usize {
    queue.inner.looks.get()
}

/// How often a pass was asked for (the spy on `drain`).
fn drains(queue: &ReadingQueue<K>) -> usize {
    queue.inner.drains.get()
}

/// How many passes were set to follow another (the spy on `setImmediate`).
fn follows(queue: &ReadingQueue<K>) -> usize {
    queue.inner.follows.get()
}

/// The warnings since the last look at them.
fn warned() -> Vec<String> {
    logger::captured_at(Level::Warn)
}

/// From now on what is set for the next turn of the event loop waits until the test turns it.
fn hold_turns() {
    HELD_TURNS.set(Some(Vec::new()));
}

/// The event loop turns: what was held runs, and nothing is held any more.
fn turn() {
    for held in HELD_TURNS.take().unwrap_or_default() {
        held();
    }
}

/// Let every pass that can run now run to its end (passes follow one another from the event loop).
async fn settle() {
    rt::settle().await;
}

fn run(test: impl Future<Output = ()>) {
    rt::run_paused(async {
        logger::capture();
        test.await;
    });
}

// ---------- readings that wait ----------

#[test]
fn readings_that_wait_are_made_one_at_a_time_kind_by_kind_each_once_and_then_wait_no_longer() {
    run(async {
        let seen = Seen::new();
        let queue = queue_of(reading(&seen, |seen, id, kind| async move {
            seen.enter();
            let first = seen.made.borrow().is_empty();
            seen.make(id, kind);
            if first {
                seen.gate.wait().await;
            }
            seen.leave();
            Ok(())
        }));
        queue.add(9, A);
        // While the first is being read: more of both kinds, one of them twice
        queue.add(1, B);
        queue.add(2, A);
        queue.add(2, A);
        queue.add(3, B);
        assert_eq!(queue.size(), 4);
        assert_eq!(*seen.made.borrow(), ["a:9"]);
        seen.gate.open();
        settle().await;
        assert_eq!(*seen.made.borrow(), ["a:9", "a:2", "b:1", "b:3"]);
        assert_eq!(seen.most.get(), 1);
        assert_eq!(queue.size(), 0);
        assert_eq!(looks(&queue), 0);
    });
}

#[test]
fn a_look_that_comes_while_a_pass_is_running_starts_no_second_pass_beside_it() {
    run(async {
        let seen = Seen::new();
        let queue = queue_of(reading(&seen, |seen, id, kind| async move {
            seen.try_it(id, kind);
            seen.enter();
            if id == 1 {
                seen.leave();
                return Err(busy());
            }
            if id == 2 {
                seen.gate.wait().await;
            }
            seen.leave();
            Ok(())
        }));
        // A look is due in a minute, for a reading that is busy
        queue.add(1, A);
        settle().await;
        // Half a minute on a slow reading starts, and is still under way when the look comes
        rt::advance(MINUTE / 2).await;
        queue.add(2, B);
        settle().await;
        assert_eq!(*seen.tried.borrow(), ["a:1", "a:1", "b:2"]);
        rt::advance(MINUTE / 2).await;
        settle().await;
        assert_eq!(*seen.tried.borrow(), ["a:1", "a:1", "b:2"]);
        assert_eq!(seen.most.get(), 1);
        // The pass ends: the busy one still waits, and gets a look of its own
        seen.gate.open();
        settle().await;
        assert_eq!(queue.size(), 1);
        assert_eq!(looks(&queue), 1);
        assert_eq!(seen.most.get(), 1);
    });
}

#[test]
fn one_queued_for_a_kind_the_pass_has_been_through_is_read_next_with_nobody_asking_again() {
    run(async {
        let seen = Seen::new();
        let queue = queue_of(reading(&seen, |seen, id, kind| async move {
            seen.make(id, kind);
            // The reading of the second kind asks for one of the first
            if kind == B && id == 1 {
                let queue = seen.queue.borrow().clone();
                queue.expect("the test set the queue").add(7, A);
            }
            Ok(())
        }));
        *seen.queue.borrow_mut() = Some(queue.clone());
        queue.add(1, B);
        settle().await;
        assert_eq!(*seen.made.borrow(), ["b:1", "a:7"]);
        assert_eq!(queue.size(), 0);
        seen.queue.take();
    });
}

#[test]
fn readings_that_wait_take_no_more_than_the_limit_of_a_kind_and_each_kind_has_its_own() {
    run(async {
        let seen = Seen::new();
        let queue = queue_up_to(
            3,
            reading(&seen, |seen, _, _| async move {
                seen.gate.wait().await;
                Ok(())
            }),
        );
        for id in 1..=6 {
            queue.add(id, A);
        }
        assert_eq!(queue.size(), 3);
        for id in 1..=6 {
            queue.add(id, B);
        }
        assert_eq!(queue.size(), 6);
        seen.gate.open();
        settle().await;
        assert_eq!(queue.size(), 0);
    });
}

// ---------- a reading that cannot be made now ----------

#[test]
fn a_reading_that_cannot_be_made_now_ends_the_pass_for_its_kind_only_the_rest_of_that_kind_waits_the_other_kind_is_read_and_one_look_is_set() {
    run(async {
        let seen = Seen::new();
        seen.stuck.set(true);
        let queue = queue_of(reading(&seen, |seen, id, kind| async move {
            seen.try_it(id, kind);
            if kind == A && seen.stuck.get() {
                return Err(busy());
            }
            seen.make(id, kind);
            Ok(())
        }));
        queue.add(1, A);
        queue.add(2, A);
        queue.add(3, B);
        settle().await;
        assert_eq!(*seen.made.borrow(), ["b:3"]);
        // The second of the busy kind was not even tried
        assert_eq!(*seen.tried.borrow(), ["a:1", "b:3"]);
        assert_eq!(queue.size(), 2);
        assert_eq!(looks(&queue), 1);
        // Asked for again and again meanwhile: still one look, and nothing dropped however often
        for _ in 0..10 {
            queue.add(1, A);
            settle().await;
        }
        assert_eq!(looks(&queue), 1);
        assert_eq!(queue.size(), 2);
        assert!(warned().is_empty());
        // Not before the minute is over
        rt::advance(MINUTE - 1000).await;
        assert_eq!(*seen.made.borrow(), ["b:3"]);
        seen.stuck.set(false);
        rt::advance(1000).await;
        settle().await;
        assert_eq!(*seen.made.borrow(), ["b:3", "a:1", "a:2"]);
        assert_eq!(queue.size(), 0);
        assert_eq!(looks(&queue), 0);
    });
}

// ---------- a failure that says nothing can be read just now (the database is locked) ----------

#[test]
fn a_failure_that_says_nothing_can_be_read_just_now_ends_the_pass_there_no_other_reading_is_tried_of_any_kind_and_everything_waits_for_the_look() {
    run(async {
        let seen = Seen::new();
        seen.stuck.set(true);
        let queue = halting(reading(&seen, |seen, id, kind| async move {
            seen.try_it(id, kind);
            if seen.stuck.get() { Err(locked()) } else { Ok(()) }
        }));
        queue.add(1, A);
        queue.add(2, A);
        queue.add(3, B);
        settle().await;
        assert_eq!(*seen.tried.borrow(), ["a:1"]);
        assert_eq!(queue.size(), 3);
        assert_eq!(looks(&queue), 1);
        // A minute on the lock is still held: one more try, not three
        rt::advance(MINUTE).await;
        settle().await;
        assert_eq!(*seen.tried.borrow(), ["a:1", "a:1"]);
        seen.stuck.set(false);
        rt::advance(MINUTE).await;
        settle().await;
        assert_eq!(*seen.tried.borrow(), ["a:1", "a:1", "a:1", "a:2", "b:3"]);
        assert_eq!(queue.size(), 0);
    });
}

#[test]
fn such_a_failure_keeps_every_pass_off_until_the_look_what_is_asked_for_meanwhile_is_queued_and_not_tried_against_the_lock() {
    run(async {
        let seen = Seen::new();
        seen.stuck.set(true);
        let queue = halting(reading(&seen, |seen, _, _| async move {
            seen.count();
            if seen.stuck.get() { Err(locked()) } else { Ok(()) }
        }));
        queue.add(1, A);
        settle().await;
        assert_eq!(seen.tries.get(), 1);
        for id in 2..=5 {
            queue.add(id, if id % 2 == 1 { A } else { B });
            settle().await;
        }
        assert_eq!(seen.tries.get(), 1);
        assert_eq!(queue.size(), 5);
        assert_eq!(looks(&queue), 1);
        seen.stuck.set(false);
        rt::advance(MINUTE).await;
        settle().await;
        assert_eq!(seen.tries.get(), 6);
        assert_eq!(queue.size(), 0);
        // Passes start on arrival again
        queue.add(9, B);
        settle().await;
        assert_eq!(seen.tries.get(), 7);
    });
}

#[test]
fn such_a_failure_that_comes_while_something_was_queued_behind_the_pass_does_not_start_another_pass_at_once_either() {
    run(async {
        let seen = Seen::new();
        let queue = halting(reading(&seen, |seen, id, _| async move {
            let tries = seen.count();
            if id == 2 {
                seen.gate.wait().await;
            }
            if id == 2 || tries > 2 { Err(locked()) } else { Ok(()) }
        }));
        // The pass is at the second kind when one of the first kind is asked for; then the lock shows
        queue.add(1, A);
        queue.add(2, B);
        settle().await;
        queue.add(3, A);
        seen.gate.open();
        settle().await;
        assert_eq!(seen.tries.get(), 2);
        assert_eq!(queue.size(), 2);
        assert_eq!(looks(&queue), 1);
        // A pass was set to follow, and was asked for: it did not start
        assert_eq!((follows(&queue), drains(&queue)), (1, 2));
    });
}

#[test]
fn such_a_failure_stops_a_pass_that_was_set_to_follow_another_before_the_lock_showed() {
    run(async {
        let seen = Seen::new();
        let queue = halting(reading(&seen, |seen, id, kind| async move {
            seen.try_it(id, kind);
            if id == 1 {
                seen.gate.wait().await;
            }
            if seen.stuck.get() { Err(locked()) } else { Ok(()) }
        }));
        // A pass is at the second kind when one of the first kind is asked for: another pass is to follow it
        queue.add(1, B);
        settle().await;
        queue.add(2, A);
        seen.gate.open();
        // The first pass ends (no turn of the event loop yet: the pass that follows has not started)
        hold_turns();
        settle().await;
        assert_eq!(*seen.tried.borrow(), ["b:1"]);
        assert_eq!(follows(&queue), 1);
        // Before it starts, the database is locked, and an arrival starts a pass that finds it so
        seen.stuck.set(true);
        queue.add(3, B);
        settle().await;
        assert_eq!(*seen.tried.borrow(), ["b:1", "a:2"]);
        // Now the event loop turns: the pass that was to follow does not run against the lock
        turn();
        settle().await;
        assert_eq!(*seen.tried.borrow(), ["b:1", "a:2"]);
        assert_eq!(queue.size(), 2);
        assert_eq!(looks(&queue), 1);
        seen.stuck.set(false);
        rt::advance(MINUTE).await;
        settle().await;
        assert_eq!(*seen.tried.borrow(), ["b:1", "a:2", "a:2", "b:3"]);
        assert_eq!(queue.size(), 0);
    });
}

#[test]
fn such_a_failure_leaves_a_readings_own_failures_counted_three_of_them_drop_it_whatever_halts_came_between() {
    run(async {
        let seen = Seen::new();
        seen.outcomes(&["fail", "halt", "fail", "halt", "fail"]);
        let queue = halting(reading(&seen, |seen, _, _| async move {
            seen.count();
            match seen.next_outcome() {
                Some("halt") => Err(locked()),
                Some("fail") => Err(Error::new("its own")),
                _ => Ok(()),
            }
        }));
        queue.add(1, A);
        for _ in 0..4 {
            settle().await;
            rt::advance(MINUTE).await;
        }
        settle().await;
        assert_eq!(seen.tries.get(), 5);
        assert_eq!(queue.size(), 0);
        assert_eq!(warned(), ["Queued things of perfume 1 (a) failed 3 times running and are dropped: its own"]);
    });
}

#[test]
fn such_a_failure_is_no_failure_of_the_reading_it_happened_to_however_long_the_lock_is_held_nothing_is_dropped() {
    run(async {
        let seen = Seen::new();
        seen.stuck.set(true);
        let queue = halting(reading(&seen, |seen, _, _| async move { if seen.stuck.get() { Err(locked()) } else { Ok(()) } }));
        queue.add(1, A);
        for _ in 0..6 {
            settle().await;
            rt::advance(MINUTE).await;
        }
        settle().await;
        assert_eq!(queue.size(), 1);
        assert!(warned().is_empty());
        seen.stuck.set(false);
        rt::advance(MINUTE).await;
        settle().await;
        assert_eq!(queue.size(), 0);
    });
}

#[test]
fn without_a_rule_for_it_such_a_failure_is_a_readings_own_like_any_other() {
    run(async {
        let seen = Seen::new();
        let queue = queue_of(reading(&seen, |seen, id, kind| async move {
            seen.try_it(id, kind);
            if id == 1 { Err(locked()) } else { Ok(()) }
        }));
        queue.add(1, A);
        queue.add(2, B);
        settle().await;
        assert_eq!(*seen.tried.borrow(), ["a:1", "b:2"]);
    });
}

// ---------- a reading that fails for a reason of its own ----------

#[test]
fn a_reading_that_fails_for_a_reason_of_its_own_is_passed_over_the_ones_behind_it_and_the_other_kind_are_read_and_it_is_tried_again_at_the_next_look() {
    run(async {
        let seen = Seen::new();
        seen.stuck.set(true);
        let queue = queue_of(reading(&seen, |seen, id, kind| async move {
            seen.try_it(id, kind);
            if id == 1 && seen.stuck.get() { Err(Error::new("unreadable row")) } else { Ok(()) }
        }));
        queue.add(1, A);
        queue.add(2, A);
        queue.add(3, B);
        settle().await;
        assert_eq!(*seen.tried.borrow(), ["a:1", "a:2", "b:3"]);
        assert_eq!(queue.size(), 1);
        // A look is set, and nothing runs before it
        assert_eq!(looks(&queue), 1);
        settle().await;
        assert_eq!(seen.tried.borrow().len(), 3);
        seen.stuck.set(false);
        rt::advance(MINUTE).await;
        settle().await;
        assert_eq!(*seen.tried.borrow(), ["a:1", "a:2", "b:3", "a:1"]);
        assert_eq!(queue.size(), 0);
        assert!(warned().is_empty());
    });
}

#[test]
fn a_reading_that_fails_for_a_reason_of_its_own_is_dropped_after_three_failures_running_with_a_warning_and_no_look_is_left_for_it() {
    run(async {
        let seen = Seen::new();
        let queue = queue_of(reading(&seen, |seen, id, _| async move {
            if id == 1 {
                seen.count();
                return Err(Error::new("unreadable row"));
            }
            Ok(())
        }));
        queue.add(1, A);
        queue.add(2, B);
        settle().await;
        assert_eq!(queue.size(), 1);
        rt::advance(MINUTE).await;
        settle().await;
        assert_eq!(seen.tries.get(), 2);
        assert_eq!(queue.size(), 1);
        assert!(warned().is_empty());
        rt::advance(MINUTE).await;
        settle().await;
        assert_eq!(seen.tries.get(), 3);
        assert_eq!(queue.size(), 0);
        assert_eq!(warned(), ["Queued things of perfume 1 (a) failed 3 times running and are dropped: unreadable row"]);
        assert_eq!(looks(&queue), 0);
        // Asked for again, it is tried again, and has three tries again
        queue.add(1, A);
        settle().await;
        assert_eq!(seen.tries.get(), 4);
        assert_eq!(queue.size(), 1);
    });
}

#[test]
fn a_reading_that_fails_for_a_reason_of_its_own_is_not_tried_again_before_its_time_however_many_passes_other_readings_start_meanwhile() {
    run(async {
        let seen = Seen::new();
        let queue = queue_of(reading(&seen, |seen, id, kind| async move {
            if id == 1 {
                seen.count();
                return Err(Error::new("unreadable row"));
            }
            seen.make(id, kind);
            Ok(())
        }));
        queue.add(1, A);
        settle().await;
        assert_eq!(seen.tries.get(), 1);
        // Other perfumes are asked for, one after another, each starting a pass: they are read, it is left alone
        let passes = drains(&queue);
        for id in 2..=9 {
            queue.add(id, if id % 2 == 1 { A } else { B });
            settle().await;
        }
        assert_eq!(drains(&queue) - passes, 8);
        assert_eq!(seen.made.borrow().len(), 8);
        assert_eq!(seen.tries.get(), 1);
        assert_eq!(queue.size(), 1);
        assert!(warned().is_empty());
        // Asked for again itself: still not before its time
        queue.add(1, A);
        settle().await;
        rt::advance(MINUTE - 1000).await;
        settle().await;
        assert_eq!(seen.tries.get(), 1);
        rt::advance(1000).await;
        settle().await;
        assert_eq!(seen.tries.get(), 2);
        assert_eq!(queue.size(), 1);
    });
}

#[test]
fn a_reading_that_fails_for_a_reason_of_its_own_waits_for_a_look_of_its_own_when_the_look_that_is_due_comes_before_its_time() {
    run(async {
        let seen = Seen::new();
        seen.stuck.set(true);
        let queue = queue_of(reading(&seen, |seen, id, _| async move {
            if id == 1 {
                seen.count();
                return Err(Error::new("its own"));
            }
            if seen.stuck.get() { Err(busy()) } else { Ok(()) }
        }));
        // A look is due a minute from now, for the reading that is merely busy
        queue.add(2, B);
        settle().await;
        // Half a minute on another reading fails for a reason of its own: its time is a minute after that
        rt::advance(MINUTE / 2).await;
        queue.add(1, A);
        settle().await;
        assert_eq!(seen.tries.get(), 1);
        // The look that was due comes too early for it: the other is read, and it is not tried
        seen.stuck.set(false);
        rt::advance(MINUTE / 2).await;
        settle().await;
        assert_eq!(queue.size(), 1);
        assert_eq!(seen.tries.get(), 1);
        // ...and it is not forgotten: another look was set, and that one tries it
        assert_eq!(looks(&queue), 1);
        rt::advance(MINUTE).await;
        settle().await;
        assert_eq!(seen.tries.get(), 2);
    });
}

#[test]
fn a_reading_that_fails_for_a_reason_of_its_own_is_counted_for_its_own_kind_the_same_perfume_of_another_kind_has_its_own_count() {
    run(async {
        let seen = Seen::new();
        // Of kind a it always fails; of kind b it fails twice and then works
        let queue = queue_of(reading(&seen, |seen, _, kind| async move {
            let tries = if kind == A { &seen.tries } else { &seen.others };
            tries.set(tries.get() + 1);
            if kind == A || seen.others.get() <= 2 { Err(Error::new("its own")) } else { Ok(()) }
        }));
        queue.add(1, A);
        queue.add(1, B);
        settle().await;
        rt::advance(MINUTE).await;
        settle().await;
        // Two failures each: neither is dropped yet (four failures of one perfume would be, counted together)
        assert_eq!((seen.tries.get(), seen.others.get()), (2, 2));
        assert_eq!(queue.size(), 2);
        assert!(warned().is_empty());
        rt::advance(MINUTE).await;
        settle().await;
        // The third of kind a is dropped; that of kind b worked, and that does not clear the other's count
        assert_eq!((seen.tries.get(), seen.others.get()), (3, 3));
        assert_eq!(queue.size(), 0);
        assert_eq!(warned(), ["Queued things of perfume 1 (a) failed 3 times running and are dropped: its own"]);
    });
}

#[test]
fn a_reading_that_fails_for_a_reason_of_its_own_is_dropped_all_the_same_when_what_was_thrown_is_no_error_and_the_readings_behind_it_are_made() {
    run(async {
        let seen = Seen::new();
        // What is thrown here that is no failure of the usual kind is a panic, and one that says nothing
        let queue = queue_of(reading(&seen, |seen, id, kind| async move {
            if id == 1 {
                std::panic::panic_any(());
            }
            seen.make(id, kind);
            Ok(())
        }));
        queue.add(1, A);
        queue.add(2, A);
        queue.add(3, B);
        settle().await;
        for _ in 0..2 {
            rt::advance(MINUTE).await;
            settle().await;
        }
        assert_eq!(queue.size(), 0);
        assert_eq!(*seen.made.borrow(), ["a:2", "b:3"]);
        assert_eq!(warned(), ["Queued things of perfume 1 (a) failed 3 times running and are dropped: panic"]);
        assert_eq!(looks(&queue), 0);
        // A later reading is made as ever: the queue is not stuck
        queue.add(4, B);
        settle().await;
        assert_eq!(*seen.made.borrow(), ["a:2", "b:3", "b:4"]);
    });
}

#[test]
fn a_reading_that_fails_for_a_reason_of_its_own_counts_only_failures_running_one_that_worked_in_between_starts_over() {
    run(async {
        let seen = Seen::new();
        seen.outcomes(&["fail", "fail", "work", "fail", "fail", "work"]);
        let queue =
            queue_of(reading(&seen, |seen, _, _| async move { if seen.next_outcome() == Some("fail") { Err(Error::new("now and then")) } else { Ok(()) } }));
        for _ in 0..2 {
            queue.add(1, A);
            settle().await;
            rt::advance(MINUTE).await;
            settle().await;
            assert_eq!(queue.size(), 1);
            rt::advance(MINUTE).await;
            settle().await;
            assert_eq!(queue.size(), 0);
        }
        assert!(seen.outcomes.borrow().is_empty());
        assert!(warned().is_empty());
    });
}

#[test]
fn being_busy_in_between_does_not_start_the_count_over_either_three_failures_of_its_own_drop_it_whatever_came_between() {
    run(async {
        let seen = Seen::new();
        seen.outcomes(&["fail", "busy", "fail", "busy", "fail"]);
        let queue = queue_of(reading(&seen, |seen, _, _| async move {
            seen.count();
            match seen.next_outcome() {
                Some("busy") => Err(busy()),
                Some("fail") => Err(Error::new("its own")),
                _ => Ok(()),
            }
        }));
        queue.add(1, A);
        for _ in 0..4 {
            settle().await;
            rt::advance(MINUTE).await;
        }
        settle().await;
        assert_eq!(seen.tries.get(), 5);
        assert_eq!(queue.size(), 0);
        assert_eq!(warned(), ["Queued things of perfume 1 (a) failed 3 times running and are dropped: its own"]);
    });
}

#[test]
fn being_busy_in_between_does_not_count_as_a_failure_of_its_own() {
    run(async {
        let seen = Seen::new();
        seen.outcomes(&["fail", "busy", "busy", "busy", "fail"]);
        let queue = queue_of(reading(&seen, |seen, _, _| async move {
            seen.count();
            match seen.next_outcome() {
                Some("busy") => Err(busy()),
                Some("fail") => Err(Error::new("its own")),
                _ => Ok(()),
            }
        }));
        queue.add(1, A);
        for _ in 0..5 {
            settle().await;
            rt::advance(MINUTE).await;
        }
        settle().await;
        // Two failures of its own and three times busy: still tried, and read at the sixth try
        assert_eq!(seen.tries.get(), 6);
        assert_eq!(queue.size(), 0);
        assert!(warned().is_empty());
    });
}

// ---------- a pass that ends in an error ----------

#[test]
fn a_pass_that_ends_in_an_error_is_taken_up_at_the_next_look_never_at_once_and_what_it_had_dropped_stays_dropped() {
    run(async {
        let seen = Seen::new();
        let queue = queue_of(reading(&seen, |seen, id, _| async move {
            if id == 1 {
                seen.count();
                return Err(Error::new("unreadable row"));
            }
            seen.others.set(seen.others.get() + 1);
            // The other kind's reading cannot be made during the first two passes
            if seen.others.get() <= 2 { Err(busy()) } else { Ok(()) }
        }));
        // The warning itself fails once (the log cannot be written): the pass ends there
        LOG_FULL.set(1);
        queue.add(1, A);
        queue.add(2, B);
        settle().await;
        rt::advance(MINUTE).await;
        settle().await;
        assert_eq!((seen.tries.get(), seen.others.get()), (2, 2));
        rt::advance(MINUTE).await;
        settle().await;
        // Third failure: the pass broke off while saying that it drops the reading. The reading is
        // gone all the same, the other kind was not read in that pass, and nothing ran away: one look is set
        assert_eq!((seen.tries.get(), seen.others.get()), (3, 2));
        assert_eq!(queue.size(), 1);
        assert_eq!(looks(&queue), 1);
        assert_eq!(warned(), ["Reading queued things failed: log full"]);
        rt::advance(MINUTE).await;
        settle().await;
        assert_eq!((seen.tries.get(), seen.others.get()), (3, 3));
        assert_eq!(queue.size(), 0);
    });
}

// ---------- a reading queued while a pass is running ----------

#[test]
fn a_reading_queued_while_a_pass_is_running_for_a_kind_the_pass_has_been_through_is_read_right_after_it_also_when_something_else_waits_for_a_look() {
    run(async {
        let seen = Seen::new();
        let queue = queue_of(reading(&seen, |seen, id, kind| async move {
            if id == 1 {
                return Err(Error::new("unreadable row"));
            }
            if id == 2 {
                seen.gate.wait().await;
            }
            seen.make(id, kind);
            Ok(())
        }));
        // One reading of the first kind fails and waits for its look; one of the second kind is under way
        queue.add(1, A);
        queue.add(2, B);
        settle().await;
        // Now another of the first kind is asked for: the pass is past that kind
        queue.add(3, A);
        seen.gate.open();
        settle().await;
        // It did not have to wait for the look
        assert_eq!(*seen.made.borrow(), ["b:2", "a:3"]);
        assert_eq!(queue.size(), 1);
        assert_eq!(looks(&queue), 1);
        // ...and that was the one pass it asked for: none follows it, turn after turn of the event loop
        let passes = drains(&queue);
        settle().await;
        assert_eq!(drains(&queue), passes);
    });
}

#[test]
fn a_reading_queued_behind_the_pass_is_not_forgotten_when_another_arrives_after_it_for_the_kind_the_pass_is_at() {
    run(async {
        let seen = Seen::new();
        let queue = queue_of(reading(&seen, |seen, id, kind| async move {
            if id == 2 {
                seen.gate.wait().await;
            }
            seen.make(id, kind);
            Ok(())
        }));
        queue.add(1, A);
        queue.add(2, B);
        settle().await;
        // The pass is at the second kind: first one for the kind behind it, then one for the kind it is at
        queue.add(3, A);
        queue.add(4, B);
        seen.gate.open();
        settle().await;
        assert_eq!(*seen.made.borrow(), ["a:1", "b:2", "b:4", "a:3"]);
        assert_eq!(queue.size(), 0);
        assert_eq!(looks(&queue), 0);
    });
}

#[test]
fn a_reading_queued_for_a_kind_the_pass_is_at_or_has_yet_to_come_to_is_read_by_that_pass_no_other_is_started_for_it() {
    run(async {
        let seen = Seen::new();
        let queue = queue_of(reading(&seen, |seen, id, kind| async move {
            if id == 1 {
                seen.gate.wait().await;
            }
            seen.make(id, kind);
            Ok(())
        }));
        queue.add(1, A);
        let before = follows(&queue);
        queue.add(2, A);
        queue.add(3, B);
        seen.gate.open();
        settle().await;
        assert_eq!(*seen.made.borrow(), ["a:1", "a:2", "b:3"]);
        assert_eq!(follows(&queue) - before, 0);
        // The same again in a later pass: what the pass before had been through does not count
        let later = queue_of(reading(&seen, |seen, id, kind| async move {
            if id == 4 {
                seen.late.wait().await;
            }
            seen.make(id, kind);
            Ok(())
        }));
        later.add(9, B);
        settle().await;
        let mark = follows(&later);
        later.add(4, A);
        later.add(5, A);
        later.add(6, B);
        seen.late.open();
        settle().await;
        assert_eq!(seen.made.borrow()[4..], ["a:4", "a:5", "b:6"]);
        assert_eq!(follows(&later) - mark, 0);
    });
}

// ---------- the look that is set ----------

#[test]
fn the_look_that_is_set_does_not_keep_the_process_running() {
    let started = clock::now_ms();
    // By the clock of the day: the look is due in a real minute
    rt::run(async {
        let queue = queue_of(|_, _| async { Err(busy()) });
        queue.add(1, A);
        settle().await;
        assert_eq!((queue.size(), looks(&queue)), (1, 1));
    });
    // Everything ended with the look still due: nobody waited for it
    assert!(clock::now_ms() - started < 30_000);
}

// ---------- a pass that breaks off while something was queued behind it ----------

#[test]
fn a_pass_that_breaks_off_while_something_was_queued_behind_it_starts_no_other_pass_at_once_what_was_queued_waits_for_the_look_with_the_rest() {
    run(async {
        let seen = Seen::new();
        let queue = queue_of(reading(&seen, |seen, id, kind| async move {
            if id == 1 {
                if seen.count() == 3 {
                    seen.gate.wait().await;
                }
                return Err(Error::new("unreadable row"));
            }
            seen.make(id, kind);
            Ok(())
        }));
        // A reading of the second kind fails twice
        queue.add(1, B);
        settle().await;
        rt::advance(MINUTE).await;
        settle().await;
        assert_eq!(seen.tries.get(), 2);
        // Its third try is under way when one of the first kind is asked for, behind the pass
        rt::advance(MINUTE).await;
        settle().await;
        assert_eq!(seen.tries.get(), 3);
        queue.add(2, A);
        // ...and the pass breaks off in dropping it: the log cannot be written
        LOG_FULL.set(1);
        seen.gate.open();
        settle().await;
        assert!(seen.made.borrow().is_empty());
        assert_eq!(queue.size(), 1);
        assert_eq!(looks(&queue), 1);
        assert_eq!((follows(&queue), warned()), (0, vec!["Reading queued things failed: log full".to_owned()]));
        rt::advance(MINUTE).await;
        settle().await;
        assert_eq!(*seen.made.borrow(), ["a:2"]);
    });
}

// ---------- forgetting what waits ----------

#[test]
fn forgetting_what_waits_lets_passes_start_again_after_one_that_was_stopped_because_nothing_could_be_read() {
    run(async {
        let seen = Seen::new();
        let queue = ReadingQueue::new(
            &[A, B],
            options(5, reading(&seen, |seen, _, _| async move { if seen.count() == 1 { Err(Error::new("held")) } else { Ok(()) } })).halts(|_| true),
        );
        queue.add(1, A);
        settle().await;
        queue.clear();
        queue.add(2, A);
        settle().await;
        assert_eq!(seen.tries.get(), 2);
        assert_eq!(queue.size(), 0);
    });
}

#[test]
fn forgetting_what_waits_empties_every_list_and_takes_back_the_look() {
    run(async {
        let queue = queue_of(|_, _| async { Err(busy()) });
        queue.add(1, A);
        queue.add(2, B);
        settle().await;
        assert_eq!(queue.size(), 2);
        assert_eq!(looks(&queue), 1);
        queue.clear();
        assert_eq!(queue.size(), 0);
        assert_eq!(looks(&queue), 0);
        // ...and a look can be set again afterwards
        queue.add(1, A);
        settle().await;
        assert_eq!(looks(&queue), 1);
    });
}

#[test]
fn forgetting_what_waits_while_a_reading_is_under_way_keeps_nothing_of_that_reading_not_its_failure_and_no_look_for_it() {
    run(async {
        let seen = Seen::new();
        let queue = queue_of(reading(&seen, |seen, _, _| async move {
            seen.count();
            seen.gate.wait().await;
            Err(Error::new("its own"))
        }));
        queue.add(1, A);
        settle().await;
        queue.clear();
        seen.gate.open();
        settle().await;
        assert_eq!(queue.size(), 0);
        assert_eq!(looks(&queue), 0);
        // Asked for again it is tried at once, not held back by the failure that was forgotten
        queue.add(1, A);
        settle().await;
        assert_eq!(seen.tries.get(), 2);
    });
}

#[test]
fn forgetting_what_waits_while_a_reading_is_under_way_that_then_throws_something_that_is_no_error_keeps_nothing_of_it_either() {
    run(async {
        let seen = Seen::new();
        let queue = queue_of(reading(&seen, |seen, _, _| async move {
            seen.count();
            seen.gate.wait().await;
            std::panic::panic_any(7_u8)
        }));
        queue.add(1, A);
        settle().await;
        queue.clear();
        seen.gate.open();
        settle().await;
        assert_eq!(queue.size(), 0);
        assert_eq!(looks(&queue), 0);
        assert!(warned().is_empty());
        queue.add(1, A);
        settle().await;
        assert_eq!(seen.tries.get(), 2);
    });
}

#[test]
fn forgetting_what_waits_forgets_the_failures_counted_so_far() {
    run(async {
        let seen = Seen::new();
        let queue = queue_of(reading(&seen, |seen, _, _| async move {
            seen.count();
            Err(Error::new("its own"))
        }));
        queue.add(1, A);
        settle().await;
        rt::advance(MINUTE).await;
        settle().await;
        assert_eq!(seen.tries.get(), 2);
        queue.clear();
        // Two more failures after the two forgotten ones: it still waits
        queue.add(1, A);
        settle().await;
        rt::advance(MINUTE).await;
        settle().await;
        assert_eq!(seen.tries.get(), 4);
        assert_eq!(queue.size(), 1);
        assert!(warned().is_empty());
    });
}

// ---------- a reading's place in the line ----------

#[test]
fn a_readings_place_in_the_line_is_how_many_of_its_kind_are_before_it_the_one_being_made_among_them_the_same_however_often_it_is_asked_for() {
    run(async {
        let seen = Seen::new();
        let queue = queue_of(reading(&seen, |seen, id, _| async move {
            if id == 1 {
                seen.gate.wait().await;
            }
            Ok(())
        }));
        assert_eq!(queue.add(1, A), Some(0));
        assert_eq!(queue.add(2, A), Some(1));
        assert_eq!(queue.add(3, A), Some(2));
        assert_eq!(queue.add(2, A), Some(1));
        // Another kind has a line of its own
        assert_eq!(queue.add(7, B), Some(0));
        seen.gate.open();
        queue.idle().await;
        assert_eq!(queue.size(), 0);
    });
}

#[test]
fn a_readings_place_in_the_line_is_none_for_one_that_was_not_taken_because_the_line_is_full() {
    run(async {
        let seen = Seen::new();
        let queue = queue_up_to(
            2,
            reading(&seen, |seen, id, _| async move {
                if id == 1 {
                    seen.gate.wait().await;
                }
                Ok(())
            }),
        );
        assert_eq!([queue.add(1, A), queue.add(2, A), queue.add(3, A)], [Some(0), Some(1), None]);
        // One that waits already keeps its place, full or not
        assert_eq!(queue.add(2, A), Some(1));
        seen.gate.open();
        queue.idle().await;
        // With room again, it is taken
        assert_eq!(queue.size(), 0);
        assert_eq!(queue.add(3, A), Some(0));
        queue.idle().await;
    });
}

// ---------- waiting until nothing is being read ----------

#[test]
fn waiting_until_nothing_is_being_read_ends_at_once_when_nothing_is() {
    run(async {
        let queue = queue_of(|_, _| async { Ok(()) });
        assert!(queue.idle().now_or_never().is_some());
        queue.idle().await;
    });
}

#[test]
fn waiting_until_nothing_is_being_read_ends_only_when_the_pass_has_ended_and_the_pass_that_follows_it_for_what_arrived_behind_it() {
    run(async {
        let seen = Seen::new();
        let queue = queue_of(reading(&seen, |seen, id, kind| async move {
            seen.make(id, kind);
            if kind == B {
                seen.gate.wait().await;
            }
            if id == 9 {
                seen.late.wait().await;
            }
            Ok(())
        }));
        queue.add(1, B);
        let waiting = queue.clone();
        let idle = rt::Promise::new(async move { waiting.idle().await });
        settle().await;
        assert!(!idle.is_settled());
        // Arrives for a kind the pass has been through: read by a pass that follows
        queue.add(9, A);
        seen.gate.open();
        settle().await;
        assert_eq!(*seen.made.borrow(), ["b:1", "a:9"]);
        assert!(!idle.is_settled());
        seen.late.open();
        settle().await;
        assert!(idle.is_settled());
        assert_eq!(queue.size(), 0);
    });
}

#[test]
fn waiting_until_nothing_is_being_read_does_not_wait_for_what_can_only_be_read_at_a_later_look() {
    run(async {
        let queue = queue_of(|_, _| async { Err(busy()) });
        queue.add(1, A);
        let started = clock::now_ms();
        queue.idle().await;
        assert_eq!(queue.size(), 1);
        // The look is still to come
        assert_eq!((looks(&queue), clock::now_ms() - started), (1, 0));
    });
}

// ---------- beyond the Jest tests ----------

#[test]
fn the_first_reading_of_a_pass_is_started_inside_the_call_that_queued_it_and_the_others_when_their_turn_comes() {
    run(async {
        let seen = Seen::new();
        let noted = seen.clone();
        // As the queue is used: the reading starts when it is asked for, not when it is first waited for
        let queue = queue_of(move |id, kind| {
            noted.try_it(id, kind);
            let gate = noted.gate.wait();
            async move {
                gate.await;
                Ok(())
            }
        });
        assert!(seen.tried.borrow().is_empty());
        queue.add(1, A);
        assert_eq!(*seen.tried.borrow(), ["a:1"]);
        queue.add(2, A);
        queue.add(3, B);
        assert_eq!(*seen.tried.borrow(), ["a:1"]);
        seen.gate.open();
        queue.idle().await;
        assert_eq!(*seen.tried.borrow(), ["a:1", "a:2", "b:3"]);
        assert_eq!(drains(&queue), 1);
    });
}

#[test]
fn a_pass_that_finds_nothing_to_read_has_ended_when_the_call_that_asked_for_it_returns() {
    run(async {
        let seen = Seen::new();
        let queue = queue_of(reading(&seen, |seen, _, _| async move {
            seen.count();
            Err(Error::new("its own"))
        }));
        queue.add(1, A);
        queue.idle().await;
        assert_eq!(seen.tries.get(), 1);
        // It sits out the passes until its look: a pass asked for now has nothing to read
        assert_eq!(queue.add(1, A), Some(0));
        assert!(queue.idle().now_or_never().is_some());
        assert_eq!((seen.tries.get(), looks(&queue), drains(&queue)), (1, 1, 2));
    });
}

#[test]
fn a_reading_that_panics_has_failed_for_a_reason_of_its_own_and_what_the_panic_said_is_the_reason() {
    run(async {
        let seen = Seen::new();
        let queue = queue_of(reading(&seen, |seen, id, kind| async move {
            // One the moment it is asked for, one after it has waited
            assert!(id != 1, "row {id} cannot be read");
            if id == 2 {
                seen.gate.wait().await;
                panic!("gone while it was read");
            }
            seen.make(id, kind);
            Ok(())
        }));
        // The panic does not reach the one who asked
        assert_eq!(queue.add(1, A), Some(0));
        assert_eq!(queue.add(2, A), Some(1));
        assert_eq!(queue.add(3, B), Some(0));
        seen.gate.open();
        settle().await;
        // Both stay queued, and the reading behind them was made
        assert_eq!(*seen.made.borrow(), ["b:3"]);
        assert_eq!((queue.size(), looks(&queue)), (2, 1));
        assert!(warned().is_empty());
        for _ in 0..2 {
            rt::advance(MINUTE).await;
            settle().await;
        }
        assert_eq!(queue.size(), 0);
        assert_eq!(
            warned(),
            [
                "Queued things of perfume 1 (a) failed 3 times running and are dropped: row 1 cannot be read",
                "Queued things of perfume 2 (a) failed 3 times running and are dropped: gone while it was read",
            ]
        );
    });
}

#[test]
fn a_rule_for_what_halts_that_itself_fails_breaks_the_pass_off_what_waits_is_taken_up_at_the_next_look() {
    run(async {
        let seen = Seen::new();
        seen.stuck.set(true);
        let queue = ReadingQueue::new(
            &[A, B],
            options(
                5,
                reading(&seen, |seen, id, kind| async move {
                    seen.try_it(id, kind);
                    if seen.stuck.get() { Err(Error::new("held")) } else { Ok(()) }
                }),
            )
            .halts(|err| panic!("the rule broke on: {err}")),
        );
        queue.add(1, A);
        queue.add(2, B);
        settle().await;
        assert_eq!(*seen.tried.borrow(), ["a:1"]);
        assert_eq!((queue.size(), looks(&queue)), (2, 1));
        assert_eq!(warned(), ["Reading queued things failed: the rule broke on: held"]);
        // Nothing was counted against the reading it happened to
        seen.stuck.set(false);
        rt::advance(MINUTE).await;
        settle().await;
        assert_eq!(*seen.tried.borrow(), ["a:1", "a:1", "b:2"]);
        assert_eq!((queue.size(), looks(&queue)), (0, 0));
    });
}

#[test]
fn a_database_that_is_really_held_halts_the_readings_and_they_are_made_once_it_is_free() {
    run(async {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("fragscrape.db");
        let db = crate::database::initialize(path.to_str().unwrap()).unwrap();
        crate::catalog::catalog::init_catalog().unwrap();
        db.conn().busy_timeout(std::time::Duration::from_millis(1)).unwrap();
        let other = rusqlite::Connection::open(&path).unwrap();
        let seen = Seen::new();
        // A reading whose request is counted against its source's pace: a write
        let queue = halting(reading(&seen, |seen, id, kind| async move {
            seen.try_it(id, kind);
            crate::catalog::upstream::Pace::new("shops", Vec::new()).spend()?;
            seen.make(id, kind);
            Ok(())
        }));
        other.execute_batch("BEGIN IMMEDIATE").unwrap();
        queue.add(1, A);
        queue.add(2, B);
        settle().await;
        assert_eq!(*seen.tried.borrow(), ["a:1"]);
        assert_eq!((queue.size(), looks(&queue)), (2, 1));
        // Still held at the look: one try again
        rt::advance(MINUTE).await;
        settle().await;
        assert_eq!(*seen.tried.borrow(), ["a:1", "a:1"]);
        other.execute_batch("ROLLBACK").unwrap();
        rt::advance(MINUTE).await;
        settle().await;
        assert_eq!(*seen.made.borrow(), ["a:1", "b:2"]);
        assert_eq!(queue.size(), 0);
        assert!(warned().is_empty());
    });
}

#[test]
fn what_is_queued_after_the_lists_were_emptied_under_a_reading_is_all_read_by_the_pass_that_reading_belongs_to() {
    run(async {
        let seen = Seen::new();
        let queue = queue_of(reading(&seen, |seen, id, kind| async move {
            seen.try_it(id, kind);
            if id == 1 {
                return Err(Error::new("its own"));
            }
            if id == 2 {
                seen.gate.wait().await;
            }
            Ok(())
        }));
        // The pass is at the second of its kind (the first failed and stays) when everything is forgotten
        queue.add(1, A);
        queue.add(2, A);
        queue.add(3, A);
        settle().await;
        assert_eq!(*seen.tried.borrow(), ["a:1", "a:2"]);
        queue.clear();
        assert_eq!([queue.add(4, A), queue.add(5, A), queue.add(6, B)], [Some(0), Some(1), Some(0)]);
        seen.gate.open();
        settle().await;
        // From the first of them on, and not the third of before
        assert_eq!(*seen.tried.borrow(), ["a:1", "a:2", "a:4", "a:5", "b:6"]);
        // (The pass still sets the look it owed the one that failed before all was forgotten: it will find nothing)
        assert_eq!((queue.size(), looks(&queue), drains(&queue)), (0, 1, 1));
        rt::advance(MINUTE).await;
        assert_eq!((seen.tried.borrow().len(), looks(&queue)), (5, 0));
    });
}

#[test]
fn one_asked_for_again_while_its_forgotten_reading_is_under_way_is_that_reading_made_it_is_read_failed_it_has_failed_once() {
    run(async {
        let seen = Seen::new();
        let queue = queue_of(reading(&seen, |seen, id, _| async move {
            seen.count();
            seen.gate.wait().await;
            if id == 1 { Ok(()) } else { Err(Error::new("its own")) }
        }));
        queue.add(1, A);
        settle().await;
        queue.clear();
        assert_eq!(queue.add(1, A), Some(0));
        seen.gate.open();
        settle().await;
        // It was read meanwhile: it need not be read again
        assert_eq!((seen.tries.get(), queue.size(), looks(&queue)), (1, 0, 0));
        // One that fails: the failure is the new one's, which waits for its look, and has two tries left
        let seen = Seen::new();
        let queue = queue_of(reading(&seen, |seen, _, _| async move {
            seen.count();
            seen.gate.wait().await;
            Err(Error::new("its own"))
        }));
        queue.add(2, A);
        settle().await;
        queue.clear();
        queue.add(2, A);
        seen.gate.open();
        settle().await;
        assert_eq!((seen.tries.get(), queue.size(), looks(&queue)), (1, 1, 1));
        rt::advance(MINUTE).await;
        assert_eq!((seen.tries.get(), queue.size()), (2, 1));
        rt::advance(MINUTE).await;
        assert_eq!((seen.tries.get(), queue.size()), (3, 0));
        assert_eq!(warned(), ["Queued things of perfume 2 (a) failed 3 times running and are dropped: its own"]);
    });
}

#[test]
fn a_queue_goes_through_its_kinds_in_the_order_it_was_made_with_and_a_busy_kind_holds_up_neither_the_ones_before_it_nor_the_ones_after() {
    run(async {
        let seen = Seen::new();
        let queue = ReadingQueue::new(
            &[B, A],
            options(
                5,
                reading(&seen, |seen, id, kind| async move {
                    seen.try_it(id, kind);
                    if id == 1 {
                        seen.gate.wait().await;
                    }
                    if id == 9 { Err(busy()) } else { Ok(()) }
                }),
            ),
        );
        // The pass is at the last kind when more is asked for, of both
        queue.add(1, A);
        queue.add(9, B);
        queue.add(3, B);
        queue.add(4, A);
        seen.gate.open();
        settle().await;
        // What came for the kind it was at is read by it; the other kind by the pass that follows, as far as its busy first
        assert_eq!(*seen.tried.borrow(), ["a:1", "a:4", "b:9"]);
        assert_eq!((queue.size(), looks(&queue), follows(&queue)), (2, 1, 1));
        seen.tried.borrow_mut().clear();
        queue.add(5, A);
        settle().await;
        // A pass from the start: the kind the queue was made with first, then the other, whatever the first could not read
        assert_eq!(*seen.tried.borrow(), ["b:9", "a:5"]);
        assert_eq!((queue.size(), looks(&queue)), (2, 1));
    });
}

#[test]
#[should_panic(expected = "a queue is asked for the kinds it was made with")]
fn a_kind_the_queue_was_not_made_with_is_a_mistake_of_whoever_asks() {
    run(async {
        let queue = ReadingQueue::new(&[A], options(5, |_, _| async { Ok(()) }));
        assert_eq!(queue.add(1, A), Some(0));
        queue.add(1, B);
    });
}

#[test]
fn a_place_in_the_line_moves_up_as_the_readings_before_it_are_made_and_one_that_failed_still_stands_in_it() {
    run(async {
        let seen = Seen::new();
        let queue = queue_up_to(
            3,
            reading(&seen, |seen, id, _| async move {
                match id {
                    1 => seen.gate.wait().await,
                    2 => seen.late.wait().await,
                    7 => return Err(Error::new("its own")),
                    _ => {}
                }
                Ok(())
            }),
        );
        assert_eq!([queue.add(1, A), queue.add(2, A), queue.add(3, A), queue.add(4, A)], [Some(0), Some(1), Some(2), None]);
        seen.gate.open();
        settle().await;
        // The first is made; the second is being made
        assert_eq!([queue.add(3, A), queue.add(2, A), queue.add(4, A), queue.add(5, A)], [Some(1), Some(0), Some(2), None]);
        assert_eq!(queue.size(), 3);
        seen.late.open();
        queue.idle().await;
        assert_eq!(queue.size(), 0);
        // One that failed waits for its look at the head of its line, and counts in it
        assert_eq!(queue.add(7, B), Some(0));
        queue.idle().await;
        assert_eq!([queue.add(8, B), queue.add(7, B)], [Some(1), Some(0)]);
        queue.idle().await;
        assert_eq!((queue.size(), queue.add(9, B)), (1, Some(1)));
    });
}

#[test]
fn however_many_arrive_behind_a_pass_one_pass_follows_it_and_reads_them_all() {
    run(async {
        let seen = Seen::new();
        let queue = queue_of(reading(&seen, |seen, id, kind| async move {
            seen.try_it(id, kind);
            if id == 1 {
                seen.gate.wait().await;
            }
            Ok(())
        }));
        queue.add(1, B);
        for id in 2..=4 {
            queue.add(id, A);
        }
        seen.gate.open();
        queue.idle().await;
        assert_eq!(*seen.tried.borrow(), ["b:1", "a:2", "a:3", "a:4"]);
        assert_eq!((follows(&queue), drains(&queue), queue.size()), (1, 2, 0));
    });
}

#[test]
fn everyone_who_waits_until_nothing_is_being_read_goes_on_when_that_is_so_and_no_time_passes_for_it() {
    run(async {
        let seen = Seen::new();
        let queue = queue_of(reading(&seen, |seen, id, _| async move {
            if id == 1 {
                seen.gate.wait().await;
            }
            Ok(())
        }));
        let started = clock::now_ms();
        queue.add(1, B);
        queue.add(2, A);
        let waiting: Vec<rt::Promise<()>> = (0..3)
            .map(|_| {
                let queue = queue.clone();
                rt::Promise::new(async move { queue.idle().await })
            })
            .collect();
        settle().await;
        assert!(waiting.iter().all(|idle| !idle.is_settled()));
        seen.gate.open();
        for idle in waiting {
            idle.await;
        }
        assert_eq!((queue.size(), clock::now_ms() - started), (0, 0));
        // A clone is the same queue
        let same = queue.clone();
        same.add(1, B);
        assert_eq!(queue.size(), 1);
        queue.idle().await;
        assert_eq!(same.size(), 0);
    });
}

#[test]
fn a_queue_looks_again_after_the_time_it_was_given_and_calls_what_it_reads_what_it_was_told() {
    run(async {
        let seen = Seen::new();
        let queue = ReadingQueue::new(
            &[A],
            ReadingQueueOptions::new(
                "shop offers",
                1,
                5_000,
                reading(&seen, |seen, _, _| async move {
                    seen.count();
                    Err(Error::new("gone"))
                }),
            ),
        );
        queue.add(7, A);
        queue.idle().await;
        rt::advance(4_999).await;
        assert_eq!(seen.tries.get(), 1);
        rt::advance(1).await;
        assert_eq!(seen.tries.get(), 2);
        rt::advance(5_000).await;
        assert_eq!(warned(), ["Queued shop offers of perfume 7 (a) failed 3 times running and are dropped: gone"]);
    });
}

#[test]
fn a_look_that_comes_when_everything_was_read_meanwhile_finds_nothing_and_sets_no_other() {
    run(async {
        let seen = Seen::new();
        seen.stuck.set(true);
        let queue = queue_of(reading(&seen, |seen, id, kind| async move {
            seen.try_it(id, kind);
            if seen.stuck.get() { Err(busy()) } else { Ok(()) }
        }));
        queue.add(1, A);
        settle().await;
        assert_eq!(looks(&queue), 1);
        // Free again before the look: the next arrival's pass reads what waited, too
        seen.stuck.set(false);
        queue.add(2, A);
        settle().await;
        assert_eq!(*seen.tried.borrow(), ["a:1", "a:1", "a:2"]);
        // The look stays set: it is one timer, and nothing depends on it
        assert_eq!((queue.size(), looks(&queue)), (0, 1));
        rt::advance(MINUTE).await;
        assert_eq!((seen.tried.borrow().len(), looks(&queue), drains(&queue)), (3, 0, 3));
    });
}
