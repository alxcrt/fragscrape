#!/usr/bin/env node
/**
 * Golden data of src/catalog/catalog.ts: tests/golden/catalog/store.json.
 * Run: mise exec node@22 -- node tools/golden/catalog.cjs
 *
 * The store's answers depend on what was stored before, so this is one long sequence of
 * operations against the TypeScript (an in-memory database, as its Jest tests use), each
 * with its answer: `{ input: { op, args }, output }`. The Rust test does the same
 * operations in the same order and must be given the same answers.
 *
 * Besides the store's own functions there are two operations on the database itself:
 * `sql` runs a statement (to set a time stamp back, or to write what another module would),
 * and `rows` asks for the rows of a query, each a list of its values.
 *
 * An operation the database refuses (two listings with the empty text for a page address)
 * is written with the refusal's words, `{ error }`.
 *
 * Nothing in the file depends on when it is run. A time stamp that is "now" is written as
 * the word "now", an age in whole minutes, and the image queue (which orders by time
 * stamps a second apart) has its stamps set by `sql` after every change.
 */
const corpus = require('./text-corpus.cjs');

Object.assign(process.env, { NODE_ENV: 'test', LOG_LEVEL: 'error' });
const Database = corpus.pack('better-sqlite3');
const mem = new Database(':memory:');
corpus.load('database/database.js').default.getDb = () => mem;
const catalog = corpus.load('catalog/catalog.js');
catalog.initCatalog();

const r = corpus.rng(53);
const steps = [];
const row = found => (found ? Object.fromEntries(['id', 'path', 'media_key', 'image', 'name', 'brand', 'variant', 'year', 'gender', 'rating', 'votes'].map(key => [key, found[key]])) : null);
const recent = stamp => (typeof stamp === 'string' && Math.abs(Date.parse(`${stamp.replace(' ', 'T')}Z`) - Date.now()) < 120_000 ? 'now' : stamp);
/** What is written of an answer, by operation; an answer not named here is written as it is. */
const written = {
  upsertItems: rows => rows.map(row),
  getById: found => row(found),
  getByIds: rows => rows.map(row),
  candidates: rows => rows.map(found => found.id),
  getList: found => (found ? { ids: found.ids, minutes: Math.round(found.ageSeconds / 60) } : null),
  getImage: found => (found ? { type: found.type, data: found.data.toString() } : null),
  getPlainImage: found => (found ? found.toString() : null),
  getImageMeta: found => (found ? { ...found, renderedAt: recent(found.renderedAt) } : null),
  pinnedImages: found => found.map(pinned => ({ ...pinned, renderedAt: recent(pinned.renderedAt) })),
  imageRenderedAt: found => recent(found),
};
/** The arguments as the TypeScript takes them: image data is text in the file. */
const given = {
  setImage: ([id, width, type, data]) => [id, width, type, Buffer.from(data)],
  setPlainImage: ([id, width, data]) => [id, width, Buffer.from(data)],
};
function step(op, ...args) {
  let output;
  if (op === 'sql') {
    mem.exec(args[0]);
    output = null;
  } else if (op === 'rows') {
    output = mem.prepare(args[0]).raw().all();
  } else {
    try {
      const answer = catalog[op](...(given[op] ? given[op](args) : args));
      output = (written[op] ? written[op](answer) : answer) ?? null;
    } catch (err) {
      // What the database refuses is refused there and here, in the same words
      if (typeof err.code !== 'string' || !err.code.startsWith('SQLITE_')) throw err;
      output = { error: err.message };
    }
  }
  steps.push({ input: { op, args }, output });
  return output;
}

// --- perfumes as the first source lists them ---
const HOUSES = ['Creed', 'Dior', 'Tom Ford', 'Yves Saint Laurent', 'Maison Francis Kurkdjian', 'Giorgio Armani', 'Emporio Armani', 'Armani', 'Le Labo', 'Serge Lutens', 'Al Ambra',
  'Maison Tahité', 'Maison Tahité – Officine Creative Profumi', 'By Kilian', 'Kilian', 'D.S. & Durga', 'Hermès', 'Reef', '4711', 'Parfums de Marly'];
