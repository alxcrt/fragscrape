//! Readings that wait to be made as background work: what a market's shops ask for a
//! perfume, say. They are kept in lists, one per kind (a market), each with its own limit,
//! so that a kind that cannot be read for a day does not crowd out another's.
//!
//! One pass at a time goes through what waits, kind by kind. A reading may end in one of
//! three ways besides being made:
//! - It cannot be made now (the source's pace limit is reached, or the way to it rests: a
//!   source-busy failure). That ends the pass for its kind only: what is left of that kind
//!   stays queued, and the other kinds are still read.
//! - Nothing can be read now, of any kind (`halts`: the database is locked). That ends
//!   the pass, and no other is started before the next look, whatever is queued
//!   meanwhile: trying another reading would only wait on the same lock again.
//! - It fails for a reason of its own (a stored row that cannot be read). It is passed
//!   over, and the readings behind it are made all the same. It stays queued and sits out
//!   every pass until a look has come that was set after it failed, so it is tried again
//!   a look's length later at the earliest, however many passes other readings start
//!   meanwhile. One that fails so three times running is dropped, with a warning, and
//!   waits to be asked for again. Without this a single reading that always fails would
//!   end every pass where it stands, for every kind after it too.
//!
//! Whenever something is left for later, one look is set (never more than one waits). And
//! what is queued, while a pass is running, for a kind the pass has already been through
//! is read by another pass right after it, from the event loop and never from inside the
//! pass.
//!
//! The lists are kept in memory: after a restart a reading is queued again when its
//! answer is next asked for.

use std::any::Any;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::fmt;
use std::future::Future;
use std::panic::AssertUnwindSafe;
use std::rc::Rc;

use futures::FutureExt;
use futures::future::LocalBoxFuture;
use indexmap::IndexSet;

use crate::errors::{Error, Result};
use crate::{logger, rt};

/// A reading that fails this often running, for a reason of its own, is dropped
const GIVEN_UP: u32 = 3;

/// What the readings of a queue are told apart by (a market): each kind has a list of its
/// own. Its name is what the log calls it.
pub trait Kind: Copy + PartialEq + fmt::Display + 'static {}

impl<T: Copy + PartialEq + fmt::Display + 'static> Kind for T {}

/// Makes one reading; see [`ReadingQueueOptions::read`].
pub type Read<K> = Box<dyn Fn(i64, K) -> LocalBoxFuture<'static, Result<()>>>;

/// Whether a failure says that nothing can be read just now; see [`ReadingQueueOptions::halts`].
pub type Halts = Box<dyn Fn(&Error) -> bool>;

/// What a queue reads, and how.
pub struct ReadingQueueOptions<K> {
    /// What is read, for the log ("shop offers")
    pub what: String,
    /// How many readings wait per kind at most; more are not taken
    pub max: usize,
    /// The queue looks again this long after a reading could not be made
    pub retry_ms: u64,
    /// Make one reading, if it is still needed (it may have been made meanwhile). Fails as
    /// source-busy when it cannot be made now; any other failure is the reading's own,
    /// unless it `halts`. The reading starts when this is called; the first of a pass is
    /// started inside the [`ReadingQueue::add`] that starts the pass.
    pub read: Read<K>,
    /// Whether a failure says that nothing can be read just now, of any kind
    pub halts: Option<Halts>,
}

impl<K: Kind> ReadingQueueOptions<K> {
    /// The options every queue has; [`ReadingQueueOptions::halts`] adds the rule for failures
    /// that stop every reading alike.
    pub fn new<F, Fut>(what: impl Into<String>, max: usize, retry_ms: u64, read: F) -> Self
    where
        F: Fn(i64, K) -> Fut + 'static,
        Fut: Future<Output = Result<()>> + 'static,
    {
        Self { what: what.into(), max, retry_ms, read: Box::new(move |id, kind| read(id, kind).boxed_local()), halts: None }
    }

    /// A failure `halts` says yes to ends the pass: nothing is read before the next look.
    #[must_use]
    pub fn halts(mut self, halts: impl Fn(&Error) -> bool + 'static) -> Self {
        self.halts = Some(Box::new(halts));
        self
    }
}

/// A reading that failed for a reason of its own: how often running, and how many looks it
/// still sits out. Counting looks needs no clock: it is tried again by the first look that
/// was set after it failed, a look's length on.
#[derive(Clone, Copy)]
struct Failed {
    times: u32,
    looks: u8,
}

