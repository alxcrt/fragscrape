import Database from 'better-sqlite3';

// The same service standing in the EU: it sees the EU's shops by itself, and reaches the US's through a proxy.
// Nothing in it may take for granted which market is which.
process.env.OFFERS_HOME_MARKET = 'eu';
process.env.OFFERS_US_PROXY = 'http://us-proxy.example:3128';
delete process.env.OFFERS_EU_PROXY;

const mem = new Database(':memory:');
jest.mock('../../src/database/database', () => ({
  __esModule: true,
  default: { getDb: () => mem, getPerfumeByUrlAnyAge: () => ({ ageSeconds: 0, perfume: {} }), savePerfume: () => undefined },
}));
jest.mock('../../src/catalog/imageWorkerClient', () => ({ matteInWorker: async () => null, sealInWorker: async () => null, stopImageWorker: () => undefined }));

import * as catalog from '../../src/catalog/catalog';
import * as service from '../../src/catalog/service';
import * as priceBook from '../../src/catalog/prices';
import { transport, PageRequest, WayError } from '../../src/catalog/upstream';

const realGet = transport.get;
let asked: Array<{ proxy: string | undefined; path: string }>;
let pages: { direct: Record<string, string>; proxied: Record<string, string | Error> };

const offer = (shop: string, price: string, size: string, sign: string) => `<div class="col"><a href="https://www.awin1.com/cread.php?url=${encodeURIComponent(`https://www.${shop}/dior-home-eau-de-toilette.html`)}" class="card">
  <img class="prog_img" alt="${shop}"><div class="price pblue bold"><span class="price-split"><span class="price-int">${price.split('.')[0]}</span><span class="price-sup">${price.split('.')[1]}<span class="price-cur">${sign}</span></span></span> <span class="label_a small">${size}</span></div></a></div>`;
const offersPage = (...offers: string[]) => `<html><body><div class="prices-header-actions"></div>${offers.length ? `<div class="prices-grid">${offers.join('')}</div>` : 'No offers found'}</body></html>`;
const euShops = offersPage(offer('douglas.de', '96.00', '100 ml', '€'), offer('flaconi.de', '104.00', '100 ml', '€'));
const usShops = offersPage(offer('sephora.com', '135.00', '100 ml', '$'), offer('macys.com', '125.00', '3.4 oz', ''));
const ratesFile = `<Cube><Cube time='2026-12-01'><Cube currency='USD' rate='1.2500'/>${
  'RON JPY BGN CZK DKK GBP HUF PLN SEK CHF ISK NOK TRY AUD BRL CAD CNY HKD IDR'.split(' ').map((c) => `<Cube currency='${c}' rate='2'/>`).join('')}</Cube></Cube>`;
const entry = (name: string) => catalog.upsertItem({ path: `Dior/${name}`, mediaKey: null, image: null, name, brand: 'Dior', variant: null, year: 2015, gender: null, rating: null, votes: null });

beforeAll(() => {
  // Offers stored by the release before there were markets: this server's own readings
  mem.exec("CREATE TABLE price_offers (id INTEGER PRIMARY KEY, offers TEXT, fetched_at INTEGER, tried_at INTEGER NOT NULL DEFAULT 0)");
  mem.prepare('INSERT INTO price_offers (id, offers, fetched_at) VALUES (777, ?, 1000)').run(JSON.stringify([{ shop: 'douglas.de', ml: 100, price: 90, currency: 'EUR', link: null }]));
  catalog.initCatalog();
  service.takeOverOldOffers();
  transport.noGap = true;
});
beforeEach(() => {
  asked = []; pages = { direct: {}, proxied: {} }; service.forgetQueuedOffers();
  for (const table of ['upstream_requests', 'upstream_state', 'exchange_rates']) mem.prepare(`DELETE FROM ${table}`).run();
  transport.get = async (url: string, request?: PageRequest) => {
    if (url.includes('ecb.europa.eu')) return { status: 200, body: ratesFile, redirect: '' };
    const path = url.match(/\/Perfumes\/([^?]+)\/prices\?/)?.[1] ?? '';
    asked.push({ proxy: request?.proxy, path });
    const answer = (request?.proxy ? pages.proxied : pages.direct)[path];
    if (answer instanceof Error) throw answer;
    return answer === undefined ? { status: 404, body: '', redirect: '' } : { status: 200, body: answer, redirect: '' };
  };
});
afterAll(() => { transport.get = realGet; transport.noGap = false; });

describe('a server whose own market is the EU', () => {
  it('reads the EU\'s shops by itself and the US\'s through the proxy', async () => {
    const id = entry('Home');
    pages.direct['Dior/Home'] = euShops;
    pages.proxied['Dior/Home'] = usShops;
    expect((await service.prices(id, { currency: 'EUR' })).prices).toMatchObject({ market: 'eu', currency: 'EUR', estimate: { price: 100, shops: 2 } });
    expect(asked).toEqual([{ proxy: undefined, path: 'Dior/Home' }]);
    // An unsigned price read as the US shops' is in dollars
    expect((await service.prices(id, { currency: 'USD' })).prices).toMatchObject({ market: 'us', currency: 'USD', estimate: { price: 130, shops: 2 } });
    expect(asked[1]).toEqual({ proxy: 'http://us-proxy.example:3128', path: 'Dior/Home' });
  });

  it('answers a request that names neither currency nor market from its own market, in euros', async () => {
    const id = entry('Plain');
    pages.direct['Dior/Plain'] = euShops;
    expect((await service.prices(id, {})).prices).toMatchObject({ market: 'eu', currency: 'EUR', estimate: { price: 100 } });
    expect(asked).toEqual([{ proxy: undefined, path: 'Dior/Plain' }]);
  });

  it('took over the offers stored before as its own market\'s', () => {
    expect(priceBook.held(777, 'eu')).toMatchObject({ offers: [{ shop: 'douglas.de', price: 90 }], seenAt: 1000 });
    expect(priceBook.held(777, 'us')).toBeNull();
  });

  it('says which markets can be asked, and when the way to one rests', async () => {
    expect(service.priceMarkets()).toEqual({ eu: 'open', us: 'open' });
    const id = entry('Down');
    pages.proxied['Dior/Down'] = new WayError('request failed: curl: (7) Failed to connect');
    expect(await service.prices(id, { currency: 'USD' })).toMatchObject({ complete: false });
    expect(service.priceMarkets()).toEqual({ eu: 'open', us: 'resting' });
  });
});
