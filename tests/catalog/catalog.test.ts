import Database from 'better-sqlite3';

const mem = new Database(':memory:');
jest.mock('../../src/database/database', () => ({ __esModule: true, default: { getDb: () => mem } }));

import * as catalog from '../../src/catalog/catalog';
import type { ListingItem } from '../../src/catalog/source';

const base: ListingItem = {
  path: null, mediaKey: null, image: null, name: '', brand: '', variant: null, year: null, gender: null, rating: null, votes: null,
};

beforeAll(() => catalog.initCatalog());

describe('a house as the first source has it', () => {
  it('is read from the perfumes of that house the catalog holds: its name there and its page address', () => {
    catalog.upsertItem({ ...base, path: 'maison-tahite/i-ristretto', name: 'I_Ristretto', brand: 'Maison Tahité' });
    catalog.upsertItem({ ...base, path: 'maison-tahite/sel-vanille', name: 'Sel_Vanille', brand: 'Maison Tahité' });
    expect(catalog.houseAtFirst('Maison Tahité')).toEqual({ name: 'Maison Tahité', slug: 'maison-tahite' });
    // The same house written longer, as the other source does
    expect(catalog.houseAtFirst('Maison Tahité – Officine Creative Profumi')).toEqual({ name: 'Maison Tahité', slug: 'maison-tahite' });
    expect(catalog.houseAtFirst('Maison Tahité – Officine Creative Profumi', true)).toBeNull();
    expect(catalog.houseAtFirst('Maison Inconnue')).toBeNull();
  });

  it('is the house of that very name when another house shares a word with it', () => {
    for (const [i, name] of ['Code', 'Si', 'Acqua'].entries()) catalog.upsertItem({ ...base, path: `Giorgio_Armani/${name}`, name, brand: 'Giorgio Armani', votes: i });
    catalog.upsertItem({ ...base, path: 'Emporio_Armani/Diamonds', name: 'Diamonds', brand: 'Emporio Armani' });
    expect(catalog.houseAtFirst('Emporio Armani')).toEqual({ name: 'Emporio Armani', slug: 'Emporio_Armani' });
    expect(catalog.houseAtFirst('Giorgio Armani', true)).toEqual({ name: 'Giorgio Armani', slug: 'Giorgio_Armani' });
    // "Armani" alone could be either; the catalog's best-known house with the word is taken...
    expect(catalog.houseAtFirst('Armani')).toEqual({ name: 'Giorgio Armani', slug: 'Giorgio_Armani' });
    // ...unless a house is written exactly so, however few of its perfumes are held
    catalog.upsertItem({ ...base, path: 'Armani/Prive', name: 'Privé', brand: 'Armani' });
    expect(catalog.houseAtFirst('Armani')).toEqual({ name: 'Armani', slug: 'Armani' });
  });
});

