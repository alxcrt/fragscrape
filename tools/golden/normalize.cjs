#!/usr/bin/env node
/**
 * Golden data of src/catalog/normalize.ts: tests/golden/normalize/*.json.
 * Run: mise exec node@22 -- node tools/golden/normalize.cjs
 */
const fs = require('node:fs');
const path = require('node:path');
const corpus = require('./text-corpus.cjs');
const { normalizeText, tokenize, isVariantWord, isFlankerWord, otherProduct, strength, tokenWeight, identityTokens, searchPhrase, photoBelongs } = corpus.load('catalog/normalize.js');

const texts = corpus.texts(1);
corpus.write('normalize', 'normalize_text', texts.map(input => ({ input, output: normalizeText(input) })));
// (`tokenize('constructor')` throws in the TypeScript, an accident of looking words up in an
// object: the corpus has no such word, and src/catalog/normalize_test.rs says what Rust does)
corpus.write('normalize', 'tokenize', texts.map(input => ({ input, output: tokenize(input) })));
// (Both are a filter over the two above: the tests' own and the odd texts, and every fourth of the rest)
const fewer = texts.filter((_, index) => index < 900 || index % 4 === 0);
corpus.write('normalize', 'identity_tokens', fewer.map(input => ({ input, output: identityTokens(input) })));
corpus.write('normalize', 'search_phrase', fewer.map(input => ({ input, output: searchPhrase(input) })));

// Single words: every word the module's own lists name (read from its source), every word
// the texts are made of, and some that are no normalised word at all
const source = fs.readFileSync(path.join(corpus.ORACLE, 'dist', 'catalog', 'normalize.js'), 'utf8');
const listed = [...source.matchAll(/'([a-z0-9 ]+)'/g)].flatMap(found => found[1].split(' '));
const met = texts.slice(0, 1500).flatMap(text => tokenize(text));
const words = corpus.unique([...listed, ...met, '', ' ', 'Parfum', 'PARFUM', 'hair mist', 'eau de parfum', ' parfum', 'parfum ', 'élixir', 'Élixir', 'x', '0', '10']);
corpus.write('normalize', 'word', words.map(input => ({
  input,
  output: { isVariantWord: isVariantWord(input), isFlankerWord: isFlankerWord(input), otherProduct: otherProduct(input), tokenWeight: tokenWeight(input) },
})));

// Strength: normalised words as its callers pass them, and text that is not normalised
const said = [
  '', 'eau de parfum', 'eau de toilette', 'eau de cologne', 'cologne', 'parfum', 'extrait', 'extrait de parfum', 'eau de parfum intense',
  'eau de parfum eau de toilette', 'eau de toilette eau de parfum', 'parfum cologne', 'cologne parfum', 'eau de cologne parfum',
  'eau de cologne cologne', 'cologne eau de cologne', 'eau de parfum parfum', 'parfum eau de parfum', 'eau de eau de cologne',
  'xeau de parfum', 'eau de parfumx', 'eau de parfums', 'eaude parfum', 'eau deparfum', 'eau de  parfum', 'eau  de parfum', 'eau de\tparfum',
  'eau de  cologne', 'eau de\tcologne', 'eau de cologne', 'eau de -cologne', 'eau de cologne eau de  cologne', 'eau de x cologne',
  'EAU DE PARFUM', 'Eau de Parfum', 'eau-de-parfum', 'eau de parfum.', '(eau de parfum)', 'eau_de_parfum', '_parfum', 'parfum_', '_cologne_',
  'éparfum', 'parfumé', 'écologne', 'l eau de cologne', 'leau de cologne', 'sauvage eau de toilette', 'sauvage parfum', 'sauvage cologne',
  'aventus cologne', 'extraits', 'xextrait', 'extrait.', 'un extrait de cologne', 'eau de toilette extrait', 'toilette', 'eau', 'de',
  'eau de', 'eau de toilettes', 'xeau de toilette', 'eau de toilette cologne', 'cologne cologne', 'parfum parfum', 'parfums', 'colognes',
  'eau de parfum eau de cologne', 'eau de cologne eau de parfum', 'edp', 'edt', 'edc', 'eau fraiche', 'perfume', 'eau de parfum 100',
  '100 eau de toilette 100', 'parfum1', '1parfum', 'eau de 1cologne', 'eau de cologne1', 'cologne eau de', 'eau de', 'eau de \ncologne',
  'eau de cologneeau de cologne', 'eau de eau de parfum', 'aeau de cologne', 'eau de colognea cologne', 'parfum eau de', 'eau de parfum cologne',
];
const spoken = corpus.unique([...said, ...texts.slice(0, 1200).map(text => tokenize(text).join(' ')), ...texts.slice(0, 300)]);
corpus.write('normalize', 'strength', spoken.flatMap(text => [false, true].map(bare => ({ input: { text, bare }, output: strength(text, bare) }))));

