#!/usr/bin/env node
/**
 * Golden data of src/catalog/merge.ts: tests/golden/merge/*.json.
 * Run: mise exec node@22 -- node tools/golden/merge.cjs
 *
 * Where the TypeScript answers `undefined`, the file says null.
 */
const corpus = require('./text-corpus.cjs');
const { noteKey, mergeNotes, mergeAccords, mergeRating, mergePerfumers } = corpus.load('catalog/merge.js');

const r = corpus.rng(31);
const INGREDIENTS = ['Bergamot', 'Pear', 'Jasmine', 'Musk', 'Moss', 'Citruses', 'Cedar', 'Vetiver', 'Rose', 'Ambrette', 'Helvetolide', 'Vanilla', 'Tonka Bean', 'Sandalwood', 'Patchouli', 'Iris',
  'Orange Blossom', 'Neroli', 'Lavender', 'Pink Pepper', 'Cardamom', 'Saffron', 'Oud', 'Amber', 'Ambroxan', 'Leather', 'Tobacco', 'Incense', 'Benzoin', 'Labdanum', 'Oakmoss', 'Fève Tonka',
  'Ylang-Ylang', 'Tubéreuse', 'Lily-of-the-Valley', 'Black Currant', 'Carrot', 'Angelica', 'Iso E Super', 'Cashmeran', 'White Musk', 'Woody', 'Green', 'Sea', 'Rum', 'Cacao', 'Café', 'Thé'];
const SPELLINGS = [n => n, n => n, n => n, n => n.toUpperCase(), n => n.toLowerCase(), n => `${n} Absolute`, n => `${n} Oil`, n => `${n} Essence`, n => `${n} Extract`, n => `${n} Accord`,
  n => `${n} Note`, n => `${n} Notes`, n => `${n} Seed`, n => `${n} Seeds`, n => `${n} CO2`, n => `${n} (Laos)`, n => `${n}®`, n => `${n}™`, n => `${n} seed absolute`, n => ` ${n} `,
  n => n.replace(/ /g, '-'), n => `${n} (Musk Mallow) Absolute`];
const note = () => r.pick(SPELLINGS)(r.pick(INGREDIENTS));

// --- noteKey ---
const notes = corpus.unique([
  'Ambrette seed absolute', 'Ambrette (Musk Mallow)', 'Helvetolide®', 'Jasmine', 'Jasmine Sambac', 'Cashmeran™', 'Rose (Bulgarian) Oil', 'Oud (Agarwood) (Laos)', '(Musk)', 'Note (', 'A ) (',
  '((a))', 'a (b', 'a ) b', 'a (b) c (d) e', 'a ( b ( c ) d ) e', '()', '(', ')', ')(', 'a()b', 'a(\n)b', 'Vanilla Absolute', 'CO2 Extract', 'Co2', 'CO₂', 'Sandalwood Oil', 'Tonka Bean', 'Seeds', 'Notes',
  'Musk Note', 'Woody Notes', 'Carrot Seeds', 'Iso E Super®', 'Ambroxan™ (synthetic)', 'Oil', 'oil oil', 'Olive Oil 100ml', 'Essence of Rose', 'Absolute', 'Accord', 'Accords', 'Seed', 'seeded',
  'Extracts', 'Note®s', '®', '™', '®™', 'Rosé™ Wine', 'N°5 Accord', 'Musk & Amber', "Lily-of-the-Valley", 'Ylang-Ylang', '', ' ', 'Thé', '香', 'Rose 5ml', 'Seed (seed) seed',
  ...INGREDIENTS, ...Array.from({ length: 400 }, note), ...corpus.ODD_TEXTS.slice(0, 250),
]);
corpus.write('merge', 'note_key', notes.map(input => ({ input, output: noteKey(input) })));

