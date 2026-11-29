import Database from 'better-sqlite3';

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
import { cleanName, opaqueBounds, toItem, IMAGE_VERSION, match as matchLabel, autocomplete as suggest } from '../../src/catalog/service';
import * as secondSource from '../../src/catalog/second';
import { transport as requests, PageRequest } from '../../src/catalog/upstream';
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
  const { transport } = require('../../src/catalog/upstream');
  const { match, autocomplete } = require('../../src/catalog/service');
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
    expect(calls).toHaveLength(1);
    expect(Date.now() - started).toBeLessThan(1000);
  });
});

describe('perfumes the first source\'s search does not show', () => {
  const transport = requests;
  const match = matchLabel, autocomplete = suggest;
  const original = transport.get;
  const key = Buffer.from(`${'k'.repeat(64)}validUntil=${Math.floor(Date.now() / 1000) + 20 * 86400}`).toString('base64');
  const searchPage = `<script>let toAbby = "${key}"; window.fragranticaRuntime = {"algoliaAppId":"FGVI612DFZ"};</script>`;
  const card = (path: string, name: string, brand: string, media: string) => `<div class="pgrid"><div class="col">
    <div class="image"><a href="https://www.parfumo.com/Perfumes/${path}"><img src="https://media.parfumo.com/perfumes/${media.slice(0, 2)}/${media}_x_1200.jpg" alt=""></a></div>
    <div class="name"><a href="https://www.parfumo.com/Perfumes/${path}">${name}</a>
      <span class="brand"> - <a href="https://www.parfumo.com/Perfumes/${path.split('/')[0]}">${brand}</a> <span class="release_year"><a>(2022)</a></span></span></div>
    <div class="av av_scent"> 7.8<span class="tv"><i class="fa fa-user"></i> 48</span></div></div></div>`;
  /** What the first source's search shows for a phrase, and what the name search answers for a text */
  let listings: Record<string, string>;
  let hits: Record<string, Array<{ naslov: string; dizajner: string }>>;
  let asked: { first: string[]; search: string[] };

  beforeAll(() => {
    transport.noGap = true;
    // No background work after a match: these tests count requests
    jest.spyOn(catalog, 'getSimilar').mockReturnValue([]);
    jest.spyOn(secondSource, 'detailFor').mockResolvedValue(null);
  });
  beforeEach(() => {
    asked = { first: [], search: [] };
    listings = {};
    hits = {};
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
      if (phrase === null) return { status: 404, body: '', redirect: '' };
      asked.first.push(phrase);
      return { status: 200, body: listings[phrase] ?? '<html></html>', redirect: '' };
    };
  });
  afterAll(() => {
    transport.get = original;
    transport.noGap = false;
    delete process.env.SECOND_SOURCE;
    jest.restoreAllMocks();
  });

  it('finds the perfume behind a misread house: by name at the second source, then from the first', async () => {
    listings['al ambra loren'] = card('al-ambra/loren', 'Loren', 'Al Ambra', 'aa1111');
    hits['al anbar loren'] = [{ naslov: 'Loren', dizajner: 'Al Ambra' }, { naslov: 'Lorena', dizajner: 'Amzan' }];
    const ranked = await match('Al Anbar Loren', 5);
    expect(ranked[0].row).toMatchObject({ brand: 'Al Ambra', name: 'Loren' });
    expect(ranked[0].score).toBeGreaterThan(0.9);
    // The text as read, then only the answer that fits it; "Lorena" by another house is not chased
    expect(asked).toEqual({ first: ['al anbar loren', 'al ambra loren'], search: ['al anbar loren'] });
    // Scanned again: everything comes from the catalog
    await match('Al Anbar Loren', 5);
    expect(asked.first).toHaveLength(2);
    expect(asked.search).toHaveLength(1);
  });

  it('looks up every perfume of that name when the label shows no house', async () => {
    listings['hamidi zafira'] = card('hamidi/zafira', 'Zafira', 'Hamidi', 'bb2222');
    listings['other house zafira'] = card('other-house/zafira', 'Zafira', 'Other House', 'cc3333');
    hits.zafira = [{ naslov: 'Zafira', dizajner: 'Hamidi' }, { naslov: 'Zafira', dizajner: 'Other House' }, { naslov: 'Zafirah Gold', dizajner: 'Third' }];
    const ranked = await match('Zafira', 5);
    expect(ranked.map((r) => r.row.brand).sort()).toEqual(['Hamidi', 'Other House']);
    // A name alone is a match, never one to accept without a look
    expect(ranked[0].score).toBeGreaterThan(0.55);
    expect(ranked[0].score).toBeLessThan(0.85);
    expect(asked.first).toEqual(['zafira', 'hamidi zafira', 'other house zafira']);
  });

  it('asks for a house by its distinctive words, as the sources may write it differently', async () => {
    listings['quarzo nerium'] = card('quarzo/nerium', 'Nerium', 'Quarzo', 'dd4444');
    hits['quarzo perfumes nerium'] = [{ naslov: 'Nerium', dizajner: 'Quarzo Perfumes' }];
    listings['quarzo perfumes nerium'] = '<html></html>';
    const ranked = await match('Quarzo Perfumes Nerium', 5);
    expect(ranked[0].row).toMatchObject({ brand: 'Quarzo', name: 'Nerium' });
    expect(asked.first).toEqual(['quarzo perfumes nerium', 'quarzo nerium']);
  });

  it('asks for a name of several words alone when the house is written differently', async () => {
    listings['nuit de velours'] = card('rabanne/nuit-de-velours', 'Nuit de Velours', 'Rabanne', 'ab7777');
    hits['paco rabanne nuit de velours'] = [{ naslov: 'Nuit de Velours', dizajner: 'Paco Rabanne' }];
    const ranked = await match('Paco Rabanne Nuit de Velours', 5);
    expect(ranked[0].row).toMatchObject({ brand: 'Rabanne', name: 'Nuit de Velours' });
    expect(asked.first).toEqual(['paco rabanne nuit de velours', 'nuit de velours']);
  });

  it('does not ask the name search for what the catalog already holds', async () => {
    catalog.upsertItem({ path: 'maison-y/held', mediaKey: null, image: null, name: 'Heldwood', brand: 'Maison Y', variant: null, year: null, gender: null, rating: null, votes: 10 });
    await match('Maison Y Heldwood', 5);
    expect(asked).toEqual({ first: [], search: [] });
  });

  it('asks the first source for a name without its concentration', async () => {
    listings['dior sauvage'] = card('Dior/sauvage-test', 'Sauvage', 'Dior', 'ac8888');
    hits['doir sauvage'] = [{ naslov: 'Sauvage Eau de Parfum', dizajner: 'Dior' }];
    const ranked = await match('DOIR SAUVAGE eau de parfum 100ml', 5);
    expect(asked.first.slice(0, 2)).toEqual(['doir sauvage', 'dior sauvage']);
    expect(asked.first).not.toContain('dior sauvage eau de parfum');
    expect(ranked[0].row).toMatchObject({ brand: 'Dior', name: 'Sauvage' });
  });

  it('spends no turn on a phrase asked a moment ago', async () => {
    // The name search names exactly what the label said: the phrase is not asked twice,
    // and the label's parts still get their turns
    hits['maison q nightfall'] = [{ naslov: 'Nightfall', dizajner: 'Maison Q' }];
    await match('Maison Q Nightfall', 5);
    expect(asked.first).toEqual(['maison q nightfall', 'maison q', 'nightfall']);
  });

  it('keeps working on the first source alone when the name search is switched off', async () => {
    process.env.SECOND_SOURCE = 'false';
    listings['velours noir'] = card('maison-x/velours-noir', 'Velours Noir', 'Maison X', 'ee5555');
    const ranked = await match('Velours Noir', 5).finally(() => { delete process.env.SECOND_SOURCE; });
    expect(ranked[0].row.name).toBe('Velours Noir');
    expect(asked.search).toEqual([]);
  });

  it('while typing, leaves the name search alone when a suggestion already has the typed name', async () => {
    catalog.upsertItem({ path: 'maison-z/typed-amberline', mediaKey: null, image: null, name: 'Amberline', brand: 'Maison Z', variant: null, year: null, gender: null, rating: null, votes: 10 });
    expect((await autocomplete('amberline', 8)).map((r) => r.row.name)).toEqual(['Amberline']);
    await new Promise((resolve) => setTimeout(resolve, 20));
    expect(asked).toEqual({ first: ['amberline'], search: [] });
  });

  it('while typing, asks by name in the background when only houses match the typed text', async () => {
    // "solen" shows perfumes of the house Solenne, none named like it
    for (const [i, name] of ['Rive', 'Brise', 'Dune'].entries()) {
      catalog.upsertItem({ path: `solenne/${name}`, mediaKey: null, image: null, name, brand: 'Solenne', variant: null, year: null, gender: null, rating: null, votes: 50 - i });
    }
    listings['other house solen'] = card('other-house/solen', 'Solen', 'Other House', 'ad9999');
    hits.solen = [{ naslov: 'Solen', dizajner: 'Other House' }];
    const first = await autocomplete('solen', 8);
    expect(first.map((r) => r.row.brand)).toEqual(['Solenne', 'Solenne', 'Solenne']);
    await new Promise((resolve) => setTimeout(resolve, 20));
    expect(asked).toEqual({ first: ['solen', 'other house solen'], search: ['solen'] });
    // The next keystroke shows it, first
    expect((await autocomplete('solen', 8))[0].row).toMatchObject({ brand: 'Other House', name: 'Solen' });
  });

  it('while typing, waits for the name search only when there is nothing to show', async () => {
    listings['lune astrale zephyrine'] = card('lune-astrale/zephyrine', 'Zephyrine', 'Lune Astrale', 'ff6666');
    hits.zephyrine = [{ naslov: 'Zephyrine', dizajner: 'Lune Astrale' }];
    const ranked = await autocomplete('zephyrine', 8);
    expect(ranked.map((r) => r.row.name)).toEqual(['Zephyrine']);
    expect(asked).toEqual({ first: ['zephyrine', 'lune astrale zephyrine'], search: ['zephyrine'] });
  });
});