// Photos: the Jest tests' own, then file names made from a perfume's own words, another's, and none
const r = corpus.rng(7);
const p = (path, name, brand) => ({ path, name, brand });
const photos = [
  ['perfumes/66/66dd48_aventus-creed_1200.jpg', p('Creed/aventus', 'Aventus', 'Creed')],
  ['perfumes/fb/fbeede-tobacco-vanille-eau-de-parfum-tom-ford_1200.jpg', p('Tom_Ford/Tobacco_Vanille_Eau_de_Parfum', 'Tobacco Vanille', 'Tom Ford')],
  ['perfumes/62/627b65-orpheon-eau-de-parfum-diptyque_1200.jpg', p('Diptyque/orpheon-eau-de-parfum', 'Orphéon', 'Diptyque')],
  ['perfumes/0b/0bf107-y-eau-de-parfum-yves-saint-laurent_1200.jpg', p('Yves_Saint_Laurent/Y_Eau_de_Parfum', 'Y', 'Yves Saint Laurent')],
  ['perfumes/12/1287ba-la-nuit-de-l-homme-eau-de-toilette-yves-sai_1200.jpg', p('Yves_Saint_Laurent/La_Nuit_de_L_Homme_Eau_de_Toilette', "La Nuit de L'Homme", 'Yves Saint Laurent')],
  ['perfumes/19/1985f8_rifaaqat-ume-paris-corner_1200.jpg', p('paris-corner/rifaaqat-ume', 'Rifaaqat Ume', 'Paris Corner')],
  ['perfumes/0d/0d9e6c-ippi-patchouli-essence-de-parfum-carrement-belle_1200.jpg', p('Creed/aventus', 'Aventus', 'Creed')],
  ['perfumes/d1/d1c626-eternal-solid-blue-eau-de-parfum-risingwave_1200.jpg', p('Tom_Ford/Tobacco_Vanille_Eau_de_Parfum', 'Tobacco Vanille', 'Tom Ford')],
  ['perfumes/80/800a3d-eau-de-parfum-les-parfums-de-rosine_1200.jpg', p('Parfums_de_Marly/Delina', 'Delina', 'Parfums de Marly')],
  ['perfumes/48/48b07c-embrace-leighton-denny_1200.jpg', p('Byredo/Gypsy_Water_Eau_de_Parfum', 'Gypsy Water', 'Byredo')],
  ['perfumes/37/37bfe0_baccarat-luxury-concept-perfumes_1200.jpg', p('fleur-de-grasse/baccarat', 'Baccarat', 'Fleur de Grasse')],
  ['perfumes/e6/e66979_aurom-reef_1200.jpg', p('Reef/aurum', 'Aurum', 'Reef')],
  ['perfumes/49/49a8e0-foxcroft-perfume-solstice-scents_1200.jpg', p('Solstice_Scents/Black_Forest_Eau_de_Parfum', 'Black Forest', 'Solstice Scents')],
  ['somewhere/else.jpg', p('Creed/aventus', 'Aventus', 'Creed')],
  [null, p('Creed/aventus', 'Aventus', 'Creed')],
  // from tests/catalog/catalog.test.ts
  ['perfumes/66/66dd48_own-photo-creed_1200.jpg', p('Creed/own-photo', 'Own Photo', 'Creed')],
  ['perfumes/0d/0d9e6c-ippi-patchouli-essence-de-parfum-carrement-belle_1200.jpg', p('Tom_Ford/No_Photo_Yet', 'No Photo Yet', 'Tom Ford')],
  ['perfumes/ab/abc123-no-photo-yet-tom-ford_1200.jpg', p('Tom_Ford/No_Photo_Yet', 'No Photo Yet', 'Tom Ford')],
  ['perfumes/0d/0d9e6c-ippi-patchouli-essence-de-parfum-carrement-belle_1200.jpg', p(null, 'Delina', 'Parfums de Marly')],
  ['perfumes/11/111aaa-fix-me-old-house-name_1200.jpg', p('Byredo/Fix_Me', 'Fix Me', 'Byredo')],
  ['perfumes/22/222bbb-fix-me-byredo_1200.jpg', p('Byredo/Fix_Me', 'Fix Me', 'Byredo')],
  ['perfumes/33/333ccc-something-else-byredo_1200.jpg', p('Byredo/Fix_Me', 'Fix Me', 'Byredo')],
  ['perfumes/aa/aa11bb_tonka-25-perfume-oil-le-labo_1200.jpg', p(null, 'Tonka 25', 'Le Labo')],
];
// The forms of an address
const aventus = p('Creed/aventus', 'Aventus', 'Creed');
for (const image of [
  '', ' ', 'perfumes/66/66dd48_aventus-creed.jpg', 'perfumes/66/66dd48_aventus-creed_1200.jpeg', 'perfumes/66/66dd48_aventus-creed_1200.png',
  'perfumes/66/66dd48_aventus-creed_1200.webp', 'perfumes/66/66dd48_aventus-creed_1200.gif', 'perfumes/66/66dd48_aventus-creed_1200.JPG',
  'PERFUMES/66/66DD48_AVENTUS-CREED_1200.JPG', 'perfumes/66/66dd48_aventus-creed_1200.jpg ', 'perfumes/66/66dd48_aventus-creed_1200.jpg?x=1',
  'https://media.example/perfumes/66/66dd48_aventus-creed_1200.jpg', 'xperfumes/66/66dd48-aventus-creed_375x500.jpg',
  'perfumes/66/66dd48aventus-creed_1200.jpg', 'perfumes/6/66dd48_aventus-creed_1200.jpg', 'perfumes/66/66dd4_aventus-creed_1200.jpg',
  'perfumes/66/66dd48__1200.jpg', 'perfumes/66/66dd48_-_1200.jpg', 'perfumes/66/66dd48_a.jpg', 'perfumes/66/66dd48_.jpg', 'perfumes/66/66dd48_1200.jpg',
  'perfumes/66/66dd48_aventus_1200_1200.jpg', 'perfumes/66/66dd48_aventus-creed_1200_.jpg', 'perfumes/gg/66dd48_aventus-creed_1200.jpg',
  'perfumes/66/66dd48_aventus\ncreed_1200.jpg', 'perfumes/66/66dd48_aventus creed_1200.jpg', 'perfumes/66/66dd48_aventus\rcreed.jpg',
  'perfumes/66/66dd48_aventus creed_1200.jpg', 'perfumes/66/66dd48_AVENTUS-CREED_1200.jpg', 'perfumes/66/66dd48_avent_1200.jpg',
  'perfumes/66/66dd48_ave_1200.jpg', 'perfumes/66/66dd48_av_1200.jpg', 'perfumes/66/66dd48_a_1200.jpg', 'perfumes/66/66dd48_aventuses-cre_1200.jpg',
  'perfumes/66/66dd48_xaventus-creedx_1200.jpg', 'perfumes/66/66dd48_aventus-cologne-creed-perfumes_1200.jpg', 'perfumes/66/66dd48_creed_1200.jpg',
  'perfumes/66/66dd48_aventus_1200.jpg', 'perfumes/66/66dd48_the-of-and_1200.jpg', 'perfumes/66/66dd48_eau-de-parfum_1200.jpg',
  'perfumes/66/66dd48_éventus-créed_1200.jpg', 'perfumes/66/66dd48_aventus&creed_1200.jpg', 'perfumes/66/66dd48_aventus-creed_١٢٠٠.jpg',
  'perfumes/66/66dd48_aventus-creed_1200.jpg\n', 'perfumes/66/66dd48_aventus-creed_1200.jpgx', 'a/perfumes/66/66dd48-x.png/perfumes/66/66dd48-aventus-creed.png',
  'perfumes/66/66dd48_aventus-creed_１２００.jpg', 'perfumes/66/66dd48_aventus-creed_12.00.jpg', 'perfumes/６６/66dd48_aventus-creed_1200.jpg',
  'perfumes/66/66dd48-straße-größe_1200.jpg', 'perfumes/66/66dd48-strasse_1200.jpg',
]) photos.push([image, aventus]);
for (const perfume of [
  p(null, 'Aventus', 'Creed'), p('', 'Aventus', 'Creed'), p('Creed', 'Aventus', 'Creed'), p('/aventus', 'X', 'Y'), p('Creed/', 'X', 'Y'),
  p('Creed/aventus/more', 'X', 'Y'), p('creed/Aventus', '', ''), p('x/y', 'Eau de Parfum', 'Parfums'), p('x/y', 'The', 'Of'), p('x/y', '', ''),
  p(null, '', ''), p(null, 'Avent', 'Cre'), p(null, 'Aventuses', 'Creeds'), p(null, 'Ave', 'Cr'), p(null, 'A', 'C'), p(null, 'AVENTUS', 'CREED'),
  p(null, 'Âventüs', 'Crééd'), p(null, 'Aventus & Co', 'Creed & Sons'), p('Cre_ed/Aven_tus', 'x', 'y'), p('Creed/Aventus Cologne', 'Cologne', 'House'),
  p(null, 'Straße', 'Größe'), p(null, 'Strasse', 'Groesse'), p(undefined, 'Aventus', 'Creed'),
]) for (const image of ['perfumes/66/66dd48_aventus-creed_1200.jpg', 'perfumes/66/66dd48-aventus-cologne-cre_1200.jpg', 'perfumes/66/66dd48-straße-größe_1200.jpg', 'perfumes/66/66dd48-eau-de-parfum-the_1200.jpg']) photos.push([image, perfume]);
// Made-up perfumes with their own photo, another's, and one that shares a part
const rows = [...corpus.JEST_ROWS, ...corpus.CASES, ...corpus.perfumes(r, 250)];
const slug = text => text.normalize('NFD').replace(/[̀-ͯ]/g, '').toLowerCase().replace(/[^a-z0-9]+/g, '-').replace(/^-|-$/g, '');
const hex = n => Array.from({ length: n }, () => r.pick([...'0123456789abcdef'])).join('');
for (const row of rows) {
  const other = r.pick(rows);
  const perfume = p(r.chance(1, 4) ? null : `${row.brand.replace(/ /g, '_')}/${corpus.plain(row.name).replace(/ /g, r.pick(['_', '-']))}`, row.name, row.brand);
  const key = hex(6);
  const file = (words, cut) => `perfumes/${key.slice(0, 2)}/${key}${r.pick(['-', '_'])}${cut ? words.slice(0, 8 + r.below(Math.max(1, words.length - 8))) : words}${r.pick(['_1200', '_375', ''])}.${r.pick(['jpg', 'jpg', 'jpeg', 'png', 'webp'])}`;
  const variant = row.variant ? `-${slug(row.variant)}` : '';
  photos.push([file(`${slug(row.name)}${variant}-${slug(row.brand)}`, false), perfume]);
  photos.push([file(`${slug(row.name)}${variant}-${slug(row.brand)}`, true), perfume]);
  photos.push([file(`${slug(other.name)}-${slug(other.brand)}`, false), perfume]);
  photos.push([file(`${slug(row.name)}-${slug(other.brand)}`, r.chance(1, 3)), perfume]);
  photos.push([file(`${slug(other.name)}-${slug(row.brand)}`, r.chance(1, 3)), perfume]);
}
corpus.write('normalize', 'photo_belongs', photos.map(([image, perfume]) => ({
  input: { image: image ?? null, path: perfume.path ?? null, name: perfume.name, brand: perfume.brand },
  output: photoBelongs(image, perfume),
})));
