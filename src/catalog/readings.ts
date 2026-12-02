/**
 * Readings that wait to be made as background work: what a market's shops ask for a
 * perfume, say. They are kept in lists, one per kind (a market), each with its own limit,
 * so that a kind that cannot be read for a day does not crowd out another's.
 *
 * One pass at a time goes through what waits, kind by kind. A reading may end in one of
 * three ways besides being made:
 * - It cannot be made now (the source's pace limit is reached, or the way to it rests:
 *   SourceBusyError). That ends the pass for its kind only: what is left of that kind
 *   stays queued, and the other kinds are still read.
 * - Nothing can be read now, of any kind (`halts`: the database is locked). That ends
 *   the pass, and no other is started before the next look, whatever is queued
 *   meanwhile: trying another reading would only wait on the same lock again.
 * - It fails for a reason of its own (a stored row that cannot be read). It is passed
 *   over, and the readings behind it are made all the same. It stays queued and sits out
 *   every pass until a look has come that was set after it failed, so it is tried again
 *   a look's length later at the earliest, however many passes other readings start
 *   meanwhile. One that fails so three times running is dropped, with a warning, and
 *   waits to be asked for again. Without this a single reading that always fails would
 *   end every pass where it stands, for every kind after it too.
 *
 * Whenever something is left for later, one look is set (never more than one waits). And
 * what is queued, while a pass is running, for a kind the pass has already been through
 * is read by another pass right after it, from the event loop and never from inside the
 * pass.
 *
 * The lists are kept in memory: after a restart a reading is queued again when its
 * answer is next asked for.
 */
import logger from '../utils/logger';
import { SourceBusyError } from './upstream';

/** A reading that fails this often running, for a reason of its own, is dropped */
const GIVEN_UP = 3;

export interface ReadingQueueOptions<Kind extends string> {
  /** What is read, for the log ("shop offers") */
  what: string;
  /** How many readings wait per kind at most; more are not taken */
  max: number;
  /** The queue looks again this long after a reading could not be made */
  retryMs: number;
  /**
   * Make one reading, if it is still needed (it may have been made meanwhile). Rejects
   * with SourceBusyError when it cannot be made now; any other rejection is the
   * reading's own failure, unless it `halts`.
   */
  read: (id: number, kind: Kind) => Promise<void>;
  /** Whether a rejection says that nothing can be read just now, of any kind */
  halts?: (err: unknown) => boolean;
}

/** What went wrong, also when what was thrown is no Error */
const reason = (err: unknown): string => (err instanceof Error ? err.message : String(err));

/**
 * A reading that failed for a reason of its own: how often running, and how many looks it
 * still sits out. Counting looks needs no clock: it is tried again by the first look that
 * was set after it failed, a look's length on.
 */
interface Failed { times: number; looks: number }

export class ReadingQueue<Kind extends string> {
  private readonly waiting: Map<Kind, Set<number>>;
  private readonly failures: Map<Kind, Map<number, Failed>>;
  private draining = false;
  /** The kinds the running pass has been through already */
  private readonly done = new Set<Kind>();
  /** Something was queued, while a pass was running, for a kind it had been through */
  private arrived = false;
  /** The last pass found that nothing can be read now: none is started before the look */
  private halted = false;
  /** A pass is set to follow the one that just ended */
  private following = false;
  /** The one look that is due after something could not be read: never more than one waits */
  private look: NodeJS.Timeout | null = null;

  constructor(kinds: readonly Kind[], private readonly options: ReadingQueueOptions<Kind>) {
    this.waiting = new Map(kinds.map((kind) => [kind, new Set<number>()]));
    this.failures = new Map(kinds.map((kind) => [kind, new Map<number, Failed>()]));
  }

  /**
   * Queue a reading (once, however often it is asked for), and start reading. Answers how
   * many readings of its kind are before it in the line, the one being made among them;
   * null when the line is full and it was not taken.
   */
  add(id: number, kind: Kind): number | null {
    const ids = this.waiting.get(kind)!;
    if (ids.size < this.options.max) ids.add(id);
    const before = ids.has(id) ? [...ids].indexOf(id) : null;
    // A running pass reads what is queued for a kind it has yet to go through, or is at;
    // what comes for a kind behind it needs another pass
    if (this.draining) this.arrived ||= this.done.has(kind);
    else void this.drain();
    return before;
  }

