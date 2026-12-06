#!/usr/bin/env node
/**
 * Golden data of src/catalog/names.ts: tests/golden/names/*.json.
 * Run: mise exec node@22 -- node tools/golden/names.cjs
 *
 * Where the answer is one of the entries asked about, it is written as its place among them.
 */
const corpus = require('./text-corpus.cjs');
const { nameKey, brandKey, sameBrand, matchEntry, counterpart, formOf } = corpus.load('catalog/names.js');

const r = corpus.rng(23);
const rows = [...corpus.JEST_ROWS, ...corpus.CASES, ...corpus.perfumes(r, 260)];
const CONCENTRATIONS = ['Eau de Parfum', 'Eau de Toilette', 'Extrait de Parfum', 'Extrait', 'Parfum', 'Eau de Cologne', 'Cologne', 'EDP', 'EDT', 'EDC', 'Perfume', 'Perfume Oil', 'Eau de Parfum Intense', 'Elixir'];
const WEARERS = ['pour Homme', 'pour Femme', 'for Men', 'for Women', 'for Him', 'for Her', 'Homme', 'Femme', 'Man', 'Men', 'Woman', 'Women'];

// --- nameKey ---
const names = [
  ...corpus.JEST_TEXTS, ...corpus.ODD_TEXTS,
  'Eau de Parfum', 'Parfum', 'Perfume', 'Perfume Oil', 'Perfume Oils', 'Hair Perfume', 'Perfume Oil Perfume', 'Extrait de Parfum Eau de Parfum', 'Cologne', 'Eau de Cologne Parfum',
  'edp edt', 'EDP', 'EDT', 'EDC', 'Sauvage Eau de Toilette Eau de Parfum', 'Sauvage Eau de Parfum Eau de Toilette', 'Homme', 'Dior Homme', 'Man', 'Woman Man', 'for men for women',
  'pour homme homme', 'Men 2011', '2011', '2011 2012', 'X 1999', 'X 2099', 'X 2100', 'X 1899', 'X 1900', 'X 19999', 'X (1999)', '1999', 'Parfum 2011', 'Homme 2011', 'X 2011 Parfum',
  'X 2011 Eau de Parfum', 'X Eau de Parfum 2011', 'X 2011 pour Homme', 'X pour Homme 2011', 'X 2011 2012', 'X 02011', 'X 201', 'X2011', 'X 2011.', 'X - 2011', 'perfume oil', 'extrait',
  'x extrait de parfum y', 'eau de parfum intense', 'eaudeparfum', 'parfum parfum', 'cologne intense', 'eau de', 'eau de eau de parfum', 'eau de parfum de toilette', 'eau eau de parfum de',
  'extrait de', 'extrait de parfum de parfum', 'extrait extrait de parfum', 'de parfum', 'eau de cologne cologne', 'cologne eau de cologne', 'eau de toilette edt', 'perfume perfume oil',
  'perfume oil oil', 'perfume  oil', 'Perfume-Oil', 'perfumed', 'parfums', 'colognes', 'edps', 'pour homme pour femme', 'pour pour homme', 'homme pour homme', 'pour', 'for', 'for me',
  'for mens', 'woman women man men', 'hommes', 'L\'Homme', 'Le Male pour Homme Eau de Toilette 1995', 'Man Eau de Parfum', 'Eau de Parfum Man', 'for him for her', 'for him her', 'him', 'her',
  'Reflection 45 Man', 'Reflection Man 45', 'Man Reflection', 'Eau de Parfum pour Homme', 'pour Homme Eau de Parfum', 'pour eau de parfum homme', 'for eau de parfum men', 'eau de for men parfum',
  'extrait for men de parfum', 'X extrait edp parfum cologne edt', 'x edt y edp z', '1999 2000', '19 2000', '2000', 'A 2000 B', 'A B 2000', 'A  2000', 'A 2000 ', 'A\t2000', 'A 2000 ml', 'A 2000ml',
];
for (const row of rows) {
  names.push(`${row.name} ${row.variant ?? ''}`, `${row.name} ${r.pick([...CONCENTRATIONS, ...WEARERS])}`, `${row.name} ${1890 + r.below(220)}`);
  if (r.chance(1, 3)) names.push(`${row.name} ${r.pick(WEARERS)} ${r.pick(CONCENTRATIONS)} (${1900 + r.below(130)})`, `${r.pick(CONCENTRATIONS)} ${row.name}`, `${r.pick(WEARERS)} ${row.name} ${r.pick(CONCENTRATIONS)}`);
}
const keyed = corpus.unique(names);
corpus.write('names', 'name_key', keyed.flatMap(text => [false, true].map(loose => ({ input: { text, loose }, output: nameKey(text, loose) }))));
for (const text of keyed.slice(0, 200)) if (JSON.stringify(nameKey(text)) !== JSON.stringify(nameKey(text, false))) throw new Error('nameKey without `loose` is not the strict one');

