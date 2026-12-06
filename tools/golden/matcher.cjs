#!/usr/bin/env node
/**
 * Golden data of src/catalog/matcher.ts: tests/golden/matcher/*.json.
 * Run: mise exec node@22 -- node tools/golden/matcher.cjs
 *
 * rows.json is the table of perfumes the other two files point into (`row`, `rows`: places
 * in it), so that thousands of cases do not each repeat a perfume. Scores are written twice:
 * as a number to read, and as the 64 bits of that number (`bits`), which is what is compared.
 */
const corpus = require('./text-corpus.cjs');
const { tokenize } = corpus.load('catalog/normalize.js');
const { editDistance, scoreDetail, rank } = corpus.load('catalog/matcher.js');

const r = corpus.rng(11);

// --- editDistance ---
const words = corpus.unique(corpus.texts(2, { labelled: 20, made: 0 }).flatMap(text => tokenize(text))).filter(word => word.length > 0);
const pairs = [
  ['aventus', 'avnetus'], ['sauvage', 'suavage'], ['ab', 'cd'], ['abc', 'xbcd'], ['kitten', 'sitting'], ['abcdef', 'ghijkl'], ['a😀b', 'ab'],
  ['', ''], ['', 'a'], ['a', ''], ['', 'abcd'], ['abcd', ''], ['a', 'a'], ['a', 'b'], ['ab', 'ba'], ['abc', 'acb'], ['abcd', 'badc'], ['ca', 'abc'],
  ['abcdef', 'abcdef'], ['abcdef', 'abcdfe'], ['abcdef', 'bacdef'], ['abcdef', 'abdcef'], ['abcdef', 'fedcba'], ['aaaa', 'aaa'], ['aaaa', 'aaaaa'],
  ['é', 'e'], ['é', 'é'], ['😀', '😃'], ['😀', '😀'], ['😀a', 'a😀'], ['😀😃', '😃😀'], ['日本', '本日'], ['日本語', '日本'], ['ß', 'ss'],
  ['x'.repeat(46), 'x'.repeat(47)], ['x'.repeat(47), 'x'.repeat(47)], ['x'.repeat(47), 'x'.repeat(48)], ['x'.repeat(48), 'x'.repeat(49)],
  ['x'.repeat(60), `${'x'.repeat(30)}y${'x'.repeat(29)}`], ['ab'.repeat(40), 'ba'.repeat(40)], ['abc'.repeat(30), 'abd'.repeat(30)],
  // More than one above the limit: the last row's smallest number is within it, its last number is not
  ['xxab', 'abyy'], ['xxxabc', 'abcyyy'], ['xxabcdefgh', 'abcdefghyy'], ['abcdxx', 'yyabcd'],
  ['x'.repeat(200), 'x'.repeat(203)], ['x'.repeat(200), 'x'.repeat(204)], [`${'a'.repeat(100)}b`, `b${'a'.repeat(100)}`],
];
for (let i = 0; i < 260; i++) {
  const word = r.pick(words);
  pairs.push([word, corpus.slip(r, word)], [corpus.slip(r, word), word], [word, corpus.slip(r, corpus.slip(r, word))], [word, r.pick(words)]);
  if (r.chance(1, 5)) pairs.push([word, word], [word, word.slice(0, r.below(word.length + 1))], [word, corpus.slip(r, corpus.slip(r, corpus.slip(r, word)))]);
}
const distances = [];
for (const [a, b] of pairs) for (const max of corpus.unique([r.pick([1, 2, 3]), r.pick([0, 1, 2, 3, 5, 10]), ...(a.startsWith('xx') || b.startsWith('yy') ? [1, 2, 3] : [])])) distances.push({ input: { a, b, max }, output: editDistance(a, b, max) });
// Without a limit given the TypeScript takes 3: the same answers
for (const [a, b] of pairs) if (editDistance(a, b) !== editDistance(a, b, 3)) throw new Error('editDistance without a limit is not the one with 3');
corpus.write('matcher', 'edit_distance', distances);