// --- mergeNotes ---
const some = (most, least = 0) => Array.from({ length: least + r.below(most - least + 1) }, note);
const pyramid = () => r.pick([
  () => ({ top: some(4), heart: some(4), base: some(4) }), () => ({ top: some(4), heart: some(4), base: some(4) }), () => ({ top: some(5, 1), heart: some(5, 1), base: some(5, 1) }),
  () => ({ top: [], heart: some(5), base: [] }), () => ({ top: some(3), heart: [], base: [] }), () => ({ top: [], heart: [], base: [] }), () => ({ top: [], heart: some(3, 1), base: some(3, 1) }),
])();
const detail = d => ({ accords: [], perfumers: [], ...d });
const first = { top: ['Bergamot', 'Pear'], heart: ['Jasmine'], base: ['Musk', 'Moss'] };
const merges = [
  [first, null, false], [undefined, detail({ notes: first }), false], [undefined, null, false],
  [first, detail({ notes: { top: ['Pear', 'Citruses'], heart: ['Jasmine'], base: ['Cedar', 'Musk'] } }), false], [first, detail({ notes: { top: ['Musk'], heart: ['Rose'], base: ['Pear'] } }), false],
  [first, detail({ notes: { top: ['Musk'], heart: ['Rose'], base: ['Pear'] } }), true], [undefined, detail({ flatNotes: ['Vetiver', 'Cedar'] }), false],
  [first, detail({ flatNotes: ['Moss', 'Pear', 'Vetiver'] }), false], [undefined, detail({}), false], [undefined, detail({ flatNotes: [] }), true],
  [{ ...first, other: ['Kept'] }, null, false], [{ ...first, other: ['Dropped'] }, detail({ flatNotes: ['Moss'] }), false], [{ top: [], heart: [], base: [], other: ['Alone'] }, null, false],
  [{ top: [], heart: [], base: [], other: ['Alone'] }, detail({ flatNotes: ['Flat'] }), false], [first, detail({ notes: { top: [], heart: [], base: [] }, flatNotes: ['Pear'] }), false],
  [first, detail({ notes: { top: ['Pear'], heart: [], base: [] }, flatNotes: ['Moss'] }), false], [{ top: ['Rose', 'rose', 'Rose Oil'], heart: ['ROSE'], base: [] }, detail({ notes: { top: [], heart: [], base: ['Rose Absolute', 'Rose'] } }), false],
  [{ top: ['Rose'], heart: [], base: [] }, detail({ notes: { top: [], heart: ['Rose'], base: ['Musk'] } }), false], [{ top: ['Rose'], heart: ['Iris'], base: [] }, detail({ notes: { top: [], heart: ['Rose'], base: [] } }), false],
  [{ top: ['(a)'], heart: ['Oil'], base: ['®'] }, detail({ notes: { top: ['Notes'], heart: ['(b)'], base: ['Musk'] } }), true],
];
for (let i = 0; i < 700; i++) {
  const a = r.pick([undefined, pyramid, pyramid, pyramid, pyramid, () => ({ ...pyramid(), other: some(2) })]);
  const second = r.pick([null, () => detail({}), () => detail({ notes: pyramid() }), () => detail({ notes: pyramid() }), () => detail({ notes: pyramid() }), () => detail({ flatNotes: some(6) }),
    () => detail({ flatNotes: some(6) }), () => detail({ notes: pyramid(), flatNotes: some(4) }), () => detail({ rating: 4.2, votes: 10, accords: [{ name: 'Woody', strength: 50 }], perfumers: ['A B'], gender: 'unisex' })]);
  merges.push([a ? a() : undefined, second ? second() : null, r.chance(1, 3)]);
}
corpus.write('merge', 'merge_notes', merges.map(([a, second, firstIsGuess]) => ({ input: { first: a ?? null, second, firstIsGuess }, output: mergeNotes(a, second, firstIsGuess) ?? null })));
for (const [a, second] of merges.slice(0, 100)) if (JSON.stringify(mergeNotes(a, second)) !== JSON.stringify(mergeNotes(a, second, false))) throw new Error('mergeNotes without `firstIsGuess` is not the one with false');

