import Database from 'better-sqlite3';

const mem = new Database(':memory:');
jest.mock('../../src/database/database', () => ({ __esModule: true, default: { getDb: () => mem } }));

import * as catalog from '../../src/catalog/catalog';
import * as second from '../../src/catalog/second';
import { transport, SourceBusyError } from '../../src/catalog/upstream';
import type { Entry } from '../../src/catalog/second';

beforeAll(() => catalog.initCatalog());

const entry = (sid: number, name: string, year: number | null, gender: string | null = 'unisex'): Entry =>
  ({ sid, path: `/perfume/Brand/${name.replace(/\W+/g, '-')}-${sid}.html`, name, year, gender });
const row = (name: string, variant: string | null, year: number | null, gender: string | null = null) => ({ name, variant, year, gender });

describe('nameKey', () => {
  it('sets concentration, punctuation and a trailing year aside', () => {
    expect(second.nameKey('Sauvage Eau de Parfum')).toEqual({ key: 'sauvage', conc: 'edp', year: null });
    expect(second.nameKey("Fleur d'Oranger 27")).toMatchObject({ key: 'fleurdoranger27', conc: '' });
    expect(second.nameKey('Fleur d Oranger 27').key).toBe('fleurdoranger27');
    expect(second.nameKey('Dior Homme Intense (2011)')).toEqual({ key: 'diorhommeintense', conc: '', year: 2011 });
    expect(second.nameKey('Aventus Cologne')).toMatchObject({ key: 'aventus', conc: 'edc' });
  });
  it('keeps other variants in the name', () => {
    expect(second.nameKey('AnOther 13 Perfume Oil').key).toBe('another13perfumeoil');
    expect(second.nameKey('Sauvage Elixir').key).toBe('sauvageelixir');
  });
  it('sets wearer words aside only when loose', () => {
    expect(second.nameKey('Reflection 45 Man').key).toBe('reflection45man');
    expect(second.nameKey('Reflection 45 Man', true).key).toBe('reflection45');
  });
});

describe('matchEntry', () => {
  const sauvage = [entry(1, 'Sauvage', 2015, 'male'), entry(2, 'Sauvage Eau de Parfum', 2018, 'male'), entry(3, 'Sauvage Parfum', 2019, 'male'), entry(4, 'Sauvage Elixir', 2021, 'male')];
  it('links each concentration to its own page', () => {
    expect(second.matchEntry(row('Sauvage', 'Eau de Toilette', 2015), sauvage)?.sid).toBe(1);
    expect(second.matchEntry(row('Sauvage', 'Eau de Parfum', 2018), sauvage)?.sid).toBe(2);
    expect(second.matchEntry(row('Sauvage', 'Parfum', 2019), sauvage)?.sid).toBe(3);
    expect(second.matchEntry(row('Sauvage Elixir', null, 2021), sauvage)?.sid).toBe(4);
  });
  it('never links a concentration to another release', () => {
    // Only the 2015 original exists: an Eau de Parfum from 2018 has no counterpart
    expect(second.matchEntry(row('Sauvage', 'Eau de Parfum', 2018), [sauvage[0]])).toBeNull();
  });
  it('prefers the release from the same year over a newer one with the same concentration', () => {
    const list = [entry(1, 'Acqua di Giò Profondo', 2020), entry(2, 'Acqua di Giò Profondo Eau de Parfum (2024)', 2024)];
    expect(second.matchEntry(row('Acqua di Giò Profondo (2020)', 'Eau de Parfum', 2020), list)?.sid).toBe(1);
    const blue = [entry(1, 'Light Blue', 2001), entry(2, 'Light Blue Eau de Toilette', 2025)];
    expect(second.matchEntry(row('Light Blue', 'Eau de Toilette', 2001), blue)?.sid).toBe(1);
  });
  it('accepts the same concentration when the sources disagree on the year by a little', () => {
    expect(second.matchEntry(row('Shalimar', 'Eau de Parfum', 1986), [entry(1, 'Shalimar', 1925), entry(2, 'Shalimar Eau de Parfum', 1990)])?.sid).toBe(2);
    expect(second.matchEntry(row('Solo', null, null), [entry(1, 'Solo', 2003)])?.sid).toBe(1);
  });
  it('never links an original to a relaunch from years later', () => {
    expect(second.matchEntry(row('Light Blue', 'Eau de Toilette', 2001), [entry(2, 'Light Blue Eau de Toilette', 2025)])).toBeNull();
    expect(second.matchEntry(row('Classic', null, 1976), [entry(1, 'Classic', 2003)])).toBeNull();
  });
  it('does not take an unlabelled entry for a concentration the source lists separately', () => {
    // The source has the original (2004, no concentration in its name) and the Eau de Parfum under 2015
    const list = [entry(52, 'Instant pour Homme', 2004), entry(44763, 'Instant pour Homme EDP', 2015)];
    expect(second.matchEntry(row('Instant pour Homme', 'Eau de Parfum', 2005), list)).toBeNull();
    expect(second.matchEntry(row('Instant pour Homme', 'Eau de Toilette', 2004), list)?.sid).toBe(52);
    // Without a separate entry for the concentration, a year apart is still the same perfume
    expect(second.matchEntry(row('Rouge 540', 'Eau de Parfum', 2016), [entry(1, 'Rouge 540', 2015), entry(2, 'Rouge 540 Extrait de Parfum', 2017)])?.sid).toBe(1);
  });
  it('keeps other variants apart', () => {
    const list = [entry(1, 'Another 13', 2010), entry(2, 'Another 13 Perfume Oil', 2012)];
    expect(second.matchEntry(row('AnOther 13', 'Eau de Parfum', 2010), list)?.sid).toBe(1);
    expect(second.matchEntry(row('AnOther 13', 'Perfume Oil', 2012), list)?.sid).toBe(2);
    expect(second.matchEntry(row('AnOther 13', 'Liquid Balm', 2020), list)).toBeNull();
  });
  it('sets wearer words aside only when year and gender agree', () => {
    const list = [entry(1, 'Reflection Man', 2006, 'male'), entry(2, 'Reflection Woman', 2006, 'female'), entry(3, 'Reflection 45 Man', 2021, 'male')];
    expect(second.matchEntry(row('Reflection 45', null, 2021, 'male'), list)?.sid).toBe(3);
    const blue = [entry(1, 'Light Blue Eau Intense', 2017, 'female')];
    expect(second.matchEntry(row('Light Blue pour Homme Eau Intense', null, 2017, 'male'), blue)).toBeNull();
  });
  it('gives no link on a tie', () => {
    expect(second.matchEntry(row('Twin', null, null), [entry(1, 'Twin', 2001), entry(2, 'Twin', 2010)])).toBeNull();
  });
});