// --- the perfumes ---
const odd = [
  { brand: '', name: '' }, { brand: 'Creed', name: '' }, { brand: '', name: 'Aventus' }, { brand: 'The', name: 'Of' }, { brand: 'Creed', name: '(2011)' },
  { brand: 'Creed', name: 'Eau de Parfum' }, { brand: 'Creed', name: 'Aventus', variant: '' }, { brand: 'Creed', name: 'Aventus', variant: 'Eau de Parfum', votes: -1 },
  { brand: 'Creed', name: 'Aventus', votes: -5 }, { brand: 'Creed', name: 'Aventus', votes: 1e15 }, { brand: 'Creed', name: 'Aventus', votes: 1 },
  { brand: 'Creed', name: 'Aventus', votes: 9 }, { brand: 'Creed', name: 'Aventus', votes: 9999 }, { brand: 'Creed', name: 'Aventus', votes: 10000 },
  { brand: 'Creed', name: 'Aventus', votes: 123456 }, { brand: '香水', name: '香奈儿五号' }, { brand: 'Новая Заря', name: 'Красная Москва', votes: 55 },
  { brand: 'Chanel', name: 'N°5', variant: 'Eau de Parfum', votes: 7000 }, { brand: 'Chanel', name: 'No 5 L\'Eau', votes: 900 }, { brand: 'Chanel', name: 'Nº 19', variant: 'Poudré' },
  { brand: 'Paco Rabanne', name: 'One Million', variant: 'Eau de Toilette', votes: 6000 }, { brand: 'Paco Rabanne', name: '1 Million Elixir', votes: 800 },
  { brand: 'Calvin Klein', name: 'CK One', votes: 4000 }, { brand: 'Juliette Has a Gun', name: 'Not a Perfume', votes: 3000 },
  { brand: 'Roses are Roses', name: 'Roses are Roses' }, { brand: 'Parfums', name: 'Parfums' }, { brand: 'Eau', name: 'Eau' }, { brand: 'Paris', name: 'Paris', variant: 'Paris' },
  { brand: 'Dior', name: 'Sauvage Eau de Parfum' }, { brand: 'Dior', name: 'Sauvage Elixir', votes: 4000 }, { brand: 'Dior', name: 'Sauvage', variant: 'Parfum', votes: 2500 },
  { brand: 'Dior', name: 'Dior Homme (2020)', variant: 'Eau de Toilette', votes: 1500 }, { brand: 'Dior', name: 'Dior Homme (1899)' }, { brand: 'Dior', name: 'Dior Homme (2020) ' },
  { brand: 'Dior', name: 'Homme Homme Homme' }, { brand: 'Yves Saint Laurent', name: 'Yves Saint Laurent' }, { brand: 'YSL', name: 'Y' }, { brand: 'A B C D', name: 'E' },
  { brand: 'Maison Francis Kurkdjian', name: 'Baccarat Rouge 540', variant: 'Hair Mist', votes: 300 }, { brand: 'Tom Ford', name: 'Tobacco Vanille', variant: 'EDP 100ml' },
  { brand: 'x'.repeat(60), name: 'y'.repeat(60) }, { brand: 'Constructeur', name: 'Prototype' }, { brand: 'Ten', name: 'Ten Ten 10' }, { brand: 'Edp', name: 'Edt Edc' },
];
const rows = [...corpus.JEST_ROWS, ...odd, ...corpus.CASES, ...corpus.perfumes(r, 1500)];
// As the Rust reads them: a version and a number of votes, or none (the TypeScript takes "not given" and null for one)
corpus.write('matcher', 'rows', rows.map(({ brand, name, variant, votes }) => ({ brand, name, variant: variant ?? null, votes: votes ?? null })));
const byBrand = new Map(), byWord = new Map();
rows.forEach((row, at) => {
  const house = tokenize(row.brand).join(' ');
  byBrand.set(house, [...(byBrand.get(house) ?? []), at]);
  for (const word of new Set(tokenize(row.name))) byWord.set(word, [...(byWord.get(word) ?? []), at]);
});
/** A perfume that could be taken for this one: of its house, or with a word of its name. */
const neighbour = at => {
  const near = corpus.unique([...(byBrand.get(tokenize(rows[at].brand).join(' ')) ?? []), ...tokenize(rows[at].name).flatMap(word => byWord.get(word) ?? [])]).filter(other => other !== at);
  return near.length > 0 ? r.pick(near) : r.below(rows.length);
};

