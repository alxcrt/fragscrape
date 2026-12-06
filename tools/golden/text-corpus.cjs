/**
 * Inputs for the golden files of the text core (normalize, matcher, names, merge) and its timings.
 *
 * Everything here is made from a seed, so that a generator writes the same file every time
 * it runs: the texts of the Jest tests, the houses and names of tools/price-search-cases.json
 * and of tools/bench/text-words.json in the forms a label or a shop gives them (as
 * tools/measure-matcher.cjs builds them), and hand-picked odd ones: accents, other scripts,
 * emoji, punctuation, numbers, concentrations, years, sizes, very long and empty texts.
 * Only texts a Rust `&str` can hold (no lone surrogates). Nothing here reaches the network.
 */
const fs = require('node:fs');
const path = require('node:path');

const ORACLE = require('../e2e/lib/common.cjs').oraclePath();
const ROOT = path.resolve(__dirname, '..', '..');
/** A compiled module of the TypeScript. */
const load = name => require(path.join(ORACLE, 'dist', name));
/** A package of the TypeScript's own. */
const pack = name => require(path.join(ORACLE, 'node_modules', name));

/** Write tests/golden/<module>/<name>.json and say how many cases it holds. */
function write(module, name, cases) {
  const dir = path.join(ROOT, 'tests', 'golden', module);
  fs.mkdirSync(dir, { recursive: true });
  fs.writeFileSync(path.join(dir, `${name}.json`), `${JSON.stringify(cases, null, 1)}\n`);
  console.log(`${module}/${name}\t${cases.length}`);
}

/** mulberry32: the same numbers in JavaScript and in Rust (benches/text.rs has it too). */
function rng(seed) {
  let a = seed >>> 0;
  const next = () => {
    a = (a + 0x6d2b79f5) >>> 0;
    let t = a;
    t = Math.imul(t ^ (t >>> 15), t | 1);
    t ^= t + Math.imul(t ^ (t >>> 7), t | 61);
    return (t ^ (t >>> 14)) >>> 0;
  };
  const below = n => next() % n;
  return { next, below, pick: list => list[below(list.length)], chance: (n, of) => below(of) < n };
}

/** A number's 64 bits as hex; "nan" for any NaN (its bits are not one pattern). */
function bits(x) {
  if (Number.isNaN(x)) return 'nan';
  const view = new DataView(new ArrayBuffer(8));
  view.setFloat64(0, x);
  return view.getBigUint64(0).toString(16).padStart(16, '0');
}

const WORDS = JSON.parse(fs.readFileSync(path.join(ROOT, 'tools', 'bench', 'text-words.json'), 'utf8'));
const CASES = JSON.parse(fs.readFileSync(path.join(ROOT, 'tools', 'price-search-cases.json'), 'utf8'))
  .map(({ brand, name, variant }) => ({ brand, name, variant }));