describe('sameBrand', () => {
  it('compares whole words, not parts of them', () => {
    expect(second.sameBrand('Kilian', 'By Kilian')).toBe(true);
    expect(second.sameBrand('Paco Rabanne', 'Rabanne')).toBe(true);
    expect(second.sameBrand('Dolce & Gabbana', 'Dolce Gabbana')).toBe(true);
    expect(second.sameBrand('Hermès', 'Hermes')).toBe(true);
    expect(second.sameBrand('Lab', 'Le Labo')).toBe(false);
    expect(second.sameBrand('Ali', 'Kayali')).toBe(false);
    expect(second.sameBrand('Mona', 'Montana')).toBe(false);
    expect(second.sameBrand('', 'Anything')).toBe(false);
  });
});

describe('parseBrandPage', () => {
  it('reads name, year and gender from each perfume link', () => {
    const html = `
      <a href="/perfume/Le-Labo/Another-13-10131.html" title="Le Labo Another 13 unisex 2010">x</a>
      <a href="/perfume/Le-Labo/Another-13-10131.html" title="Le Labo Another 13 unisex 2010">again</a>
      <a href="/perfume/Le-Labo/Lys-41-18923.html" title="Le Labo Lys 41 female 2013">x</a>
      <a href="/perfume/Le-Labo/Fleur-d-Oranger-27-6340.html" title="Le Labo Fleur d&#039;Oranger 27 unisex 2006">x</a>
      <a href="/perfume/Le-Labo/Lys-41-Perfume-Oil-17277.html" title="Le Labo Lys 41 Perfume Oil unisex &nbsp;">x</a>
      <a href="/perfume/Le-Labo/../../evil-1.html" title="Le Labo Evil unisex 2000">x</a>
      <a href="/designers/Le-Labo.html" title="Le Labo">x</a>`;
    expect(second.parseBrandPage(html)).toEqual([
      { sid: 10131, path: '/perfume/Le-Labo/Another-13-10131.html', name: 'Another 13', year: 2010, gender: 'unisex' },
      { sid: 18923, path: '/perfume/Le-Labo/Lys-41-18923.html', name: 'Lys 41', year: 2013, gender: 'female' },
      { sid: 6340, path: '/perfume/Le-Labo/Fleur-d-Oranger-27-6340.html', name: "Fleur d'Oranger 27", year: 2006, gender: 'unisex' },
      { sid: 17277, path: '/perfume/Le-Labo/Lys-41-Perfume-Oil-17277.html', name: 'Lys 41 Perfume Oil', year: null, gender: 'unisex' },
    ]);
  });
  it('leaves out links to other brands when the page brand is given', () => {
    const html = '<a href="/perfume/Le-Labo/Santal-33-12201.html" title="Le Labo Santal 33 unisex 2011">x</a>'
      + '<a href="/perfume/Other-House/Santal-33-5.html" title="Other House Santal 33 unisex 2011">popular</a>';
    expect(second.parseBrandPage(html, 'Le-Labo').map((e) => e.sid)).toEqual([12201]);
    expect(second.parseBrandPage(html).map((e) => e.sid)).toEqual([12201, 5]);
  });
  it('strips a brand written differently in the title', () => {
    const html = '<a href="/perfume/Dolce-Gabbana/Light-Blue-485.html" title="Dolce&amp;Gabbana Light Blue female 2001">x</a>';
    expect(second.parseBrandPage(html)[0]).toMatchObject({ name: 'Light Blue', year: 2001 });
  });
});