// --- mergeAccords ---
const ACCORDS = ['Musk', 'Musky', 'Amber', 'Ambery', 'Woody', 'Wood', 'Fruity', 'Fruit', 'Powdery', 'Powder', 'Synthetic', 'Fresh', 'Spicy', 'Spice', 'Sweet', 'Citrus', 'Citrusy', 'Floral',
  'White Floral', 'Rose', 'Rosy', 'Leather', 'Leathery', 'Smoky', 'Smoke', 'Earthy', 'Earth', 'Green', 'Aquatic', 'Vanilla', 'Oud', 'Animalic', 'Y', 'Yy', 'Fresh Spicy', 'FRESH', 'fruity'];
const accords = [
  [['Synthetic', 'Fresh', 'Woody', 'Spicy', 'Fruity'], [{ name: 'Musky', strength: 100 }, { name: 'Amber', strength: 74 }, { name: 'Woody', strength: 51 }, { name: 'Fruity', strength: 24 }, { name: 'Powdery', strength: 21 }], 8],
  [['Musk', 'Sweet'], [{ name: 'Musky', strength: 90 }], 1], [['Sweet'], [], 8], [[], [], 8], [['a', 'b', 'c', 'd', 'e', 'f', 'g', 'h', 'i', 'j'], [], 8], [['a', 'b'], [], 0],
  [['Musk', 'Musky'], [{ name: 'Musky', strength: 10 }, { name: 'Musk', strength: 10 }], 8], [['Y'], [{ name: 'Yy', strength: 30 }, { name: '', strength: 30 }], 8],
  [[], [{ name: 'Woody', strength: 25 }, { name: 'Fresh', strength: 24.999 }, { name: 'Sweet', strength: 25.001 }, { name: 'Zero', strength: 0 }, { name: 'Minus', strength: -1 }], 8],
];
for (let i = 0; i < 600; i++) {
  const a = Array.from({ length: r.below(9) }, () => r.pick(ACCORDS));
  const b = Array.from({ length: r.below(9) }, () => ({ name: r.pick(ACCORDS), strength: r.pick([0, 10, 24, 24.5, 25, 26, 40, 51, 74, 100, r.below(101)]) }));
  accords.push([a, b, r.pick([8, 8, 8, 8, 0, 1, 2, 3, 5, 12, 100])]);
}
corpus.write('merge', 'merge_accords', accords.map(([a, b, limit]) => ({ input: { first: a, second: b, limit }, output: mergeAccords(a, b, limit) })));
// Not given at all is as given empty, and no limit is 8
for (const [a, b] of accords) {
  if (JSON.stringify(mergeAccords(a, b)) !== JSON.stringify(mergeAccords(a, b, 8))) throw new Error('mergeAccords without a limit is not the one with 8');
  if (a.length === 0 && JSON.stringify(mergeAccords(undefined, b)) !== JSON.stringify(mergeAccords(a, b))) throw new Error('mergeAccords of no first list');
  if (b.length === 0 && JSON.stringify(mergeAccords(a, undefined)) !== JSON.stringify(mergeAccords(a, b))) throw new Error('mergeAccords of no second list');
}