/** The perfumes of the Jest tests (tests/catalog/matcher.test.ts, names.test.ts, catalog.test.ts). */
const JEST_ROWS = [
  { brand: 'Creed', name: 'Aventus', votes: 8900 },
  { brand: 'Creed', name: 'Aventus Cologne', votes: 1609 },
  { brand: 'Maison Francis Kurkdjian', name: 'Baccarat Rouge 540', variant: 'Eau de Parfum', votes: 5442 },
  { brand: 'Maison Francis Kurkdjian', name: 'Baccarat Rouge 540', variant: 'Extrait de Parfum', votes: 3408 },
  { brand: 'Alkemia', name: 'Baccante', votes: 23 },
  { brand: 'Yves Saint Laurent', name: 'Mon Paris', votes: 2000 },
  { brand: 'Guerlain', name: 'Mon Guerlain', votes: 3000 },
  { brand: 'Rabanne', name: '1 Million', votes: 5000 },
  { brand: 'Al Ambra', name: 'Loren', votes: 48 },
  { brand: 'Ahmed Al Maghribi', name: 'Oud & Roses', variant: 'Eau de Parfum', votes: 69 },
  { brand: 'Roses are Roses', name: 'Roses & Oud' },
  { brand: 'Lattafa', name: 'Honor & Glory', votes: 1211 },
  { brand: 'Lattafa', name: 'Oud for Glory', votes: 2782 },
  { brand: 'Al-Muhib', name: 'Anbar' },
  { brand: 'Al-Jazeera', name: 'Malachite', votes: 16 },
  { brand: 'Montale', name: 'Skin' },
  { brand: 'Al Ambra', name: 'Black Forest' },
  { brand: 'Yves Saint Laurent', name: 'Y', variant: 'Eau de Parfum' },
  { brand: 'rayhaan', name: 'Rayhaan Elixir', votes: 105 },
  { brand: 'rayhaan', name: 'Aquatica', votes: 1007 },
  { brand: 'Al-Jazeera', name: 'Sidra' },
  { brand: 'Valentino', name: 'Valentina (2011)', votes: 900 },
  { brand: 'Jean Paul Gaultier', name: 'Gaultier² (2005)' },
  { brand: 'Escentric Molecules', name: 'Molecule 01' },
  { brand: 'Al Ambra', name: 'Dubai Musk', votes: 696 },
  { brand: 'Sense Dubai', name: 'Musk', votes: 10 },
  { brand: 'Divine', name: 'Divine', variant: 'Eau de Parfum', votes: 300 },
  { brand: 'Hamidi Oud & Perfumes', name: 'Divine Cherry' },
  { brand: 'Reef', name: 'Reef 33', variant: 'Eau de Parfum' },
  { brand: 'Chanel', name: 'Bleu de Chanel', variant: 'Eau de Parfum' },
  { brand: 'Dior', name: 'Sauvage', variant: 'Eau de Toilette', votes: 9000 },
  { brand: 'Dior', name: 'Eau Sauvage', variant: 'Eau de Toilette', votes: 3000 },
  { brand: 'Dior', name: 'Dior Homme Intense (2011)' },
  { brand: 'Dior', name: 'Sauvage Parfum' },
  { brand: 'Dior', name: 'Sauvage', variant: 'Eau de Parfum', votes: 9000 },
  { brand: 'Tom Ford', name: 'Noir Extreme', variant: 'Eau de Parfum' },
  { brand: 'Tom Ford', name: 'Noir', variant: 'Eau de Parfum' },
  { brand: 'Lorenzo Villoresi', name: 'Teint de Neige', variant: 'Eau de Toilette', votes: 817 },
  { brand: 'Lorenzo Villoresi', name: 'Yerbamate', votes: 401 },
  ...[33, 21, 29, 19, 31, 11].map((n, i) => ({ brand: 'Reef', name: `Reef ${n}`, votes: 80 - i })),
  { brand: 'Afnan Perfumes', name: 'Rare Reef', votes: 420 },
  { brand: 'Coral', name: 'Blue Reef Lagoon Water' },
  { brand: 'Atoll', name: 'Night Reef Garden Mist' },
  { brand: 'Atelier A', name: 'Zafira', votes: null },
  { brand: 'Atelier B', name: 'Zafira', votes: 0 },
  { brand: 'Atelier C', name: 'Zafira' },
  { brand: 'Atelier D', name: 'Zafira', votes: 0 },
  { brand: 'Giorgio Armani', name: 'Armani Code (2004)', variant: 'Eau de Toilette', votes: 1715 },
  { brand: 'Giorgio Armani', name: 'Armani Code (2021)', variant: 'Eau de Parfum', votes: 651 },
  { brand: 'Giorgio Armani', name: 'Armani Code (2024)', variant: 'Eau de Parfum', votes: 524 },
  { brand: 'Giorgio Armani', name: 'Armani Code Profumo', votes: 1087 },
  { brand: 'Serge Lutens', name: 'Chergui', variant: 'Limited Edition', votes: 40 },
  { brand: 'Tom Ford', name: 'Black Orchid', variant: 'Parfum', votes: 900 },
  { brand: 'Le Labo', name: 'Tonka 25', variant: 'Perfume Oil' },
  { brand: 'Armaf', name: 'Club de Nuit Intense Man' },
  { brand: 'Maison Tahité', name: 'I_Ristretto' },
  { brand: 'Parfums de Marly', name: 'Delina' },
  { brand: 'Byredo', name: 'Gypsy Water' },
  { brand: 'Solstice Scents', name: 'Black Forest' },
  { brand: 'Paris Corner', name: 'Rifaaqat Ume' },
  { brand: 'Diptyque', name: 'Orphéon' },
  { brand: 'Yves Saint Laurent', name: "La Nuit de L'Homme" },
  { brand: 'Tom Ford', name: 'Tobacco Vanille' },
];