const NAMES = ['Aventus', 'Sauvage', 'Noir Extreme', 'Black Orchid', 'Baccarat Rouge 540', 'Code', 'Si', 'Acqua', 'Tonka 25', 'Chergui', 'Loren', 'I Ristretto', 'Sel Vanille', 'Angels\' Share',
  'Debaser', 'Terre d\'Hermès', 'Reef 33', 'Original', 'Delina', 'Vanextasy', 'Vanexstasy', 'Reflection 45', 'Reflection 45 Man', 'Philosykos', 'Y', 'Élixir', 'One Million', 'N°5', 'Oud & Roses',
  'Aventus Cologne', 'Sauvage Elixir', 'Santal 33', 'Another 13', 'Bleu', 'Libre', 'Mon Paris', 'Privé', 'Diamonds', 'Twin Note', 'Fix Me'];
const VARIANTS = [null, null, null, 'Eau de Parfum', 'Eau de Toilette', 'Parfum', 'Limited Edition', 'Perfume Oil'];
const slug = text => text.normalize('NFD').replace(/[̀-ͯ]/g, '').toLowerCase().replace(/[^a-z0-9]+/g, '-').replace(/^-|-$/g, '');
const hex = text => { let h = 2166136261; for (const c of text) h = Math.imul(h ^ c.codePointAt(0), 16777619) >>> 0; return h.toString(16).padStart(8, '0').slice(0, 6); };
const base = { path: null, mediaKey: null, image: null, name: '', brand: '', variant: null, year: null, gender: null, rating: null, votes: null };
/** A listing of a perfume: with its page address or without, with its own photo, another's, or none. */
function listing() {
  const brand = r.pick(HOUSES), name = r.pick(NAMES), variant = r.pick(VARIANTS);
  const item = {
    ...base, name, brand, variant,
    year: r.pick([null, null, 2015, 2015, 2016, 2020, 1996, 0]),
    gender: r.pick([null, null, 'male', 'female', 'unisex']),
    rating: r.pick([null, null, 8, 7.5, 8.41, 6.03, 0]),
    votes: r.pick([null, null, 0, 1, 40, 900, 8900, 123456]),
  };
  const page = `${brand.replace(/ /g, '_')}/${slug(name)}${variant ? `-${slug(variant)}` : ''}${r.chance(1, 8) ? `-${item.year ?? 2}` : ''}`;
  if (r.chance(13, 20)) item.path = page;
  else if (r.chance(1, 40)) item.path = '';
  const photo = r.below(20);
  const own = `${slug(name)}${variant ? `-${slug(variant)}` : ''}-${slug(brand)}`;
  const key = hex(`${brand}|${name}|${variant}|${r.chance(1, 6) ? r.below(3) : ''}`);
  const file = (key, words) => `perfumes/${key.slice(0, 2)}/${key}${r.pick(['-', '_'])}${words}_1200.jpg`;
  if (photo < 8) Object.assign(item, { mediaKey: key, image: file(key, own) });
  else if (photo < 10) {
    // Another perfume's photo, shown in this one's place
    const other = `${slug(r.pick(NAMES))}-${slug(r.pick(HOUSES))}`;
    const decoy = hex(other);
    Object.assign(item, { mediaKey: decoy, image: file(decoy, other) });
  } else if (photo < 12) Object.assign(item, { mediaKey: key, image: file(key, `${slug(name)}-old-house-name`) });
  else if (photo < 13) Object.assign(item, { mediaKey: key });
  else if (photo < 14) Object.assign(item, { mediaKey: hex(`${key}x`), image: file(hex(`${key}x`), `something-else-${slug(brand)}`) });
  else if (photo === 14 && r.chance(1, 4)) Object.assign(item, { mediaKey: r.pick(['', key]), image: '' });
  return item;
}
const TABLES = [
  "SELECT id, path, media_key, image, name, brand, variant, year, typeof(year), gender, rating, typeof(rating), votes, typeof(votes), search_text, similar, notes_estimated, barcode FROM catalog ORDER BY id",
  "SELECT id, priority, attempts FROM image_jobs ORDER BY id",
  "SELECT id, bounds, model, source, aspect, typeof(aspect), pinned FROM image_meta ORDER BY id",
  "SELECT id, width, type, hex(data) FROM image_cache_v4 ORDER BY id, width",
  "SELECT id, width, hex(data) FROM image_plain ORDER BY id, width",
  "SELECT key, ids FROM list_cache ORDER BY key",
  "SELECT query, result_count FROM live_queries ORDER BY query",
  "SELECT id FROM first_missing ORDER BY id",
  "SELECT rowid, search_text FROM catalog_fts ORDER BY rowid",
];
const dump = () => { for (const query of TABLES) step('rows', query); };

