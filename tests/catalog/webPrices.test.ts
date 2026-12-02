/** Prices found on the web: what is kept of a search's answer, and when a search can be made at all. */
import Database from 'better-sqlite3';

process.env.AI_GATEWAY_API_KEY = 'test-key-that-is-long-enough-0123456789';

const mem = new Database(':memory:');
jest.mock('../../src/database/database', () => ({ __esModule: true, default: { getDb: () => mem } }));

import * as catalog from '../../src/catalog/catalog';
import * as web from '../../src/catalog/webPrices';
import { SourceBusyError } from '../../src/catalog/upstream';
import logger from '../../src/utils/logger';

const EUR = ['€', 'eur', 'euro'];
const USD = ['$', 'usd'];
const sold = { house: 'Maison Alhambra', name: 'Gray Ash', version: null };
const page = 'https://shop.example/maison-alhambra-gray-ash';
const found = (over: Partial<web.Found> = {}): web.Found => ({
  url: page, title: 'Maison Alhambra Gray Ash Eau de Parfum 100 ml', ml: 100, price: 20.29, currency: 'EUR', kind: 'shop', stock: 'in', ...over,
});
/** An answer whose pages say what the offers say, unless given otherwise */
const answer = (offers: web.Found[], pages: Record<string, string> = { [page]: 'Maison Alhambra Gray Ash Eau de Parfum 100 ml 20,29 € inkl. MwSt. Auf Lager' }): web.WebAnswer => ({ offers, pages: new Map(Object.entries(pages)) });
const yes = () => true;

beforeAll(() => catalog.initCatalog());
beforeEach(() => {
  for (const table of ['upstream_requests', 'upstream_state']) mem.prepare(`DELETE FROM ${table}`).run();
});

describe('a price on a page', () => {
  it('is the figure by itself with the currency beside it, however the shop writes it', () => {
    for (const text of ['94,00 €', '€94', 'EUR 94.-', '94€', 'Preis: 94,00 Euro', '94,00\n €', 'nur 94 EUR inkl. MwSt']) expect(web.priceIn(text, 94, EUR)).toBe(true);
    for (const text of ['29,95 €', '29.95 EUR', '€ 29.95']) expect(web.priceIn(text, 29.95, EUR)).toBe(true);
    for (const text of ['1.299,00 €', '1 299 €', '€ 1,299.00', '1299 €']) expect(web.priceIn(text, 1299, EUR)).toBe(true);
    for (const text of ['$135.00', '135.00 USD', 'US$ 135', '$135']) expect(web.priceIn(text, 135, USD)).toBe(true);
    expect(web.priceIn('66,50 €', 66.5, EUR)).toBe(true);
    expect(web.priceIn('0,99 €', 0.99, EUR)).toBe(true);
  });

  it('is not a size, a part of another figure, another amount, or a figure without the currency', () => {
    for (const text of ['94 ml', '1994 €', '94,95 €', '194,00 €', '€ 940', '94,5 €']) expect(web.priceIn(text, 94, EUR)).toBe(false);
    for (const text of ['29,95', 'Preis 29,95 inkl. MwSt', '129,95 €', '29,9 €', '$29.95']) expect(web.priceIn(text, 29.95, EUR)).toBe(false);
    expect(web.priceIn('299,00 €', 1299, EUR)).toBe(false);
    for (const text of ['$135.50', '$1350', '135 €']) expect(web.priceIn(text, 135, USD)).toBe(false);
    // The size's number is not the price, though the currency follows a little later
    expect(web.priceIn('100 ml 94 €', 100, EUR)).toBe(false);
  });
});

describe('a size on a page', () => {
  it('is read as a shop prints it, in millilitres or ounces', () => {
    expect(web.sizeIn('Eau de Parfum 100 ml', 100)).toBe(true);
    expect(web.sizeIn('3.4 oz spray', 100)).toBe(true);
    expect(web.sizeIn('EDP 30 ML (1,01 FL. OZ.)', 30)).toBe(true);
    expect(web.sizeIn('74 ml', 75)).toBe(true);
    expect(web.sizeIn('7,5 ml', 7.5)).toBe(true);
    expect(web.sizeIn('1100 ml', 100)).toBe(false);
    expect(web.sizeIn('Inhalt: 100', 100)).toBe(false);
    expect(web.sizeIn('50 ml', 100)).toBe(false);
  });
});