/** The texts the Jest tests match, normalise or key. */
const JEST_TEXTS = [
  'Le Mâle Élixir 125ml', "L'Homme 3.4 fl oz", 'Chanel N°5', 'chanel no 5', 'No.5', 'Sauvage EDT', 'CK One', 'Not a Perfume',
  'CREED AVENTUS eau de parfum 100ml vaporisateur spray', 'One Million', 'Mon Paris', 'bacc', 'creed av',
  'CREED AVNETUS eau de parfum 100ml vaporisateur spray', 'MAISON FRANCIS KURKDJIAN PARIS BACCARAT ROUGE 540 EXTRAIT DE PARFUM 70ml',
  'maison francis kurkdjian baccaratrouge 540', 'mon paris', 'one million paco',
  'CREED AVENTUS amber cedar rose musk jasmine citrus vanilla leather tobacco oud', 'asdkjh qwerty', 'Loren', 'Al Ambra Loren',
  'Oud & Roses', 'OUD & ROSES EXTRAIT DE PARFUM 60 ml', "Bade'e Al Oud Honor & Glory", 'Al Anbar Loren', 'Al Jazeera Perfumes Loren',
  'Mortal Skin', 'Al Amber Black Forest', 'YSL Y', 'Rayhaan Reef', 'Rayhaan', 'Al Jazeera Perfumes Zzyzx', 'Valentino',
  'Jean Paul Gaultier', 'Escentric Molecules', 'Dubai Musk', 'Divine', 'Divine Cherry', 'Reef 33', 'Bleu de Chanel',
  'Dior Homme Intense', 'Dior Eau Sauvage Eau de Toilette', 'Dior Sauvage Eau de Toilette', 'Eau Sauvage', 'Sauvage Parfum',
  'Dior Sauvage Elixir', 'Dior Sauvage Eau de Parfum', 'CREED AVENTUS eau de parfum 100ml', 'Creed Aventus Absolu',
  'Tom Ford noir exrteme', 'loren', 'lorenzo villoresi', 'Reef', 'Zafira', 'Armani Code Profumo 110 ml edp',
  'Giorgio Armani Armani Code Profumo 110 ml edp', 'GIORGIO ARMANI Code Homme Profumo - Eau de Parfum 110 ml',
  'Giorgio Armani Code Profumo', 'avnetus', 'cr', 'Aventus', 'aventus', 'avnetus', 'sauvage', 'suavage',
  // names.test.ts
  'Sauvage Eau de Parfum', 'Sauvage Elixir (2021)', 'Concentra Eau de Parfum', 'Something Else', 'Reflection Woman', 'Reflection Man',
  'Reflection 45 Man', 'Reflection 45', 'Philosykos Eau de Parfum', 'Philosykos', 'Relance', 'Dylan Turquoise', 'Twin Note',
  'Vanextasy', 'Vanexstasy', 'Azzure Oud', 'Azzure Aoud', 'Roses Elixir', 'Rose Elixir', "Fiori d'Ambra", "Fiore d'Ambra", 'Lui', 'Liu',
  'iDiva', 'iDivo', 'Hersh No 2', 'Hersh No 1', 'The Only One 2', 'The Only One', 'Vanextazy',
  'Maison Tahité – Officine Creative Profumi', 'Maison Tahité', 'D.S. & Durga', 'DS&Durga', 'Le Labo', 'Lab', 'Dior', 'Diptyque',
  'Baccarat Rouge 540 Scented Hair Mist', 'Baccarat Rouge 540', 'Philosykos Solid Perfume', 'Debaser Pocket Perfume', 'Debaser',
  'Aventus Oil', 'Not a Perfume Hair & Body Mist', 'Sauvage Elixir', 'Aventus Cologne', 'Philosykos Limited Edition', 'Oil Fiction',
  'Oil', 'Body Kouros', 'Kouros',
  // merge.test.ts
  'Ambrette seed absolute', 'Ambrette (Musk Mallow)', 'Helvetolide®', 'Jasmine', 'Jasmine Sambac', 'Bergamot', 'Pear', 'Musk', 'Moss',
  'Citruses', 'Cedar', 'Vetiver', 'Musky', 'Amber', 'Woody', 'Fruity', 'Powdery', 'Synthetic', 'Fresh', 'Spicy', 'Sweet',
  'Nathalie Lorson', 'Jane Doe',
  // catalog.test.ts
  'I_Ristretto', 'Sel_Vanille', 'Maison Inconnue', 'Emporio Armani', 'Giorgio Armani', 'Armani', 'Privé', 'Club de Nuit Intense Man',
  'Chergui', 'CHERGUI', 'Serge  Lutens', 'Black Orchid', 'Tonka 25', 'Own Photo', 'No Photo Yet', 'ippi patchouli', 'Fix Me',
];

