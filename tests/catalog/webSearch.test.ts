/** A perfume no shop list carries: when its prices are looked for on the web, and what the answer then says. */
import Database from 'better-sqlite3';

// A way to the EU's shops, and a key for the search: both markets' lists can be read, and the web can be asked
process.env.OFFERS_EU_PROXY = 'http://100.64.0.9:8888';
process.env.AI_GATEWAY_API_KEY = 'test-key-that-is-long-enough-0123456789';

const mem = new Database(':memory:');
jest.mock('../../src/database/database', () => ({
  __esModule: true,
  default: { getDb: () => mem, getPerfumeByUrlAnyAge: () => ({ ageSeconds: 0, perfume: {} }), savePerfume: () => undefined },
}));
jest.mock('../../src/catalog/imageWorkerClient', () => ({ matteInWorker: async () => null, sealInWorker: async () => null, stopImageWorker: () => undefined }));

import http from 'http';
import type { AddressInfo } from 'net';
import express from 'express';
import * as catalog from '../../src/catalog/catalog';
import * as service from '../../src/catalog/service';
import * as priceBook from '../../src/catalog/prices';
import * as web from '../../src/catalog/webPrices';
import * as pageReader from '../../src/catalog/webPages';
import { network, shopClient } from '../../src/catalog/webPages';
import { address } from '../../src/catalog/webDiscovery';
import type { Searched } from '../../src/catalog/webDiscovery';
import type { Market } from '../../src/catalog/markets';
import type { ApiResponse } from '../../src/types';
import { transport, PageRequest, PageResponse } from '../../src/catalog/upstream';
import { errorHandler } from '../../src/api/middleware/errorHandler';
import router from '../../src/api/routes/simple';
import logger from '../../src/utils/logger';

const realGet = transport.get;
const realShopGet = shopClient.get;
const realLookup = network.lookup;
const realFind = web.finder.leads;
const now = () => Math.floor(Date.now() / 1000);
const DAY = 24 * 60 * 60;

/** Every offers page asked for, with the market it was asked of: through the proxy is the EU */
let asked: Array<{ market: Market; path: string }>;
let pages: Record<Market, Record<string, string | PageResponse>>;
/** What the search answers, per perfume name; and every search made */
let onTheWeb: Record<string, () => Promise<Searched>>;
let searched: web.WebAsk[];

