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
import logger from '../../src/utils/logger';
import type { Market } from '../../src/catalog/markets';
import { transport, PageRequest, PageResponse, WayError } from '../../src/catalog/upstream';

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
/** Every other request (searches, perfume pages), as asked */
let others: string[];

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
  for (let i = 0; i < 2000 && !done(); i++) await new Promise((r) => setTimeout(r, 5));
  expect(done()).toBe(true);
};

beforeAll(() => { catalog.initCatalog(); transport.noGap = true; });
beforeEach(() => {
  asked = []; pages = { eu: {}, us: {} }; perfumePages = {}; others = []; service.forgetFakePages(); service.forgetQueuedOffers();
  for (const table of ['upstream_requests', 'upstream_state', 'market_offers', 'price_history', 'exchange_rates', 'price_offers', 'migrations']) mem.prepare(`DELETE FROM ${table}`).run();
  transport.get = async (url: string, request?: PageRequest) => {
    if (url.includes('ecb.europa.eu')) return { status: 200, body: ratesFile, redirect: '' };
    const path = url.match(/\/Perfumes\/([^?]+)\/prices\?/)?.[1];
    if (!path) {
      others.push(url);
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
/**
 * Readings a test holds back. Each is let go when its test ends, however it ends, and the
 * test ends only once nothing is in flight: no reading of one test lands in the next.
 */
const held: Array<() => void> = [];
const heldBack = (): { slow: Promise<void>; letGo: () => void } => {
  let letGo!: () => void;
  const slow = new Promise<void>((resolve) => { letGo = resolve; });
  held.push(letGo);
  return { slow, letGo };
};
afterEach(async () => {
  for (const letGo of held.splice(0)) letGo();
  await service.offersIdle();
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
    // Without a key for it there is no search of the web: "no price" is final at once, and nothing waits
    expect(service.priceSearch()).toBeUndefined();
    expect(service.offersQueued()).toBe(0);
  });

  it('says how the prices were found: on a shop list', async () => {
    const id = entry('Found On A List');
    pages.eu['Dior/Found On A List'] = euShops('Found On A List');
    expect((await service.prices(id, { currency: 'EUR' })).prices).toMatchObject({ market: 'eu', via: 'list' });
  });
});

describe('an answer that needs a rate there is none for', () => {
  it('is not "no price": with no currency named it is not final, and with one named the caller is told', async () => {
    const id = entry('No Rates');
    pages.eu['Dior/No Rates'] = euShops('No Rates');
    pages.us['Dior/No Rates'] = offersPage();
    const real = transport.get;
    transport.get = async (url: string, request?: PageRequest) => (url.includes('ecb.europa.eu') ? { status: 500, body: '', redirect: '' } : real(url, request));
    // Dollars are the answer's currency, the EU's shops have the price, and there is no rate
    expect(await service.prices(id, {})).toMatchObject({ complete: false, prices: { market: 'eu', currency: 'USD', estimate: null } });
    await expect(service.prices(id, { currency: 'USD' })).rejects.toMatchObject({ statusCode: 503 });
    // In the shops' own currency nothing has to be converted
    expect(await service.prices(id, { currency: 'EUR' })).toMatchObject({ complete: true, prices: { estimate: { price: 99.5 } } });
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
    // ...and in dollars also when only the EU's shops have it: a caller that never named a currency reads dollars
    const euOnly = entry('Lei EU');
    pages.eu['Dior/Lei EU'] = euShops('Lei EU');
    pages.us['Dior/Lei EU'] = offersPage();
    expect((await service.prices(euOnly, {})).prices).toMatchObject({ currency: 'USD', market: 'eu', rateDay: '2026-12-01', estimate: { price: 124.37 } });
    // Nothing known: no currency either
    const nowhere = entry('Lei Nowhere');
    pages.eu['Dior/Lei Nowhere'] = offersPage();
    pages.us['Dior/Lei Nowhere'] = offersPage();
    expect((await service.prices(nowhere, {})).prices).toEqual({ id: nowhere, currency: null, estimate: null, sizes: [], offers: [] });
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
  it('is not answered with another market\'s shops under its name: such a page is not kept, and the answer is not final', async () => {
    const id = entry('Misrouted');
    // Asked through the EU, answered as if from here: US shops in dollars
    pages.eu['Dior/Misrouted'] = usShops('Misrouted');
    pages.us['Dior/Misrouted'] = usShops('Misrouted');
    const answer = await service.prices(id, { currency: 'EUR' });
    expect(answer).toMatchObject({ complete: false, prices: { estimate: null } });
    expect(answer.retryAfter).toBeGreaterThan(6 * 3600 - 10);
    expect(priceBook.held(id, 'eu')).toMatchObject({ offers: null, failures: 1 });
    // ...and neither asked for again at once, nor replaced by the US shops' price
    await service.prices(id, { currency: 'EUR' });
    expect(of('eu')).toHaveLength(1);
    expect(of('us')).toEqual([]);
  });

  it('when the source fails on its page: not final, to be asked again in six hours; after three failures running the other market answers for good', async () => {
    const id = entry('Page Error');
    const failed = { status: 500, body: 'error', redirect: '' };
    pages.eu['Dior/Page Error'] = [failed, failed, failed, euShops('Page Error')];
    pages.us['Dior/Page Error'] = usShops('Page Error');
    const later = () => mem.prepare("UPDATE market_offers SET tried_at = ? WHERE id = ? AND market = 'eu'").run(now() - 7 * 3600, id);
    const first = await service.prices(id, { currency: 'EUR' });
    expect(first).toMatchObject({ complete: false, prices: { estimate: null } });
    expect(first.retryAfter).toBeGreaterThan(6 * 3600 - 10);
    expect(first.retryAfter).toBeLessThanOrEqual(6 * 3600);
    // The US shops' price would be kept by an app as the bottle's price: they are not asked in the EU's place
    expect(of('us')).toEqual([]);
    await service.prices(id, { currency: 'EUR' });
    expect(asked).toHaveLength(1);
    later();
    expect(await service.prices(id, { currency: 'EUR' })).toMatchObject({ complete: false });
    later();
    // The third failure running: the EU's page is passed over, and the US shops' price is the answer
    expect(await service.prices(id, { currency: 'EUR' })).toMatchObject({ complete: true, prices: { market: 'us', estimate: { price: 102.2 } } });
    expect(of('eu')).toHaveLength(3);
    // ...until the EU's page can be read again
    later();
    expect(await service.prices(id, { currency: 'EUR' })).toMatchObject({ complete: true, prices: { market: 'eu', estimate: { price: 99.5 } } });
  });

  it('what is stored of the other market answers meanwhile, marked as not final', async () => {
    const id = entry('Interim');
    pages.us['Dior/Interim'] = usShops('Interim');
    await service.prices(id, { currency: 'USD' });
    pages.eu['Dior/Interim'] = { status: 500, body: 'error', redirect: '' };
    const interim = await service.prices(id, { currency: 'EUR' });
    expect(interim).toMatchObject({ complete: false, prices: { market: 'us', currency: 'EUR', estimate: { price: 102.2 } } });
    expect(interim.retryAfter).toBeGreaterThan(6 * 3600 - 10);
    // On a shelf the same: a price to show for now, and `pending`
    expect((await service.pricesOf([{ id }], 'EUR'))[0]).toMatchObject({ market: 'us', pending: true, estimate: { price: 102.2 } });
  });

  it('"the EU\'s shops list nothing" is believed for a week: then they are asked again before the US shops\' price is final', async () => {
    const id = entry('Listed Later');
    pages.eu['Dior/Listed Later'] = [offersPage(), euShops('Listed Later')];
    pages.us['Dior/Listed Later'] = usShops('Listed Later');
    expect(await service.prices(id, { currency: 'EUR' })).toMatchObject({ complete: true, prices: { market: 'us' } });
    mem.prepare("UPDATE market_offers SET fetched_at = ? WHERE id = ? AND market = 'eu'").run(now() - 8 * 86400, id);
    // A shelf is not told the old answer as final while the EU's shops are read again
    expect((await service.pricesOf([{ id }], 'EUR'))[0]).toMatchObject({ market: 'us', pending: true });
    await until(() => priceBook.held(id, 'eu')!.fresh);
    expect(await service.prices(id, { currency: 'EUR' })).toMatchObject({ complete: true, prices: { market: 'eu', estimate: { price: 99.5 } } });
    expect(of('eu')).toHaveLength(2);
  });

  it('with the way to it down: the answer is not final, nothing is marked as failed, and it is read once the way is back', async () => {
    const id = entry('Proxy Down');
    pages.eu['Dior/Proxy Down'] = [new WayError('request failed: curl: (7) Failed to connect to 100.64.0.9 port 8888'), euShops('Proxy Down')];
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
    const dollars = await service.prices(id, { currency: 'USD' });
    expect(dollars).toMatchObject({ complete: false, prices: { market: 'eu', currency: 'USD' } });
    expect(of('us')).toEqual([]);
    // ...for the two minutes that this server's perfume pages rest, as the answer and /health say
    expect(dollars.retryAfter).toBeGreaterThan(110);
    expect(dollars.retryAfter).toBeLessThanOrEqual(120);
    expect(service.priceMarkets()).toEqual({ eu: 'open', us: 'resting' });
  });
});

describe('when to ask again', () => {
  const busy = () => { const fill = mem.prepare('INSERT INTO upstream_requests (source, at) VALUES (?, ?)'); for (let i = 0; i < 4; i++) fill.run('first-eu', now()); };

  it('is what the first market that is waited for says: soon, when it is merely busy, whatever a later market has to wait for', async () => {
    const id = entry('Busy First');
    pages.eu['Dior/Busy First'] = euShops('Busy First');
    // The US shops' page failed a moment ago: six hours until it is tried again. The EU's way has used up its minute
    priceBook.storeUnread(id, 'us');
    busy();
    const answer = await service.prices(id, { currency: 'EUR' });
    expect(answer).toMatchObject({ complete: false, prices: { estimate: null } });
    expect(answer.retryAfter).toBeUndefined();
    // ...and the reading that could not be made now waits to be made by itself: the caller need not ask again
    await new Promise((r) => setTimeout(r, 20));
    expect(service.offersQueued()).toBe(1);
    expect(of('eu')).toEqual([]);
  });

  it('a reading that could not be made while the caller waited is made by itself a minute on', async () => {
    jest.useFakeTimers({ doNotFake: ['nextTick', 'setImmediate', 'queueMicrotask'] });
    try {
      const id = entry('Busy Then Read');
      pages.eu['Dior/Busy Then Read'] = euShops('Busy Then Read');
      busy();
      expect(await service.prices(id, { currency: 'EUR' })).toMatchObject({ complete: false });
      await jest.advanceTimersByTimeAsync(0);
      expect(of('eu')).toEqual([]);
      // A minute on the way's minute is over: the look that was set reads it
      await jest.advanceTimersByTimeAsync(61 * 1000);
      expect(of('eu')).toEqual(['Dior/Busy Then Read']);
      expect(priceBook.held(id, 'eu')!.offers).toHaveLength(3);
      expect(await service.prices(id, { currency: 'EUR' })).toMatchObject({ complete: true, prices: { market: 'eu', estimate: { price: 99.5 } } });
    } finally {
      jest.useRealTimers();
    }
  });

  it('is the six hours of a failed reading when that is what is waited for first, on a shelf as well', async () => {
    const id = entry('Failed First'), other = entry('Failed First Other');
    priceBook.storeUnread(id, 'eu');
    expect((await service.prices(id, { currency: 'EUR' })).retryAfter).toBeGreaterThan(6 * 3600 - 10);
    const alone = await service.shelf([{ id }], 'EUR');
    expect(alone.retryAfter).toBeGreaterThan(6 * 3600 - 10);
    // A perfume beside it whose answer is final changes nothing: only what is still to come counts
    const done = entry('Failed First Done');
    pages.eu['Dior/Failed First Done'] = euShops('Failed First Done');
    expect(await service.prices(done, { currency: 'EUR' })).toMatchObject({ complete: true });
    expect((await service.shelf([{ id: done }, { id }], 'EUR')).retryAfter).toBeGreaterThan(6 * 3600 - 10);
    expect((await service.shelf([{ id }, { id: done }], 'EUR')).retryAfter).toBeGreaterThan(6 * 3600 - 10);
    // With a perfume beside it that is merely being read, the shelf is worth asking for again soon
    pages.eu['Dior/Failed First Other'] = euShops('Failed First Other');
    expect((await service.shelf([{ id }, { id: other }], 'EUR')).retryAfter).toBeUndefined();
    // Nothing waited for: nothing to say
    await until(() => !!priceBook.held(other, 'eu')?.offers);
    expect(await service.shelf([{ id: other }], 'EUR')).toEqual({ prices: [expect.objectContaining({ id: other, market: 'eu' })] });
  });
});

describe('prices that the shops no longer list', () => {
  /** A perfume the EU's shops listed a month ago and list no longer */
  const delisted = async (name: string) => {
    const id = entry(name);
    pages.eu[`Dior/${name}`] = [euShops(name), offersPage()];
    await service.prices(id, { currency: 'EUR' });
    const seen = now() - 30 * 86400;
    mem.prepare("UPDATE market_offers SET seen_at = ?, fetched_at = ? WHERE id = ? AND market = 'eu'").run(seen, seen, id);
    // Old: answered at once and read again behind the answer; the page now lists nothing
    await service.prices(id, { currency: 'EUR' });
    await until(() => priceBook.held(id, 'eu')!.due === false);
    return { id, seen };
  };

  it('stay as the last ones seen, marked so, when no other market lists the perfume either', async () => {
    pages.us['Dior/Discontinued'] = offersPage();
    const { id, seen } = await delisted('Discontinued');
    const after = await service.prices(id, { currency: 'EUR' });
    expect(after).toMatchObject({ complete: true, prices: { market: 'eu', listed: false, asOf: new Date(seen * 1000).toISOString(), estimate: { ml: 100, price: 99.5 } } });
    // The other market was asked before the old prices were given as the answer
    expect(of('us')).toEqual(['Dior/Discontinued']);
  });

  it('give way to a market whose shops list it today', async () => {
    pages.us['Dior/Moved On'] = usShops('Moved On');
    const { id } = await delisted('Moved On');
    expect(await service.prices(id, { currency: 'EUR' })).toMatchObject({ complete: true, prices: { market: 'us', listed: true, estimate: { ml: 100, price: 102.2 } } });
  });

  it('do not give way to a market that lists it today without a price for the size', async () => {
    pages.us['Dior/Samples Now'] = offersPage(offer('microperfumes.com', '6.00', '2 ml', product('Samples Now'), '$'));
    const { id } = await delisted('Samples Now');
    expect(await service.prices(id, { currency: 'EUR' })).toMatchObject({ complete: true, prices: { market: 'eu', listed: false, estimate: { ml: 100, price: 99.5 } } });
  });

  it('are not final while the other market is still to be read', async () => {
    pages.us['Dior/Unsure'] = usShops('Unsure');
    const { id } = await delisted('Unsure');
    const [shelf] = await service.pricesOf([{ id }], 'EUR');
    expect(shelf).toMatchObject({ market: 'eu', listed: false, pending: true });
    await until(() => !!priceBook.held(id, 'us')?.offers);
    expect((await service.pricesOf([{ id }], 'EUR'))[0]).toMatchObject({ market: 'us', listed: true });
  });
});

describe('a market whose way stays closed', () => {
  const fail = new WayError('request failed: curl: (7) Failed to connect to 100.64.0.9 port 8888 after 2 ms: Could not connect to server');
  /** Later: the way's rest is over, and the requests of before no longer count against its pace */
  const restOver = () => {
    mem.prepare("UPDATE upstream_state SET value = '0' WHERE key = 'first-eu:paused_until'").run();
    mem.prepare("DELETE FROM upstream_requests WHERE source = 'first-eu'").run();
  };

  it('never makes another market\'s price final, however long: the answer says when the way is tried again', async () => {
    const id = entry('Outage');
    pages.eu['Dior/Outage'] = Array.from({ length: 8 }, () => fail);
    pages.us['Dior/Outage'] = usShops('Outage');
    for (const minutes of [2, 4, 8, 16, 30, 30]) {
      const answer = await service.prices(id, { currency: 'EUR' });
      expect(answer).toMatchObject({ complete: false, prices: { estimate: null } });
      expect(Math.round(answer.retryAfter! / 60)).toBe(minutes);
      expect(service.priceMarkets()).toEqual({ eu: 'resting', us: 'open' });
      restOver();
    }
    expect(of('eu')).toHaveLength(6);
    expect(of('us')).toEqual([]);
    // The rest over, the way counts as open again: it is tried at the next reading
    expect(service.priceMarkets()).toEqual({ eu: 'open', us: 'open' });
  });

  it('what is stored of it answers all the while, as final', async () => {
    const known = entry('Outage Known'), unread = entry('Outage Unread');
    pages.eu['Dior/Outage Known'] = euShops('Outage Known');
    await service.prices(known, { currency: 'EUR' });
    pages.eu['Dior/Outage Unread'] = fail;
    expect(await service.prices(unread, { currency: 'EUR' })).toMatchObject({ complete: false });
    expect(service.priceMarkets().eu).toBe('resting');
    expect(await service.prices(known, { currency: 'EUR' })).toMatchObject({ complete: true, prices: { market: 'eu', estimate: { price: 99.5 } } });
    expect((await service.pricesOf([{ id: known }, { id: unread }], 'EUR'))).toMatchObject([{ id: known, market: 'eu', estimate: { price: 99.5 } }, { id: unread, pending: true }]);
  });

  it('is taken up again by itself: what was asked for meanwhile is read a minute after the way is back, with nobody asking again', async () => {
    jest.useFakeTimers({ doNotFake: ['nextTick', 'setImmediate', 'queueMicrotask'] });
    try {
      const id = entry('Outage Recovers');
      pages.eu['Dior/Outage Recovers'] = [fail, euShops('Outage Recovers')];
      expect((await service.pricesOf([{ id }], 'EUR'))[0]).toMatchObject({ pending: true });
      await jest.advanceTimersByTimeAsync(0);
      expect(of('eu')).toHaveLength(1);
      expect(priceBook.held(id, 'eu')).toBeNull();
      // Still resting: the look a minute on reads nothing
      await jest.advanceTimersByTimeAsync(60 * 1000);
      expect(of('eu')).toHaveLength(1);
      // Its rest over (two minutes after the failure): the next look reads what waits
      await jest.advanceTimersByTimeAsync(2 * 60 * 1000);
      expect(of('eu')).toHaveLength(2);
      expect(priceBook.held(id, 'eu')).toMatchObject({ offers: [{ shop: 'douglas.de' }, { shop: 'flaconi.de' }, { shop: 'douglas.de' }] });
      expect(service.offersQueued()).toBe(0);
      expect(service.priceMarkets()).toEqual({ eu: 'open', us: 'open' });
    } finally {
      jest.useRealTimers();
    }
  });

  it('a page that takes too long through the proxy is that page\'s failure, not the way\'s', async () => {
    const id = entry('Slow Page');
    pages.eu['Dior/Slow Page'] = new Error('request failed: curl: (28) Operation timed out after 25001 milliseconds with 0 bytes received');
    const answer = await service.prices(id, { currency: 'EUR' });
    expect(answer).toMatchObject({ complete: false });
    // Counted against the page, to be tried again in six hours; the way is open for every other perfume
    expect(priceBook.held(id, 'eu')).toMatchObject({ offers: null, failures: 1 });
    expect(answer.retryAfter).toBeGreaterThan(6 * 3600 - 10);
    expect(service.priceMarkets()).toEqual({ eu: 'open', us: 'open' });
  });

  it('a way that cannot be asked costs no request from here: a perfume\'s page is not even looked for', async () => {
    const id = catalog.upsertItem({ path: null, mediaKey: null, image: null, name: 'Unplaced', brand: 'Dior', variant: null, year: 2020, gender: null, rating: null, votes: null });
    pages.eu['Dior/Any'] = fail;
    await service.prices(entry('Any'), { currency: 'EUR' });
    others.length = 0;
    expect(await service.prices(id, { currency: 'EUR' })).toMatchObject({ complete: false });
    expect(others).toEqual([]);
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

  it('asked again and again while a way rests, sets one look for later, not one per request', async () => {
    const id = entry('Queue Timers');
    pages.eu['Dior/Queue Timers'] = { status: 429, body: '', redirect: '' };
    const timers = jest.spyOn(global, 'setTimeout');
    const looks = () => timers.mock.calls.filter(([, ms]) => ms === 60 * 1000).length;
    await service.pricesOf([{ id }], 'EUR');
    await until(() => looks() === 1);
    for (let i = 0; i < 20; i++) await service.pricesOf([{ id }], 'EUR');
    await new Promise((r) => setImmediate(r));
    expect(looks()).toBe(1);
    timers.mockRestore();
    expect(of('eu')).toHaveLength(1);
    expect(service.offersQueued()).toBe(1);
  });

  it('a reading queued while another market\'s is being read is read as soon as that one is done, with nobody asking again', async () => {
    const dollar = entry('Race Dollar'), euro = entry('Race Euro');
    pages.us['Dior/Race Dollar'] = usShops('Race Dollar');
    pages.eu['Dior/Race Euro'] = euShops('Race Euro');
    // The US shops' page is slow: it answers only when let go
    const { slow, letGo } = heldBack();
    const answer = transport.get;
    transport.get = async (url: string, request?: PageRequest) => {
      if (url.includes('Race Dollar')) await slow;
      return answer(url, request);
    };
    await service.pricesOf([{ id: dollar }], 'USD');
    await new Promise((r) => setImmediate(r));
    // While that reading is under way, a euro shelf queues one of the EU's shops, which the pass has already been through
    await service.pricesOf([{ id: euro }], 'EUR');
    await new Promise((r) => setImmediate(r));
    expect(of('eu')).toEqual([]);
    expect(service.offersQueued()).toBe(2);
    letGo();
    await until(() => !!priceBook.held(euro, 'eu')?.offers);
    expect(service.offersQueued()).toBe(0);
    expect(priceBook.held(dollar, 'us')!.offers).toHaveLength(3);
  });

  it('with the database held by another connection, a pass ends at its first reading: no reading after it waits on the lock too, nothing is marked as failed, and a minute on it is taken up', async () => {
    // The exchange rates are there already: the only requests in this test are for offers
    await priceBook.refreshRates();
    jest.useFakeTimers({ doNotFake: ['nextTick', 'setImmediate', 'queueMicrotask'] });
    const locked = Object.assign(new Error('database is locked'), { code: 'SQLITE_BUSY' });
    // The lock shows at a reading's first write: the request it is about to make is counted
    let held = true;
    let writes = 0;
    const prepare = mem.prepare.bind(mem);
    const statements = jest.spyOn(mem, 'prepare').mockImplementation(((sql: string) => {
      if (held && /^\s*INSERT INTO upstream_requests/.test(sql)) { writes += 1; throw locked; }
      return prepare(sql);
    }) as typeof mem.prepare);
    const warned = jest.spyOn(logger, 'warn');
    const timers = jest.spyOn(global, 'setTimeout');
    try {
      const one = entry('Locked One'), two = entry('Locked Two'), dollar = entry('Locked Dollar');
      pages.eu['Dior/Locked One'] = euShops('Locked One');
      pages.eu['Dior/Locked Two'] = euShops('Locked Two');
      pages.us['Dior/Locked Dollar'] = usShops('Locked Dollar');
      await service.pricesOf([{ id: one }, { id: two }], 'EUR');
      await service.pricesOf([{ id: dollar }], 'USD');
      await jest.advanceTimersByTimeAsync(0);
      // One write was tried, of three readings in two markets; nothing was asked of the source
      expect(writes).toBe(1);
      expect(asked).toEqual([]);
      expect(service.offersQueued()).toBe(3);
      // Not a failure of the perfume it happened to: nothing is stored about it, and nothing is said
      expect(priceBook.held(one, 'eu')).toBeNull();
      expect(warned).not.toHaveBeenCalled();
      expect(timers.mock.calls.filter(([, ms]) => ms === 60 * 1000)).toHaveLength(1);
      // A minute on, still held: one more write is tried
      await jest.advanceTimersByTimeAsync(60 * 1000);
      expect(writes).toBe(2);
      expect(service.offersQueued()).toBe(3);
      held = false;
      await jest.advanceTimersByTimeAsync(60 * 1000);
      expect(of('eu').sort()).toEqual(['Dior/Locked One', 'Dior/Locked Two']);
      expect(of('us')).toEqual(['Dior/Locked Dollar']);
      expect(service.offersQueued()).toBe(0);
      expect(warned).not.toHaveBeenCalled();
    } finally {
      statements.mockRestore();
      warned.mockRestore();
      timers.mockRestore();
      jest.useRealTimers();
    }
  });

  it('a caller who waits while the database is held is told "not yet", and the reading is made by itself afterwards', async () => {
    await priceBook.refreshRates();
    jest.useFakeTimers({ doNotFake: ['nextTick', 'setImmediate', 'queueMicrotask'] });
    const locked = Object.assign(new Error('database is locked'), { code: 'SQLITE_BUSY' });
    let held = true;
    const prepare = mem.prepare.bind(mem);
    const statements = jest.spyOn(mem, 'prepare').mockImplementation(((sql: string) => {
      if (held && /^\s*INSERT INTO upstream_requests/.test(sql)) throw locked;
      return prepare(sql);
    }) as typeof mem.prepare);
    try {
      const id = entry('Locked Waiting');
      pages.eu['Dior/Locked Waiting'] = euShops('Locked Waiting');
      expect(await service.prices(id, { currency: 'EUR' })).toMatchObject({ complete: false, prices: { estimate: null } });
      expect(priceBook.held(id, 'eu')).toBeNull();
      expect(service.offersQueued()).toBe(1);
      held = false;
      await jest.advanceTimersByTimeAsync(61 * 1000);
      expect(await service.prices(id, { currency: 'EUR' })).toMatchObject({ complete: true, prices: { market: 'eu', estimate: { price: 99.5 } } });
    } finally {
      statements.mockRestore();
      jest.useRealTimers();
    }
  });

  it('a pass in which a reading fails for a reason of its own (the catalog cannot be read) is taken up a minute on, not at once and not again and again', async () => {
    jest.useFakeTimers({ doNotFake: ['nextTick', 'setImmediate', 'queueMicrotask'] });
    const real = catalog.getById;
    let calls = 0;
    // The request itself reads the catalog twice; every reading of it after that fails until it can be read again
    let busy = true;
    const lookups = jest.spyOn(catalog, 'getById').mockImplementation((id: number) => {
      calls += 1;
      if (busy && calls > 2) throw new Error('malformed database row');
      return real(id);
    });
    const timers = jest.spyOn(global, 'setTimeout');
    try {
      const id = entry('Busy Database');
      pages.eu['Dior/Busy Database'] = euShops('Busy Database');
      calls = 0;
      await service.pricesOf([{ id }], 'EUR');
      await jest.advanceTimersByTimeAsync(0);
      // One failed pass, one look set for a minute on, the reading still queued; nothing ran away
      expect(calls).toBe(3);
      expect(timers.mock.calls.filter(([, ms]) => ms === 60 * 1000)).toHaveLength(1);
      expect(service.offersQueued()).toBe(1);
      expect(of('eu')).toEqual([]);
      busy = false;
      await jest.advanceTimersByTimeAsync(60 * 1000);
      expect(of('eu')).toEqual(['Dior/Busy Database']);
      expect(service.offersQueued()).toBe(0);
    } finally {
      lookups.mockRestore();
      timers.mockRestore();
      jest.useRealTimers();
    }
  });

  it('is read inside the share of requests kept for background work: the rest is for callers who wait', async () => {
    const id = entry('Background Share');
    pages.eu['Dior/Background Share'] = euShops('Background Share');
    // Three requests on the way to the EU in this minute: the background share of a minute is used up, and one is left for a caller who waits
    const fill = mem.prepare('INSERT INTO upstream_requests (source, at) VALUES (?, ?)');
    for (let i = 0; i < 3; i++) fill.run('first-eu', now());
    await service.pricesOf([{ id }], 'EUR');
    await new Promise((r) => setTimeout(r, 30));
    expect(of('eu')).toEqual([]);
    expect(service.offersQueued()).toBe(1);
    // The caller who waits is served with what was left
    expect(await service.prices(id, { currency: 'EUR' })).toMatchObject({ complete: true, prices: { market: 'eu', estimate: { price: 99.5 } } });
    expect(of('eu')).toEqual(['Dior/Background Share']);
  });

  it('a queued reading that a waiting caller made meanwhile is not made again', async () => {
    jest.useFakeTimers({ doNotFake: ['nextTick', 'setImmediate', 'queueMicrotask'] });
    try {
      const id = entry('Made Meanwhile');
      pages.eu['Dior/Made Meanwhile'] = euShops('Made Meanwhile');
      const fill = mem.prepare('INSERT INTO upstream_requests (source, at) VALUES (?, ?)');
      for (let i = 0; i < 3; i++) fill.run('first-eu', now());
      await service.pricesOf([{ id }], 'EUR');
      await jest.advanceTimersByTimeAsync(0);
      expect(service.offersQueued()).toBe(1);
      expect(of('eu')).toEqual([]);
      await service.prices(id, { currency: 'EUR' });
      expect(of('eu')).toHaveLength(1);
      // The look a minute on finds it read: it asks for nothing, and the reading waits no longer
      await jest.advanceTimersByTimeAsync(61 * 1000);
      expect(of('eu')).toHaveLength(1);
      expect(service.offersQueued()).toBe(0);
    } finally {
      jest.useRealTimers();
    }
  });

  it('a queued reading of a perfume that is no longer in the catalog is let go quietly', async () => {
    jest.useFakeTimers({ doNotFake: ['nextTick', 'setImmediate', 'queueMicrotask'] });
    const warned = jest.spyOn(logger, 'warn');
    try {
      const id = entry('Gone Meanwhile');
      pages.eu['Dior/Gone Meanwhile'] = euShops('Gone Meanwhile');
      const fill = mem.prepare('INSERT INTO upstream_requests (source, at) VALUES (?, ?)');
      for (let i = 0; i < 3; i++) fill.run('first-eu', now());
      await service.pricesOf([{ id }], 'EUR');
      await jest.advanceTimersByTimeAsync(0);
      expect(service.offersQueued()).toBe(1);
      mem.prepare('DELETE FROM catalog WHERE id = ?').run(id);
      expect(catalog.getById(id)).toBeUndefined();
      await jest.advanceTimersByTimeAsync(61 * 1000);
      expect(service.offersQueued()).toBe(0);
      expect(of('eu')).toEqual([]);
      expect(warned).not.toHaveBeenCalled();
    } finally {
      warned.mockRestore();
      jest.useRealTimers();
    }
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
  it('offers stored before there were markets are taken over without the other products among them, and read again behind their first answer', async () => {
    const id = entry('Stored Raw');
    const at = now() - 3600;
    const raw = [
      { shop: 'sephora.com', ml: 100, price: 135, currency: 'USD', link: 'https://www.sephora.com/dior-stored-raw-eau-de-toilette' },
      { shop: 'macys.com', ml: 100, price: 125, currency: 'USD', link: 'https://www.macys.com/dior-stored-raw-edt' },
      { shop: 'jomashop.com', ml: 100, price: 60, currency: 'USD', link: 'https://www.jomashop.com/dior-stored-raw-edt-tester' },
    ];
    mem.prepare('INSERT INTO price_offers (id, offers, fetched_at) VALUES (?, ?, ?)').run(id, JSON.stringify(raw), at);
    service.takeOverOldOffers();
    pages.us['Dior/Stored Raw'] = usShops('Stored Raw');
    expect((await service.prices(id, { currency: 'USD' })).prices).toMatchObject({ market: 'us', estimate: { ml: 100, price: 130, low: 125, shops: 2 }, asOf: new Date(at * 1000).toISOString() });
    // ...and behind that answer the shops are read again, by today's rules
    await until(() => priceBook.held(id, 'us')!.fresh);
    expect(of('us')).toEqual(['Dior/Stored Raw']);
    expect((await service.prices(id, { currency: 'USD' })).prices.estimate).toMatchObject({ price: 127.75 });
  });

  it('the perfume\'s version tells the other strength: an eau de toilette is not stored under the parfum', async () => {
    const id = catalog.upsertItem({ path: 'Dior/Strong', mediaKey: null, image: null, name: 'Strong', brand: 'Dior', variant: 'Parfum', year: 2020, gender: null, rating: null, votes: null });
    pages.eu['Dior/Strong'] = offersPage(
      offer('douglas.de', '150.00', '100 ml', 'dior-strong-parfum', '€'), offer('flaconi.de', '152.00', '100 ml', 'dior-strong-parfum-100-ml', '€'),
      offer('notino.de', '96.00', '100 ml', 'dior-strong-eau-de-toilette', '€'),
    );
    expect((await service.prices(id, { currency: 'EUR' })).prices.estimate).toMatchObject({ price: 151, low: 150, shops: 2 });
    expect(priceBook.held(id, 'eu')!.offers!.map((o) => o.shop)).toEqual(['douglas.de', 'flaconi.de']);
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