/// The readings of one kind that wait, in the order they came.
struct List<K> {
    kind: K,
    ids: IndexSet<i64>,
    failures: HashMap<i64, Failed>,
    /// The running pass has been through this kind already
    done: bool,
}

struct Inner<K: Kind> {
    options: ReadingQueueOptions<K>,
    lists: RefCell<Vec<List<K>>>,
    draining: Cell<bool>,
    /// Something was queued, while a pass was running, for a kind it had been through
    arrived: Cell<bool>,
    /// The last pass found that nothing can be read now: none is started before the look
    halted: Cell<bool>,
    /// A pass is set to follow the one that just ended
    following: Cell<bool>,
    /// The one look that is due after something could not be read: never more than one waits
    look: RefCell<Option<rt::Timer>>,
    /// How often the lists were emptied ([`ReadingQueue::clear`]): a pass whose reading was
    /// under way meanwhile goes on with what was queued since
    cleared: Cell<u64>,
    /// Those who wait until nothing is being read ([`ReadingQueue::idle`])
    idlers: RefCell<Vec<rt::Resolve<()>>>,
    /// For tests: the looks that were set and have neither come nor been taken back
    looks: Cell<usize>,
    /// For tests: how often a pass was asked for, whether or not one started
    drains: Cell<usize>,
    /// For tests: how many passes were set to follow another
    follows: Cell<usize>,
}

/// Readings that wait to be made in the background, in one list per kind. Clones are the
/// same queue.
pub struct ReadingQueue<K: Kind> {
    inner: Rc<Inner<K>>,
}

impl<K: Kind> Clone for ReadingQueue<K> {
    fn clone(&self) -> Self {
        Self { inner: self.inner.clone() }
    }
}

#[cfg(test)]
thread_local! {
    /// For tests: what was set for the next turn of the event loop is kept here until the
    /// test turns it
    static HELD_TURNS: RefCell<Option<Vec<Box<dyn FnOnce()>>>> = const { RefCell::new(None) };
}

/// Call `f` at the next turn of the event loop, when what is ready now has run (`setImmediate`).
fn at_next_turn(f: impl FnOnce() + 'static) {
    #[cfg(test)]
    let f = {
        let mut f = Some(f);
        HELD_TURNS.with_borrow_mut(|held| {
            if let Some(held) = held
                && let Some(f) = f.take()
            {
                held.push(Box::new(f));
            }
        });
        let Some(f) = f else { return };
        f
    };
    rt::spawn(async move {
        rt::immediate().await;
        f();
    });
}

/// What a panic said.
fn said(panic: &(dyn Any + Send)) -> String {
    panic.downcast_ref::<&str>().map(|text| (*text).to_owned()).or_else(|| panic.downcast_ref::<String>().cloned()).unwrap_or_else(|| "panic".to_owned())
}

impl<K: Kind> ReadingQueue<K> {
    /// A queue with a list for each of `kinds`, gone through in this order.
    pub fn new(kinds: &[K], options: ReadingQueueOptions<K>) -> Self {
        Self {
            inner: Rc::new(Inner {
                options,
                lists: RefCell::new(kinds.iter().map(|&kind| List { kind, ids: IndexSet::new(), failures: HashMap::new(), done: false }).collect()),
                draining: Cell::new(false),
                arrived: Cell::new(false),
                halted: Cell::new(false),
                following: Cell::new(false),
                look: RefCell::new(None),
                cleared: Cell::new(0),
                idlers: RefCell::new(Vec::new()),
                looks: Cell::new(0),
                drains: Cell::new(0),
                follows: Cell::new(0),
            }),
        }
    }

    /// Queue a reading (once, however often it is asked for), and start reading. Answers how
    /// many readings of its kind are before it in the line, the one being made among them;
    /// `None` when the line is full and it was not taken.
    ///
    /// # Panics
    /// For a kind the queue was not made with.
    pub fn add(&self, id: i64, kind: K) -> Option<usize> {
        let queue = &self.inner;
        let (before, behind) = {
            let mut lists = queue.lists.borrow_mut();
            let list = lists.iter_mut().find(|list| list.kind == kind).expect("a queue is asked for the kinds it was made with");
            if list.ids.len() < queue.options.max {
                list.ids.insert(id);
            }
            (list.ids.get_index_of(&id), list.done)
        };
        // A running pass reads what is queued for a kind it has yet to go through, or is at;
        // what comes for a kind behind it needs another pass
        if queue.draining.get() {
            if behind {
                queue.arrived.set(true);
            }
        } else {
            queue.drain();
        }
        before
    }