/** Hand-picked odd texts: what a label, a shop or a source may write, and what none of them should. */
const ODD_TEXTS = [
  '', ' ', '   ', '\t', '\n', ' \t\n\r ', ' ', '  ', '﻿', ' ', '᠎', '​', ' ', ' ', '　',
  'a', 'A', 'é', 'É', 'ß', 'ẞ', 'ı', 'İ', 'İstanbul', 'ǅ', 'ﬁ', 'ﬃ', 'Ǆ', 'ſ', 'K', 'Å', 'Ω', 'µ', 'ª', 'º', '°', '№', '№5', '℡', '™', '®', '©',
  'N°5', 'N° 5', 'N °5', 'N ° 5', 'n°5', 'Nº5', 'Nº 5', 'nº5', 'N°', 'N°°5', 'N° º 5', 'xN°5', 'x N°5', '5N°5', '_N°5', 'éN°5', 'N ° 5',
  'N\t°\n5', 'No.5', 'No. 5', 'NO.5', 'no.5', 'No.', 'No.x', 'No.  5', 'no.\t5', 'xno.5', 'x no.5', 'No.5ml', 'No..5', 'No5', 'No 5', 'No,5',
  'N°5 L\'Eau', 'Nº 19 Poudré', 'No.22', 'Numéro 5', 'n ° 5 n º 6 no.7', 'Chanel N°5 Eau de Parfum 100 ml', 'n°', 'no.', 'no.5no.6', 'N°N°5',
  'Ｎ°５', 'N˚5', 'N⁰5', 'n̊5', 'No.٥', 'No.５',
  "L'Homme", 'L’Homme', 'L`Homme', 'L´Homme', "L''Homme", "l ' homme", "'", '’', '`', '´', "''", "J'adore", "d'Hermès", "Penhaligon's",
  'Dolce & Gabbana', 'Dolce&Gabbana', 'D&G', '&', '&&', ' & ', 'a&b', 'A & B & C', '＆', 'Viktor&Rolf', 'Hair & Body Mist', 'and', 'AND',
  '100ml', '100 ml', '100ML', '100 mL', '100mls', '100 MLS', '3.4 fl oz', '3.4fl oz', '3.4 fl. oz', '3,4 FL.OZ.', '3.4 fl.oz', '3.4 floz',
  '3.4 fl  oz', '1.7oz', '1.7 oz', '50cl', '50 cl', '5g', '5 g', '5 G', '100 m l', '100ml.', '100ml)', '(100ml)', '100mlx', 'x100ml', '_100ml',
  '100ml_', '1.2.3ml', '1,5ml', '1.ml', '.5ml', '0ml', '00100ml', '100 000 ml', "5'g", '100 ml', '100 ml', '100\tml', '100\nml',
  '2x50ml', '2 x 50 ml', '50ml+50ml', '100ml/3.4oz', '100 ml / 3.4 fl. oz.', '100ML EDP', 'EDP100ML', '100мл', '100 مل', '100ml100ml',
  '12 g', '12g gold', 'g', 'ml', 'oz', 'fl oz', 'fl. oz', 'cl', '9pm', '9 pm', '24 Faubourg', '212 VIP', '1 Million', '1.000.000', '1,000,000',
  '4711', '27 87', '540', '01', '007', '1881', '1957', '31 Rue Cambon', 'Baccarat Rouge 540 70ml', '5 oz gold', '10 cl 5 g 3 oz 2 ml 1 fl oz',
  '½', '²', '³', '¼', '①', '⑩', 'Ⅳ', 'ⅷ', '²⁰²⁴', 'Gaultier² (2005)', 'x²', '1²ml', '٣', '１２３', '१२३', '๑๒๓', '5ml５ml',
  'EDP', 'edp', 'E.D.P.', 'E D P', 'EdP', 'EDT', 'edt', 'EDC', 'edc', 'Eau de Parfum', 'EAU DE PARFUM', 'eau de parfum', 'Eau De Toilette',
  'Eau de Cologne', 'Extrait de Parfum', 'Extrait', 'Parfum', 'Parfum Intense', 'Eau Fraîche', 'Eau Fraiche', 'Elixir', 'Élixir', 'Absolu',
  'Concentrée', 'Concentré', 'Intense', 'Hair Mist', 'Brume Cheveux', 'Body Lotion', 'Perfume Oil', 'Deodorant', 'After Shave', 'Aftershave',
  'Limited Edition', "Collector's Edition", 'Tester', 'Refill', 'Recharge', 'Nachfüllung', 'Nachfuellung', 'Gift Set', 'Coffret',
  'Geschenkset', 'Reiseset', 'Shower Gel', 'Deo Stick', 'Soap', 'Cream', 'Balm',
  '(2011)', '2011', 'Valentina (2011)', 'Valentina 2011', 'Valentina (1899)', 'Valentina (2100)', 'Valentina (201)', 'Valentina (20111)',
  '1999', '2024 Edition', 'Edition 2024', 'Armani Code (2021) Eau de Parfum', 'Sauvage 2015', 'Sauvage (2015', '2015 Sauvage', '2000 2001',
  'one', 'One', 'ONE', 'two', 'three', 'four', 'five', 'six', 'seven', 'eight', 'nine', 'ten', 'eleven', 'One Two Three', 'ones', 'tone',
  'constructo', 'constructors', 'prototype', 'tostring', 'valueof', 'hasownproperty', '__proto__', 'toString', 'length', 'null', 'undefined',
  'ΟΔΥΣΣΕΥΣ', 'Οδυσσέας', 'ΑΣ', 'ς', 'Σ', 'Москва', 'Красная Москва', 'КРАСНАЯ МОСКВА', 'ё', 'Й', 'عود', 'عود ملكي', 'العربية للعود',
  'אהבה', '香水', '香奈儿五号', 'シャネル', 'ｼｬﾈﾙ', 'ガブリエル', '샤넬', '샤넬 No.5', 'น้ำหอม', 'इत्र', 'Chanel 香奈儿 N°5', 'Dior ディオール Sauvage',
  '😀', '😀😀', 'a😀b', 'Aventus 😀', '👨‍👩‍👧‍👦', '🇫🇷', '🏴󠁧󠁢󠁥󠁮󠁧󠁿', 'é', 'É', 'à́̂', '́', '́a', 'ȫ',
  'ñ', 'Ñ', 'ö', 'Ö', 'ø', 'Ø', 'æ', 'Æ', 'œ', 'Œ', 'đ', 'Đ', 'ł', 'Ł', 'þ', 'ð', 'ñ', 'Ñ', 'ç', 'Ç', 'ą', 'ę', 'ő', 'ű', 'ș', 'ț',
  'Hermès', 'HERMÈS', 'Lancôme', 'Chloé', 'Estée Lauder', 'Frédéric Malle', 'Comme des Garçons', 'Orphéon', 'Égoïste', 'Trésor', 'Ô',
  'Ô de Lancôme', 'Sì', 'Khän', 'Koublaï Khän', 'Nachfüllung', 'Straße', 'STRASSE', 'Müller', 'MÜLLER', 'Zoë', 'Señor', 'Ångström',
  'Ａｖｅｎｔｕｓ', 'ＡＢＣ ＆ ﬁ', '𝐀𝐯𝐞𝐧𝐭𝐮𝐬', '𝒞𝓇𝑒𝑒𝒹', 'ⓐⓑⓒ', '㏄', '㎖', '100㎖', '㍑', '℮', 'ℓ', '100ℓ', 'ǈ', 'ǅ', 'ŉ', 'ẚ', 'ẞ',
  '.', ',', '-', '_', '--', '__', '...', '!', '?', '/', '\\', '|', '(', ')', '()', '[]', '{}', '<>', '"', '“”', '«»', '#', '%', '*', '+', '=',
  '~', '^', '$', '€', '£', '@', ':', ';', 'a.b', 'a,b', 'a-b', 'a_b', 'a/b', 'a\\b', 'a|b', 'a+b', 'a=b', 'a.b.c', 'A.B.C.', 'D.S. & Durga',
  'DS&Durga', 'a  b', ' a b ', 'a\tb', 'a\nb', 'a b', 'a b', 'a​b', 'a﻿b', 'a­b', 'a⁠b', '-a-', '_a_', '(a)',
  'Maison Tahité – Officine Creative Profumi', 'Maison Tahité — Officine', 'Maison Tahité - Officine', 'Jean-Paul Gaultier',
  'Al-Jazeera', 'Al‑Jazeera', 'Al–Jazeera', 'Al_Jazeera', 'I_Ristretto', 'CK One', 'CK ONE', 'ck one', 'cK oNe', 'Kelvin K', 'K',
  'the', 'The', 'de la', 'of the', 'pour homme', 'Pour Femme', 'for men', 'For Her', 'by', 'a', 'an', 'et', 'en', 'du', 'des', 'les', 'l', 'd',
  'Not a Perfume', 'The One', 'The Only One', 'Him', 'Her', 'Man', 'Woman', 'Men', 'Women', 'New York', 'London', 'Paris', 'Parfums',
  'x'.repeat(1), 'x'.repeat(47), 'x'.repeat(48), 'x'.repeat(49), 'x'.repeat(200), 'ab '.repeat(400), 'é'.repeat(300), '😀'.repeat(100),
  'Aventus '.repeat(1500), '100ml '.repeat(500), 'N°5 '.repeat(300), `${'a'.repeat(5000)} ${'b'.repeat(5000)}`, '1'.repeat(400),
  `${'9'.repeat(30)}ml`, `${'9'.repeat(30)}.${'9'.repeat(30)} fl oz`, '&'.repeat(200), "'".repeat(200),
];

