/**
 * A clock and timers that stand still until they are moved, for the replays of the web
 * price search (tools/golden/web_pages.cjs, web_prices.cjs): `Date.now` and `setTimeout`
 * are replaced for the whole process once this is loaded, so load it last.
 *
 * A timer ends as Node's do: at the first whole millisecond that is not too early, one
 * millisecond at least, and those of one moment in the order they were set. Between two
 * timers everything that can run without the clock moving runs (the microtask queue is
 * emptied), as it does in Node.
 */
const T0 = 1_800_000_000_000;
let now = T0;
let timers = [];
let order = 0;
const immediate = setImmediate;

Date.now = () => now;
global.setTimeout = (run, ms, ...args) => {
  let after = Number(ms);
  if (!(after >= 1 && after <= 2147483647)) after = 1;
  const timer = { at: now + Math.ceil(after), order: order++, run: () => run(...args) };
  timers.push(timer);
  return timer;
};
global.clearTimeout = (timer) => { timers = timers.filter((other) => other !== timer); };

/** Everything that can run without the clock moving has run */
const settle = () => new Promise((done) => immediate(done));

/** Fire the timer that is due first; false when there is none */
function fire(until = Infinity) {
  timers.sort((a, b) => a.at - b.at || a.order - b.order);
  if (!timers.length || timers[0].at > until) return false;
  const timer = timers.shift();
  now = Math.max(now, timer.at);
  timer.run();
  return true;
}

/** Run `work` to its end, the clock jumping to each next timer when nothing else is left to do. */
async function until(work) {
  let ended = null;
  work().then((value) => { ended = { value }; }, (error) => { ended = { error }; });
  for (;;) {
    await settle();
    if (ended) return ended;
    if (!fire()) throw new Error('the work waits for nothing that will happen');
  }
}

/** Move the clock on by `ms`, firing what falls due on the way. */
async function wait(ms) {
  const end = now + ms;
  await settle();
  while (fire(end)) await settle();
  now = end;
}

module.exports = { T0, now: () => now, until, wait, pending: () => timers.length, set: (ms) => { now = ms; timers = []; } };