    /// Ends once no pass is running and none is set to follow it. What is still queued
    /// then waits for its look. For a caller that must not go on with a reading in flight:
    /// a test must not end so.
    pub async fn idle(&self) {
        while self.inner.draining.get() || self.inner.following.get() {
            let (wake, woken) = rt::deferred();
            self.inner.idlers.borrow_mut().push(wake);
            woken.await;
        }
    }

    /// How many readings wait, over all kinds
    pub fn size(&self) -> usize {
        self.inner.lists.borrow().iter().map(|list| list.ids.len()).sum()
    }

    /// For tests: forget what waits, and the look set for it.
    pub fn clear(&self) {
        let queue = &self.inner;
        for list in queue.lists.borrow_mut().iter_mut() {
            list.ids.clear();
            list.failures.clear();
        }
        if let Some(look) = queue.look.take() {
            look.clear();
            queue.looks.set(queue.looks.get() - 1);
        }
        queue.halted.set(false);
        queue.cleared.set(queue.cleared.get() + 1);
    }
}

impl<K: Kind> Inner<K> {
    /// A look has come: every failed reading has one look fewer to sit out.
    fn looked(self: &Rc<Self>) {
        self.look.take();
        self.looks.set(self.looks.get() - 1);
        self.halted.set(false);
        for list in self.lists.borrow_mut().iter_mut() {
            for failed in list.failures.values_mut() {
                failed.looks = failed.looks.saturating_sub(1);
            }
        }
        self.drain();
    }

    /// One pass over what waits. None beside a pass that is running; and none at all after a
    /// halt until the look has come, whoever asks: an arrival, or a pass that was set to
    /// follow another before the halt.
    ///
    /// The pass goes as far as its first reading at once: that reading is under way when
    /// this returns. A pass that finds nothing to read has ended by then.
    fn drain(self: &Rc<Self>) {
        self.drains.set(self.drains.get() + 1);
        if self.draining.get() || self.halted.get() {
            return;
        }
        self.draining.set(true);
        for list in self.lists.borrow_mut().iter_mut() {
            list.done = false;
        }
        let mut pass = Pass { queue: self.clone(), list: 0, pos: 0, cleared: 0, later: false, finished: false };
        match pass.next() {
            Some(first) => rt::spawn(pass.run(first)),
            None => pass.finished = true,
        }
    }

    /// Something changed for those who wait until nothing is being read.
    fn wake_idlers(&self) {
        for wake in self.idlers.take() {
            wake.resolve(());
        }
    }
}

/// A reading that has been started.
struct Started {
    id: i64,
    /// How often it had failed running before this try
    times: u32,
    reading: LocalBoxFuture<'static, Result<()>>,
}

/// A pass over what waits, and where it is. When it is dropped, however it ended, the
/// queue is free for the next pass, and what is left for later has its look.
struct Pass<K: Kind> {
    queue: Rc<Inner<K>>,
    /// The list the pass is at
    list: usize,
    /// How many readings of that list lie before the one the pass comes to next
    pos: usize,
    /// How often the lists had been emptied when the reading under way was started
    cleared: u64,
    /// Something is left that only a later look can read
    later: bool,
    /// The pass ended in order: it went through every list, or was halted. Not so when it broke off
    finished: bool,
}

impl<K: Kind> Pass<K> {
    /// Go on to the next reading that is to be made now, and start it. `None` when the pass
    /// has been through every list.
    fn next(&mut self) -> Option<Started> {
        let queue = self.queue.clone();
        loop {
            let (id, kind, times) = {
                let mut lists = queue.lists.borrow_mut();
                let list = lists.get_mut(self.list)?;
                let Some(&id) = list.ids.get_index(self.pos) else {
                    list.done = true;
                    self.list += 1;
                    self.pos = 0;
                    continue;
                };
                let failed = list.failures.get(&id);
                if failed.is_some_and(|failed| failed.looks > 0) {
                    // It failed a moment ago: not again before its look, whoever started this pass
                    self.later = true;
                    self.pos += 1;
                    continue;
                }
                (id, list.kind, failed.map_or(0, |failed| failed.times))
            };
            self.cleared = queue.cleared.get();
            // A reading that panics has failed, as one that fails in any other way
            let reading = std::panic::catch_unwind(AssertUnwindSafe(|| (queue.options.read)(id, kind)))
                .unwrap_or_else(|panic| futures::future::ready(Err(Error::new(said(&*panic)))).boxed_local());
            return Some(Started { id, times, reading });
        }
    }