// --- brandKey, sameBrand ---
const houses = corpus.unique([...corpus.WORDS.houses, ...rows.map(row => row.brand), ...corpus.ODD_TEXTS, 'Le Labo', 'Lab', 'DS&Durga', 'Maison Tahité', 'and', 'And And', 'A and B', 'A & B', 'Andy']);
corpus.write('names', 'brand_key', houses.map(input => ({ input, output: brandKey(input) })));
const pairs = [
  ['Maison Tahité – Officine Creative Profumi', 'Maison Tahité'], ['D.S. & Durga', 'DS&Durga'], ['Le Labo', 'Lab'], ['Dior', 'Diptyque'], ['Kilian', 'By Kilian'], ['Rabanne', 'Paco Rabanne'],
  ['', ''], ['', 'Dior'], ['Dior', ''], ['&', '&'], ['and', 'Dior'], ['Dior', 'Dior'], ['Dior', 'DIOR'], ['Dior', 'Christian Dior'], ['Christian Dior', 'Dior Christian'],
  ['A B', 'B A'], ['A B', 'AB'], ['A B C', 'AB C'], ['AB C', 'A BC'], ['A B', 'A B A'], ['A A', 'A'], ['A A', 'A B'], ['A B', 'A A'], ['A B C', 'A B D'], ['Viktor&Rolf', 'Viktor & Rolf'],
  ['Viktor&Rolf', 'Viktor Rolf'], ['Viktor and Rolf', 'ViktorRolf'], ['Dolce & Gabbana', 'Dolce Gabbana'], ['Dolce & Gabbana', 'D&G'], ['L\'Artisan Parfumeur', 'L Artisan Parfumeur'],
  ['L\'Artisan Parfumeur', 'Artisan Parfumeur'], ['Penhaligon\'s', 'Penhaligons'], ['Penhaligon\'s', 'Penhaligon s'], ['Hermès', 'HERMES'], ['Al-Jazeera', 'Al Jazeera'], ['Al-Jazeera', 'AlJazeera'],
  ['Al Jazeera Perfumes', 'Al-Jazeera'], ['4711', '47 11'], ['27 87', '2787'], ['Nº 1 Parfums', 'No 1 Parfums'], ['Nº 1 Parfums', 'N1 Parfums'], ['香水', '香水'], ['香水', 'Dior'], ['Dior 100ml', 'Dior'],
];
for (const house of houses.slice(0, 220)) {
  const words = house.split(' ');
  pairs.push([house, r.pick(houses)], [house, house.toUpperCase()], [house, words.slice(0, 1 + r.below(words.length)).join(' ')], [words.slice(r.below(words.length)).join(' '), house]);
  pairs.push([house, house.replace(/ /g, '')], [house, `${house} ${r.pick(['Parfums', 'Perfumes', 'Paris', 'and Sons', '& Co'])}`], [`${r.pick(['By', 'Maison', 'Parfums'])} ${house}`, house]);
  pairs.push([house, words.slice().reverse().join(' ')], [house, corpus.withSlip(r, house)], [house, house.replace(/[.&' -]/g, '')]);
}
corpus.write('names', 'same_brand', pairs.map(([a, b]) => ({ input: { a, b }, output: sameBrand(a, b) })));

// --- matchEntry, counterpart: the perfumes of a house, written the ways the sources write them ---
const bases = corpus.unique(rows.map(row => corpus.plain(row.name))).filter(name => name.length > 0);
const year = () => r.pick([null, null, null, 0, 1996, 2015, 2015, 2015, 2015, 2015, 2016, 2016, 2014, 2018, 2020, 2021, 2010]);
const wearer = () => r.pick([null, null, null, 'male', 'female', 'unisex', '']);
/** A name of the house: this perfume's, written some way, or (now and then) another's. */
const written = base => {
  const digit = /\d/.test(base) ? base.replace(/\d/, d => (Number(d) + 1) % 10) : `${base} ${1 + r.below(3)}`;
  return r.pick([
    base, base, base, base, base, base, base, base.toUpperCase(), `${base} ${r.pick(CONCENTRATIONS)}`, `${base} ${r.pick(CONCENTRATIONS.slice(0, 3))}`, `${base} ${r.pick(CONCENTRATIONS.slice(0, 3))}`,
    `${base} ${r.pick(WEARERS)}`, `${base} ${r.pick(WEARERS)}`, `${base} (${r.pick([1996, 2015, 2016, 2018, 2021])})`, `${base} ${r.pick(CONCENTRATIONS)} (${r.pick([2015, 2016, 2021])})`,
    corpus.withSlip(r, base), corpus.withSlip(r, base), digit, `${base} ${r.pick(WEARERS)} ${r.pick(CONCENTRATIONS)}`, r.pick(bases), `${base} Intense`,
  ]);
};
const named = base => ({ name: written(base), variant: r.pick([null, null, null, null, undefined, '', ...CONCENTRATIONS.slice(0, 5)]), year: year(), gender: wearer() });
const families = [];
for (let i = 0; i < 900; i++) {
  const base = i < 40 ? r.pick(['Vanextasy', 'Reflection 45', 'Sauvage', 'Philosykos', 'Azzure Oud', 'Hersh No 1', 'Liu', 'Twin Note']) : r.pick(bases);
  families.push({ one: named(base), others: Array.from({ length: r.pick([0, 1, 1, 2, 2, 3, 4, 6]) }, () => named(base)) });
}
// The Jest tests' own
const one = (name, year = null, variant = null) => ({ name, variant, year, gender: null });
const sauvages = [one('Sauvage', 2015, 'Eau de Toilette'), one('Sauvage', 2018, 'Eau de Parfum'), one('Sauvage Elixir', 2021)];
const man = { ...one('Reflection 45 Man', 2020), gender: 'male' };
const told = [
  [one('Sauvage Eau de Parfum', 2018), sauvages], [one('Sauvage Elixir (2021)'), sauvages], [one('Concentra Eau de Parfum', 2018), [one('Concentra', 2015, 'Eau de Toilette')]],
  [one('Something Else', 2020), [one('Sauvage', 2015)]], [one('Reflection Woman', 2007), [one('Reflection Man', 2006)]],
  [{ ...one('Reflection Woman', 2007), gender: 'female' }, [{ ...one('Reflection Man', 2007), gender: 'male' }]], [{ ...one('Reflection 45', 2020), gender: 'male' }, [man]],
  [one('Reflection 45', 2020), [man]], [one('Philosykos Eau de Parfum', 1996), [one('Philosykos', 1996, 'Eau de Toilette'), one('Philosykos', 2012, 'Eau de Parfum')]],
  [one('Relance', 2021), [one('Relance', 1975)]], [one('Dylan Turquoise', 2020), [one('Dylan Turquoise', null, 'Eau de Toilette')]],
  [one('Twin Note', 2015), [one('Twin Note', 2015, 'Eau de Parfum'), one('Twin Note', 2015, 'Eau de Toilette')]],
  ...[['Vanextasy', 'Vanexstasy', 2020], ['Azzure Oud', 'Azzure Aoud', 2024], ['Roses Elixir', 'Rose Elixir', 2010], ["Fiori d'Ambra", "Fiore d'Ambra", 2004]].map(([a, b, y]) => [one(a, y), [one(b, y)]]),
  [one('Vanextasy', 2020), [one('Vanexstasy', 2021)]], [one('Vanextasy', 2020), [one('Vanexstasy')]], [one('Vanextasy'), [one('Vanexstasy', 2020)]], [one('Lui', 2017), [one('Liu', 2017)]],
  [one('iDiva', 2019), [one('iDivo', 2019)]], [one('Hersh No 2', 2025), [one('Hersh No 1', 2025)]], [one('The Only One 2', 2019), [one('The Only One', 2019)]],
  [one('Vanextasy', 2020, 'Extrait'), [one('Vanextasy', 2020, 'Eau de Parfum'), one('Vanexstasy', 2020)]], [one('Vanextasy', 2020), [one('Vanexstasy', 2020), one('Vanextazy', 2020)]],
  [one(''), []], [one(''), [one('')]], [one('Eau de Parfum'), [one('Eau de Parfum'), one('Parfum')]], [one('Sauvage'), []], [one('2015'), [one('2015')]], [one('Sauvage 2015'), [one('Sauvage', 2015), one('Sauvage', 2016)]],
];
for (const [a, others] of told) families.push({ one: a, others });
const asJson = perfume => ({ name: perfume.name, variant: perfume.variant ?? null, year: perfume.year, gender: perfume.gender });
corpus.write('names', 'counterpart', families.map(({ one, others }) => {
  const found = counterpart(one, others);
  return { input: { one: asJson(one), others: others.map(asJson) }, output: { match: found.match ? others.indexOf(found.match) : null, unsure: found.unsure } };
}));
corpus.write('names', 'match_entry', families.map(({ one, others }, i) => {
  // Entries as the second source lists a house: a name with everything in it, a year, a wearer
  const entries = others.map((other, at) => ({ sid: 1000 + i * 10 + at, path: `p/${at}`, name: `${other.name} ${other.variant ?? ''}`.trim(), year: other.year, gender: other.gender }));
  const found = matchEntry(one, entries);
  return { input: { row: asJson(one), entries }, output: found ? entries.indexOf(found) : null };
}));

// --- formOf ---
const FORMS = ['Hair Mist', 'Scented Hair Mist', 'Solid Perfume', 'Pocket Perfume', 'Oil', 'Hair & Body Mist', 'Body Lotion', 'Shower Gel', 'Deodorant Stick', 'Travel Spray', 'Refill', 'Roll-On',
  'Perfume', 'Parfum', 'Cologne', 'Elixir', 'Limited Edition', 'Body', 'Brume pour les Cheveux', 'Huile de Parfum', 'Eau de Parfum', 'Candle', 'Soap', 'Talc', 'After Shave Balm', 'Set', 'de', 'and',
  'Hair Mist 30ml', 'Hair Mist (2020)', 'Mist Hair', 'Powder Perfume', 'la Bougie', 'Le Savon'];
const forms = [
  ['Baccarat Rouge 540 Scented Hair Mist', 'Baccarat Rouge 540'], ['Philosykos Solid Perfume', 'Philosykos'], ['Debaser Pocket Perfume', 'Debaser'], ['Aventus Oil', 'Aventus'],
  ['Not a Perfume Hair & Body Mist', 'Not a Perfume'], ['Sauvage Parfum', 'Sauvage'], ['Sauvage Elixir', 'Sauvage'], ['Aventus Cologne', 'Aventus'], ['Philosykos Limited Edition', 'Philosykos'],
  ['Oil Fiction', 'Oil'], ['Aventus', 'Aventus'], ['Body Kouros', 'Kouros'], ['', ''], ['Oil', ''], ['', 'Oil'], ['Hair Mist', 'Hair'], ['Hair Mist', 'Hair Mist'], ['Aventus  Oil', 'aventus'],
  ['AVENTUS OIL', 'Aventus'], ['Aventus-Oil', 'Aventus'], ['Aventus Oil 100ml', 'Aventus 50ml'], ['Aventus & Oil', 'Aventus'], ['Aventus and', 'Aventus'], ['Aventus Perfume', 'Aventus'],
  ['Aventus Perfume Oil', 'Aventus'], ['Aventus Oil Perfume', 'Aventus'], ['Aventus de la Oil', 'Aventus'], ['Aventus pour le Parfum', 'Aventus'], ['Élixir Hair Mist', 'Elixir'],
  ['L\'Homme Hair Mist', 'LHomme'], ['N°5 Hair Mist', 'No 5'], ['No.5 Hair Mist', 'N°5'], ['Aventus Roll On', 'Aventus'], ['Aventus Rollerball', 'Aventus'], ['Aventus Oil', 'Aventus Oil'],
  ['Aventus Oil Oil', 'Aventus Oil'], ['Aventus Cologne Oil', 'Aventus'], ['Aventus Cologne Oil', 'Aventus Cologne'], ['Oil Aventus', 'Aventus'], ['Aventu Oil', 'Aventus'],
];
for (const base of corpus.some(r, bases, 160)) {
  forms.push([`${base} ${r.pick(FORMS)}`, base], [`${base} ${r.pick(FORMS)} ${r.pick(FORMS)}`, base], [`${base} ${r.pick(FORMS)}`, r.pick(bases)], [`${r.pick(FORMS)} ${base}`, base]);
  forms.push([`${base} ${r.pick(FORMS)}`.toUpperCase(), base.toLowerCase()], [`${base} ${r.pick(FORMS)}`, base.split(' ')[0]], [base, `${base} ${r.pick(FORMS)}`]);
}
corpus.write('names', 'form_of', forms.map(([name, base]) => ({ input: { name, base }, output: formOf(name, base) })));