describe('parseDetailPage', () => {
  const html = `
    <h1>Another 13 Le Labo <span>for women and men</span></h1>
    <p itemprop="aggregateRating"><span itemprop="ratingValue">4.01</span> out of <span itemprop="bestRating">5</span>
      with <span itemprop="ratingCount" content="9925">9,925</span> votes</p>
    <a href="/accords-search/?musky=100&amp;amber=74&amp;woody=51&amp;white+floral=20&amp;f_from_perfume_id=10131">Search by accords</a>
    <pyramid-level-new notes="top"><span class="pyramid-note-label"> Pear </span><span class="pyramid-note-label">Citruses</span></pyramid-level-new>
    <pyramid-level-new notes="middle"><span class="pyramid-note-label">Ambrette (Musk Mallow)</span></pyramid-level-new>
    <pyramid-level-new notes="base"><span class="pyramid-note-label">Iso E Super</span><span class="pyramid-note-label">Iso E Super</span></pyramid-level-new>
    <a href="/noses/">Perfumers</a><a href="/noses/Nathalie_Lorson.html">x</a>`;
  it('reads rating, accords, notes, perfumer and gender', () => {
    expect(second.parseDetailPage(html)).toEqual({
      rating: 4.01, votes: 9925,
      accords: [{ name: 'Musky', strength: 100 }, { name: 'Amber', strength: 74 }, { name: 'Woody', strength: 51 }, { name: 'White Floral', strength: 20 }],
      notes: { top: ['Pear', 'Citruses'], heart: ['Ambrette (Musk Mallow)'], base: ['Iso E Super'] },
      perfumers: ['Nathalie Lorson'],
      gender: 'unisex',
    });
  });
  it('keeps notes without a pyramid as a flat list', () => {
    const flat = '<h1>X <span>for men</span></h1><span class="pyramid-note-label">Vetiver</span><span class="pyramid-note-label">Cedar</span>';
    expect(second.parseDetailPage(flat)).toEqual({ accords: [], perfumers: [], flatNotes: ['Vetiver', 'Cedar'], gender: 'male' });
  });
});

describe('links and the request budget', () => {
  it('stores a link and the photo choice', () => {
    const id = catalog.upsertItem({ path: 'Le_Labo/another-13', mediaKey: 'aaaaaa', image: 'perfumes/aa/aaaaaa_another-13-le-labo_1200.jpg', name: 'AnOther 13', brand: 'Le Labo', variant: 'Eau de Parfum', year: 2010, gender: 'unisex', rating: 7.5, votes: 1266 });
    expect(second.linked(id)).toBeUndefined();
    expect(second.linkNeedsRequest(catalog.getById(id)!)).toBe(true);
    mem.prepare("INSERT INTO second_brand (key, entries) VALUES ('lelabo', ?)").run(JSON.stringify([entry(10131, 'Another 13', 2010)]));
    expect(second.linkNeedsRequest(catalog.getById(id)!)).toBe(false);
    return second.link(catalog.getById(id)!, 'background').then((link) => {
      expect(link).toMatchObject({ sid: 10131, photo: null });
      second.setPhotoChoice(id, true);
      expect(second.linked(id)).toMatchObject({ sid: 10131, photo: true });
      expect(second.photoUrl(10131)).toMatch(/\/o\.10131\.jpg$/);
    });
  });
  it('remembers that a perfume has no counterpart', async () => {
    const id = catalog.upsertItem({ path: 'Le_Labo/ghost', mediaKey: 'bbbbbb', image: null, name: 'Ghost', brand: 'Le Labo', variant: null, year: 2020, gender: null, rating: null, votes: null });
    expect(await second.link(catalog.getById(id)!, 'background')).toBeNull();
    expect(second.linked(id)).toBeNull();
  });
});

