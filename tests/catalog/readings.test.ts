/** The queue of background readings by itself: what is read when, what stays, what is dropped. */
jest.mock('../../src/database/database', () => ({ __esModule: true, default: { getDb: () => { throw new Error('no database here'); } } }));

import { ReadingQueue } from '../../src/catalog/readings';
import { SourceBusyError } from '../../src/catalog/upstream';
import logger from '../../src/utils/logger';

type Kind = 'a' | 'b';
const MINUTE = 60 * 1000;
/** Let every pass that can run now run to its end (passes follow one another from the event loop) */
const settle = async () => { for (let i = 0; i < 30; i++) await new Promise((r) => setImmediate(r)); };
const queueOf = (read: (id: number, kind: Kind) => Promise<void>, max = 5) => new ReadingQueue<Kind>(['a', 'b'], { what: 'things', max, retryMs: MINUTE, read });
/** A reading that waits until it is let go */
const gate = () => {
  let open!: () => void;
  const wait = new Promise<void>((resolve) => { open = resolve; });
  return { wait, open };
};

let warned: jest.SpyInstance;
beforeEach(() => {
  jest.useFakeTimers({ doNotFake: ['nextTick', 'setImmediate', 'queueMicrotask'] });
  warned = jest.spyOn(logger, 'warn').mockImplementation(() => logger);
});
afterEach(() => {
  warned.mockRestore();
  jest.useRealTimers();
});

describe('readings that wait', () => {
  it('are made one at a time, kind by kind, each once, and then wait no longer', async () => {
    const made: string[] = [];
    let atOnce = 0, most = 0;
    const first = gate();
    const queue = queueOf(async (id, kind) => {
      most = Math.max(most, ++atOnce);
      if (made.length === 0) { made.push(`${kind}:${id}`); await first.wait; } else made.push(`${kind}:${id}`);
      atOnce -= 1;
    });
    queue.add(9, 'a');
    // While the first is being read: more of both kinds, one of them twice
    queue.add(1, 'b');
    queue.add(2, 'a');
    queue.add(2, 'a');
    queue.add(3, 'b');
    expect(queue.size()).toBe(4);
    expect(made).toEqual(['a:9']);
    first.open();
    await settle();
    expect(made).toEqual(['a:9', 'a:2', 'b:1', 'b:3']);
    expect(most).toBe(1);
    expect(queue.size()).toBe(0);
    expect(jest.getTimerCount()).toBe(0);
  });

  it('a look that comes while a pass is running starts no second pass beside it', async () => {
    const tried: string[] = [];
    let atOnce = 0, most = 0;
    const slow = gate();
    const queue = queueOf(async (id, kind) => {
      tried.push(`${kind}:${id}`);
      most = Math.max(most, ++atOnce);
      try {
        if (id === 1) throw new SourceBusyError();
        if (id === 2) await slow.wait;
      } finally {
        atOnce -= 1;
      }
    });
    // A look is due in a minute, for a reading that is busy
    queue.add(1, 'a');
    await settle();
    // Half a minute on a slow reading starts, and is still under way when the look comes
    await jest.advanceTimersByTimeAsync(MINUTE / 2);
    queue.add(2, 'b');
    await settle();
    expect(tried).toEqual(['a:1', 'a:1', 'b:2']);
    await jest.advanceTimersByTimeAsync(MINUTE / 2);
    await settle();
    expect(tried).toEqual(['a:1', 'a:1', 'b:2']);
    expect(most).toBe(1);
    // The pass ends: the busy one still waits, and gets a look of its own
    slow.open();
    await settle();
    expect(queue.size()).toBe(1);
    expect(jest.getTimerCount()).toBe(1);
    expect(most).toBe(1);
  });

  it('one queued for a kind the pass has been through is read next, with nobody asking again', async () => {
    const made: string[] = [];
    const queue = queueOf(async (id, kind) => {
      made.push(`${kind}:${id}`);
      // The reading of the second kind asks for one of the first
      if (kind === 'b' && id === 1) queue.add(7, 'a');
    });
    queue.add(1, 'b');
    await settle();
    expect(made).toEqual(['b:1', 'a:7']);
    expect(queue.size()).toBe(0);
  });

  it('take no more than the limit of a kind, and each kind has its own', async () => {
    const first = gate();
    const queue = queueOf(async () => first.wait, 3);
    for (let id = 1; id <= 6; id++) queue.add(id, 'a');
    expect(queue.size()).toBe(3);
    for (let id = 1; id <= 6; id++) queue.add(id, 'b');
    expect(queue.size()).toBe(6);
    first.open();
    await settle();
    expect(queue.size()).toBe(0);
  });
});