describe('photos that do not download', () => {
  const sharp = require('sharp');
  const service = require('../../src/catalog/service');
  const second = require('../../src/catalog/second');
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
    expect(second.linked(id)).toMatchObject({ sid: 77, photo: null });
    // A cut-out made from the first photo is then current, not "outdated"
    mem.prepare("INSERT INTO image_cache_v4 (id, width, type, data) VALUES (?, 240, 'image/webp', x'00')").run(id);
    mem.prepare("INSERT INTO image_meta (id, bounds, model, source) VALUES (?, NULL, 'bria+glass2', 'first')").run(id);
    expect(service.imageStored(id, 'small')).toBe(true);
  }, 20000);

  it('count as work for the limiter when the asked size is not stored, even if another size is', () => {
    const id = catalog.upsertItem({ path: 'Le_Labo/sizes', mediaKey: 'abab12', image: 'perfumes/ab/abab12_sizes-le-labo_1200.jpg', name: 'Sizes', brand: 'Le Labo', variant: null, year: 2019, gender: null, rating: 8, votes: 10 });
    expect(service.imageStored(id, 'small')).toBe(false);
    mem.prepare("INSERT INTO image_cache_v4 (id, width, type, data) VALUES (?, 240, 'image/webp', x'00')").run(id);
    mem.prepare("INSERT INTO image_meta (id, bounds, model, source) VALUES (?, NULL, 'bria+glass2', 'first')").run(id);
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
});

