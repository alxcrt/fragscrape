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
const url = 'https://shop.example/maison-alhambra-gray-ash';
/** What the model says of one offer */
const claim = (over: Partial<web.Claim> = {}): web.Claim => ({ url, ml: 100, price: 20.29, currency: 'EUR', evidence: '100 ml 20,29 €', kind: 'shop', stock: 'in', ...over });
/** A page as the search hands it back */
const page = (over: Partial<web.Page> = {}): web.Page => ({ title: 'Maison Alhambra Gray Ash Eau de Parfum 100 ml', text: 'Maison Alhambra Gray Ash Eau de Parfum 100 ml 20,29 € inkl. MwSt. Auf Lager', ...over });
/** An answer: what the model listed, and the pages the search handed back (one, for the usual address, unless given) */
const answer = (offers: web.Claim[], pages: Record<string, web.Page> = { [url]: page() }): web.WebAnswer => ({
  offers, pages: new Map(Object.entries(pages).map(([address, at]) => [web.sameAddress(address), at])),
});
const yes = () => true;

beforeAll(() => catalog.initCatalog());
beforeEach(() => {
  for (const table of ['upstream_requests', 'upstream_state']) mem.prepare(`DELETE FROM ${table}`).run();
});

describe('a price on a page', () => {
  it('is the figure by itself with the currency beside it, however the shop writes it', () => {
    for (const text of ['94,00 €', '€94', 'EUR 94.-', '94€', 'Preis: 94,00 Euro', '94,00\n €', 'nur 94 EUR inkl. MwSt', '94,- €', '94,– €', '94.0 €']) expect(web.priceIn(text, 94, EUR)).toBe(true);
    for (const text of ['29,95 €', '29.95 EUR', '€ 29.95']) expect(web.priceIn(text, 29.95, EUR)).toBe(true);
    for (const text of ['1.299,00 €', '1 299 €', '€ 1,299.00', '1299 €']) expect(web.priceIn(text, 1299, EUR)).toBe(true);
    for (const text of ['$135.00', '135.00 USD', 'US$ 135', '$135']) expect(web.priceIn(text, 135, USD)).toBe(true);
    // A shop that leaves the last nought out
    for (const text of ['66,50 €', '66,5 €', '€66.5']) expect(web.priceIn(text, 66.5, EUR)).toBe(true);
    expect(web.priceIn('0,99 €', 0.99, EUR)).toBe(true);
    // Crossed out beside it, the price asked still counts
    expect(web.priceIn('Normaler Preis ~~€19,00 EUR~~ Verkaufspreis €16,34 EUR', 16.34, EUR)).toBe(true);
  });

  it('is read from a shop\'s own data for its page, the currency named after the number', () => {
    expect(web.priceIn('{"price":245.0,"currency_code":"EUR"}', 245, EUR)).toBe(true);
    expect(web.priceIn('"price": "29.95", "priceCurrency": "EUR"', 29.95, EUR)).toBe(true);
    expect(web.priceIn('{"price":245.0,"currency_code":"USD"}', 245, EUR)).toBe(false);
    expect(web.priceIn('{"price":2450,"currency_code":"EUR"}', 245, EUR)).toBe(false);
    expect(web.priceIn('{"compare_at_price":245.0,"currency_code":"EUR"}', 245, EUR)).toBe(false);
  });

  it('is not a size, a part of another figure, another amount, or a figure without the currency', () => {
    for (const text of ['94 ml', '1994 €', '94,95 €', '194,00 €', '€ 940', '94,5 €', '94,05 €']) expect(web.priceIn(text, 94, EUR)).toBe(false);
    for (const text of ['29,95', 'Preis 29,95 inkl. MwSt', '129,95 €', '29,9 €', '$29.95', '€ 29,955', '€29.951']) expect(web.priceIn(text, 29.95, EUR)).toBe(false);
    expect(web.priceIn('299,00 €', 1299, EUR)).toBe(false);
    for (const text of ['$135.50', '$1350', '135 €']) expect(web.priceIn(text, 135, USD)).toBe(false);
    expect(web.priceIn('66,05 €', 66.5, EUR)).toBe(false);
    // The size's number is not the price, though the currency follows a little later
    expect(web.priceIn('100 ml 94 €', 100, EUR)).toBe(false);
  });

  it('is not a recommended, a former, a crossed-out or a shipping price', () => {
    expect(web.priceIn('UVP 320,00 € jetzt 290,00 €', 320, EUR)).toBe(false);
    expect(web.priceIn('UVP 320,00 € jetzt 290,00 €', 290, EUR)).toBe(true);
    expect(web.priceIn('statt 94,00 € nur 84,60 €', 94, EUR)).toBe(false);
    expect(web.priceIn('RRP: €120.00 Our price €99.00', 120, EUR)).toBe(false);
    expect(web.priceIn('nur 20,29 € Versand 3,95 €', 3.95, EUR)).toBe(false);
    expect(web.priceIn('Shipping: $9.99', 9.99, USD)).toBe(false);
    expect(web.priceIn('Normaler Preis ~~€19,00 EUR~~ Verkaufspreis €16,34 EUR', 19, EUR)).toBe(false);
    // The same amount asked elsewhere on the page counts all the same
    expect(web.priceIn('UVP 94,00 € … unser Preis 94,00 €', 94, EUR)).toBe(true);
    // A word that merely ends like one of these is none of them
    for (const text of ['Canvas 94,00 €', 'Werkstatt 94,00 €', 'Oporto 94,00 €']) expect(web.priceIn(text, 94, EUR)).toBe(true);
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

describe('the words given as evidence', () => {
  const text = 'Gray Ash Eau de Parfum 50 ml 14,90 € (29,80 € / 100 ml) 100 ml 20,29 € (202,90 € / 1 l) Auf Lager';

  it('are an offer when they stand on the page and carry the one size with its price', () => {
    expect(web.grounded('100 ml 20,29 €', text, 20.29, 100, EUR)).toBe(true);
    expect(web.grounded('50 ml 14,90 €', text, 14.9, 50, EUR)).toBe(true);
    // As the pages of the trial wrote it: case, line breaks and the marks of formatting do not matter
    expect(web.grounded('- 75 ml\n225,00€', '# Layton\n- 75 ml\n225,00€\n- 125 ml\n290,00€', 225, 75, EUR)).toBe(true);
    expect(web.grounded('Größe 120ml €82,99 Auf Lager', '**Größe** 120ml €82,99 Auf Lager - in 1-3 Werktagen', 82.99, 120, EUR)).toBe(true);
    expect(web.grounded('Chelsea Morning\n## Perfume\nSelect size€25.00€25.0030ml', 'Chelsea Morning ## Perfume Select size€25.00€25.0030ml', 25, 30, EUR)).toBe(true);
  });

  it('are none when they do not stand on the page, in whole or in a piece', () => {
    expect(web.grounded('100 ml 19,99 €', text, 19.99, 100, EUR)).toBe(false);
    expect(web.grounded('100 ml 20,29 €', 'another page altogether', 20.29, 100, EUR)).toBe(false);
    // What the model left out it marks with dots: each piece has to stand there
    expect(web.grounded('Gray Ash Eau de Parfum ... 100 ml 20,29 €', text, 20.29, 100, EUR)).toBe(true);
    expect(web.grounded('Gray Ash Eau de Parfum … 100 ml 20,29 €', text, 20.29, 100, EUR)).toBe(true);
    expect(web.grounded('Grey Ash Extrait ... 100 ml 20,29 €', text, 20.29, 100, EUR)).toBe(false);
    expect(web.grounded('', text, 20.29, 100, EUR)).toBe(false);
    expect(web.grounded(' ... ', text, 20.29, 100, EUR)).toBe(false);
  });

  it('are none for another size\'s price: two sizes in one piece are not told apart, and the size has to be the one', () => {
    // The price of the 50 ml bottle is not the 100 ml bottle's, though both stand on the page
    expect(web.grounded('50 ml 14,90 €', text, 14.9, 100, EUR)).toBe(false);
    expect(web.grounded('50 ml 14,90 € (29,80 € / 100 ml) 100 ml 20,29 €', text, 14.9, 100, EUR)).toBe(false);
    expect(web.grounded('50 ml 14,90 € (29,80 € / 100 ml) 100 ml 20,29 €', text, 20.29, 100, EUR)).toBe(false);
    // Words with the price and no size are no offer of any size
    expect(web.grounded('20,29 €', text, 20.29, 100, EUR)).toBe(false);
    // ...and words with the size and no price are no offer at any price, though the price stands elsewhere on the page
    expect(web.grounded('Gray Ash Eau de Parfum 50 ml', text, 14.9, 50, EUR)).toBe(false);
  });

  it('do not take what a measure costs for the bottle\'s price, in any of the ways shops print it', () => {
    // 29,80 € is what 100 ml of the 50 ml bottle costs
    expect(web.grounded('50 ml 14,90 € (29,80 € / 100 ml)', text, 29.8, 50, EUR)).toBe(false);
    expect(web.grounded('50 ml 14,90 € (29,80 € / 100 ml)', text, 14.9, 50, EUR)).toBe(true);
    expect(web.grounded('50 ml 14,90 € (29,80 € / 100 ml)', text, 29.8, 100, EUR)).toBe(false);
    const dreams = '100 ml / Nachfüllbar 940,00 € / 1 l 846,00 € / 1 l inkl. MwSt. 94,00 € 84,60 €';
    expect(web.grounded(dreams, dreams, 84.6, 100, EUR)).toBe(true);
    expect(web.grounded(dreams, dreams, 846, 100, EUR)).toBe(false);
    const sephora = '199,00 € 99,50 € / 100ml ... Ce produit existe en plusieurs formats : 200ml99,50 € / 100ml';
    const sephoraPage = 'LE MALE ELIXIR 199,00 € 99,50 € / 100ml Livraison offerte. Ce produit existe en plusieurs formats : 200ml99,50 € / 100ml';
    expect(web.grounded(sephora, sephoraPage, 199, 200, EUR)).toBe(true);
    expect(web.grounded(sephora, sephoraPage, 99.5, 100, EUR)).toBe(false);
    expect(web.grounded('10 ml 24,00 € (2.400,00 € / l)', '10 ml 24,00 € (2.400,00 € / l)', 24, 10, EUR)).toBe(true);
    expect(web.grounded('60 ml €1,450.00 / 1 l €1,305.00 / 1 l incl. VAT 87.00 € 78.30 €', '60 ml €1,450.00 / 1 l €1,305.00 / 1 l incl. VAT 87.00 € 78.30 €', 78.3, 60, EUR)).toBe(true);
    expect(web.grounded('3.4 oz $135.00 ($39.71 per oz)', '3.4 oz $135.00 ($39.71 per oz)', 135, 100, USD)).toBe(true);
    expect(web.grounded('3.4 oz $135.00 ($39.71 per oz)', '3.4 oz $135.00 ($39.71 per oz)', 39.71, 100, USD)).toBe(false);
  });

  it('are none when they are a page, not a line or two', () => {
    const long = `100 ml 20,29 € ${'und so weiter '.repeat(40)}`;
    expect(web.grounded(long, long, 20.29, 100, EUR)).toBe(false);
  });
});

describe('what the search tool hands back', () => {
  it('is read as pages, each under its address, with its own title, its text and when it last changed', () => {
    const pages = new Map<string, web.Page>();
    web.readResult({
      id: 'search-1',
      results: [
        { title: 'Gray Ash 100 ml', url: 'https://www.shop.example/gray-ash/', snippet: 'nur 20,29 €', lastUpdated: '2026-11-20' },
        { title: 'Another', url: 'http://other.example/x#top', snippet: '100 ml 16,83 €', date: '2026-10-01' },
        { title: 'No address', snippet: 'lost: belongs to no page' },
      ],
    }, pages);
    // A second search hands the first page back again: its text is added to
    web.readResult({ id: 'search-2', results: [{ title: 'Gray Ash (again)', url: 'https://shop.example/gray-ash', snippet: 'Grundpreis 202,90 € / 1 l' }] }, pages);
    expect([...pages.keys()]).toEqual(['shop.example/gray-ash', 'other.example/x']);
    expect(pages.get('shop.example/gray-ash')).toEqual({ title: 'Gray Ash 100 ml', text: 'nur 20,29 € Grundpreis 202,90 € / 1 l', updated: '2026-11-20' });
    expect(pages.get('other.example/x')).toEqual({ title: 'Another', text: '100 ml 16,83 €', updated: '2026-10-01' });
    // No results is a search that found nothing: that is an answer
    web.readResult({ id: 'search-3', results: [] }, pages);
    expect(pages.size).toBe(2);
  });

  it('is a failure, never "no pages", when the tool says it failed or hands back something else', () => {
    const pages = new Map<string, web.Page>();
    const failure = (output: unknown) => { try { web.readResult(output, pages); return null; } catch (err) { return err as web.SearchFailed; } };
    expect(failure({ error: 'rate_limit', statusCode: 429, message: 'slow down' })).toMatchObject({ name: 'SearchFailed', kind: 'rate_limit', statusCode: 429 });
    expect(failure({ error: 'timeout', message: 'too slow' })).toMatchObject({ kind: 'timeout', statusCode: null });
    for (const output of [null, undefined, 'text', { id: 'x' }, { results: 'none' }]) expect(failure(output)).toMatchObject({ kind: 'unreadable' });
    expect(pages.size).toBe(0);
  });

  it('compares addresses without the scheme, "www.", a fragment or a trailing slash', () => {
    expect(web.sameAddress(' HTTPS://www.Shop.example/Gray-Ash/#reviews ')).toBe('shop.example/gray-ash');
    expect(web.sameAddress('http://shop.example/gray-ash?size=100')).toBe('shop.example/gray-ash?size=100');
  });
});

describe('whether a page names the perfume and its house', () => {
  it('a title carries a name when every word of it that counts is there, a long word also with one letter wrong', () => {
    expect(web.carriesName('Maison Alhambra Gray Ash Eau de Parfum 100 ml', 'Gray Ash')).toBe(true);
    expect(web.carriesName('ELEGANTLY TOKYO EDP 100ML (3.4 FL.OZ).', 'N°06 Elegantly Tokyo')).toBe(true);
    // A number in a name is left out by the house itself as often as not: the words carry it
    expect(web.carriesName('Myrrh Shadow – Extrait de Parfum – 100ml', '403 Myrrh Shadow')).toBe(true);
    expect(web.carriesName('403 Extrait de Parfum 100ml', '403 Myrrh Shadow')).toBe(false);
    expect(web.carriesName('Yves Saint Laurent La Nuit de L\'Homme Bleu Electrique EDT 100 ml', 'La Nuit de L\'Homme Bleu Électrique')).toBe(true);
    expect(web.carriesName('Mancera Cedrat Boisee Eau de Parfum', 'Cedrat Boise')).toBe(true);
    // Another perfume that shares a word, or the size alone
    expect(web.carriesName('Tom Ford Velvet Orchid Eau de Parfum 50 ml', 'Velvet Amber')).toBe(false);
    expect(web.carriesName('100 ml Eau de Toilette Spray', 'Sauvage')).toBe(false);
    // One letter wrong, or two swapped, in a word of four letters or more: the same word as shops spell it
    expect(web.carriesName('Grey Ash Eau de Parfum 100ml', 'Gray Ash')).toBe(true);
    expect(web.carriesName('Bleu de Chanel Eau de Parfum', 'Blue de Chanel')).toBe(true);
    // Two letters wrong is another word; and a word of three letters has to be itself
    expect(web.carriesName('Gris Ash Eau de Parfum 100ml', 'Gray Ash')).toBe(false);
    expect(web.carriesName('Gray Ask Eau de Parfum 100ml', 'Gray Ash')).toBe(false);
  });

  it('a page names the house in its title, its text, or the start of a part of its address', () => {
    const at = (title: string, text: string) => ({ title, text });
    expect(web.namesHouse(at('Maison Alhambra Gray Ash', ''), 'shop.example', 'Maison Alhambra')).toBe(true);
    expect(web.namesHouse(at('Grey Ash Eau de Perfume 100ml', 'Marke: Maison Alhambra Artikel 6291108736296'), 'bplatz.example', 'Maison Alhambra')).toBe(true);
    for (const [shop, house] of [['zara.com', 'Zara'], ['diptyqueparis.com', 'Diptyque'], ['parfums-de-marly.com', 'Parfums de Marly'], ['shop.xerjoff.com', 'Xerjoff'], ['lush.co.uk', 'Lush'], ['eu.creedfragrance.com.au', 'Creed']]) {
      expect(web.namesHouse(at('Layton 125ml', '125ml - 290 €'), shop, house)).toBe(true);
    }
    // The house's name in front of another site's name is that other site
    expect(web.namesHouse(at('Elegantly Tokyo', ''), 'zara.some-shop.example', 'Zara')).toBe(false);
    expect(web.namesHouse(at('Elegantly Tokyo', ''), 'zara.co.example', 'Zara')).toBe(false);
    // Words inside other words are not the house, nor is the ending of an address
    expect(web.namesHouse(at('Plush toys', 'a blush of colour'), 'plush-toys.example', 'Lush')).toBe(false);
    expect(web.namesHouse(at('Gray Ash', '100 ml'), 'shop.example', 'Maison Alhambra')).toBe(false);
    expect(web.namesHouse(at('Elegantly Tokyo', ''), 'com.zara', 'Zara')).toBe(false);
    expect(web.namesHouse(at('Y', ''), 'ysl.example', 'YSL')).toBe(false);
  });
});

describe('what is kept of a search\'s answer', () => {
  it('is an offer of a shop, in the market\'s currency, whose evidence stands on the page the search handed back', () => {
    expect(web.verified(answer([claim()]), sold, 'eu', yes)).toEqual([
      { shop: 'shop.example', ml: 100, price: 20.29, currency: 'EUR', link: url, title: 'Maison Alhambra Gray Ash Eau de Parfum 100 ml' },
    ]);
    // The house's own shop counts as one; the model may write the address with "www." or a slash more
    expect(web.verified(answer([claim({ kind: 'brand', url: 'https://www.shop.example/maison-alhambra-gray-ash/' })]), sold, 'eu', yes)).toMatchObject([{ shop: 'shop.example' }]);
  });

  it('is not an offer on a page the search never handed back', () => {
    expect(web.verified(answer([claim({ url: 'https://other.example/gray-ash' })]), sold, 'eu', yes)).toEqual([]);
    expect(web.verified(answer([claim()], {}), sold, 'eu', yes)).toEqual([]);
  });

  it('is never a resale listing or a price comparison, whatever the model calls it', () => {
    expect(web.verified(answer([claim({ kind: 'resale' })]), sold, 'eu', yes)).toEqual([]);
    for (const host of ['www.ebay.de', 'idealo.de', 'www.amazon.de', 'guenstiger.de', 'www.kaufland.de', 'testberichte.de']) {
      const at = `https://${host}/gray-ash`;
      expect(web.verified(answer([claim({ url: at, kind: 'shop' })], { [at]: page() }), sold, 'eu', yes)).toEqual([]);
    }
    // A shop whose name merely holds one of those is a shop
    const shop = 'https://ebayern-parfum.example/gray-ash';
    expect(web.verified(answer([claim({ url: shop })], { [shop]: page() }), sold, 'eu', yes)).toHaveLength(1);
  });

  it('is not a bottle that cannot be had: by the model\'s word, or by the page\'s own', () => {
    expect(web.verified(answer([claim({ stock: 'out' })]), sold, 'eu', yes)).toEqual([]);
    expect(web.verified(answer([claim({ stock: 'unknown' })]), sold, 'eu', yes)).toHaveLength(1);
    for (const words of ['Variant sold out or unavailable', 'Derzeit nicht lieferbar', 'Ausverkauft', 'Victime de son succès', 'Out of stock', 'non disponibile']) {
      expect(web.verified(answer([claim()], { [url]: page({ text: `100 ml 20,29 € ${words}` }) }), sold, 'eu', yes)).toEqual([]);
    }
  });

  it('is not an offer of a page last changed more than half a year ago; one that does not say when is kept', () => {
    const day = (ago: number) => new Date(Date.now() - ago * 24 * 60 * 60 * 1000).toISOString().slice(0, 10);
    expect(web.verified(answer([claim()], { [url]: page({ updated: day(200) }) }), sold, 'eu', yes)).toEqual([]);
    expect(web.verified(answer([claim()], { [url]: page({ updated: day(100) }) }), sold, 'eu', yes)).toHaveLength(1);
    expect(web.verified(answer([claim()], { [url]: page({ updated: 'some time' }) }), sold, 'eu', yes)).toHaveLength(1);
  });

  it('is not an offer in another currency than the market\'s', () => {
    expect(web.verified(answer([claim({ currency: 'PLN' })]), sold, 'eu', yes)).toEqual([]);
    expect(web.verified(answer([claim({ currency: 'eur ' })]), sold, 'eu', yes)).toHaveLength(1);
    // The same offer asked for the US market: euros are not that market's
    expect(web.verified(answer([claim()]), sold, 'us', yes)).toEqual([]);
    const dollars = page({ text: 'Gray Ash 3.4 oz $24.50 In stock' });
    expect(web.verified(answer([claim({ currency: 'USD', price: 24.5, evidence: '3.4 oz $24.50' })], { [url]: dollars }), sold, 'us', yes)).toMatchObject([{ ml: 100, price: 24.5, currency: 'USD' }]);
  });

  it('is not an offer whose evidence is none: a price the model worked out, another size\'s price, a price per 100 ml', () => {
    expect(web.verified(answer([claim({ price: 19.99, evidence: '100 ml 19,99 €' })]), sold, 'eu', yes)).toEqual([]);
    const sizes = page({ text: 'Gray Ash 50 ml 14,90 € (29,80 € / 100 ml) 100 ml 20,29 €' });
    expect(web.verified(answer([claim({ price: 14.9, evidence: '50 ml 14,90 €' })], { [url]: sizes }), sold, 'eu', yes)).toEqual([]);
    expect(web.verified(answer([claim({ ml: 50, price: 29.8, evidence: '50 ml 14,90 € (29,80 € / 100 ml)' })], { [url]: sizes }), sold, 'eu', yes)).toEqual([]);
    expect(web.verified(answer([claim({ ml: 50, price: 14.9, evidence: '50 ml 14,90 € (29,80 € / 100 ml)' })], { [url]: sizes }), sold, 'eu', yes)).toMatchObject([{ ml: 50, price: 14.9 }]);
  });

  it('is not an offer without a real address, a size or a price', () => {
    for (const over of [{ url: 'not an address' }, { url: 'ftp://shop.example/x' }, { url: 'https://localhost/x' }, { ml: 0 }, { ml: 5000 }, { price: 0 }, { price: -3 }, { price: 250000 }] as Array<Partial<web.Claim>>) {
      const offer = claim(over);
      expect(web.verified(answer([offer], { [offer.url]: page({ text: '100 ml 20,29 € 0 ml 5000 ml 0 € 250000 €' }) }), sold, 'eu', yes)).toEqual([]);
    }
    // A price of nothing is none, though the page prints it beside the size and the evidence quotes it
    const free = claim({ price: 0, evidence: '100 ml 0,00 €' });
    expect(web.grounded(free.evidence, 'gray ash 100 ml 0,00 €', 0, 100, EUR)).toBe(true);
    expect(web.verified(answer([free], { [url]: page({ text: 'Gray Ash 100 ml 0,00 €' }) }), sold, 'eu', yes)).toEqual([]);
    // ...and so is one no perfume costs
    const absurd = claim({ price: 250000, evidence: '100 ml 250.000,00 €' });
    expect(web.grounded(absurd.evidence, 'gray ash 100 ml 250.000,00 €', 250000, 100, EUR)).toBe(true);
    expect(web.verified(answer([absurd], { [url]: page({ text: 'Gray Ash 100 ml 250.000,00 €' }) }), sold, 'eu', yes)).toEqual([]);
  });

  it('is judged by the page\'s own title, not by what the model calls the product', () => {
    const asked: string[] = [];
    const names = (text: string) => { asked.push(text); return true; };
    // The page is another perfume's: its title does not carry the name, whatever else holds
    expect(web.verified(answer([claim()], { [url]: page({ title: 'Maison Alhambra Jean Lowe Ombre 100 ml' }) }), sold, 'eu', names)).toEqual([]);
    expect(asked).toEqual([]);
    // A page without a title names nothing
    expect(web.verified(answer([claim()], { [url]: page({ title: '  ' }) }), sold, 'eu', names)).toEqual([]);
    // The title carries the name: the matcher is asked, and its no is final
    expect(web.verified(answer([claim()]), sold, 'eu', (text) => { asked.push(text); return false; })).toEqual([]);
    expect(asked).toEqual(['Maison Alhambra Gray Ash Eau de Parfum 100 ml']);
  });

  it('puts the house before the title when the page names it elsewhere: in its text, or in its address', () => {
    const asked: string[] = [];
    const names = (text: string) => { asked.push(text); return true; };
    const inText = 'https://bplatz.example/gray-ash-100';
    const own = 'https://maison-alhambra.example/gray-ash';
    const nowhere = 'https://shop.example/gray-ash-100';
    const kept = web.verified(answer(
      [claim({ url: inText }), claim({ url: own, kind: 'brand' }), claim({ url: nowhere }), claim()],
      {
        [inText]: page({ title: 'Gray Ash Eau de Perfume 100ml', text: 'Marke: Maison Alhambra 100 ml 20,29 €' }),
        [own]: page({ title: 'Gray Ash 100ml', text: '100 ml 20,29 €' }),
        [nowhere]: page({ title: 'Gray Ash Eau de Parfum 100 ml', text: '100 ml 20,29 €' }),
        [url]: page(),
      },
    ), sold, 'eu', names);
    expect(asked).toEqual(['Maison Alhambra Gray Ash Eau de Perfume 100ml', 'Maison Alhambra Gray Ash 100ml', 'Gray Ash Eau de Parfum 100 ml', 'Maison Alhambra Gray Ash Eau de Parfum 100 ml']);
    // The title that is kept is the page's own
    expect(kept.map((offer) => offer.title)).toEqual(['Gray Ash Eau de Perfume 100ml', 'Gray Ash 100ml', 'Gray Ash Eau de Parfum 100 ml', 'Maison Alhambra Gray Ash Eau de Parfum 100 ml']);
  });

  it('is the perfume\'s own bottle, each offer by itself: no tester or set, and no other edition, though every page found is that edition', () => {
    const tester = 'https://shop.example/p/48213';
    const set = 'https://shop.example/geschenkset-gray-ash';
    const kept = web.verified(answer(
      [claim(), claim({ url: tester }), claim({ url: set })],
      { [url]: page(), [tester]: page({ title: 'Maison Alhambra Gray Ash Eau de Parfum 100 ml Tester' }), [set]: page() },
    ), sold, 'eu', yes);
    expect(kept.map((offer) => offer.link)).toEqual([url]);
    // Every page the search found is the Elixir: among a shop list's offers that would make the word the product's own
    const elixirs = Object.fromEntries(['a', 'b', 'c'].map((shop) => [`https://${shop}.example/gray-ash-elixir`, page({ title: 'Maison Alhambra Gray Ash Elixir 100 ml' })]));
    expect(web.verified(answer(Object.keys(elixirs).map((at) => claim({ url: at })), elixirs), sold, 'eu', yes)).toEqual([]);
    // ...and a perfume whose own name has the word keeps it, and needs it
    const elixir = { house: 'Maison Alhambra', name: 'Gray Ash Elixir', version: null };
    expect(web.verified(answer(Object.keys(elixirs).map((at) => claim({ url: at })), elixirs), elixir, 'eu', yes)).toHaveLength(3);
    expect(web.verified(answer([claim()]), { ...elixir, name: 'Gray Elixir Ash' }, 'eu', yes)).toEqual([]);
    // The edition may stand in the perfume's version: the one page found is the plain bottle, another product
    const intense = { ...sold, version: 'Eau de Parfum Intense' };
    expect(web.verified(answer([claim()]), intense, 'eu', yes)).toEqual([]);
    expect(web.verified(answer([claim()], { [url]: page({ title: 'Maison Alhambra Gray Ash Eau de Parfum Intense 100 ml' }) }), intense, 'eu', yes)).toHaveLength(1);
  });

  it('takes a shop\'s size as a shop prints it', () => {
    const kept = web.verified(answer([claim({ ml: 74, evidence: '74 ml 20,29 €' })], { [url]: page({ text: 'Gray Ash 74 ml 20,29 €' }) }), sold, 'eu', yes);
    expect(kept).toMatchObject([{ ml: 75 }]);
  });

  it('is at most forty offers, with long titles and addresses cut', () => {
    const many = Array.from({ length: 60 }, (_, i) => claim({ url: `https://shop${i}.example/gray-ash?${'x'.repeat(600)}` }));
    const kept = web.verified(answer(many, Object.fromEntries(many.map((offer) => [offer.url, page({ title: `Maison Alhambra Gray Ash 100 ml ${'x'.repeat(400)}` })]))), sold, 'eu', yes);
    expect(kept).toHaveLength(40);
    expect(kept[0].title!.length).toBe(200);
    expect(kept[0].link!.length).toBe(500);
  });
});

describe('what the search is asked', () => {
  it('names the perfume with its house and version, the market\'s shops, and what is not wanted', () => {
    const asked = web.question({ house: 'Dior', name: 'Sauvage', version: 'Eau de Toilette' }, 'online shops in the European Union');
    expect(asked).toContain('Find what online shops in the European Union charge today for a new bottle of the perfume "Dior Sauvage Eau de Toilette"');
    expect(asked).toContain('never estimate, remember or compute one');
    expect(asked).toContain('give as evidence the words of that result in which the size and its price stand');
    expect(asked).toContain('as resale');
    expect(web.question(sold, 'online shops in the United States')).toContain('"Maison Alhambra Gray Ash", in each bottle size');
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
    const given = answer([claim()]);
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
    expect(warned.mock.calls[0][0]).toMatch(/price search cannot be asked \(GatewayError \(HTTP 402\)\); none for 10 min/);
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

  it('that never reached the gateway rests every search too; so does a status or a failure to connect that the SDK wraps in an error of its own', async () => {
    for (const err of [
      Object.assign(new TypeError('fetch failed'), { cause: Object.assign(new Error('getaddrinfo'), { code: 'ENOTFOUND' }) }),
      Object.assign(new Error('Cannot connect to API'), { cause: new TypeError('fetch failed') }),
      Object.assign(new Error('No object generated'), { cause: Object.assign(new Error('Too many requests'), { statusCode: 429 }) }),
      // As the SDK gives up after its own retries: the gateway's answer is the last of the errors it holds
      Object.assign(new Error('Failed after 2 attempts. Last error: slow down'), { name: 'AI_RetryError', reason: 'maxRetriesExceeded', lastError: Object.assign(new Error('slow down'), { name: 'GatewayRateLimitError', statusCode: 429 }), errors: [] }),
      Object.assign(new Error('Failed after 2 attempts'), { name: 'AI_RetryError', errors: [Object.assign(new Error('upstream down'), { statusCode: 503 })] }),
      Object.assign(new Error('Failed after 2 attempts'), { name: 'AI_RetryError', lastError: Object.assign(new Error('Cannot connect'), { cause: Object.assign(new TypeError('fetch failed'), { cause: Object.assign(new Error('connect ECONNREFUSED'), { code: 'ECONNREFUSED' }) }) }) }),
      // A connection that broke while the answer was read says so only by its code
      Object.assign(new TypeError('terminated'), { cause: Object.assign(new Error('other side closed'), { name: 'SocketError', code: 'UND_ERR_SOCKET' }) }),
      Object.assign(new Error('read ECONNRESET'), { code: 'ECONNRESET' }),
      // The SDK's error for a key the gateway does not accept carries no status at all: it is told by what it is
      Object.assign(new Error('\u001b[1m\u001b[31mUnauthenticated request to AI Gateway.\u001b[0m\n\nTo authenticate, set the key.'), { name: 'GatewayAuthenticationError' }),
    ]) {
      // Each error meets a search that could be made: neither resting nor over its budget
      mem.prepare('DELETE FROM upstream_state').run();
      mem.prepare('DELETE FROM upstream_requests').run();
      expect(web.waitFor()).toBe(0);
      const finder = jest.fn(async () => { throw err; });
      web.finder.find = finder;
      await expect(web.find(ask)).rejects.toBeInstanceOf(SourceBusyError);
      expect(finder).toHaveBeenCalledTimes(1);
      expect(web.waitFor()).toBeGreaterThan(9 * 60);
    }
  });

  it('whose search tool says it failed rests every search: the tool\'s trouble is not this perfume\'s', async () => {
    // Also a kind this module has never heard of: whatever the tool says but "I will not take this question" is its trouble
    for (const kind of ['rate_limit', 'api_error', 'timeout', 'unknown', 'unreadable', 'gateway_rate_limit', 'configuration_error', 'a kind of tomorrow']) {
      mem.prepare('DELETE FROM upstream_state').run();
      mem.prepare('DELETE FROM upstream_requests').run();
      web.finder.find = jest.fn(async () => { throw new web.SearchFailed(kind, kind === 'rate_limit' ? 429 : null); });
      await expect(web.find(ask)).rejects.toBeInstanceOf(SourceBusyError);
      expect(web.waitFor()).toBeGreaterThan(9 * 60);
    }
    expect(warned.mock.calls[0][0]).toMatch(/price search cannot be asked \(SearchFailed \(HTTP 429\): the search tool failed \(rate_limit, HTTP 429\)\)/);
    // A question the tool would not take is this search's own failure
    mem.prepare('DELETE FROM upstream_state').run();
    mem.prepare('DELETE FROM upstream_requests').run();
    const refused = new web.SearchFailed('invalid_input', 400);
    web.finder.find = jest.fn(async () => { throw refused; });
    await expect(web.find(ask)).rejects.toBe(refused);
    expect(web.waitFor()).toBe(0);
  });

  it('that fails for a reason of its own (no list from the model, no search made) is that search\'s failure: nothing rests', async () => {
    for (const err of [Object.assign(new Error('No object generated: response did not match schema.'), { name: 'AI_NoObjectGeneratedError' }), Object.assign(new Error('the model answered without searching'), { name: 'NoSearchMade' })]) {
      web.finder.find = jest.fn(async () => { throw err; });
      await expect(web.find(ask)).rejects.toBe(err);
      expect(web.waitFor()).toBe(0);
    }
    expect(warned).not.toHaveBeenCalled();
    // Each was counted against the budget all the same: it was made
    expect(requests()).toBe(2);
  });

  it('that ran out of its time rests every search, and is that search\'s failure too: one perfume whose search never ends is not first in line after every rest', async () => {
    const slow = Object.assign(new Error('The operation was aborted due to timeout'), { name: 'TimeoutError' });
    // Also as the SDK hands it on: inside an error of its own
    for (const err of [slow, Object.assign(new Error('Failed to process successful response'), { name: 'AI_APICallError', cause: slow })]) {
      mem.prepare('DELETE FROM upstream_state').run();
      web.finder.find = jest.fn(async () => { throw err; });
      await expect(web.find(ask)).rejects.toBe(err);
      expect(web.waitFor()).toBeGreaterThan(9 * 60);
    }
    expect(warned.mock.calls[0][0]).toMatch(/price search cannot be asked \(TimeoutError\); none for 10 min/);
  });

  it('puts into the log the kind of failure and its status, and of its words only this module\'s own', () => {
    // A gateway may repeat what it was sent, and the SDK quotes the model, whose words are a page's: neither reaches the log
    expect(web.said(Object.assign(new Error('Invalid API key vck_0123456789abcdefghijklmnopqrstuvwxyz provided'), { name: 'GatewayAuthenticationError', statusCode: 401 }))).toBe('GatewayAuthenticationError (HTTP 401)');
    expect(web.said(Object.assign(new Error('No object generated: could not parse the response.'), { name: 'AI_NoObjectGeneratedError', text: 'Gray Ash 100 ml 20,29 €' }))).toBe('AI_NoObjectGeneratedError');
    expect(web.said('plain words')).toBe('string');
    expect(web.said(new web.SearchFailed('rate_limit', 429))).toBe('SearchFailed (HTTP 429): the search tool failed (rate_limit, HTTP 429)');
    expect(web.said(Object.assign(new Error('the model answered without searching'), { name: 'NoSearchMade' }))).toBe('NoSearchMade: the model answered without searching');
  });
});