describe('a reading that cannot be made now', () => {
  it('ends the pass for its kind only: the rest of that kind waits, the other kind is read, and one look is set', async () => {
    const made: string[] = [];
    const tried: string[] = [];
    let busy = true;
    const queue = queueOf(async (id, kind) => {
      tried.push(`${kind}:${id}`);
      if (kind === 'a' && busy) throw new SourceBusyError();
      made.push(`${kind}:${id}`);
    });
    queue.add(1, 'a');
    queue.add(2, 'a');
    queue.add(3, 'b');
    await settle();
    expect(made).toEqual(['b:3']);
    // The second of the busy kind was not even tried
    expect(tried).toEqual(['a:1', 'b:3']);
    expect(queue.size()).toBe(2);
    expect(jest.getTimerCount()).toBe(1);
    // Asked for again and again meanwhile: still one look, and nothing dropped however often
    for (let i = 0; i < 10; i++) { queue.add(1, 'a'); await settle(); }
    expect(jest.getTimerCount()).toBe(1);
    expect(queue.size()).toBe(2);
    expect(warned).not.toHaveBeenCalled();
    // Not before the minute is over
    await jest.advanceTimersByTimeAsync(MINUTE - 1000);
    expect(made).toEqual(['b:3']);
    busy = false;
    await jest.advanceTimersByTimeAsync(1000);
    await settle();
    expect(made).toEqual(['b:3', 'a:1', 'a:2']);
    expect(queue.size()).toBe(0);
    expect(jest.getTimerCount()).toBe(0);
  });
});