// --- scoreDetail ---
const scores = [];
const ask = (query, row, mode) => {
  const { score, houseOnly } = scoreDetail(query, rows[row], mode);
  scores.push({ input: { query, row, mode }, output: { score: Number.isFinite(score) ? score : String(score), bits: corpus.bits(score), houseOnly } });
};
const known = corpus.JEST_ROWS.length + odd.length + corpus.CASES.length;
const plainTexts = ['', ' ', 'the', 'eau de parfum', 'edp', '100ml', 'a', 'x', '540', '5', 'one', '1', 'no 5', 'N°5', 'creed', 'aventus', 'CREED', 'av', 'cr', 'avent', 'avnet',
  'eau eau eau sauvage', 'sauvage sauvage', 'dior dior homme', 'homme', 'pour homme', 'paris', 'parfums', 'y', 'ysl', 'YSL Y', 'mfk br540', 'jpg le male', 'ck', 'ck one',
  'not a perfume', 'juliette has a gun not a perfume', 'roses', 'roses are roses', 'one million', '1 million', 'million', 'elixir', 'intense', 'hair mist', 'limited edition',
  'creed aventus elixir', 'creed aventus hair mist', 'creed aventus eau de toilette', 'aventus edt', 'aventus 2011', 'aventus (2011)', 'xxxxxxxxxx', 'x'.repeat(60),
  `${'x'.repeat(59)}z`, 'y'.repeat(60), 'creedaventus', 'cre ed aven tus', 'aven tus', 'tobaccovanille', 'baccaratrouge540', 'constructeur prototype', 'ten', 'ten ten 10', '10',
  'amber cedar rose musk jasmine citrus vanilla leather tobacco oud patchouli vetiver neroli iris tonka benzoin incense myrrh saffron cardamom pepper ginger',
  '香水', '香奈儿五号', 'Красная Москва', 'красная', '😀', 'Aventus 😀 Creed'];