// --- the Jest tests' own sequences (tests/catalog/catalog.test.ts), as one run ---
step('upsertItem', { ...base, path: 'maison-tahite/i-ristretto', name: 'I_Ristretto', brand: 'Maison Tahité' });
step('upsertItem', { ...base, path: 'maison-tahite/sel-vanille', name: 'Sel_Vanille', brand: 'Maison Tahité' });
step('houseAtFirst', 'Maison Tahité', false);
step('houseAtFirst', 'Maison Tahité – Officine Creative Profumi', false);
step('houseAtFirst', 'Maison Tahité – Officine Creative Profumi', true);
step('houseAtFirst', 'Maison Inconnue', false);
['Code', 'Si', 'Acqua'].forEach((name, i) => step('upsertItem', { ...base, path: `Giorgio_Armani/${name}`, name, brand: 'Giorgio Armani', votes: i }));
step('upsertItem', { ...base, path: 'Emporio_Armani/Diamonds', name: 'Diamonds', brand: 'Emporio Armani' });
step('houseAtFirst', 'Emporio Armani', false);
step('houseAtFirst', 'Giorgio Armani', true);
step('houseAtFirst', 'Armani', false);
step('upsertItem', { ...base, path: 'Armani/Prive', name: 'Privé', brand: 'Armani' });
step('houseAtFirst', 'Armani', false);
for (const brand of ['', ' ', 'A', 'a b', 'The', '&', 'Tahité', 'Maison', 'maison tahite', 'MAISON  TAHITÉ', 'Officine Tahité Maison', 'Armani Giorgio', 'Giorgio', 'Emporio Giorgio Armani']) {
  step('houseAtFirst', brand, false);
  step('houseAtFirst', brand, true);
}
const aventus = step('upsertItem', { ...base, path: 'Creed/aventus', mediaKey: '66dd48', name: 'Aventus', brand: 'Creed', votes: 1 });
step('upsertItem', { ...base, path: 'Creed/aventus', name: 'Aventus', brand: 'Creed', votes: 8900 });
step('getById', aventus);
step('upsertItem', { ...base, mediaKey: 'f7f71f', name: 'Club de Nuit Intense Man', brand: 'Armaf' });
step('upsertItem', { ...base, path: 'Armaf/club', mediaKey: 'f7f71f', name: 'Club de Nuit Intense Man', brand: 'Armaf' });
const chergui = step('upsertItem', { ...base, path: 'Serge_Lutens/chergui-limited', mediaKey: 'c4e761', name: 'Chergui', brand: 'Serge Lutens', variant: 'Limited Edition', year: 2019, rating: 8.1, votes: 40 });
step('count');
step('upsertItem', { ...base, name: 'Chergui', brand: 'Serge Lutens', variant: 'Limited Edition' });
step('upsertItem', { ...base, name: 'CHERGUI', brand: 'Serge  Lutens', variant: 'Limited Edition' });
step('getById', chergui);
step('upsertItem', { ...base, name: 'Chergui', brand: 'Serge Lutens' });
step('upsertItem', { ...base, name: 'Chergui', brand: 'Serge Lutens' });
step('count');
step('upsertItem', { ...base, path: 'Tom_Ford/black-orchid-parfum', name: 'Black Orchid', brand: 'Tom Ford', variant: 'Parfum', votes: 30 });
step('upsertItem', { ...base, path: 'Tom_Ford/black-orchid-parfum-2020', name: 'Black Orchid', brand: 'Tom Ford', variant: 'Parfum', year: 2020, votes: 900 });
step('upsertItem', { ...base, name: 'Black Orchid', brand: 'Tom Ford', variant: 'Parfum' });
step('upsertItem', { ...base, path: 'Le_Labo/tonka-25-oil', name: 'Tonka 25', brand: 'Le Labo', variant: 'Perfume Oil' });
for (let i = 0; i < 2; i++) step('upsertItem', { ...base, mediaKey: 'aa11bb', image: 'perfumes/aa/aa11bb_tonka-25-perfume-oil-le-labo_1200.jpg', name: 'Tonka 25', brand: 'Le Labo', variant: 'Perfume Oil' });
step('candidates', 'avnetus', 300);
step('candidates', 'cr', 300);
step('recentlyQueried', 'Aventus');
step('markQueried', 'Aventus', 3);
step('recentlyQueried', 'aventus');
// Photos that are not the perfume's own
const own = { ...base, path: 'Creed/own-photo', mediaKey: '66dd49', image: 'perfumes/66/66dd49_own-photo-creed_1200.jpg', name: 'Own Photo', brand: 'Creed' };
const decoy = { mediaKey: '0d9e6c', image: 'perfumes/0d/0d9e6c-ippi-patchouli-essence-de-parfum-carrement-belle_1200.jpg' };
step('upsertItem', own);
step('getById', step('upsertItem', { ...own, ...decoy, votes: 9000 }));
const noPhoto = step('upsertItem', { ...base, path: 'Tom_Ford/No_Photo_Yet', name: 'No Photo Yet', brand: 'Tom Ford', ...decoy });
step('getById', noPhoto);
step('upsertItem', { ...base, path: 'Tom_Ford/No_Photo_Yet', name: 'No Photo Yet', brand: 'Tom Ford', mediaKey: 'abc123', image: 'perfumes/ab/abc123-no-photo-yet-tom-ford_1200.jpg' });
step('getById', noPhoto);
step('getById', step('upsertItem', { ...base, path: 'Carrement_Belle/ippi-patchouli', name: 'ippi patchouli', brand: 'Carrement Belle', ...decoy }));
step('getById', step('upsertItem', { ...base, name: 'Delina', brand: 'Parfums de Marly', ...decoy }));
const fixMe = step('upsertItem', { ...base, path: 'Byredo/Fix_Me', name: 'Fix Me', brand: 'Byredo' });
step('sql', `UPDATE catalog SET media_key = '48b07c', image = 'perfumes/48/48b07c-embrace-leighton-denny_1200.jpg' WHERE id = ${fixMe}`);
for (const [key, words] of [['111aaa', 'fix-me-old-house-name'], ['222bbb', 'fix-me-byredo'], ['333ccc', 'something-else-byredo']]) {
  step('upsertItem', { ...base, path: 'Byredo/Fix_Me', name: 'Fix Me', brand: 'Byredo', mediaKey: key, image: `perfumes/${key.slice(0, 2)}/${key}-${words}_1200.jpg` });
  step('getById', fixMe);
}
dump();