describe('a failure that says nothing can be read just now (the database is locked)', () => {
  const locked = Object.assign(new Error('database is locked'), { code: 'SQLITE_BUSY' });
  const halting = (read: (id: number, kind: Kind) => Promise<void>) => new ReadingQueue<Kind>(['a', 'b'], {
    what: 'things', max: 5, retryMs: MINUTE, read, halts: (err) => (err as { code?: string }).code === 'SQLITE_BUSY',
  });

  it('ends the pass there: no other reading is tried, of any kind, and everything waits for the look', async () => {
    const tried: string[] = [];
    let held = true;
    const queue = halting(async (id, kind) => {
      tried.push(`${kind}:${id}`);
      if (held) throw locked;
    });
    queue.add(1, 'a');
    queue.add(2, 'a');
    queue.add(3, 'b');
    await settle();
    expect(tried).toEqual(['a:1']);
    expect(queue.size()).toBe(3);
    expect(jest.getTimerCount()).toBe(1);
    // A minute on the lock is still held: one more try, not three
    await jest.advanceTimersByTimeAsync(MINUTE);
    await settle();
    expect(tried).toEqual(['a:1', 'a:1']);
    held = false;
    await jest.advanceTimersByTimeAsync(MINUTE);
    await settle();
    expect(tried).toEqual(['a:1', 'a:1', 'a:1', 'a:2', 'b:3']);
    expect(queue.size()).toBe(0);
  });

  it('keeps every pass off until the look: what is asked for meanwhile is queued, and not tried against the lock', async () => {
    let tries = 0, held = true;
    const queue = halting(async () => { tries += 1; if (held) throw locked; });
    queue.add(1, 'a');
    await settle();
    expect(tries).toBe(1);
    for (let id = 2; id <= 5; id++) { queue.add(id, id % 2 ? 'a' : 'b'); await settle(); }
    expect(tries).toBe(1);
    expect(queue.size()).toBe(5);
    expect(jest.getTimerCount()).toBe(1);
    held = false;
    await jest.advanceTimersByTimeAsync(MINUTE);
    await settle();
    expect(tries).toBe(6);
    expect(queue.size()).toBe(0);
    // Passes start on arrival again
    queue.add(9, 'b');
    await settle();
    expect(tries).toBe(7);
  });

  it('that comes while something was queued behind the pass does not start another pass at once either', async () => {
    let tries = 0;
    const first = gate();
    const queue = halting(async (id) => { tries += 1; if (id === 2) await first.wait; if (id === 2 || tries > 2) throw locked; });
    // The pass is at the second kind when one of the first kind is asked for; then the lock shows
    queue.add(1, 'a');
    queue.add(2, 'b');
    await settle();
    queue.add(3, 'a');
    first.open();
    await settle();
    expect(tries).toBe(2);
    expect(queue.size()).toBe(2);
    expect(jest.getTimerCount()).toBe(1);
  });

  it('stops a pass that was set to follow another before the lock showed', async () => {
    const tried: string[] = [];
    const slow = gate();
    let held = false;
    const queue = halting(async (id, kind) => {
      tried.push(`${kind}:${id}`);
      if (id === 1) await slow.wait;
      if (held) throw locked;
    });
    // A pass is at the second kind when one of the first kind is asked for: another pass is to follow it
    queue.add(1, 'b');
    await settle();
    queue.add(2, 'a');
    slow.open();
    // The first pass ends (no turn of the event loop yet: the pass that follows has not started)
    for (let i = 0; i < 50; i++) await Promise.resolve();
    expect(tried).toEqual(['b:1']);
    // Before it starts, the database is locked, and an arrival starts a pass that finds it so
    held = true;
    queue.add(3, 'b');
    for (let i = 0; i < 50; i++) await Promise.resolve();
    expect(tried).toEqual(['b:1', 'a:2']);
    // Now the event loop turns: the pass that was to follow does not run against the lock
    await settle();
    expect(tried).toEqual(['b:1', 'a:2']);
    expect(queue.size()).toBe(2);
    expect(jest.getTimerCount()).toBe(1);
    held = false;
    await jest.advanceTimersByTimeAsync(MINUTE);
    await settle();
    expect(tried).toEqual(['b:1', 'a:2', 'a:2', 'b:3']);
    expect(queue.size()).toBe(0);
  });

  it('leaves a reading\'s own failures counted: three of them drop it, whatever halts came between', async () => {
    const outcomes: Array<'fail' | 'halt'> = ['fail', 'halt', 'fail', 'halt', 'fail'];
    let tries = 0;
    const queue = halting(async () => {
      tries += 1;
      const next = outcomes.shift();
      if (next === 'halt') throw locked;
      if (next === 'fail') throw new Error('its own');
    });
    queue.add(1, 'a');
    for (let look = 0; look < 4; look++) { await settle(); await jest.advanceTimersByTimeAsync(MINUTE); }
    await settle();
    expect(tries).toBe(5);
    expect(queue.size()).toBe(0);
    expect(warned).toHaveBeenCalledTimes(1);
    expect(warned.mock.calls[0][0]).toMatch(/failed 3 times running/);
  });

  it('is no failure of the reading it happened to: however long the lock is held, nothing is dropped', async () => {
    let held = true;
    const queue = halting(async () => { if (held) throw locked; });
    queue.add(1, 'a');
    for (let look = 0; look < 6; look++) { await settle(); await jest.advanceTimersByTimeAsync(MINUTE); }
    await settle();
    expect(queue.size()).toBe(1);
    expect(warned).not.toHaveBeenCalled();
    held = false;
    await jest.advanceTimersByTimeAsync(MINUTE);
    await settle();
    expect(queue.size()).toBe(0);
  });

  it('without a rule for it, such a failure is a reading\'s own like any other', async () => {
    const tried: string[] = [];
    const queue = queueOf(async (id, kind) => { tried.push(`${kind}:${id}`); if (id === 1) throw locked; });
    queue.add(1, 'a');
    queue.add(2, 'b');
    await settle();
    expect(tried).toEqual(['a:1', 'b:2']);
  });
});