for (const query of corpus.unique([...corpus.JEST_TEXTS, ...plainTexts])) {
  for (const mode of ['match', 'autocomplete']) {
    // Against the perfumes of the Jest tests and the odd ones: every pairing a test makes is among these
    for (const row of corpus.some(r, [...Array(corpus.JEST_ROWS.length + odd.length).keys()], 5)) ask(query, row, mode);
  }
}
// Every pairing of the Jest tests, by name
const jest = (query, found, mode) => {
  const row = rows.findIndex(row => row.brand === found.brand && row.name === found.name && (row.variant ?? null) === (found.variant ?? null) && (row.votes ?? null) === (found.votes ?? null));
  if (row < 0) throw new Error(`No row for ${JSON.stringify(found)}`);
  ask(query, row, mode);
};
const J = Object.fromEntries(corpus.JEST_ROWS.map(row => [`${row.brand}|${row.name}|${row.variant ?? ''}`, row]));
for (const [query, key, mode] of [
  ['bacc', 'Maison Francis Kurkdjian|Baccarat Rouge 540|Eau de Parfum', 'autocomplete'], ['bacc', 'Alkemia|Baccante|', 'autocomplete'], ['creed av', 'Creed|Aventus|', 'autocomplete'],
  ['CREED AVNETUS eau de parfum 100ml vaporisateur spray', 'Creed|Aventus|', 'match'], ['CREED AVNETUS eau de parfum 100ml vaporisateur spray', 'Creed|Aventus Cologne|', 'match'],
  ['MAISON FRANCIS KURKDJIAN PARIS BACCARAT ROUGE 540 EXTRAIT DE PARFUM 70ml', 'Maison Francis Kurkdjian|Baccarat Rouge 540|Extrait de Parfum', 'match'],
  ['MAISON FRANCIS KURKDJIAN PARIS BACCARAT ROUGE 540 EXTRAIT DE PARFUM 70ml', 'Maison Francis Kurkdjian|Baccarat Rouge 540|Eau de Parfum', 'match'],
  ['maison francis kurkdjian baccaratrouge 540', 'Maison Francis Kurkdjian|Baccarat Rouge 540|Eau de Parfum', 'match'], ['mon paris', 'Yves Saint Laurent|Mon Paris|', 'autocomplete'],
  ['mon paris', 'Guerlain|Mon Guerlain|', 'autocomplete'], ['one million paco', 'Rabanne|1 Million|', 'match'],
  ['CREED AVENTUS amber cedar rose musk jasmine citrus vanilla leather tobacco oud', 'Creed|Aventus|', 'match'], ['asdkjh qwerty', 'Creed|Aventus|', 'match'],
  ['Loren', 'Al Ambra|Loren|', 'match'], ['Al Ambra Loren', 'Al Ambra|Loren|', 'match'], ['Oud & Roses', 'Ahmed Al Maghribi|Oud & Roses|Eau de Parfum', 'match'],
  ['Oud & Roses', 'Roses are Roses|Roses & Oud|', 'match'], ['OUD & ROSES EXTRAIT DE PARFUM 60 ml', 'Ahmed Al Maghribi|Oud & Roses|Eau de Parfum', 'match'],
  ['OUD & ROSES EXTRAIT DE PARFUM 60 ml', 'Roses are Roses|Roses & Oud|', 'match'], ["Bade'e Al Oud Honor & Glory", 'Lattafa|Honor & Glory|', 'match'],
  ["Bade'e Al Oud Honor & Glory", 'Lattafa|Oud for Glory|', 'match'], ['Al Anbar Loren', 'Al Ambra|Loren|', 'match'], ['Al Anbar Loren', 'Al-Muhib|Anbar|', 'match'],
  ['Al Jazeera Perfumes Loren', 'Al Ambra|Loren|', 'match'], ['Al Jazeera Perfumes Loren', 'Al-Jazeera|Malachite|', 'match'], ['Mortal Skin', 'Montale|Skin|', 'match'],
  ['Al Amber Black Forest', 'Al Ambra|Black Forest|', 'match'], ['YSL Y', 'Yves Saint Laurent|Y|Eau de Parfum', 'match'], ['Rayhaan Reef', 'rayhaan|Rayhaan Elixir|', 'match'],
  ['Rayhaan', 'rayhaan|Aquatica|', 'match'], ['Al Jazeera Perfumes Zzyzx', 'Al-Jazeera|Sidra|', 'match'], ['Valentino', 'Valentino|Valentina (2011)|', 'match'],
  ['Jean Paul Gaultier', 'Jean Paul Gaultier|Gaultier² (2005)|', 'match'], ['Escentric Molecules', 'Escentric Molecules|Molecule 01|', 'match'],
  ['Dubai Musk', 'Al Ambra|Dubai Musk|', 'match'], ['Dubai Musk', 'Sense Dubai|Musk|', 'match'], ['Divine', 'Divine|Divine|Eau de Parfum', 'match'],
  ['Divine Cherry', 'Hamidi Oud & Perfumes|Divine Cherry|', 'match'], ['Divine Cherry', 'Divine|Divine|Eau de Parfum', 'match'], ['Reef 33', 'Reef|Reef 33|Eau de Parfum', 'match'],
  ['Bleu de Chanel', 'Chanel|Bleu de Chanel|Eau de Parfum', 'match'], ['Dior Homme Intense', 'Dior|Dior Homme Intense (2011)|', 'match'],
  ['Dior Eau Sauvage Eau de Toilette', 'Dior|Eau Sauvage|Eau de Toilette', 'match'], ['Dior Eau Sauvage Eau de Toilette', 'Dior|Sauvage|Eau de Toilette', 'match'],
  ['Dior Sauvage Eau de Toilette', 'Dior|Sauvage|Eau de Toilette', 'match'], ['Dior Sauvage Eau de Toilette', 'Dior|Eau Sauvage|Eau de Toilette', 'match'],
  ['Eau Sauvage', 'Dior|Eau Sauvage|Eau de Toilette', 'match'], ['Eau Sauvage', 'Dior|Sauvage|Eau de Toilette', 'match'], ['Sauvage Parfum', 'Dior|Sauvage Parfum|', 'match'],
  ['Sauvage Parfum', 'Dior|Sauvage|Eau de Parfum', 'match'], ['Dior Sauvage Elixir', 'Dior|Sauvage|Eau de Toilette', 'match'], ['Dior Sauvage Eau de Parfum', 'Dior|Sauvage|Eau de Toilette', 'match'],
  ['CREED AVENTUS eau de parfum 100ml', 'Creed|Aventus|', 'match'], ['Creed Aventus Absolu', 'Creed|Aventus|', 'match'], ['Tom Ford noir exrteme', 'Tom Ford|Noir Extreme|Eau de Parfum', 'match'],
  ['Tom Ford noir exrteme', 'Tom Ford|Noir|Eau de Parfum', 'match'], ['loren', 'Al Ambra|Loren|', 'autocomplete'], ['loren', 'Lorenzo Villoresi|Teint de Neige|Eau de Toilette', 'autocomplete'],
  ['lorenzo villoresi', 'Lorenzo Villoresi|Teint de Neige|Eau de Toilette', 'autocomplete'], ['lorenzo villoresi', 'Lorenzo Villoresi|Yerbamate|', 'autocomplete'],
  ['Zafira', 'Atelier A|Zafira|', 'match'], ['Zafira', 'Atelier C|Zafira|', 'match'],
]) jest(query, J[key], mode);
// Every perfume as labels and shops write it, against itself and against one that could be taken for it
for (let at = 0; at < rows.length; at++) {
  const all = corpus.labels(r, rows[at]);
  // (All the perfumes of the tests and of the price cases, and every third of the made-up ones)
  if (at >= known && at % 3 !== 0) continue;
  const texts = corpus.some(r, all, at < known ? 10 : 2);
  for (const query of texts) {
    const mode = r.chance(2, 3) ? 'match' : 'autocomplete';
    ask(query, at, mode);
    if (at < known || r.chance(1, 2)) ask(query, neighbour(at), mode);
    if (r.chance(1, 6)) ask(query, r.below(rows.length), r.pick(['match', 'autocomplete']));
  }
}
corpus.write('matcher', 'score', scores);

