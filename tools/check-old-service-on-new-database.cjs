#!/usr/bin/env node
/**
 * Whether the service before this one (the TypeScript, API 2.12) still runs on a database
 * the Rust service has opened. The Rust service leaves every table as it was and adds one
 * table and the triggers that fill it (src/catalog/changes.rs, API 3.0); SQLite runs those
 * triggers for whoever writes, so the old service's writes go through them too.
 *
 * Run: mise exec node@22 -- node tools/check-old-service-on-new-database.cjs target/debug/fragscrape
 *
 * 1. The Rust executable makes a database (`fragscrape pin list` opens it as the service does).
 * 2. The TypeScript opens that file as it opens its own, and writes what a day's work
 *    writes: a perfume, the perfume again with another year, a cut-out, similar perfumes.
 * 3. The changes those writes left are read: one row per kind, none for the new perfume.
 * 4. The Rust executable opens the file again.
 * It says what it found and ends with 1 when any of it is not as it should be.
 */
const { execFileSync } = require('node:child_process');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const corpus = require('./golden/text-corpus.cjs');

const exe = path.resolve(process.argv[2] || 'target/debug/fragscrape');
const home = fs.mkdtempSync(path.join(os.tmpdir(), 'fragscrape-compat-'));
const file = path.join(home, 'data', 'fragscrape.db');
const env = { DATABASE_PATH: file, LOG_DIR: path.join(home, 'logs'), NODE_ENV: 'test', LOG_LEVEL: 'error' };
const rust = () => execFileSync(exe, ['pin', 'list'], { cwd: home, env, encoding: 'utf8' });

const failures = [];
const check = (what, ok, found) => {
  console.log(`${ok ? 'ok  ' : 'FAIL'} ${what}${found === undefined ? '' : `: ${JSON.stringify(found)}`}`);
  if (!ok) failures.push(what);
};

(async () => {
  rust();
  check('the Rust executable made the database', fs.existsSync(file));

  // The TypeScript, with the settings it reads at its start
  Object.assign(process.env, env);
  process.chdir(home);
  const database = corpus.load('database/database.js').default;
  await database.initialize();
  const catalog = corpus.load('catalog/catalog.js');
  catalog.initCatalog();
  const db = database.getDb();
  const triggers = db.prepare("SELECT name FROM sqlite_master WHERE type = 'trigger' AND name LIKE 'changes!_%' ESCAPE '!' ORDER BY name").all().map(row => row.name);
  check('the triggers are there when the TypeScript has opened it', triggers.length === 10, triggers);

  const listed = year => ({ path: 'Old/Service', name: 'Service', brand: 'Old', year, image: 'https://media.example.com/service.jpg' });
  const id = catalog.upsertItem(listed(2020));
  const changes = () => db.prepare('SELECT id, kind FROM changes ORDER BY seq').all();
  check('a perfume new to the catalogue is no change', changes().length === 0, changes());
  catalog.upsertItem(listed(2020));
  check('a listing that says the same is no change', changes().length === 0, changes());
  catalog.upsertItem(listed(2021));
  catalog.setImage(id, 240, 'webp', Buffer.from('a cut-out'));
  catalog.setImageMeta(id, { x: 0.1, y: 0.1, w: 0.8, h: 0.8 }, 'model', 'first', 0.5);
  catalog.setSimilar(id, [{ id: 7, similarity: 0.5 }]);
  const expected = [{ id, kind: 'record' }, { id, kind: 'picture' }, { id, kind: 'details' }];
  check("the TypeScript's writes are noted, one row a kind", JSON.stringify(changes()) === JSON.stringify(expected), changes());
  check('the TypeScript reads what it wrote', catalog.getById(id).year === 2021 && catalog.hasFinalImage(id, 240) === true, catalog.getById(id).year);
  check('the file is whole', db.pragma('integrity_check', { simple: true }) === 'ok');
  database.close?.();

  rust();
  check('the Rust executable opens what the TypeScript wrote', true);
  fs.rmSync(home, { recursive: true, force: true });
  if (failures.length > 0) {
    console.error(`${failures.length} not as it should be`);
    process.exit(1);
  }
})().catch(err => {
  console.error(err);
  process.exit(1);
});