describe('the house\'s own shop', () => {
  it('is told by an address that starts with the house\'s name', () => {
    for (const [shop, house] of [['zara.com', 'Zara'], ['lush.com', 'Lush'], ['diptyqueparis.com', 'Diptyque'], ['parfums-de-marly.com', 'Parfums de Marly'], ['shop.xerjoff.com', 'Xerjoff'], ['essentialparfums.com', 'Essential Parfums']]) {
      expect(web.ownShop(shop, house)).toBe(true);
    }
    // A shop that merely holds the letters, or that sells the house, is not the house's
    for (const [shop, house] of [['plush-toys.com', 'Lush'], ['notino.de', 'Dior'], ['eu.fragrance.com', 'Fragrance Du Bois'], ['franciskurkdjian.com', 'Maison Francis Kurkdjian'], ['mfk.com', 'MFK'], ['com.zara', 'Zara']]) {
      expect(web.ownShop(shop, house)).toBe(false);
    }
  });
});

describe('what is kept of a search\'s answer', () => {
  it('is an offer of a shop, in the market\'s currency, whose price and size stand on its page', () => {
    expect(web.verified(answer([found()]), sold, 'eu', yes)).toEqual([
      { shop: 'shop.example', ml: 100, price: 20.29, currency: 'EUR', link: page, title: 'Maison Alhambra Gray Ash Eau de Parfum 100 ml' },
    ]);
    // The house's own shop counts as one; "www." is no part of a shop's name
    const www = 'https://www.shop.example/maison-alhambra-gray-ash';
    expect(web.verified(answer([found({ kind: 'brand', url: `${www}/` })], { [www]: '100 ml 20,29 €' }), sold, 'eu', yes)).toMatchObject([{ shop: 'shop.example' }]);
  });

  it('is never a resale listing, nor a bottle the page says is out of stock; one it says nothing about is kept', () => {
    expect(web.verified(answer([found({ kind: 'resale' })]), sold, 'eu', yes)).toEqual([]);
    expect(web.verified(answer([found({ stock: 'out' })]), sold, 'eu', yes)).toEqual([]);
    expect(web.verified(answer([found({ stock: 'unknown' })]), sold, 'eu', yes)).toHaveLength(1);
  });

  it('is not an offer in another currency than the market\'s', () => {
    expect(web.verified(answer([found({ currency: 'PLN' })]), sold, 'eu', yes)).toEqual([]);
    expect(web.verified(answer([found({ currency: 'eur ' })]), sold, 'eu', yes)).toHaveLength(1);
    // The same offer asked for the US market: euros are not that market's
    expect(web.verified(answer([found()]), sold, 'us', yes)).toEqual([]);
    expect(web.verified(answer([found({ currency: 'USD', price: 24.5 })], { [page]: 'Gray Ash 3.4 oz $24.50' }), sold, 'us', yes)).toMatchObject([{ ml: 100, price: 24.5, currency: 'USD' }]);
  });

  it('is not an offer whose price or size does not stand on the page it names', () => {
    // A price the model worked out, or took from another page
    expect(web.verified(answer([found({ price: 19.99 })]), sold, 'eu', yes)).toEqual([]);
    expect(web.verified(answer([found()], { 'https://other.example/x': '100 ml 20,29 €' }), sold, 'eu', yes)).toEqual([]);
    // The price stands there, for another size
    expect(web.verified(answer([found({ ml: 50 })]), sold, 'eu', yes)).toEqual([]);
    // No page text at all
    expect(web.verified(answer([found()], {}), sold, 'eu', yes)).toEqual([]);
  });

  it('is not an offer without a real address, a size or a price', () => {
    for (const over of [{ url: 'not an address' }, { url: 'ftp://shop.example/x' }, { url: 'https://localhost/x' }, { ml: 0 }, { ml: 5000 }, { price: 0 }, { price: -3 }, { price: 250000 }] as Array<Partial<web.Found>>) {
      const offer = found(over);
      expect(web.verified(answer([offer], { [offer.url]: 'Gray Ash 100 ml 20,29 € 0 ml 5000 ml 0 € 250000 €' }), sold, 'eu', yes)).toEqual([]);
    }
  });

  it('is only an offer whose page names the perfume: on the house\'s own shop the house goes without saying', () => {
    const asked: string[] = [];
    const names = (text: string) => { asked.push(text); return text.includes('Gray Ash'); };
    const other = 'https://shop.example/another';
    const own = 'https://maison-alhambra.example/gray-ash';
    const kept = web.verified(answer(
      [found(), found({ url: other, title: 'Jean Lowe Ombre 100 ml' }), found({ url: own, title: 'Gray Ash 100ml', kind: 'brand' })],
      { [page]: '100 ml 20,29 €', [other]: '100 ml 20,29 €', [own]: '100 ml 20,29 €' },
    ), sold, 'eu', names);
    expect(kept.map((offer) => offer.shop)).toEqual(['shop.example', 'maison-alhambra.example']);
    expect(asked).toEqual(['Maison Alhambra Gray Ash Eau de Parfum 100 ml', 'Jean Lowe Ombre 100 ml', 'Maison Alhambra Gray Ash 100ml']);
    // The title that is kept is the page's own, without the house put before it
    expect(kept[1].title).toBe('Gray Ash 100ml');
  });

  it('is the perfume\'s own bottle by the words of title and address: no tester, refill or set', () => {
    // The tester is told by its title (its address says nothing), the set by its address
    const tester = 'https://shop.example/p/48213';
    const set = 'https://shop.example/geschenkset-gray-ash';
    const kept = web.verified(answer(
      [found(), found({ url: tester, title: 'Maison Alhambra Gray Ash Eau de Parfum 100 ml Tester' }), found({ url: set, title: 'Maison Alhambra Gray Ash Eau de Parfum 100 ml' })],
      { [page]: '100 ml 20,29 €', [tester]: '100 ml 20,29 €', [set]: '100 ml 20,29 €' },
    ), sold, 'eu', yes);
    expect(kept.map((offer) => offer.link)).toEqual([page]);
  });

  it('takes a shop\'s size as a shop prints it, and a page\'s address without regard to a trailing slash or a fragment', () => {
    const kept = web.verified(answer([found({ ml: 74, url: `${page}/#reviews` })], { [page]: 'Gray Ash 74 ml 20,29 €' }), sold, 'eu', yes);
    expect(kept).toMatchObject([{ ml: 75, link: `${page}/#reviews` }]);
  });

  it('is at most forty offers, with long titles and addresses cut', () => {
    const many = Array.from({ length: 60 }, (_, i) => found({ url: `https://shop${i}.example/gray-ash`, title: `Maison Alhambra Gray Ash 100 ml ${'x'.repeat(400)}` }));
    const kept = web.verified(answer(many, Object.fromEntries(many.map((offer) => [offer.url, '100 ml 20,29 €']))), sold, 'eu', yes);
    expect(kept).toHaveLength(40);
    expect(kept[0].title!.length).toBe(200);
  });
});