describe('fetching through the budgeted queue', () => {
  const brandHtml = '<a href="/perfume/By-Kilian/Angels-Share-62615.html" title="By Kilian Angels\' Share unisex 2020">x</a>'
    + '<a href="/perfume/Other-House/Angels-Share-999.html" title="Other House Angels\' Share unisex 2020">from a side bar</a>';
  const detailHtml = '<h1>Angels\' Share <span>for women and men</span></h1><span itemprop="ratingValue">4.3</span><span itemprop="ratingCount" content="1000">1,000</span>';
  const item = (path: string, name: string, brand: string) =>
    catalog.upsertItem({ path, mediaKey: null, image: null, name, brand, variant: null, year: 2020, gender: 'unisex', rating: 8, votes: 100 });
  let calls: string[];
  const original = transport.get;
  beforeAll(() => { transport.noGap = true; });
  beforeEach(() => {
    calls = [];
    mem.prepare('DELETE FROM upstream_requests').run();
    mem.prepare('DELETE FROM upstream_state').run();
  });
  afterAll(() => { transport.get = original; transport.noGap = false; });

  it('follows a brand redirect on the same host, links the perfume and stores its details', async () => {
    transport.get = async (url) => {
      calls.push(url);
      if (url.endsWith('/designers/Kilian.html')) return { status: 301, body: '', redirect: 'https://www.fragrantica.com/designers/By-Kilian.html' };
      if (url.endsWith('/designers/By-Kilian.html')) return { status: 200, body: brandHtml, redirect: '' };
      return { status: 200, body: detailHtml, redirect: '' };
    };
    const id = item('Kilian/angels-share', "Angels' Share", 'Kilian');
    const detail = await second.fetchDetail(catalog.getById(id)!, 'waiting');
    expect(detail).toMatchObject({ rating: 4.3, votes: 1000, gender: 'unisex' });
    expect(calls.map((u) => new URL(u).pathname)).toEqual(['/designers/Kilian.html', '/designers/By-Kilian.html', '/perfume/By-Kilian/Angels-Share-62615.html']);
    expect(second.linked(id)).toMatchObject({ sid: 62615 });
    expect(second.storedDetail(id)).toMatchObject({ fresh: true, detail: { rating: 4.3 } });
    // Stored: asking again makes no request
    expect(await second.detailFor(catalog.getById(id)!, 10)).toMatchObject({ rating: 4.3 });
    expect(calls).toHaveLength(3);
  });

  it('reads the listing of a house as large as the largest one, through a redirect', async () => {
    // The Dua Brand, 5 December 2026: 3,490 perfumes on one 21.8 MB page, each in a card of about
    // 6 KB and linked twice (grid and list). Its listing had failed every day at the 6 MB a page may have
    const card = (n: number) => `<a href="/perfume/The-Dua-Brand/Scent-${n}-${200000 + n}.html" title="The Dua Brand Scent ${n} unisex 2024">`
      + `<div class="tw-gridlist-card-base">${'<source type="image/avif" srcset="https://fimgs.net/mdimg/perfume-thumbs/dark-270x270.1.avif 1x">'.repeat(60)}</div></a>`
      + `<a href="/perfume/The-Dua-Brand/Scent-${n}-${200000 + n}.html" title="The Dua Brand Scent ${n} unisex 2024">Scent ${n}</a>`;
    const page = Array.from({ length: 3490 }, (_, i) => card(i + 1)).join('\n');
    expect(Buffer.byteLength(page)).toBeGreaterThan(20 * 1024 * 1024);
    const limits: Array<number | undefined> = [];
    transport.get = async (url, request) => {
      calls.push(url);
      limits.push(request?.maxBytes);
      if (url.endsWith('/designers/Dua-Brand.html')) return { status: 301, body: '', redirect: '/designers/The-Dua-Brand.html' };
      // As curl does: a page larger than the request takes (6 MB unless it says more) is a failure
      if (Buffer.byteLength(page) > (request?.maxBytes ?? 6 * 1024 * 1024)) throw new Error('request failed: the page is larger than the request takes');
      return { status: 200, body: page, redirect: '' };
    };
    const id = item('The_Dua_Brand/scent-3490', 'Scent 3490', 'Dua Brand');
    expect(await second.link(catalog.getById(id)!, 'background')).toMatchObject({ sid: 203490 });
    expect(calls.map((u) => new URL(u).pathname)).toEqual(['/designers/Dua-Brand.html', '/designers/The-Dua-Brand.html']);
    expect(limits[0]).toBe(limits[1]);
    const stored = mem.prepare("SELECT failed, json_array_length(entries) AS n FROM second_brand WHERE key = 'duabrand'").get();
    expect(stored).toEqual({ failed: 0, n: 3490 });
  });

  it('never follows a redirect to another host, and treats the front page as "no such brand"', async () => {
    transport.get = async (url) => {
      calls.push(url);
      return url.includes('Evil') ? { status: 302, body: '', redirect: 'https://example.com/designers/Evil.html' } : { status: 301, body: '', redirect: 'https://www.fragrantica.com/' };
    };
    const a = item('Evil/one', 'One', 'Evil');
    const b = item('Nobody/two', 'Two', 'Nobody');
    expect(await second.link(catalog.getById(a)!, 'waiting')).toBeNull();
    expect(await second.link(catalog.getById(b)!, 'waiting')).toBeNull();
    expect(calls).toHaveLength(2);
    expect(second.linked(a)).toBeNull();
  });

  it('rejects a brand page that belongs to a different brand', async () => {
    transport.get = async (url) => (url.endsWith('/Mona.html')
      ? { status: 301, body: '', redirect: '/designers/Montana.html' }
      : { status: 200, body: '<a href="/perfume/Montana/Solo-1.html" title="Montana Solo unisex 2020">x</a>', redirect: '' });
    const id = item('Mona/solo', 'Solo', 'Mona');
    expect(await second.link(catalog.getById(id)!, 'waiting')).toBeNull();
  });

  it('pauses after a refusal and makes no further requests', async () => {
    transport.get = async (url) => { calls.push(url); return { status: 429, body: '', redirect: '' }; };
    const id = item('Paused/x', 'X', 'Paused');
    await expect(second.link(catalog.getById(id)!, 'waiting')).rejects.toThrow(SourceBusyError);
    expect(second.upstream.paused()).toBe(true);
    await expect(second.link(catalog.getById(id)!, 'waiting')).rejects.toThrow(SourceBusyError);
    expect(calls).toHaveLength(1);
    // A response is never held up or failed by this: it simply has no second-source data
    expect(await second.detailFor(catalog.getById(id)!, 10)).toBeNull();
    expect(second.linked(id)).toBeUndefined();
  });
});