// --- perfumes the second source's search found first, and the listing that later describes them ---
for (const [name, brand, year, gender, sid] of [
  ['Vanextasy', 'Maison Francis Kurkdjian', 2020, null, 501], ['Reflection 45 Man', 'Hermès', 2020, 'male', 502], ['Sauvage Eau de Parfum', 'Dior', 2018, null, 503],
  ['Philosykos', 'By Kilian', 1996, 'unisex', 504], ['Angels\' Share', 'Kilian', null, null, null], ['Twin Note', 'Reef', 2015, null, 505], ['Twin Note', 'Reef', 2015, null, 506],
  ['Original', '4711', null, '', 507], ['Élixir', 'D.S. & Durga', 2016, 'female', 508],
]) {
  const id = step('insertFromSearch', { name, brand, year, gender });
  // The link to the second source, as second.setLink writes it; without a page there (`sid`) an entry does not wait for the first source
  step('sql', `INSERT INTO second_link (id, sid) VALUES (${id}, ${sid ?? 'NULL'})`);
  step('getById', id);
}
for (const listed of [
  { ...base, path: 'Maison_Francis_Kurkdjian/vanexstasy', name: 'Vanexstasy', brand: 'Maison Francis Kurkdjian', year: 2020 },
  { ...base, path: 'Hermes/reflection-45', name: 'Reflection 45', brand: 'Hermès', year: 2020, gender: 'male' },
  { ...base, path: 'Dior/sauvage-edp', mediaKey: 'dd0001', image: 'perfumes/dd/dd0001-sauvage-eau-de-parfum-dior_1200.jpg', name: 'Sauvage', brand: 'Christian Dior', variant: 'Eau de Parfum', year: 2018, votes: 5 },
  { ...base, path: 'Kilian/philosykos', name: 'Philosykos', brand: 'Kilian', variant: 'Eau de Toilette', year: 2012 },
  { ...base, path: 'Kilian/angels-share', name: 'Angels\' Share', brand: 'By Kilian' },
  { ...base, path: 'Reef/twin-note', name: 'Twin Note', brand: 'Reef', year: 2015 },
  { ...base, mediaKey: '471101', image: 'perfumes/47/471101-original-4711_1200.jpg', name: 'Original', brand: '4711', variant: 'Eau de Cologne' },
  { ...base, path: 'DS_Durga/elixir', name: 'Elixir', brand: 'DS&Durga', year: 2016, gender: 'female', rating: 7, votes: 12 },
  { ...base, path: 'DS_Durga/elixir', name: 'Elixir', brand: 'DS&Durga', mediaKey: 'dd0001', image: 'perfumes/dd/dd0001-elixir-ds-durga_1200.jpg' },
]) step('getById', step('upsertItem', listed));
dump();