describe('what the search is asked, and what is gathered of its results', () => {
  it('names the perfume with its house and version, the market\'s shops, and what is not wanted', () => {
    const asked = web.question({ house: 'Dior', name: 'Sauvage', version: 'Eau de Toilette' }, 'online shops in the European Union');
    expect(asked).toContain('Find what online shops in the European Union charge today for a new bottle of the perfume "Dior Sauvage Eau de Toilette"');
    expect(asked).toContain('never estimate, remember or compute one');
    expect(asked).toContain('as resale');
    expect(web.question(sold, 'online shops in the United States')).toContain('"Maison Alhambra Gray Ash", in each bottle size');
  });

  it('gathers every text of a result under the address of its page, however the tool nests it', () => {
    const pages = new Map<string, string>();
    web.collect({
      id: 'search-1',
      results: [
        { title: 'Gray Ash 100 ml', url: 'https://shop.example/gray-ash/', snippet: 'nur 20,29 €', more: { highlights: ['Auf Lager', 'Versand 3,95 €'] } },
        { title: 'Another', url: 'https://other.example/x#top', content: [{ text: '100 ml 16,83 €' }] },
        { title: 'No address', snippet: 'lost: belongs to no page' },
      ],
    }, null, pages);
    // A second result of the tool for the first page adds to it
    web.collect([{ url: 'https://shop.example/gray-ash', text: 'Grundpreis 202,90 € / 1 l' }], null, pages);
    expect([...pages.keys()]).toEqual(['https://shop.example/gray-ash', 'https://other.example/x']);
    const first = pages.get('https://shop.example/gray-ash')!;
    for (const part of ['Gray Ash 100 ml', 'nur 20,29 €', 'Auf Lager', 'Versand 3,95 €', 'Grundpreis 202,90 €']) expect(first).toContain(part);
    expect(pages.get('https://other.example/x')).toContain('100 ml 16,83 €');
    expect([...pages.values()].join(' ')).not.toContain('lost');
    // Nothing to gather is nothing
    web.collect(null, null, pages);
    web.collect(undefined, null, pages);
    web.collect(42, 'https://n.example', pages);
    expect(pages.size).toBe(2);
  });
});