describe('a page that cannot be read', () => {
  const original = transport.get;
  beforeAll(() => {
    transport.noGap = true;
    mem.prepare('DELETE FROM upstream_requests').run();
    mem.prepare('DELETE FROM upstream_state').run();
  });
  afterAll(() => { transport.get = original; transport.noGap = false; });

  it('is remembered, so it is not fetched again in a loop', async () => {
    let pageCalls = 0;
    transport.get = async (url) => {
      if (url.includes('/perfume/Gone/')) pageCalls++;
      if (url.includes('/designers/Gone')) return { status: 200, body: '<a href="/perfume/Gone/Gone-5.html" title="Gone Gone unisex 2020">x</a>', redirect: '' };
      return { status: 404, body: '', redirect: '' };
    };
    const id = catalog.upsertItem({ path: 'Gone/gone', mediaKey: null, image: null, name: 'Gone', brand: 'Gone', variant: null, year: 2020, gender: null, rating: null, votes: null });
    expect(await second.fetchDetail(catalog.getById(id)!, 'background')).toBeNull();
    expect(second.storedDetail(id)).toMatchObject({ fresh: true, detail: { empty: true } });
    expect(second.knownDetail(id)).toBeNull();
    expect(await second.detailFor(catalog.getById(id)!, 10)).toBeNull();
    expect(pageCalls).toBe(1);
    // The background pass works through everything else and never asks for this page again
    mem.prepare('DELETE FROM upstream_requests').run();
    for (let i = 0; i < 40 && (await second.enrichStep(async () => undefined)) === 'worked'; i++) mem.prepare('DELETE FROM upstream_requests').run();
    expect(pageCalls).toBe(1);
    expect(await second.enrichStep(async () => undefined)).toBe('idle');
  });
});

describe('photo choice for perfumes that already have a cut-out', () => {
  const original = transport.get;
  beforeAll(() => {
    transport.noGap = true;
    mem.prepare('DELETE FROM upstream_requests').run();
    mem.prepare('DELETE FROM upstream_state').run();
  });
  afterAll(() => { transport.get = original; transport.noGap = false; });

  it('asks once, and when it cannot be decided leaves it open until the next day', async () => {
    const pages: string[] = [];
    transport.get = async (url) => { pages.push(new URL(url).pathname); return { status: 200, body: '<span itemprop="ratingValue">4.1</span>', redirect: '' }; };
    const id = catalog.upsertItem({ path: 'Le_Labo/decide', mediaKey: 'cccccc', image: 'perfumes/cc/cccccc_decide-le-labo_1200.jpg', name: 'Decide', brand: 'Le Labo', variant: null, year: 2015, gender: null, rating: 8, votes: 999999 });
    mem.prepare('INSERT INTO second_link (id, sid, path) VALUES (?, 7, ?)').run(id, '/perfume/Le-Labo/Decide-7.html');
    mem.prepare("INSERT INTO image_meta (id, bounds, model) VALUES (?, NULL, 'bria+glass2')").run(id);
    const asked: number[] = [];
    // The chooser cannot decide (a photo did not download)
    expect(await second.enrichStep(async (row) => { asked.push(row.id); })).toBe('chose');
    expect(asked).toEqual([id]);
    expect(second.linked(id)).toMatchObject({ photo: null });
    // The next step leaves the chooser alone and goes on to other work: this perfume's details
    expect(await second.enrichStep(async (row) => { asked.push(row.id); })).toBe('worked');
    expect(asked).toEqual([id]);
    expect(pages).toEqual(['/perfume/Le-Labo/Decide-7.html']);
    mem.prepare("UPDATE second_link SET photo_tried_at = datetime('now', '-2 days') WHERE id = ?").run(id);
    expect(await second.enrichStep(async (row) => { asked.push(row.id); second.setPhotoChoice(row.id, true); })).toBe('chose');
    expect(second.linked(id)).toMatchObject({ photo: true });
  });

  it('chooses for a perfume found through the search as soon as it has a photo of the first source, not a day later', async () => {
    transport.get = async () => ({ status: 404, body: '', redirect: '' });
    // Found through the search: its cut-out is made from the second photo, the only one, and the
    // choice is noted as tried with nothing to choose from (as on 5 December 2026: 7 perfumes)
    const id = catalog.insertFromSearch({ name: 'Leite Cafe', brand: 'Sol de Janeiro', year: 2025, gender: 'unisex' });
    second.setLink(id, 6482, '/perfume/Sol-de-Janeiro/Leite-Cafe-6482.html');
    mem.prepare("INSERT INTO image_meta (id, bounds, model, source) VALUES (?, NULL, 'bria+glass3', 'second')").run(id);
    second.setPhotoChoice(id, null);
    // Its page at the first source is found when it is opened: the listing brings the first photo
    expect(catalog.upsertItem({ path: 'Sol_de_Janeiro/leite-cafe', mediaKey: 'e4e4e4', image: 'perfumes/e4/e4e4e4_leite-cafe-sol-de-janeiro_1200.jpg', name: 'Leite Cafe', brand: 'Sol de Janeiro', variant: null, year: 2025, gender: 'unisex', rating: 8, votes: 999999999 })).toBe(id);
    const asked: number[] = [];
    expect(await second.enrichStep(async (row) => { asked.push(row.id); second.setPhotoChoice(row.id, false); })).toBe('chose');
    expect(asked).toEqual([id]);
    expect(second.linked(id)).toMatchObject({ photo: false });
    // A photo that comes again later, or a choice already made, changes nothing
    catalog.upsertItem({ path: 'Sol_de_Janeiro/leite-cafe', mediaKey: 'e4e4e4', image: 'perfumes/e4/e4e4e4_leite-cafe-sol-de-janeiro_1200.jpg', name: 'Leite Cafe', brand: 'Sol de Janeiro', variant: null, year: 2025, gender: 'unisex', rating: 8, votes: 999999999 });
    expect(mem.prepare('SELECT photo, photo_tried_at IS NOT NULL AS tried FROM second_link WHERE id = ?').get(id)).toEqual({ photo: 0, tried: 1 });
    // Gone again: with a page now, it would have details due for the other tests' background steps
    for (const table of ['second_link', 'image_meta', 'catalog']) mem.prepare(`DELETE FROM ${table} WHERE id = ?`).run(id);
  });
});