/** Letters and marks a made-up text is built from: what the normaliser's rules look at, and what they must leave alone. */
const ALPHABET = [
  ...'abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789', ...'        ', '\t', '\n', ' ', ' ', ' ',
  ...'nNoOmMlLgGzZfFcC', ...'°º.,&\'’`´-_/()', ...'0123456789', ...'éÉèàâäçñöüßøœæıİ', '́', '̈', 'ﬁ', '²', '½', '１', 'ｍ', 'ｌ',
  'я', 'ж', 'ع', '香', '😀', '™', '®', '№', 'ml', ' ml', 'oz', ' fl oz', 'fl.', 'cl', ' g', 'no.', 'n°', 'N º ', 'edp', ' eau de parfum',
];

/** A made-up text of up to `length` pieces of the alphabet. */
function madeUp(r, length = 24) {
  let text = '';
  for (let i = r.below(length) + 1; i > 0; i--) text += r.pick(ALPHABET);
  return text;
}

/** A word with one slip of the hand: two letters swapped, one dropped, doubled or replaced. */
function slip(r, word) {
  if (word.length < 2) return `${word}x`;
  const at = r.below(word.length - 1);
  switch (r.below(4)) {
    case 0: return word.slice(0, at) + word[at + 1] + word[at] + word.slice(at + 2);
    case 1: return word.slice(0, at) + word.slice(at + 1);
    case 2: return word.slice(0, at) + word[at] + word.slice(at);
    default: return `${word.slice(0, at)}${r.pick([...'aeioux'])}${word.slice(at + 1)}`;
  }
}

