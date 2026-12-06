import Database from 'better-sqlite3';

const mem = new Database(':memory:');
jest.mock('../../src/database/database', () => ({ __esModule: true, default: { getDb: () => mem } }));

import * as catalog from '../../src/catalog/catalog';
import { transport, PageResponse } from '../../src/catalog/upstream';
import {
  sizeInMl, sizeInText, parseOffers, bySize, usualSize, estimate, parseRates, convert, answer,
  held, store, storeUnread, refreshRates, startRates, rates, needsRates, mainCurrency, Offer,
  ownOffers, givesPrice, history, settled, takeOver, listedNow,
} from '../../src/catalog/prices';
import { marketOrder, marketFor, marketCurrency, marketSearch, MARKETS } from '../../src/catalog/markets';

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
  it('allows surrounding spaces and no space before the unit, but no text after it', () => {
    expect([' 50 ml ', '50ml', '50 ml bottle', 'bottle 50 ml'].map(sizeInMl)).toEqual([50, 50, null, null]);
    expect([sizeInMl('2000 ml'), sizeInMl('2001 ml')]).toEqual([2000, null]);
  });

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
    // Large bottles come in fifties: 17 oz is 500 ml, not 505
    expect(['17 oz', '16.9 oz', '10 oz', '8.4 oz', '8 oz', '12 oz', '33.8 oz'].map(sizeInMl)).toEqual([500, 500, 300, 250, 240, 350, 1000]);
  });
  it('a millilitre size one short of a round one is that round one, on a shop\'s offer', () => {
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
  it('accepts ounces with a fluid prefix', () => {
    expect(sizeInText('2.5 fl oz')).toBe(75);
    expect(sizeInText('50 ml 3.4 fl oz')).toBe(50);
  });

  it('is taken as printed: millilitres on a bottle or typed by its owner are not rounded to a shop\'s sizes', () => {
    expect(['Sauvage 24 ml', 'Le Beau 74 ml', '29 ml', 'Layton 124ml'].map(sizeInText)).toEqual([24, 74, 29, 124]);
    // ...so two sizes that differ by one stay two, and the text names no single size
    expect(sizeInText('24 ml + 25 ml')).toBeNull();
    // Ounces on a label are still the round size they stand for
    expect(sizeInText('EAU DE PARFUM 1.6 FL.OZ.')).toBe(50);
  });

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
  it('reads HTTP shop destinations and rejects other protocols', () => {
    const link = (target: string) => `https://affiliate.example/?murl=${encodeURIComponent(target)}`;
    const read = parseOffers(page(
      card('a.com', '20', '50 ml', { href: link('http://a.com/perfume') }),
      card('b.com', '30', '50 ml', { href: link('ftp://b.com/perfume') }),
    ), 'us');
    expect(read.map((offer) => [offer.price, offer.link])).toEqual([[20, 'http://a.com/perfume'], [30, null]]);
  });

  it('ignores a card without its shop image', () => {
    const html = page(card('a.com', '20.00', '50 ml')).replace(/<img[^>]*class="prog_img"[^>]*>/, '');
    expect(parseOffers(html, 'us')).toEqual([]);
  });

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
    expect(parseOffers(page(card('a.co.uk', '89.95', '100 ml', { sign: '£' })), 'us')[0]).toMatchObject({ price: 89.95, currency: 'GBP' });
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

describe('which offers are the perfume\'s own bottle', () => {
  const at = (shop: string, page: string | null, ml = 100, price = 100): Offer => ({ shop, ml, price, currency: 'EUR', link: page === null ? null : `https://www.${shop}/${page}` });
  const shops = (offers: Offer[]) => offers.map((offer) => `${offer.shop} ${offer.price}`);

  it('keeps unlabelled offers when only one readable shop names another strength', () => {
    const offers = [at('a.com', 'sauvage-eau-de-toilette'), at('b.com', 'sauvage'), at('c.com', null)];
    expect(shops(ownOffers(offers, { house: 'Dior', name: 'Sauvage', version: 'Parfum' }))).toEqual(['b.com 100', 'c.com 100']);
  });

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
    expect(shops(ownOffers(offers, { house: 'Mancera', name: 'Cedrat Boise' }))).toEqual(['essenza-nobile.de 139', 'brasty.de 78.96', 'breuninger.com 174']);
    expect(shops(ownOffers([at('a.com', 'jpg-le-male-elixir-125-ml'), at('b.com', 'jean-paul-gaultier-le-male-125-ml')], { house: 'Jean Paul Gaultier', name: 'Le Mâle' }))).toEqual(['b.com 100']);
  });

  it('keeps a word that is part of the perfume\'s own name', () => {
    const offers = [at('a.com', 'jpg-le-male-elixir-125-ml'), at('b.com', 'jean-paul-gaultier-le-male-parfum-4-2-oz')];
    expect(ownOffers(offers, { house: 'Jean Paul Gaultier', name: 'Le Mâle Elixir' })).toHaveLength(2);
    expect(ownOffers([at('a.com', 'armaf-club-de-nuit-intense-man-edt'), at('b.com', 'armaf-cdnim-105ml')], { house: 'Armaf', name: 'Club de Nuit Intense Man' })).toHaveLength(2);
    // ...also in the plural
    expect(ownOffers([at('a.com', 'afnan-supremacy-gift-set'), at('b.com', 'afnan-supremacy')], { house: 'Afnan', name: 'Supremacy Gift Sets' })).toHaveLength(2);
    // Words are compared whole: "Angel" has no "gel", "Sunset" no "set"
    expect(shops(ownOffers([at('a.com', 'mugler-angel-gel-200ml', 200, 30), at('b.com', 'mugler-angel-eau-de-parfum')], { house: 'Mugler', name: 'Angel' }))).toEqual(['b.com 100']);
    expect(shops(ownOffers([at('a.com', 'maison-sunset-set', 100, 60), at('b.com', 'maison-sunset-edp')], { house: 'Maison', name: 'Sunset' }))).toEqual(['b.com 100']);
  });

  it('leaves out an "intense" that only some shops\' pages carry, wherever it stands', () => {
    // "Y Eau de Parfum Intense" beside "Y": another perfume
    const y = [at('douglas.de', 'yves-saint-laurent-y-eau-de-parfum-100ml', 100, 92), at('flaconi.de', 'yves-saint-laurent-y-eau-de-parfum-intense-100-ml', 100, 108)];
    expect(shops(ownOffers(y, { house: 'Yves Saint Laurent', name: 'Y Eau de Parfum' }))).toEqual(['douglas.de 92']);
    // ...and the entry that is the Intense keeps them all
    expect(ownOffers(y, { house: 'Yves Saint Laurent', name: 'Y Eau de Parfum Intense' })).toHaveLength(2);
    // Before the concentration as well: L'Aventure Intense is another perfume
    expect(shops(ownOffers([at('brasty.de', 'al-haramain-l-aventure-intense-eau-de-parfum-100-ml'), at('b.de', 'al-haramain-l-aventure-eau-de-parfum')], { house: 'Al Haramain', name: 'L\'Aventure' }))).toEqual(['b.de 100']);
    // How an edition is marketed says nothing about the product
    expect(ownOffers([at('a.com', 'amber-oud-rouge-edition-eau-de-parfum'), at('b.com', 'al-haramain-amber-oud-rouge')], { house: 'Al Haramain', name: 'Amber Oud Rouge' })).toHaveLength(2);
  });

  it('leaves out the perfume without an edition word that its name has and most shops\' pages carry', () => {
    // Under Dior Homme Intense, 1 December 2026: three shops' pages are Dior Homme
    const pages = ['christian-dior-dior-homme-intense-edp-spray', 'dior-homme-intense-eau-de-parfum-spray-3.4-oz', 'products/dior/dior-homme-intense-cologne', 'dior-homme-intense-100ml'];
    const offers = [...pages.map((page, i) => at(`s${i}.com`, page, 100, 165 + i)), at('macys.com', 'dior-homme-eau-de-toilette-spray-3.4-oz', 100, 142), at('maxaroma.com', 'fragrance/men-fragrances/christian-dior-dior-homme/pid/40097/3', 100, 135), at('douglas.de', 'de/p/3001016002', 100, 170), at('flaconi.de', null, 100, 171)];
    const kept = shops(ownOffers(offers, { house: 'Dior', name: 'Dior Homme Intense' }));
    expect(kept).toEqual(['s0.com 165', 's1.com 166', 's2.com 167', 's3.com 168', 'douglas.de 170', 'flaconi.de 171']);
    // A page address that carries the house alone, or only a word for a version, does not name the perfume:
    // it is not held to carry any word
    expect(ownOffers([...offers.slice(0, 4), at('sephora.de', 'dior/p-463219', 100, 172), at('lyko.com', 'dior-eau-de-parfum-100ml', 100, 173)], { house: 'Dior', name: 'Dior Homme Intense' })).toHaveLength(6);
    // ...also when the perfume's own version has such words: "eau de parfum" in a page address names no perfume
    expect(ownOffers([...offers.slice(0, 4), at('lyko.com', 'dior-eau-de-parfum-100ml', 100, 173)], { house: 'Dior', name: 'Dior Homme Intense', version: 'Eau de Parfum' })).toHaveLength(5);
    // Dior Homme itself keeps its own and loses the Intense
    expect(shops(ownOffers(offers.slice(3), { house: 'Dior', name: 'Dior Homme' }))).toEqual(['macys.com 142', 'maxaroma.com 135', 'douglas.de 170', 'flaconi.de 171']);
    // Only when most pages that name the perfume carry the word: one page in three is no rule
    expect(ownOffers([at('a.com', 'dior-homme-intense'), at('b.com', 'dior-homme-100ml'), at('c.com', 'dior-homme-edp')], { house: 'Dior', name: 'Dior Homme Intense' })).toHaveLength(3);
  });

  it('leaves out testers, refills and sets, in the shops\' languages', () => {
    const bottle = at('a.com', 'dior-sauvage-eau-de-toilette-100ml');
    for (const page of [
      'christian-dior-mens-sauvage-edt-spray-3-4-oz-tester-fragrances', 'dior-mens-sauvage-eau-de-toilette-refill-10-oz', 'dior/sauvage/dior-sauvage-refill-eau-de-toilette-300ml.aspx',
      'creed-aventus-recharges-set-edp-10-ml', 'delina-travel-set-reiseset-etui-fuer-damen', 'y-cologne/Yves-Saint-Laurent/mens-Gift+Sets/gs/en_US/31302', 'dior-sauvage-nachfüllung-300-ml',
      'dior-sauvage-deodorant-spray-150ml', 'dior-sauvage-after-shave-lotion-100-ml', 'sauvage-shower-gel-200ml', 'dior-sauvage-hair-mist',
    ]) expect(shops(ownOffers([bottle, at('b.com', page, 100, 50)], { house: 'Dior', name: 'Sauvage' }))).toEqual(['a.com 100']);
    // A bottle that can be refilled is the bottle
    for (const page of ['dior-sauvage-edt-vapo-refillable-30ml.aspx', 'dior-sauvage-eau-de-toilette-nachfuellbar', 'sauvage-eau-de-toilette-rechargeable', 'tom-ford-oud-wood-eau-de-parfum-travel-spray']) {
      expect(ownOffers([bottle, at('b.com', page)], { house: 'Dior', name: 'Sauvage' })).toHaveLength(2);
    }
  });

  it('leaves out what is never the bottle even when no page says otherwise', () => {
    // The only offer with a page address is a tester; and when every one is
    expect(ownOffers([at('jomashop.com', 'dior-sauvage-edt-tester'), at('macys.com', null)], { house: 'Dior', name: 'Sauvage' }).map((o) => o.shop)).toEqual(['macys.com']);
    expect(ownOffers([at('a.com', 'dior-sauvage-tester'), at('b.com', 'sauvage-edt-tester-100ml')], { house: 'Dior', name: 'Sauvage' })).toEqual([]);
    expect(ownOffers([at('a.com', 'dior-sauvage-gift-set'), at('b.com', 'sauvage-deodorant-stick')], { house: 'Dior', name: 'Sauvage' })).toEqual([]);
    // ...unless the perfume itself is named so
    expect(ownOffers([at('a.com', 'jo-malone-discovery-set')], { house: 'Jo Malone', name: 'Discovery Set' })).toHaveLength(1);
  });

  it('leaves out the other strength than the perfume\'s stated version', () => {
    // Under Armaf Club de Nuit Intense Man (Parfum), 2 December 2026: four of the EU shops' pages are the eau de toilette
    const offers = [
      at('notino.de', 'armaf/club-de-nuit-men-intense-eau-de-toilette-fuer-herren/p-654777/', 105, 26.9),
      at('beautycos.de', 'armaf-club-de-nuit-intense-man-edt-105-ml-1756991800', 105, 36.25),
      at('parfumdreams.de', 'Armaf/Club-de-Nuit/Intense-Man-Parfum', 105, 44.95),
      at('flaconi.de', 'armaf-club-de-nuit-intense-man-eau-de-parfum', 105, 46),
      at('douglas.de', null, 105, 45),
    ];
    const parfum = { house: 'Armaf', name: 'Club de Nuit Intense Man', version: 'Parfum' };
    expect(shops(ownOffers(offers, parfum))).toEqual(['parfumdreams.de 44.95', 'flaconi.de 46', 'douglas.de 45']);
    // The eau de toilette of that name keeps its own and loses the stronger ones that say so
    expect(shops(ownOffers(offers, { ...parfum, version: 'Eau de Toilette' }))).toEqual(['notino.de 26.9', 'beautycos.de 36.25', 'parfumdreams.de 44.95', 'douglas.de 45']);
    // Every page that says how strong it is says the other strength: the whole list is the other product, the silent offers too
    const allToilette = offers.filter((offer) => !['parfumdreams.de', 'flaconi.de'].includes(offer.shop));
    expect(ownOffers(allToilette, parfum)).toEqual([]);
    expect(ownOffers(allToilette, { ...parfum, version: 'Eau de Toilette' })).toHaveLength(3);
    // ...which one such page alone does not show
    expect(shops(ownOffers(allToilette.slice(1), parfum))).toEqual(['douglas.de 45']);
    // An offer whose page can be read and does not say the other strength stays: it may well be the parfum
    expect(shops(ownOffers([...allToilette, at('parfumdreams.de', 'Armaf/Club-de-Nuit/Intense-Man-Parfum', 105, 44.95)], parfum))).toEqual(['parfumdreams.de 44.95']);
    // No version stated: nothing to contradict
    expect(ownOffers(offers, { house: parfum.house, name: parfum.name })).toHaveLength(5);
    expect(ownOffers(offers, { house: parfum.house, name: parfum.name, version: null })).toHaveLength(5);
  });

  it('does not tell eau de parfum, parfum and extrait apart: shops write them for one another', () => {
    const offers = [at('macys.com', 'jean-paul-gaultier-le-male-le-parfum-eau-de-parfum-spray-4.2-oz'), at('beautycos.de', 'hermes-terre-d-hermes-pure-parfum-edp-75-ml'), at('x.de', 'maison-crivelli-hibiscus-mahajad-extrait-de-parfum')];
    for (const version of ['Parfum', 'Eau de Parfum', 'Extrait de Parfum', 'Eau de Parfum Intense']) expect(ownOffers(offers, { house: 'Whatever', name: 'Anything', version })).toHaveLength(3);
    // A page that says both, or a bare "parfum" or "cologne" in a page address, says nothing
    const vague = [at('a.de', 'herren-parfum/dior-sauvage'), at('fragrancex.com', 'products/dior/sauvage-cologne'), at('b.de', 'sauvage-eau-de-toilette-und-eau-de-parfum')];
    expect(ownOffers(vague, { house: 'Dior', name: 'Sauvage', version: 'Eau de Toilette' })).toHaveLength(3);
    expect(ownOffers(vague, { house: 'Dior', name: 'Sauvage', version: 'Eau de Parfum' })).toHaveLength(3);
    // In the perfume's own version a bare word is its concentration
    expect(ownOffers([at('a.de', 'chanel-no-5-eau-de-toilette')], { house: 'Chanel', name: 'N°5', version: 'Parfum' })).toEqual([]);
    expect(ownOffers([at('a.de', 'acqua-di-parma-colonia-eau-de-parfum')], { house: 'Acqua di Parma', name: 'Colonia', version: 'Cologne' })).toEqual([]);
  });

  it('keeps a word that every shop\'s page carries: it belongs to the product', () => {
    // A perfume mist that the catalog names without "mist"
    expect(ownOffers([at('macys.com', 'sol-de-janeiro-cheirosa-71-perfume-mist-8.11-oz.')], { house: 'Sol de Janeiro', name: 'Cheirosa \'71' })).toHaveLength(1);
    expect(ownOffers([at('macys.com', 'cheirosa-71-perfume-mist'), at('sephora.com', 'sol-de-janeiro-cheirosa-71-mist'), at('ulta.com', null)], { house: 'Sol de Janeiro', name: 'Cheirosa \'71' })).toHaveLength(3);
  });

  it('leaves out, of one shop\'s prices for one size, the offers whose page does not name the perfume when another of them does', () => {
    // As stored for Alezz Hersh 2 on 2 December 2026: the cheaper page is another perfume
    const hersh = { house: 'Alezz', name: 'Hersh 2', version: null };
    const listed = [
      at('jomashop.com', 'hersh-lahab-unisex-harsh-lahab-edp-spray-3-4-oz-fragrances-6287046770188.html', 100, 56.99),
      at('jomashop.com', 'alezz-oud-unisex-hersh-2-edp-spray-3-4-oz-fragrances-6287046770102.html', 100, 80.74),
    ];
    expect(shops(ownOffers(listed, hersh))).toEqual(['jomashop.com 80.74']);
    expect(bySize(ownOffers(listed, hersh))).toMatchObject([{ ml: 100, price: 80.74, shops: 1 }]);
    // Where every page names it, the pages cannot tell: both stay, and the size is left to the other shops
    const both = [
      at('scentamor.de', 'products/parfums-de-marly-delina', 75, 270),
      at('scentamor.de', 'products/parfums-de-marly-delina-exklusif', 75, 295),
      at('flaconi.de', 'parfums-de-marly-delina-75ml', 75, 285),
    ];
    expect(shops(ownOffers(both, { house: 'Parfums de Marly', name: 'Delina' }))).toEqual(['scentamor.de 270', 'scentamor.de 295', 'flaconi.de 285']);
    expect(bySize(ownOffers(both, { house: 'Parfums de Marly', name: 'Delina' }))).toMatchObject([{ ml: 75, price: 285, shops: 1 }]);
    // One price for both: nothing is left out for it
    const same = [at('jomashop.com', 'hersh-lahab-edp-3-4-oz', 100, 80.74), at('jomashop.com', 'alezz-hersh-2-edp-3-4-oz', 100, 80.74)];
    expect(ownOffers(same, hersh)).toHaveLength(2);
    // An offer whose page cannot be read is not the perfume when another page of the shop names it
    expect(shops(ownOffers([at('jomashop.com', null, 100, 56.99), at('jomashop.com', 'alezz-hersh-2-edp', 100, 80.74)], hersh))).toEqual(['jomashop.com 80.74']);
    // When no page names it, all stay: the shop's prices for the size then do not count (perShop)
    const unread = [at('jomashop.com', null, 100, 56.99), at('jomashop.com', null, 100, 80.74)];
    expect(ownOffers(unread, hersh)).toHaveLength(2);
    expect(bySize(ownOffers(unread, hersh))).toEqual([]);
    // A page names the perfume by its own name: neither the house nor the version need stand in the address
    const versioned = { house: 'Alezz', name: 'Hersh 2', version: 'Eau de Parfum' };
    const named = [at('jomashop.com', 'hersh-lahab-3-4-oz', 100, 56.99), at('jomashop.com', 'hersh-2-cologne-3-4-oz', 100, 80.74)];
    expect(shops(ownOffers(named, versioned))).toEqual(['jomashop.com 80.74']);
    // A word of the house in the perfume's name need not stand in the address either
    const armani = { house: 'Giorgio Armani', name: 'Armani Code Profumo' };
    const code = [at('jomashop.com', 'giorgio-armani-code-homme-edt-110', 110, 60), at('jomashop.com', 'code-profumo-eau-de-parfum-110', 110, 80)];
    expect(shops(ownOffers(code, armani))).toEqual(['jomashop.com 80']);
    // ...but an edition word of the name must: a page for plain Le Mâle does not name Le Mâle Elixir
    const elixir = { house: 'Jean Paul Gaultier', name: 'Le Mâle Elixir' };
    const males = [at('fragrancenet.com', 'jean-paul-gaultier-le-male-125ml', 125, 90), at('fragrancenet.com', 'jean-paul-gaultier-le-male-elixir-125ml', 125, 120)];
    expect(shops(ownOffers(males, elixir))).toEqual(['fragrancenet.com 120']);
  });

  it('keeps what it cannot read', () => {
    const unread: Offer[] = [at('a.com', null), { shop: 'b.com', ml: 100, price: 90, currency: 'EUR', link: 'not an address' }];
    expect(ownOffers(unread, { house: 'Anything', name: '' })).toHaveLength(2);
    // An address that cannot be decoded is read as it is written
    expect(ownOffers([at('c.com', 'x-%E0%A4%A-eau-de-parfum')], { house: 'Anything', name: '' })).toHaveLength(1);
    expect(ownOffers([at('c.com', 'x-%E0%A4%A-tester')], { house: 'Anything', name: '' })).toEqual([]);
    expect(ownOffers([], { house: 'Anything', name: '' })).toEqual([]);
  });

  it('reads the title of an offer whose address cannot be read; one with neither says nothing', () => {
    const unreadable = (shop: string, title?: string): Offer => ({ shop, ml: 105, price: 40, currency: 'EUR', link: 'not an address', ...(title ? { title } : {}) });
    // The title says it is a tester: left out, as it is when the address says so
    expect(ownOffers([unreadable('a.com', 'Sauvage Tester 100 ml')], { house: 'Dior', name: 'Sauvage' })).toEqual([]);
    // Neither an address nor a title: it goes with a list that is the other strength throughout, as an offer without a link does
    const toilette = [at('notino.de', 'armaf-club-de-nuit-intense-man-eau-de-toilette', 105), at('beautycos.de', 'armaf-club-de-nuit-intense-man-edt-105-ml', 105)];
    const parfum = { house: 'Armaf', name: 'Club de Nuit Intense Man', version: 'Parfum' };
    expect(ownOffers([...toilette, unreadable('b.com')], parfum)).toEqual([]);
    expect(shops(ownOffers([toilette[0], unreadable('b.com')], parfum))).toEqual(['b.com 40']);
  });
});

