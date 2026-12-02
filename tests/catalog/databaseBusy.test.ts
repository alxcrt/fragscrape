/** A database another connection holds: what the error of a write looks like, and that it is told as "not now". */
import Database from 'better-sqlite3';
import fs from 'fs';
import os from 'os';
import path from 'path';

jest.mock('../../src/database/database', () => ({ __esModule: true, default: { getDb: () => { throw new Error('no database here'); } } }));

import { databaseBusy } from '../../src/catalog/catalog';

describe('a database that cannot be written just now', () => {
  let dir: string;
  beforeAll(() => { dir = fs.mkdtempSync(path.join(os.tmpdir(), 'fragscrape-busy-')); });
  afterAll(() => { fs.rmSync(dir, { recursive: true, force: true }); });

  it('is told by the error of a real write against a real lock', () => {
    const file = path.join(dir, 'held.db');
    const holder = new Database(file);
    // The second connection waits a moment for the lock, not the five seconds it waits by default
    const writer = new Database(file, { timeout: 50 });
    try {
      holder.exec('CREATE TABLE t (n INTEGER)');
      holder.exec('BEGIN IMMEDIATE');
      let thrown: unknown;
      try { writer.prepare('INSERT INTO t (n) VALUES (1)').run(); } catch (err) { thrown = err; }
      // (Not `instanceof Error`: the error is made by the native module, whose Error is not this test file's)
      expect(thrown).toMatchObject({ code: 'SQLITE_BUSY', message: 'database is locked' });
      expect(databaseBusy(thrown)).toBe(true);
      // The lock gone, the same write goes through
      holder.exec('COMMIT');
      expect(() => writer.prepare('INSERT INTO t (n) VALUES (1)').run()).not.toThrow();
    } finally {
      writer.close();
      holder.close();
    }
  });

  it('is not any other failure: a broken statement, a constraint, an error without a code, or nothing at all', () => {
    const db = new Database(':memory:');
    try {
      db.exec('CREATE TABLE t (n INTEGER PRIMARY KEY)');
      db.prepare('INSERT INTO t (n) VALUES (1)').run();
      const failures: unknown[] = [];
      try { db.prepare('INSERT INTO t (n) VALUES (1)').run(); } catch (err) { failures.push(err); }
      try { db.prepare('SELECT * FROM nowhere').all(); } catch (err) { failures.push(err); }
      expect(failures).toHaveLength(2);
      for (const err of [...failures, new Error('SQLITE_BUSY: database is locked'), 'SQLITE_BUSY', null, undefined, { code: 7 }]) expect(databaseBusy(err)).toBe(false);
      // The other codes that mean "held by another": a locked table, a snapshot that is busy
      for (const code of ['SQLITE_LOCKED', 'SQLITE_BUSY_SNAPSHOT', 'SQLITE_LOCKED_SHAREDCACHE']) expect(databaseBusy(Object.assign(new Error('x'), { code }))).toBe(true);
    } finally {
      db.close();
    }
  });
});
