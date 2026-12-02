/**
 * Readings that wait to be made as background work: what a market's shops ask for a
 * perfume, say. They are kept in lists, one per kind (a market), each with its own limit,
 * so that a kind that cannot be read for a day does not crowd out another's.
 *
 * One pass at a time goes through what waits, kind by kind:
 * - A reading that cannot be made now (the source's pace limit is reached, or the way to
 *   it rests: SourceBusyError) ends the pass for its kind only. What is left of that kind
 *   stays queued, the other kinds are still read, and one look is set for later.
 * - A reading that fails for a reason of its own (the database busy, a stored row that
 *   cannot be read) is passed over, and the readings behind it are made all the same. It
 *   stays queued and is not tried again before the time of the next look, however many
 *   passes other readings start meanwhile. One that fails so three times running is
 *   dropped, with a warning, and waits to be asked for again. Without this a single
 *   reading that always fails would end every pass where it stands, for every kind
 *   after it too.
 * - A pass that went through and finds something queued meanwhile (for a kind it had
 *   already been through) runs again: from the event loop, never from inside itself.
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
   * reading's own failure.
   */
  read: (id: number, kind: Kind) => Promise<void>;
}

/** What went wrong, also when what was thrown is no Error */
const reason = (err: unknown): string => (err instanceof Error ? err.message : String(err));

/** A reading that failed for a reason of its own: how often running, and when it may be tried again */
interface Failed { times: number; notBefore: number }

export class ReadingQueue<Kind extends string> {
  private readonly waiting: Map<Kind, Set<number>>;
  private readonly failures: Map<Kind, Map<number, Failed>>;
  private draining = false;
  /** The one look that is due after something could not be read: never more than one waits */
  private look: NodeJS.Timeout | null = null;

  constructor(kinds: readonly Kind[], private readonly options: ReadingQueueOptions<Kind>) {
    this.waiting = new Map(kinds.map((kind) => [kind, new Set<number>()]));
    this.failures = new Map(kinds.map((kind) => [kind, new Map<number, Failed>()]));
  }

  /** Queue a reading (once, however often it is asked for), and start reading. */
  add(id: number, kind: Kind): void {
    const ids = this.waiting.get(kind)!;
    if (ids.size < this.options.max) ids.add(id);
    void this.drain();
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
  }

  private async drain(): Promise<void> {
    if (this.draining) return;
    this.draining = true;
    /** Something is left that only a later look can read */
    let later = false;
    /** The pass went through every list (it did not end in an error) */
    let finished = false;
    try {
      for (const [kind, ids] of this.waiting) {
        const failures = this.failures.get(kind)!;
        for (const id of ids) {
          const failed = failures.get(id);
          if (failed && Date.now() < failed.notBefore) {
            // It failed a moment ago: not again before its time, whoever started this pass
            later = true;
            continue;
          }
          try {
            await this.options.read(id, kind);
          } catch (err) {
            if (err instanceof SourceBusyError) {
              // This kind cannot be read now: its readings stay queued, and the next kind's are read
              later = true;
              break;
            }
            const times = (failed?.times ?? 0) + 1;
            if (times < GIVEN_UP) {
              // Its own failure: it waits for the next look, and the ones behind it are read
              failures.set(id, { times, notBefore: Date.now() + this.options.retryMs });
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
      }
      finished = true;
    } catch (err) {
      logger.warn(`Reading queued ${this.options.what} failed: ${reason(err)}`);
    } finally {
      this.draining = false;
      if (later || !finished) {
        // Stopped, or failed: a while on, never at once
        if (!this.look) {
          this.look = setTimeout(() => { this.look = null; void this.drain(); }, this.options.retryMs);
          this.look.unref();
        }
      } else if (this.size() > 0) {
        // Queued while this pass was reading (a kind it had already been through): read
        // next, from the event loop and not from inside this pass
        setImmediate(() => void this.drain());
      }
    }
  }
}
