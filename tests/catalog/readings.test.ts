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

describe('a reading that fails for a reason of its own', () => {
  it('is passed over: the ones behind it and the other kind are read, and it is tried again at the next look', async () => {
    const tried: string[] = [];
    let broken = true;
    const queue = queueOf(async (id, kind) => {
      tried.push(`${kind}:${id}`);
      if (id === 1 && broken) throw new Error('SQLITE_BUSY: database is locked');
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
  it('is taken up at the next look, never at once', async () => {
    let tries = 0;
    const queue = queueOf(async (id) => {
      if (id === 1) { tries += 1; throw new Error('unreadable row'); }
    });
    // The warning itself fails once (the log cannot be written): the pass ends there
    warned.mockImplementationOnce(() => { throw new Error('log full'); });
    queue.add(1, 'a');
    queue.add(2, 'b');
    await settle();
    await jest.advanceTimersByTimeAsync(MINUTE);
    await settle();
    expect(tries).toBe(2);
    await jest.advanceTimersByTimeAsync(MINUTE);
    await settle();
    // Third failure: the pass broke off while dropping it. Nothing ran away; one look is set
    expect(tries).toBe(3);
    expect(queue.size()).toBe(1);
    expect(jest.getTimerCount()).toBe(1);
    expect(warned.mock.calls[1][0]).toMatch(/Reading queued things failed: log full/);
    await jest.advanceTimersByTimeAsync(MINUTE);
    await settle();
    expect(tries).toBe(4);
    expect(queue.size()).toBe(0);
  });
});

describe('forgetting what waits', () => {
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
