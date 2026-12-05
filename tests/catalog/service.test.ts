import Database from 'better-sqlite3';
import sharp from 'sharp';

const mem = new Database(':memory:');
/** Detail records the service stored */
const saved: unknown[] = [];
jest.mock('../../src/database/database', () => ({
  __esModule: true,
  // Details count as stored and fresh: a match starts no background refresh in these tests
  default: { getDb: () => mem, getPerfumeByUrlAnyAge: () => ({ ageSeconds: 0, perfume: {} }), savePerfume: (perfume: unknown) => { saved.push(perfume); } },
}));
// No model in tests: the worker gives no mask
const worker = { down: false };
jest.mock('../../src/catalog/imageWorkerClient', () => ({
  matteInWorker: async () => null,
  // ...but the glass repair of a stored mask runs as it does there, unless the worker is down
  sealInWorker: async (mask: Buffer, width: number, height: number, rgba: Buffer) => (worker.down
    ? null
    : jest.requireActual('../../src/catalog/glassSeal').sealGlass(mask, width, height, rgba)),
  stopImageWorker: () => undefined,
}));

import * as catalog from '../../src/catalog/catalog';
import * as service from '../../src/catalog/service';
import { cleanName, opaqueBounds, toItem, IMAGE_VERSION, match, autocomplete } from '../../src/catalog/service';
import * as secondSource from '../../src/catalog/second';
import * as priceBook from '../../src/catalog/prices';
import { transport, PageRequest } from '../../src/catalog/upstream';
import { upstream as firstUpstream } from '../../src/catalog/source';
import { errorCode } from '../../src/utils/apiResponse';

beforeAll(() => catalog.initCatalog());

describe('cleanName', () => {
  it('moves a trailing year into year', () => {
    expect(cleanName('Dior Homme Intense (2011)', null)).toEqual({ name: 'Dior Homme Intense', year: 2011 });
  });
  it('keeps an existing year and other names untouched', () => {
    expect(cleanName('Ombré Leather (2018)', 2018)).toEqual({ name: 'Ombré Leather', year: 2018 });
    expect(cleanName('Baccarat Rouge 540', 2015)).toEqual({ name: 'Baccarat Rouge 540', year: 2015 });
    expect(cleanName('Pornstar (Noyau Doux)', null)).toEqual({ name: 'Pornstar (Noyau Doux)', year: null });
  });
});

describe('opaqueBounds', () => {
  it('returns the opaque box as fractions', () => {
    const w = 10, h = 20, rgba = Buffer.alloc(w * h * 4, 0);
    for (let y = 5; y < 15; y++) for (let x = 2; x < 8; x++) rgba[(y * w + x) * 4 + 3] = 255;
    expect(opaqueBounds(rgba, w, h)).toEqual({ x: 0.2, y: 0.25, w: 0.6, h: 0.5 });
  });
  it('is null for a fully transparent image', () => {
    expect(opaqueBounds(Buffer.alloc(16, 0), 2, 2)).toBeNull();
  });
});

describe('toItem image state', () => {
  const base = { path: null, mediaKey: null, name: 'Aventus', brand: 'Creed', variant: null, year: 2010, gender: null, rating: null, votes: null };
  it('reports pending, ready and none', () => {
    const withImage = catalog.upsertItem({ ...base, path: 'Creed/aventus', image: 'perfumes/66/66dd48_aventus-creed_1200.jpg' });
    const noImage = catalog.upsertItem({ ...base, path: 'Creed/none', name: 'Ghost', image: null });
    expect(toItem(catalog.getById(withImage)!, 'https://h')).toMatchObject({ imageStatus: 'pending', imageVersion: IMAGE_VERSION, image: expect.stringContaining('&pending=1') });
    expect(toItem(catalog.getById(noImage)!, 'https://h')).toMatchObject({ imageStatus: 'none' });
    expect(toItem(catalog.getById(noImage)!, 'https://h').image).toBeUndefined();
    catalog.setImage(withImage, 240, 'image/webp', Buffer.from('x'));
    catalog.setImageMeta(withImage, { x: 0.1, y: 0.05, w: 0.8, h: 0.9 });
    const ready = toItem(catalog.getById(withImage)!, 'https://h');
    expect(ready).toMatchObject({ imageStatus: 'ready', imageBounds: { x: 0.1, y: 0.05, w: 0.8, h: 0.9 } });
    expect(ready.image).not.toContain('pending');
    expect(ready.image).toMatch(/&t=\d+$/);
    expect(ready.imageUpdatedAt).toMatch(/^\d{4}-\d{2}-\d{2}T/);
  });

  it('returns records for several ids in order, skipping unknown ones', () => {
    const a = catalog.upsertItem({ ...base, path: 'A/a', name: 'A', image: null });
    const b = catalog.upsertItem({ ...base, path: 'B/b', name: 'B', image: null });
    expect(catalog.getByIds([b, 999999, a]).map((r) => r.id)).toEqual([b, a]);
  });
});

describe('errorCode', () => {
  it('maps statuses to stable codes', () => {
    expect([400, 401, 404, 429, 502, 500].map(errorCode)).toEqual(['invalid_request', 'unauthorized', 'not_found', 'rate_limited', 'upstream_error', 'internal_error']);
  });
});

describe('pacing of live lookups', () => {
  const original = transport.get;
  let calls: string[];
  beforeAll(() => { transport.noGap = true; });
  beforeEach(() => {
    calls = [];
    mem.prepare('DELETE FROM upstream_requests').run();
    mem.prepare('DELETE FROM upstream_state').run();
    mem.prepare('DELETE FROM live_queries').run();
  });
  afterAll(() => { transport.get = original; transport.noGap = false; });

  it('keeps a scanned shelf inside the per-minute budget (it used to send over 60 lookups at once)', async () => {
    const key = Buffer.from(`${'s'.repeat(64)}validUntil=${Math.floor(Date.now() / 1000) + 20 * 86400}`).toString('base64');
    mem.prepare('DELETE FROM name_search').run();
    transport.get = async (url: string) => {
      calls.push(url);
      if (url.includes('algolia.net')) return { status: 200, body: '{"results":[{"hits":[]}]}', redirect: '' };
      if (url.includes('/search/')) return { status: 200, body: `<script>let k = "${key}"; window.fragranticaRuntime = {"algoliaAppId":"FGVI612DFZ"};</script>`, redirect: '' };
      return { status: 200, body: '<html></html>', redirect: '' };
    };
    const texts = Array.from({ length: 20 }, (_, i) => `Maison Inconnue Flacon Mystere${i} Extrait Rare${i} eau de parfum 100ml`);
    const results = await Promise.all(texts.map((text) => match(text, 5)));
    expect(results).toHaveLength(20);
    const to = (part: string) => calls.filter((url) => url.includes(part)).length;
    // The first source: its per-minute budget. The name search: one key read, one question per text at most
    expect(to('s_perfumes_x.php')).toBeGreaterThan(0);
    expect(to('s_perfumes_x.php')).toBeLessThanOrEqual(12);
    expect(to('/search/')).toBe(1);
    expect(to('algolia.net')).toBeLessThanOrEqual(20);
    expect(calls).toHaveLength(to('s_perfumes_x.php') + to('/search/') + to('algolia.net'));
  });

  it('answers from the catalog at once while the source refuses, without asking again', async () => {
    transport.get = async (url: string) => { calls.push(url); return { status: 403, body: 'bot check', redirect: '' }; };
    const started = Date.now();
    expect(await match('Completely Unknown Thing eau de toilette', 5)).toEqual([]);
    expect(await autocomplete('unknownthing', 8)).toEqual([]);
    expect(await match('Another Unknown Bottle', 5)).toEqual([]);
    // One refusal from each source (the name search's key page, the first source's search), then neither is asked
    expect(calls).toHaveLength(2);
    expect(Date.now() - started).toBeLessThan(1000);
  });
});