/** Some text with a slip in one of its words. */
function withSlip(r, text) {
  const words = text.split(' ');
  const at = r.below(words.length);
  words[at] = slip(r, words[at]);
  return words.join(' ');
}

/** A catalog of made-up perfumes: houses and names of the word lists, as a source lists them. */
function perfumes(r, count) {
  const rows = [];
  for (let i = 0; i < count; i++) {
    const words = [];
    for (let n = 1 + r.below(3); n > 0; n--) words.push(r.pick(WORDS.names));
    let name = words.join(' ');
    if (r.chance(1, 12)) name += ` (${1950 + r.below(77)})`;
    if (r.chance(1, 25)) name += ` ${r.pick(['pour Homme', 'pour Femme', 'for Men', 'for Women', 'Man', 'Woman'])}`;
    rows.push({
      brand: r.pick(WORDS.houses),
      name,
      variant: r.chance(1, 2) ? r.pick(WORDS.variants) : null,
      votes: r.chance(1, 6) ? null : r.chance(1, 8) ? 0 : r.below(r.pick([10, 100, 1000, 10000, 100000])),
    });
  }
  return rows;
}

const plain = name => name.replace(/\s*\((?:18|19|20)\d{2}\)\s*$/, '');
const short = variant => variant.replace(/eau de parfum/gi, 'edp').replace(/eau de toilette/gi, 'edt').replace(/eau de cologne/gi, 'edc');