// --- what is kept beside the perfumes ---
step('missingAtFirst', aventus);
step('markMissingAtFirst', aventus);
step('markMissingAtFirst', aventus);
step('missingAtFirst', aventus);
step('sql', `UPDATE first_missing SET checked_at = datetime('now', '-13 days') WHERE id = ${aventus}`);
step('missingAtFirst', aventus);
step('sql', `UPDATE first_missing SET checked_at = datetime('now', '-15 days') WHERE id = ${aventus}`);
step('missingAtFirst', aventus);
for (const [query, found] of [['Sauvage', 0], ['Élixir N°5 100ml', 2], ['', 1], ['Sauvage', 4], ['creed aventus', 0]]) {
  step('recentlyQueried', query);
  step('markQueried', query, found);
  step('recentlyQueried', query);
}
step('sql', "UPDATE live_queries SET fetched_at = datetime('now', '-2 days')");
for (const query of ['Sauvage', 'elixir no 5', 'creed aventus', 'CREED  Aventus', 'Aventus']) step('recentlyQueried', query);
step('sql', "UPDATE live_queries SET fetched_at = datetime('now', '-8 days')");
for (const query of ['Sauvage', 'Aventus']) step('recentlyQueried', query);
step('getSimilar', aventus);
step('getSimilar', 999999);
step('setSimilar', aventus, [{ id: 2, similarity: 0.5 }, { id: 3 }, { id: 4, similarity: 1 }, { id: 5, similarity: 0.123456789 }]);
step('getSimilar', aventus);
step('setSimilar', aventus, []);
step('getSimilar', aventus);
step('setSimilar', 999999, [{ id: 1 }]);
step('getList', 'k');
step('setList', 'k', [1, 2]);
step('getList', 'k');
step('setList', 'k', []);
step('setList', 'brand:Maison Tahité', [3, 1, 2, 9007199254740991]);
step('getList', 'k');
step('sql', "UPDATE list_cache SET fetched_at = datetime('now', '-90 minutes') WHERE key = 'k'");
step('getList', 'k');
step('getList', 'brand:Maison Tahité');
for (const [id, width, data] of [[20, 240, 'p'], [20, 720, 'pp'], [21, 240, ''], [20, 240, 'again'], [22, 240, 'é😀\u0000x']]) {
  step('hasFinalImage', id, width);
  step('getPlainImage', id, width);
  step('setPlainImage', id, width, data);
  step('getPlainImage', id, width);
  step('getImage', id, width);
  step('setImage', id, width, r.pick(['image/webp', 'image/png']), `final ${data}`);
  step('hasFinalImage', id, width);
  step('getImage', id, width);
  step('imageRenderedAt', id);
}
step('setImage', 30, 240, 'image/webp', 'a');
step('setImage', 30, 720, 'image/webp', 'b');
step('setImage', aventus, 240, 'image/webp', 'x');
step('finalImageIds', 240);
step('finalImageIds', 720);
step('finalImageIds', 100);
step('finalImageIdsWithoutMeta', 240);
step('getImageMeta', 30);
step('setImageMeta', 30, { x: 12, y: 0.5, w: 100.25, h: 300 }, 'model-a', 'second', 0.334);
step('getImageMeta', 30);
step('setImageMeta', 30, null, undefined, undefined, undefined);
step('getImageMeta', 30);
step('setImageMeta', 20, { x: 0, y: 0, w: 1, h: 1 }, undefined, 'first', null);
step('setImageMeta', 21, { x: 1e-7, y: 1e21, w: 0.1, h: -0 }, 'model-b', undefined, 1);
step('setImageMeta', aventus, null, 'model-c', undefined, 2.5);
step('setImageBounds', 22, { x: 5, y: 6, w: 7, h: 8 }, '2026-01-02 03:04:05');
step('setImageBounds', 30, { x: 9, y: 9, w: 9, h: 9 }, '2020-01-01 00:00:00');
step('setImageBounds', 23, null, '2026-05-06 07:08:09');
for (const id of [20, 21, 22, 23, 30, aventus, 404]) step('getImageMeta', id);
step('imagesWithoutAspect');
step('setImageAspect', 22, 0.75);
step('setImageAspect', 404, 1);
step('imagesWithoutAspect');
step('finalImageIdsWithoutMeta', 240);
step('finalImageIdsWithoutMeta', 720);
step('pinnedImages');
step('setImagePinned', aventus, 'by hand: a photo of the box');
step('setImagePinned', 30, 'nowhere');
step('setImagePinned', chergui, 'no meta row');
step('pinnedImages');
step('setImagePinned', aventus, null);
step('pinnedImages');
step('getImageMeta', aventus);
step('deleteFinalImages', 30);
step('hasFinalImage', 30, 240);
step('hasFinalImage', 30, 720);
step('getImageMeta', 30);
step('imageRenderedAt', 30);
step('imageRenderedAt', 404);
step('notesEstimated', aventus);
step('setNotesEstimated', aventus, true);
step('notesEstimated', aventus);
step('setNotesEstimated', aventus, false);
step('notesEstimated', aventus);
step('notesEstimated', 999999);
step('setBarcode', aventus, '3508441001114');
step('setBarcode', chergui, '');
dump();