describe('perfumes found through the second source\'s search', () => {
  const original = transport.get;
  const key = Buffer.from(`${'k'.repeat(64)}validUntil=${Math.floor(Date.now() / 1000) + 20 * 86400}`).toString('base64');
  const searchPage = `<script>let toAbby = "${key}"; window.fragranticaRuntime = {"algoliaAppId":"FGVI612DFZ"};</script>`;
  const slugOf = (text: string) => text.normalize('NFKD').replace(/[^A-Za-z0-9]+/g, '-').replace(/^-|-$/g, '');
  /** A result card of the first source, with the photo named as that source names photos */
  const card = (path: string, name: string, brand: string, media: string, year = 2022, variant = '') => `<div class="pgrid"><div class="col">
    <div class="image"><a href="https://www.parfumo.com/Perfumes/${path}"><img src="https://media.parfumo.com/perfumes/${media.slice(0, 2)}/${media}_${slugOf(`${name} ${brand}`).toLowerCase()}_1200.jpg" alt=""></a></div>
    <div class="name"><a href="https://www.parfumo.com/Perfumes/${path}">${name}${variant ? ` <span class="label_a">${variant}</span>` : ''}</a>
      <span class="brand"> - <a href="https://www.parfumo.com/Perfumes/${path.split('/')[0]}">${brand}</a> <span class="release_year"><a>(${year})</a></span></span></div>
    <div class="av av_scent"> 7.8<span class="tv"><i class="fa fa-user"></i> 48</span></div></div></div>`;
  const perfumePage = (name: string, brand: string, media: string) => `<html><head><title>${name} by ${brand}</title></head><body><div itemscope itemtype="https://schema.org/Product">
    <h1 class="p_name_h1" itemprop="name">${name} <span itemprop="brand"><span itemprop="name">${brand}</span></span></h1>
    <a class="p_img"><img class="p-main-img" itemprop="image" src="https://media.parfumo.com/perfumes/${media.slice(0, 2)}/${media}_${slugOf(`${name} ${brand}`).toLowerCase()}_1200.jpg?width=720&aspect_ratio=1:1"></a>
    </div></body></html>`;
  /** An answer of the name search, as the index gives it */
  const hit = (id: number, naslov: string, dizajner: string, godina?: number) => ({
    naslov, dizajner, ...(godina ? { godina } : {}), id, slug: `${slugOf(dizajner)}/${slugOf(naslov)}`, spol: 'unisex',
  });
  /** What the first source shows: for a searched phrase, on a house's own page, and as a perfume's page */
  let listings: Record<string, string>;
  let houses: Record<string, string>;
  let pages: Record<string, string>;
  /** What the name search answers for a text */
  let hits: Record<string, Array<ReturnType<typeof hit>>>;
  let asked: { first: string[]; search: string[] };
  let secondDetail: jest.SpyInstance;
  const named = (name: string) => (mem.prepare('SELECT * FROM catalog WHERE name = ? ORDER BY id').all(name) as catalog.CatalogRow[]);
  const held = (path: string, name: string, brand: string, more: { variant?: string; year?: number; votes?: number } = {}) => catalog.upsertItem({
    path, mediaKey: null, image: null, name, brand, variant: null, year: null, gender: null, rating: null, votes: 10, ...more,
  });

  beforeAll(() => {
    transport.noGap = true;
    // No background work after a match: these tests count requests
    jest.spyOn(catalog, 'getSimilar').mockReturnValue([]);
    secondDetail = jest.spyOn(secondSource, 'detailFor');
  });
  beforeEach(() => {
    asked = { first: [], search: [] };
    listings = {};
    houses = {};
    pages = {};
    hits = {};
    saved.length = 0;
    secondDetail.mockReset().mockResolvedValue(null);
    for (const table of ['upstream_requests', 'upstream_state', 'live_queries', 'name_search']) mem.prepare(`DELETE FROM ${table}`).run();
    transport.get = async (url: string, request?: PageRequest) => {
      const at = new URL(url);
      if (at.host.endsWith('algolia.net')) {
        const query = JSON.parse(request!.body!).requests[0].query as string;
        asked.search.push(query);
        return { status: 200, body: JSON.stringify({ results: [{ hits: hits[query] ?? [] }] }), redirect: '' };
      }
      if (at.host === 'www.fragrantica.com') return { status: 200, body: searchPage, redirect: '' };
      const phrase = at.searchParams.get('filter');
      if (phrase !== null) {
        asked.first.push(phrase);
        return { status: 200, body: listings[phrase] ?? '<html></html>', redirect: '' };
      }
      const [, house, perfume] = at.pathname.match(/^\/Perfumes\/([^/]+)(?:\/([^/]+))?$/) ?? [];
      if (house && !perfume) {
        asked.first.push(`house:${house}`);
        return { status: 200, body: houses[house] ?? '<html></html>', redirect: '' };
      }
      if (house && perfume) {
        asked.first.push(`page:${house}/${perfume}`);
        const body = pages[`${house}/${perfume}`];
        return body ? { status: 200, body, redirect: '' } : { status: 404, body: '', redirect: '' };
      }
      return { status: 404, body: '', redirect: '' };
    };
  });
  afterAll(() => {
    transport.get = original;
    transport.noGap = false;
    delete process.env.SECOND_SOURCE;
    jest.restoreAllMocks();
  });

  describe('while typing', () => {
    it('a typo still finds the perfume, at once and without a request to the first source', async () => {
      hits.vantextasy = [hit(63049, 'Vanextasy', 'Maison Tahité – Officine Creative Profumi', 2020)];
      const { ranked, complete } = await service.suggest('vantextasy', 8);
      expect(ranked.map((r: { row: catalog.CatalogRow }) => r.row.name)).toEqual(['Vanextasy']);
      expect(complete).toBe(true);
      expect(asked).toEqual({ first: [], search: ['vantextasy'] });
      // A full entry: an id, the year and wearer the search gave, and the second source's photo on its way
      const item = toItem(ranked[0].row, 'https://h');
      expect(item).toMatchObject({ name: 'Vanextasy', brand: 'Maison Tahité – Officine Creative Profumi', year: 2020, gender: 'unisex', imageStatus: 'pending' });
      expect(item.image).toContain(`/images/${item.id}.webp`);
      expect(secondSource.linked(item.id)).toMatchObject({ sid: 63049, path: '/perfume/Maison-Tahite-Officine-Creative-Profumi/Vanextasy-63049.html' });
      // Typed again: the catalog answers, nothing is asked anywhere
      expect((await autocomplete('vantextasy', 8)).map((r) => r.row.id)).toEqual([item.id]);
      expect(asked).toEqual({ first: [], search: ['vantextasy'] });
    });

    it('offers what the search answers for a typo in a half-typed word, which the scoring here does not see', async () => {
      hits.zantex = [hit(311, 'Zanextasy', 'Maison Demi', 2020), hit(312, 'Zanthe', 'Other'), hit(313, 'Zany', 'Third'), hit(314, 'Zanzibar Nights', 'Fourth'), hit(315, 'Zan', 'Fifth')];
      const ranked = await autocomplete('zantex', 8);
      // The search's best answers, in its order; its fourth and fifth are not taken on its word alone
      expect(ranked.map((r) => r.row.name)).toEqual(['Zanextasy', 'Zanthe', 'Zany']);
      expect(named('Zanzibar Nights')).toHaveLength(0);
      expect(asked).toEqual({ first: [], search: ['zantex'] });
      // Typed again, from what is stored: the same list
      expect((await autocomplete('zantex', 8)).map((r) => r.row.name)).toEqual(['Zanextasy', 'Zanthe', 'Zany']);
      // ...and they fill the end of a list, behind what the scoring here does see
      held('maison-demi/zantex-noir', 'Zantex Noir', 'Maison Demi');
      expect((await autocomplete('zantex', 8)).map((r) => r.row.name)).toEqual(['Zantex Noir', 'Zanextasy', 'Zanthe', 'Zany']);
      expect((await autocomplete('zantex', 2)).map((r) => r.row.name)).toEqual(['Zantex Noir', 'Zanextasy']);
    });

    it('shows the perfume named like the typed text before the houses that start with it', async () => {
      // "solen" shows perfumes of the house Solenne, none named like it
      for (const [i, name] of ['Rive', 'Brise', 'Dune'].entries()) held(`solenne/${name}`, name, 'Solenne', { votes: 50 - i });
      hits.solen = [hit(301, 'Solen', 'Other House')];
      const ranked = await autocomplete('solen', 8);
      expect(ranked[0].row).toMatchObject({ brand: 'Other House', name: 'Solen' });
      expect(ranked.slice(1).map((r) => r.row.brand)).toEqual(['Solenne', 'Solenne', 'Solenne']);
      expect(asked).toEqual({ first: [], search: ['solen'] });
    });

    it('never spends the first source\'s pace on what the search answers', async () => {
      // It used to ask the first source on every keystroke: twenty in ten minutes, and then nothing was found
      const names = Array.from({ length: 14 }, (_, i) => `Keystroke${String.fromCharCode(97 + i)}x`);
      names.forEach((name, i) => { hits[name.toLowerCase()] = [hit(400 + i, name, 'Typing House')]; });
      for (const name of names) expect((await autocomplete(name.toLowerCase(), 8))[0].row.name).toBe(name);
      expect(asked.first).toEqual([]);
      expect(asked.search).toHaveLength(14);
    });

    it('asks nothing at all when the catalog already answers the typed text with a full list', async () => {
      for (let i = 0; i < 3; i++) held(`fullhouse/fullname-${i}`, `Fullname ${'abc'[i]}`, 'Fullhouse', { votes: 500 });
      expect((await autocomplete('fullname', 3)).map((r) => r.row.brand)).toEqual(['Fullhouse', 'Fullhouse', 'Fullhouse']);
      expect(asked).toEqual({ first: [], search: [] });
    });

    it('asks the first source only when the search has nothing', async () => {
      listings.qwertine = card('lune-astrale/qwertine', 'Qwertine', 'Lune Astrale', 'ff6666');
      expect((await autocomplete('qwertine', 8)).map((r) => r.row.name)).toEqual(['Qwertine']);
      expect(asked).toEqual({ first: ['qwertine'], search: ['qwertine'] });
    });

    it('says when it could not look, so that an empty list is not taken for "no such perfume"', async () => {
      // The search is off and the first source's share for typing is used up
      process.env.SECOND_SOURCE = 'false';
      const used = mem.prepare('INSERT INTO upstream_requests (source, at) VALUES (?, ?)');
      for (let i = 0; i < 6; i++) used.run('first', Math.floor(Date.now() / 1000) - 5);
      try {
        expect(await service.suggest('nowherium', 8)).toEqual({ ranked: [], complete: false });
        expect(asked).toEqual({ first: [], search: [] });
        // Once it can be asked again, "nothing" is an answer
        mem.prepare('DELETE FROM upstream_requests').run();
        expect(await service.suggest('nowherium', 8)).toEqual({ ranked: [], complete: true });
        expect(asked.first).toEqual(['nowherium']);
      } finally {
        delete process.env.SECOND_SOURCE;
      }
    });
  });

  describe('a search answer', () => {
    it('for a perfume the catalog holds joins that entry, and gives it its page at the second source', async () => {
      const id = held('maison-w/held-amber', 'Held Amber', 'Maison W', { year: 2019 });
      hits['held ambr'] = [hit(501, 'Held Amber', 'Maison W Parfums', 2019)];
      expect((await autocomplete('held ambr', 8)).map((r) => r.row.id)).toEqual([id]);
      expect(named('Held Amber')).toHaveLength(1);
      expect(secondSource.linked(id)).toMatchObject({ sid: 501, path: '/perfume/Maison-W-Parfums/Held-Amber-501.html' });
    });

    it('is matched by the linking rules: another concentration of the same year is another perfume', async () => {
      held('maison-t/conc-edt', 'Concentra', 'Maison T', { variant: 'Eau de Toilette', year: 2015 });
      hits.concentra = [hit(511, 'Concentra Eau de Parfum', 'Maison T', 2018)];
      await autocomplete('concentra', 8);
      expect(mem.prepare("SELECT name, variant FROM catalog WHERE brand = 'Maison T' ORDER BY id").all())
        .toEqual([{ name: 'Concentra', variant: 'Eau de Toilette' }, { name: 'Concentra Eau de Parfum', variant: null }]);
    });

    it('gets no entry of its own when namesakes are there and none is clearly it', async () => {
      held('maison-v/twin-edp', 'Twin Note', 'Maison V', { variant: 'Eau de Parfum', year: 2015 });
      held('maison-v/twin-edt', 'Twin Note', 'Maison V', { variant: 'Eau de Toilette', year: 2015 });
      hits['twin note'] = [hit(521, 'Twin Note', 'Maison V', 2015)];
      await autocomplete('twin note', 8);
      expect(named('Twin Note')).toHaveLength(2);
      expect(secondSource.bySid(521)).toBeUndefined();
    });

    it('is the entry already linked to that page, whatever that entry is called by now', async () => {
      hits['pinned name'] = [hit(551, 'Pinned Name', 'Maison P', 2020)];
      const [first] = await autocomplete('pinned name', 8);
      // As after joining the first source's entry, which may write the name quite differently
      mem.prepare("UPDATE catalog SET name = 'Epingle', search_text = ' maison p epingle ' WHERE id = ?").run(first.row.id);
      await autocomplete('pinned name', 8);
      expect(named('Pinned Name')).toHaveLength(0);
      expect(mem.prepare('SELECT id FROM second_link WHERE sid = 551').all()).toEqual([{ id: first.row.id }]);
    });

    it('gets no entry when it is another form of a perfume the catalog holds (its hair mist, its solid perfume)', async () => {
      held('maison-f/formula', 'Formula', 'Maison F', { year: 2019 });
      hits.formula = [hit(561, 'Formula Scented Hair Mist', 'Maison F', 2022), hit(562, 'Formula Solid Perfume', 'Maison F'), hit(563, 'Formula Intense', 'Maison F', 2021)];
      await autocomplete('formula', 8);
      expect(mem.prepare("SELECT name FROM catalog WHERE brand = 'Maison F' ORDER BY id").all()).toEqual([{ name: 'Formula' }, { name: 'Formula Intense' }]);
    });

    it('for a new perfume of a house the catalog holds is filed under that house\'s name as held', async () => {
      held('ds-durga/held-one', 'Held One', 'D.S. & Durga');
      hits['durga newcomer'] = [hit(571, 'Newcomer', 'DS&Durga', 2024)];
      const [found] = await autocomplete('durga newcomer', 8);
      expect(found.row).toMatchObject({ name: 'Newcomer', brand: 'D.S. & Durga', year: 2024, path: null });
    });

    it('is not taken without the perfume\'s number and page (an answer of an unexpected shape)', async () => {
      hits.shapeless = [{ ...hit(531, 'Shapeless', 'Maison S'), slug: 'not a page' }];
      listings.shapeless = '<html></html>';
      expect(await autocomplete('shapeless', 8)).toEqual([]);
      expect(named('Shapeless')).toHaveLength(0);
    });

    it('is joined by the first source\'s listing of the same perfume when that arrives later', async () => {
      hits['brume doree'] = [hit(541, 'Brume Dorée', 'Maison U', 2022)];
      const [found] = await autocomplete('brume doree', 8);
      expect(found.row).toMatchObject({ path: null, image: null });
      const [row] = catalog.upsertItems([{ path: 'maison-u/brume-doree', mediaKey: 'ab5410', image: 'perfumes/ab/ab5410_brume-doree-maison-u_1200.jpg', name: 'Brume Dorée', brand: 'Maison U', variant: null, year: 2022, gender: 'female', rating: 7.9, votes: 120 }]);
      // The same entry, now with the first source's page, photo and rating; its link to the second source stays
      expect(row).toMatchObject({ id: found.row.id, path: 'maison-u/brume-doree', media_key: 'ab5410', rating: 7.9, votes: 120 });
      expect(named('Brume Dorée')).toHaveLength(1);
      expect(secondSource.linked(row.id)).toMatchObject({ sid: 541 });
    });
  });

  describe('on a label', () => {
    it('the perfume behind a misread house is named by the search, and the first source is not asked', async () => {
      hits['al anbar loren'] = [hit(601, 'Loren', 'Al Ambra'), hit(602, 'Lorena', 'Amzan')];
      const ranked = await match('Al Anbar Loren', 5);
      expect(ranked[0].row).toMatchObject({ brand: 'Al Ambra', name: 'Loren' });
      expect(ranked[0].score).toBeGreaterThan(0.9);
      expect(asked.search).toEqual(['al anbar loren']);
      // Only what the label could mean enters the catalog: "Lorena" by another house does not
      expect(named('Lorena')).toHaveLength(0);
      // Behind the answer, for when the match is opened: its page at the first source is looked for, once
      await new Promise((resolve) => setTimeout(resolve, 20));
      expect(asked.first).toEqual(['loren al ambra']);
      // Scanned again: everything comes from the catalog
      await match('Al Anbar Loren', 5);
      await new Promise((resolve) => setTimeout(resolve, 20));
      expect(asked).toEqual({ first: ['loren al ambra'], search: ['al anbar loren'] });
    });

    it('every perfume of that name is offered when the label shows no house', async () => {
      hits.zafira = [hit(611, 'Zafira', 'Hamidi'), hit(612, 'Zafira', 'Other House'), hit(613, 'Zafirah Gold', 'Third')];
      const ranked = await match('Zafira', 5);
      expect(ranked.map((r) => r.row.brand).sort()).toEqual(['Hamidi', 'Other House']);
      // A name alone is a match, never one to accept without a look
      expect(ranked[0].score).toBeGreaterThan(0.55);
      expect(ranked[0].score).toBeLessThan(0.85);
      // ...so the first source is still asked for the text as read (and then, behind the answer, for the top match's page)
      expect(asked.first[0]).toBe('zafira');
      await new Promise((resolve) => setTimeout(resolve, 20));
      expect(asked.first).toEqual(['zafira', expect.stringMatching(/^zafira (hamidi|other house)$/)]);
    });

    it('the name search is not asked for what the catalog already holds', async () => {
      held('maison-y/held', 'Heldwood', 'Maison Y');
      await match('Maison Y Heldwood', 5);
      expect(asked).toEqual({ first: [], search: [] });
    });

    it('the first source alone still works when the name search is switched off', async () => {
      process.env.SECOND_SOURCE = 'false';
      listings['velours noir'] = card('maison-x/velours-noir', 'Velours Noir', 'Maison X', 'ee5555');
      const ranked = await match('Velours Noir', 5).finally(() => { delete process.env.SECOND_SOURCE; });
      expect(ranked[0].row.name).toBe('Velours Noir');
      expect(asked.search).toEqual([]);
    });
  });

  it('a house\'s perfumes are asked for under its page address, which its name does not always give', async () => {
    held('maison-slug/one', 'One', 'Maison Slüg');
    houses['maison-slug'] = card('maison-slug/two', 'Two', 'Maison Slüg', 'ab8101');
    expect((await service.brand('Maison Slüg', 1)).map((r: catalog.CatalogRow) => r.name)).toEqual(['Two']);
    expect(asked.first).toEqual(['house:maison-slug']);
    // A house the catalog has no perfume of: the address is made from the name, as before
    await service.brand('Never Seen', 1).catch(() => undefined);
    expect(asked.first).toEqual(['house:maison-slug', 'house:Never_Seen']);
  });

  describe('when opened', () => {
    /** A perfume the catalog knows from the search alone (filed under its house as the catalog has it, if it does) */
    const found = async (id: number, name: string, brand: string, year?: number) => {
      hits[name.toLowerCase()] = [hit(id, name, brand, year)];
      const [first] = await autocomplete(name.toLowerCase(), 8);
      expect(first.row).toMatchObject({ name, path: null });
      asked = { first: [], search: [] };
      return first.row.id;
    };

    it('finds its page at the first source under the house\'s name as written there', async () => {
      held('quarzo/another', 'Another One', 'Quarzo');
      const id = await found(701, 'Nerium', 'Quarzo Perfumes');
      listings['nerium quarzo'] = card('quarzo/nerium', 'Nerium', 'Quarzo', 'dd4444');
      pages['quarzo/nerium'] = perfumePage('Nerium', 'Quarzo', 'dd4444');
      await service.detail(id, 'https://h');
      // One search (the first source matches whole phrases: the longer house name would find nothing), then the page
      expect(asked.first).toEqual(['nerium quarzo', 'page:quarzo/nerium']);
      // The same entry, now the first source's too
      expect(catalog.getById(id)).toMatchObject({ path: 'quarzo/nerium', name: 'Nerium', brand: 'Quarzo', media_key: 'dd4444' });
      expect(named('Nerium')).toHaveLength(1);
      expect(saved).toHaveLength(1);
    });

    it('finds it by its name alone when the house is written differently and the catalog has none of its perfumes', async () => {
      const id = await found(711, 'Nuit de Velours', 'Paco Rabanne');
      listings['nuit de velours'] = card('rabanne/nuit-de-velours', 'Nuit de Velours', 'Rabanne', 'ab7777');
      pages['rabanne/nuit-de-velours'] = perfumePage('Nuit de Velours', 'Rabanne', 'ab7777');
      await service.detail(id, 'https://h');
      expect(asked.first).toEqual(['nuit de velours paco rabanne', 'nuit de velours', 'page:rabanne/nuit-de-velours']);
      expect(catalog.getById(id)).toMatchObject({ path: 'rabanne/nuit-de-velours', brand: 'Rabanne' });
    });

    it('finds it on the house\'s own page when the first source spells the name a letter differently', async () => {
      held('maison-lagune/other-one', 'Other One', 'Maison Lagune');
      const id = await found(721, 'Tonkextasy', 'Maison Lagune – Officine Profumi', 2021);
      houses['maison-lagune'] = card('maison-lagune/tonkexstasy', 'Tonkexstasy', 'Maison Lagune', 'ac7210', 2021);
      pages['maison-lagune/tonkexstasy'] = perfumePage('Tonkexstasy', 'Maison Lagune', 'ac7210');
      await service.detail(id, 'https://h');
      expect(asked.first).toEqual(['tonkextasy maison lagune', 'tonkextasy', 'house:maison-lagune', 'page:maison-lagune/tonkexstasy']);
      expect(catalog.getById(id)).toMatchObject({ path: 'maison-lagune/tonkexstasy', name: 'Tonkexstasy', year: 2021 });
      expect(named('Tonkextasy')).toHaveLength(0);
    });

    it('is not joined with a namesake of another year on that page', async () => {
      held('maison-relance/other', 'Other', 'Maison Relance');
      const id = await found(731, 'Relancee', 'Maison Relance', 2021);
      houses['maison-relance'] = card('maison-relance/relancee-1975', 'Relancée', 'Maison Relance', 'ac7310', 1975);
      secondDetail.mockResolvedValue({ accords: [], perfumers: ['Someone'] });
      const detail = await service.detail(id, 'https://h');
      expect(detail).toMatchObject({ id, name: 'Relancee', perfumer: 'Someone' });
      expect(catalog.getById(id)).toMatchObject({ path: null });
      // Searched for, and not there: remembered, so the house's page is not asked for on every view
      expect(asked.first).toEqual(['relancee maison relance', 'relancee', 'house:maison-relance']);
      expect(catalog.missingAtFirst(id)).toBe(true);
      await service.detail(id, 'https://h');
      expect(asked.first).toHaveLength(3);
    });

    it('is answered from the second source when the first source does not have it, and is not searched for again', async () => {
      const id = await found(741, 'Solitaire Bleu', 'Atelier Unique', 2023);
      secondDetail.mockResolvedValue({ notes: { top: ['Bergamot'], heart: ['Iris'], base: ['Musk'] }, accords: [{ name: 'Powdery', strength: 100 }], perfumers: ['A Nose'], gender: 'unisex' });
      const detail = await service.detail(id, 'https://h');
      expect(detail).toMatchObject({ id, name: 'Solitaire Bleu', brand: 'Atelier Unique', year: 2023, perfumer: 'A Nose', accords: ['Powdery'], imageStatus: 'pending' });
      expect(JSON.stringify(detail.notes)).toContain('Bergamot');
      expect(detail.imageLarge).toContain(`/images/${id}.webp`);
      expect(asked.first).toEqual(['solitaire bleu atelier unique', 'solitaire bleu']);
      await service.detail(id, 'https://h');
      expect(asked.first).toHaveLength(2);
    });

    it('says "try again later" while neither source has given anything yet', async () => {
      const id = await found(751, 'Encore Rien', 'Atelier Unique', 2024);
      await expect(service.detail(id, 'https://h')).rejects.toMatchObject({ statusCode: 503 });
      // The second source's page has been read and gave nothing: what the entry says is all there is
      mem.prepare("INSERT OR REPLACE INTO second_detail (id, data) VALUES (?, ?)").run(id, JSON.stringify({ accords: [], perfumers: [], empty: true }));
      expect(await service.detail(id, 'https://h')).toMatchObject({ id, name: 'Encore Rien', brand: 'Atelier Unique', year: 2024, similar: [] });
    });

    it('is answered with what the entry says when neither source has the perfume', async () => {
      // Known by its photo from a "similar" strip; no page at the first source, no counterpart at the second
      const id = catalog.upsertItem({ path: null, mediaKey: 'ad7610', image: 'perfumes/ad/ad7610_nulle-part-atelier-unique_1200.jpg', name: 'Nulle Part', brand: 'Atelier Unique', variant: null, year: null, gender: null, rating: null, votes: null });
      await expect(service.detail(id, 'https://h')).rejects.toMatchObject({ statusCode: 503 });
      mem.prepare("INSERT OR REPLACE INTO second_link (id, sid, path) VALUES (?, NULL, NULL)").run(id);
      expect(await service.detail(id, 'https://h')).toMatchObject({ id, name: 'Nulle Part', similar: [] });
    });

    it('is left as it is while the first source cannot be asked: nothing is concluded from that', async () => {
      const id = await found(761, 'Patience Noire', 'Atelier Unique', 2024);
      const used = mem.prepare('INSERT INTO upstream_requests (source, at) VALUES (?, ?)');
      for (let i = 0; i < 12; i++) used.run('first', Math.floor(Date.now() / 1000) - 5);
      await expect(service.detail(id, 'https://h')).rejects.toMatchObject({ statusCode: 503 });
      expect(catalog.missingAtFirst(id)).toBe(false);
    });
  });
});

