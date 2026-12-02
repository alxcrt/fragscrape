import { normalizeText, tokenize, identityTokens, searchPhrase } from '../../src/catalog/normalize';
import { scoreCandidate, editDistance, rank } from '../../src/catalog/matcher';

const aventus = { brand: 'Creed', name: 'Aventus', votes: 8900 };
const aventusCologne = { brand: 'Creed', name: 'Aventus Cologne', votes: 1609 };
const br540Edp = { brand: 'Maison Francis Kurkdjian', name: 'Baccarat Rouge 540', variant: 'Eau de Parfum', votes: 5442 };
const br540Extrait = { brand: 'Maison Francis Kurkdjian', name: 'Baccarat Rouge 540', variant: 'Extrait de Parfum', votes: 3408 };
const baccante = { brand: 'Alkemia', name: 'Baccante', votes: 23 };

describe('normalize', () => {
  it('strips accents, punctuation and sizes', () => {
    expect(normalizeText('Le Mâle Élixir 125ml')).toBe('le male elixir');
    expect(normalizeText("L'Homme 3.4 fl oz")).toBe('lhomme');
  });

  it('treats N°5 and No 5 alike', () => {
    expect(normalizeText('Chanel N°5')).toBe(normalizeText('chanel no 5'));
    expect(normalizeText('No.5')).toBe('no 5');
  });

  it('expands concentration abbreviations', () => {
    expect(tokenize('Sauvage EDT')).toEqual(['sauvage', 'eau', 'de', 'toilette']);
  });

  it('builds live search phrases from the words as written', () => {
    expect(searchPhrase('CK One')).toBe('ck one');
    expect(searchPhrase('Not a Perfume')).toBe('not a perfume');
    expect(searchPhrase('CREED AVENTUS eau de parfum 100ml vaporisateur spray')).toBe('creed aventus');
    expect(searchPhrase('Sauvage EDT')).toBe('sauvage');
  });

  it('maps number words to digits', () => {
    expect(tokenize('One Million')).toEqual(['1', 'million']);
  });

  it('keeps weak name words for live lookups', () => {
    expect(identityTokens('Mon Paris')).toEqual(['mon', 'paris']);
    expect(identityTokens('Not a Perfume')).toEqual(['not', 'perfume']);
  });

  it('keeps only identity words for live lookups', () => {
    expect(identityTokens('CREED AVENTUS eau de parfum 100ml vaporisateur spray')).toEqual(['creed', 'aventus']);
  });
});

describe('editDistance', () => {
  it('counts transpositions as one edit', () => {
    expect(editDistance('aventus', 'avnetus')).toBe(1);
    expect(editDistance('sauvage', 'suavage')).toBe(1);
  });
});

describe('scoreCandidate', () => {
  it('ranks prefix suggestions with popularity', () => {
    const q = 'bacc';
    expect(scoreCandidate(q, br540Edp, 'autocomplete')).toBeGreaterThan(scoreCandidate(q, baccante, 'autocomplete'));
  });

  it('matches partial last words while typing', () => {
    expect(scoreCandidate('creed av', aventus, 'autocomplete')).toBeGreaterThan(0.8);
  });

  it('matches noisy label text with a typo', () => {
    const text = 'CREED AVNETUS eau de parfum 100ml vaporisateur spray';
    expect(scoreCandidate(text, aventus, 'match')).toBeGreaterThan(0.8);
    expect(scoreCandidate(text, aventus, 'match')).toBeGreaterThan(scoreCandidate(text, aventusCologne, 'match'));
  });

  it('picks the right variant from label text', () => {
    const text = 'MAISON FRANCIS KURKDJIAN PARIS BACCARAT ROUGE 540 EXTRAIT DE PARFUM 70ml';
    expect(scoreCandidate(text, br540Extrait, 'match')).toBeGreaterThan(scoreCandidate(text, br540Edp, 'match'));
  });

  it('handles words merged by OCR', () => {
    expect(scoreCandidate('maison francis kurkdjian baccaratrouge 540', br540Edp, 'match')).toBeGreaterThan(0.75);
  });

  it('prefers names containing weak words when they were typed', () => {
    const monParis = { brand: 'Yves Saint Laurent', name: 'Mon Paris', votes: 2000 };
    const monGuerlain = { brand: 'Guerlain', name: 'Mon Guerlain', votes: 3000 };
    expect(scoreCandidate('mon paris', monParis, 'autocomplete')).toBeGreaterThan(scoreCandidate('mon paris', monGuerlain, 'autocomplete'));
    expect(scoreCandidate('one million paco', { brand: 'Rabanne', name: '1 Million', votes: 5000 }, 'match')).toBeGreaterThan(0.55);
  });

  it('keeps the score nonnegative when a label has many unexplained words', () => {
    expect(scoreCandidate('CREED AVENTUS amber cedar rose musk jasmine citrus vanilla leather tobacco oud', aventus, 'match')).toBeGreaterThanOrEqual(0);
  });

  it('gives unrelated text a low score', () => {
    expect(scoreCandidate('asdkjh qwerty', aventus, 'match')).toBeLessThan(0.3);
  });
});