describe('photo choices made by hand', () => {
  const linkedPerfume = (name: string, sid: number, photo: number | null) => {
    // Known from a search only (no page here): the background has no details to fetch for it
    const id = catalog.insertFromSearch({ name, brand: 'Hand', year: 2020, gender: null });
    // A choice the rules made carries the time it was made
    mem.prepare("INSERT INTO second_link (id, sid, path, photo, photo_tried_at) VALUES (?, ?, ?, ?, CASE WHEN ? IS NULL THEN NULL ELSE datetime('now') END)")
      .run(id, sid, `/perfume/Hand/${name}-${sid}.html`, photo, photo);
    return id;
  };
  it('are kept whatever the rules choose later, until handed back', () => {
    const id = linkedPerfume('Travel-Spray', 801, 0);
    expect(second.choosePhotoByHand(id, true)).toBe(true);
    expect(second.linked(id)).toMatchObject({ photo: true });
    // The rules, or a photo that did not download, change nothing
    second.setPhotoChoice(id, false);
    second.setPhotoChoice(id, null);
    expect(second.linked(id)).toMatchObject({ photo: true });
    // Handed back: open, for the rules to choose again; then theirs to set
    expect(second.choosePhotoByHand(id, null)).toBe(true);
    expect(second.linked(id)).toMatchObject({ photo: null });
    second.setPhotoChoice(id, false);
    expect(second.linked(id)).toMatchObject({ photo: false });
  });
  it('need a linked page', () => {
    const id = catalog.insertFromSearch({ name: 'Unlinked', brand: 'Hand', year: 2020, gender: null });
    expect(second.choosePhotoByHand(id, true)).toBe(false);
    mem.prepare('INSERT INTO second_link (id, sid, path) VALUES (?, NULL, NULL)').run(id);
    expect(second.choosePhotoByHand(id, true)).toBe(false);
  });
  it('stay when the rules\' choices of the second photo are reopened', () => {
    const auto = linkedPerfume('Boxed', 802, 1);
    const kept = linkedPerfume('First-Chosen', 803, 0);
    const hand = linkedPerfume('By-Hand', 804, null);
    second.choosePhotoByHand(hand, true);
    // Other tests' perfumes share this database: theirs are reopened too, and put back after
    const others = (mem.prepare('SELECT id, photo_tried_at FROM second_link WHERE photo = 1 AND photo_by_hand = 0 AND id <> ?').all(auto)) as Array<{ id: number; photo_tried_at: string | null }>;
    expect(second.reopenSecondPhotoChoices()).toBe(others.length + 1);
    // Open and not "tried": the background chooses again soon, not a day later
    expect(second.linked(auto)).toMatchObject({ photo: null });
    expect(mem.prepare('SELECT photo_tried_at FROM second_link WHERE id = ?').get(auto)).toEqual({ photo_tried_at: null });
    expect(second.linked(kept)).toMatchObject({ photo: false });
    expect(second.linked(hand)).toMatchObject({ photo: true });
    for (const row of others) mem.prepare('UPDATE second_link SET photo = 1, photo_tried_at = ? WHERE id = ?').run(row.photo_tried_at, row.id);
    mem.prepare('UPDATE second_link SET photo = 1 WHERE id = ?').run(auto);
  });
});