describe('photos that do not download', () => {
  const realFetch = global.fetch;
  let requested: string[];
  afterEach(() => { global.fetch = realFetch; });
  beforeEach(() => {
    requested = [];
    mem.prepare('DELETE FROM image_jobs').run();
  });
  const photo = () => sharp({ create: { width: 64, height: 64, channels: 3, background: '#ffffff' } }).jpeg().toBuffer();
  const respond = (body: Buffer | null, url: string) => (body
    ? { ok: true, url, headers: new Headers({ 'content-type': 'image/jpeg' }), arrayBuffer: async () => body }
    : { ok: false, url, headers: new Headers() });

  it('end the queue run instead of spinning: the job gives up and is not queued again', async () => {
    global.fetch = (async (url: string) => { requested.push(String(url)); throw new Error('network down'); }) as unknown as typeof fetch;
    const id = catalog.upsertItem({ path: 'Gone/photo', mediaKey: 'dddddd', image: 'perfumes/dd/dddddd_no-photo-gone_1200.jpg', name: 'No Photo', brand: 'Gone', variant: null, year: 2020, gender: null, rating: 9, votes: 5000000 });
    // With nothing requested, the idle pass picks the most popular perfumes without a cut-out: this one first
    await service.drainImages();
    expect(mem.prepare('SELECT attempts FROM image_jobs WHERE id = ?').get(id)).toEqual({ attempts: 3 });
    expect(requested.filter((u) => u.includes('dddddd'))).toHaveLength(1);
    // A later run has nothing to do for it, and the idle pass rests after the failures
    const before = requested.length;
    await service.drainImages();
    expect(requested.length).toBe(before);
    // Viewing it does not ask the photo host again either: "gone" is remembered for a while
    expect(await service.image(id, 'small')).toBeNull();
    expect(await service.image(id, 'large')).toBeNull();
    expect(requested.length).toBe(before);
  }, 20000);

  it('fall back to the other photo and reopen the choice, so the cut-out is not rendered over and over', async () => {
    const jpeg = await photo();
    global.fetch = (async (url: string) => { requested.push(String(url)); return respond(String(url).includes('/o.77.jpg') ? null : jpeg, String(url)); }) as unknown as typeof fetch;
    const id = catalog.upsertItem({ path: 'Le_Labo/fallback', mediaKey: 'eeeeee', image: 'perfumes/ee/eeeeee_fallback-le-labo_1200.jpg', name: 'Fallback', brand: 'Le Labo', variant: null, year: 2019, gender: null, rating: 8, votes: 10 });
    mem.prepare('INSERT INTO second_link (id, sid, path, photo) VALUES (?, 77, ?, 1)').run(id, '/perfume/Le-Labo/Fallback-77.html');
    const img = await service.image(id, 'small');
    expect(img).toMatchObject({ final: false, type: 'image/webp' });
    // The second photo was asked for once, did not download, and the first photo was used
    expect(requested.filter((u) => u.includes('/o.77.jpg'))).toHaveLength(1);
    expect(secondSource.linked(id)).toMatchObject({ sid: 77, photo: null });
    // A cut-out made from the first photo is then current, not "outdated"
    mem.prepare("INSERT INTO image_cache_v4 (id, width, type, data) VALUES (?, 240, 'image/webp', x'00')").run(id);
    mem.prepare("INSERT INTO image_meta (id, bounds, model, source) VALUES (?, NULL, 'bria+glass3', 'first')").run(id);
    expect(service.imageStored(id, 'small')).toBe(true);
  }, 20000);

  it('count as work for the limiter when the asked size is not stored, even if another size is', () => {
    const id = catalog.upsertItem({ path: 'Le_Labo/sizes', mediaKey: 'abab12', image: 'perfumes/ab/abab12_sizes-le-labo_1200.jpg', name: 'Sizes', brand: 'Le Labo', variant: null, year: 2019, gender: null, rating: 8, votes: 10 });
    expect(service.imageStored(id, 'small')).toBe(false);
    mem.prepare("INSERT INTO image_cache_v4 (id, width, type, data) VALUES (?, 240, 'image/webp', x'00')").run(id);
    mem.prepare("INSERT INTO image_meta (id, bounds, model, source) VALUES (?, NULL, 'bria+glass3', 'first')").run(id);
    expect(service.imageStored(id, 'small')).toBe(true);
    // Rendered before the largest size existed: asking for it downloads the photo again
    expect(service.imageStored(id, 'xl')).toBe(false);
  });

  it('are not even asked for when the stored address is another perfume\'s photo', async () => {
    const jpeg = await photo();
    global.fetch = (async (url: string) => { requested.push(String(url)); return respond(jpeg, String(url)); }) as unknown as typeof fetch;
    const id = catalog.upsertItem({ path: 'Creed/wrong-address', mediaKey: null, image: null, name: 'Wrong Address', brand: 'Creed', variant: null, year: 2010, gender: null, rating: 8, votes: 10 });
    // stored before photos were checked against the perfume
    mem.prepare("UPDATE catalog SET media_key = '0d9e6c', image = 'perfumes/0d/0d9e6c-ippi-patchouli-essence-de-parfum-carrement-belle_1200.jpg' WHERE id = ?").run(id);
    expect(await service.image(id, 'small')).toBeNull();
    expect(requested).toHaveLength(0);
  }, 20000);

  it('are refused when the photo host redirects to another host', async () => {
    const jpeg = await photo();
    global.fetch = (async (url: string) => { requested.push(String(url)); return respond(jpeg, 'https://elsewhere.example/x.jpg'); }) as unknown as typeof fetch;
    const id = catalog.upsertItem({ path: 'Le_Labo/redirected', mediaKey: 'ffffff', image: 'perfumes/ff/ffffff_redirected-le-labo_1200.jpg', name: 'Redirected', brand: 'Le Labo', variant: null, year: 2019, gender: null, rating: 8, votes: 10 });
    expect(await service.image(id, 'small')).toBeNull();
  }, 20000);

  it('are the second source\'s for a perfume the first source has no photo of', async () => {
    const jpeg = await photo();
    global.fetch = (async (url: string) => { requested.push(String(url)); return respond(jpeg, String(url)); }) as unknown as typeof fetch;
    const id = catalog.insertFromSearch({ name: 'Only Second Photo', brand: 'Maison Photo', year: 2020, gender: null });
    // Nothing to show until the perfume's page at the second source is known
    expect(toItem(catalog.getById(id)!, 'https://h')).toMatchObject({ imageStatus: 'none' });
    expect(await service.image(id, 'small')).toBeNull();
    secondSource.setLink(id, 987654, '/perfume/Maison-Photo/Only-Second-Photo-987654.html');
    expect(toItem(catalog.getById(id)!, 'https://h')).toMatchObject({ imageStatus: 'pending', image: expect.stringContaining(`/images/${id}.webp`) });
    expect(await service.image(id, 'small')).toMatchObject({ type: 'image/webp', final: false });
    expect(requested).toEqual(['https://fimgs.net/mdimg/perfume/o.987654.jpg']);
  }, 20000);
});

