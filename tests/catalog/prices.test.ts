import Database from 'better-sqlite3';

const mem = new Database(':memory:');
jest.mock('../../src/database/database', () => ({ __esModule: true, default: { getDb: () => mem } }));

import * as catalog from '../../src/catalog/catalog';
import { transport, PageResponse } from '../../src/catalog/upstream';
import {
  sizeInMl, sizeInText, parseOffers, offersBelong, bySize, usualSize, estimate, parseRates, convert, answer,
  held, store, storeUnread, refreshRates, rates, needsRates, Offer,
  ownOffers, givesPrice, history,
} from '../../src/catalog/prices';
import { marketOrder, marketFor, marketCurrency, MARKETS } from '../../src/catalog/markets';

const HOUR = 3600, DAY = 24 * HOUR;
const now = () => Math.floor(Date.now() / 1000);

beforeAll(() => catalog.initCatalog());

// One offer as the first source's offers page has it (1 December 2026)
const card = (shop: string, price: string, size: string | null, more: { sign?: string; href?: string } = {}) => {
  const [whole, part] = price.split('.');
  const href = more.href ?? `https://www.dpbolvw.net/click-7518701-14472060?url=${encodeURIComponent(`https://www.${shop.replace(/ \(US\)$/, '').toLowerCase()}/christian-dior-mens-sauvage-edt-spray-fragrances-3348901520195.html`)}`;
  return `<div class="col">
 <a href="${href.replace(/&/g, '&amp;')}" class="card" target="_blank">
 <img src="https://img.parfumo.de/programs/20.png" class="prog_img" alt="${shop}">
 <div class="prod_img"><img src="https://media.parfumo.com/products/b0/b0_34530a_200.jpg" loading="lazy"></div>
 <div class="price pblue bold">
 <span class="price-split"><span class="price-int">${whole}</span><span class="price-sup">${part}<span class="price-cur">${more.sign ?? '$'}</span></span></span>${size ? ` <span class="label_a small ml-0-5">${size}</span>` : ''}
 </div>
 <div class="shipping mt-0-5 mb-0-5"><span class="nowrap">71.24 $ / oz,</span> <span class="nowrap">0.00 $ Shipping</span></div>
 </a>
 </div>`;
};
const page = (...cards: string[]) => `<html><head><title>Sauvage by Dior (Eau de Toilette) Preise</title></head><body>
 <div class="prices-header-actions flex items-center ml-1"></div>
 <h3 class="text-xl mt-2 mb-0-5">Offers<span class="label_a dark ml-0-5">Sponsored</span></h3>
 <div class="prices-grid mt-0-5 mb-4">${cards.join('\n')}</div>
 <div class="ebay_wrapper"><div class="prices-grid products-grid-ebay mt-0-5 hide"></div></div>
 <div class="sim_grid"><a href="https://www.parfumo.com/Perfumes/Dior/Sauvage_Eau_de_Parfum/prices?ref=b3RoZXI=" class="sim_item">Sauvage</a></div>
 </body></html>`;

describe('a size label', () => {
  it('is read in millilitres, an ounce size as the round size it stands for', () => {
    expect(['100 ml', '3.4 oz', '3.3 oz', '3.38 oz', '1.7 oz', '1 oz', '2.5 oz', '6.8 oz', '10 oz', '8.4 oz'].map(sizeInMl))
      .toEqual([100, 100, 100, 100, 50, 30, 75, 200, 300, 250]);
    // Samples and travel sizes keep half millilitres
    expect(['0.05 oz', '0.06 oz', '0.27 oz', '0.33 oz', '1 ml', '7.5 ml', '12,5 ml'].map(sizeInMl)).toEqual([1.5, 2, 8, 10, 1, 7.5, 12.5]);
    // A size written in millilitres is taken as written
    expect(sizeInMl('97 ml')).toBe(97);
  });
  it('an ounce figure cut off after its last decimal is the round size it can stand for', () => {
    // 50 ml is 1.69 oz: printed "1.7" rounded, "1.6" cut off. The same for 40, 80, 25 and 125 ml
    expect(['1.6 oz', '1.3 oz', '2.7 oz', '0.8 oz', '4.2 oz', '2 oz', '4 oz'].map(sizeInMl)).toEqual([50, 40, 80, 25, 125, 60, 120]);
    // No round size inside what the figure can stand for: the round size within 4%, as before
    expect(['3.4 oz', '1.7 oz', '1.2 oz', '0.34 oz'].map(sizeInMl)).toEqual([100, 50, 35, 10]);
    // ...and where that is none either, the figure as it converts (12 ml is sold as 0.4 oz)
    expect(sizeInMl('0.4 oz')).toBe(12);
    // A sample is not rounded up to a bottle size: 0.1 oz is 3 ml, though 5 ml lies within what "0.1" can stand for
    expect(sizeInMl('0.1 oz')).toBe(3);
  });
  it('a millilitre size one short of a round one is that round one', () => {
    // A shop that prints the millilitres worked back from ounces: 2.5 oz is "74 ml", 4.2 oz "124 ml"
    expect(['74 ml', '124 ml', '59 ml', '99 ml'].map(sizeInMl)).toEqual([75, 125, 60, 100]);
    // Not below 20 ml, not two short, not a half
    expect(['14 ml', '19 ml', '73 ml', '33 ml', '24.5 ml'].map(sizeInMl)).toEqual([14, 19, 73, 33, 25]);
  });
  it('is nothing when it is not a size', () => {
    expect(['', '1 piece', 'Popular!', '0 ml', '5000 ml', 'ml'].map(sizeInMl)).toEqual([null, null, null, null, null, null]);
  });
});