// --- the image queue ---
// (tests/catalog/catalog.test.ts: by priority, newest first, giving up after 3 failures; the
// time stamps are set so that "newest" does not depend on the second a step runs in)
const stamps = () => step('sql', "UPDATE image_jobs SET added_at = datetime('2026-01-01', '+' || rowid || ' seconds') WHERE added_at > datetime('now', '-1 minute')");
step('nextImageJob');
step('imageQueueLength');
for (const [id, priority] of [[10, 1], [11, 1], [12, 2]]) { step('enqueueImageJob', id, priority); step('sql', `UPDATE image_jobs SET added_at = datetime('now', '-${60 - id} minutes') WHERE id = ${id}`); }
step('nextImageJob');
step('finishImageJob', 12);
step('nextImageJob');
step('enqueueImageJob', 10, 2);
step('nextImageJob');
for (let i = 0; i < 3; i++) step('failImageJob', 10, false);
step('nextImageJob');
step('imageQueueLength');
step('imageJobQueued', 10);
step('imageJobQueued', 12);
// A job that gave up gets new tries an hour later, however often it is asked for meanwhile
step('sql', 'DELETE FROM image_jobs');
step('enqueueImageJob', 900001, 2);
step('sql', "UPDATE image_jobs SET added_at = datetime('now', '-3 hours') WHERE id = 900001");
for (let i = 0; i < 3; i++) step('failImageJob', 900001, false);
step('enqueueImageJob', 900001, 2);
step('nextImageJob');
step('sql', "UPDATE image_jobs SET added_at = datetime('now', '-50 minutes') WHERE id = 900001");
step('enqueueImageJob', 900001, 2);
step('enqueueImageJob', 900001, 2);
step('nextImageJob');
step('rows', "SELECT added_at < datetime('now', '-49 minutes') AS kept, attempts, priority FROM image_jobs WHERE id = 900001");
step('sql', "UPDATE image_jobs SET added_at = datetime('now', '-61 minutes') WHERE id = 900001");
step('enqueueImageJob', 900001, 1);
step('nextImageJob');
step('rows', 'SELECT attempts, priority FROM image_jobs WHERE id = 900001');
step('finishImageJob', 900001);
// Giving up at once, and a lower priority that changes nothing
step('enqueueImageJob', 7, 5);
step('failImageJob', 7, true);
step('rows', "SELECT attempts, priority, added_at > datetime('now', '-1 minute') FROM image_jobs WHERE id = 7");
step('failImageJob', 7, true);
step('failImageJob', 7, false);
step('rows', 'SELECT attempts FROM image_jobs WHERE id = 7');
step('enqueueImageJob', 8, 5);
step('sql', "UPDATE image_jobs SET added_at = datetime('now', '-10 minutes') WHERE id = 8");
step('enqueueImageJob', 8, 4);
step('rows', "SELECT priority, added_at < datetime('now', '-9 minutes') FROM image_jobs WHERE id = 8");
step('enqueueImageJob', 8, 5);
step('rows', "SELECT priority, added_at > datetime('now', '-1 minute') FROM image_jobs WHERE id = 8");
step('failImageJob', 8, false);
step('failImageJob', 404, true);
step('rows', 'SELECT id, attempts, priority FROM image_jobs ORDER BY id');
step('sql', 'DELETE FROM image_jobs');
step('enqueueUnrendered', 3, -1);
step('rows', 'SELECT id, priority, attempts FROM image_jobs ORDER BY id');
step('enqueueUnrendered', 1000, 0);
step('enqueueUnrendered', 1000, 0);
step('enqueueUnrendered', 0, 0);
dump();