describe('the "coming soon" graphic', () => {
  it('means no photo for a week; then the perfume is looked at again, at most once a day', async () => {
    const id = catalog.insertFromSearch({ name: 'Soon', brand: 'Coming', year: 2026, gender: null });
    second.setLink(id, 901, '/perfume/Coming/Soon-901.html');
    expect(second.linked(id)).toMatchObject({ noPhoto: false });
    second.setNoPhoto(id, true);
    expect(second.linked(id)).toMatchObject({ noPhoto: true });
    // Whatever else the background step finds to do is answered "not found"
    transport.get = async () => ({ status: 404, body: '', redirect: '' });
    const looked: number[] = [];
    const look = async (row: { id: number }) => { looked.push(row.id); };
    // Not due yet
    await second.enrichStep(look);
    expect(looked).not.toContain(id);
    mem.prepare("UPDATE second_link SET photo_none_at = datetime('now', '-8 days') WHERE id = ?").run(id);
    expect(second.linked(id)).toMatchObject({ noPhoto: false });
    expect(await second.enrichStep(look)).toBe('chose');
    expect(looked).toEqual([id]);
    // The look told nothing (the photo did not download): not again until tomorrow
    expect(second.linked(id)).toMatchObject({ noPhoto: true });
    await second.enrichStep(look);
    expect(looked).toEqual([id]);
    // A perfume with a photo of the first source needs no second look: it has a photo anyway
    const own = catalog.upsertItem({ path: 'Coming/own', mediaKey: 'c5c5c5', image: 'perfumes/c5/c5c5c5_own-coming_1200.jpg', name: 'Own', brand: 'Coming', variant: null, year: 2026, gender: null, rating: 8, votes: 99999999 });
    mem.prepare("INSERT INTO second_link (id, sid, path, photo, photo_none_at) VALUES (?, 902, '/perfume/Coming/Own-902.html', 0, datetime('now', '-30 days'))").run(own);
    await second.enrichStep(look);
    expect(looked).toEqual([id]);
    // A real photo clears it
    second.setNoPhoto(id, false);
    expect(mem.prepare('SELECT photo_none_at FROM second_link WHERE id = ?').get(id)).toEqual({ photo_none_at: null });
  });
});

describe('budget shares and failures', () => {
  const original = transport.get;
  let calls: string[];
  const item = (path: string, name: string, brand: string) =>
    catalog.upsertItem({ path, mediaKey: null, image: null, name, brand, variant: null, year: 2020, gender: 'unisex', rating: 8, votes: 100 });
  beforeAll(() => { transport.noGap = true; });
  beforeEach(() => {
    calls = [];
    mem.prepare('DELETE FROM upstream_requests').run();
    mem.prepare('DELETE FROM upstream_state').run();
  });
  afterAll(() => { transport.get = original; transport.noGap = false; });

  it('uses the background share when nothing waits for the answer', async () => {
    transport.get = async (url) => { calls.push(url); return { status: 200, body: '<a href="/perfume/Share/One-11.html" title="Share One unisex 2020">x</a>', redirect: '' }; };
    const id = item('Share/one', 'One', 'Share');
    const now = Math.floor(Date.now() / 1000);
    // The background share of the ten-minute window (4) is used up; the waiting share (8) is not
    for (let i = 0; i < 4; i++) mem.prepare("INSERT INTO upstream_requests (source, at) VALUES ('second', ?)").run(now);
    expect(await second.detailFor(catalog.getById(id)!, 0)).toBeNull();
    // A wait does not help either while two requests (listing, then page) are needed
    expect(await second.detailFor(catalog.getById(id)!, 50)).toBeNull();
    await new Promise((r) => setTimeout(r, 20));
    expect(calls).toHaveLength(0);
  });

  it('remembers a brand listing that failed, instead of asking again for each of its perfumes', async () => {
    transport.get = async (url) => { calls.push(url); return { status: 500, body: '', redirect: '' }; };
    const a = item('Broken/a', 'A', 'Broken');
    const b = item('Broken/b', 'B', 'Broken');
    await expect(second.link(catalog.getById(a)!, 'background')).rejects.toThrow(SourceBusyError);
    await expect(second.link(catalog.getById(b)!, 'background')).rejects.toThrow(SourceBusyError);
    expect(calls).toHaveLength(1);
    // The perfumes stay unlinked (not "no counterpart"), and the listing is tried again a day later
    expect(second.linked(a)).toBeUndefined();
    mem.prepare("UPDATE second_brand SET fetched_at = datetime('now', '-2 days') WHERE key = 'broken'").run();
    transport.get = async (url) => { calls.push(url); return { status: 200, body: '<a href="/perfume/Broken/A-21.html" title="Broken A unisex 2020">x</a>', redirect: '' }; };
    expect(await second.link(catalog.getById(a)!, 'background')).toMatchObject({ sid: 21 });
  });

  it('renews an unreadable page record, so the background pass does not ask for it again and again', async () => {
    const id = item('Stale/x', 'X', 'Stale');
    mem.prepare("INSERT INTO second_brand (key, entries) VALUES ('stale', ?)").run(JSON.stringify([entry(31, 'X', 2020)]));
    mem.prepare("INSERT INTO second_detail (id, data, fetched_at) VALUES (?, ?, datetime('now', '-10 days'))").run(id, JSON.stringify({ accords: [], perfumers: [], empty: true }));
    transport.get = async (url) => { calls.push(url); return { status: 404, body: '', redirect: '' }; };
    expect(second.storedDetail(id)).toMatchObject({ fresh: false });
    expect(await second.fetchDetail(catalog.getById(id)!, 'background')).toBeNull();
    expect(second.storedDetail(id)).toMatchObject({ fresh: true, detail: { empty: true } });
    // Good details survive a refresh that cannot be read, and are not asked for again either
    mem.prepare("UPDATE second_detail SET data = ?, fetched_at = datetime('now', '-40 days') WHERE id = ?").run(JSON.stringify({ accords: [], perfumers: [], rating: 4.5, votes: 10 }), id);
    expect(await second.fetchDetail(catalog.getById(id)!, 'background')).toBeNull();
    expect(second.storedDetail(id)).toMatchObject({ fresh: true, detail: { rating: 4.5 } });
    expect(calls).toHaveLength(2);
  });
});

