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
  it('accepts the same concentration when the years differ', () => {
    expect(second.matchEntry(row('Shalimar', 'Eau de Parfum', 1986), [entry(1, 'Shalimar', 1925), entry(2, 'Shalimar Eau de Parfum', 1990)])?.sid).toBe(2);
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
    const id = catalog.upsertItem({ path: 'Le_Labo/another-13', mediaKey: 'aaaaaa', image: 'perfumes/aa/aaaaaa_x.jpg', name: 'AnOther 13', brand: 'Le Labo', variant: 'Eau de Parfum', year: 2010, gender: 'unisex', rating: 7.5, votes: 1266 });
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
  const brandHtml = '<a href="/perfume/Kilian/Angels-Share-62615.html" title="By Kilian Angels\' Share unisex 2020">x</a>';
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
    expect(calls.map((u) => new URL(u).pathname)).toEqual(['/designers/Kilian.html', '/designers/By-Kilian.html', '/perfume/Kilian/Angels-Share-62615.html']);
    expect(second.linked(id)).toMatchObject({ sid: 62615 });
    expect(second.storedDetail(id)).toMatchObject({ fresh: true, detail: { rating: 4.3 } });
    // Stored: asking again makes no request
    expect(await second.detailFor(catalog.getById(id)!, 10)).toMatchObject({ rating: 4.3 });
    expect(calls).toHaveLength(3);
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
  it('asks once per linked perfume and never leaves it undecided', async () => {
    const id = catalog.upsertItem({ path: 'Le_Labo/decide', mediaKey: 'cccccc', image: 'perfumes/cc/cccccc_x.jpg', name: 'Decide', brand: 'Le Labo', variant: null, year: 2015, gender: null, rating: 8, votes: 999999 });
    mem.prepare('INSERT INTO second_link (id, sid, path) VALUES (?, 7, ?)').run(id, '/perfume/Le-Labo/Decide-7.html');
    mem.prepare("INSERT INTO image_meta (id, bounds, model) VALUES (?, NULL, 'bria+glass')").run(id);
    const asked: number[] = [];
    // The chooser fails to decide (e.g. a download failed): the current photo is kept
    expect(await second.enrichStep(async (row) => { asked.push(row.id); })).toBe('worked');
    expect(asked).toEqual([id]);
    expect(second.linked(id)).toMatchObject({ photo: false });
    await second.enrichStep(async (row) => { asked.push(row.id); });
    expect(asked).toEqual([id]);
  });
});