// --- rank ---
const ranks = [];
const order = (query, among, mode, limit) => {
  const list = among.map(at => ({ ...rows[at], at: undefined }));
  const found = rank(query, list, mode, limit);
  ranks.push({
    input: { query, mode, limit, rows: among },
    output: found.map(({ row, score, houseOnly }) => ({ row: list.indexOf(row), score, bits: corpus.bits(score), houseOnly })),
  });
};
const at = (brand, name, variant = null) => {
  const found = rows.findIndex(row => row.brand === brand && row.name === name && (row.variant ?? null) === variant);
  if (found < 0) throw new Error(`No row ${brand} ${name}`);
  return found;
};
// The Jest tests' own
const reefs = [33, 21, 29, 19, 31, 11].map(n => at('Reef', `Reef ${n}`, n === 33 ? null : null));
const rareReef = at('Afnan Perfumes', 'Rare Reef');
order('Reef', [...reefs, rareReef], 'match', 5);
order('Reef', [...reefs, at('Coral', 'Blue Reef Lagoon Water'), at('Atoll', 'Night Reef Garden Mist')], 'match', 5);
order('Reef 33', [...reefs, rareReef], 'match', 2);
order('Zafira', [at('Atelier A', 'Zafira'), at('Atelier B', 'Zafira'), at('Atelier D', 'Zafira')], 'match', 3);
const code = [at('Giorgio Armani', 'Armani Code (2004)', 'Eau de Toilette'), at('Giorgio Armani', 'Armani Code (2021)', 'Eau de Parfum'), at('Giorgio Armani', 'Armani Code (2024)', 'Eau de Parfum'), at('Giorgio Armani', 'Armani Code Profumo')];
for (const text of ['Armani Code Profumo 110 ml edp', 'Giorgio Armani Armani Code Profumo 110 ml edp', 'GIORGIO ARMANI Code Homme Profumo - Eau de Parfum 110 ml', 'Giorgio Armani Code Profumo']) order(text, code, 'match', 1);
// The edges: nothing to rank, nothing asked for, perfumes whose score is no number
order('Reef', [], 'match', 5);
order('Reef', reefs, 'match', 0);
order('', reefs, 'match', 5);
order('Creed Aventus', rows.map((row, i) => i).filter(i => rows[i].brand === 'Creed' && rows[i].name === 'Aventus'), 'match', 50);
order('Creed Aventus', rows.map((row, i) => i).filter(i => rows[i].brand === 'Creed' && rows[i].name === 'Aventus'), 'autocomplete', 50);
order('creed', rows.map((row, i) => i).filter(i => rows[i].brand === 'Creed'), 'autocomplete', 50);
// A perfume, as written, among those that could be taken for it and some that could not
for (let i = 0; i < 420; i++) {
  const one = i < known ? i : r.below(rows.length);
  const house = byBrand.get(tokenize(rows[one].brand).join(' ')) ?? [];
  const named = tokenize(rows[one].name).flatMap(word => byWord.get(word) ?? []);
  const among = corpus.unique([...corpus.some(r, house, 14), ...corpus.some(r, corpus.unique(named), 18), ...Array.from({ length: 12 }, () => r.below(rows.length)), one]);
  // The order the candidates come in decides between equals: not the order of the table
  for (let k = among.length - 1; k > 0; k--) { const j = r.below(k + 1); [among[k], among[j]] = [among[j], among[k]]; }
  const mode = r.chance(2, 3) ? 'match' : 'autocomplete';
  const query = r.chance(1, 4) ? rows[one].brand : r.pick(corpus.labels(r, rows[one]));
  order(query, among, mode, r.pick([1, 3, 5, 5, 10, 20, 1000]));
}
// A house with many perfumes, only its name read
for (const house of ['Creed', 'Dior', 'Tom Ford', 'Maison Francis Kurkdjian', 'Al Haramain', 'Hamidi Oud & Perfumes', 'D.S. & Durga', 'Reef', '4711']) {
  const key = tokenize(house).join(' ');
  const among = [...(byBrand.get(key) ?? []), ...Array.from({ length: 10 }, () => r.below(rows.length))];
  for (const mode of ['match', 'autocomplete']) for (const limit of [5, 100]) order(house, among, mode, limit);
}
corpus.write('matcher', 'rank', ranks);