describe('brands that cannot be asked now', () => {
  const original = transport.get;
  beforeAll(() => { transport.noGap = true; });
  beforeEach(() => {
    mem.prepare('DELETE FROM upstream_requests').run();
    mem.prepare('DELETE FROM upstream_state').run();
  });
  afterAll(() => { transport.get = original; transport.noGap = false; });

  it('never hide the brands behind them, however many of their perfumes come first', async () => {
    // Everything linkable so far is linked; then 250 very popular perfumes of a brand whose listing failed
    for (const { id } of mem.prepare('SELECT id FROM catalog').all() as Array<{ id: number }>) {
      mem.prepare("INSERT OR IGNORE INTO second_link (id, sid, path, photo) VALUES (?, NULL, NULL, NULL)").run(id);
    }
    mem.prepare("INSERT OR REPLACE INTO second_brand (key, entries, failed) VALUES ('downbrand', '[]', 1)").run();
    const insert = mem.transaction(() => {
      for (let i = 0; i < 250; i++) {
        catalog.upsertItem({ path: `Downbrand/p${i}`, mediaKey: null, image: null, name: `Perfume ${i}`, brand: 'Downbrand', variant: null, year: 2020, gender: null, rating: 9, votes: 9000000 - i });
      }
    });
    insert();
    const healthy = catalog.upsertItem({ path: 'Upbrand/one', mediaKey: null, image: null, name: 'One', brand: 'Upbrand', variant: null, year: 2020, gender: null, rating: 7, votes: 3 });
    const calls: string[] = [];
    transport.get = async (url) => { calls.push(url); return { status: 200, body: '<a href="/perfume/Upbrand/One-41.html" title="Upbrand One unisex 2020">x</a>', redirect: '' }; };
    expect(await second.enrichStep(async () => undefined)).toBe('worked');
    expect(calls.map((u) => new URL(u).pathname)).toEqual(['/designers/Upbrand.html']);
    expect(second.linked(healthy)).toMatchObject({ sid: 41 });
  });

  it('keep using a stored listing when its refresh fails', async () => {
    mem.prepare("INSERT OR REPLACE INTO second_brand (key, entries, failed, fetched_at) VALUES ('oldlist', ?, 0, datetime('now', '-20 days'))")
      .run(JSON.stringify([entry(51, 'First', 2020), entry(52, 'Second', 2021)]));
    const a = catalog.upsertItem({ path: 'Oldlist/first', mediaKey: null, image: null, name: 'First', brand: 'Oldlist', variant: null, year: 2020, gender: null, rating: 7, votes: 3 });
    const b = catalog.upsertItem({ path: 'Oldlist/second', mediaKey: null, image: null, name: 'Second', brand: 'Oldlist', variant: null, year: 2021, gender: null, rating: 7, votes: 3 });
    let calls = 0;
    transport.get = async () => { calls++; return { status: 500, body: '', redirect: '' }; };
    // The refresh fails: the stored entries stay in use, for this perfume and for the brand's others
    expect(await second.link(catalog.getById(a)!, 'background')).toMatchObject({ sid: 51 });
    expect(second.linkNeedsRequest(catalog.getById(b)!)).toBe(false);
    expect(await second.link(catalog.getById(b)!, 'background')).toMatchObject({ sid: 52 });
    expect(calls).toBe(1);
  });
});