describe('the size a text names', () => {
  const read = (...texts: string[]) => texts.map(sizeInText);
  it('is read beside the name, however the label writes it', () => {
    expect(read(
      'CREED AVENTUS eau de parfum 100ml vaporisateur', 'Dior Sauvage EDT 60 ML', 'Baccarat Rouge 540 Extrait de Parfum 70 mL e',
      'Sauvage,100ml', 'EAU DE PARFUM.50ML', 'Naxos 100 mls', 'Eau de Cologne 10 cl', 'travel spray 7,5 ml', 'sample 1.5ml',
    )).toEqual([100, 60, 70, 100, 50, 100, 100, 7.5, 1.5]);
  });
  it('takes ounces as the round size they stand for, in every spelling', () => {
    expect(read(
      'Aventus 3.3 FL.OZ.', 'Layton 4.2 fl oz', 'Sauvage 3.4 oz', 'Oud Wood 1.7 US FL. OZ.', 'Khamrah 3.4 U.S. FL OZ', 'Grand Soir 2.4floz',
      'mini .25 FL OZ', 'vial 0.068 fl. oz.', 'N°5 3,4 OZ',
    )).toEqual([100, 125, 100, 50, 100, 70, 7.5, 2, 100]);
  });
  it('takes the millilitres when a label prints both', () => {
    expect(read('Aventus 100 ml 3.3 fl oz', '1.7 FL.OZ / 50 ML', 'e 75ml 2.5 fl.oz', '90 ml 3.4 oz')).toEqual([100, 50, 75, 90]);
  });
  it('does not take a number of the name, or a word that only starts like a unit', () => {
    expect(read('Paco Rabanne 1 Million 100ml', '212 VIP Men 80 ml', 'Santal 33 50ml', 'BR540 70ml')).toEqual([100, 80, 50, 70]);
    expect(read('Chanel N°5', 'CK One', 'Clive Christian 1872 Clementine', 'Coco 50 Mlle', '5 ozone', '4711 Original', 'Angel 25 g')).toEqual([null, null, null, null, null, null, null]);
  });
  it('is nothing when the text names different sizes, or none that a bottle has', () => {
    expect(read('gift set 100 ml + 10 ml', 'Sauvage 3.4 oz and 2 oz', '0 ml', '5000 ml', '')).toEqual([null, null, null, null, null]);
    // The same size named twice is one size
    expect(sizeInText('100ML EAU DE PARFUM 100 ml')).toBe(100);
  });
  it('never reads the tail of a longer number', () => {
    expect(read('1,000 ml', '1.000 ml', '1.014 fl oz', '12345 ml', '0.0345 oz')).toEqual([null, null, null, null, null]);
  });
});

describe('the offers on a page', () => {
  it('are read with shop, size, price and currency', () => {
    const html = page(
      card('jomashop.com', '71.24', '1 oz'),
      card('FragranceX.com (US)', '158.58', '3.4 oz'),
      card('sephora.com', '135.00', '100 ml', { href: 'https://track.flexlinkspro.com/p.ashx?foc=102&fopid=1133996.161771.1.9' }),
      card('fragrancenet.com', '149.79', '3.4 oz', { href: 'https://click.linksynergy.com/link?id=ycDWYSTEIFE&offerid=507761.21643&type=15&murl=https%3A%2F%2Fwww.fragrancenet.com%2Fdior-sauvage-cologne%2Fmens%2F419214' }),
    );
    expect(parseOffers(html, 'us')).toEqual([
      { shop: 'jomashop.com', ml: 30, price: 71.24, currency: 'USD', link: 'https://www.jomashop.com/christian-dior-mens-sauvage-edt-spray-fragrances-3348901520195.html' },
      { shop: 'fragrancex.com', ml: 100, price: 158.58, currency: 'USD', link: 'https://www.fragrancex.com/christian-dior-mens-sauvage-edt-spray-fragrances-3348901520195.html' },
      { shop: 'sephora.com', ml: 100, price: 135, currency: 'USD', link: null },
      { shop: 'fragrancenet.com', ml: 100, price: 149.79, currency: 'USD', link: 'https://www.fragrancenet.com/dior-sauvage-cologne/mens/419214' },
    ]);
  });

  it('take an offer without a currency sign as dollars, and read thousands', () => {
    const [macys, big] = parseOffers(page(card('macys.com', '142.00', '3.4 oz', { sign: '' }), card('macys.com', '1,300.00', '16.56 oz', { sign: '' })), 'us');
    expect(macys).toMatchObject({ price: 142, currency: 'USD', ml: 100 });
    expect(big).toMatchObject({ price: 1300, ml: 490 });
    expect(parseOffers(page(card('flaconi.de', '89.95', '100 ml', { sign: '€' })), 'us')[0]).toMatchObject({ price: 89.95, currency: 'EUR' });
  });

  it('take an offer without a currency sign as what the market asked for is priced in', () => {
    const unsigned = page(card('macys.com', '142.00', '3.4 oz', { sign: '' }));
    expect(parseOffers(unsigned, 'us')[0]).toMatchObject({ price: 142, currency: 'USD' });
    expect(parseOffers(unsigned, 'eu')[0]).toMatchObject({ price: 142, currency: 'EUR' });
    // A sign is believed whatever the market
    expect(parseOffers(page(card('jomashop.com', '71.24', '1 oz')), 'eu')[0]).toMatchObject({ currency: 'USD' });
  });

  it('leave out what has no size, no price, or a currency that is not known', () => {
    const html = page(
      card('microperfumes.com', '2.99', null),
      card('maxaroma.com (US)', '165.00', '1 piece'),
      card('shop.pl', '300.00', '100 ml', { sign: 'zł' }),
      card('', '99.00', '100 ml'),
      card('jomashop.com', '0.00', '100 ml'),
    );
    expect(parseOffers(html, 'us')).toEqual([]);
    expect(parseOffers('<html><div class="prices-header-actions"></div>No offers found</html>', 'us')).toEqual([]);
  });

  it('are only the shops\' cards, not other links of the page', () => {
    // A whole offer card outside the offers list (another block of the page built the same way)
    const html = page(card('jomashop.com', '71.24', '1 oz')).replace('</body>', `<div class="other-grid">${card('elsewhere.com', '5.00', '100 ml')}</div></body>`);
    expect(parseOffers(html, 'us').map((o) => o.shop)).toEqual(['jomashop.com']);
  });
});