const card = (shop: string, price: string, size: string, product: string, sign: string) => `<div class="col">
  <a href="https://www.awin1.com/cread.php?awinmid=1&url=${encodeURIComponent(`https://www.${shop}/${product}.html`)}" class="card" target="_blank">
  <img src="https://img.parfumo.de/programs/20.png" class="prog_img" alt="${shop}">
  <div class="price pblue bold"><span class="price-split"><span class="price-int">${price.split('.')[0]}</span><span class="price-sup">${price.split('.')[1]}<span class="price-cur">${sign}</span></span></span> <span class="label_a small ml-0-5">${size}</span></div>
  </a></div>`;
const offersPage = (...cards: string[]) => `<html><head><title>X by Dior Preise</title></head><body><div class="prices-header-actions"></div>
  ${cards.length ? `<div class="prices-grid mt-0-5 mb-4">${cards.join('')}</div>` : 'No offers found'}</body></html>`;
const slug = (name: string) => `dior-${name.toLowerCase().replace(/ /g, '-')}-eau-de-toilette`;
/** German shops' list: 100 ml at 96 and 102.99 */
const euShops = (name: string) => offersPage(card('douglas.de', '96.00', '100 ml', slug(name), '€'), card('flaconi.de', '102.99', '100 ml', slug(name), '€'));
const usShops = (name: string) => offersPage(card('sephora.com', '135.00', '100 ml', slug(name), '$'), card('jomashop.com', '120.50', '3.4 oz', slug(name), '$'));
const ratesFile = `<Cube><Cube time='2026-12-01'><Cube currency='USD' rate='1.2500'/><Cube currency='RON' rate='5.0000'/>${
  'JPY BGN CZK DKK GBP HUF PLN SEK CHF ISK NOK TRY AUD BRL CAD CNY HKD IDR'.split(' ').map((c) => `<Cube currency='${c}' rate='2'/>`).join('')}</Cube></Cube>`;
const entry = (name: string) => catalog.upsertItem({
  path: `Dior/${name}`, mediaKey: null, image: null, name, brand: 'Dior', variant: null, year: 2015, gender: 'male', rating: 8, votes: 100,
});
/** A perfume neither market's list carries */
const unlisted = (name: string) => {
  const id = entry(name);
  pages.eu[`Dior/${name}`] = offersPage();
  pages.us[`Dior/${name}`] = offersPage();
  return id;
};
const until = async (done: () => boolean) => {
  for (let i = 0; i < 2000 && !done(); i++) await new Promise((r) => setTimeout(r, 5));
  expect(done()).toBe(true);
};

/** A synthetic product page, separate from the discovery result. */
interface BottlePage { url: string; title: string; ml: number; price: number; currency: string; stock: 'in' | 'out'; body?: string; brand?: string }
const listing = (shop: string, name: string, price: number, ml = 100, over: Partial<BottlePage> = {}): BottlePage => {
  return { url: `https://${shop}/${slug(name)}-${ml}ml`, title: `Dior ${name} Eau de Toilette ${ml} ml`, ml, price, currency: 'EUR', stock: 'in', ...over };
};
const webBodies = new Map<string, string>();
const found = (...offers: BottlePage[]): Searched => {
  for (const o of offers) webBodies.set(o.url, o.body ?? `<script type="application/ld+json">${JSON.stringify({
    '@type': 'Product', name: o.title, brand: o.brand ?? 'Dior',
    offers: { '@type': 'Offer', size: `${o.ml} ml`, price: o.price, priceCurrency: o.currency, availability: `https://schema.org/${o.stock === 'out' ? 'OutOfStock' : 'InStock'}` },
  })}</script>`);
  return { pages: new Map(), addresses: offers.map(o => address(o.url)).filter((u): u is string => !!u), searches: 1 };
};
const webRow = (id: number, market: Market = 'eu') => priceBook.held(id, market, 'search');

let warned: jest.SpyInstance;
beforeAll(() => { catalog.initCatalog(); transport.noGap = true; });
beforeEach(() => {
  asked = []; pages = { eu: {}, us: {} }; onTheWeb = {}; searched = []; webBodies.clear();
  network.lookup = async () => [{ address: '93.184.216.34', family: 4 }];
  // Shop pages are served by the same stand-in as the source's pages. A shop page it does not
  // hold cannot be reached at all (no answer), which is not a shop saying the page is gone
  shopClient.get = async (url, seconds) => {
    if (!url.endsWith('/robots.txt') && !webBodies.has(url)) throw new Error('connect ECONNREFUSED');
    return transport.get(url, { timeoutSeconds: seconds });
  };
  service.forgetFakePages(); service.forgetQueuedOffers();
  for (const table of ['upstream_requests', 'upstream_state', 'market_offers', 'web_offers', 'price_history', 'exchange_rates', 'price_offers', 'migrations']) mem.prepare(`DELETE FROM ${table}`).run();
  transport.get = async (url: string, request?: PageRequest) => {
    if (url.endsWith('/robots.txt')) return { status: 404, body: '', redirect: '' };
    if (webBodies.has(url)) return { status: 200, body: webBodies.get(url)!, redirect: '' };
    if (url.includes('ecb.europa.eu')) return { status: 200, body: ratesFile, redirect: '' };
    const path = url.match(/\/Perfumes\/([^?]+)\/prices\?/)?.[1];
    if (!path) return { status: 404, body: '', redirect: '' };
    const market: Market = request?.proxy ? 'eu' : 'us';
    asked.push({ market, path });
    const answer = pages[market][path];
    if (answer === undefined) return { status: 404, body: '', redirect: '' };
    return typeof answer === 'string' ? { status: 200, body: answer, redirect: '' } : answer;
  };
  web.finder.leads = async (ask: web.WebAsk) => {
    searched.push(ask);
    const answer = onTheWeb[ask.sold.name];
    return answer ? answer() : found();
  };
  warned = jest.spyOn(logger, 'warn').mockImplementation(() => logger);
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
  warned.mockRestore();
});
afterAll(() => { network.lookup = realLookup; transport.get = realGet; shopClient.get = realShopGet; transport.noGap = false; web.finder.leads = realFind; });

describe('a perfume no shop list carries', () => {
  it('is looked for on the web once both lists have been asked: not final at first, then what shops\' own pages ask', async () => {
    const id = unlisted('Web Only');
    onTheWeb['Web Only'] = async () => found(listing('shop-a.example', 'Web Only', 61), listing('shop-b.example', 'Web Only', 65), listing('shop-b.example', 'Web Only', 39, 50));
    const first = await service.prices(id, { currency: 'EUR' });
    // Both lists were read while the caller waited; the search is not waited for
    expect(asked).toEqual([{ market: 'eu', path: 'Dior/Web Only' }, { market: 'us', path: 'Dior/Web Only' }]);
    expect(first).toMatchObject({ complete: false, retryAfter: 45, prices: { estimate: null } });
    await until(() => !!webRow(id)?.offers);
    const second = await service.prices(id, { currency: 'EUR' });
    expect(second).toMatchObject({
      complete: true,
      prices: { id, currency: 'EUR', market: 'eu', via: 'search', listed: true, estimate: { ml: 100, price: 63, basis: 'shops', low: 61, high: 65, shops: 2 }, sizes: [{ ml: 50, price: 39 }, { ml: 100 }] },
    });
    expect(second.retryAfter).toBeUndefined();
    expect(second.prices.offers).toEqual([{ shop: 'shop-b.example', ml: 50, price: 39 }, { shop: 'shop-a.example', ml: 100, price: 61 }, { shop: 'shop-b.example', ml: 100, price: 65 }]);
    // One search, for the market asked first, by the perfume's house, name and version
    expect(searched).toEqual([{ sold: { house: 'Dior', name: 'Web Only', version: null }, market: 'eu' }]);
    // Stored: asked of nobody again, also for another size
    expect((await service.prices(id, { currency: 'EUR', ml: 50 })).prices.estimate).toMatchObject({ ml: 50, price: 39, basis: 'shops' });
    expect(searched).toHaveLength(1);
    expect(asked).toHaveLength(2);
    // What a search found is no reading of a shop list: it is not in the price history
    expect(priceBook.history(id, 'eu')).toEqual([]);
  });

  it('is looked for among the market\'s shops that fits the currency, and the amounts are that market\'s', async () => {
    const id = unlisted('Web Dollars');
    onTheWeb['Web Dollars'] = async () => found(listing('shop.example', 'Web Dollars', 80, 100, { currency: 'USD' }));
    await service.prices(id, { currency: 'USD' });
    await until(() => !!webRow(id, 'us')?.offers);
    expect(searched).toEqual([{ sold: { house: 'Dior', name: 'Web Dollars', version: null }, market: 'us' }]);
    expect(await service.prices(id, { currency: 'USD' })).toMatchObject({ complete: true, prices: { market: 'us', via: 'search', currency: 'USD', estimate: { price: 80 } } });
    // In another currency it is converted like any price: 80 USD at 1.25 USD to the euro
    expect((await service.prices(id, { currency: 'EUR', market: 'us' })).prices).toMatchObject({ market: 'us', via: 'search', currency: 'EUR', rateDay: '2026-12-01', estimate: { price: 64 } });
    expect(searched).toHaveLength(1);
  });

  it('found nowhere on the web either, has no price for good; the search is made again after a month', async () => {
    const id = unlisted('Web Nowhere');
    await service.prices(id, { currency: 'EUR' });
    await until(() => !!webRow(id)?.offers);
    const answer = await service.prices(id, { currency: 'EUR' });
    expect(answer).toMatchObject({ complete: true, prices: { estimate: null, sizes: [] } });
    expect(answer.prices.via).toBeUndefined();
    for (let i = 0; i < 5; i++) await service.prices(id, { currency: 'EUR' });
    expect(searched).toHaveLength(1);
    // Twenty-nine days on: still believed. A month on: asked again, and not final meanwhile
    mem.prepare('UPDATE market_offers SET fetched_at = ? WHERE id = ?').run(now(), id);
    mem.prepare('UPDATE web_offers SET fetched_at = ? WHERE id = ?').run(now() - 29 * DAY, id);
    expect(await service.prices(id, { currency: 'EUR' })).toMatchObject({ complete: true });
    expect(searched).toHaveLength(1);
    mem.prepare('UPDATE web_offers SET fetched_at = ? WHERE id = ?').run(now() - 31 * DAY, id);
    expect(await service.prices(id, { currency: 'EUR' })).toMatchObject({ complete: false });
    await until(() => searched.length === 2);
  });

  it('that the web shows only as a sample still has no price for its bottle', async () => {
    const id = unlisted('Web Sample');
    onTheWeb['Web Sample'] = async () => found(listing('shop.example', 'Web Sample', 9, 5));
    await service.prices(id, { currency: 'EUR' });
    await until(() => !!webRow(id)?.offers);
    const answer = await service.prices(id, { currency: 'EUR' });
    expect(answer).toMatchObject({ complete: true, prices: { estimate: null, sizes: [] } });
    expect(answer.prices.via).toBeUndefined();
    expect((await service.prices(id, { currency: 'EUR', ml: 5 })).prices.estimate).toBeNull();
  });

  it('that a shop list carries only as a sample is looked for on the web too, and the bottle found there answers', async () => {
    const id = entry('List Sample');
    pages.eu['Dior/List Sample'] = offersPage(card('douglas.de', '12.00', '5 ml', slug('List Sample'), '€'));
    pages.us['Dior/List Sample'] = offersPage();
    onTheWeb['List Sample'] = async () => found(listing('shop.example', 'List Sample', 70));
    expect(await service.prices(id, { currency: 'EUR' })).toMatchObject({ complete: false });
    await until(() => !!webRow(id)?.offers);
    expect((await service.prices(id, { currency: 'EUR' })).prices).toMatchObject({ market: 'eu', via: 'search', estimate: { ml: 100, price: 70 } });
  });

  it('keeps what a search found when a later one finds nothing: the prices are then the last ones seen', async () => {
    const id = unlisted('Web Gone');
    onTheWeb['Web Gone'] = async () => found(listing('shop.example', 'Web Gone', 70));
    await service.prices(id, { currency: 'EUR' });
    await until(() => !!webRow(id)?.offers);
    // A month on the search finds nothing
    mem.prepare('UPDATE web_offers SET fetched_at = ?, seen_at = ? WHERE id = ?').run(now() - 31 * DAY, now() - 31 * DAY, id);
    onTheWeb['Web Gone'] = async () => found();
    // What is stored answers at once, as final, and is searched for again behind the answer
    expect(await service.prices(id, { currency: 'EUR' })).toMatchObject({ complete: true, prices: { via: 'search', listed: true, estimate: { price: 70 } } });
    await until(() => searched.length === 2 && !!webRow(id)?.fresh);
    expect(await service.prices(id, { currency: 'EUR' })).toMatchObject({ complete: true, prices: { via: 'search', listed: false, estimate: { price: 70 } } });
    // Another month on (the offers were last seen two months ago) it finds nothing again: twice running, and what it once found is let go
    mem.prepare('UPDATE web_offers SET fetched_at = ?, seen_at = ? WHERE id = ?').run(now() - 31 * DAY, now() - 62 * DAY, id);
    mem.prepare('UPDATE market_offers SET fetched_at = ? WHERE id = ?').run(now(), id);
    await service.prices(id, { currency: 'EUR' });
    await until(() => searched.length === 3 && !!webRow(id)?.fresh);
    expect(webRow(id)!.offers).toEqual([]);
    const gone = await service.prices(id, { currency: 'EUR' });
    expect(gone).toMatchObject({ complete: true, prices: { estimate: null } });
    expect(gone.prices.via).toBeUndefined();
  });

  it('keeps answering with what a search found while the shop lists are being read again', async () => {
    const id = unlisted('Web While Lists');
    onTheWeb['Web While Lists'] = async () => found(listing('shop.example', 'Web While Lists', 70));
    await service.prices(id, { currency: 'EUR' });
    await until(() => !!webRow(id)?.offers);
    // Eight days on both lists are due again: read as background work by a shelf, and not final meanwhile
    mem.prepare('UPDATE market_offers SET fetched_at = ? WHERE id = ?').run(now() - 8 * DAY, id);
    const shelf = await service.shelf([{ id }], 'EUR');
    expect(shelf.prices[0]).toMatchObject({ pending: true, market: 'eu', via: 'search', estimate: { price: 70 } });
    // No second search was made for it: a list may yet give the price, and what was found is a week old
    await until(() => !!priceBook.held(id, 'eu')?.fresh);
    expect(searched).toHaveLength(1);
  });
});

describe('a search is not made', () => {
  it('for a perfume a list gives a price for, in the market asked first or in the other', async () => {
    const both = entry('Listed Here'), overseas = entry('Listed Overseas');
    pages.eu['Dior/Listed Here'] = euShops('Listed Here');
    pages.eu['Dior/Listed Overseas'] = offersPage();
    pages.us['Dior/Listed Overseas'] = usShops('Listed Overseas');
    expect(await service.prices(both, { currency: 'EUR' })).toMatchObject({ complete: true, prices: { market: 'eu', via: 'list', estimate: { price: 99.5 } } });
    expect(await service.prices(overseas, { currency: 'EUR' })).toMatchObject({ complete: true, prices: { market: 'us', via: 'list' } });
    await new Promise((r) => setTimeout(r, 30));
    expect(searched).toEqual([]);
    expect(service.offersQueued()).toBe(0);
  });

  it('while a list is still to come: only when each has been asked is the web the place to look', async () => {
    const id = entry('List To Come');
    pages.eu['Dior/List To Come'] = { status: 500, body: '', redirect: '' };
    pages.us['Dior/List To Come'] = offersPage();
    expect(await service.prices(id, { currency: 'EUR' })).toMatchObject({ complete: false });
    await new Promise((r) => setTimeout(r, 30));
    expect(searched).toEqual([]);
  });

  it('for a perfume a list still has its last prices of', async () => {
    const id = entry('Last Seen');
    pages.eu['Dior/Last Seen'] = offersPage();
    pages.us['Dior/Last Seen'] = offersPage();
    // The EU's shops listed it a month ago, and list it no longer
    priceBook.store(id, [{ shop: 'douglas.de', ml: 100, price: 90, currency: 'EUR', link: null }], 'eu');
    mem.prepare('UPDATE market_offers SET fetched_at = ?, seen_at = ? WHERE id = ?').run(now() - 30 * DAY, now() - 30 * DAY, id);
    await service.prices(id, { currency: 'EUR' });
    await until(() => !!priceBook.held(id, 'eu')?.fresh);
    expect(await service.prices(id, { currency: 'EUR' })).toMatchObject({ complete: true, prices: { market: 'eu', via: 'list', listed: false, estimate: { price: 90 } } });
    await new Promise((r) => setTimeout(r, 30));
    expect(searched).toEqual([]);
  });

  it('any more once a list carries the perfume: the list answers, whatever a search had found', async () => {
    const id = unlisted('Listed Later');
    onTheWeb['Listed Later'] = async () => found(listing('shop.example', 'Listed Later', 70));
    await service.prices(id, { currency: 'EUR' });
    await until(() => !!webRow(id)?.offers);
    expect((await service.prices(id, { currency: 'EUR' })).prices).toMatchObject({ via: 'search', estimate: { price: 70 } });
    // A week on the EU's shops list it
    mem.prepare('UPDATE market_offers SET fetched_at = ? WHERE id = ?').run(now() - 8 * DAY, id);
    pages.eu['Dior/Listed Later'] = euShops('Listed Later');
    expect((await service.prices(id, { currency: 'EUR' })).prices).toMatchObject({ market: 'eu', via: 'list', estimate: { price: 99.5 } });
    expect(searched).toHaveLength(1);
  });
});

describe('what a search found is not believed as it stands', () => {
  it('a page for another perfume the catalog knows, or one that does not name the perfume, is not kept', async () => {
    const id = unlisted('Web Twin');
    entry('Web Twin Elixir');
    onTheWeb['Web Twin'] = async () => found(
      listing('shop-a.example', 'Web Twin', 60),
      listing('shop-b.example', 'Web Twin', 95, 100, { title: 'Dior Web Twin Elixir Eau de Parfum 100 ml' }),
      listing('shop-c.example', 'Web Twin', 20, 100, { title: 'Eau de Toilette Spray 100 ml' }),
    );
    await service.prices(id, { currency: 'EUR' });
    await until(() => !!webRow(id)?.offers);
    expect(webRow(id)!.offers!.map((offer) => offer.shop)).toEqual(['shop-a.example']);
    expect((await service.prices(id, { currency: 'EUR' })).prices).toMatchObject({ via: 'search', estimate: { price: 60, shops: 1 } });
  });

  it('a page for another perfume of the same house, one the catalog knows, is not kept, though nothing in its words is odd', async () => {
    const id = unlisted('Web Alpha');
    entry('Web Beta');
    // One whose name holds this perfume's whole name, and no word for an edition: only the catalog can tell it is another
    entry('Web Alpha Noir');
    onTheWeb['Web Alpha'] = async () => found(
      listing('shop-a.example', 'Web Alpha', 60),
      listing('shop-b.example', 'Web Alpha', 20, 100, { title: 'Dior Web Beta Eau de Toilette 100 ml' }),
      listing('shop-c.example', 'Web Alpha', 75, 100, { title: 'Dior Web Alpha Noir Eau de Toilette 100 ml' }),
    );
    await service.prices(id, { currency: 'EUR' });
    await until(() => !!webRow(id)?.offers);
    expect(webRow(id)!.offers!.map((offer) => offer.shop)).toEqual(['shop-a.example']);
  });

  it('a page that names nothing but the house is not the perfume, also when the house has only this one', async () => {
    // The only perfume the catalog knows of its house: the matcher puts it first for the house's name alone.
    // Its name is one short word, which a title need not carry to be looked at: only the matcher can say no here
    const id = catalog.upsertItem({ path: 'Solitaire_Maison/Up', mediaKey: null, image: null, name: 'Up', brand: 'Solitaire Maison', variant: null, year: 2020, gender: 'unisex', rating: 8, votes: 100 });
    pages.eu['Solitaire_Maison/Up'] = offersPage();
    pages.us['Solitaire_Maison/Up'] = offersPage();
    onTheWeb['Up'] = async () => found(
      { url: 'https://shop-a.example/solitaire-maison', title: 'Solitaire Maison Eau de Parfum 100 ml', ml: 100, price: 44, currency: 'EUR', brand: 'Solitaire Maison', stock: 'in' },
      { url: 'https://shop-b.example/solitaire-maison-up', title: 'Solitaire Maison Up Eau de Parfum 100 ml', ml: 100, price: 48, currency: 'EUR', brand: 'Solitaire Maison', stock: 'in' },
    );
    await service.prices(id, { currency: 'EUR' });
    await until(() => !!webRow(id)?.offers);
    expect(webRow(id)!.offers!.map((offer) => offer.shop)).toEqual(['shop-b.example']);
  });

  it('when nothing of it holds, the perfume has no price', async () => {
    const id = unlisted('Web Unsure');
    onTheWeb['Web Unsure'] = async () => {
      const unread = listing('other.example', 'Web Unsure', 55);
      const answer = found(listing('ebay.de', 'Web Unsure', 150, 100), listing('shop.example', 'Web Unsure', 60, 100, { stock: 'out' }), unread);
      // The third offer names a page the search never handed back
      answer.addresses = answer.addresses.filter(u => u !== unread.url);
      return answer;
    };
    await service.prices(id, { currency: 'EUR' });
    await until(() => !!webRow(id)?.offers);
    expect(webRow(id)!.offers).toEqual([]);
    expect(await service.prices(id, { currency: 'EUR' })).toMatchObject({ complete: true, prices: { estimate: null } });
  });
});

describe('offers of one shop on several of its pages', () => {
  it('are stored once per size and price when its storefronts agree: the first is the link', async () => {
    const name = 'Web One Shop';
    const id = unlisted(name);
    onTheWeb[name] = async () => found(
      listing('www.dior.example', name, 198, 50, { url: 'https://www.dior.example/de_de/one-shop-C1.html' }),
      listing('www.dior.example', name, 198, 50, { url: 'https://www.dior.example/fr_fr/one-shop-C1.html' }),
      listing('other.example', name, 190, 50),
    );
    await service.prices(id, { currency: 'EUR' });
    await until(() => !!webRow(id)?.offers);
    expect(webRow(id)!.offers!.map((offer) => `${offer.shop} ${offer.ml} ${offer.price}`)).toEqual(['dior.example/de_de 50 198', 'other.example 50 190']);
  });
});

describe('a search that cannot be made or fails', () => {
  it('for a reason of its own: "no price" stands meanwhile, and it is tried again a day on, then two, then four', async () => {
    const id = unlisted('Web Failing');
    onTheWeb['Web Failing'] = async () => { throw Object.assign(new Error('No object generated: response did not match schema.'), { name: 'AI_NoObjectGeneratedError' }); };
    // While the search is under way the answer is not final
    expect(await service.prices(id, { currency: 'EUR' })).toMatchObject({ complete: false, retryAfter: 45 });
    await until(() => webRow(id)?.failures === 1);
    expect(warned.mock.calls[0][0]).toMatch(/web search for the eu price of perfume \d+ failed: AI_NoObjectGeneratedError$/);
    // It failed: nobody is kept waiting a day for it. The answer is final, and no search is made before its time
    const first = await service.prices(id, { currency: 'EUR' });
    expect(first).toMatchObject({ complete: true, prices: { estimate: null } });
    expect(first.retryAfter).toBeUndefined();
    expect(webRow(id)!.retryIn).toBeGreaterThan(DAY - 10);
    expect(service.offersQueued()).toBe(0);
    expect(searched).toHaveLength(1);
    // A day on it is tried again when the price is asked for (not final while it runs), and fails: two days until the next
    mem.prepare('UPDATE web_offers SET tried_at = ? WHERE id = ?').run(now() - DAY - 1, id);
    expect(await service.prices(id, { currency: 'EUR' })).toMatchObject({ complete: false, retryAfter: 45 });
    await until(() => webRow(id)?.failures === 2);
    expect(await service.prices(id, { currency: 'EUR' })).toMatchObject({ complete: true });
    expect(webRow(id)!.retryIn).toBeGreaterThan(2 * DAY - 10);
    // Two days on, the third failure: four days until the next
    mem.prepare('UPDATE web_offers SET tried_at = ? WHERE id = ?').run(now() - 2 * DAY - 1, id);
    await service.prices(id, { currency: 'EUR' });
    await until(() => webRow(id)?.failures === 3);
    expect(await service.prices(id, { currency: 'EUR' })).toMatchObject({ complete: true, prices: { estimate: null } });
    expect(webRow(id)!.retryIn).toBeGreaterThan(4 * DAY - 10);
    expect(searched).toHaveLength(3);
    // ...and one that works at last gives the price
    onTheWeb['Web Failing'] = async () => found(listing('shop.example', 'Web Failing', 70));
    mem.prepare('UPDATE web_offers SET tried_at = ? WHERE id = ?').run(now() - 4 * DAY - 1, id);
    await service.prices(id, { currency: 'EUR' });
    await until(() => !!webRow(id)?.offers?.length);
    expect((await service.prices(id, { currency: 'EUR' })).prices).toMatchObject({ via: 'search', estimate: { price: 70 } });
  });

  it('whose tool says it failed, or in which the model never searched, is never stored as "the web has none"', async () => {
    const toolDown = unlisted('Web Tool Down'), unsearched = unlisted('Web Unsearched');
    onTheWeb['Web Tool Down'] = async () => { throw new web.SearchFailed('rate_limit', 429); };
    onTheWeb['Web Unsearched'] = async () => { throw new Error('the model answered without searching'); };
    // The model's own failure is that one search's: remembered as failed, never as "none"
    await service.prices(unsearched, { currency: 'EUR' });
    await until(() => webRow(unsearched)?.failures === 1);
    expect(webRow(unsearched)).toMatchObject({ offers: null, failures: 1 });
    // The tool's failure rests every search: nothing at all is stored for the perfume
    await service.prices(toolDown, { currency: 'EUR' });
    await until(() => service.priceSearch() === 'resting');
    expect(webRow(toolDown)).toBeNull();
    expect(searched.map((ask) => ask.sold.name)).toEqual(['Web Unsearched', 'Web Tool Down']);
  });

  it('while every search rests for hours: "no price" stands, the perfume stays queued, and it is searched for when the rest is over', async () => {
    jest.useFakeTimers({ doNotFake: ['nextTick', 'setImmediate', 'queueMicrotask'] });
    try {
      const id = unlisted('Web Long Rest');
      onTheWeb['Web Long Rest'] = async () => found(listing('shop.example', 'Web Long Rest', 70));
      priceBook.store(id, [], 'eu');
      priceBook.store(id, [], 'us');
      // The gateway has refused for the third time running: forty minutes of rest
      mem.prepare("INSERT OR REPLACE INTO upstream_state (key, value) VALUES ('price-search:paused_until', ?)").run(String(Date.now() + 40 * 60 * 1000));
      const answer = await service.prices(id, { currency: 'EUR' });
      expect(answer).toMatchObject({ complete: true, prices: { estimate: null } });
      expect(answer.retryAfter).toBeUndefined();
      expect(service.offersQueued()).toBe(1);
      await jest.advanceTimersByTimeAsync(39 * 60 * 1000);
      expect(searched).toEqual([]);
      await jest.advanceTimersByTimeAsync(2 * 60 * 1000);
      expect(searched).toHaveLength(1);
      expect((await service.prices(id, { currency: 'EUR' })).prices).toMatchObject({ via: 'search', estimate: { price: 70 } });
    } finally {
      jest.useRealTimers();
    }
  });

  it('that waits its turn is not made when a shop list has come to carry the perfume meanwhile', async () => {
    jest.useFakeTimers({ doNotFake: ['nextTick', 'setImmediate', 'queueMicrotask'] });
    try {
      const id = unlisted('Web Then Listed');
      priceBook.store(id, [], 'eu');
      priceBook.store(id, [], 'us');
      // The budget of ten minutes is used up: the search waits
      const fill = mem.prepare('INSERT INTO upstream_requests (source, at) VALUES (?, ?)');
      for (let i = 0; i < 6; i++) fill.run('price-search', now() - 9 * 60);
      await service.prices(id, { currency: 'EUR' });
      await jest.advanceTimersByTimeAsync(0);
      expect(service.offersQueued()).toBe(1);
      // Meanwhile the US shops' list has it
      priceBook.store(id, [{ shop: 'sephora.com', ml: 100, price: 135, currency: 'USD', link: null }], 'us');
      await jest.advanceTimersByTimeAsync(2 * 60 * 1000);
      expect(service.offersQueued()).toBe(0);
      expect(searched).toEqual([]);
      expect(webRow(id)).toBeNull();
    } finally {
      jest.useRealTimers();
    }
  });

  it('because the search is refused: nothing is counted against the perfume, the answer says when to ask again, and the search is made by itself once the rest is over', async () => {
    jest.useFakeTimers({ doNotFake: ['nextTick', 'setImmediate', 'queueMicrotask'] });
    try {
      const id = unlisted('Web Refused');
      let refused = true;
      onTheWeb['Web Refused'] = async () => {
        if (refused) throw Object.assign(new Error('Insufficient credit'), { name: 'GatewayError', statusCode: 402 });
        return found(listing('shop.example', 'Web Refused', 70));
      };
      await service.prices(id, { currency: 'EUR' });
      await jest.advanceTimersByTimeAsync(0);
      expect(searched).toHaveLength(1);
      expect(webRow(id)).toBeNull();
      expect(service.priceSearch()).toBe('resting');
      const meanwhile = await service.prices(id, { currency: 'EUR' });
      expect(meanwhile.complete).toBe(false);
      expect(meanwhile.retryAfter).toBeGreaterThan(9 * 60);
      expect(meanwhile.retryAfter).toBeLessThanOrEqual(10 * 60);
      // While it rests the queue looks every minute and asks nothing
      await jest.advanceTimersByTimeAsync(9 * 60 * 1000);
      expect(searched).toHaveLength(1);
      expect(service.offersQueued()).toBe(1);
      refused = false;
      await jest.advanceTimersByTimeAsync(2 * 60 * 1000);
      expect(searched).toHaveLength(2);
      expect(service.priceSearch()).toBe('open');
      expect(await service.prices(id, { currency: 'EUR' })).toMatchObject({ complete: true, prices: { via: 'search', estimate: { price: 70 } } });
      expect(service.offersQueued()).toBe(0);
    } finally {
      jest.useRealTimers();
    }
  });

  it('while the database is held by another connection: the first search that finds it so stops the rest, nothing is marked as failed, and they are made once it is free', async () => {
    jest.useFakeTimers({ doNotFake: ['nextTick', 'setImmediate', 'queueMicrotask'] });
    const locked = Object.assign(new Error('database is locked'), { code: 'SQLITE_BUSY' });
    let held = false;
    let writes = 0;
    const prepare = mem.prepare.bind(mem);
    const statements = jest.spyOn(mem, 'prepare').mockImplementation(((sql: string) => {
      if (held && /^\s*INSERT INTO upstream_requests/.test(sql)) { writes += 1; throw locked; }
      return prepare(sql);
    }) as typeof mem.prepare);
    try {
      const one = unlisted('Web Locked One'), two = unlisted('Web Locked Two');
      onTheWeb['Web Locked One'] = async () => found(listing('shop.example', 'Web Locked One', 70));
      onTheWeb['Web Locked Two'] = async () => found(listing('shop.example', 'Web Locked Two', 80));
      // Both lists of both perfumes are read and stored first; then the lock is taken, and the searches are due
      for (const id of [one, two]) { priceBook.store(id, [], 'eu'); priceBook.store(id, [], 'us'); }
      await priceBook.refreshRates();
      held = true;
      expect(await service.prices(one, { currency: 'EUR' })).toMatchObject({ complete: false });
      expect(await service.prices(two, { currency: 'EUR' })).toMatchObject({ complete: false });
      await jest.advanceTimersByTimeAsync(0);
      // One write was tried for the two searches that wait: the second did not wait on the lock as well
      expect(writes).toBe(1);
      expect(searched).toEqual([]);
      expect(webRow(one)).toBeNull();
      expect(warned).not.toHaveBeenCalled();
      expect(service.offersQueued()).toBe(2);
      held = false;
      await jest.advanceTimersByTimeAsync(61 * 1000);
      expect(searched).toHaveLength(2);
      expect((await service.prices(one, { currency: 'EUR' })).prices).toMatchObject({ via: 'search', estimate: { price: 70 } });
      expect((await service.prices(two, { currency: 'EUR' })).prices).toMatchObject({ via: 'search', estimate: { price: 80 } });
    } finally {
      statements.mockRestore();
      jest.useRealTimers();
    }
  });

  it('for a perfume that has left the catalog while it waited: it is let go quietly', async () => {
    jest.useFakeTimers({ doNotFake: ['nextTick', 'setImmediate', 'queueMicrotask'] });
    try {
      const id = unlisted('Web Gone From Catalog');
      priceBook.store(id, [], 'eu');
      priceBook.store(id, [], 'us');
      // The budget of ten minutes is used up: the search waits
      const fill = mem.prepare('INSERT INTO upstream_requests (source, at) VALUES (?, ?)');
      for (let i = 0; i < 6; i++) fill.run('price-search', now() - 9 * 60);
      await service.prices(id, { currency: 'EUR' });
      await jest.advanceTimersByTimeAsync(0);
      expect(service.offersQueued()).toBe(1);
      mem.prepare('DELETE FROM catalog WHERE id = ?').run(id);
      await jest.advanceTimersByTimeAsync(2 * 60 * 1000);
      expect(service.offersQueued()).toBe(0);
      expect(searched).toEqual([]);
      expect(warned).not.toHaveBeenCalled();
    } finally {
      jest.useRealTimers();
    }
  });

  it('beyond two hundred that wait for a market: more are not taken until some are done', async () => {
    const { slow, letGo } = heldBack();
    web.finder.leads = async (ask: web.WebAsk) => { searched.push(ask); await slow; return found(); };
    const ids: number[] = [];
    for (let i = 0; i < 205; i++) {
      const id = entry(`Web Many ${i}`);
      priceBook.store(id, [], 'eu');
      priceBook.store(id, [], 'us');
      ids.push(id);
    }
    const answers = [];
    for (const id of ids) answers.push(await service.prices(id, { currency: 'EUR' }, false));
    expect(service.offersQueued()).toBe(200);
    // One that was not taken has no search coming: its answer does not ask to be asked again
    expect(answers.slice(201).map((answer) => [answer.complete, answer.retryAfter])).toEqual(Array(4).fill([true, undefined]));
    letGo();
  });

  it('that waits in line says when to ask again by its place, and far back the answer is final for now: asking soon would change nothing', async () => {
    const { slow, letGo } = heldBack();
    web.finder.leads = async (ask: web.WebAsk) => { searched.push(ask); await slow; return found(); };
    const answers = [];
    for (let i = 0; i < 9; i++) {
      const id = entry(`Web Line ${i}`);
      priceBook.store(id, [], 'eu');
      priceBook.store(id, [], 'us');
      answers.push(await service.prices(id, { currency: 'EUR' }, false));
    }
    // The first is being searched for. Six can be searched for within ten minutes, each a search further off than the one before
    expect(answers.map((answer) => [answer.complete, answer.retryAfter])).toEqual([
      [false, 45], [false, 90], [false, 135], [false, 180], [false, 225], [false, 270], [true, undefined], [true, undefined], [true, undefined],
    ]);
    // ...and the three at the back wait all the same
    expect(service.offersQueued()).toBe(9);
    letGo();
  });

  it('because six were made in the last ten minutes: it waits its turn, and the answer says how long', async () => {
    const id = unlisted('Web Waiting');
    const fill = mem.prepare('INSERT INTO upstream_requests (source, at) VALUES (?, ?)');
    for (let i = 0; i < 6; i++) fill.run('price-search', now() - 60);
    const answer = await service.prices(id, { currency: 'EUR' });
    expect(answer.complete).toBe(false);
    expect(answer.retryAfter).toBeGreaterThan(8 * 60);
    expect(answer.retryAfter).toBeLessThanOrEqual(9 * 60);
    await new Promise((r) => setTimeout(r, 30));
    expect(searched).toEqual([]);
    expect(service.offersQueued()).toBe(1);
    expect(service.priceSearch()).toBe('resting');
  });
});

describe('a shelf and the API', () => {
  let server: http.Server;
  let base: string;
  beforeAll(async () => {
    server = express().use(express.json()).use('/api', router).use(errorHandler).listen(0);
    await new Promise((resolve) => server.once('listening', resolve));
    base = `http://127.0.0.1:${(server.address() as AddressInfo).port}`;
  });
  afterAll(async () => { await new Promise((resolve) => server.close(resolve)); });

  it('a perfume being searched for is pending on a shelf, with when to ask again, and then answers like any other', async () => {
    const id = unlisted('Web Shelf'), listed = entry('Shelf Listed');
    pages.eu['Dior/Shelf Listed'] = euShops('Shelf Listed');
    const { slow, letGo } = heldBack();
    onTheWeb['Web Shelf'] = async () => { await slow; return found(listing('shop.example', 'Web Shelf', 70)); };
    const ask = async () => {
      const res = await fetch(`${base}/api/prices`, { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify({ items: [{ id }, { id: listed }], currency: 'EUR' }) });
      return await res.json() as ApiResponse<Array<priceBook.Prices & { pending?: true }>>;
    };
    // A shelf waits for nothing: the EU's lists are read first
    expect((await ask()).data).toMatchObject([{ id, pending: true }, { id: listed, pending: true }]);
    await until(() => !!priceBook.held(id, 'eu')?.offers && !!priceBook.held(listed, 'eu')?.offers);
    // ...then the US shops' list of the one the EU's shops do not carry
    expect((await ask()).data).toMatchObject([{ id, pending: true }, { id: listed, market: 'eu', via: 'list' }]);
    await until(() => !!priceBook.held(id, 'us')?.offers);
    expect(searched).toEqual([]);
    // ...and only then the web: pending while the search runs, with when to ask again
    const third = await ask();
    expect(third.data).toMatchObject([{ id, pending: true, estimate: null }, { id: listed, via: 'list' }]);
    expect(third).toMatchObject({ incomplete: true, retryAfter: 60 });
    await until(() => searched.length === 1);
    letGo();
    await until(() => !!webRow(id)?.offers);
    const fourth = await ask();
    expect(fourth.data).toMatchObject([{ id, market: 'eu', via: 'search', estimate: { price: 70, basis: 'shops', shops: 1 } }, { id: listed, via: 'list' }]);
    expect(fourth.data?.[0].pending).toBeUndefined();
    expect(fourth.incomplete).toBeUndefined();
    // One perfume asked for by itself says the same
    const one = await (await fetch(`${base}/api/perfumes/${id}/prices?currency=EUR`)).json() as ApiResponse<priceBook.Prices>;
    expect(one).toMatchObject({ success: true, data: { via: 'search', market: 'eu', listed: true } });
    expect(one.incomplete).toBeUndefined();
  });

  it('asked for by itself while the search runs: not final, to be asked again in 45 seconds', async () => {
    const id = unlisted('Web Single');
    const { slow, letGo } = heldBack();
    onTheWeb['Web Single'] = async () => { await slow; return found(listing('shop.example', 'Web Single', 70)); };
    const first = await (await fetch(`${base}/api/perfumes/${id}/prices?currency=EUR`)).json() as ApiResponse<priceBook.Prices>;
    expect(first).toMatchObject({ incomplete: true, retryAfter: 45, data: { estimate: null } });
    // Asked again while it runs: still one search
    await fetch(`${base}/api/perfumes/${id}/prices?currency=EUR`);
    await new Promise((r) => setTimeout(r, 20));
    expect(searched).toHaveLength(1);
    letGo();
    await until(() => !!webRow(id)?.offers);
  });
});

