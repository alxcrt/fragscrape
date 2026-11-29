import { fork, ChildProcess } from 'child_process';
import os from 'os';
import path from 'path';
import logger from '../utils/logger';

/**
 * Runs mask inference and the mask's glass repair in a low-priority child process (see
 * imageWorker.ts). The worker is restarted on the next request if it dies.
 */
let child: ChildProcess | null = null;
let nextId = 1;
/** Requests waiting for an answer, with the worker each was sent to */
const pending = new Map<number, { proc: ChildProcess; resolve: (mask: Buffer | null) => void }>();

function worker(): ChildProcess {
  if (child && child.connected) return child;
  const proc = fork(path.join(__dirname, 'imageWorker.js'), [], { serialization: 'advanced', stdio: 'inherit' });
  try {
    os.setPriority(proc.pid!, 19); // lowest: API requests always get the CPU first
  } catch (err) {
    logger.warn(`Could not lower image worker priority: ${(err as Error).message}`);
  }
  proc.on('message', (msg: { rid: number; mask: Uint8Array | null; error?: string }) => {
    if (msg.error) logger.warn(`Image worker: ${msg.error}`);
    pending.get(msg.rid)?.resolve(msg.mask ? Buffer.from(msg.mask) : null);
    pending.delete(msg.rid);
  });
  // Whatever this worker still owed is answered with "no mask"; requests already sent to
  // its successor are not touched
  const giveUp = () => {
    for (const [rid, request] of pending) {
      if (request.proc !== proc) continue;
      request.resolve(null);
      pending.delete(rid);
    }
    if (child === proc) child = null;
  };
  proc.on('error', (err) => {
    logger.warn(`Image worker failed: ${err.message}`);
    giveUp();
  });
  proc.on('exit', (code, signal) => {
    logger.warn(`Image worker exited (${signal ?? code}); it restarts on the next job`);
    giveUp();
  });
  child = proc;
  return proc;
}

function ask(request: { width: number; height: number; image?: Buffer; mask?: Buffer; rgba?: Buffer }): Promise<Buffer | null> {
  return new Promise((resolve) => {
    const rid = nextId++;
    const proc = worker();
    pending.set(rid, { proc, resolve });
    proc.send({ rid, ...request }, (err) => {
      // Not sent (the worker is gone): no answer will come
      if (err && pending.delete(rid)) resolve(null);
    });
  });
}

/** Alpha mask (one byte per pixel) at width x height, or null on failure. */
export function matteInWorker(image: Buffer, width: number, height: number): Promise<Buffer | null> {
  return ask({ image, width, height });
}

/**
 * The mask with missing clear glass made opaque (glassSeal.ts), or null on failure.
 * `rgba` is the photo at the mask's size. The repair takes up to a second or two of
 * computing for a large photo, which is why it runs in the worker too.
 */
export function sealInWorker(mask: Buffer, width: number, height: number, rgba: Buffer): Promise<Buffer | null> {
  return ask({ mask, rgba, width, height });
}

export function stopImageWorker(): void {
  child?.kill();
  child = null;
}