describe('whose offers they are', () => {
  const offer = (path: string | null): Offer => ({ shop: 's', ml: 100, price: 1, currency: 'USD', link: path === null ? null : `https://www.shop.example/${path}` });
  const sauvage = ['christian-dior-mens-sauvage-edt-spray-1-oz', 'products/christian-dior/sauvage-cologne?sid=saucm1ed', 'shop/product/dior-mens-sauvage-eau-de-toilette-spray-1-oz.?ID=11851515', 'dior-sauvage-cologne/Christian-Dior/mens'];
  const other = ['chanel-bleu-de-chanel-edp-3-4-oz', 'products/chanel/bleu-de-chanel-cologne', 'shop/product/chanel-bleu-eau-de-parfum', 'bleu-de-chanel-cologne/chanel/mens'];

  it('the perfume\'s own, when the shops\' pages name it', () => {
    expect(offersBelong(sauvage.map(offer), 'Sauvage')).toBe(true);
    // One shop of several files a perfume under another name
    expect(offersBelong([...sauvage.slice(0, 2), offer(other[0])].map((o) => (typeof o === 'string' ? offer(o) : o)), 'Sauvage')).toBe(true);
    expect(offersBelong(['prada-lhomme-edt-100ml', 'p/prada-l-homme', 'prada/lhomme-cologne'].map(offer), "L'Homme")).toBe(true);
    expect(offersBelong(['chanel-no-5-edp', 'chanel/no5-perfume', 'chanel-n5-eau-de-parfum'].map(offer), 'N°5')).toBe(true);
    expect(offersBelong(['frederic-malle-portrait-of-a-lady', 'malle/portrait-lady', 'portrait-of-a-lady-edp'].map(offer), 'Portrait of a Lady (2010)')).toBe(true);
  });

  it('another perfume\'s, when hardly any of them does', () => {
    expect(offersBelong(other.map(offer), 'Sauvage')).toBe(false);
    expect(offersBelong([...other, sauvage[0]].map(offer), 'Sauvage')).toBe(false);
  });

  it('not doubted when there is too little to tell by', () => {
    expect(offersBelong(other.slice(0, 2).map(offer), 'Sauvage')).toBe(true);
    expect(offersBelong([null, null, null, null].map(offer), 'Sauvage')).toBe(true);
    expect(offersBelong(other.map(offer), 'Y')).toBe(true);
    expect(offersBelong([], 'Sauvage')).toBe(true);
  });
});

describe('which offers are the perfume\'s own bottle', () => {
  const at = (shop: string, page: string | null, ml = 100, price = 100): Offer => ({ shop, ml, price, currency: 'EUR', link: page === null ? null : `https://www.${shop}/${page}` });
  const shops = (offers: Offer[]) => offers.map((offer) => `${offer.shop} ${offer.price}`);

  it('leaves out another edition that a shop filed under the perfume', () => {
    // As listed under Mancera Cedrat Boise on 2 December 2026
    const offers = [
      at('essenza-nobile.de', 'mancera-cedrat-boise-120ml', 120, 139),
      at('essenza-nobile.de', 'mancera-intense-cedrat-boise-intense-120ml', 120, 174),
      at('easycosmetic.de', 'mancera/white-label-collection/mancera-white-label-collection-intense-cedrat-boise-extrait-de-parfum-spray-120ml.aspx', 120, 97.99),
      at('shop.fxmiller.de', 'Cedrat-Boise-Intense-Extrait-de-Parfum-Mancera/884740', 120, 174),
      at('brasty.de', 'mancera-cedrat-boise-eau-de-parfum-unisex-120-ml', 120, 78.96),
      at('breuninger.com', null, 120, 174),
    ];
    expect(shops(ownOffers(offers, 'Mancera Cedrat Boise'))).toEqual(['essenza-nobile.de 139', 'brasty.de 78.96', 'breuninger.com 174']);
    expect(shops(ownOffers([at('a.com', 'jpg-le-male-elixir-125-ml'), at('b.com', 'jean-paul-gaultier-le-male-125-ml')], 'Jean Paul Gaultier Le Mâle'))).toEqual(['b.com 100']);
  });

  it('keeps a word that is part of the perfume\'s own name', () => {
    const offers = [at('a.com', 'jpg-le-male-elixir-125-ml'), at('b.com', 'jean-paul-gaultier-le-male-parfum-4-2-oz')];
    expect(ownOffers(offers, 'Jean Paul Gaultier Le Mâle Elixir')).toHaveLength(2);
    expect(ownOffers([at('a.com', 'armaf-club-de-nuit-intense-man-edt'), at('b.com', 'armaf-cdnim-105ml')], 'Armaf Club de Nuit Intense Man')).toHaveLength(2);
    // ...also when the name writes it with an apostrophe or in one word
    expect(ownOffers([at('a.com', 'afnan-supremacy-gift-set'), at('b.com', 'afnan-supremacy')], 'Afnan Supremacy Giftset')).toHaveLength(2);
  });

  it('leaves out an "intense" that only some shops\' pages carry, wherever it stands', () => {
    // "Y Eau de Parfum Intense" beside "Y": another perfume
    const y = [at('douglas.de', 'yves-saint-laurent-y-eau-de-parfum-100ml', 100, 92), at('flaconi.de', 'yves-saint-laurent-y-eau-de-parfum-intense-100-ml', 100, 108)];
    expect(shops(ownOffers(y, 'Yves Saint Laurent Y Eau de Parfum'))).toEqual(['douglas.de 92']);
    // ...and the entry that is the Intense keeps them all
    expect(ownOffers(y, 'Yves Saint Laurent Y Eau de Parfum Intense')).toHaveLength(2);
    // Before the concentration as well: L'Aventure Intense is another perfume
    expect(shops(ownOffers([at('brasty.de', 'al-haramain-l-aventure-intense-eau-de-parfum-100-ml'), at('b.de', 'al-haramain-l-aventure-eau-de-parfum')], 'Al Haramain L\'Aventure'))).toEqual(['b.de 100']);
    // How an edition is marketed says nothing about the product
    expect(ownOffers([at('a.com', 'amber-oud-rouge-edition-eau-de-parfum'), at('b.com', 'al-haramain-amber-oud-rouge')], 'Al Haramain Amber Oud Rouge')).toHaveLength(2);
  });

  it('leaves out testers, refills and sets, in the shops\' languages', () => {
    const bottle = at('a.com', 'dior-sauvage-eau-de-toilette-100ml');
    for (const page of [
      'christian-dior-mens-sauvage-edt-spray-3-4-oz-tester-fragrances', 'dior-mens-sauvage-eau-de-toilette-refill-10-oz', 'dior/sauvage/dior-sauvage-refill-eau-de-toilette-300ml.aspx',
      'creed-aventus-recharges-set-edp-10-ml', 'delina-travel-set-reiseset-etui-fuer-damen', 'y-cologne/Yves-Saint-Laurent/mens-Gift+Sets/gs/en_US/31302', 'dior-sauvage-nachfüllung-300-ml',
      'dior-sauvage-deodorant-spray-150ml', 'dior-sauvage-after-shave-lotion-100-ml', 'sauvage-shower-gel-200ml', 'dior-sauvage-hair-mist',
    ]) expect(shops(ownOffers([bottle, at('b.com', page, 100, 50)], 'Dior Sauvage'))).toEqual(['a.com 100']);
    // A bottle that can be refilled is the bottle
    for (const page of ['dior-sauvage-edt-vapo-refillable-30ml.aspx', 'dior-sauvage-eau-de-toilette-nachfuellbar', 'sauvage-eau-de-toilette-rechargeable', 'tom-ford-oud-wood-eau-de-parfum-travel-spray']) {
      expect(ownOffers([bottle, at('b.com', page)], 'Dior Sauvage')).toHaveLength(2);
    }
  });

  it('keeps a word that every shop\'s page carries: it belongs to the product', () => {
    // A perfume mist that the catalog names without "mist"
    expect(ownOffers([at('macys.com', 'sol-de-janeiro-cheirosa-71-perfume-mist-8.11-oz.')], 'Sol de Janeiro Cheirosa \'71')).toHaveLength(1);
    expect(ownOffers([at('macys.com', 'cheirosa-71-perfume-mist'), at('sephora.com', 'sol-de-janeiro-cheirosa-71-mist'), at('ulta.com', null)], 'Sol de Janeiro Cheirosa \'71')).toHaveLength(3);
  });

  it('keeps what it cannot read', () => {
    const offers: Offer[] = [at('a.com', null), { shop: 'b.com', ml: 100, price: 90, currency: 'EUR', link: 'not an address' }, at('c.com', 'x-%E0%A4%A-tester')];
    // The second has no address to read and the third's cannot be decoded: read as written, it is a tester beside nothing else
    expect(ownOffers(offers, 'Anything')).toHaveLength(3);
    expect(ownOffers([], 'Anything')).toEqual([]);
  });
});