describe('a reading that fails for a reason of its own', () => {
  it('is passed over: the ones behind it and the other kind are read, and it is tried again at the next look', async () => {
    const tried: string[] = [];
    let broken = true;
    const queue = queueOf(async (id, kind) => {
      tried.push(`${kind}:${id}`);
      if (id === 1 && broken) throw new Error('unreadable row');
    });
    queue.add(1, 'a');
    queue.add(2, 'a');
    queue.add(3, 'b');
    await settle();
    expect(tried).toEqual(['a:1', 'a:2', 'b:3']);
    expect(queue.size()).toBe(1);
    // A look is set, and nothing runs before it
    expect(jest.getTimerCount()).toBe(1);
    await settle();
    expect(tried).toHaveLength(3);
    broken = false;
    await jest.advanceTimersByTimeAsync(MINUTE);
    await settle();
    expect(tried).toEqual(['a:1', 'a:2', 'b:3', 'a:1']);
    expect(queue.size()).toBe(0);
    expect(warned).not.toHaveBeenCalled();
  });

  it('is dropped after three failures running, with a warning, and no look is left for it', async () => {
    let tries = 0;
    const queue = queueOf(async (id) => {
      if (id === 1) { tries += 1; throw new Error('unreadable row'); }
    });
    queue.add(1, 'a');
    queue.add(2, 'b');
    await settle();
    expect(queue.size()).toBe(1);
    await jest.advanceTimersByTimeAsync(MINUTE);
    await settle();
    expect(tries).toBe(2);
    expect(queue.size()).toBe(1);
    expect(warned).not.toHaveBeenCalled();
    await jest.advanceTimersByTimeAsync(MINUTE);
    await settle();
    expect(tries).toBe(3);
    expect(queue.size()).toBe(0);
    expect(warned).toHaveBeenCalledTimes(1);
    expect(warned.mock.calls[0][0]).toMatch(/things of perfume 1 \(a\) failed 3 times running.*unreadable row/);
    expect(jest.getTimerCount()).toBe(0);
    // Asked for again, it is tried again, and has three tries again
    queue.add(1, 'a');
    await settle();
    expect(tries).toBe(4);
    expect(queue.size()).toBe(1);
  });

  it('is not tried again before its time, however many passes other readings start meanwhile', async () => {
    let tries = 0;
    const made: string[] = [];
    const queue = queueOf(async (id, kind) => {
      if (id === 1) { tries += 1; throw new Error('unreadable row'); }
      made.push(`${kind}:${id}`);
    });
    queue.add(1, 'a');
    await settle();
    expect(tries).toBe(1);
    // Other perfumes are asked for, one after another, each starting a pass: they are read, it is left alone
    for (let id = 2; id <= 9; id++) { queue.add(id, id % 2 ? 'a' : 'b'); await settle(); }
    expect(made).toHaveLength(8);
    expect(tries).toBe(1);
    expect(queue.size()).toBe(1);
    expect(warned).not.toHaveBeenCalled();
    // Asked for again itself: still not before its time
    queue.add(1, 'a');
    await settle();
    await jest.advanceTimersByTimeAsync(MINUTE - 1000);
    await settle();
    expect(tries).toBe(1);
    await jest.advanceTimersByTimeAsync(1000);
    await settle();
    expect(tries).toBe(2);
    expect(queue.size()).toBe(1);
  });

  it('waits for a look of its own when the look that is due comes before its time', async () => {
    let tries = 0, busy = true;
    const queue = queueOf(async (id) => {
      if (id === 1) { tries += 1; throw new Error('its own'); }
      if (busy) throw new SourceBusyError();
    });
    // A look is due a minute from now, for the reading that is merely busy
    queue.add(2, 'b');
    await settle();
    // Half a minute on another reading fails for a reason of its own: its time is a minute after that
    await jest.advanceTimersByTimeAsync(MINUTE / 2);
    queue.add(1, 'a');
    await settle();
    expect(tries).toBe(1);
    // The look that was due comes too early for it: the other is read, and it is not tried
    busy = false;
    await jest.advanceTimersByTimeAsync(MINUTE / 2);
    await settle();
    expect(queue.size()).toBe(1);
    expect(tries).toBe(1);
    // ...and it is not forgotten: another look was set, and that one tries it
    expect(jest.getTimerCount()).toBe(1);
    await jest.advanceTimersByTimeAsync(MINUTE);
    await settle();
    expect(tries).toBe(2);
  });

  it('is counted for its own kind: the same perfume of another kind has its own count', async () => {
    const tries: Record<Kind, number> = { a: 0, b: 0 };
    // Of kind a it always fails; of kind b it fails twice and then works
    const queue = queueOf(async (_id, kind) => {
      tries[kind] += 1;
      if (kind === 'a' || tries.b <= 2) throw new Error('its own');
    });
    queue.add(1, 'a');
    queue.add(1, 'b');
    await settle();
    await jest.advanceTimersByTimeAsync(MINUTE);
    await settle();
    // Two failures each: neither is dropped yet (four failures of one perfume would be, counted together)
    expect(tries).toEqual({ a: 2, b: 2 });
    expect(queue.size()).toBe(2);
    expect(warned).not.toHaveBeenCalled();
    await jest.advanceTimersByTimeAsync(MINUTE);
    await settle();
    // The third of kind a is dropped; that of kind b worked, and that does not clear the other's count
    expect(tries).toEqual({ a: 3, b: 3 });
    expect(queue.size()).toBe(0);
    expect(warned).toHaveBeenCalledTimes(1);
    expect(warned.mock.calls[0][0]).toMatch(/perfume 1 \(a\) failed 3 times/);
  });

  it('is dropped all the same when what was thrown is no Error, and the readings behind it are made', async () => {
    const made: string[] = [];
    const queue = queueOf(async (id, kind) => {
      // eslint-disable-next-line @typescript-eslint/no-throw-literal
      if (id === 1) throw undefined;
      made.push(`${kind}:${id}`);
    });
    queue.add(1, 'a');
    queue.add(2, 'a');
    queue.add(3, 'b');
    await settle();
    for (let look = 0; look < 2; look++) { await jest.advanceTimersByTimeAsync(MINUTE); await settle(); }
    expect(queue.size()).toBe(0);
    expect(made).toEqual(['a:2', 'b:3']);
    expect(warned).toHaveBeenCalledTimes(1);
    expect(warned.mock.calls[0][0]).toMatch(/failed 3 times running and are dropped: undefined/);
    expect(jest.getTimerCount()).toBe(0);
    // A later reading is made as ever: the queue is not stuck
    queue.add(4, 'b');
    await settle();
    expect(made).toEqual(['a:2', 'b:3', 'b:4']);
  });

  it('counts only failures running: one that worked in between starts over', async () => {
    const outcomes = ['fail', 'fail', 'work', 'fail', 'fail', 'work'];
    const queue = queueOf(async () => {
      if (outcomes.shift() === 'fail') throw new Error('now and then');
    });
    for (let round = 0; round < 2; round++) {
      queue.add(1, 'a');
      await settle();
      await jest.advanceTimersByTimeAsync(MINUTE);
      await settle();
      expect(queue.size()).toBe(1);
      await jest.advanceTimersByTimeAsync(MINUTE);
      await settle();
      expect(queue.size()).toBe(0);
    }
    expect(outcomes).toEqual([]);
    expect(warned).not.toHaveBeenCalled();
  });

  it('being busy in between does not start the count over either: three failures of its own drop it, whatever came between', async () => {
    const outcomes: Array<'fail' | 'busy'> = ['fail', 'busy', 'fail', 'busy', 'fail'];
    let tries = 0;
    const queue = queueOf(async () => {
      tries += 1;
      const next = outcomes.shift();
      if (next === 'busy') throw new SourceBusyError();
      if (next === 'fail') throw new Error('its own');
    });
    queue.add(1, 'a');
    for (let look = 0; look < 4; look++) { await settle(); await jest.advanceTimersByTimeAsync(MINUTE); }
    await settle();
    expect(tries).toBe(5);
    expect(queue.size()).toBe(0);
    expect(warned).toHaveBeenCalledTimes(1);
    expect(warned.mock.calls[0][0]).toMatch(/failed 3 times running/);
  });

  it('being busy in between does not count as a failure of its own', async () => {
    const outcomes: Array<'fail' | 'busy'> = ['fail', 'busy', 'busy', 'busy', 'fail'];
    let tries = 0;
    const queue = queueOf(async () => {
      tries += 1;
      const next = outcomes.shift();
      if (next === 'busy') throw new SourceBusyError();
      if (next === 'fail') throw new Error('its own');
    });
    queue.add(1, 'a');
    for (let look = 0; look < 5; look++) { await settle(); await jest.advanceTimersByTimeAsync(MINUTE); }
    await settle();
    // Two failures of its own and three times busy: still tried, and read at the sixth try
    expect(tries).toBe(6);
    expect(queue.size()).toBe(0);
    expect(warned).not.toHaveBeenCalled();
  });
});