describe('the markets', () => {
  const all = MARKETS;
  it('are the EU\'s shops, asking in euros, and the US\'s, asking in dollars', () => {
    expect([...MARKETS].sort()).toEqual(['eu', 'us']);
    expect(MARKETS.map(marketCurrency)).toEqual(MARKETS.map((market) => ({ eu: 'EUR', us: 'USD' })[market]));
    // On the web each is searched as from a country of its own, its shops named to the search
    expect(marketSearch('eu')).toEqual({ country: 'DE', shops: 'online shops in the European Union' });
    expect(marketSearch('us')).toEqual({ country: 'US', shops: 'online shops in the United States' });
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

  it('keeps a larger bottle priced exactly as low as the smaller one', () => {
    expect(bySize([o('a', 50, 100), o('b', 50, 100), o('a', 100, 100)]).map((size) => size.ml)).toEqual([50, 100]);
  });

  it('breaks an equal-distance usual-size tie with the smaller bottle regardless of input order', () => {
    const sizes = bySize([o('a', 50, 50), o('a', 200, 100)]);
    expect(usualSize(sizes)).toBe(50);
    expect(usualSize([...sizes].reverse())).toBe(50);
  });

  it('is the middle of unambiguous shop prices, with each shop counting once per size', () => {
    const sizes = bySize([o('a', 100, 150), o('b', 100, 130), o('c', 100, 160), o('c', 100, 140), o('a', 50, 90), o('b', 50, 100)]);
    expect(sizes).toEqual([
      { ml: 50, price: 95, low: 90, high: 100, shops: 2 },
      { ml: 100, price: 140, low: 130, high: 150, shops: 2 },
    ]);
    expect(bySize([])).toEqual([]);
  });

  it('does not choose a product by taking its lowest, highest, or nearest price', () => {
    const offers: Offer[] = [
      { ...o('mixed', 75, 270), currency: 'EUR', link: null },
      { ...o('mixed', 75, 295), currency: 'EUR', link: null },
      { ...o('single', 75, 285), currency: 'EUR', link: null },
      { ...o('single', 75, 285), currency: 'EUR', link: null },
      { ...o('mixed', 30, 180), currency: 'EUR', link: null },
    ];
    for (const input of [offers, [...offers].reverse(), [...offers, offers[0]]]) {
      const result = answer(1, { offers: input, seenAt: null, at: null, fresh: true, due: false, retryIn: 0, failures: 0 }, { ml: 75 }, null);
      expect(result.offers).toEqual([o('mixed', 30, 180), o('single', 75, 285)]);
      expect(result.estimate).toEqual({ ml: 75, price: 285, basis: 'shops', low: 285, high: 285, shops: 1 });
    }
    expect(bySize([o('only', 100, 50), o('only', 100, 80)])).toEqual([]);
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

  it('does not price a sample from a bottle mislabeled as 1 ml', () => {
    const listed = (ml: number, prices: number[]) => prices.map((price, i) => o(`shop-${i}`, ml, price));
    const offers = [
      o('tiny', 1, 165), o('travel', 8, 39),
      ...listed(30, [130, 165, 225]),
      ...listed(75, [200, ...Array(11).fill(225), 230]),
      ...listed(125, [260.99, ...Array(14).fill(290), 295]),
      ...listed(200, [386.99, ...Array(6).fill(390), 396]),
    ];
    const sizes = bySize(offers);
    expect(sizes.map((size) => size.ml)).toEqual([8, 30, 75, 125, 200]);
    expect(estimate(sizes, 2)!.price).toBeCloseTo(12.03, 2);
  });

  it('keeps real samples, expensive travel sizes, and sizes without a comparison', () => {
    const cases = [
      [o('a', 1, 8), o('a', 50, 127.25), o('b', 50, 127.25), o('a', 100, 142), o('b', 100, 142)],
      [o('a', 2, 14.99), o('a', 8, 24.49), o('a', 100, 214.2), o('b', 100, 214.2)],
      [o('a', 11, 135), o('a', 35, 135), o('b', 35, 135), o('a', 70, 208), o('b', 70, 208)],
      [o('a', 1, 165)],
    ];
    for (const offers of cases) expect(bySize(offers).map((size) => size.ml)).toEqual([...new Set(offers.map((offer) => offer.ml))]);
  });

  it('the usual bottle counts every shop that lists the size, also one whose prices for it are not clear', () => {
    // US Dior Sauvage as stored on 2 December 2026: one shop lists 100 ml twice, at two prices
    const usd = (shop: string, ml: number, price: number): Offer => ({ shop, ml, price, currency: 'USD', link: null });
    const offers = [
      ...[['ecosmetics.com', 103.39], ['fragrancenet.com', 97.29], ['fragrancex.com', 95.42], ['jomashop.com', 71.24], ['macys.com', 75], ['sephora.com', 71]].map(([shop, price]) => usd(shop as string, 30, price as number)),
      ...[['fragrancenet.com', 132.99], ['fragrancex.com', 130.43], ['macys.com', 115], ['maxaroma.com', 102], ['sephora.com', 115]].map(([shop, price]) => usd(shop as string, 60, price as number)),
      ...[['fragrancenet.com', 149.79], ['fragrancenet.com', 161.69], ['fragrancex.com', 158.58], ['macys.com', 142], ['maxaroma.com', 132], ['sephora.com', 135]].map(([shop, price]) => usd(shop as string, 100, price as number)),
      ...[['ecosmetics.com', 199.22], ['fragrancenet.com', 209.99], ['fragrancex.com', 205.96], ['macys.com', 199], ['sephora.com', 187]].map(([shop, price]) => usd(shop as string, 200, price as number)),
    ];
    const stored = { offers, at: 1796163952, seenAt: 1796163952, due: false, fresh: true, failures: 0, retryIn: 0 };
    // Five shops list 100 ml, as many as list 60 and 200 ml: the usual bottle is 100 ml. Its price is the four clear ones'
    expect(answer(12, stored, {}, null, 'us').estimate).toMatchObject({ ml: 100, price: 138.5, shops: 4 });
    expect(givesPrice(stored, undefined)).toBe(true);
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

    it('treats 15 ml as a bottle for scaling in either direction', () => {
      expect(estimate([size(15, 30)], 30)!.price).toBeCloseTo(43.92, 2);
      expect(estimate([size(30, 60), size(2, 100)], 15)!.price).toBeCloseTo(40.98, 2);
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

  it('accepts XML whitespace and exactly twenty currencies including the euro', () => {
    const xml = file('2026-12-01').replace("<Cube time", "<Cube  time").replace(/<Cube currency/g, '<Cube  currency');
    expect(Object.keys(parseRates(xml)!.perEuro)).toHaveLength(21);
    expect(Object.keys(parseRates(xml.replace(/<Cube {2}currency='JPY'[^>]+\/>/, ''))!.perEuro)).toHaveLength(20);
    expect(parseRates(xml.replace(/<Cube {2}currency='(JPY|BGN)'[^>]+\/>/g, ''))).toBeNull();
  });

  it('discards zero and overflowing rates', () => {
    const xml = file('2026-12-01').replace("rate='5.0900'", "rate='0'").replace("rate='0.8750'", `rate='${'9'.repeat(310)}'`);
    expect(parseRates(xml)).toBeNull();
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

  it('retries at exactly six hours after a success and one hour after a failed reading', async () => {
    jest.useFakeTimers({ now: new Date('2026-12-02T10:00:00Z') });
    try {
      await refreshRates();
      jest.setSystemTime(new Date('2026-12-02T13:00:00Z'));
      await refreshRates();
      expect(asked).toHaveLength(1);
      jest.setSystemTime(new Date('2026-12-02T16:00:00Z'));
      reply = () => ({ status: 500, body: '', redirect: '' });
      await refreshRates();
      expect(asked).toHaveLength(2);
      jest.setSystemTime(new Date('2026-12-02T17:00:00Z'));
      reply = () => ({ status: 200, body: file('2026-12-02'), redirect: '' });
      await refreshRates();
      expect(asked).toHaveLength(3);
      expect(rates()!.day).toBe('2026-12-02');
    } finally { jest.useRealTimers(); }
  });

  it('leaves a refused source alone for six hours and then reads it again', async () => {
    jest.useFakeTimers({ now: new Date('2026-12-02T10:00:00Z') });
    try {
      reply = () => ({ status: 403, body: '', redirect: '' });
      await refreshRates();
      expect(asked).toHaveLength(1);
      jest.setSystemTime(new Date('2026-12-02T12:00:00Z'));
      await refreshRates();
      expect(asked).toHaveLength(1);
      jest.setSystemTime(new Date('2026-12-02T16:00:00Z'));
      reply = () => ({ status: 200, body: file('2026-12-02'), redirect: '' });
      await refreshRates();
      expect(asked).toHaveLength(2);
      expect(rates()!.day).toBe('2026-12-02');
    } finally { jest.useRealTimers(); }
  });

  it('can retry immediately after a source pace refusal', async () => {
    mem.prepare('INSERT INTO upstream_state (key, value) VALUES (?, ?)').run('rates:paused_until', String(Date.now() + HOUR * 1000));
    await refreshRates();
    expect(asked).toEqual([]);
    expect(rates()).toBeNull();
    mem.prepare('DELETE FROM upstream_state').run();
    await refreshRates();
    expect(asked).toHaveLength(1);
    expect(rates()!.day).toBe('2026-12-01');
  });

  it('looks thirty seconds after startup and then each hour', async () => {
    jest.useFakeTimers();
    try {
      startRates();
      await jest.advanceTimersByTimeAsync(29999);
      expect(asked).toEqual([]);
      await jest.advanceTimersByTimeAsync(1);
      expect(asked).toHaveLength(1);
      mem.prepare('UPDATE exchange_rates SET fetched_at = ?').run(now() - 7 * HOUR);
      await jest.advanceTimersByTimeAsync(HOUR * 1000 - 30001);
      expect(asked).toHaveLength(1);
      await jest.advanceTimersByTimeAsync(1);
      expect(asked).toHaveLength(2);
    } finally { jest.clearAllTimers(); jest.useRealTimers(); }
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

  it('become stale at exactly one week', () => {
    jest.useFakeTimers({ now: new Date('2026-12-02T10:00:00Z') });
    try {
      store(1, offers, 'us');
      jest.setSystemTime(new Date('2026-12-09T10:00:00Z'));
      expect(held(1, 'us')).toMatchObject({ fresh: false, due: true });
    } finally { jest.useRealTimers(); }
  });

  it('are fresh for a week', () => {
    expect(held(1, 'us')).toBeNull();
    store(1, offers, 'us');
    expect(held(1, 'us')).toMatchObject({ offers, due: false, fresh: true, failures: 0, retryIn: 0 });
    expect(Math.abs(held(1, 'us')!.at! - now())).toBeLessThan(5);
    mem.prepare('UPDATE market_offers SET fetched_at = ? WHERE id = 1').run(now() - 6 * DAY);
    expect(held(1, 'us')!.due).toBe(false);
    mem.prepare('UPDATE market_offers SET fetched_at = ? WHERE id = 1').run(now() - 8 * DAY);
    expect(held(1, 'us')!.due).toBe(true);
  });

  it('an empty list is kept as "no shop offers it"', () => {
    store(2, [], 'us');
    expect(held(2, 'us')).toMatchObject({ offers: [], due: false, fresh: true, failures: 0, retryIn: 0 });
  });

  it('stay when a later reading fails, which is tried again after six hours', () => {
    storeUnread(3, 'us');
    expect(held(3, 'us')).toMatchObject({ offers: null, at: null, due: false, failures: 1 });
    mem.prepare('UPDATE market_offers SET tried_at = ? WHERE id = 3').run(now() - 7 * HOUR);
    expect(held(3, 'us')!.due).toBe(true);
    store(4, offers, 'us');
    mem.prepare('UPDATE market_offers SET fetched_at = ? WHERE id = 4').run(now() - 8 * DAY);
    storeUnread(4, 'us');
    // The offers stay, a week old and with a failed reading behind them: not due again for six hours
    expect(held(4, 'us')).toMatchObject({ offers, due: false, fresh: false, failures: 1 });
  });

  it('are kept per market, each read and aged by itself', () => {
    const euro: Offer[] = [{ shop: 'douglas.de', ml: 100, price: 96, currency: 'EUR', link: null }];
    store(5, offers, 'us');
    expect(held(5, 'eu')).toBeNull();
    store(5, euro, 'eu');
    expect(held(5, 'us')).toMatchObject({ offers });
    expect(held(5, 'eu')).toMatchObject({ offers: euro, due: false, fresh: true, failures: 0, retryIn: 0 });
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
    expect(kept).toMatchObject({ offers, seenAt: seen, due: false, fresh: true, failures: 0, retryIn: 0 });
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

describe('whether a market has had its say', () => {
  beforeEach(() => mem.prepare('DELETE FROM market_offers').run());
  const offers: Offer[] = [{ shop: 'a', ml: 100, price: 140, currency: 'EUR', link: null }];

  it('it has once its offers are stored, however old', () => {
    expect(settled(held(1, 'eu'))).toBe(false);
    store(1, offers, 'eu');
    expect(settled(held(1, 'eu'))).toBe(true);
    mem.prepare('UPDATE market_offers SET fetched_at = ? WHERE id = 1').run(now() - 30 * DAY);
    expect(held(1, 'eu')).toMatchObject({ due: true, fresh: false });
    expect(settled(held(1, 'eu'))).toBe(true);
  });

  it('"it lists nothing" holds for a week, and not beyond a reading that has failed since', () => {
    store(2, [], 'eu');
    expect(settled(held(2, 'eu'))).toBe(true);
    mem.prepare('UPDATE market_offers SET fetched_at = ? WHERE id = 2').run(now() - 8 * DAY);
    expect(settled(held(2, 'eu'))).toBe(false);
    // Tried again and failed: not due for six hours, and still not settled
    storeUnread(2, 'eu');
    expect(held(2, 'eu')).toMatchObject({ offers: [], due: false, fresh: false, failures: 1 });
    expect(settled(held(2, 'eu'))).toBe(false);
  });

  it('a page that fails is waited for, with the time until the next try, and passed over after three failures running', () => {
    storeUnread(3, 'eu');
    expect(held(3, 'eu')).toMatchObject({ offers: null, failures: 1, due: false });
    expect(held(3, 'eu')!.retryIn).toBeGreaterThan(6 * HOUR - 5);
    expect(held(3, 'eu')!.retryIn).toBeLessThanOrEqual(6 * HOUR);
    expect(settled(held(3, 'eu'))).toBe(false);
    storeUnread(3, 'eu');
    expect(settled(held(3, 'eu'))).toBe(false);
    storeUnread(3, 'eu');
    expect(held(3, 'eu')).toMatchObject({ failures: 3 });
    expect(settled(held(3, 'eu'))).toBe(true);
    // Six hours on it can be tried again
    mem.prepare('UPDATE market_offers SET tried_at = ? WHERE id = 3').run(now() - 7 * HOUR);
    expect(held(3, 'eu')).toMatchObject({ due: true, retryIn: 0 });
    // A reading that works starts the count again, with offers or with none
    store(3, [], 'eu');
    expect(held(3, 'eu')).toMatchObject({ failures: 0 });
    storeUnread(3, 'eu');
    store(3, offers, 'eu');
    expect(held(3, 'eu')).toMatchObject({ failures: 0 });
  });
});

describe('offers found by a web search', () => {
  const DAY = 24 * 60 * 60;
  const now = () => Math.floor(Date.now() / 1000);
  const web: Offer[] = [{ shop: 'shop.example', ml: 100, price: 70, currency: 'EUR', link: 'https://shop.example/x', title: 'X 100 ml' }];
  beforeEach(() => { for (const table of ['market_offers', 'web_offers', 'price_history']) mem.prepare(`DELETE FROM ${table}`).run(); });

  it('are kept apart from a shop list\'s, for the same perfume and market', () => {
    store(1, web, 'eu', 'search');
    expect(held(1, 'eu')).toBeNull();
    expect(held(1, 'eu', 'search')).toMatchObject({ offers: web, fresh: true, due: false, failures: 0 });
    store(1, [], 'eu');
    expect(held(1, 'eu')).toMatchObject({ offers: [] });
    expect(held(1, 'eu', 'search')!.offers).toEqual(web);
    expect(held(1, 'us', 'search')).toBeNull();
    // No reading of a shop list: nothing goes into the price history
    expect(mem.prepare('SELECT COUNT(*) AS n FROM price_history').get()).toEqual({ n: 0 });
  });

  it('that no page confirmed are let go after a week; what a page confirmed beside them stays', () => {
    const claimed: Offer = { shop: 'claim.example', ml: 100, price: 80, currency: 'EUR', link: 'https://claim.example/x', title: 'X 100 ml', verified: false };
    store(6, [...web, claimed], 'eu', 'search');
    mem.prepare('UPDATE web_offers SET seen_at = ?, fetched_at = ? WHERE id = 6').run(now() - 6 * DAY, now() - 6 * DAY);
    expect(held(6, 'eu', 'search')!.offers).toEqual([...web, claimed]);
    mem.prepare('UPDATE web_offers SET seen_at = ?, fetched_at = ? WHERE id = 6').run(now() - 7 * DAY, now() - 7 * DAY);
    expect(held(6, 'eu', 'search')).toMatchObject({ offers: web, fresh: false, due: true });
  });

  it('are searched for again after a month, where a shop list is read again after a week', () => {
    store(2, web, 'eu', 'search');
    store(2, [{ shop: 'douglas.de', ml: 100, price: 90, currency: 'EUR', link: null }], 'eu');
    for (const table of ['market_offers', 'web_offers']) mem.prepare(`UPDATE ${table} SET fetched_at = ?`).run(now() - 8 * DAY);
    expect(held(2, 'eu')).toMatchObject({ fresh: false, due: true });
    expect(held(2, 'eu', 'search')).toMatchObject({ fresh: true, due: false });
    mem.prepare('UPDATE web_offers SET fetched_at = ?').run(now() - 30 * DAY - 1);
    expect(held(2, 'eu', 'search')).toMatchObject({ fresh: false, due: true });
  });

  it('are the last ones seen after one search that finds nothing, and are let go after a second running; a shop list\'s stay', () => {
    store(4, web, 'eu', 'search');
    const seen = now() - 40 * DAY;
    mem.prepare('UPDATE web_offers SET seen_at = ?, fetched_at = ? WHERE id = 4').run(seen, seen);
    store(4, [], 'eu', 'search');
    expect(held(4, 'eu', 'search')).toMatchObject({ offers: web, seenAt: seen, fresh: true });
    store(4, [], 'eu', 'search');
    expect(held(4, 'eu', 'search')).toMatchObject({ offers: [], fresh: true });
    // Found again later: there again, seen now
    store(4, web, 'eu', 'search');
    expect(held(4, 'eu', 'search')!.offers).toEqual(web);
    expect(Math.abs(held(4, 'eu', 'search')!.seenAt! - now())).toBeLessThan(5);
    // ...and one empty search after that keeps them again: the count is of empty searches running
    store(4, [], 'eu', 'search');
    expect(held(4, 'eu', 'search')!.offers).toEqual(web);
  });

  it('a search that failed is tried again a day on, then two, four, and never later than a month on', () => {
    const waits: number[] = [];
    for (let failed = 1; failed <= 8; failed++) {
      storeUnread(3, 'eu', 'search');
      waits.push(Math.round(held(3, 'eu', 'search')!.retryIn / DAY));
    }
    expect(waits).toEqual([1, 2, 4, 8, 16, 30, 30, 30]);
    expect(held(3, 'eu', 'search')).toMatchObject({ offers: null, failures: 8, due: false });
    // A shop list's failed reading keeps its six hours
    storeUnread(3, 'eu');
    storeUnread(3, 'eu');
    expect(held(3, 'eu')!.retryIn).toBeLessThanOrEqual(6 * 60 * 60);
    // One that works starts over
    store(3, web, 'eu', 'search');
    expect(held(3, 'eu', 'search')).toMatchObject({ failures: 0 });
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

describe('offers stored before there were markets', () => {
  const old = (...offers: Array<Partial<Offer>>) => JSON.stringify(offers.map((offer) => ({ shop: 'sephora.com', ml: 100, price: 135, currency: 'USD', link: null, ...offer })));
  const sauvage = () => ({ house: 'Dior', name: 'Sauvage', version: 'Eau de Toilette' });
  const fresh = () => { for (const table of ['market_offers', 'price_offers', 'migrations']) mem.prepare(`DELETE FROM ${table}`).run(); };

  it('are taken over as the market this server read by itself, and what is there is not replaced', () => {
    fresh();
    mem.prepare('INSERT INTO price_offers (id, offers, fetched_at, tried_at) VALUES (901, ?, 1000000, 0), (902, ?, 2000000, 0), (903, NULL, NULL, 3000), (904, ?, 4000000, 0)').run(old({}), '[]', old({}));
    store(904, [{ shop: 'newer.com', ml: 50, price: 80, currency: 'USD', link: null }], 'us');
    expect(takeOver('us', sauvage)).toBe(4);
    expect(held(901, 'us')).toMatchObject({ offers: [{ shop: 'sephora.com', ml: 100, price: 135 }], seenAt: 1000000 });
    expect(held(902, 'us')).toMatchObject({ offers: [], seenAt: null });
    expect(held(903, 'us')).toMatchObject({ offers: null, at: null });
    expect(held(904, 'us')).toMatchObject({ offers: [{ shop: 'newer.com' }] });
    expect(held(901, 'eu')).toBeNull();
    // The old table is left as it was
    expect((mem.prepare('SELECT COUNT(*) AS n FROM price_offers').get() as { n: number }).n).toBe(4);
  });

  it('are put through today\'s rules, and dated so that each is read again behind its first answer', () => {
    fresh();
    const read = now() - HOUR;
    mem.prepare('INSERT INTO price_offers (id, offers, fetched_at) VALUES (921, ?, ?)').run(old(
      { shop: 'macys.com', link: 'https://www.macys.com/dior-sauvage-eau-de-toilette-spray-3.4-oz' },
      { shop: 'jomashop.com', price: 90, link: 'https://www.jomashop.com/dior-sauvage-edt-tester' },
      { shop: 'sephora.com', ml: 74, price: 110 },
    ), read);
    takeOver('us', sauvage);
    const taken = held(921, 'us')!;
    // The tester is gone, and "74 ml" is the 75 ml bottle
    expect(taken.offers!.map((offer) => `${offer.shop} ${offer.ml}`)).toEqual(['macys.com 100', 'sephora.com 75']);
    // Read by the rules of before: still the shops' prices of that day, listed, and due to be read again now
    expect(taken).toMatchObject({ seenAt: read, due: true, fresh: false });
    expect(listedNow(taken)).toBe(true);
    expect(settled(taken)).toBe(true);
    expect(answer(921, taken, {}, null, 'us')).toMatchObject({ listed: true, asOf: new Date(read * 1000).toISOString(), estimate: { ml: 100, price: 135, shops: 1 } });
    // A perfume the catalog no longer has: taken as it is
    fresh();
    mem.prepare('INSERT INTO price_offers (id, offers, fetched_at) VALUES (922, ?, ?)').run(old({ link: 'https://x.com/a-tester' }), read);
    takeOver('us', () => null);
    expect(held(922, 'us')!.offers).toHaveLength(1);
  });

  it('are taken over once: a later start files nothing again, under whichever market', () => {
    fresh();
    mem.prepare('INSERT INTO price_offers (id, offers, fetched_at) VALUES (911, ?, 1000000)').run(old({}));
    expect(takeOver('us', sauvage)).toBe(1);
    mem.prepare('INSERT INTO price_offers (id, offers, fetched_at) VALUES (912, ?, 2000000)').run(old({}));
    // The server has moved, and the EU is now its own market: the dollar offers of before are not the EU's
    expect(takeOver('eu', sauvage)).toBe(0);
    expect(takeOver('us', sauvage)).toBe(0);
    expect(held(911, 'eu')).toBeNull();
    expect(held(912, 'eu')).toBeNull();
    expect(held(912, 'us')).toBeNull();
  });
});

describe('the answer', () => {
  const o = (shop: string, ml: number, price: number, currency = 'USD'): Offer => ({ shop, ml, price, currency, link: `https://www.${shop}/x` });
  const offers = [o('sephora.com', 100, 135), o('jomashop.com', 100, 120.5), o('macys.com', 100, 142), o('sephora.com', 50, 99), o('jomashop.com', 2, 9.99)];
  const at = Date.UTC(2026, 11, 1, 12) / 1000;
  const stored = { offers, at, seenAt: at, due: false, fresh: true, failures: 0, retryIn: 0 };
  const table = { day: '2026-12-01', perEuro: { EUR: 1, USD: 1.16, RON: 5.09 } };

  it('labels only an estimate that uses unverified offers', () => {
    const mixed = { ...stored, offers: [...offers, { ...o('claim.com', 200, 200), verified: false as const }] };
    expect(answer(7, mixed, { ml: 200 }, null).verified).toBe(false);
    expect(answer(7, mixed, { ml: 75 }, null).verified).toBe(false);
    expect(answer(7, mixed, { ml: 100 }, null)).not.toHaveProperty('verified');
    const unconvertible = { ...stored, offers: [...offers, { ...o('claim.com', 100, 100), currency: 'EUR', verified: false as const }] };
    expect(answer(7, unconvertible, { currency: 'USD' }, null)).not.toHaveProperty('verified');
    // ...also when the same shop's price for another size is in the answer
    const otherSize = { ...unconvertible, offers: [...unconvertible.offers, o('claim.com', 50, 80)] };
    expect(answer(7, otherSize, { currency: 'USD' }, null)).not.toHaveProperty('verified');
  });

  it('labels an estimate worked out from other sizes by the sizes it uses: a bottle\'s by the bottles, from 15 ml up; a sample\'s by every size', () => {
    const sample = { ...stored, offers: [...offers, { ...o('claim.com', 5, 20), verified: false as const }] };
    expect(answer(7, sample, { ml: 75 }, null)).not.toHaveProperty('verified');
    expect(answer(7, sample, { ml: 15 }, null)).not.toHaveProperty('verified');
    expect(answer(7, sample, { ml: 10 }, null)).toMatchObject({ verified: false, estimate: { ml: 10, basis: 'scaled' } });
    const smallestBottle = { ...stored, offers: [...offers, { ...o('claim.com', 15, 40), verified: false as const }] };
    expect(answer(7, smallestBottle, { ml: 75 }, null)).toMatchObject({ verified: false, estimate: { ml: 75, basis: 'scaled' } });
  });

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
    expect(eur).toMatchObject({ currency: 'EUR', converted: true, rateDay: '2026-12-01', estimate: { ml: 100, price: 116.38, low: 103.88, high: 122.41 } });
    expect(eur.offers[0]).toEqual({ shop: 'jomashop.com', ml: 2, price: 8.61 });
    expect(answer(7, stored, { currency: 'RON' }, table).estimate!.price).toBe(592.37);
    // No conversion, no rate day
    expect(answer(7, stored, { currency: 'USD' }, table).rateDay).toBeUndefined();
  });

  it('says so when nothing is known', () => {
    expect(answer(7, null, {}, null)).toEqual({ id: 7, currency: null, estimate: null, sizes: [], offers: [] });
    expect(answer(7, { offers: [], at, seenAt: null, due: false, fresh: true, failures: 0, retryIn: 0 }, { currency: 'EUR', ml: 100 }, table)).toEqual({ id: 7, currency: 'EUR', estimate: null, sizes: [], offers: [] });
    expect(answer(7, { offers: null, at: null, seenAt: null, due: false, fresh: true, failures: 0, retryIn: 0 }, {}, null).estimate).toBeNull();
    // Only a sample is listed: no bottle price is made up
    expect(answer(7, { offers: [o('jomashop.com', 2, 9.99)], at, seenAt: at, due: false, fresh: true, failures: 0, retryIn: 0 }, {}, null)).toMatchObject({ estimate: null, sizes: [{ ml: 2 }] });
  });

  it('says whose shops the prices are from', () => {
    expect(answer(7, stored, {}, null, 'us')).toMatchObject({ market: 'us', listed: true });
    expect(answer(7, stored, {}, null).market).toBeUndefined();
    // Nothing known: no market, and nothing said about listing
    const none = answer(7, { offers: [], at, seenAt: null, due: false, fresh: true, failures: 0, retryIn: 0 }, {}, null, 'eu');
    expect(none.market).toBeUndefined();
    expect(none.listed).toBeUndefined();
  });

  it('says when the shops no longer list it: the prices are the last ones seen, on that day', () => {
    const later = at + 40 * DAY;
    const gone = answer(7, { offers, at: later, seenAt: at, due: false, fresh: true, failures: 0, retryIn: 0 }, {}, null, 'eu');
    expect(listedNow({ offers, at: later, seenAt: at, due: false, fresh: true, failures: 0, retryIn: 0 })).toBe(false);
    expect(listedNow(stored)).toBe(true);
    expect(gone).toMatchObject({ listed: false, asOf: '2026-12-01T12:00:00.000Z', estimate: { ml: 100, price: 135 } });
    // Listed at the last reading: the day of that reading
    expect(answer(7, { offers, at: later, seenAt: later, due: false, fresh: true, failures: 0, retryIn: 0 }, {}, null)).toMatchObject({ listed: true, asOf: new Date(later * 1000).toISOString() });
  });

  it('a market gives a price when the size, or else the usual bottle, can be worked out from its offers', () => {
    expect(givesPrice(stored, undefined)).toBe(true);
    expect(givesPrice(stored, 75)).toBe(true);
    expect(givesPrice(null, 100)).toBe(false);
    expect(givesPrice({ offers: [], at, seenAt: null, due: false, fresh: true, failures: 0, retryIn: 0 }, undefined)).toBe(false);
    expect(givesPrice({ offers: null, at: null, seenAt: null, due: false, fresh: true, failures: 0, retryIn: 0 }, undefined)).toBe(false);
    // Only a sample: no bottle, though the sample itself has a price
    const sample = { offers: [o('jomashop.com', 2, 9.99)], at, seenAt: at, due: false, fresh: true, failures: 0, retryIn: 0 };
    expect(givesPrice(sample, undefined)).toBe(false);
    expect(givesPrice(sample, 100)).toBe(false);
    expect(givesPrice(sample, 2)).toBe(true);
  });

  it('needs exchange rates only when an amount has to be converted', () => {
    expect(needsRates(stored, undefined)).toBe(false);
    expect(needsRates(stored, 'USD')).toBe(false);
    expect(needsRates(stored, 'EUR')).toBe(true);
    expect(needsRates(null, 'EUR')).toBe(false);
    // Shops asking in two currencies: all amounts go into the one most of them use
    const mixed = { offers: [...offers, o('flaconi.de', 100, 100, 'EUR')], at, seenAt: at, due: false, fresh: true, failures: 0, retryIn: 0 };
    expect(needsRates(mixed, undefined)).toBe(true);
    expect(answer(7, mixed, {}, table)).toMatchObject({ currency: 'USD', estimate: { ml: 100, shops: 4, price: 127.75 } });
    // ...and an offer that cannot be converted is left out
    expect(answer(7, mixed, {}, null).estimate).toMatchObject({ shops: 3, price: 135 });
  });
});

describe('the currency most shops quote', () => {
  const offer = (currency: string): Offer => ({ shop: currency, ml: 100, price: 10, currency, link: null });
  it('is the most frequent currency regardless of offer order', () => {
    expect(mainCurrency(['USD', 'EUR', 'EUR'].map(offer))).toBe('EUR');
    expect(mainCurrency(['EUR', 'USD', 'EUR'].map(offer))).toBe('EUR');
  });
});