describe('the markets', () => {
  const all = MARKETS;
  it('are the EU\'s shops, asking in euros, and the US\'s, asking in dollars', () => {
    expect([...MARKETS].sort()).toEqual(['eu', 'us']);
    expect(MARKETS.map(marketCurrency)).toEqual(MARKETS.map((market) => ({ eu: 'EUR', us: 'USD' })[market]));
  });
  it('a price is asked first of the shops nearest its currency: the US\'s for an American one, the EU\'s for any other', () => {
    expect(['USD', 'CAD', 'MXN', 'BRL'].map(marketFor)).toEqual(['us', 'us', 'us', 'us']);
    expect(['EUR', 'RON', 'GBP', 'JPY', 'CHF'].map(marketFor)).toEqual(['eu', 'eu', 'eu', 'eu', 'eu']);
    expect(marketOrder(undefined, 'EUR', all, 'us')).toEqual(['eu', 'us']);
    expect(marketOrder(undefined, 'USD', all, 'eu')).toEqual(['us', 'eu']);
  });
  it('with neither a currency nor a market named, the market this server sees by itself comes first: as before there were two', () => {
    expect(marketOrder(undefined, undefined, all, 'us')).toEqual(['us', 'eu']);
    expect(marketOrder(undefined, undefined, all, 'eu')).toEqual(['eu', 'us']);
  });
  it('start with the one asked for, whatever the currency', () => {
    expect(marketOrder('us', 'EUR', all, 'us')).toEqual(['us', 'eu']);
    expect(marketOrder('eu', 'USD', all, 'us')).toEqual(['eu', 'us']);
  });
  it('are only those that can be read', () => {
    expect(marketOrder(undefined, 'EUR', ['us'], 'us')).toEqual(['us']);
    expect(marketOrder('eu', undefined, ['us'], 'us')).toEqual(['us']);
    expect(marketOrder('us', 'EUR', ['eu'], 'eu')).toEqual(['eu']);
    expect(marketOrder('us', 'EUR', [], 'us')).toEqual([]);
  });
});