describe('which photo is cut out', () => {
  const realFetch = global.fetch;
  let requested: string[];
  afterEach(() => { global.fetch = realFetch; });
  beforeEach(() => { requested = []; });
  const respond = (body: Buffer | null, url: string) => (body
    ? { ok: true, url, headers: new Headers({ 'content-type': 'image/jpeg' }), arrayBuffer: async () => body }
    : { ok: false, url, headers: new Headers() });
  /** Serve `first` for the first source's photo and `secondPhoto` for the second's. */
  const serve = (first: Buffer | null, secondPhoto: Buffer | null) => {
    global.fetch = (async (url: string) => {
      requested.push(String(url));
      return respond(String(url).includes('fimgs.net') ? secondPhoto : first, String(url));
    }) as unknown as typeof fetch;
  };
  /** A bottle alone on white, `size` px square. */
  const lone = (size: number) => sharp(Buffer.from(`<svg xmlns="http://www.w3.org/2000/svg" width="${size}" height="${size}"><rect width="100%" height="100%" fill="#ffffff"/>
    <rect x="${0.42 * size}" y="${0.1 * size}" width="${0.16 * size}" height="${0.15 * size}" fill="#222"/>
    <rect x="${0.3 * size}" y="${0.25 * size}" width="${0.4 * size}" height="${0.65 * size}" fill="#d8c27a"/></svg>`)).jpeg().toBuffer();
  /** The same bottle, smaller, in front of its box. */
  const boxed = (size: number) => sharp(Buffer.from(`<svg xmlns="http://www.w3.org/2000/svg" width="${size}" height="${size}"><rect width="100%" height="100%" fill="#ffffff"/>
    <rect x="${0.3 * size}" y="${0.05 * size}" width="${0.55 * size}" height="${0.85 * size}" fill="#f4f4f4" stroke="#888" stroke-width="${0.01 * size}"/>
    <rect x="${0.26 * size}" y="${0.4 * size}" width="${0.08 * size}" height="${0.08 * size}" fill="#222"/>
    <rect x="${0.2 * size}" y="${0.48 * size}" width="${0.2 * size}" height="${0.42 * size}" fill="#d8c27a"/></svg>`)).jpeg().toBuffer();
  /** A drawing of the second source's "image coming soon" graphic. */
  const comingSoon = () => sharp(Buffer.from(`<svg xmlns="http://www.w3.org/2000/svg" width="1024" height="1536"><rect width="100%" height="100%" fill="#eeeeee"/>
    <rect x="409" y="183" width="207" height="170" rx="10" fill="#b3b3b3"/><rect x="374" y="367" width="277" height="84" rx="8" fill="#b3b3b3"/>
    <path d="M384 474 L640 474 L830 570 Q843 580 843 600 L834 1290 Q830 1340 770 1340 L254 1340 Q194 1340 190 1290 L181 600 Q181 580 194 570 Z" fill="#b3b3b3"/>
    <circle cx="512" cy="806" r="166" fill="#ffffff"/></svg>`)).png().toBuffer();
  const linkedPerfume = (key: string, sid: number) => {
    const id = catalog.upsertItem({ path: `Choice/${key}`, mediaKey: key, image: `perfumes/${key.slice(0, 2)}/${key}_${key}-choice_1200.jpg`, name: key, brand: 'Choice', variant: null, year: 2021, gender: null, rating: 8, votes: 10 });
    mem.prepare('INSERT INTO second_link (id, sid, path) VALUES (?, ?, ?)').run(id, sid, `/perfume/Choice/${key}-${sid}.html`);
    return id;
  };

  it('keeps the first photo when the second, larger one shows the bottle in front of its box', async () => {
    serve(await lone(500), await boxed(2400));
    const id = linkedPerfume('c0ffe1', 9101);
    await service.image(id, 'small');
    expect(secondSource.linked(id)).toMatchObject({ photo: false });
  }, 20000);

  it('takes the second photo when it is a sharper one of the bottle alone', async () => {
    serve(await lone(500), await lone(2400));
    const id = linkedPerfume('c0ffe2', 9102);
    await service.image(id, 'small');
    expect(secondSource.linked(id)).toMatchObject({ photo: true });
  }, 20000);

  it('never cuts out the second source\'s "image coming soon" graphic', async () => {
    serve(await lone(500), await comingSoon());
    const id = linkedPerfume('c0ffe3', 9103);
    expect(await service.image(id, 'small')).toMatchObject({ final: false });
    // The second source has no photo of it: the first one is the choice
    expect(secondSource.linked(id)).toMatchObject({ photo: false, noPhoto: true });
    // A perfume with only that graphic has no image, and says so (no link that fails)
    const only = catalog.insertFromSearch({ name: 'Coming Soon', brand: 'Choice', year: 2026, gender: null });
    secondSource.setLink(only, 9104, '/perfume/Choice/Coming-Soon-9104.html');
    expect(toItem(catalog.getById(only)!, 'https://h')).toMatchObject({ imageStatus: 'pending' });
    expect(await service.image(only, 'small')).toBeNull();
    expect(toItem(catalog.getById(only)!, 'https://h')).toMatchObject({ imageStatus: 'none' });
    expect(toItem(catalog.getById(only)!, 'https://h').image).toBeUndefined();
  }, 20000);

  it('goes back to the first photo when the chosen second one has become the "coming soon" graphic', async () => {
    serve(await lone(500), await comingSoon());
    const id = linkedPerfume('c0ffe5', 9107);
    mem.prepare('UPDATE second_link SET photo = 1 WHERE id = ?').run(id);
    expect(await service.image(id, 'small')).toMatchObject({ final: false });
    expect(secondSource.linked(id)).toMatchObject({ photo: false, noPhoto: true });
  }, 20000);

  it('looks again a week after the "coming soon" graphic, and shows the photo that is there by then', async () => {
    serve(null, await lone(800));
    const later = catalog.insertFromSearch({ name: 'Photo Later', brand: 'Choice', year: 2026, gender: null });
    secondSource.setLink(later, 9106, '/perfume/Choice/Photo-Later-9106.html');
    mem.prepare("UPDATE second_link SET photo_none_at = datetime('now', '-8 days') WHERE id = ?").run(later);
    expect(toItem(catalog.getById(later)!, 'https://h')).toMatchObject({ imageStatus: 'pending' });
    expect(await service.image(later, 'small')).toMatchObject({ final: false });
    expect(secondSource.linked(later)).toMatchObject({ noPhoto: false });
  }, 20000);

  it('chooses for a perfume found through the search once its first photo comes, also when it comes during the download', async () => {
    const photo = await lone(500);
    let release!: () => void;
    const downloading = new Promise<void>((resolve) => { release = resolve; });
    global.fetch = (async (url: string) => {
      requested.push(String(url));
      if (String(url).includes('fimgs.net')) await downloading;
      return respond(photo, String(url));
    }) as unknown as typeof fetch;
    const id = catalog.insertFromSearch({ name: 'Leite Cafe', brand: 'Choice', year: 2025, gender: null });
    secondSource.setLink(id, 9108, '/perfume/Choice/Leite-Cafe-9108.html');
    // Its image is asked for: only the second source has a photo of it, and that is downloading
    const shown = service.image(id, 'small');
    let passes = 0;
    while (!requested.includes('https://fimgs.net/mdimg/perfume/o.9108.jpg') && passes < 100) { passes++; await new Promise((r) => setImmediate(r)); }
    expect(passes).toBeLessThan(100);
    // Meanwhile it is opened and its page at the first source is found: the first photo comes
    expect(catalog.upsertItem({ path: 'Choice/leite-cafe', mediaKey: 'c0ffe6', image: 'perfumes/c0/c0ffe6_leite-cafe-choice_1200.jpg', name: 'Leite Cafe', brand: 'Choice', variant: null, year: 2025, gender: null, rating: 8, votes: 999999999 })).toBe(id);
    release();
    expect(await shown).toMatchObject({ final: false });
    // Shown from the second photo for now, with the choice open and not noted as tried: the next
    // background step makes it, not one a day later (5 December 2026: seven perfumes waited a day)
    expect(mem.prepare('SELECT photo, photo_tried_at FROM second_link WHERE id = ?').get(id)).toEqual({ photo: null, photo_tried_at: null });
    mem.prepare("INSERT INTO image_meta (id, bounds, model, source) VALUES (?, NULL, 'bria+glass3', 'second')").run(id);
    const asked: number[] = [];
    expect(await secondSource.enrichStep(async (row) => { asked.push(row.id); })).toBe('chose');
    expect(asked).toEqual([id]);
  }, 20000);

  it('keeps a choice made by hand, also while its photo does not download', async () => {
    serve(await lone(2400), null);
    const id = linkedPerfume('c0ffe4', 9105);
    secondSource.choosePhotoByHand(id, true);
    // The second photo is gone for now: the first is shown meanwhile, and the choice stays
    expect(await service.image(id, 'small')).toMatchObject({ final: false });
    expect(requested.some((u) => u.includes('o.9105.jpg'))).toBe(true);
    expect(secondSource.linked(id)).toMatchObject({ photo: true });
  }, 20000);
});