describe('a pass that ends in an error', () => {
  it('is taken up at the next look, never at once, and what it had dropped stays dropped', async () => {
    let tries = 0, others = 0;
    const queue = queueOf(async (id) => {
      if (id === 1) { tries += 1; throw new Error('unreadable row'); }
      others += 1;
      // The other kind's reading cannot be made during the first two passes
      if (others <= 2) throw new SourceBusyError();
    });
    // The warning itself fails once (the log cannot be written), and with something that is no Error: the pass ends there
    // eslint-disable-next-line @typescript-eslint/no-throw-literal
    warned.mockImplementationOnce(() => { throw 'log full'; });
    queue.add(1, 'a');
    queue.add(2, 'b');
    await settle();
    await jest.advanceTimersByTimeAsync(MINUTE);
    await settle();
    expect([tries, others]).toEqual([2, 2]);
    await jest.advanceTimersByTimeAsync(MINUTE);
    await settle();
    // Third failure: the pass broke off while saying that it drops the reading. The reading is
    // gone all the same, the other kind was not read in that pass, and nothing ran away: one look is set
    expect([tries, others]).toEqual([3, 2]);
    expect(queue.size()).toBe(1);
    expect(jest.getTimerCount()).toBe(1);
    expect(warned.mock.calls[1][0]).toMatch(/Reading queued things failed: log full/);
    await jest.advanceTimersByTimeAsync(MINUTE);
    await settle();
    expect([tries, others]).toEqual([3, 3]);
    expect(queue.size()).toBe(0);
  });
});