describe('what a size costs', () => {
  const o = (shop: string, ml: number, price: number) => ({ shop, ml, price });

  it('is the middle of the shops\' prices, a shop counting once per size with its lowest', () => {
    const sizes = bySize([o('a', 100, 150), o('b', 100, 130), o('c', 100, 160), o('c', 100, 140), o('a', 50, 90), o('b', 50, 100)]);
    expect(sizes).toEqual([
      { ml: 50, price: 95, low: 90, high: 100, shops: 2 },
      { ml: 100, price: 140, low: 130, high: 150, shops: 3 },
    ]);
    expect(bySize([])).toEqual([]);
  });

  it('leaves out a size whose only price is out of line with the sizes several shops list', () => {
    const fifty = [o('a', 50, 265), o('b', 50, 386)], hundred = [o('a', 100, 340), o('b', 100, 531)];
    // One shop's 75 ml for less than anyone asks for 50 ml: most likely another product
    expect(bySize([...fifty, ...hundred, o('c', 75, 241)]).map((s) => s.ml)).toEqual([50, 100]);
    // ...or one shop's 75 ml for more than anyone asks for 100 ml
    expect(bySize([...fifty, ...hundred, o('c', 75, 600)]).map((s) => s.ml)).toEqual([50, 100]);
    // In line: between them, or merely dearer than the cheapest larger bottle
    expect(bySize([...fifty, ...hundred, o('c', 75, 300)]).map((s) => s.ml)).toEqual([50, 75, 100]);
    expect(bySize([...fifty, ...hundred, o('c', 30, 270)]).map((s) => s.ml)).toEqual([30, 50, 100]);
    // Two shops agreeing on a price are not doubted, and one shop's size is not measured against another shop's
    expect(bySize([...fifty, ...hundred, o('c', 75, 241), o('d', 75, 245)]).map((s) => s.ml)).toEqual([50, 75, 100]);
    expect(bySize([o('a', 50, 165), o('b', 100, 104), o('c', 175, 125)]).map((s) => s.ml)).toEqual([50, 100, 175]);
  });

  it('leaves out a size that fewer shops list and that is priced the wrong side of one more shops list', () => {
    const hundred = [o('a', 100, 94), o('b', 100, 94), o('c', 100, 89), o('d', 100, 97)];
    // A 150 ml refill at two shops for less than anyone asks for the 100 ml bottle (Bois Impérial, 2 December 2026)
    expect(bySize([...hundred, o('a', 150, 79.8), o('b', 150, 82.99)]).map((s) => s.ml)).toEqual([100]);
    // A "55 ml" travel set at three shops for more than anyone asks for the 70 ml bottle at four
    const seventy = [o('a', 70, 205), o('b', 70, 208), o('c', 70, 208), o('d', 70, 229)];
    expect(bySize([...seventy, o('a', 55, 235), o('b', 55, 235), o('c', 55, 240)]).map((s) => s.ml)).toEqual([70]);
    // As many shops, or more: neither rules the other out
    expect(bySize([o('a', 100, 94), o('b', 100, 94), o('a', 150, 79.8), o('b', 150, 82.99)]).map((s) => s.ml)).toEqual([100, 150]);
    expect(bySize([o('a', 100, 94), o('a', 150, 79.8), o('b', 150, 82.99)]).map((s) => s.ml)).toEqual([150]);
    // In line: dearer than the smaller bottle's cheapest, however few shops
    expect(bySize([...hundred, o('a', 150, 90), o('b', 150, 120)]).map((s) => s.ml)).toEqual([100, 150]);
  });

  it('the usual bottle is the commonly sold size nearest 100 ml, never a sample', () => {
    const size = (ml: number, shops: number) => ({ ml, price: ml, low: ml, high: ml, shops });
    expect(usualSize([size(2, 9), size(50, 3), size(100, 5), size(200, 1)])).toBe(100);
    // A size few shops list is not the usual one, however near 100 ml
    expect(usualSize([size(50, 6), size(100, 2)])).toBe(50);
    expect(usualSize([size(50, 4), size(100, 2), size(200, 3)])).toBe(50);
    // Listed about as often (at least three quarters as many shops): the one nearer 100 ml
    expect(usualSize([size(30, 6), size(60, 5), size(100, 5), size(200, 5)])).toBe(100);
    expect(usualSize([size(30, 4), size(125, 4), size(200, 4)])).toBe(125);
    expect(usualSize([size(50, 2), size(200, 2)])).toBe(50);
    expect(usualSize([size(50, 2), size(200, 3)])).toBe(200);
    // Equally near 100 ml: the one more shops list
    expect(usualSize([size(50, 3), size(200, 4)])).toBe(200);
    expect(usualSize([size(2, 3), size(8, 1)])).toBeNull();
    expect(usualSize([])).toBeNull();
  });

  describe('an estimate', () => {
    const size = (ml: number, price: number, shops = 1) => ({ ml, price, low: price * 0.9, high: price * 1.1, shops });

    it('is the shops\' price for a size they list', () => {
      expect(estimate([size(50, 90, 2), size(100, 140, 3)], 100)).toEqual({ ml: 100, price: 140, basis: 'shops', low: 126, high: 154, shops: 3 });
    });

    it('for another size grows with size to the power 0.55 between bottles', () => {
      const one = [size(100, 100)];
      expect(estimate(one, 50)).toEqual({ ml: 50, price: expect.closeTo(68.3, 1), basis: 'scaled' });
      expect(estimate(one, 200)!.price).toBeCloseTo(146.41, 1);
      // Between two sizes that follow the rule it lands on the rule
      expect(estimate([size(50, 100 * 0.5 ** 0.55), size(200, 100 * 2 ** 0.55)], 100)!.price).toBeCloseTo(100, 5);
    });

    it('leans on the sizes that are near and that many shops list', () => {
      // 50 ml says a 100 ml bottle is 117; one shop's 200 ml says 683
      const price = estimate([size(50, 80, 5), size(200, 1000, 1)], 100)!.price;
      expect(price).toBeGreaterThan(117);
      expect(price).toBeLessThan(170);
      // Listed equally often, the nearer size counts for more
      const near = estimate([size(90, 100), size(500, 5000)], 100)!.price;
      expect(near).toBeLessThan(200);
    });

    it('for a sample or travel size is steeper, and uses every size', () => {
      expect(estimate([size(100, 100)], 10)!.price).toBeCloseTo(100 * 0.1 ** 0.8, 5);
      expect(estimate([size(2, 15)], 8)!.price).toBeCloseTo(15 * 4 ** 0.8, 5);
    });

    it('for a bottle is never made from samples alone', () => {
      expect(estimate([size(2, 15), size(8, 24)], 100)).toBeNull();
      expect(estimate([], 100)).toBeNull();
      // ...and samples do not pull a bottle's estimate when bottles are listed
      expect(estimate([size(2, 15, 9), size(100, 100)], 50)!.price).toBeCloseTo(100 * 0.5 ** 0.55, 5);
    });
  });
});