describe('cut-outs made before the glass repair restored missing pieces', () => {
  const realFetch = global.fetch;
  let requested: string[];
  afterEach(() => { global.fetch = realFetch; worker.down = false; });
  beforeEach(() => {
    requested = [];
    mem.prepare('DELETE FROM image_jobs').run();
    // Each case starts with no cut-out waiting for its check
    mem.prepare("UPDATE image_meta SET model = 'bria+glass3' WHERE model = 'bria+glass2'").run();
  });
  const SIZE = 240;
  const model = (id: number) => (mem.prepare('SELECT model FROM image_meta WHERE id = ?').get(id) as { model: string }).model;

  /** A studio photo of a bottle with a gold label over a heavy base of slightly grey glass, as a JPEG. */
  async function photo(width = SIZE): Promise<Buffer> {
    const rgb = Buffer.alloc(width * SIZE * 3, 255);
    const paint = (x0: number, y0: number, x1: number, y1: number, c: (y: number) => number[]) => {
      for (let y = y0; y < y1; y++) for (let x = x0; x < x1; x++) rgb.set(c(y), (y * width + x) * 3);
    };
    paint(80, 20, 160, 140, () => [190, 150, 100]);
    paint(80, 140, 160, 240, (y) => { const v = y < 230 ? 244 : 244 - (y - 229) * 4; return [v, v, v]; });
    return sharp(rgb, { raw: { width, height: SIZE, channels: 3 } }).jpeg({ quality: 100, chromaSubsampling: '4:4:4' }).toBuffer();
  }

  /** The cut-out of that photo as it is stored; `bite` leaves a piece of the base out, as the model did. */
  async function store(name: string, jpeg: Buffer, bite: boolean, source = 'first'): Promise<number> {
    const id = catalog.upsertItem({ path: `Glass/${name}`, mediaKey: name, image: `perfumes/gl/${name}_x.jpg`, name, brand: 'Glass', variant: null, year: 2026, gender: null, rating: 8, votes: 10 });
    const rgba = await sharp(jpeg).ensureAlpha().raw().toBuffer();
    for (let y = 0; y < SIZE; y++) {
      for (let x = 0; x < SIZE; x++) {
        const product = x >= 80 && x < 160 && y >= 20 && !(bite && x >= 105 && x < 135 && y >= 200);
        rgba[(y * SIZE + x) * 4 + 3] = product ? 255 : 0;
      }
    }
    const webp = await sharp(rgba, { raw: { width: SIZE, height: SIZE, channels: 4 } }).webp({ quality: 85, alphaQuality: 95 }).toBuffer();
    for (const width of [240, 720, 1440]) catalog.setImage(id, width, 'image/webp', webp);
    catalog.setImageMeta(id, null, 'bria+glass2', source);
    return id;
  }
  const serve = (body: Buffer | null) => {
    global.fetch = (async (url: string) => {
      requested.push(String(url));
      return body
        ? { ok: true, url: String(url), headers: new Headers({ 'content-type': 'image/jpeg' }), arrayBuffer: async () => body }
        : { ok: false, url: String(url), headers: new Headers() };
    }) as unknown as typeof fetch;
  };

  it('stay current until they are checked against their photo', async () => {
    const id = await store('unchecked', await photo(), true);
    expect(service.imageStored(id, 'large')).toBe(true);
    expect(catalog.imageJobQueued(id)).toBe(false);
  });

  it('are marked current when the repair changes nothing, and rendered again when it restores glass', async () => {
    const jpeg = await photo();
    serve(jpeg);
    const whole = await store('whole', jpeg, false);
    const bitten = await store('bitten', jpeg, true);
    await service.recheckGlass(0);
    expect(model(whole)).toBe('bria+glass3');
    expect(catalog.imageJobQueued(whole)).toBe(false);
    expect(service.imageStored(whole, 'large')).toBe(true);
    // The old cut-out is still served, and its new one is queued
    expect(model(bitten)).toBe('stale');
    expect(catalog.imageJobQueued(bitten)).toBe(true);
    expect(catalog.hasFinalImage(bitten, 720)).toBe(true);
    expect(service.imageStored(bitten, 'large')).toBe(false);
  }, 30000);

  it('are compared with their own photo only: one download, and no photo is chosen on the way', async () => {
    const jpeg = await photo();
    serve(jpeg);
    // Linked to the second source, the choice between the two photos still open
    const first = await store('ownfirst', jpeg, false);
    mem.prepare('INSERT INTO second_link (id, sid, path, photo) VALUES (?, 501, ?, NULL)').run(first, '/perfume/Glass/Own-501.html');
    // Made from the second source's photo
    const second = await store('ownsecond', jpeg, false, 'second');
    mem.prepare('INSERT INTO second_link (id, sid, path, photo) VALUES (?, 502, ?, 1)').run(second, '/perfume/Glass/Own-502.html');
    await service.recheckGlass(0);
    expect(requested).toHaveLength(2);
    expect(requested.filter((u) => u.includes('ownfirst_x.jpg'))).toHaveLength(1);
    expect(requested.filter((u) => u.includes('/o.502.jpg'))).toHaveLength(1);
    expect(secondSource.linked(first)).toMatchObject({ photo: null });
    expect([model(first), model(second)]).toEqual(['bria+glass3', 'bria+glass3']);
  }, 30000);

  it('are queued without a look when the other source\'s photo was chosen since', async () => {
    const jpeg = await photo();
    serve(jpeg);
    const id = await store('chosen', jpeg, false);
    mem.prepare('INSERT INTO second_link (id, sid, path, photo) VALUES (?, 503, ?, 1)').run(id, '/perfume/Glass/Chosen-503.html');
    await service.recheckGlass(0);
    // (the queue may already be fetching the chosen photo for the new cut-out)
    expect(requested.filter((u) => u.includes('chosen_x.jpg'))).toHaveLength(0);
    expect(model(id)).toBe('stale');
    expect(catalog.imageJobQueued(id)).toBe(true);
  }, 30000);

  it('are left as they are while their photo cannot be downloaded, and checked at the next start', async () => {
    const jpeg = await photo();
    serve(null);
    const id = await store('nophoto', jpeg, true);
    await service.recheckGlass(0);
    expect(model(id)).toBe('bria+glass2');
    expect(catalog.imageJobQueued(id)).toBe(false);
    expect(service.imageStored(id, 'large')).toBe(true);
  }, 30000);

  it('are tried once more at the end of the pass when something failed in passing', async () => {
    const jpeg = await photo();
    const steady = await store('steady', jpeg, false);
    const flaky = await store('flaky', jpeg, false);
    let refused = 0;
    global.fetch = (async (url: string) => {
      requested.push(String(url));
      // The photo host refuses this one once
      if (String(url).includes('flaky_x.jpg') && refused++ === 0) return { ok: false, url: String(url), headers: new Headers() };
      return { ok: true, url: String(url), headers: new Headers({ 'content-type': 'image/jpeg' }), arrayBuffer: async () => jpeg };
    }) as unknown as typeof fetch;
    await service.recheckGlass(0);
    expect(requested.filter((u) => u.includes('flaky_x.jpg'))).toHaveLength(2);
    expect([model(steady), model(flaky)]).toEqual(['bria+glass3', 'bria+glass3']);
  }, 30000);

  it('are not waited for again in that second try, when the same ones still fail', async () => {
    const jpeg = await photo();
    const steady = await store('steadier', jpeg, false);
    // checked first: the most popular
    mem.prepare('UPDATE catalog SET votes = 99 WHERE id = ?').run(steady);
    for (let i = 0; i < 10; i++) await store(`gone${i}`, jpeg, false);
    global.fetch = (async (url: string) => {
      requested.push(String(url));
      return String(url).includes('gone')
        ? { ok: false, url: String(url), headers: new Headers() }
        : { ok: true, url: String(url), headers: new Headers({ 'content-type': 'image/jpeg' }), arrayBuffer: async () => jpeg };
    }) as unknown as typeof fetch;
    let pauses = 0;
    const realTimeout = global.setTimeout;
    global.setTimeout = ((fn: () => void, ms?: number) => { if (ms === 60000) pauses++; return realTimeout(fn, 0); }) as unknown as typeof setTimeout;
    try {
      await service.recheckGlass(0, 60000);
    } finally {
      global.setTimeout = realTimeout;
    }
    // One that works, then ten that do not: a pause after the fifth and after the tenth.
    // Then the ten once more, straight through
    expect(pauses).toBe(2);
    expect(requested).toHaveLength(21);
    expect(model(steady)).toBe('bria+glass3');
  }, 30000);

  it('are left as they are while the worker gives no answer: nothing is marked unchanged unseen', async () => {
    const jpeg = await photo();
    serve(jpeg);
    worker.down = true;
    const id = await store('noworker', jpeg, true);
    await service.recheckGlass(0);
    expect(model(id)).toBe('bria+glass2');
    expect(catalog.imageJobQueued(id)).toBe(false);
  }, 30000);

  it('wait when nothing can be checked instead of running through the catalog', async () => {
    const jpeg = await photo();
    serve(null);
    for (let i = 0; i < 12; i++) await store(`down${i}`, jpeg, false);
    let pauses = 0;
    const realTimeout = global.setTimeout;
    // The pause between tries is the only timer of 60 s here: count it and do not sit through it
    global.setTimeout = ((fn: () => void, ms?: number) => { if (ms === 60000) pauses++; return realTimeout(fn, 0); }) as unknown as typeof setTimeout;
    try {
      await service.recheckGlass(0, 60000);
    } finally {
      global.setTimeout = realTimeout;
    }
    // 12 photos that do not download: a pause after the fifth and after the tenth
    expect(pauses).toBe(2);
    expect(requested).toHaveLength(12);
  }, 30000);

  it('are kept when the photo under their address is not the one they show', async () => {
    const jpeg = await photo();
    const recoloured = await store('recoloured', jpeg, false);
    serve(await sharp({ create: { width: SIZE, height: SIZE, channels: 3, background: '#203040' } }).jpeg().toBuffer());
    await service.recheckGlass(0);
    expect(model(recoloured)).toBe('bria+glass2');
    expect(catalog.imageJobQueued(recoloured)).toBe(false);
    // ...or one of another shape
    const reshaped = await store('reshaped', jpeg, false);
    serve(await photo(SIZE * 2));
    await service.recheckGlass(0);
    expect(model(reshaped)).toBe('bria+glass2');
    expect(catalog.imageJobQueued(reshaped)).toBe(false);
  }, 30000);
});

describe('a perfume without a photo of its own', () => {
  const realGet = transport.get;
  let secondDetail: jest.SpiedFunction<typeof secondSource.detailFor>;
  let asked: string[];
  // As the first source serves it: a placeholder where the photo would be, and further down
  // the photos of other perfumes of the house
  const page = (name: string, more = '') => `<html><head><title>${name} by Rimmel » Reviews & Perfume Facts</title></head><body>
    <div class="p_image_wrapper"><div id="p_image_holder_no_imagery" class="text-center">
      <img src="https://www.parfumo.com/assets/images/perfume_bottle/480.png" alt="${name} by Rimmel" class="p-main-img" fetchpriority="high" itemprop="image">
    </div></div>
    <h1 class="p_name_h1" itemprop="name">${name} <span itemprop="brand" itemscope itemtype="https://schema.org/Brand"><span class="p_brand_name nobold"><a href="https://www.parfumo.com/Perfumes/Rimmel_Eugene_Rimmel" itemprop="url"><span itemprop="name">Rimmel</span></a> <a href="https://www.parfumo.com/Release_Years/1866"><span class="label_a">1866</span></a></span></span></h1>
    <div class="p_details_desc"><span itemprop="description">A perfume by Rimmel for women, released in 1866. It appears to have been discontinued.</span></div>
    ${more}
    <h2>Popular by Rimmel</h2>
    <div class="pgrid pgrid-tiny"><a href="https://www.parfumo.com/Perfumes/Rimmel_Eugene_Rimmel/Eau_de_Tabac" class="col"><img src="https://media.parfumo.com/perfumes/fc/fcfea1-eau-de-tabac-rimmel_1200.jpg?width=140&aspect_ratio=1:1" alt="Eau de Tabac by Rimmel" loading="lazy"></a></div>
    </body></html>`;
  const rated = '<div itemprop="aggregateRating" itemscope itemtype="https://schema.org/AggregateRating"><span itemprop="ratingValue">7.4</span> <span itemprop="ratingCount">12 Ratings</span></div>';
  const entry = (name: string) => catalog.upsertItem({
    path: `Rimmel_Eugene_Rimmel/${name}`, mediaKey: null, image: null, name, brand: 'Rimmel', variant: null, year: 1866, gender: 'female', rating: null, votes: null,
  });
  beforeEach(() => {
    asked = []; saved.length = 0; service.forgetFakePages(); secondDetail = jest.spyOn(secondSource, 'detailFor').mockResolvedValue(null);
    // The request budget is shared: no test here depends on what the tests before it used up
    for (const table of ['upstream_requests', 'upstream_state']) mem.prepare(`DELETE FROM ${table}`).run();
    transport.get = async (url: string) => { asked.push(url); return { status: 200, body: page(url.split('/').pop()!, url.endsWith('Rated') ? rated : ''), redirect: '' }; };
  });
  beforeAll(() => { transport.noGap = true; });
  afterEach(() => { transport.get = realGet; secondDetail.mockRestore(); service.forgetFakePages(); });
  afterAll(() => { transport.noGap = false; });

  it('has its page stored even when nobody rated or described it yet', async () => {
    const id = entry('Tilia');
    const detail = await service.detail(id, 'https://h');
    expect(saved).toHaveLength(1);
    expect(saved[0]).toMatchObject({ name: 'Tilia', brand: 'Rimmel', imageUrl: undefined });
    expect(detail).toMatchObject({ name: 'Tilia', brand: 'Rimmel', imageStatus: 'none', description: expect.stringContaining('released in 1866') });
    // ...and it is not taken for another perfume's page: asked once, nothing paused
    expect(asked.filter((u) => u.endsWith('/Tilia'))).toHaveLength(1);
    await service.detail(entry('Malvetta'), 'https://h');
    expect(saved).toHaveLength(2);
  });

  it('keeps the barcode its page gives', async () => {
    const id = entry('Barcoded');
    transport.get = async (url: string) => ({ status: 200, body: page(url.split('/').pop()!, '<meta itemprop="gtin13" content="3348901333030">'), redirect: '' });
    await service.detail(id, 'https://h');
    expect(mem.prepare('SELECT barcode FROM catalog WHERE id = ?').get(id)).toEqual({ barcode: '3348901333030' });
  });

  it('never gets the photo of another perfume of the house from further down its page', async () => {
    const id = entry('Rated');
    await service.detail(id, 'https://h');
    expect(saved[0]).toMatchObject({ name: 'Rated', rating: 7.4, imageUrl: undefined });
    expect(catalog.getById(id)).toMatchObject({ image: null, media_key: null });
  });
});