describe('a reading queued while a pass is running', () => {
  it('for a kind the pass has been through is read right after it, also when something else waits for a look', async () => {
    const made: string[] = [];
    const second = gate();
    const queue = queueOf(async (id, kind) => {
      if (id === 1) throw new Error('unreadable row');
      if (id === 2) await second.wait;
      made.push(`${kind}:${id}`);
    });
    // One reading of the first kind fails and waits for its look; one of the second kind is under way
    queue.add(1, 'a');
    queue.add(2, 'b');
    await settle();
    // Now another of the first kind is asked for: the pass is past that kind
    queue.add(3, 'a');
    second.open();
    await settle();
    // It did not have to wait for the look
    expect(made).toEqual(['b:2', 'a:3']);
    expect(queue.size()).toBe(1);
    expect(jest.getTimerCount()).toBe(1);
    // ...and that was the one pass it asked for: none follows it, turn after turn of the event loop
    const passes = jest.spyOn(queue as unknown as { drain: () => Promise<void> }, 'drain');
    await settle();
    expect(passes).not.toHaveBeenCalled();
  });

  it('behind the pass is not forgotten when another arrives after it for the kind the pass is at', async () => {
    const made: string[] = [];
    const second = gate();
    const queue = queueOf(async (id, kind) => { if (id === 2) await second.wait; made.push(`${kind}:${id}`); });
    queue.add(1, 'a');
    queue.add(2, 'b');
    await settle();
    // The pass is at the second kind: first one for the kind behind it, then one for the kind it is at
    queue.add(3, 'a');
    queue.add(4, 'b');
    second.open();
    await settle();
    expect(made).toEqual(['a:1', 'b:2', 'b:4', 'a:3']);
    expect(queue.size()).toBe(0);
    expect(jest.getTimerCount()).toBe(0);
  });

  it('for a kind the pass is at, or has yet to come to, is read by that pass: no other is started for it', async () => {
    let passes = 0;
    const immediates = jest.spyOn(global, 'setImmediate');
    try {
      const first = gate();
      const made: string[] = [];
      const queue = queueOf(async (id, kind) => { if (id === 1) await first.wait; made.push(`${kind}:${id}`); });
      queue.add(1, 'a');
      const before = immediates.mock.calls.length;
      queue.add(2, 'a');
      queue.add(3, 'b');
      first.open();
      // Wait without setImmediate, which is what is being counted
      for (let i = 0; i < 50; i++) await Promise.resolve();
      passes = immediates.mock.calls.length - before;
      expect(made).toEqual(['a:1', 'a:2', 'b:3']);
      expect(passes).toBe(0);
      // The same again in a later pass: what the pass before had been through does not count
      const again = gate();
      const later = queueOf(async (id, kind) => { if (id === 4) await again.wait; made.push(`${kind}:${id}`); });
      later.add(9, 'b');
      for (let i = 0; i < 50; i++) await Promise.resolve();
      const mark = immediates.mock.calls.length;
      later.add(4, 'a');
      later.add(5, 'a');
      later.add(6, 'b');
      again.open();
      for (let i = 0; i < 50; i++) await Promise.resolve();
      expect(made.slice(-3)).toEqual(['a:4', 'a:5', 'b:6']);
      expect(immediates.mock.calls.length - mark).toBe(0);
    } finally {
      immediates.mockRestore();
    }
  });
});