    /// What the end of the reading of `id` means for the lists and for the pass. False when
    /// the pass ends here: nothing can be read now.
    fn after(&mut self, id: i64, times: u32, outcome: Result<()>) -> bool {
        let queue = self.queue.clone();
        let drop_it = || {
            let mut lists = queue.lists.borrow_mut();
            lists[self.list].failures.remove(&id);
            lists[self.list].ids.shift_remove(&id);
        };
        match outcome {
            Ok(()) => drop_it(),
            // Forgotten while it was being read (clear): nothing is kept of it
            Err(_) if !queue.lists.borrow()[self.list].ids.contains(&id) => {}
            Err(err) if queue.options.halts.as_ref().is_some_and(|halts| halts(&err)) => {
                // Nothing can be read now: everything stays queued for the look
                self.later = true;
                queue.halted.set(true);
                return false;
            }
            Err(err) if err.is_source_busy() => {
                // This kind cannot be read now: its readings stay queued, and the next kind's are read
                self.later = true;
                queue.lists.borrow_mut()[self.list].done = true;
                self.list += 1;
                self.pos = 0;
                return true;
            }
            Err(err) => {
                let times = times + 1;
                if times < GIVEN_UP {
                    // Its own failure: it waits for a look set from now on (one that is already
                    // due would come too soon), and the ones behind it are read
                    let looks = if queue.look.borrow().is_some() { 2 } else { 1 };
                    queue.lists.borrow_mut()[self.list].failures.insert(id, Failed { times, looks });
                    self.later = true;
                } else {
                    // Out of the lists first: nothing that goes wrong in saying so can keep it queued
                    let kind = queue.lists.borrow()[self.list].kind;
                    drop_it();
                    logger::warn(format!("Queued {} of perfume {id} ({kind}) failed {times} times running and are dropped: {err}", queue.options.what));
                }
            }
        }
        if queue.cleared.get() != self.cleared {
            // The lists were emptied while it was being read: what was queued since is all to come
            self.pos = 0;
        } else if queue.lists.borrow()[self.list].ids.get_index(self.pos) == Some(&id) {
            // It stays queued: on to the one behind it
            self.pos += 1;
        }
        true
    }

    /// The pass from its first reading on, to its end.
    async fn run(mut self, first: Started) {
        match AssertUnwindSafe(self.readings(first)).catch_unwind().await {
            Ok(()) => self.finished = true,
            Err(panic) => self.broke_off(&*panic),
        }
    }

    async fn readings(&mut self, first: Started) {
        let mut started = Some(first);
        while let Some(Started { id, times, reading }) = started {
            let outcome = AssertUnwindSafe(reading).catch_unwind().await.unwrap_or_else(|panic| Err(Error::new(said(&*panic))));
            if !self.after(id, times, outcome) {
                return;
            }
            started = self.next();
        }
    }

    /// The pass ended in something that should not happen (a panic): it is said, and what is
    /// left waits for the look.
    fn broke_off(&self, panic: &(dyn Any + Send)) {
        logger::warn(format!("Reading queued {} failed: {}", self.queue.options.what, said(panic)));
    }
}

impl<K: Kind> Drop for Pass<K> {
    fn drop(&mut self) {
        let queue = &self.queue;
        queue.draining.set(false);
        let arrived = queue.arrived.replace(false);
        if (self.later || !self.finished) && queue.look.borrow().is_none() {
            // Something waits, or the pass broke off: a while on, never at once
            let looking = queue.clone();
            *queue.look.borrow_mut() = Some(rt::set_timeout(queue.options.retry_ms, move || looking.looked()));
            queue.looks.set(queue.looks.get() + 1);
        }
        // Queued while this pass was reading, for a kind it had been through: read next, from
        // the event loop and not from inside this pass. (Not after a pass that broke off:
        // what is left then waits for the look. After a halt no pass starts.)
        if self.finished && arrived {
            queue.following.set(true);
            queue.follows.set(queue.follows.get() + 1);
            let next = queue.clone();
            at_next_turn(move || {
                next.following.set(false);
                next.drain();
                next.wake_idlers();
            });
        }
        queue.wake_idlers();
    }
}

#[cfg(test)]
#[path = "readings_test.rs"]
mod tests;