describe('labels without a readable house', () => {
  const loren = { brand: 'Al Ambra', name: 'Loren', votes: 48 };
  const oudRoses = { brand: 'Ahmed Al Maghribi', name: 'Oud & Roses', variant: 'Eau de Parfum', votes: 69 };
  const rosesOud = { brand: 'Roses are Roses', name: 'Roses & Oud' };
  const match = (text: string, c: Parameters<typeof scoreCandidate>[1]) => scoreCandidate(text, c, 'match');

  it('matches on the name alone, below the level of a label read in full', () => {
    expect(match('Loren', loren)).toBeGreaterThan(0.7);
    expect(match('Loren', loren)).toBeLessThan(0.85);
    expect(match('Al Ambra Loren', loren)).toBeGreaterThan(0.95);
  });

  it('does not count the words of a missing house against the perfume', () => {
    // "Oud & Roses" used to lose to "Roses & Oud": three unread house words against one
    expect(match('Oud & Roses', oudRoses)).toBeGreaterThan(match('Oud & Roses', rosesOud));
    expect(match('OUD & ROSES EXTRAIT DE PARFUM 60 ml', oudRoses)).toBeGreaterThan(match('OUD & ROSES EXTRAIT DE PARFUM 60 ml', rosesOud));
  });

  it('prefers the name in the label\'s word order', () => {
    const text = "Bade'e Al Oud Honor & Glory";
    expect(match(text, { brand: 'Lattafa', name: 'Honor & Glory', votes: 1211 }))
      .toBeGreaterThan(match(text, { brand: 'Lattafa', name: 'Oud for Glory', votes: 2782 }));
  });

  it('finds the perfume behind a misread or wrong house', () => {
    expect(match('Al Anbar Loren', loren)).toBeGreaterThan(0.9);
    expect(match('Al Anbar Loren', loren)).toBeGreaterThan(match('Al Anbar Loren', { brand: 'Al-Muhib', name: 'Anbar' }) + 0.2);
    const malachite = { brand: 'Al-Jazeera', name: 'Malachite', votes: 16 };
    expect(match('Al Jazeera Perfumes Loren', loren)).toBeGreaterThan(0.55);
    expect(match('Al Jazeera Perfumes Loren', malachite)).toBeLessThan(0.45);
  });

  it('allows a short house two wrong letters only as it does a single word', () => {
    // "Mortal" is two letters from "Montale", but it is a six-letter word
    expect(match('Mortal Skin', { brand: 'Montale', name: 'Skin' })).toBeLessThan(0.85);
    expect(match('Al Amber Black Forest', { brand: 'Al Ambra', name: 'Black Forest' })).toBeGreaterThan(0.9);
  });

  it('reads initials as the house', () => {
    expect(match('YSL Y', { brand: 'Yves Saint Laurent', name: 'Y', variant: 'Eau de Parfum' })).toBeGreaterThan(0.9);
  });
});