describe('without a key for the gateway', () => {
  it('there is no search: none is made, whoever asks for one', async () => {
    const saved = process.env.AI_GATEWAY_API_KEY;
    delete process.env.AI_GATEWAY_API_KEY;
    try {
      let fresh!: typeof web;
      jest.isolateModules(() => { fresh = require('../../src/catalog/webPrices'); });
      const asked = jest.fn(async () => answer([]));
      fresh.finder.find = asked;
      expect(fresh.open()).toBe(false);
      const refusal = await fresh.find({ sold, market: 'eu' }).catch((err: Error) => err);
      expect((refusal as Error).name).toBe('SourceBusyError');
      expect(asked).not.toHaveBeenCalled();
      // Nothing was counted either
      expect(mem.prepare("SELECT COUNT(*) AS n FROM upstream_requests WHERE source = 'price-search'").get()).toEqual({ n: 0 });
    } finally {
      process.env.AI_GATEWAY_API_KEY = saved;
    }
    expect(web.open()).toBe(true);
  });
});

describe('a search', () => {
  const ask = { sold, market: 'eu' as const };
  let real: typeof web.finder.find;
  let warned: jest.SpyInstance;
  beforeEach(() => { real = web.finder.find; warned = jest.spyOn(logger, 'warn').mockImplementation(() => logger); });
  afterEach(() => { web.finder.find = real; warned.mockRestore(); });
  const requests = () => (mem.prepare("SELECT COUNT(*) AS n FROM upstream_requests WHERE source = 'price-search'").get() as { n: number }).n;

  it('is counted, and hands on what the finder found', async () => {
    const given = answer([found()]);
    web.finder.find = jest.fn(async () => given);
    expect(await web.find(ask)).toBe(given);
    expect(web.finder.find).toHaveBeenCalledWith(ask);
    expect(requests()).toBe(1);
    expect(web.waitFor()).toBe(0);
  });

  it('is not made beyond six in ten minutes: the seventh has to wait, and is told for how long', async () => {
    web.finder.find = jest.fn(async () => answer([]));
    for (let i = 0; i < 6; i++) await web.find(ask);
    await expect(web.find(ask)).rejects.toBeInstanceOf(SourceBusyError);
    expect(web.finder.find).toHaveBeenCalledTimes(6);
    expect(requests()).toBe(6);
    const wait = web.waitFor();
    expect(wait).toBeGreaterThan(9 * 60);
    expect(wait).toBeLessThanOrEqual(10 * 60);
  });

  it('is not made beyond twenty in an hour or sixty in a day either', async () => {
    web.finder.find = jest.fn(async () => answer([]));
    const at = () => Math.floor(Date.now() / 1000);
    const fill = mem.prepare('INSERT INTO upstream_requests (source, at) VALUES (?, ?)');
    // Nineteen in the last hour, none in the last ten minutes: one more can be made, and then none
    for (let i = 0; i < 19; i++) fill.run('price-search', at() - 1800);
    await web.find(ask);
    await expect(web.find(ask)).rejects.toBeInstanceOf(SourceBusyError);
    expect(web.waitFor()).toBeGreaterThan(29 * 60);
    expect(web.waitFor()).toBeLessThanOrEqual(30 * 60);
    // Fifty-nine in the last day, none in the last hour: one more, and then none until the oldest is a day old
    mem.prepare('DELETE FROM upstream_requests').run();
    for (let i = 0; i < 59; i++) fill.run('price-search', at() - 7200);
    await web.find(ask);
    await expect(web.find(ask)).rejects.toBeInstanceOf(SourceBusyError);
    expect(web.waitFor()).toBeGreaterThan(21 * 3600);
    expect(web.finder.find).toHaveBeenCalledTimes(2);
  });

  it('rests six hours at most, however often it is refused', async () => {
    web.finder.find = jest.fn(async () => { throw Object.assign(new Error('down'), { statusCode: 503 }); });
    for (let i = 0; i < 9; i++) {
      // Each time the rest is over and the budget free again
      mem.prepare("UPDATE upstream_state SET value = '0' WHERE key = 'price-search:paused_until'").run();
      mem.prepare('DELETE FROM upstream_requests').run();
      await expect(web.find(ask)).rejects.toBeInstanceOf(SourceBusyError);
    }
    expect(web.finder.find).toHaveBeenCalledTimes(9);
    expect(web.waitFor()).toBeGreaterThan(6 * 3600 - 5);
    expect(web.waitFor()).toBeLessThanOrEqual(6 * 3600);
  });

  it('that the gateway answers with a refusal rests every search: ten minutes, then twice as long, and from the start again after one that worked', async () => {
    const refused = Object.assign(new Error('Insufficient credit'), { name: 'GatewayError', statusCode: 402 });
    web.finder.find = jest.fn(async () => { throw refused; });
    await expect(web.find(ask)).rejects.toBeInstanceOf(SourceBusyError);
    expect(web.waitFor()).toBeGreaterThan(9 * 60);
    expect(web.waitFor()).toBeLessThanOrEqual(10 * 60);
    expect(warned.mock.calls[0][0]).toMatch(/price search cannot be asked \(GatewayError \(HTTP 402\): Insufficient credit\); none for 10 min/);
    // While it rests nothing is asked
    await expect(web.find(ask)).rejects.toBeInstanceOf(SourceBusyError);
    expect(web.finder.find).toHaveBeenCalledTimes(1);
    // The rest over, refused again: twenty minutes
    mem.prepare("UPDATE upstream_state SET value = '0' WHERE key = 'price-search:paused_until'").run();
    await expect(web.find(ask)).rejects.toBeInstanceOf(SourceBusyError);
    expect(web.waitFor()).toBeGreaterThan(19 * 60);
    expect(warned.mock.calls[1][0]).toMatch(/none for 20 min/);
    // One that works: the next refusal rests ten minutes again
    mem.prepare("UPDATE upstream_state SET value = '0' WHERE key = 'price-search:paused_until'").run();
    web.finder.find = jest.fn(async () => answer([]));
    await web.find(ask);
    web.finder.find = jest.fn(async () => { throw refused; });
    await expect(web.find(ask)).rejects.toBeInstanceOf(SourceBusyError);
    expect(web.waitFor()).toBeLessThanOrEqual(10 * 60);
  });

  it('that never reached the gateway rests every search too; one whose status is wrapped in what caused it as well', async () => {
    for (const err of [
      Object.assign(new TypeError('fetch failed'), { cause: Object.assign(new Error('getaddrinfo'), { code: 'ENOTFOUND' }) }),
      Object.assign(new Error('Cannot connect to API'), { cause: new TypeError('fetch failed') }),
      Object.assign(new Error('No object generated'), { cause: Object.assign(new Error('Too many requests'), { statusCode: 429 }) }),
    ]) {
      mem.prepare('DELETE FROM upstream_state').run();
      web.finder.find = jest.fn(async () => { throw err; });
      await expect(web.find(ask)).rejects.toBeInstanceOf(SourceBusyError);
      expect(web.waitFor()).toBeGreaterThan(9 * 60);
    }
  });

  it('that fails for a reason of its own (no list from the model, too slow) is that search\'s failure: nothing rests', async () => {
    for (const err of [Object.assign(new Error('No object generated: response did not match schema.'), { name: 'AI_NoObjectGeneratedError' }), Object.assign(new Error('The operation was aborted due to timeout'), { name: 'TimeoutError' })]) {
      web.finder.find = jest.fn(async () => { throw err; });
      await expect(web.find(ask)).rejects.toBe(err);
      expect(web.waitFor()).toBe(0);
    }
    expect(warned).not.toHaveBeenCalled();
    // Each was counted against the budget all the same: it was made
    expect(requests()).toBe(2);
  });

  it('puts into the log what went wrong without anything long enough to be a key', () => {
    const said = web.said(Object.assign(new Error('Invalid API key vck_0123456789abcdefghijklmnopqrstuvwxyz provided'), { name: 'GatewayAuthenticationError', statusCode: 401 }));
    expect(said).toBe('GatewayAuthenticationError (HTTP 401): Invalid API key […] provided');
    expect(web.said('plain words')).toBe('string: plain words');
    expect(web.said(new Error('x'.repeat(20) + ' ' + 'word '.repeat(60))).length).toBeLessThan(180);
  });
});