// --- many perfumes, many questions ---
const ids = [];
const queries = () => {
  const one = listing();
  return r.pick(corpus.labels(r, { brand: one.brand, name: one.name, variant: one.variant }));
};
for (let i = 0; i < 1400; i++) {
  const what = r.below(100);
  if (what < 55) {
    const id = step('upsertItem', listing());
    if (typeof id === 'number') ids.push(id);
  } else if (what < 60) {
    const found = step('upsertItems', Array.from({ length: 1 + r.below(6) }, listing));
    if (Array.isArray(found)) for (const one of found) ids.push(one.id);
  } else if (what < 64) {
    const one = listing();
    const id = step('insertFromSearch', { name: `${one.name} ${one.variant ?? ''}`.trim(), brand: one.brand, year: one.year, gender: one.gender });
    step('sql', `INSERT INTO second_link (id, sid) VALUES (${id}, ${r.chance(1, 5) ? 'NULL' : 7000 + i})`);
    ids.push(id);
  } else if (what < 76) step('candidates', queries(), r.pick([300, 300, 300, 5, 20, 1, 0]));
  else if (what < 79) step('candidates', r.pick(['', 'a', 'y', 'cr', 'di or', 'no 5', 'one million', 'edp', 'the of', 'eau de parfum', '33', '5', 'x'.repeat(50), 'élixir', 'creed aventus eau de parfum 100ml', corpus.madeUp(r)]), r.pick([300, 10]));
  else if (what < 84) step('houseAtFirst', r.chance(1, 3) ? corpus.withSlip(r, r.pick(HOUSES)) : r.pick([...HOUSES, 'Maison', 'Giorgio', 'Parfums', 'Tom', 'Saint Laurent', 'Durga']), r.chance(1, 3));
  else if (what < 88 && ids.length) step('getById', r.pick(ids));
  else if (what < 91 && ids.length) step('getByIds', Array.from({ length: r.below(6) }, () => (r.chance(1, 6) ? 999000 + r.below(9) : r.pick(ids))));
  else if (what < 93) step('count');
  else if (what < 97 && ids.length) {
    const id = r.pick(ids);
    const which = r.below(4);
    if (which < 2) step('enqueueImageJob', id, r.below(4));
    else if (which === 2) step('failImageJob', id, r.chance(1, 4));
    else step('finishImageJob', id);
    stamps();
    step('nextImageJob');
    step('imageQueueLength');
  } else if (ids.length) {
    step('enqueueUnrendered', r.below(5), r.below(3) - 1);
    stamps();
    step('nextImageJob');
  }
}
step('upsertItems', []);
step('getByIds', []);
dump();
corpus.write('catalog', 'store', steps);