describe('cut-outs made before the glass repair restored missing pieces', () => {
  const sharp = require('sharp');
  const service = require('../../src/catalog/service');
  const realFetch = global.fetch;
  let requested: string[];
  afterEach(() => { global.fetch = realFetch; worker.down = false; });
  beforeEach(() => {
    requested = [];
    mem.prepare('DELETE FROM image_jobs').run();
    // Each case starts with no cut-out waiting for its check
    mem.prepare("UPDATE image_meta SET model = 'bria+glass2' WHERE model = 'bria+glass'").run();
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
    catalog.setImageMeta(id, null, 'bria+glass', source);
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
    expect(model(whole)).toBe('bria+glass2');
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
    expect([model(first), model(second)]).toEqual(['bria+glass2', 'bria+glass2']);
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
    expect(model(id)).toBe('bria+glass');
    expect(catalog.imageJobQueued(id)).toBe(false);
    expect(service.imageStored(id, 'large')).toBe(true);
  }, 30000);

  it('are left as they are while the worker gives no answer: nothing is marked unchanged unseen', async () => {
    const jpeg = await photo();
    serve(jpeg);
    worker.down = true;
    const id = await store('noworker', jpeg, true);
    await service.recheckGlass(0);
    expect(model(id)).toBe('bria+glass');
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
    expect(model(recoloured)).toBe('bria+glass');
    expect(catalog.imageJobQueued(recoloured)).toBe(false);
    // ...or one of another shape
    const reshaped = await store('reshaped', jpeg, false);
    serve(await photo(SIZE * 2));
    await service.recheckGlass(0);
    expect(model(reshaped)).toBe('bria+glass');
    expect(catalog.imageJobQueued(reshaped)).toBe(false);
  }, 30000);
});