describe('the look that is set', () => {
  it('does not keep the process running', async () => {
    jest.useRealTimers();
    const timers = jest.spyOn(global, 'setTimeout');
    try {
      const queue = queueOf(async () => { throw new SourceBusyError(); });
      queue.add(1, 'a');
      await settle();
      const look = timers.mock.results.map((result) => result.value as NodeJS.Timeout).find((_timer, i) => timers.mock.calls[i][1] === MINUTE);
      expect(look).toBeDefined();
      expect(look!.hasRef()).toBe(false);
      queue.clear();
    } finally {
      timers.mockRestore();
    }
  });
});

describe('a pass that breaks off while something was queued behind it', () => {
  it('starts no other pass at once: what was queued waits for the look with the rest', async () => {
    const made: string[] = [];
    let tries = 0;
    let third = gate();
    const queue = queueOf(async (id, kind) => {
      if (id === 1) {
        tries += 1;
        if (tries === 3) await third.wait;
        throw new Error('unreadable row');
      }
      made.push(`${kind}:${id}`);
    });
    // A reading of the second kind fails twice
    queue.add(1, 'b');
    await settle();
    await jest.advanceTimersByTimeAsync(MINUTE);
    await settle();
    expect(tries).toBe(2);
    // Its third try is under way when one of the first kind is asked for, behind the pass
    await jest.advanceTimersByTimeAsync(MINUTE);
    await settle();
    expect(tries).toBe(3);
    queue.add(2, 'a');
    // ...and the pass breaks off in dropping it: the log cannot be written
    warned.mockImplementationOnce(() => { throw new Error('log full'); });
    third.open();
    third = gate();
    await settle();
    expect(made).toEqual([]);
    expect(queue.size()).toBe(1);
    expect(jest.getTimerCount()).toBe(1);
    await jest.advanceTimersByTimeAsync(MINUTE);
    await settle();
    expect(made).toEqual(['a:2']);
  });
});

