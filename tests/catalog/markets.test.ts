import Database from 'better-sqlite3';

// A way to the EU's shops is set: the offers of both markets can be read
process.env.OFFERS_EU_PROXY = 'http://100.64.0.9:8888';

const mem = new Database(':memory:');
jest.mock('../../src/database/database', () => ({
  __esModule: true,
  default: { getDb: () => mem, getPerfumeByUrlAnyAge: () => ({ ageSeconds: 0, perfume: {} }), savePerfume: () => undefined },
}));
jest.mock('../../src/catalog/imageWorkerClient', () => ({ matteInWorker: async () => null, sealInWorker: async () => null, stopImageWorker: () => undefined }));

import * as catalog from '../../src/catalog/catalog';
import * as service from '../../src/catalog/service';
import * as priceBook from '../../src/catalog/prices';
import type { Market } from '../../src/catalog/markets';
import { transport, PageRequest, PageResponse } from '../../src/catalog/upstream';

const realGet = transport.get;
const now = () => Math.floor(Date.now() / 1000);
const PROXY = 'http://100.64.0.9:8888';

/** Every offers page asked for, with the market it was asked of: through the proxy is the EU */
let asked: Array<{ market: Market; path: string }>;
/** What each market's page of a perfume answers: a page, or an answer, or (a list) one after another */
type Answer = string | PageResponse | Error;
let pages: Record<Market, Record<string, Answer | Answer[]>>;
/** What a perfume's own page answers, by its page address */
let perfumePages: Record<string, string>;