describe('exchange rates', () => {
  const file = (day: string, more = '') => `<?xml version="1.0" encoding="UTF-8"?>
<gesmes:Envelope xmlns:gesmes="http://www.gesmes.org/xml/2002-08-01" xmlns="http://www.ecb.int/vocabulary/2002-08-01/eurofxref">
	<gesmes:subject>Reference rates</gesmes:subject>
	<Cube>
		<Cube time='${day}'>
			<Cube currency='USD' rate='1.1600'/>
			<Cube currency='RON' rate='5.0900'/>
			<Cube currency='GBP' rate='0.8750'/>
${more || 'JPY BGN CZK DKK HUF PLN SEK CHF ISK NOK TRY AUD BRL CAD CNY HKD IDR'.split(' ').map((c) => `\t\t\t<Cube currency='${c}' rate='2.5'/>`).join('\n')}
		</Cube>
	</Cube>
</gesmes:Envelope>`;
  const real = transport.get;
  let asked: string[];
  let reply: () => PageResponse;
  beforeEach(() => {
    asked = [];
    for (const table of ['upstream_requests', 'upstream_state', 'exchange_rates']) mem.prepare(`DELETE FROM ${table}`).run();
    transport.noGap = true;
    transport.get = async (url: string) => { asked.push(url); return reply(); };
    reply = () => ({ status: 200, body: file('2026-12-01'), redirect: '' });
  });
  afterAll(() => { transport.get = real; transport.noGap = false; });

  it('are read from the bank\'s file', () => {
    const read = parseRates(file('2026-12-01'))!;
    expect(read.day).toBe('2026-12-01');
    expect(read.perEuro).toMatchObject({ EUR: 1, USD: 1.16, RON: 5.09, GBP: 0.875 });
    expect(parseRates(file('2026-12-01').replace(/'/g, '"'))?.perEuro.USD).toBe(1.16);
  });

  it('are refused from anything else', () => {
    expect(parseRates('<html>Just a moment</html>')).toBeNull();
    // A file with a handful of currencies is not the bank's list
    expect(parseRates(file('2026-12-01', "\t\t\t<Cube currency='JPY' rate='180'/>"))).toBeNull();
    expect(parseRates(file('2026-12-01').replace("currency='USD'", "currency='XXX'"))).toBeNull();
    expect(parseRates(file('today'))).toBeNull();
  });

  it('turn an amount into another currency through the euro', () => {
    const table = parseRates(file('2026-12-01'));
    expect(convert(116, 'USD', 'EUR', table)).toBeCloseTo(100, 6);
    expect(convert(116, 'USD', 'RON', table)).toBeCloseTo(509, 6);
    expect(convert(50, 'USD', 'USD', null)).toBe(50);
    expect(convert(50, 'USD', 'EUR', null)).toBeNull();
    expect(convert(50, 'USD', 'XYZ', table)).toBeNull();
  });

  it('are stored, and not asked for again while they are fresh', async () => {
    expect(rates()).toBeNull();
    await refreshRates();
    expect(asked).toEqual(['https://www.ecb.europa.eu/stats/eurofxref/eurofxref-daily.xml']);
    expect(rates()).toMatchObject({ day: '2026-12-01', perEuro: { USD: 1.16 } });
    await refreshRates();
    expect(asked).toHaveLength(1);
    // Six hours on they are looked for again
    mem.prepare('UPDATE exchange_rates SET fetched_at = ?').run(now() - 7 * HOUR);
    reply = () => ({ status: 200, body: file('2026-12-02'), redirect: '' });
    await refreshRates();
    expect(asked).toHaveLength(2);
    expect(rates()!.day).toBe('2026-12-02');
  });

  it('keep the last ones when the file cannot be read, and wait an hour before asking again', async () => {
    await refreshRates();
    mem.prepare('UPDATE exchange_rates SET fetched_at = ?').run(now() - 7 * HOUR);
    reply = () => ({ status: 500, body: 'error', redirect: '' });
    await refreshRates();
    await refreshRates();
    expect(asked).toHaveLength(2);
    expect(rates()!.day).toBe('2026-12-01');
    mem.prepare('UPDATE exchange_rates SET tried_at = ?').run(now() - 2 * HOUR);
    reply = () => ({ status: 200, body: '<html></html>', redirect: '' });
    await refreshRates();
    expect(asked).toHaveLength(3);
    expect(rates()!.day).toBe('2026-12-01');
  });
});

describe('stored offers', () => {
  const offers: Offer[] = [{ shop: 'a', ml: 100, price: 140, currency: 'USD', link: null }];
  beforeEach(() => mem.prepare('DELETE FROM market_offers').run());

  it('are fresh for a week', () => {
    expect(held(1, 'us')).toBeNull();
    store(1, offers, 'us');
    expect(held(1, 'us')).toMatchObject({ offers, due: false });
    expect(Math.abs(held(1, 'us')!.at! - now())).toBeLessThan(5);
    mem.prepare('UPDATE market_offers SET fetched_at = ? WHERE id = 1').run(now() - 6 * DAY);
    expect(held(1, 'us')!.due).toBe(false);
    mem.prepare('UPDATE market_offers SET fetched_at = ? WHERE id = 1').run(now() - 8 * DAY);
    expect(held(1, 'us')!.due).toBe(true);
  });

  it('an empty list is kept as "no shop offers it"', () => {
    store(2, [], 'us');
    expect(held(2, 'us')).toMatchObject({ offers: [], due: false });
  });

  it('stay when a later reading fails, which is tried again after six hours', () => {
    storeUnread(3, 'us');
    expect(held(3, 'us')).toMatchObject({ offers: null, at: null, due: false });
    mem.prepare('UPDATE market_offers SET tried_at = ? WHERE id = 3').run(now() - 7 * HOUR);
    expect(held(3, 'us')!.due).toBe(true);
    store(4, offers, 'us');
    mem.prepare('UPDATE market_offers SET fetched_at = ? WHERE id = 4').run(now() - 8 * DAY);
    storeUnread(4, 'us');
    expect(held(4, 'us')).toMatchObject({ offers, due: false });
  });

  it('are kept per market, each read and aged by itself', () => {
    const euro: Offer[] = [{ shop: 'douglas.de', ml: 100, price: 96, currency: 'EUR', link: null }];
    store(5, offers, 'us');
    expect(held(5, 'eu')).toBeNull();
    store(5, euro, 'eu');
    expect(held(5, 'us')).toMatchObject({ offers });
    expect(held(5, 'eu')).toMatchObject({ offers: euro, due: false });
    // With no market named, they are this server's own view: the US shops
    expect(held(5, 'us')).toMatchObject({ offers });
    mem.prepare("UPDATE market_offers SET fetched_at = ? WHERE id = 5 AND market = 'eu'").run(now() - 8 * DAY);
    expect(held(5, 'eu')!.due).toBe(true);
    expect(held(5, 'us')!.due).toBe(false);
    storeUnread(6, 'eu');
    expect(held(6, 'eu')).toMatchObject({ offers: null });
    expect(held(6, 'us')).toBeNull();
  });

  it('stay as the last ones seen when the shops stop listing the perfume', () => {
    store(7, offers, 'eu');
    const seen = now() - 30 * DAY;
    mem.prepare('UPDATE market_offers SET seen_at = ?, fetched_at = ? WHERE id = 7').run(seen, seen);
    expect(held(7, 'eu')).toMatchObject({ seenAt: seen, at: seen, due: true });
    // Read again, and no shop lists it: the offers and the day they were seen stay, the reading is noted
    store(7, [], 'eu');
    const kept = held(7, 'eu')!;
    expect(kept).toMatchObject({ offers, seenAt: seen, due: false });
    expect(Math.abs(kept.at! - now())).toBeLessThan(5);
    // ...and again a week later
    store(7, [], 'eu');
    expect(held(7, 'eu')).toMatchObject({ offers, seenAt: seen });
    // Listed again: the new offers, seen now
    const back: Offer[] = [{ shop: 'b', ml: 100, price: 150, currency: 'USD', link: null }];
    store(7, back, 'eu');
    expect(held(7, 'eu')).toMatchObject({ offers: back });
    expect(Math.abs(held(7, 'eu')!.seenAt! - now())).toBeLessThan(5);
  });

  it('an empty reading where nothing was listed before stays "no shop offers it", also after a failed one', () => {
    store(8, [], 'eu');
    expect(held(8, 'eu')).toMatchObject({ offers: [], seenAt: null });
    store(8, [], 'eu');
    expect(held(8, 'eu')).toMatchObject({ offers: [], seenAt: null });
    storeUnread(9, 'eu');
    store(9, [], 'eu');
    expect(held(9, 'eu')).toMatchObject({ offers: [], seenAt: null });
  });
});

describe('the price history', () => {
  beforeEach(() => { mem.prepare('DELETE FROM market_offers').run(); mem.prepare('DELETE FROM price_history').run(); });
  const euro = (shop: string, ml: number, price: number, currency = 'EUR'): Offer => ({ shop, ml, price, currency, link: null });
  const today = () => new Date().toISOString().slice(0, 10);

  it('keeps each size\'s price on the day it was read, per market', () => {
    store(1, [euro('a.de', 100, 96), euro('b.de', 100, 102.99), euro('a.de', 60, 67.99)], 'eu');
    store(1, [euro('x.com', 100, 142, 'USD')], 'us');
    expect(history(1, 'eu')).toEqual([
      { day: today(), ml: 60, price: 67.99, low: 67.99, high: 67.99, shops: 1, currency: 'EUR' },
      { day: today(), ml: 100, price: 99.5, low: 96, high: 102.99, shops: 2, currency: 'EUR' },
    ]);
    expect(history(1, 'us')).toEqual([{ day: today(), ml: 100, price: 142, low: 142, high: 142, shops: 1, currency: 'USD' }]);
    expect(history(2, 'eu')).toEqual([]);
  });

  it('has one price a day: a second reading the same day replaces the first, another day adds to it', () => {
    store(1, [euro('a.de', 100, 96)], 'eu');
    mem.prepare("UPDATE price_history SET day = '2026-11-25' WHERE id = 1").run();
    store(1, [euro('a.de', 100, 99)], 'eu');
    store(1, [euro('a.de', 100, 101), euro('b.de', 100, 105)], 'eu');
    expect(history(1, 'eu').map((point) => [point.day, point.price, point.shops])).toEqual([['2026-11-25', 96, 1], [today(), 103, 2]]);
  });

  it('is of the market\'s own currency only, and a reading without offers adds nothing', () => {
    store(1, [euro('a.de', 100, 96), euro('odd.com', 100, 150, 'USD')], 'eu');
    expect(history(1, 'eu')).toEqual([{ day: today(), ml: 100, price: 96, low: 96, high: 96, shops: 1, currency: 'EUR' }]);
    store(3, [], 'eu');
    expect(history(3, 'eu')).toEqual([]);
  });
});

describe('offers stored before there were two markets', () => {
  it('are taken over once as this server\'s own view, the US shops, and what is there is not replaced', () => {
    const old = JSON.stringify([{ shop: 'sephora.com', ml: 100, price: 135, currency: 'USD', link: null }]);
    mem.prepare('DELETE FROM market_offers').run();
    mem.prepare('DELETE FROM price_offers').run();
    mem.prepare('INSERT INTO price_offers (id, offers, fetched_at, tried_at) VALUES (901, ?, 1000, 0), (902, ?, 2000, 0), (903, NULL, NULL, 3000), (904, ?, 4000, 0)').run(old, '[]', old);
    store(904, [{ shop: 'newer.com', ml: 50, price: 80, currency: 'USD', link: null }], 'us');
    catalog.initCatalog();
    expect(held(901, 'us')).toMatchObject({ offers: [{ shop: 'sephora.com', ml: 100, price: 135 }], at: 1000, seenAt: 1000 });
    expect(held(902, 'us')).toMatchObject({ offers: [], at: 2000, seenAt: null });
    expect(held(903, 'us')).toMatchObject({ offers: null, at: null });
    expect(held(904, 'us')).toMatchObject({ offers: [{ shop: 'newer.com' }] });
    expect(held(901, 'eu')).toBeNull();
    // The old table is left as it was
    expect((mem.prepare('SELECT COUNT(*) AS n FROM price_offers').get() as { n: number }).n).toBe(4);
  });
});

describe('the answer', () => {
  const o = (shop: string, ml: number, price: number, currency = 'USD'): Offer => ({ shop, ml, price, currency, link: `https://www.${shop}/x` });
  const offers = [o('sephora.com', 100, 135), o('jomashop.com', 100, 120.5), o('macys.com', 100, 142), o('sephora.com', 50, 99), o('jomashop.com', 2, 9.99)];
  const at = Date.UTC(2026, 11, 1, 12) / 1000;
  const stored = { offers, at, seenAt: at, due: false };
  const table = { day: '2026-12-01', perEuro: { EUR: 1, USD: 1.16, RON: 5.09 } };

  it('is in the shops\' currency, for the usual bottle, with every size and offer', () => {
    expect(answer(7, stored, {}, null)).toEqual({
      id: 7,
      currency: 'USD',
      asOf: '2026-12-01T12:00:00.000Z',
      listed: true,
      estimate: { ml: 100, price: 135, basis: 'shops', low: 120.5, high: 142, shops: 3 },
      sizes: [
        { ml: 2, price: 9.99, low: 9.99, high: 9.99, shops: 1 },
        { ml: 50, price: 99, low: 99, high: 99, shops: 1 },
        { ml: 100, price: 135, low: 120.5, high: 142, shops: 3 },
      ],
      offers: [
        { shop: 'jomashop.com', ml: 2, price: 9.99 },
        { shop: 'sephora.com', ml: 50, price: 99 },
        { shop: 'jomashop.com', ml: 100, price: 120.5 },
        { shop: 'sephora.com', ml: 100, price: 135 },
        { shop: 'macys.com', ml: 100, price: 142 },
      ],
    });
  });

  it('is for the size asked for, scaled when no shop lists it', () => {
    expect(answer(7, stored, { ml: 50 }, null).estimate).toEqual({ ml: 50, price: 99, basis: 'shops', low: 99, high: 99, shops: 1 });
    const scaled = answer(7, stored, { ml: 75 }, null).estimate!;
    expect(scaled).toEqual({ ml: 75, price: expect.any(Number), basis: 'scaled' });
    expect(scaled.price).toBeGreaterThan(99);
    expect(scaled.price).toBeLessThan(135);
    // Whole cents
    expect(scaled.price).toBe(Math.round(scaled.price * 100) / 100);
  });

  it('is converted with the day\'s rate, and says which day', () => {
    const eur = answer(7, stored, { currency: 'EUR' }, table);
    expect(eur).toMatchObject({ currency: 'EUR', rateDay: '2026-12-01', estimate: { ml: 100, price: 116.38, low: 103.88, high: 122.41 } });
    expect(eur.offers[0]).toEqual({ shop: 'jomashop.com', ml: 2, price: 8.61 });
    expect(answer(7, stored, { currency: 'RON' }, table).estimate!.price).toBe(592.37);
    // No conversion, no rate day
    expect(answer(7, stored, { currency: 'USD' }, table).rateDay).toBeUndefined();
  });

  it('says so when nothing is known', () => {
    expect(answer(7, null, {}, null)).toEqual({ id: 7, currency: null, estimate: null, sizes: [], offers: [] });
    expect(answer(7, { offers: [], at, seenAt: null, due: false }, { currency: 'EUR', ml: 100 }, table)).toEqual({ id: 7, currency: 'EUR', estimate: null, sizes: [], offers: [] });
    expect(answer(7, { offers: null, at: null, seenAt: null, due: false }, {}, null).estimate).toBeNull();
    // Only a sample is listed: no bottle price is made up
    expect(answer(7, { offers: [o('jomashop.com', 2, 9.99)], at, seenAt: at, due: false }, {}, null)).toMatchObject({ estimate: null, sizes: [{ ml: 2 }] });
  });

  it('says whose shops the prices are from', () => {
    expect(answer(7, stored, {}, null, { market: 'us' })).toMatchObject({ market: 'us', listed: true });
    expect(answer(7, stored, {}, null).market).toBeUndefined();
    // Nothing known: no market, and nothing said about listing
    const none = answer(7, { offers: [], at, seenAt: null, due: false }, {}, null, { market: 'eu' });
    expect(none.market).toBeUndefined();
    expect(none.listed).toBeUndefined();
  });

  it('says when the shops no longer list it: the prices are the last ones seen, on that day', () => {
    const later = at + 40 * DAY;
    const gone = answer(7, { offers, at: later, seenAt: at, due: false }, {}, null, { market: 'eu' });
    expect(gone).toMatchObject({ listed: false, asOf: '2026-12-01T12:00:00.000Z', estimate: { ml: 100, price: 135 } });
    // Listed at the last reading: the day of that reading
    expect(answer(7, { offers, at: later, seenAt: later, due: false }, {}, null)).toMatchObject({ listed: true, asOf: new Date(later * 1000).toISOString() });
  });

  it('leaves out offers of another product, told by the perfume\'s name', () => {
    const mixed = { offers: [
      { shop: 'a.de', ml: 120, price: 139, currency: 'EUR', link: 'https://a.de/mancera-cedrat-boise-120ml' },
      { shop: 'b.de', ml: 120, price: 139, currency: 'EUR', link: 'https://b.de/mancera-cedrat-boise-edp' },
      { shop: 'c.de', ml: 120, price: 97.99, currency: 'EUR', link: 'https://c.de/mancera-intense-cedrat-boise-extrait' },
    ], at, seenAt: at, due: false };
    expect(answer(7, mixed, {}, null).estimate).toMatchObject({ shops: 3, low: 97.99 });
    expect(answer(7, mixed, {}, null, { name: 'Mancera Cedrat Boise' }).estimate).toMatchObject({ shops: 2, price: 139, low: 139 });
    expect(answer(7, mixed, {}, null, { name: 'Mancera Cedrat Boise' }).offers).toHaveLength(2);
  });

  it('a market gives a price when the size, or else the usual bottle, can be worked out from its offers', () => {
    expect(givesPrice(stored, undefined)).toBe(true);
    expect(givesPrice(stored, 75)).toBe(true);
    expect(givesPrice(null, 100)).toBe(false);
    expect(givesPrice({ offers: [], at, seenAt: null, due: false }, undefined)).toBe(false);
    expect(givesPrice({ offers: null, at: null, seenAt: null, due: false }, undefined)).toBe(false);
    // Only a sample: no bottle, though the sample itself has a price
    const sample = { offers: [o('jomashop.com', 2, 9.99)], at, seenAt: at, due: false };
    expect(givesPrice(sample, undefined)).toBe(false);
    expect(givesPrice(sample, 100)).toBe(false);
    expect(givesPrice(sample, 2)).toBe(true);
    // Only another product's offers: none of the perfume's own
    const other = { offers: [{ shop: 'a.de', ml: 100, price: 20, currency: 'EUR', link: 'https://a.de/dior-sauvage-tester' }, { shop: 'b.de', ml: 2, price: 5, currency: 'EUR', link: 'https://b.de/dior-sauvage-sample' }], at, seenAt: at, due: false };
    expect(givesPrice(other, 100)).toBe(true);
    expect(givesPrice(other, 100, 'Dior Sauvage')).toBe(false);
  });

  it('needs exchange rates only when an amount has to be converted', () => {
    expect(needsRates(stored, undefined)).toBe(false);
    expect(needsRates(stored, 'USD')).toBe(false);
    expect(needsRates(stored, 'EUR')).toBe(true);
    expect(needsRates(null, 'EUR')).toBe(false);
    // Shops asking in two currencies: all amounts go into the one most of them use
    const mixed = { offers: [...offers, o('flaconi.de', 100, 100, 'EUR')], at, seenAt: at, due: false };
    expect(needsRates(mixed, undefined)).toBe(true);
    expect(answer(7, mixed, {}, table)).toMatchObject({ currency: 'USD', estimate: { ml: 100, shops: 4, price: 127.75 } });
    // ...and an offer that cannot be converted is left out
    expect(answer(7, mixed, {}, null).estimate).toMatchObject({ shops: 3, price: 135 });
  });
});