describe('a perfume without a photo of its own', () => {
  const { transport } = require('../../src/catalog/upstream');
  const service = require('../../src/catalog/service');
  const second = require('../../src/catalog/second');
  const realGet = transport.get, realDetailFor = second.detailFor;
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
    asked = []; saved.length = 0; service.forgetFakePages(); second.detailFor = async () => null;
    // The request budget is shared: no test here depends on what the tests before it used up
    for (const table of ['upstream_requests', 'upstream_state']) mem.prepare(`DELETE FROM ${table}`).run();
    transport.get = async (url: string) => { asked.push(url); return { status: 200, body: page(url.split('/').pop()!, url.endsWith('Rated') ? rated : ''), redirect: '' }; };
  });
  afterEach(() => { transport.get = realGet; second.detailFor = realDetailFor; service.forgetFakePages(); });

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

  it('never gets the photo of another perfume of the house from further down its page', async () => {
    const id = entry('Rated');
    await service.detail(id, 'https://h');
    expect(saved[0]).toMatchObject({ name: 'Rated', rating: 7.4, imageUrl: undefined });
    expect(catalog.getById(id)).toMatchObject({ image: null, media_key: null });
  });
});

describe('a page that is another perfume\'s under this perfume\'s name', () => {
  const { transport } = require('../../src/catalog/upstream');
  const service = require('../../src/catalog/service');
  const second = require('../../src/catalog/second');
  const realGet = transport.get, realDetailFor = second.detailFor;
  let asked: string[];
  const page = (photo: string) => `<html><head><title>Aventus by Creed</title></head><body><div itemscope itemtype="https://schema.org/Product">
    <h1 class="p_name_h1" itemprop="name">Aventus <span itemprop="brand"><span itemprop="name">Creed</span></span></h1>
    <a class="p_img"><img class="p-main-img" itemprop="image" src="https://media.parfumo.com/perfumes/${photo}?width=720&aspect_ratio=1:1"></a>
    </div></body></html>`;
  const answer = (html: string) => { transport.get = async (url: string) => { asked.push(url); return { status: 200, body: html, redirect: '' }; }; };
  beforeEach(() => {
    asked = []; saved.length = 0; service.forgetFakePages(); second.detailFor = async () => null;
    for (const table of ['upstream_requests', 'upstream_state']) mem.prepare(`DELETE FROM ${table}`).run();
  });
  afterEach(() => { transport.get = realGet; second.detailFor = realDetailFor; service.forgetFakePages(); });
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
    second.detailFor = async () => ({ notes: { top: ['Pineapple'], heart: ['Birch'], base: ['Musk'] }, accords: [{ name: 'Fruity', strength: 100 }], perfumers: ['Erwin Creed'], gender: 'male' });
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

describe('images made to order', () => {
  const sharp = require('sharp');
  const service = require('../../src/catalog/service');

  it('are cut from the stored cut-out by its recorded box, and listed with every perfume', async () => {
    const id = catalog.upsertItem({ path: 'Creed/made-to-order', mediaKey: 'bb22c1', image: 'perfumes/bb/bb22c1_made-to-order-creed_1200.jpg', name: 'Made To Order', brand: 'Creed', variant: null, year: 2020, gender: null, rating: 8, votes: 10 });
    const rgba = Buffer.alloc(400 * 400 * 4);
    for (let y = 40; y < 360; y++) for (let x = 100; x < 200; x++) rgba.set([200, 30, 30, 255], (y * 400 + x) * 4);
    const webp = await sharp(rgba, { raw: { width: 400, height: 400, channels: 4 } }).webp({ lossless: true }).toBuffer();
    for (const width of [240, 720, 1440]) catalog.setImage(id, width, 'image/webp', webp);
    catalog.setImageMeta(id, { x: 0.25, y: 0.1, w: 0.25, h: 0.8 }, 'bria+glass2', 'first', 0.313);

    const variant = { width: 240, trim: true, pad: 0, bg: null, format: 'webp' as const };
    const first = await service.imageVariant(id, variant);
    expect(first).toMatchObject({ type: 'image/webp', final: true });
    expect(await sharp(first.body).metadata()).toMatchObject({ width: 75, height: 240 });
    // made once: kept in memory, and two requests at the same moment share the work
    expect(service.imageVariantReady(id, variant)).toBe(true);
    expect((await service.imageVariant(id, variant)).body).toBe(first.body);
    const other = { ...variant, width: 96 };
    expect(service.imageVariantReady(id, other)).toBe(false);
    const [a, b] = await Promise.all([service.imageVariant(id, other), service.imageVariant(id, other)]);
    expect(a.body).toBe(b.body);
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
    catalog.setImageMeta(id, { x: 0.25, y: 0, w: 0.5, h: 1 }, 'bria+glass2', 'first');
    expect(catalog.getImageMeta(id)?.aspect).toBeNull();
    await service.backfillImageAspect();
    // half of 300 wide, all of 400 tall
    expect(catalog.getImageMeta(id)?.aspect).toBe(0.375);
  });
});