describe('catalog', () => {
  it('upserts by path and keeps ids stable', () => {
    const id = catalog.upsertItem({ ...base, path: 'Creed/aventus', mediaKey: '66dd48', name: 'Aventus', brand: 'Creed', votes: 1 });
    const again = catalog.upsertItem({ ...base, path: 'Creed/aventus', name: 'Aventus', brand: 'Creed', votes: 8900 });
    expect(again).toBe(id);
    expect(catalog.getById(id)).toMatchObject({ votes: 8900, media_key: '66dd48' });
  });

  it('links an image-only entry to its page later', () => {
    const id = catalog.upsertItem({ ...base, mediaKey: 'f7f71f', name: 'Club de Nuit Intense Man', brand: 'Armaf' });
    expect(catalog.upsertItem({ ...base, path: 'Armaf/club', mediaKey: 'f7f71f', name: 'Club de Nuit Intense Man', brand: 'Armaf' })).toBe(id);
    expect(catalog.getById(id)?.path).toBe('Armaf/club');
  });

  it('a listing with neither a page address nor a photo joins the entry of that name, and adds none', () => {
    const count = () => catalog.count();
    const id = catalog.upsertItem({ ...base, path: 'Serge_Lutens/chergui-limited', mediaKey: 'c4e761', name: 'Chergui', brand: 'Serge Lutens', variant: 'Limited Edition', year: 2019, rating: 8.1, votes: 40 });
    const before = count();
    // As in a page's "similar perfumes" strip when the perfume has no photo: a name, nothing else
    const card = { ...base, name: 'Chergui', brand: 'Serge Lutens', variant: 'Limited Edition' };
    expect(catalog.upsertItem(card)).toBe(id);
    expect(catalog.upsertItem({ ...card, name: 'CHERGUI', brand: 'Serge  Lutens' })).toBe(id);
    expect(count()).toBe(before);
    // The entry is as it was: the card has nothing to add
    expect(catalog.getById(id)).toMatchObject({ path: 'Serge_Lutens/chergui-limited', media_key: 'c4e761', name: 'Chergui', year: 2019, rating: 8.1, votes: 40 });
    // Another variant of the name is another perfume
    const plain = catalog.upsertItem({ ...base, name: 'Chergui', brand: 'Serge Lutens' });
    expect(plain).not.toBe(id);
    // ...known by its name alone, and found by it at the next reading
    expect(catalog.upsertItem({ ...base, name: 'Chergui', brand: 'Serge Lutens' })).toBe(plain);
    expect(count()).toBe(before + 1);
  });

  it('of several entries of one name, such a listing joins the one with a page, then the best known', () => {
    const old = catalog.upsertItem({ ...base, path: 'Tom_Ford/black-orchid-parfum', name: 'Black Orchid', brand: 'Tom Ford', variant: 'Parfum', votes: 30 });
    const known = catalog.upsertItem({ ...base, path: 'Tom_Ford/black-orchid-parfum-2020', name: 'Black Orchid', brand: 'Tom Ford', variant: 'Parfum', year: 2020, votes: 900 });
    expect(known).not.toBe(old);
    expect(catalog.upsertItem({ ...base, name: 'Black Orchid', brand: 'Tom Ford', variant: 'Parfum' })).toBe(known);
  });

  it('a listing with a photo of its own is still found by that photo, not by its name', () => {
    const byName = catalog.upsertItem({ ...base, path: 'Le_Labo/tonka-25-oil', name: 'Tonka 25', brand: 'Le Labo', variant: 'Perfume Oil' });
    const byPhoto = catalog.upsertItem({ ...base, mediaKey: 'aa11bb', image: 'perfumes/aa/aa11bb_tonka-25-perfume-oil-le-labo_1200.jpg', name: 'Tonka 25', brand: 'Le Labo', variant: 'Perfume Oil' });
    expect(byPhoto).not.toBe(byName);
    expect(catalog.upsertItem({ ...base, mediaKey: 'aa11bb', image: 'perfumes/aa/aa11bb_tonka-25-perfume-oil-le-labo_1200.jpg', name: 'Tonka 25', brand: 'Le Labo', variant: 'Perfume Oil' })).toBe(byPhoto);
  });

  it('finds candidates by fuzzy trigrams and short prefixes', () => {
    const typo = catalog.candidates('avnetus').map((r) => r.name);
    expect(typo).toContain('Aventus');
    expect(catalog.candidates('cr').map((r) => r.brand)).toContain('Creed');
  });

  it('remembers live lookups', () => {
    expect(catalog.recentlyQueried('Aventus')).toBe(false);
    catalog.markQueried('Aventus', 3);
    expect(catalog.recentlyQueried('aventus')).toBe(true);
  });

  it('queues image jobs by priority, newest first, and gives up after 3 failures', () => {
    catalog.enqueueImageJob(10, 1);
    catalog.enqueueImageJob(11, 1);
    catalog.enqueueImageJob(12, 2);
    expect(catalog.nextImageJob()).toBe(12);
    catalog.finishImageJob(12);
    expect(catalog.nextImageJob()).toBe(11); // most recent of equal priority
    catalog.enqueueImageJob(10, 2); // viewed: jumps ahead
    expect(catalog.nextImageJob()).toBe(10);
    for (let i = 0; i < 3; i++) catalog.failImageJob(10);
    expect(catalog.nextImageJob()).toBe(11);
    expect(catalog.imageQueueLength()).toBe(1);
  });

  it('knows whether the final image or a plain fallback is stored', () => {
    expect(catalog.hasFinalImage(20, 240)).toBe(false);
    catalog.setPlainImage(20, 240, Buffer.from('p'));
    expect(catalog.getPlainImage(20, 240)?.toString()).toBe('p');
    catalog.setImage(20, 240, 'image/webp', Buffer.from('f'));
    expect(catalog.hasFinalImage(20, 240)).toBe(true);
  });

  it('lists and deletes final images', () => {
    catalog.setImage(30, 240, 'image/webp', Buffer.from('a'));
    catalog.setImage(30, 720, 'image/webp', Buffer.from('b'));
    expect(catalog.finalImageIds(240)).toContain(30);
    catalog.deleteFinalImages(30);
    expect(catalog.hasFinalImage(30, 240) || catalog.hasFinalImage(30, 720)).toBe(false);
  });

  it('stores lists, similar ids and images', () => {
    catalog.setList('k', [1, 2]);
    expect(catalog.getList('k')?.ids).toEqual([1, 2]);
    catalog.setSimilar(1, [{ id: 2, similarity: 0.5 }]);
    expect(catalog.getSimilar(1)).toEqual([{ id: 2, similarity: 0.5 }]);
    catalog.setImage(1, 240, 'image/webp', Buffer.from('x'));
    expect(catalog.getImage(1, 240)?.data.toString()).toBe('x');
  });
});