// --- mergeRating ---
const ratings = [
  [7.5, 1266, detail({ rating: 4.01, votes: 9925 })], [8, 100, detail({ rating: 4, votes: 100 })], [7.5, 1266, null], [null, null, detail({ rating: 4.2, votes: 50 })], [null, null, detail({})],
  [null, null, null], [0, 0, null], [0, 100, null], [7.5, 0, null], [7.5, null, null], [null, 100, null], [-1, 100, null], [7.5, -5, null], [7.5, 10, detail({ rating: 0, votes: 10 })],
  [7.5, 10, detail({ rating: 4, votes: 0 })], [7.5, 10, detail({ rating: 4 })], [7.5, 10, detail({ votes: 10 })], [null, 10, detail({ rating: 4, votes: 0 })], [null, 0, detail({ rating: 4 })],
  [7.5, null, detail({ rating: 4, votes: 10 })], [7.5, 0, detail({ rating: 4, votes: 10 })], [null, 77, detail({ rating: 4, votes: 10 })], [0, 77, detail({ rating: 3.33, votes: 3 })],
  [7.5, 10, detail({ rating: -2, votes: 10 })], [7.5, 10, detail({ rating: 4, votes: -3 })], [7.5, 3, detail({ rating: 4, votes: -3 })], [null, null, detail({ rating: 4.25, votes: 1 })],
  [null, null, detail({ rating: 4.125, votes: 1 })], [null, null, detail({ rating: 0.05, votes: 1 })], [null, null, detail({ rating: 4.975, votes: 1 })], [9.99, 1, detail({ rating: 4.999, votes: 1 })],
  [1e-9, 1, null], [10, 1e12, detail({ rating: 5, votes: 1e12 })], [7.25, 1, detail({ rating: 3.6, votes: 1 })], [7.15, 1, detail({ rating: 3.6, votes: 1 })],
];
const tenth = most => r.below(most * 100 + 1) / 100;
for (let i = 0; i < 600; i++) {
  ratings.push([r.pick([null, 0, tenth(10), tenth(10), tenth(10)]), r.pick([null, 0, r.below(10), r.below(100000), r.below(100000)]),
    r.pick([null, () => detail({}), () => detail({ rating: tenth(5), votes: r.below(20000) }), () => detail({ rating: tenth(5), votes: r.below(20000) }), () => detail({ rating: tenth(5), votes: r.below(5) }),
      () => detail({ rating: tenth(5) }), () => detail({ votes: r.below(100) })].map(make => (make ? make() : null)))]);
}
corpus.write('merge', 'merge_rating', ratings.map(([rating, votes, second]) => {
  const merged = mergeRating(rating, votes, second);
  return { input: { rating, votes, second }, output: { rating: merged.rating ?? null, bits: merged.rating === undefined ? null : corpus.bits(merged.rating), votes: merged.votes ?? null } };
}));

// --- mergePerfumers ---
const PEOPLE = ['Nathalie Lorson', 'Jane Doe', 'Lorson Nathalie', 'NATHALIE LORSON', 'Nathalie  Lorson', 'Jean-Claude Ellena', 'Jean Claude Ellena', 'Ellena, Jean-Claude', 'Alberto Morillas',
  'Morillas', 'Olivier Polge', 'Jacques Polge', 'François Demachy', 'Francois Demachy', 'Dominique Ropion', 'Anne Flipo', 'Quentin Bisch', 'Bisch Quentin', 'Christine Nagel', '', ' ', 'Daniela (Roche) Andrier'];
const people = [
  ['Nathalie Lorson', ['Nathalie Lorson', 'Jane Doe']], [undefined, ['Jane Doe']], [undefined, []], ['', []], ['', ['']], [' ', []], [',', []], [' , ', ['A']], ['A,B', []], ['A , B', ['B', 'C']],
  ['A ,, B', []], [' A , B ', ['a', 'b']], ['A,\tB\n, C', ['c']], ['A B, B A', ['A B']], ['A, A', ['A']], ['A', ['A', 'A', 'B', 'B']], ['A,', ['B']], [',A', ['B']], ['A;B', ['B']],
  ['Jean-Claude Ellena', ['Jean Claude Ellena', 'Ellena Jean-Claude']], ['François Demachy', ['Francois Demachy', 'FRANCOIS DEMACHY']], ['A , B', []], ['A​,​B', []], ['A﻿,﻿B', []],
];
for (let i = 0; i < 400; i++) {
  const listed = Array.from({ length: r.below(4) }, () => r.pick(PEOPLE));
  people.push([r.pick([undefined, listed.join(r.pick([', ', ',', ' , ', ' ,']))]), Array.from({ length: r.below(4) }, () => r.pick(PEOPLE))]);
}
corpus.write('merge', 'merge_perfumers', people.map(([a, b]) => ({ input: { first: a ?? null, second: b }, output: mergePerfumers(a, b) ?? null })));
for (const [a, b] of people) if (b.length === 0 && mergePerfumers(a, undefined) !== mergePerfumers(a, b)) throw new Error('mergePerfumers of no second list');