describe('unread web pages', () => {
  it.each(['wall', 'unreachable', 'ambiguous', 'disallowed'])('stores %s as unread rather than a month of none', async kind => {
    const name = `Web Unread ${kind}`;
    const id = unlisted(name);
    onTheWeb[name] = async () => {
      const p = listing('shop.example', name, 70);
      if (kind === 'wall') p.body = '<html>Shop protection</html>';
      if (kind === 'ambiguous') p.body = `<script type="application/ld+json">${JSON.stringify({ '@type': 'Product', name: p.title, brand: 'Dior', offers: [{ '@type': 'Offer', size: '100 ml', price: 60, priceCurrency: 'EUR', availability: 'InStock' }, { '@type': 'Offer', size: '100 ml', price: 70, priceCurrency: 'EUR', availability: 'InStock' }] })}</script>`;
      const result = found(p);
      if (kind === 'unreachable') webBodies.delete(p.url);
      if (kind === 'disallowed') {
        const get = transport.get;
        transport.get = async (url, request) => url.endsWith('/robots.txt') ? { status: 200, body: 'User-agent: *\nDisallow: /', redirect: '' } : get(url, request);
      }
      return result;
    };
    await service.prices(id, { currency: 'EUR' });
    await until(() => webRow(id)?.failures === 1);
    expect(webRow(id)).toMatchObject({ offers: null, at: null });
    expect((await service.prices(id, { currency: 'EUR' })).prices.estimate).toBeNull();
  });
});