describe('image jobs that gave up', () => {
  const { rawDb, enqueueImageJob, failImageJob, nextImageJob, finishImageJob } = require('../../src/catalog/catalog');
  it('get new tries an hour after giving up, however often the image is asked for meanwhile', () => {
    const db = rawDb();
    db.prepare('DELETE FROM image_jobs').run();
    enqueueImageJob(900001, 2);
    db.prepare("UPDATE image_jobs SET added_at = datetime('now', '-3 hours') WHERE id = 900001").run();
    for (let i = 0; i < 3; i++) failImageJob(900001);
    // Giving up starts the hour (not the first request, three hours ago)
    enqueueImageJob(900001, 2);
    expect(nextImageJob()).toBeNull();
    // 50 minutes later, asked for again and again at the same priority: still waiting, and the clock was not reset
    db.prepare("UPDATE image_jobs SET added_at = datetime('now', '-50 minutes') WHERE id = 900001").run();
    enqueueImageJob(900001, 2);
    enqueueImageJob(900001, 2);
    expect(nextImageJob()).toBeNull();
    expect(db.prepare("SELECT added_at < datetime('now', '-49 minutes') AS kept FROM image_jobs WHERE id = 900001").get()).toEqual({ kept: 1 });
    db.prepare("UPDATE image_jobs SET added_at = datetime('now', '-61 minutes') WHERE id = 900001").run();
    enqueueImageJob(900001, 1);
    expect(nextImageJob()).toBe(900001);
    expect(db.prepare('SELECT attempts, priority FROM image_jobs WHERE id = 900001').get()).toEqual({ attempts: 0, priority: 2 });
    finishImageJob(900001);
  });
});

describe('upgrading a database from an earlier build of the second source', () => {
  it('adds the columns that build did not have', () => {
    const { rawDb, initCatalog } = require('../../src/catalog/catalog');
    const db = rawDb();
    db.exec(`
      DROP TABLE second_brand;
      DROP TABLE second_link;
      CREATE TABLE second_brand (key TEXT PRIMARY KEY, entries TEXT NOT NULL, fetched_at DATETIME NOT NULL DEFAULT (datetime('now')));
      CREATE TABLE second_link (id INTEGER PRIMARY KEY, sid INTEGER, path TEXT, photo INTEGER, checked_at DATETIME NOT NULL DEFAULT (datetime('now')));
    `);
    initCatalog();
    const columns = (table: string) => (db.prepare(`SELECT name FROM pragma_table_info('${table}')`).all() as Array<{ name: string }>).map((c) => c.name);
    expect(columns('second_brand')).toContain('failed');
    expect(columns('second_link')).toContain('photo_tried_at');
  });
});