describe('a house alone is no match', () => {
  const match = (text: string, c: Parameters<typeof scoreCandidate>[1]) => scoreCandidate(text, c, 'match');

  it('stays under the match level when no word of the name was read', () => {
    expect(match('Rayhaan Reef', { brand: 'rayhaan', name: 'Rayhaan Elixir', votes: 105 })).toBeLessThan(0.55);
    expect(match('Rayhaan', { brand: 'rayhaan', name: 'Aquatica', votes: 1007 })).toBeLessThan(0.55);
    expect(match('Al Jazeera Perfumes Zzyzx', { brand: 'Al-Jazeera', name: 'Sidra' })).toBeLessThan(0.55);
  });

  it('does not take a name that only resembles the house for the name', () => {
    expect(match('Valentino', { brand: 'Valentino', name: 'Valentina (2011)', votes: 900 })).toBeLessThan(0.55);
    expect(match('Jean Paul Gaultier', { brand: 'Jean Paul Gaultier', name: 'Gaultier² (2005)' })).toBeLessThan(0.55);
    expect(match('Escentric Molecules', { brand: 'Escentric Molecules', name: 'Molecule 01' })).toBeLessThan(0.55);
  });

  it('does not find a house through one shared word', () => {
    // "Dubai" is half of the house "Sense Dubai", and all of the label's own name
    expect(match('Dubai Musk', { brand: 'Al Ambra', name: 'Dubai Musk', votes: 696 }))
      .toBeGreaterThan(match('Dubai Musk', { brand: 'Sense Dubai', name: 'Musk', votes: 10 }));
  });

  it('still matches a perfume named after its house, unless the label names something else', () => {
    const divine = { brand: 'Divine', name: 'Divine', variant: 'Eau de Parfum', votes: 300 };
    expect(match('Divine', divine)).toBeGreaterThan(0.9);
    expect(match('Divine Cherry', { brand: 'Hamidi Oud & Perfumes', name: 'Divine Cherry' })).toBeGreaterThan(match('Divine Cherry', divine));
    expect(match('Reef 33', { brand: 'Reef', name: 'Reef 33', variant: 'Eau de Parfum' })).toBeGreaterThan(0.95);
    expect(match('Bleu de Chanel', { brand: 'Chanel', name: 'Bleu de Chanel', variant: 'Eau de Parfum' })).toBeGreaterThan(0.95);
  });
});

describe('versions of one name', () => {
  const match = (text: string, c: Parameters<typeof scoreCandidate>[1]) => scoreCandidate(text, c, 'match');
  const sauvage = { brand: 'Dior', name: 'Sauvage', variant: 'Eau de Toilette', votes: 9000 };
  const eauSauvage = { brand: 'Dior', name: 'Eau Sauvage', variant: 'Eau de Toilette', votes: 3000 };

  it('does not ask for the year the source adds to a name', () => {
    expect(match('Dior Homme Intense', { brand: 'Dior', name: 'Dior Homme Intense (2011)' })).toBeGreaterThan(0.95);
  });

  it('lets a word explain one word of the label', () => {
    expect(match('Dior Eau Sauvage Eau de Toilette', eauSauvage)).toBeGreaterThan(match('Dior Eau Sauvage Eau de Toilette', sauvage));
    expect(match('Dior Sauvage Eau de Toilette', sauvage)).toBeGreaterThan(match('Dior Sauvage Eau de Toilette', eauSauvage));
  });

  it('takes a concentration word inside a name as part of the name', () => {
    expect(match('Eau Sauvage', eauSauvage)).toBeGreaterThan(match('Eau Sauvage', sauvage));
    expect(match('Sauvage Parfum', { brand: 'Dior', name: 'Sauvage Parfum' }))
      .toBeGreaterThan(match('Sauvage Parfum', { brand: 'Dior', name: 'Sauvage', variant: 'Eau de Parfum', votes: 9000 }));
  });

  it('is not a confident match for an entry of another version', () => {
    // Only the Eau de Toilette is known: the label must still be looked up, not accepted as it
    expect(match('Dior Sauvage Elixir', sauvage)).toBeLessThan(0.9);
    expect(match('Dior Sauvage Eau de Parfum', sauvage)).toBeLessThan(0.9);
    expect(match('Dior Sauvage Eau de Toilette', sauvage)).toBeGreaterThan(0.95);
    // An entry that states no concentration is not a different version of what the label prints
    expect(match('CREED AVENTUS eau de parfum 100ml', { brand: 'Creed', name: 'Aventus', votes: 8900 })).toBeGreaterThan(0.9);
    expect(match('Creed Aventus Absolu', { brand: 'Creed', name: 'Aventus', votes: 8900 })).toBeLessThan(0.9);
  });

  it('keeps a typo in a longer name ahead of the shorter name', () => {
    expect(match('Tom Ford noir exrteme', { brand: 'Tom Ford', name: 'Noir Extreme', variant: 'Eau de Parfum' }))
      .toBeGreaterThan(match('Tom Ford noir exrteme', { brand: 'Tom Ford', name: 'Noir', variant: 'Eau de Parfum' }));
  });
});