const offer = (shop: string, price: string, size: string, product: string, sign: string) => `<div class="col">
  <a href="https://www.awin1.com/cread.php?awinmid=1&url=${encodeURIComponent(`https://www.${shop}/${product}.html`)}" class="card" target="_blank">
  <img src="https://img.parfumo.de/programs/20.png" class="prog_img" alt="${shop}">
  <div class="price pblue bold"><span class="price-split"><span class="price-int">${price.split('.')[0]}</span><span class="price-sup">${price.split('.')[1]}<span class="price-cur">${sign}</span></span></span> <span class="label_a small ml-0-5">${size}</span></div>
  </a></div>`;
const offersPage = (...offers: string[]) => `<html><head><title>X by Dior Preise</title></head><body><div class="prices-header-actions"></div>
  ${offers.length ? `<div class="prices-grid mt-0-5 mb-4">${offers.join('')}</div>` : 'No offers found'}</body></html>`;
const product = (name: string) => `dior-${name.toLowerCase().replace(/ /g, '-')}-eau-de-toilette`;
/** German shops: 100 ml at 96 and 102.99, 60 ml at 67.99 */
const euShops = (name: string) => offersPage(offer('douglas.de', '96.00', '100 ml', product(name), '€'), offer('flaconi.de', '102.99', '100 ml', product(name), '€'), offer('douglas.de', '67.99', '60 ml', product(name), '€'));
/** US shops: 100 ml at 135 and 120.50, 30 ml at 75 */
const usShops = (name: string) => offersPage(offer('sephora.com', '135.00', '100 ml', product(name), '$'), offer('jomashop.com', '120.50', '3.4 oz', product(name), '$'), offer('macys.com', '75.00', '1 oz', product(name), '$'));
const ratesFile = `<Cube><Cube time='2026-12-01'><Cube currency='USD' rate='1.2500'/><Cube currency='RON' rate='5.0000'/>${
  'JPY BGN CZK DKK GBP HUF PLN SEK CHF ISK NOK TRY AUD BRL CAD CNY HKD IDR'.split(' ').map((c) => `<Cube currency='${c}' rate='2'/>`).join('')}</Cube></Cube>`;
const entry = (name: string) => catalog.upsertItem({
  path: `Dior/${name}`, mediaKey: null, image: null, name, brand: 'Dior', variant: null, year: 2015, gender: 'male', rating: 8, votes: 100,
});
const of = (market: Market) => asked.filter((a) => a.market === market).map((a) => a.path);
const until = async (done: () => boolean) => {
  for (let i = 0; i < 400 && !done(); i++) await new Promise((r) => setTimeout(r, 5));
  expect(done()).toBe(true);
};

beforeAll(() => { catalog.initCatalog(); transport.noGap = true; });
beforeEach(() => {
  asked = []; pages = { eu: {}, us: {} }; perfumePages = {}; service.forgetFakePages();
  for (const table of ['upstream_requests', 'upstream_state', 'market_offers', 'price_history', 'exchange_rates']) mem.prepare(`DELETE FROM ${table}`).run();
  transport.get = async (url: string, request?: PageRequest) => {
    if (url.includes('ecb.europa.eu')) return { status: 200, body: ratesFile, redirect: '' };
    const path = url.match(/\/Perfumes\/([^?]+)\/prices\?/)?.[1];
    if (!path) {
      const own = perfumePages[url.match(/\/Perfumes\/([^?]+)$/)?.[1] ?? ''];
      return own ? { status: 200, body: own, redirect: '' } : { status: 404, body: '', redirect: '' };
    }
    // A request through any other proxy, or the EU's without it, would be a fault of the service
    if (request?.proxy !== undefined && request.proxy !== PROXY) throw new Error(`unexpected proxy ${request.proxy}`);
    const market: Market = request?.proxy ? 'eu' : 'us';
    asked.push({ market, path });
    const held = pages[market][path];
    const answer = Array.isArray(held) ? held.shift() : held;
    if (answer instanceof Error) throw answer;
    if (answer === undefined) return { status: 404, body: '', redirect: '' };
    return typeof answer === 'string' ? { status: 200, body: answer, redirect: '' } : answer;
  };
});
afterAll(() => { transport.get = realGet; transport.noGap = false; });

describe('a price asked for in euros', () => {
  it('is what the EU\'s shops ask, read through the way there, and the US shops are not asked', async () => {
    const id = entry('Sauvage');
    pages.eu['Dior/Sauvage'] = euShops('Sauvage');
    pages.us['Dior/Sauvage'] = usShops('Sauvage');
    const first = await service.prices(id, { currency: 'EUR' });
    expect(first).toMatchObject({
      complete: true,
      prices: { id, currency: 'EUR', market: 'eu', listed: true, estimate: { ml: 100, price: 99.5, basis: 'shops', low: 96, high: 102.99, shops: 2 }, sizes: [{ ml: 60 }, { ml: 100 }] },
    });
    // Euro prices of euro shops: nothing was converted
    expect(first.prices.rateDay).toBeUndefined();
    expect(of('eu')).toEqual(['Dior/Sauvage']);
    expect(of('us')).toEqual([]);
    // Stored: asked of nobody again
    expect((await service.prices(id, { currency: 'EUR', ml: 60 })).prices.estimate).toMatchObject({ ml: 60, price: 67.99 });
    expect(asked).toHaveLength(1);
    expect(priceBook.held(id, 'us')).toBeNull();
  });

  it('is what the US shops ask, converted, when no EU shop lists the perfume', async () => {
    const id = entry('Overseas');
    pages.eu['Dior/Overseas'] = offersPage();
    pages.us['Dior/Overseas'] = usShops('Overseas');
    const found = await service.prices(id, { currency: 'EUR' });
    // 127.75 USD at 1.25 USD to the euro
    expect(found).toMatchObject({ complete: true, prices: { currency: 'EUR', market: 'us', rateDay: '2026-12-01', estimate: { ml: 100, price: 102.2, shops: 2 } } });
    expect(asked).toEqual([{ market: 'eu', path: 'Dior/Overseas' }, { market: 'us', path: 'Dior/Overseas' }]);
    // Both are stored, the EU's as "no shop offers it"
    expect(priceBook.held(id, 'eu')).toMatchObject({ offers: [] });
    await service.prices(id, { currency: 'EUR' });
    expect(asked).toHaveLength(2);
  });

  it('is the US shops\' when the EU\'s list it without a price for the size: only samples there', async () => {
    const id = entry('Samples');
    pages.eu['Dior/Samples'] = offersPage(offer('douglas.de', '4.00', '2 ml', product('Samples'), '€'));
    pages.us['Dior/Samples'] = usShops('Samples');
    expect((await service.prices(id, { currency: 'EUR' })).prices).toMatchObject({ market: 'us', estimate: { ml: 100 } });
    // The sample itself is priced by the shops that list it
    expect((await service.prices(id, { currency: 'EUR', ml: 2 })).prices).toMatchObject({ market: 'eu', estimate: { ml: 2, price: 4, basis: 'shops' } });
  });

  it('is the EU shops\' list, without a price, when it is all there is', async () => {
    const id = entry('Only Samples');
    pages.eu['Dior/Only Samples'] = offersPage(offer('douglas.de', '4.00', '2 ml', product('Only Samples'), '€'));
    pages.us['Dior/Only Samples'] = offersPage();
    expect((await service.prices(id, { currency: 'EUR' })).prices).toMatchObject({ market: 'eu', estimate: null, sizes: [{ ml: 2 }] });
  });

  it('is the US shops\' list when the EU\'s shops list nothing and the US\'s only a sample', async () => {
    const id = entry('Sample Overseas');
    pages.eu['Dior/Sample Overseas'] = offersPage();
    pages.us['Dior/Sample Overseas'] = offersPage(offer('microperfumes.com', '6.00', '2 ml', product('Sample Overseas'), '$'));
    expect((await service.prices(id, { currency: 'EUR' })).prices).toMatchObject({ market: 'us', estimate: null, sizes: [{ ml: 2, price: 4.8 }] });
  });

  it('is not known when neither market lists it', async () => {
    const id = entry('Nowhere');
    pages.eu['Dior/Nowhere'] = offersPage();
    pages.us['Dior/Nowhere'] = offersPage();
    expect(await service.prices(id, { currency: 'EUR' })).toEqual({ complete: true, prices: { id, currency: 'EUR', estimate: null, sizes: [], offers: [] } });
    expect(asked).toHaveLength(2);
  });
});

describe('which market is asked first', () => {
  it('the US shops for dollars, and the EU\'s are then not asked', async () => {
    const id = entry('Dollars');
    pages.eu['Dior/Dollars'] = euShops('Dollars');
    pages.us['Dior/Dollars'] = usShops('Dollars');
    expect((await service.prices(id, { currency: 'USD' })).prices).toMatchObject({ currency: 'USD', market: 'us', estimate: { price: 127.75 } });
    expect(of('eu')).toEqual([]);
  });

  it('the EU\'s for any other currency; with none named, the US shops in dollars as before', async () => {
    // Each shop's price is converted, then the middle taken: (96 + 102.99) / 2 * 5 lei
    const id = entry('Lei');
    pages.eu['Dior/Lei'] = euShops('Lei');
    expect((await service.prices(id, { currency: 'RON' })).prices).toMatchObject({ currency: 'RON', market: 'eu', rateDay: '2026-12-01', estimate: { price: 497.48 } });
    expect(of('us')).toEqual([]);
    pages.us['Dior/Lei'] = usShops('Lei');
    expect((await service.prices(id, {})).prices).toMatchObject({ currency: 'USD', market: 'us', estimate: { price: 127.75 } });
    expect(of('eu')).toHaveLength(1);
  });

  it('the one asked for by name, whatever the currency', async () => {
    const id = entry('Named');
    pages.eu['Dior/Named'] = euShops('Named');
    pages.us['Dior/Named'] = usShops('Named');
    expect((await service.prices(id, { currency: 'EUR', market: 'us' })).prices).toMatchObject({ currency: 'EUR', market: 'us', estimate: { price: 102.2 } });
    expect(of('eu')).toEqual([]);
    expect((await service.prices(id, { currency: 'USD', market: 'eu' })).prices).toMatchObject({ currency: 'USD', market: 'eu', estimate: { price: 124.37 } });
  });
});

describe('a market that cannot be read', () => {
  it('is not answered with another market\'s shops under its name: such a page is not kept', async () => {
    const id = entry('Misrouted');
    // Asked through the EU, answered as if from here: US shops in dollars
    pages.eu['Dior/Misrouted'] = usShops('Misrouted');
    pages.us['Dior/Misrouted'] = usShops('Misrouted');
    expect((await service.prices(id, { currency: 'EUR' })).prices).toMatchObject({ market: 'us', estimate: { price: 102.2 } });
    expect(priceBook.held(id, 'eu')).toMatchObject({ offers: null });
    // ...and not asked for again at once
    await service.prices(id, { currency: 'EUR' });
    expect(of('eu')).toHaveLength(1);
  });

  it('gives way to the other when the source fails on its page, and is tried again six hours on', async () => {
    const id = entry('Page Error');
    pages.eu['Dior/Page Error'] = [{ status: 500, body: 'error', redirect: '' }, euShops('Page Error')];
    pages.us['Dior/Page Error'] = usShops('Page Error');
    expect(await service.prices(id, { currency: 'EUR' })).toMatchObject({ complete: true, prices: { market: 'us', estimate: { price: 102.2 } } });
    await service.prices(id, { currency: 'EUR' });
    expect(of('eu')).toHaveLength(1);
    mem.prepare("UPDATE market_offers SET tried_at = ? WHERE id = ? AND market = 'eu'").run(now() - 7 * 3600, id);
    expect((await service.prices(id, { currency: 'EUR' })).prices).toMatchObject({ market: 'eu', estimate: { price: 99.5 } });
  });

  it('with the way to it down: the answer is not final, nothing is marked as failed, and it is read once the way is back', async () => {
    const id = entry('Proxy Down');
    pages.eu['Dior/Proxy Down'] = [new Error('request failed: curl: (7) Failed to connect to 100.64.0.9 port 8888'), euShops('Proxy Down')];
    pages.us['Dior/Proxy Down'] = usShops('Proxy Down');
    expect(await service.prices(id, { currency: 'EUR' })).toMatchObject({ complete: false, prices: { estimate: null } });
    // The page was not at fault: it is not put off for six hours, and the US shops are not asked in its place
    expect(priceBook.held(id, 'eu')).toBeNull();
    expect(of('us')).toEqual([]);
    // The way rests for a moment: nothing is sent on it
    expect(await service.prices(id, { currency: 'EUR' })).toMatchObject({ complete: false });
    expect(of('eu')).toHaveLength(1);
    // Back: read, and answered from the EU's shops
    mem.prepare("UPDATE upstream_state SET value = '0' WHERE key = 'first-eu:paused_until'").run();
    expect(await service.prices(id, { currency: 'EUR' })).toMatchObject({ complete: true, prices: { market: 'eu', estimate: { price: 99.5 } } });
  });

  it('refusing the way to it rests that way only: the answer is not final, and the other market is not read for it meanwhile', async () => {
    const id = entry('Refused');
    pages.eu['Dior/Refused'] = { status: 403, body: '', redirect: '' };
    pages.us['Dior/Refused'] = usShops('Refused');
    expect(await service.prices(id, { currency: 'EUR' })).toMatchObject({ complete: false, prices: { estimate: null } });
    expect(asked).toEqual([{ market: 'eu', path: 'Dior/Refused' }]);
    // The way is resting: nothing is asked through it, and still not of the US shops
    expect(await service.prices(id, { currency: 'EUR' })).toMatchObject({ complete: false });
    expect(asked).toHaveLength(1);
    // This server's own requests are not resting: a price in dollars is read and answered
    expect(await service.prices(id, { currency: 'USD' })).toMatchObject({ complete: true, prices: { market: 'us', estimate: { price: 127.75 } } });
    // What is now stored of the US shops answers the euro price meanwhile, marked as not final
    expect(await service.prices(id, { currency: 'EUR' })).toMatchObject({ complete: false, prices: { market: 'us', estimate: { price: 102.2 } } });
    expect(of('eu')).toHaveLength(1);
  });
});

describe('while this server\'s own requests rest after a fake page', () => {
  it('the EU\'s shops are still read for a perfume whose page is known; the US shops wait', async () => {
    // A perfume page answered twice with another perfume's photo: this server's address is marked
    const marked = catalog.upsertItem({
      path: 'Creed/fakepage', mediaKey: 'aa11b1', image: 'perfumes/aa/aa11b1_fakepage-creed_1200.jpg', name: 'fakepage', brand: 'Creed', variant: null, year: 2010, gender: 'male', rating: 8.4, votes: 8903,
    });
    perfumePages['Creed/fakepage'] = `<html><head><title>Aventus by Creed</title></head><body><div itemscope itemtype="https://schema.org/Product">
      <h1 class="p_name_h1" itemprop="name">Aventus <span itemprop="brand"><span itemprop="name">Creed</span></span></h1>
      <a class="p_img"><img class="p-main-img" itemprop="image" src="https://media.parfumo.com/perfumes/0d/0d9e6c-ippi-patchouli-essence-de-parfum-carrement-belle_1200.jpg?width=720&aspect_ratio=1:1"></a>
      </div></body></html>`;
    await expect(service.detail(marked, 'https://h')).rejects.toMatchObject({ statusCode: 503 });
    const id = entry('Resting');
    pages.eu['Dior/Resting'] = euShops('Resting');
    pages.us['Dior/Resting'] = usShops('Resting');
    // Through the EU the request leaves from another address
    expect(await service.prices(id, { currency: 'EUR' })).toMatchObject({ complete: true, prices: { market: 'eu', estimate: { price: 99.5 } } });
    // From here nothing is asked: the dollar price is not final, and the EU shops' answers meanwhile
    expect(await service.prices(id, { currency: 'USD' })).toMatchObject({ complete: false, prices: { market: 'eu', currency: 'USD' } });
    expect(of('us')).toEqual([]);
  });
});

describe('prices that the shops no longer list', () => {
  it('stay as the last ones seen, marked so, and the other market is not asked instead', async () => {
    const id = entry('Discontinued');
    pages.eu['Dior/Discontinued'] = [euShops('Discontinued'), offersPage()];
    pages.us['Dior/Discontinued'] = usShops('Discontinued');
    await service.prices(id, { currency: 'EUR' });
    const seen = now() - 30 * 86400;
    mem.prepare("UPDATE market_offers SET seen_at = ?, fetched_at = ? WHERE id = ? AND market = 'eu'").run(seen, seen, id);
    // Old: answered at once and read again behind the answer; the page now lists nothing
    await service.prices(id, { currency: 'EUR' });
    await until(() => priceBook.held(id, 'eu')!.due === false);
    const after = await service.prices(id, { currency: 'EUR' });
    expect(after).toMatchObject({ complete: true, prices: { market: 'eu', listed: false, asOf: new Date(seen * 1000).toISOString(), estimate: { ml: 100, price: 99.5 } } });
    expect(of('us')).toEqual([]);
  });
});

describe('a shelf', () => {
  it('is read market by market as background work: first each perfume\'s EU shops, then the US shops of those without', async () => {
    const both = entry('Shelf Both'), overseas = entry('Shelf Overseas'), nowhere = entry('Shelf Nowhere');
    pages.eu['Dior/Shelf Both'] = euShops('Shelf Both');
    pages.eu['Dior/Shelf Overseas'] = offersPage();
    pages.us['Dior/Shelf Overseas'] = usShops('Shelf Overseas');
    pages.eu['Dior/Shelf Nowhere'] = offersPage();
    pages.us['Dior/Shelf Nowhere'] = offersPage();
    const items = [{ id: both }, { id: overseas, ml: 30 }, { id: nowhere }];
    // Nothing is waited for
    expect(await service.pricesOf(items, 'EUR')).toMatchObject([{ id: both, pending: true }, { id: overseas, pending: true }, { id: nowhere, pending: true }]);
    await until(() => [both, overseas, nowhere].every((id) => !!priceBook.held(id, 'eu')?.offers));
    expect(of('us')).toEqual([]);
    // The second look finds the EU's answers, and sends for the US shops of the two without
    const second = await service.pricesOf(items, 'EUR');
    expect(second).toMatchObject([{ id: both, market: 'eu', estimate: { price: 99.5 } }, { id: overseas, pending: true }, { id: nowhere, pending: true }]);
    expect(second[0].pending).toBeUndefined();
    await until(() => [overseas, nowhere].every((id) => !!priceBook.held(id, 'us')?.offers));
    const third = await service.pricesOf(items, 'EUR');
    expect(third).toMatchObject([{ id: both, market: 'eu' }, { id: overseas, market: 'us', estimate: { ml: 30, price: 60 } }, { id: nowhere, estimate: null }]);
    expect(third.some((p) => p.pending)).toBe(false);
    expect(of('eu')).toHaveLength(3);
    expect(of('us').sort()).toEqual(['Dior/Shelf Nowhere', 'Dior/Shelf Overseas']);
    // The US shops of the perfume the EU's shops list were never asked
    expect(priceBook.held(both, 'us')).toBeNull();
  });

  it('is asked of the market named for it, whatever the currency', async () => {
    const id = entry('Shelf Named');
    pages.eu['Dior/Shelf Named'] = euShops('Shelf Named');
    pages.us['Dior/Shelf Named'] = usShops('Shelf Named');
    await service.pricesOf([{ id }], 'EUR', 'us');
    await until(() => !!priceBook.held(id, 'us')?.offers);
    expect((await service.pricesOf([{ id }], 'EUR', 'us'))[0]).toMatchObject({ market: 'us', currency: 'EUR', estimate: { price: 102.2 } });
    expect(of('eu')).toEqual([]);
  });

  it('with the way to the EU resting, the US shops of a dollar shelf are still read', async () => {
    const euro = entry('Queue Euro'), dollar = entry('Queue Dollar');
    pages.eu['Dior/Queue Euro'] = { status: 429, body: '', redirect: '' };
    pages.us['Dior/Queue Dollar'] = usShops('Queue Dollar');
    await service.pricesOf([{ id: euro }], 'EUR');
    await until(() => of('eu').length === 1);
    await service.pricesOf([{ id: dollar }], 'USD');
    await until(() => !!priceBook.held(dollar, 'us')?.offers);
    expect((await service.pricesOf([{ id: dollar }], 'USD'))[0]).toMatchObject({ market: 'us', estimate: { price: 127.75 } });
    expect((await service.pricesOf([{ id: euro }], 'EUR'))[0]).toMatchObject({ pending: true });
  });
});

describe('what is read is the perfume\'s own', () => {
  it('offers stored before this rule are answered without the other products among them', async () => {
    const id = entry('Stored Raw');
    const at = now() - 3600;
    const raw = [
      { shop: 'douglas.de', ml: 100, price: 96, currency: 'EUR', link: 'https://www.douglas.de/dior-stored-raw-eau-de-toilette' },
      { shop: 'flaconi.de', ml: 100, price: 104, currency: 'EUR', link: 'https://www.flaconi.de/dior-stored-raw-edt' },
      { shop: 'notino.de', ml: 100, price: 40, currency: 'EUR', link: 'https://www.notino.de/dior-stored-raw-edt-tester' },
    ];
    mem.prepare("INSERT INTO market_offers (id, market, offers, seen_at, fetched_at) VALUES (?, 'eu', ?, ?, ?)").run(id, JSON.stringify(raw), at, at);
    expect((await service.prices(id, { currency: 'EUR' })).prices).toMatchObject({ market: 'eu', estimate: { ml: 100, price: 100, low: 96, shops: 2 } });
    expect(asked).toEqual([]);
  });

  it('another edition, a tester or a set among the offers is not stored, nor counted', async () => {
    const id = entry('Cedrat');
    const p = product('Cedrat');
    pages.eu['Dior/Cedrat'] = offersPage(
      offer('douglas.de', '139.00', '120 ml', p, '€'), offer('flaconi.de', '139.00', '120 ml', p, '€'),
      offer('easycosmetic.de', '97.99', '120 ml', `${p}-intense`.replace('dior-cedrat', 'dior-intense-cedrat'), '€'),
      offer('notino.de', '60.00', '120 ml', `${p}-tester`, '€'),
    );
    const found = await service.prices(id, { currency: 'EUR' });
    expect(found.prices).toMatchObject({ estimate: { ml: 120, price: 139, low: 139, high: 139, shops: 2 } });
    expect(priceBook.held(id, 'eu')!.offers!.map((o) => o.shop)).toEqual(['douglas.de', 'flaconi.de']);
    expect(priceBook.history(id, 'eu')).toMatchObject([{ ml: 120, price: 139, shops: 2, currency: 'EUR' }]);
  });
});