describe('photos that are not the perfume\'s own', () => {
  // The first source sometimes shows another perfume's photo as the main image of a page
  const aventus = { ...base, path: 'Creed/own-photo', mediaKey: '66dd48', image: 'perfumes/66/66dd48_own-photo-creed_1200.jpg', name: 'Own Photo', brand: 'Creed' };
  const decoy = { mediaKey: '0d9e6c', image: 'perfumes/0d/0d9e6c-ippi-patchouli-essence-de-parfum-carrement-belle_1200.jpg' };

  it('do not replace an entry\'s photo or the key it is found by', () => {
    const id = catalog.upsertItem(aventus);
    expect(catalog.upsertItem({ ...aventus, ...decoy, votes: 9000 })).toBe(id);
    expect(catalog.getById(id)).toMatchObject({ media_key: '66dd48', image: aventus.image, votes: 9000 });
  });

  it('are not stored with a new entry', () => {
    const id = catalog.upsertItem({ ...base, path: 'Tom_Ford/No_Photo_Yet', name: 'No Photo Yet', brand: 'Tom Ford', ...decoy });
    expect(catalog.getById(id)).toMatchObject({ media_key: null, image: null });
    // ...and its own photo is taken when a listing brings it
    catalog.upsertItem({ ...base, path: 'Tom_Ford/No_Photo_Yet', name: 'No Photo Yet', brand: 'Tom Ford', mediaKey: 'abc123', image: 'perfumes/ab/abc123-no-photo-yet-tom-ford_1200.jpg' });
    expect(catalog.getById(id)).toMatchObject({ media_key: 'abc123', image: 'perfumes/ab/abc123-no-photo-yet-tom-ford_1200.jpg' });
  });

  it('do not turn the perfume they really show into another one', () => {
    const real = catalog.upsertItem({ ...base, path: 'Carrement_Belle/ippi-patchouli', name: 'ippi patchouli', brand: 'Carrement Belle', ...decoy });
    expect(catalog.getById(real)).toMatchObject({ media_key: '0d9e6c' });
    // An entry without a path (from a strip of similar perfumes) is found by its photo's key:
    // not when the photo is someone else's
    const other = catalog.upsertItem({ ...base, name: 'Delina', brand: 'Parfums de Marly', ...decoy });
    expect(other).not.toBe(real);
    expect(catalog.getById(real)).toMatchObject({ name: 'ippi patchouli', brand: 'Carrement Belle', path: 'Carrement_Belle/ippi-patchouli' });
    expect(catalog.getById(other)).toMatchObject({ name: 'Delina', media_key: null, image: null });
  });

  it('replace a photo that is someone else\'s, and a photo that only partly fits replaces none', () => {
    // stored before photos were checked: another perfume's
    const id = catalog.upsertItem({ ...base, path: 'Byredo/Fix_Me', name: 'Fix Me', brand: 'Byredo' });
    mem.prepare("UPDATE catalog SET media_key = '48b07c', image = 'perfumes/48/48b07c-embrace-leighton-denny_1200.jpg' WHERE id = ?").run(id);
    // the house is spelt differently in the file name: fits partly, and is better than a stranger's
    catalog.upsertItem({ ...base, path: 'Byredo/Fix_Me', name: 'Fix Me', brand: 'Byredo', mediaKey: '111aaa', image: 'perfumes/11/111aaa-fix-me-old-house-name_1200.jpg' });
    expect(catalog.getById(id)).toMatchObject({ media_key: '111aaa' });
    // ...but it does not replace a photo that fits
    catalog.upsertItem({ ...base, path: 'Byredo/Fix_Me', name: 'Fix Me', brand: 'Byredo', mediaKey: '222bbb', image: 'perfumes/22/222bbb-fix-me-byredo_1200.jpg' });
    catalog.upsertItem({ ...base, path: 'Byredo/Fix_Me', name: 'Fix Me', brand: 'Byredo', mediaKey: '333ccc', image: 'perfumes/33/333ccc-something-else-byredo_1200.jpg' });
    expect(catalog.getById(id)).toMatchObject({ media_key: '222bbb', image: 'perfumes/22/222bbb-fix-me-byredo_1200.jpg' });
  });
});