describe('suggestions while typing', () => {
  const typed = (text: string, c: Parameters<typeof scoreCandidate>[1]) => scoreCandidate(text, c, 'autocomplete');

  it('puts a perfume with exactly the typed name before more popular ones that only start with it', () => {
    expect(typed('loren', { brand: 'Al Ambra', name: 'Loren', votes: 48 }))
      .toBeGreaterThan(typed('loren', { brand: 'Lorenzo Villoresi', name: 'Teint de Neige', variant: 'Eau de Toilette', votes: 817 }));
  });

  it('orders a house\'s perfumes by popularity, not by how short their names are', () => {
    expect(typed('lorenzo villoresi', { brand: 'Lorenzo Villoresi', name: 'Teint de Neige', variant: 'Eau de Toilette', votes: 817 }))
      .toBeGreaterThan(typed('lorenzo villoresi', { brand: 'Lorenzo Villoresi', name: 'Yerbamate', votes: 401 }));
  });
});

describe('rank', () => {
  const reefs = [33, 21, 29, 19, 31, 11].map((n, i) => ({ brand: 'Reef', name: `Reef ${n}`, votes: 80 - i }));
  const rareReef = { brand: 'Afnan Perfumes', name: 'Rare Reef', votes: 420 };

  it('offers a perfume with the word in its name next to a house of that name', () => {
    const top = rank('Reef', [...reefs, rareReef], 'match', 5);
    expect(top.map((r) => r.row.name)).toContain('Rare Reef');
    expect(top[0].score).toBeLessThan(0.55);
  });

  it('lets one house fill only three places when nothing but its name was read', () => {
    const others = [{ brand: 'Coral', name: 'Blue Reef Lagoon Water' }, { brand: 'Atoll', name: 'Night Reef Garden Mist' }];
    const top = rank('Reef', [...reefs, ...others], 'match', 5);
    expect(top.filter((r) => r.row.brand === 'Reef')).toHaveLength(3);
    expect(top.slice(3).map((r) => r.row.brand).sort()).toEqual(['Atoll', 'Coral']);
  });

  it('sorts by score, then popularity, and cuts at the limit', () => {
    const top = rank('Reef 33', [...reefs, rareReef], 'match', 2);
    expect(top).toHaveLength(2);
    expect(top[0].row.name).toBe('Reef 33');
    // Same score to the last digit: the one more people voted on comes first
    const twins = [{ brand: 'Atelier A', name: 'Zafira', votes: null }, { brand: 'Atelier B', name: 'Zafira', votes: 0 }, { brand: 'Atelier C', name: 'Zafira' }];
    const [a, b, c] = twins.map((t) => scoreCandidate('Zafira', t, 'match'));
    expect([a, b]).toEqual([c, c]);
    const tied = rank('Zafira', [{ ...twins[0] }, { ...twins[1], votes: 0 }, { brand: 'Atelier D', name: 'Zafira', votes: 0 }], 'match', 3);
    expect(tied).toHaveLength(3);
  });

  it('says which entries nothing but the house supports', () => {
    const top = rank('Reef', [...reefs, rareReef], 'match', 5);
    expect(top.find((r) => r.row.name === 'Rare Reef')!.houseOnly).toBe(false);
    expect(top.filter((r) => r.row.brand === 'Reef').every((r) => r.houseOnly)).toBe(true);
  });
});


describe('a label that names a distinct edition', () => {
  const profumo = { brand: 'Giorgio Armani', name: 'Armani Code Profumo', votes: 1087 };
  const code = [
    { brand: 'Giorgio Armani', name: 'Armani Code (2004)', variant: 'Eau de Toilette', votes: 1715 },
    { brand: 'Giorgio Armani', name: 'Armani Code (2021)', variant: 'Eau de Parfum', votes: 651 },
    { brand: 'Giorgio Armani', name: 'Armani Code (2024)', variant: 'Eau de Parfum', votes: 524 },
    profumo,
  ];

  it.each([
    'Armani Code Profumo 110 ml edp',
    'Giorgio Armani Armani Code Profumo 110 ml edp',
    'GIORGIO ARMANI Code Homme Profumo - Eau de Parfum 110 ml',
    'Giorgio Armani Code Profumo',
  ])('ranks the named edition first for %s', text => {
    expect(rank(text, code, 'match', 1)[0].row).toBe(profumo);
  });
});