/** A perfume as labels and shops write it (the forms of tools/measure-matcher.cjs, and what a camera makes of them). */
function labels(r, row) {
  const name = plain(row.name);
  const variant = row.variant ?? '';
  const full = [row.brand, name, variant].filter(Boolean).join(' ');
  const texts = [full, `${name} ${variant}`.trim(), `${row.brand} ${name}`, name, row.brand];
  for (const start of [`${row.brand} ${name}`, name]) texts.push(`${start} 100 ml ${variant ? short(variant) : r.pick(['edp', 'edt'])}`);
  texts.push(full.toUpperCase(), full.toLowerCase(), withSlip(r, full), withSlip(r, name));
  texts.push(`${full} ${r.pick(WORDS.packaging)} ${r.pick(WORDS.packaging)}`);
  texts.push(`${r.pick(WORDS.packaging)} ${name} ${r.pick(WORDS.packaging)}`);
  texts.push(full.replace(/ /, ''), name.split(' ').reverse().join(' '), `${name} ${row.brand}`, row.name);
  texts.push(`${row.brand.split(/[ &.-]+/).map(word => word[0] ?? '').join('').toUpperCase()} ${name}`);
  texts.push(`${r.pick(WORDS.houses)} ${name}`, `${row.brand} ${r.pick(WORDS.names)}`);
  // Typed so far
  const typed = full.toLowerCase();
  texts.push(typed.slice(0, 1 + r.below(typed.length)), name.toLowerCase().slice(0, 2 + r.below(4)));
  return texts;
}

/** `count` of a list, spread evenly over it by the seed. */
function some(r, list, count) {
  if (list.length <= count) return [...list];
  const taken = new Set();
  while (taken.size < count) taken.add(r.below(list.length));
  return [...taken].sort((a, b) => a - b).map(i => list[i]);
}

const unique = list => [...new Set(list)];

/** Texts of every kind, each once: the Jest tests' own first, then the odd ones, labels and made-up ones. */
function texts(seed, { labelled = 60, made = 600 } = {}) {
  const r = rng(seed);
  const rows = [...JEST_ROWS, ...CASES, ...perfumes(r, labelled)];
  const all = [...JEST_TEXTS, ...ODD_TEXTS];
  for (const row of rows) all.push(...labels(r, row));
  for (const house of WORDS.houses) all.push(house);
  for (const word of [...WORDS.names, ...WORDS.variants, ...WORDS.packaging]) all.push(word);
  for (let i = 0; i < made; i++) all.push(madeUp(r));
  return unique(all);
}

module.exports = { ORACLE, ROOT, load, pack, write, rng, bits, WORDS, CASES, JEST_ROWS, JEST_TEXTS, ODD_TEXTS, madeUp, slip, withSlip, perfumes, labels, some, unique, texts, plain };