describe('forgetting what waits', () => {
  it('lets passes start again after one that was stopped because nothing could be read', async () => {
    let tries = 0;
    const queue = new ReadingQueue<Kind>(['a', 'b'], { what: 'things', max: 5, retryMs: MINUTE, read: async () => { tries += 1; if (tries === 1) throw new Error('held'); }, halts: () => true });
    queue.add(1, 'a');
    await settle();
    queue.clear();
    queue.add(2, 'a');
    await settle();
    expect(tries).toBe(2);
    expect(queue.size()).toBe(0);
  });

  it('empties every list and takes back the look', async () => {
    const queue = queueOf(async () => { throw new SourceBusyError(); });
    queue.add(1, 'a');
    queue.add(2, 'b');
    await settle();
    expect(queue.size()).toBe(2);
    expect(jest.getTimerCount()).toBe(1);
    queue.clear();
    expect(queue.size()).toBe(0);
    expect(jest.getTimerCount()).toBe(0);
    // ...and a look can be set again afterwards
    queue.add(1, 'a');
    await settle();
    expect(jest.getTimerCount()).toBe(1);
  });

  it('while a reading is under way keeps nothing of that reading: not its failure, and no look for it', async () => {
    const first = gate();
    let tries = 0;
    const queue = queueOf(async () => { tries += 1; await first.wait; throw new Error('its own'); });
    queue.add(1, 'a');
    await settle();
    queue.clear();
    first.open();
    await settle();
    expect(queue.size()).toBe(0);
    expect(jest.getTimerCount()).toBe(0);
    // Asked for again it is tried at once, not held back by the failure that was forgotten
    queue.add(1, 'a');
    await settle();
    expect(tries).toBe(2);
  });

  it('while a reading is under way that then throws something that is no Error keeps nothing of it either', async () => {
    const first = gate();
    let tries = 0;
    // eslint-disable-next-line @typescript-eslint/no-throw-literal
    const queue = queueOf(async () => { tries += 1; await first.wait; throw undefined; });
    queue.add(1, 'a');
    await settle();
    queue.clear();
    first.open();
    await settle();
    expect(queue.size()).toBe(0);
    expect(jest.getTimerCount()).toBe(0);
    expect(warned).not.toHaveBeenCalled();
    queue.add(1, 'a');
    await settle();
    expect(tries).toBe(2);
  });

  it('forgets the failures counted so far', async () => {
    let tries = 0;
    const queue = queueOf(async () => { tries += 1; throw new Error('its own'); });
    queue.add(1, 'a');
    await settle();
    await jest.advanceTimersByTimeAsync(MINUTE);
    await settle();
    expect(tries).toBe(2);
    queue.clear();
    // Two more failures after the two forgotten ones: it still waits
    queue.add(1, 'a');
    await settle();
    await jest.advanceTimersByTimeAsync(MINUTE);
    await settle();
    expect(tries).toBe(4);
    expect(queue.size()).toBe(1);
    expect(warned).not.toHaveBeenCalled();
  });
});

describe('a reading\'s place in the line', () => {
  it('is how many of its kind are before it, the one being made among them; the same however often it is asked for', async () => {
    const first = gate();
    const queue = queueOf(async (id) => { if (id === 1) await first.wait; });
    expect(queue.add(1, 'a')).toBe(0);
    expect(queue.add(2, 'a')).toBe(1);
    expect(queue.add(3, 'a')).toBe(2);
    expect(queue.add(2, 'a')).toBe(1);
    // Another kind has a line of its own
    expect(queue.add(7, 'b')).toBe(0);
    first.open();
    await queue.idle();
    expect(queue.size()).toBe(0);
  });

  it('is none for one that was not taken because the line is full', async () => {
    const first = gate();
    const queue = queueOf(async (id) => { if (id === 1) await first.wait; }, 2);
    expect([queue.add(1, 'a'), queue.add(2, 'a'), queue.add(3, 'a')]).toEqual([0, 1, null]);
    // One that waits already keeps its place, full or not
    expect(queue.add(2, 'a')).toBe(1);
    first.open();
    await queue.idle();
  });
});

describe('waiting until nothing is being read', () => {
  it('ends at once when nothing is', async () => {
    await queueOf(async () => undefined).idle();
  });

  it('ends only when the pass has ended, and the pass that follows it for what arrived behind it', async () => {
    const made: string[] = [];
    const first = gate(), late = gate();
    const queue = queueOf(async (id, kind) => {
      made.push(`${kind}:${id}`);
      if (kind === 'b') await first.wait;
      if (id === 9) await late.wait;
    });
    queue.add(1, 'b');
    let idle = false;
    void queue.idle().then(() => { idle = true; });
    await settle();
    expect(idle).toBe(false);
    // Arrives for a kind the pass has been through: read by a pass that follows
    queue.add(9, 'a');
    first.open();
    await settle();
    expect(made).toEqual(['b:1', 'a:9']);
    expect(idle).toBe(false);
    late.open();
    await settle();
    expect(idle).toBe(true);
    expect(queue.size()).toBe(0);
  });

  it('does not wait for what can only be read at a later look', async () => {
    const queue = queueOf(async () => { throw new SourceBusyError(); });
    queue.add(1, 'a');
    await queue.idle();
    expect(queue.size()).toBe(1);
  });
});