describe('a page that is another perfume\'s under this perfume\'s name', () => {
  const realGet = transport.get;
  let secondDetail: jest.SpiedFunction<typeof secondSource.detailFor>;
  let asked: string[];
  const page = (photo: string) => `<html><head><title>Aventus by Creed</title></head><body><div itemscope itemtype="https://schema.org/Product">
    <h1 class="p_name_h1" itemprop="name">Aventus <span itemprop="brand"><span itemprop="name">Creed</span></span></h1>
    <a class="p_img"><img class="p-main-img" itemprop="image" src="https://media.parfumo.com/perfumes/${photo}?width=720&aspect_ratio=1:1"></a>
    </div></body></html>`;
  const answer = (html: string) => { transport.get = async (url: string) => { asked.push(url); return { status: 200, body: html, redirect: '' }; }; };
  beforeEach(() => {
    asked = []; saved.length = 0; service.forgetFakePages(); secondDetail = jest.spyOn(secondSource, 'detailFor').mockResolvedValue(null);
    for (const table of ['upstream_requests', 'upstream_state']) mem.prepare(`DELETE FROM ${table}`).run();
  });
  beforeAll(() => { transport.noGap = true; });
  afterEach(() => { transport.get = realGet; secondDetail.mockRestore(); service.forgetFakePages(); });
  afterAll(() => { transport.noGap = false; });
  /** Each with a photo of its own: entries are found again by the key in the photo's file name. */
  const entry = (name: string, key: string) => catalog.upsertItem({
    path: `Creed/${name}`, mediaKey: key, image: `perfumes/${key.slice(0, 2)}/${key}_${name}-creed_1200.jpg`, name, brand: 'Creed', variant: null, year: 2010, gender: 'male', rating: 8.4, votes: 8903,
  });

  it('is not stored: neither its details nor its photo, and the entry stays as it was', async () => {
    const id = entry('fakepage', 'aa11b1');
    answer(page('0d/0d9e6c-ippi-patchouli-essence-de-parfum-carrement-belle_1200.jpg'));
    await expect(service.detail(id, 'https://h')).rejects.toMatchObject({ statusCode: 503 });
    expect(saved).toHaveLength(0);
    expect(catalog.getById(id)).toMatchObject({ media_key: 'aa11b1', image: 'perfumes/aa/aa11b1_fakepage-creed_1200.jpg', gender: 'male' });
    expect(catalog.getSimilar(id)).toBeNull();
  });

  it('is asked for once more, and the perfume\'s own page from the second answer is stored', async () => {
    const id = entry('secondtry', 'aa11b7');
    const answers = [page('0d/0d9e6c-ippi-patchouli-essence-de-parfum-carrement-belle_1200.jpg'), page('aa/aa11b7_secondtry-creed_1200.jpg')];
    transport.get = async (url: string) => { asked.push(url); return { status: 200, body: answers.shift() ?? '', redirect: '' }; };
    await service.detail(id, 'https://h');
    expect(asked.filter((u) => u.includes('Creed/secondtry'))).toHaveLength(2);
    expect(saved).toHaveLength(1);
    expect(catalog.getById(id)).toMatchObject({ media_key: 'aa11b7' });
    // ...and nothing is paused: the next perfume is asked for as usual
    const next = entry('aftersecondtry', 'aa11b8');
    answer(page('aa/aa11b8_aftersecondtry-creed_1200.jpg'));
    await service.detail(next, 'https://h');
    expect(saved).toHaveLength(2);
  });

  it('stops perfume pages being asked for, for a while', async () => {
    const first = entry('fakefirst', 'aa11b2'), next = entry('fakenext', 'aa11b3');
    answer(page('0d/0d9e6c-ippi-patchouli-essence-de-parfum-carrement-belle_1200.jpg'));
    await expect(service.detail(first, 'https://h')).rejects.toMatchObject({ statusCode: 503 });
    // asked twice: the second request would usually leave from another address
    expect(asked.filter((u) => u.includes('Creed/fakefirst'))).toHaveLength(2);
    const before = asked.length;
    await expect(service.detail(next, 'https://h')).rejects.toMatchObject({ statusCode: 503 });
    expect(asked.length).toBe(before);
  });

  it('is told from the perfume\'s own page, which is stored', async () => {
    const id = entry('ownpage', 'aa11b4');
    answer(page('aa/aa11b4_ownpage-creed_1200.jpg'));
    await service.detail(id, 'https://h');
    expect(saved).toHaveLength(1);
    expect(asked.filter((u) => u.includes('Creed/ownpage'))).toHaveLength(1);
  });

  it('is answered from the second source alone when that has the perfume', async () => {
    const id = entry('secondonly', 'aa11b6');
    answer(page('0d/0d9e6c-ippi-patchouli-essence-de-parfum-carrement-belle_1200.jpg'));
    secondDetail.mockResolvedValue({ notes: { top: ['Pineapple'], heart: ['Birch'], base: ['Musk'] }, accords: [{ name: 'Fruity', strength: 100 }], perfumers: ['Erwin Creed'], gender: 'male' });
    const detail = await service.detail(id, 'https://h');
    expect(detail).toMatchObject({ name: 'secondonly', brand: 'Creed', perfumer: 'Erwin Creed', accords: ['Fruity'] });
    expect(JSON.stringify(detail.notes)).toContain('Pineapple');
    expect(saved).toHaveLength(0);
  });

  it('is suspected when the photo is of the same house only and the page has no ratings', async () => {
    const id = entry('samehouse', 'aa11b5');
    answer(page('49/49a8e0-foxcroft-creed_1200.jpg'));
    await expect(service.detail(id, 'https://h')).rejects.toMatchObject({ statusCode: 503 });
    expect(saved).toHaveLength(0);
  });
});

describe('a perfume asked for again while its page is being read', () => {
  const realGet = transport.get;
  let secondDetail: jest.SpiedFunction<typeof secondSource.detailFor>;
  let asked: string[];
  let release: () => void;
  const page = (name: string, key: string) => `<html><head><title>${name} by Creed</title></head><body><div itemscope itemtype="https://schema.org/Product">
    <h1 class="p_name_h1" itemprop="name">${name} <span itemprop="brand"><span itemprop="name">Creed</span></span></h1>
    <a class="p_img"><img class="p-main-img" itemprop="image" src="https://media.parfumo.com/perfumes/${key.slice(0, 2)}/${key}_${name.toLowerCase()}-creed_1200.jpg?width=720&aspect_ratio=1:1"></a>
    </div></body></html>`;
  /** The source answers each perfume page only once `release` is called: two askers meet while it is being read. */
  const answerLater = (name: string, key: string) => {
    const gate = new Promise<void>((r) => { release = r; });
    transport.get = async (url: string) => { asked.push(url); await gate; return { status: 200, body: page(name, key), redirect: '' }; };
  };
  const pagesOf = (name: string) => asked.filter((u) => u.includes(`Creed/${name}`)).length;
  const settle = () => new Promise((r) => setTimeout(r, 20));
  const entry = (name: string, key: string) => catalog.upsertItem({
    path: `Creed/${name}`, mediaKey: key, image: `perfumes/${key.slice(0, 2)}/${key}_${name.toLowerCase()}-creed_1200.jpg`, name, brand: 'Creed', variant: null, year: 2010, gender: 'male', rating: 8.4, votes: 8903,
  });
  beforeEach(() => {
    asked = []; saved.length = 0; service.forgetFakePages(); secondDetail = jest.spyOn(secondSource, 'detailFor').mockResolvedValue(null);
    for (const table of ['upstream_requests', 'upstream_state']) mem.prepare(`DELETE FROM ${table}`).run();
  });
  beforeAll(() => { transport.noGap = true; });
  afterEach(() => { transport.get = realGet; secondDetail.mockRestore(); service.forgetFakePages(); });
  afterAll(() => { transport.noGap = false; });

  it('is read from the source once when two open it at the same time, and both get its details', async () => {
    const id = entry('Opentwice', 'ee55f1');
    answerLater('Opentwice', 'ee55f1');
    const both = Promise.all([service.detail(id, 'https://h'), service.detail(id, 'https://h')]);
    await settle();
    release();
    const [one, other] = await both;
    expect(pagesOf('Opentwice')).toBe(1);
    expect(saved).toHaveLength(1);
    for (const d of [one, other]) expect(d).toMatchObject({ id, name: 'Opentwice', brand: 'Creed' });
  });

  it('joins the reading a scan started ahead of time, when the perfume is then opened', async () => {
    const id = entry('Scannedfirst', 'ee55f2');
    answerLater('Scannedfirst', 'ee55f2');
    // A confident match warms the perfume: its page is read in the background
    expect((await match('Creed Scannedfirst', 5))[0]?.row.id).toBe(id);
    const opened = service.detail(id, 'https://h');
    await settle();
    release();
    expect(await opened).toMatchObject({ id, name: 'Scannedfirst' });
    expect(pagesOf('Scannedfirst')).toBe(1);
    expect(saved).toHaveLength(1);
  });

  /**
   * An unrelated request under way holds the source's queue until `release` of it; a scan then warms the perfume, so its
   * background reading waits in the queue when it is opened.
   */
  const holdQueueThenWarm = async (name: string, answer: (url: string) => { status: number; body: string; redirect: string }) => {
    let releaseHold!: () => void;
    let held!: () => void;
    const hold = new Promise<void>((r) => { releaseHold = r; });
    const holding = new Promise<void>((r) => { held = r; });
    transport.get = async (url: string) => {
      asked.push(url);
      if (url.endsWith('/hold')) { held(); await hold; }
      return answer(url);
    };
    const first = firstUpstream.get('https://www.parfumo.com/hold', 'waiting');
    await holding;
    expect((await match(`Creed ${name}`, 5))[0]?.row.id).toBeGreaterThan(0);
    return { first, releaseHold };
  };

  it('gets someone waiting who joins a background reading the page when the background share is used up', async () => {
    const id = entry('Sharerefused', 'ee55f3');
    // The minute's background share (6 of 12) is used up; the share kept for someone waiting is not
    const now = Math.floor(Date.now() / 1000);
    for (let i = 0; i < 6; i++) mem.prepare('INSERT INTO upstream_requests (source, at) VALUES (?, ?)').run('first', now);
    const { first, releaseHold } = await holdQueueThenWarm('Sharerefused', () => ({ status: 200, body: page('Sharerefused', 'ee55f3'), redirect: '' }));
    const opened = service.detail(id, 'https://h');
    releaseHold();
    await first;
    expect(await opened).toMatchObject({ id, name: 'Sharerefused' });
    expect(pagesOf('Sharerefused')).toBe(1);
  });

  it('gives everyone waiting who joined a background reading that got an error page one request of their own, shared', async () => {
    const id = entry('Multijoiner', 'ee55fa');
    let pages = 0;
    const { first, releaseHold } = await holdQueueThenWarm('Multijoiner', (url) => (url.includes('Creed/Multijoiner') && pages++ === 0
      ? { status: 500, body: '', redirect: '' }
      : { status: 200, body: page('Multijoiner', 'ee55fa'), redirect: '' }));
    const opened = Promise.allSettled([service.detail(id, 'https://h'), service.detail(id, 'https://h'), service.detail(id, 'https://h')]);
    releaseHold();
    await first;
    const outcomes = await opened;
    expect(outcomes.map((result) => result.status)).toEqual(['fulfilled', 'fulfilled', 'fulfilled']);
    // The background reading's request, then one for all three
    expect(pagesOf('Multijoiner')).toBe(2);
  });

  it('still asks for someone waiting when the background reading they joined gets an error page', async () => {
    const id = entry('Errorpage', 'ee55f9');
    let pages = 0;
    const { first, releaseHold } = await holdQueueThenWarm('Errorpage', (url) => (url.includes('Creed/Errorpage') && pages++ === 0
      ? { status: 500, body: '', redirect: '' }
      : { status: 200, body: page('Errorpage', 'ee55f9'), redirect: '' }));
    const opened = service.detail(id, 'https://h');
    releaseHold();
    await first;
    expect(await opened).toMatchObject({ id, name: 'Errorpage' });
    // The background reading's request, then their own: as many as before readings were shared
    expect(pagesOf('Errorpage')).toBe(2);
  });

  it('keeps its place in the queue for someone waiting who joins a background reading (later requests do not take the budget first)', async () => {
    const id = entry('Queueplace', 'ee55f4');
    // Nine of the minute's twelve requests are spent: past the background share (six), three left for someone waiting
    const now = Math.floor(Date.now() / 1000);
    for (let i = 0; i < 9; i++) mem.prepare('INSERT INTO upstream_requests (source, at) VALUES (?, ?)').run('first', now);
    let releaseHold!: () => void;
    let held!: () => void;
    const hold = new Promise<void>((r) => { releaseHold = r; });
    const holding = new Promise<void>((r) => { held = r; });
    transport.get = async (url: string) => {
      asked.push(url);
      if (url.endsWith('/hold')) { held(); await hold; }
      return { status: 200, body: page('Queueplace', 'ee55f4'), redirect: '' };
    };
    // An unrelated request is under way (the tenth); the scan's warm reading of the perfume queues behind it
    const first = firstUpstream.get('https://www.parfumo.com/hold', 'waiting');
    await holding;
    expect((await match('Creed Queueplace', 5))[0]?.row.id).toBe(id);
    // Someone opens the perfume; then two more requests for someone waiting arrive
    const opened = service.detail(id, 'https://h').then((value) => ({ value }), (error) => ({ error }));
    await new Promise((r) => setImmediate(r));
    const later = Promise.allSettled([
      firstUpstream.get('https://www.parfumo.com/later1', 'waiting'),
      firstUpstream.get('https://www.parfumo.com/later2', 'waiting'),
    ]);
    releaseHold();
    await first;
    expect(await opened).toHaveProperty('value.name', 'Queueplace');
    await later;
    expect(pagesOf('Queueplace')).toBe(1);
  });

  it('keeps the place in the queue of someone waiting who joins a background request under way that then gets an error page', async () => {
    const id = entry('Retryqueue', 'ee55fb');
    // Five of the minute's twelve requests are spent; the scan's warm reading of the perfume will be the sixth
    const now = Math.floor(Date.now() / 1000);
    for (let i = 0; i < 5; i++) mem.prepare('INSERT INTO upstream_requests (source, at) VALUES (?, ?)').run('first', now);
    let answerBackground!: () => void;
    let backgroundAsked!: () => void;
    const answer = new Promise<void>((r) => { answerBackground = r; });
    const backgroundUnderWay = new Promise<void>((r) => { backgroundAsked = r; });
    let pages = 0;
    transport.get = async (url: string) => {
      asked.push(url);
      if (url.includes('Creed/Retryqueue') && pages++ === 0) {
        backgroundAsked();
        await answer;
        return { status: 500, body: '', redirect: '' };
      }
      return { status: 200, body: page('Retryqueue', 'ee55fb'), redirect: '' };
    };
    expect((await match('Creed Retryqueue', 5))[0]?.row.id).toBe(id);
    await backgroundUnderWay;
    // Someone opens it while that request is under way; then six more requests for someone waiting would use the rest
    const opened = service.detail(id, 'https://h').then((value) => ({ value }), (error) => ({ error }));
    await new Promise((r) => setImmediate(r));
    const later = Promise.allSettled(Array.from({ length: 6 }, (_, i) => firstUpstream.get(`https://www.parfumo.com/later${i}`, 'waiting')));
    answerBackground();
    expect(await opened).toHaveProperty('value.name', 'Retryqueue');
    // The open's own request came before the six: the last of them is the one refused
    expect((await later).map((r) => r.status)).toEqual(['fulfilled', 'fulfilled', 'fulfilled', 'fulfilled', 'fulfilled', 'rejected']);
  });

  it('makes the rest of a background reading for someone waiting who joined it: its next request is not refused for the background share', async () => {
    const id = entry('Promoted', 'ee55fd');
    // Five of the minute's twelve requests are spent; the warm reading's first request is the sixth, the last of the background share
    const now = Math.floor(Date.now() / 1000);
    for (let i = 0; i < 5; i++) mem.prepare('INSERT INTO upstream_requests (source, at) VALUES (?, ?)').run('first', now);
    let answerBackground!: () => void;
    let backgroundAsked!: () => void;
    const answer = new Promise<void>((r) => { answerBackground = r; });
    const backgroundUnderWay = new Promise<void>((r) => { backgroundAsked = r; });
    let pages = 0;
    transport.get = async (url: string) => {
      asked.push(url);
      if (url.includes('Creed/Promoted')) {
        pages++;
        // Another perfume's page first (asked once more), then an error page, then its own
        if (pages === 1) { backgroundAsked(); await answer; return { status: 200, body: page('Foreign', '112233'), redirect: '' }; }
        if (pages === 2) return { status: 500, body: '', redirect: '' };
      }
      return { status: 200, body: page('Promoted', 'ee55fd'), redirect: '' };
    };
    expect((await match('Creed Promoted', 5))[0]?.row.id).toBe(id);
    await backgroundUnderWay;
    const opened = service.detail(id, 'https://h');
    answerBackground();
    expect(await opened).toMatchObject({ id, name: 'Promoted' });
    // The reading's second request is made for them (as background it would be refused), then their own
    expect(pagesOf('Promoted')).toBe(3);
  });

  it('gives someone waiting who joins a background reading its "not found", without asking again', async () => {
    const id = entry('Nopagejoined', 'ee55fc');
    const { first, releaseHold } = await holdQueueThenWarm('Nopagejoined', (url) => (url.includes('Creed/Nopagejoined')
      ? { status: 404, body: '', redirect: '' }
      : { status: 200, body: '', redirect: '' }));
    const opened = service.detail(id, 'https://h');
    releaseHold();
    await first;
    await expect(opened).rejects.toMatchObject({ statusCode: 404 });
    expect(pagesOf('Nopagejoined')).toBe(1);
  });

  it('gives every asker the same "not found", and reads the page again for a later asker', async () => {
    const id = entry('Notfoundonce', 'ee55f5');
    let go!: () => void;
    const gate = new Promise<void>((r) => { go = r; });
    transport.get = async (url: string) => { asked.push(url); await gate; return { status: 404, body: '', redirect: '' }; };
    const outcomes = Promise.allSettled([service.detail(id, 'https://h'), service.detail(id, 'https://h')]);
    await settle();
    go();
    for (const result of await outcomes) expect(result).toMatchObject({ status: 'rejected', reason: { statusCode: 404 } });
    expect(pagesOf('Notfoundonce')).toBe(1);
    answerLater('Notfoundonce', 'ee55f5');
    const next = service.detail(id, 'https://h');
    await settle();
    release();
    expect(await next).toMatchObject({ name: 'Notfoundonce' });
    expect(pagesOf('Notfoundonce')).toBe(2);
  });

  it('gives every asker the refusal of another perfume\'s page, stores nothing, and keeps perfume pages resting', async () => {
    const id = entry('Fakeforboth', 'ee55f8');
    let go!: () => void;
    const gate = new Promise<void>((r) => { go = r; });
    transport.get = async (url: string) => { asked.push(url); await gate; return { status: 200, body: page('Foreign', '112233'), redirect: '' }; };
    expect((await match('Creed Fakeforboth', 5))[0]?.row.id).toBe(id);
    const outcomes = Promise.allSettled([service.detail(id, 'https://h'), service.detail(id, 'https://h')]);
    await settle();
    go();
    for (const result of await outcomes) expect(result).toMatchObject({ status: 'rejected', reason: { statusCode: 503 } });
    expect(saved).toHaveLength(0);
    // Asked twice in all (once more, as a foreign page is), and not again while perfume pages rest
    expect(pagesOf('Fakeforboth')).toBe(2);
    await expect(service.detail(id, 'https://h')).rejects.toMatchObject({ statusCode: 503 });
    expect(pagesOf('Fakeforboth')).toBe(2);
  });
});