describe('a shop page the shop says is gone', () => {
  it('lets no claim of the model price it, and the reading is final: the web has none', async () => {
    const name = 'Web Gone Page';
    const id = unlisted(name);
    onTheWeb[name] = async () => {
      const bottles = ['gone-a.com', 'gone-b.co.uk'].map((host, i) => listing(host, name, 70 + i * 4));
      const result = found(...bottles);
      result.pages = new Map(bottles.map(o => [o.url, [{ title: o.title, snippet: `${o.ml} ml ${o.price},00 €` }]]));
      for (const bottle of bottles) webBodies.delete(bottle.url);
      const get = transport.get;
      shopClient.get = async (url) => (url.endsWith('/robots.txt') ? get(url) : { status: 404, body: '', redirect: '' });
      return result;
    };
    await service.prices(id, { currency: 'EUR' });
    await until(() => !!webRow(id)?.offers);
    expect(webRow(id)).toMatchObject({ offers: [], failures: 0 });
    expect((await service.prices(id, { currency: 'EUR' })).prices.estimate).toBeNull();
  });
});

describe('search claims when pages cannot be read', () => {
  const claimed = (name: string, ...hosts: string[]): Searched => {
    const bottles = hosts.map((host, i) => listing(host, name, 70 + i * 4));
    const result = found(...bottles);
    for (const bottle of bottles) webBodies.delete(bottle.url);
    result.pages = new Map(bottles.map(o => [o.url, [{ title: o.title, snippet: `${o.ml} ml ${o.price},00 €` }]]));
    return result;
  };
  it('stores agreeing claims, labels the estimate, converts and scales it, and expires the offers at seven days', async () => {
    const name = 'Web Claimed';
    const id = unlisted(name);
    onTheWeb[name] = async () => claimed(name, 'claim-a.com', 'claim-b.co.uk');
    await service.prices(id, { currency: 'EUR' });
    await service.offersIdle();
    expect(webRow(id)?.offers).toEqual([
      expect.objectContaining({ price: 70, verified: false }), expect.objectContaining({ price: 74, verified: false }),
    ]);
    const reply = await service.prices(id, { currency: 'EUR' });
    expect(reply).toMatchObject({ complete: true, prices: { via: 'search', verified: false, estimate: { price: 72, ml: 100, shops: 2 } } });
    expect((await service.prices(id, { currency: 'USD', market: 'eu', ml: 50 })).prices).toMatchObject({ verified: false, estimate: { basis: 'scaled', ml: 50 } });
    expect(priceBook.history(id, 'eu')).toEqual([]);
    mem.prepare('UPDATE web_offers SET seen_at = ?, fetched_at = ? WHERE id = ?').run(now() - 6 * DAY, now() - 6 * DAY, id);
    expect(webRow(id)).toMatchObject({ fresh: true, offers: expect.any(Array) });
    mem.prepare('UPDATE web_offers SET seen_at = ?, fetched_at = ? WHERE id = ?').run(now() - 7 * DAY, now() - 7 * DAY, id);
    expect(webRow(id)).toMatchObject({ fresh: false, due: true, offers: null });
    onTheWeb[name] = async () => found();
    expect((await service.prices(id, { currency: 'EUR' })).prices.estimate).toBeNull();
  });
  it('does not renew the lifetime of claims after an unread or empty reading', async () => {
    const name = 'Web Claim Expiry';
    const id = unlisted(name);
    onTheWeb[name] = async () => claimed(name, 'expiry-a.com', 'expiry-b.com');
    await service.prices(id, { currency: 'EUR' });
    await service.offersIdle();
    mem.prepare('UPDATE web_offers SET seen_at = ?, fetched_at = ? WHERE id = ?').run(now() - 8 * DAY, now() - 8 * DAY, id);
    priceBook.storeUnread(id, 'eu', 'search');
    priceBook.store(id, [], 'eu', 'search');
    expect(webRow(id)).toMatchObject({ offers: null, fresh: false });
  });
  it('returns only verified records when a shop page later supplies one', async () => {
    const name = 'Web Claim Replaced';
    const id = unlisted(name);
    onTheWeb[name] = async () => claimed(name, 'replace-a.com', 'replace-b.com');
    await service.prices(id, { currency: 'EUR' });
    await service.offersIdle();
    mem.prepare('UPDATE web_offers SET seen_at = ?, fetched_at = ? WHERE id = ?').run(now() - 8 * DAY, now() - 8 * DAY, id);
    onTheWeb[name] = async () => {
      const result = claimed(name, 'replace-a.com', 'replace-b.com');
      const record = found(listing('readable.com', name, 95));
      return { ...result, addresses: [...result.addresses, ...record.addresses] };
    };
    await service.prices(id, { currency: 'EUR' });
    await service.offersIdle();
    const reply = (await service.prices(id, { currency: 'EUR' })).prices;
    expect(reply.estimate?.price).toBe(95);
    expect(reply).not.toHaveProperty('verified');
    expect(webRow(id)?.offers).toEqual([expect.objectContaining({ price: 95, shop: 'readable.com' })]);
    expect(webRow(id)?.offers?.[0]).not.toHaveProperty('verified');
  });
  it.each(['out of stock', 'another perfume', 'another currency', 'ambiguous', 'no records'])('never substitutes a claim for an answered page with %s', async why => {
    const name = `Web Claim Refused ${why}`;
    const id = unlisted(name);
    onTheWeb[name] = async () => {
      const result = claimed(name, 'refused-a.com', 'refused-b.com');
      const o = listing('refused-a.com', name, 70, 100, {
        stock: why === 'out of stock' ? 'out' : 'in',
        currency: why === 'another currency' ? 'XYZ' : 'EUR',
        title: why === 'another perfume' ? 'Dior Other Eau de Toilette 100 ml' : `Dior ${name} Eau de Toilette 100 ml`,
      });
      if (why === 'no records') o.body = '<html>Unavailable product</html>';
      if (why === 'ambiguous') o.body = `<script type="application/ld+json">${JSON.stringify({ '@type': 'Product', name: o.title, brand: 'Dior', offers: { '@type': 'Offer', size: '100 ml', price: 70, priceCurrency: 'EUR' } })}</script>`;
      found(o);
      return result;
    };
    await service.prices(id, { currency: 'EUR' });
    await service.offersIdle();
    expect((await service.prices(id, { currency: 'EUR' })).prices.estimate).toBeNull();
    expect(webRow(id)?.failures).toBe(1);
  });
  it('keeps the reading unread when one shop alone makes a claim', async () => {
    const name = 'Web Claim Alone';
    const id = unlisted(name);
    onTheWeb[name] = async () => claimed(name, 'lonely.com');
    await service.prices(id, { currency: 'EUR' });
    await service.offersIdle();
    expect(webRow(id)).toMatchObject({ offers: null, failures: 1 });
  });
});