  /**
   * Resolves once no pass is running and none is set to follow it. What is still queued
   * then waits for its look. For a caller that must not go on with a reading in flight:
   * a test must not end so, or the reading lands in the next test.
   */
  async idle(): Promise<void> {
    while (this.draining || this.following) await new Promise<void>((resolve) => { setImmediate(resolve); });
  }

  /** How many readings wait, over all kinds */
  size(): number {
    return [...this.waiting.values()].reduce((sum, ids) => sum + ids.size, 0);
  }

  /** For tests: forget what waits, and the look set for it. */
  clear(): void {
    for (const ids of this.waiting.values()) ids.clear();
    for (const failed of this.failures.values()) failed.clear();
    if (this.look) clearTimeout(this.look);
    this.look = null;
    this.halted = false;
  }

  /** A look has come: every failed reading has one look fewer to sit out. */
  private looked(): void {
    this.look = null;
    this.halted = false;
    for (const failures of this.failures.values()) {
      for (const failed of failures.values()) if (failed.looks > 0) failed.looks -= 1;
    }
    void this.drain();
  }

  /**
   * One pass over what waits. None beside a pass that is running; and none at all after a
   * halt until the look has come, whoever asks: an arrival, or a pass that was set to
   * follow another before the halt.
   */
  private async drain(): Promise<void> {
    if (this.draining || this.halted) return;
    this.draining = true;
    this.done.clear();
    /** Something is left that only a later look can read */
    let later = false;
    /** The pass ended in order: it went through every list, or was halted. Not so when it broke off in an error */
    let finished = false;
    try {
      pass: for (const [kind, ids] of this.waiting) {
        const failures = this.failures.get(kind)!;
        for (const id of ids) {
          const failed = failures.get(id);
          if (failed && failed.looks > 0) {
            // It failed a moment ago: not again before its look, whoever started this pass
            later = true;
            continue;
          }
          try {
            await this.options.read(id, kind);
          } catch (err) {
            // Forgotten while it was being read (clear): nothing is kept of it
            if (!ids.has(id)) continue;
            if (this.options.halts?.(err)) {
              // Nothing can be read now: everything stays queued for the look
              later = true;
              this.halted = true;
              break pass;
            }
            if (err instanceof SourceBusyError) {
              // This kind cannot be read now: its readings stay queued, and the next kind's are read
              later = true;
              break;
            }
            const times = (failed?.times ?? 0) + 1;
            if (times < GIVEN_UP) {
              // Its own failure: it waits for a look set from now on (one that is already
              // due would come too soon), and the ones behind it are read
              failures.set(id, { times, looks: this.look ? 2 : 1 });
              later = true;
              continue;
            }
            // Out of the lists first: nothing that goes wrong in saying so can keep it queued
            failures.delete(id);
            ids.delete(id);
            logger.warn(`Queued ${this.options.what} of perfume ${id} (${kind}) failed ${times} times running and are dropped: ${reason(err)}`);
            continue;
          }
          failures.delete(id);
          ids.delete(id);
        }
        this.done.add(kind);
      }
      finished = true;
    } catch (err) {
      logger.warn(`Reading queued ${this.options.what} failed: ${reason(err)}`);
    } finally {
      this.draining = false;
      const arrived = this.arrived;
      this.arrived = false;
      if ((later || !finished) && !this.look) {
        // Something waits, or the pass broke off: a while on, never at once
        this.look = setTimeout(() => this.looked(), this.options.retryMs);
        this.look.unref();
      }
      // Queued while this pass was reading, for a kind it had been through: read next, from
      // the event loop and not from inside this pass. (Not after a pass that broke off in
      // an error: what is left then waits for the look. After a halt no pass starts.)
      if (finished && arrived) {
        this.following = true;
        setImmediate(() => {
          this.following = false;
          void this.drain();
        });
      }
    }
  }
}