describe('what a perfume costs', () => {
  const realGet = transport.get;
  const now = () => Math.floor(Date.now() / 1000);
  let asked: string[];
  /** The offers page of each perfume, by its page address; several are served one after another */
  let pages: Record<string, string | string[]>;
  let ratesStatus: number;
  // An offer as the first source's offers page has it; the shop's own page names the product
  const offer = (shop: string, price: string, size: string, product: string) => `<div class="col">
    <a href="https://www.dpbolvw.net/click-7518701-14472060?url=${encodeURIComponent(`https://www.${shop}/${product}.html`)}" class="card" target="_blank">
    <img src="https://img.parfumo.de/programs/20.png" class="prog_img" alt="${shop}">
    <div class="price pblue bold"><span class="price-split"><span class="price-int">${price.split('.')[0]}</span><span class="price-sup">${price.split('.')[1]}<span class="price-cur">$</span></span></span> <span class="label_a small ml-0-5">${size}</span></div>
    </a></div>`;
  const offersPage = (...offers: string[]) => `<html><head><title>Sauvage by Dior Preise</title></head><body><div class="prices-header-actions"></div>
    ${offers.length ? `<div class="prices-grid mt-0-5 mb-4">${offers.join('')}</div>` : 'No offers found'}
    <div class="ebay_wrapper"><div class="prices-grid products-grid-ebay mt-0-5 hide"></div></div></body></html>`;
  /** Three shops' offers for the perfume of that name: 100 ml at 135 and 120.50, 30 ml at 75 */
  const offered = (name: string) => {
    const product = `christian-dior-mens-${name.toLowerCase().replace(/ /g, '-')}-edt-spray`;
    return offersPage(offer('sephora.com', '135.00', '100 ml', product), offer('jomashop.com', '120.50', '3.4 oz', product), offer('macys.com', '75.00', '1 oz', product));
  };
  const ratesFile = `<Cube><Cube time='2026-12-01'><Cube currency='USD' rate='1.1600'/><Cube currency='RON' rate='5.0900'/>${
    'JPY BGN CZK DKK GBP HUF PLN SEK CHF ISK NOK TRY AUD BRL CAD CNY HKD IDR'.split(' ').map((c) => `<Cube currency='${c}' rate='2'/>`).join('')}</Cube></Cube>`;
  const entry = (name: string) => catalog.upsertItem({
    path: `Dior/${name}`, mediaKey: null, image: null, name, brand: 'Dior', variant: null, year: 2015, gender: 'male', rating: 8, votes: 100,
  });
  const offersAsked = () => asked.filter((url) => url.includes('/prices?'));
  const until = async (done: () => boolean) => {
    for (let i = 0; i < 400 && !done(); i++) await new Promise((r) => setTimeout(r, 5));
    expect(done()).toBe(true);
  };
  beforeAll(() => { transport.noGap = true; });
  beforeEach(() => {
    asked = []; pages = {}; ratesStatus = 200; service.forgetFakePages();
    for (const table of ['upstream_requests', 'upstream_state', 'market_offers', 'exchange_rates', 'live_queries']) mem.prepare(`DELETE FROM ${table}`).run();
    transport.get = async (url: string) => {
      asked.push(url);
      if (url.includes('ecb.europa.eu')) return { status: ratesStatus, body: ratesFile, redirect: '' };
      const path = url.match(/\/Perfumes\/([^?]+)\/prices\?/)?.[1];
      const held = path ? pages[path] : undefined;
      const body = Array.isArray(held) ? held.shift() : held;
      return body === undefined ? { status: 404, body: '', redirect: '' } : { status: 200, body, redirect: '' };
    };
  });
  afterAll(() => { transport.get = realGet; transport.noGap = false; });

  it('is read from the shops\' offers once, and answered from what is stored after that', async () => {
    const id = entry('Sauvage');
    pages['Dior/Sauvage'] = offered('Sauvage');
    const first = await service.prices(id, {});
    expect(first).toMatchObject({
      complete: true,
      prices: { id, currency: 'USD', estimate: { ml: 100, price: 127.75, basis: 'shops', low: 120.5, high: 135, shops: 2 }, sizes: [{ ml: 30 }, { ml: 100 }] },
    });
    expect(first.prices.asOf).toMatch(/^\d{4}-\d{2}-\d{2}T/);
    expect(asked).toEqual([expect.stringMatching(/\/Perfumes\/Dior\/Sauvage\/prices\?provider=&order=prog_name&reset=1$/)]);
    expect((await service.prices(id, { ml: 30 })).prices.estimate).toMatchObject({ ml: 30, price: 75 });
    expect((await service.prices(id, { ml: 50 })).prices.estimate).toMatchObject({ ml: 50, basis: 'scaled' });
    expect(asked).toHaveLength(1);
  });

  it('is not known when no shop offers the perfume, which is remembered', async () => {
    const id = entry('Unsold');
    pages['Dior/Unsold'] = offersPage();
    expect(await service.prices(id, { ml: 100 })).toEqual({ complete: true, prices: { id, currency: null, estimate: null, sizes: [], offers: [] } });
    await service.prices(id, {});
    expect(offersAsked()).toHaveLength(1);
    // A perfume without an offers page at all is the same
    const gone = entry('Gone');
    expect((await service.prices(gone, {})).prices.estimate).toBeNull();
    await service.prices(gone, {});
    expect(offersAsked()).toHaveLength(2);
  });

  it('is still to be read when the source cannot be asked now: nothing is stored', async () => {
    const id = entry('Busy');
    pages['Dior/Busy'] = offered('Busy');
    const fill = mem.prepare('INSERT INTO upstream_requests (source, at) VALUES (?, ?)');
    for (let i = 0; i < 12; i++) fill.run('first', now());
    expect(await service.prices(id, {})).toMatchObject({ complete: false, prices: { estimate: null } });
    expect(asked).toHaveLength(0);
    expect(priceBook.held(id, 'us')).toBeNull();
    mem.prepare('DELETE FROM upstream_requests').run();
    expect(await service.prices(id, {})).toMatchObject({ complete: true, prices: { estimate: { ml: 100 } } });
  });

  it('is not looked for at the first source twice when that has no such perfume', async () => {
    const id = catalog.insertFromSearch({ name: 'Nowhere Sold', brand: 'Maison Unlisted', year: 2020, gender: null });
    expect(await service.prices(id, {})).toMatchObject({ complete: true, prices: { estimate: null } });
    // It was searched for; no offers page was asked for, since it has no page
    expect(asked.length).toBeGreaterThan(0);
    expect(offersAsked()).toHaveLength(0);
    const before = asked.length;
    await service.prices(id, {});
    expect(asked).toHaveLength(before);
    // On a shelf it is "no price", not "still to be read" for ever
    const other = catalog.insertFromSearch({ name: 'Nowhere Sold Either', brand: 'Maison Unlisted', year: 2021, gender: null });
    expect(await service.pricesOf([{ id: other }])).toMatchObject([{ id: other, pending: true }]);
    await until(() => !!priceBook.held(other, 'us'));
    const [again] = await service.pricesOf([{ id: other }]);
    expect(again).toMatchObject({ id: other, estimate: null });
    expect(again.pending).toBeUndefined();
  });

  it('is never another perfume\'s: such offers are asked for once more, and then none are kept', async () => {
    const foreign = () => offersPage(...['sephora.com', 'jomashop.com', 'macys.com', 'fragrancex.com'].map((shop) => offer(shop, '99.00', '100 ml', 'chanel-bleu-de-chanel-edp'))).replace('</body>', '<img class="p-main-img" src="https://media.parfumo.com/perfumes/ab/abcdef-bleu-de-chanel_1200.jpg"></body>');
    const id = entry('Marked');
    pages['Dior/Marked'] = [foreign(), foreign()];
    // Not "no shop offers it": the reading failed, and is worth another try in six hours
    const marked = await service.prices(id, {});
    expect(marked).toMatchObject({ complete: false, prices: { estimate: null, sizes: [] } });
    expect(marked.retryAfter).toBeGreaterThan(6 * 3600 - 10);
    expect(offersAsked()).toHaveLength(2);
    expect(priceBook.held(id, 'us')).toMatchObject({ offers: null, failures: 1 });
    // ...and the page is left alone until then
    await service.prices(id, {});
    expect(offersAsked()).toHaveLength(2);

    // Its own offers at the second request are kept
    const next = entry('Sauvage Again');
    pages['Dior/Sauvage Again'] = [foreign(), offered('Sauvage Again')];
    expect((await service.prices(next, {})).prices.estimate).toMatchObject({ ml: 100, price: 127.75 });
    expect(offersAsked()).toHaveLength(4);
  });

  it('checks a list photo even with zero or two readable shop addresses', async () => {
    const pictured = (html: string, slug: string, rated = false) => html.replace('</body>', `
      <img class="p-main-img" src="https://media.parfumo.com/perfumes/ab/abcdef-${slug}_1200.jpg">
      ${rated ? '<div itemtype="https://schema.org/AggregateRating"><span itemprop="ratingValue">8</span><span itemprop="ratingCount">100</span></div>' : ''}</body>`);
    for (const links of [0, 2]) {
      const name = `Sparse ${links}`;
      const id = entry(name);
      let html = offersPage(...Array.from({ length: Math.max(1, links) }, (_, i) => offer(`shop${i}.com`, '99.00', '100 ml', 'dior-sparse')));
      if (!links) html = html.replace(/href="[^"]*"/g, 'href="https://affiliate.example/123"');
      const foreign = pictured(html, 'bleu-de-chanel');
      pages[`Dior/${name}`] = [foreign, foreign];
      expect(await service.prices(id, {})).toMatchObject({ complete: false, prices: { estimate: null, sizes: [], offers: [] } });
      expect(priceBook.held(id, 'us')).toMatchObject({ offers: null, failures: 1 });
    }
    expect(offersAsked()).toHaveLength(4);

    const recovered = entry('Sparse Recovered');
    const own = pictured(offersPage(offer('a.com', '99.00', '100 ml', '123')), 'sparse-recovered-dior');
    pages['Dior/Sparse Recovered'] = [own.replace('abcdef-sparse-recovered-dior', 'abcdef-bleu-de-chanel'), own];
    expect((await service.prices(recovered, {})).prices.estimate).toMatchObject({ price: 99, shops: 1 });
    expect(offersAsked()).toHaveLength(6);

    for (const rated of [false, true]) {
      const name = `Partial ${rated}`;
      const id = entry(name);
      const partial = pictured(offersPage(offer('a.com', '90.00', '100 ml', '123')), 'other-dior', rated);
      pages[`Dior/${name}`] = [partial, partial];
      expect((await service.prices(id, {})).prices.estimate?.price ?? null).toBe(rated ? 90 : null);
    }
  });

  it('is not asked for again and again when the page is not an offers page', async () => {
    const id = entry('Changed');
    pages['Dior/Changed'] = '<html><body>Something else</body></html>';
    expect(await service.prices(id, {})).toMatchObject({ complete: false, prices: { estimate: null } });
    await service.prices(id, {});
    expect(offersAsked()).toHaveLength(1);
    // Six hours on it is tried again
    mem.prepare('UPDATE market_offers SET tried_at = ? WHERE id = ?').run(now() - 7 * 3600, id);
    pages['Dior/Changed'] = offered('Changed');
    expect(await service.prices(id, {})).toMatchObject({ complete: true, prices: { estimate: { price: 127.75 } } });
  });

  it('is "no price" for good once the page has failed three times running, and still tried again', async () => {
    const id = entry('Broken');
    pages['Dior/Broken'] = '<html><body>Something else</body></html>';
    const later = () => mem.prepare('UPDATE market_offers SET tried_at = ? WHERE id = ?').run(now() - 7 * 3600, id);
    expect(await service.prices(id, {})).toMatchObject({ complete: false });
    later();
    expect(await service.prices(id, {})).toMatchObject({ complete: false });
    later();
    expect(await service.prices(id, {})).toMatchObject({ complete: true, prices: { estimate: null } });
    expect(offersAsked()).toHaveLength(3);
    // On a shelf it is "no price" then, not "still to be read" for ever
    expect((await service.pricesOf([{ id }]))[0].pending).toBeUndefined();
    later();
    pages['Dior/Broken'] = offered('Broken');
    expect(await service.prices(id, {})).toMatchObject({ complete: true, prices: { estimate: { price: 127.75 } } });
  });

  it('is answered at once from offers a week old, which are read again behind the answer', async () => {
    const id = entry('Aged');
    pages['Dior/Aged'] = offered('Aged');
    await service.prices(id, {});
    mem.prepare('UPDATE market_offers SET fetched_at = ? WHERE id = ?').run(now() - 8 * 86400, id);
    pages['Dior/Aged'] = offersPage(offer('sephora.com', '150.00', '100 ml', 'dior-aged-edt'));
    expect((await service.prices(id, {})).prices.estimate).toMatchObject({ price: 127.75 });
    await until(() => priceBook.held(id, 'us')?.due === false);
    expect(offersAsked()).toHaveLength(2);
    expect(await service.prices(id, {})).toMatchObject({ complete: true, prices: { estimate: { price: 150, shops: 1 } } });
    expect(offersAsked()).toHaveLength(2);
  });

  it('is answered for a whole shelf from what is stored, the rest being read in the background', async () => {
    const known = entry('Shelf Known'), fresh = entry('Shelf New');
    pages['Dior/Shelf Known'] = offered('Shelf Known');
    pages['Dior/Shelf New'] = offersPage(offer('sephora.com', '200.00', '50 ml', 'dior-shelf-new'));
    await service.prices(known, {});
    const shelf = await service.pricesOf([{ id: known, ml: 30 }, { id: 99999999 }, { id: fresh }]);
    // In the order given, the unknown id left out; nothing was waited for
    expect(shelf).toMatchObject([{ id: known, estimate: { ml: 30, price: 75 } }, { id: fresh, estimate: null, pending: true }]);
    expect(shelf[0].pending).toBeUndefined();
    await until(() => !!priceBook.held(fresh, 'us')?.offers);
    expect(await service.pricesOf([{ id: fresh }])).toEqual([expect.objectContaining({ id: fresh, estimate: expect.objectContaining({ ml: 50, price: 200 }) })]);
    expect(offersAsked()).toHaveLength(2);
  });

  it('is given in another currency at the day\'s exchange rate, read when it never was', async () => {
    const id = entry('Converted');
    pages['Dior/Converted'] = offered('Converted');
    const { prices } = await service.prices(id, { currency: 'EUR' });
    expect(prices).toMatchObject({ currency: 'EUR', rateDay: '2026-12-01', estimate: { ml: 100, price: 110.13 } });
    expect(asked.filter((url) => url.includes('ecb.europa.eu'))).toHaveLength(1);
    expect((await service.prices(id, { currency: 'RON' })).prices.estimate?.price).toBe(560.56);
    expect((await service.prices(id, { currency: 'USD' })).prices).toMatchObject({ currency: 'USD', estimate: { price: 127.75 } });
    expect(asked.filter((url) => url.includes('ecb.europa.eu'))).toHaveLength(1);
    // A currency the rates do not list is refused, not answered with nothing
    await expect(service.prices(id, { currency: 'XXX' })).rejects.toMatchObject({ statusCode: 400, message: expect.stringContaining('RON') });
  });

  it('refuses a currency that does not exist also when it is the first currency ever asked for', async () => {
    const id = entry('Unlisted Currency');
    pages['Dior/Unlisted Currency'] = offered('Unlisted Currency');
    await expect(service.prices(id, { currency: 'XXX' })).rejects.toMatchObject({ statusCode: 400 });
    // ...before the perfume's offers were asked for
    expect(offersAsked()).toHaveLength(0);
  });

  it('cannot be converted while the exchange rates cannot be read, and says so', async () => {
    const id = entry('Unconverted');
    pages['Dior/Unconverted'] = offered('Unconverted');
    ratesStatus = 500;
    await expect(service.prices(id, { currency: 'EUR' })).rejects.toMatchObject({ statusCode: 503 });
    // In the shops' own currency it is answered all the same
    expect((await service.prices(id, {})).prices).toMatchObject({ currency: 'USD', estimate: { price: 127.75 } });
    expect((await service.prices(id, { currency: 'USD' })).prices.estimate).toMatchObject({ price: 127.75 });
  });

  it('is not found for a perfume the catalog does not hold', async () => {
    await expect(service.prices(99999999, {})).rejects.toMatchObject({ statusCode: 404 });
  });

  it('is left unread while perfume pages rest after the source answered with another perfume\'s page', async () => {
    const marked = catalog.upsertItem({
      path: 'Dior/Resting', mediaKey: 'cc33d1', image: 'perfumes/cc/cc33d1_resting-dior_1200.jpg', name: 'Resting', brand: 'Dior', variant: null, year: 2015, gender: 'male', rating: 8, votes: 100,
    });
    const id = entry('Rested');
    pages['Dior/Rested'] = offered('Rested');
    const plain = transport.get;
    const secondDetail = jest.spyOn(secondSource, 'detailFor').mockResolvedValue(null);
    transport.get = async (url: string) => (url.endsWith('/Dior/Resting')
      ? { status: 200, body: '<html><h1 class="p_name_h1" itemprop="name">Resting</h1><img class="p-main-img" itemprop="image" src="https://media.parfumo.com/perfumes/0d/0d9e6c-ippi-patchouli-carrement-belle_1200.jpg"></html>', redirect: '' }
      : plain(url));
    try {
      await expect(service.detail(marked, 'https://h')).rejects.toMatchObject({ statusCode: 503 });
      expect(await service.prices(id, {})).toMatchObject({ complete: false, prices: { estimate: null } });
      expect(offersAsked()).toHaveLength(0);
      expect(priceBook.held(id, 'us')).toBeNull();
    } finally {
      secondDetail.mockRestore();
      service.forgetFakePages();
    }
  });
});

describe('images made to order', () => {

  it('are cut from the stored cut-out by its recorded box, and listed with every perfume', async () => {
    const id = catalog.upsertItem({ path: 'Creed/made-to-order', mediaKey: 'bb22c1', image: 'perfumes/bb/bb22c1_made-to-order-creed_1200.jpg', name: 'Made To Order', brand: 'Creed', variant: null, year: 2020, gender: null, rating: 8, votes: 10 });
    const rgba = Buffer.alloc(400 * 400 * 4);
    for (let y = 40; y < 360; y++) for (let x = 100; x < 200; x++) rgba.set([200, 30, 30, 255], (y * 400 + x) * 4);
    const webp = await sharp(rgba, { raw: { width: 400, height: 400, channels: 4 } }).webp({ lossless: true }).toBuffer();
    for (const width of [240, 720, 1440]) catalog.setImage(id, width, 'image/webp', webp);
    catalog.setImageMeta(id, { x: 0.25, y: 0.1, w: 0.25, h: 0.8 }, 'bria+glass3', 'first', 0.313);

    const variant = { width: 240, trim: true, pad: 0, bg: null, format: 'webp' as const };
    const first = await service.imageVariant(id, variant);
    expect(first).toMatchObject({ type: 'image/webp', final: true });
    expect(await sharp(first!.body).metadata()).toMatchObject({ width: 75, height: 240 });
    // made once: kept in memory, and two requests at the same moment share the work
    expect(service.imageVariantReady(id, variant)).toBe(true);
    expect((await service.imageVariant(id, variant))?.body).toBe(first!.body);
    const other = { ...variant, width: 96 };
    expect(service.imageVariantReady(id, other)).toBe(false);
    const [a, b] = await Promise.all([service.imageVariant(id, other), service.imageVariant(id, other)]);
    expect(a!.body).toBe(b!.body);
    expect(await service.imageVariant(999999, variant)).toBeNull();

    const item = toItem(catalog.getById(id)!, 'https://h');
    expect(item).toMatchObject({ imageStatus: 'ready', imageAspect: 0.313 });
    expect(item.imageTrimmed).toMatch(/^https:\/\/h\/images\/\d+\.webp\?fit=trim&v=\d+&t=\d+$/);
    expect(item.image).not.toContain('fit=trim');
  });

  it('record the trimmed proportions of cut-outs rendered before they were', async () => {
    const id = catalog.upsertItem({ path: 'Creed/no-aspect', mediaKey: 'bb22c2', image: 'perfumes/bb/bb22c2_no-aspect-creed_1200.jpg', name: 'No Aspect', brand: 'Creed', variant: null, year: 2020, gender: null, rating: 8, votes: 10 });
    const webp = await sharp({ create: { width: 300, height: 400, channels: 4, background: { r: 0, g: 0, b: 0, alpha: 1 } } }).webp().toBuffer();
    catalog.setImage(id, 240, 'image/webp', webp);
    catalog.setImageMeta(id, { x: 0.25, y: 0, w: 0.5, h: 1 }, 'bria+glass3', 'first');
    expect(catalog.getImageMeta(id)?.aspect).toBeNull();
    await service.backfillImageAspect();
    // half of 300 wide, all of 400 tall
    expect(catalog.getImageMeta(id)?.aspect).toBe(0.375);
  });
});