it.each(['gone', 'answered'] as const)('a redirected %s answer overrides another unread nomination of its final address', async status => {
  const alias = 'https://alias.example/sauvage', final = 'https://final.example/sauvage', other = 'https://other.example/sauvage';
  web.finder.leads = async () => ({ addresses: [alias, final, other], pages: new Map([final, other].map(url => [url, [{ title: 'Dior Sauvage Eau de Parfum', snippet: '100 ml 90 EUR' }]])) });
  const read = jest.spyOn(pageReader, 'readPages').mockResolvedValue([
    status === 'gone' ? { status, address: final } : { status, address: final, html: '<html>No records</html>' },
    { status: 'unread', address: final }, { status: 'unread', address: other },
  ]);
  try {
    expect(await web.search({ sold: { house: 'Dior', name: 'Sauvage', version: 'Eau de Parfum' }, market: 'eu', names: () => true, knowsHouse: () => false })).toMatchObject({ status: 'unread' });
  } finally { read.mockRestore(); }
});

it('stores a GBP house snippet and answers its converted price with the live rate day', async () => {
  const name = 'Web Foreign House';
  const id = unlisted(name);
  await priceBook.refreshRates();
  mem.prepare("UPDATE exchange_rates SET rates = json_set(rates, '$.GBP', 0.83543)").run();
  onTheWeb[name] = async () => {
    const url = `https://dior.co.uk/${slug(name)}`;
    return { addresses: [url], pages: new Map([[url, [{ title: `Dior ${name} Eau de Toilette 30 ml`, snippet: '30 ml 25 GBP' }]]]) };
  };
  await service.prices(id, { currency: 'EUR' });
  await service.offersIdle();
  expect(webRow(id)?.offers).toMatchObject([{ price: 25, currency: 'GBP', verified: false }]);
  expect((await service.prices(id, { currency: 'EUR' })).prices).toMatchObject({ converted: true, rateDay: '2026-12-01', verified: false, estimate: { ml: 30, price: 29.92 } });
});
it('uses house records alone, each country shop at its own price', async () => {
  const name = 'Web House Record';
  const id = unlisted(name);
  onTheWeb[name] = async () => found(listing('dior.com', name, 80), listing('dior.fr', name, 100));
  await service.prices(id, { currency: 'EUR' });
  await service.offersIdle();
  const { prices } = await service.prices(id, { currency: 'EUR' });
  expect(prices.offers).toEqual([{ shop: 'dior.com', ml: 100, price: 80 }, { shop: 'dior.fr', ml: 100, price: 100 }]);
  expect(prices.estimate).toMatchObject({ ml: 100, price: 90, low: 80, high: 100, shops: 2 });
});
it('prefers a EUR snippet over a GBP record when the search finds both', async () => {
  const name = 'Web Currency Preference';
  const id = unlisted(name);
  onTheWeb[name] = async () => {
    const record = found(listing('dior.co.uk', name, 80, 100, { currency: 'GBP' }));
    const url = `https://dior.fr/${slug(name)}`;
    return { addresses: [...record.addresses, url], pages: new Map([[url, [{ title: `Dior ${name} Eau de Toilette 100 ml`, snippet: '100 ml 95 EUR' }]]]) };
  };
  await service.prices(id, { currency: 'EUR' });
  await service.offersIdle();
  expect(webRow(id)?.offers).toMatchObject([{ price: 95, currency: 'EUR', verified: false }]);
});
it('keeps the different prices of one shop\'s country storefronts, each as asked', async () => {
  const name = 'Web Storefronts';
  const id = unlisted(name);
  onTheWeb[name] = async () => found(
    listing('www.house.example', name, 28, 30, { url: 'https://www.house.example/de/de/storefronts' }),
    listing('www.house.example', name, 25, 30, { url: 'https://www.house.example/ie/en/storefronts' }),
  );
  await service.prices(id, { currency: 'EUR' });
  await until(() => !!webRow(id)?.offers);
  expect(webRow(id)!.offers!.map((offer) => `${offer.shop} ${offer.ml} ${offer.price}`)).toEqual(['house.example/de 30 28', 'house.example/ie 30 25']);
  expect((await service.prices(id, { currency: 'EUR' })).prices.sizes).toEqual([{ ml: 30, price: 26.5, low: 25, high: 28, shops: 2 }]);
});
