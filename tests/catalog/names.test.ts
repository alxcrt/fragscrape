import { counterpart, formOf, sameBrand } from '../../src/catalog/names';

const one = (name: string, year: number | null = null, variant: string | null = null) => ({ name, variant, year, gender: null });

describe('which entry of a house is the same perfume', () => {
  it('is the one with the same name, whatever the sources write beside it', () => {
    const others = [one('Sauvage', 2015, 'Eau de Toilette'), one('Sauvage', 2018, 'Eau de Parfum'), one('Sauvage Elixir', 2021)];
    expect(counterpart(one('Sauvage Eau de Parfum', 2018), others)).toEqual({ match: others[1], unsure: false });
    expect(counterpart(one('Sauvage Elixir (2021)'), others)).toEqual({ match: others[2], unsure: false });
  });

  it('is none of them for another version or release: that is a perfume they lack', () => {
    expect(counterpart(one('Concentra Eau de Parfum', 2018), [one('Concentra', 2015, 'Eau de Toilette')])).toEqual({ match: null, unsure: false });
    expect(counterpart(one('Something Else', 2020), [one('Sauvage', 2015)])).toEqual({ match: null, unsure: false });
    // "Man" and "Woman" are two perfumes
    expect(counterpart(one('Reflection Woman', 2007), [one('Reflection Man', 2006)])).toEqual({ match: null, unsure: false });
    expect(counterpart({ ...one('Reflection Woman', 2007), gender: 'female' }, [{ ...one('Reflection Man', 2007), gender: 'male' }])).toEqual({ match: null, unsure: false });
  });

  it('is the one named with or without the wearer, when year and wearer are the same on both sides', () => {
    const man = { ...one('Reflection 45 Man', 2020), gender: 'male' };
    expect(counterpart({ ...one('Reflection 45', 2020), gender: 'male' }, [man])).toEqual({ match: man, unsure: false });
    // Not known on one side: not paired
    expect(counterpart(one('Reflection 45', 2020), [man]).match).toBeNull();
  });

  it('is left open for a namesake that differs in nothing but the year: the sources\' years disagree', () => {
    // One Eau de Parfum, dated 1996 by one source and 2012 by the other
    expect(counterpart(one('Philosykos Eau de Parfum', 1996), [one('Philosykos', 1996, 'Eau de Toilette'), one('Philosykos', 2012, 'Eau de Parfum')])).toEqual({ match: null, unsure: true });
    expect(counterpart(one('Relance', 2021), [one('Relance', 1975)])).toEqual({ match: null, unsure: true });
    expect(counterpart(one('Dylan Turquoise', 2020), [one('Dylan Turquoise', null, 'Eau de Toilette')])).toEqual({ match: null, unsure: true });
  });

  it('is left open when two namesakes fit equally well', () => {
    const twins = [one('Twin Note', 2015, 'Eau de Parfum'), one('Twin Note', 2015, 'Eau de Toilette')];
    expect(counterpart(one('Twin Note', 2015), twins)).toEqual({ match: null, unsure: true });
  });

  describe('a name one letter apart', () => {
    it('is the same perfume when both sources give the same year', () => {
      // As the two sources write them
      for (const [a, b, year] of [['Vanextasy', 'Vanexstasy', 2020], ['Azzure Oud', 'Azzure Aoud', 2024], ['Roses Elixir', 'Rose Elixir', 2010], ['Fiori d\'Ambra', 'Fiore d\'Ambra', 2004]] as const) {
        const other = one(b, year);
        expect(counterpart(one(a, year), [other])).toEqual({ match: other, unsure: false });
      }
    });

    it('is another perfume without that: a year unknown or different', () => {
      expect(counterpart(one('Vanextasy', 2020), [one('Vanexstasy', 2021)]).match).toBeNull();
      expect(counterpart(one('Vanextasy', 2020), [one('Vanexstasy')]).match).toBeNull();
      expect(counterpart(one('Vanextasy'), [one('Vanexstasy', 2020)]).match).toBeNull();
    });

    it('is another perfume when the name is short or a number differs', () => {
      // Guerlain's Liu (1929) and Lui (2017) share their letters; Armaf's iDivo and iDiva are a pair
      expect(counterpart(one('Lui', 2017), [one('Liu', 2017)]).match).toBeNull();
      expect(counterpart(one('iDiva', 2019), [one('iDivo', 2019)]).match).toBeNull();
      expect(counterpart(one('Hersh No 2', 2025), [one('Hersh No 1', 2025)]).match).toBeNull();
      expect(counterpart(one('The Only One 2', 2019), [one('The Only One', 2019)]).match).toBeNull();
    });

    it('is not weighed at all when a namesake is there, and is left open between two look-alikes', () => {
      expect(counterpart(one('Vanextasy', 2020, 'Extrait'), [one('Vanextasy', 2020, 'Eau de Parfum'), one('Vanexstasy', 2020)])).toEqual({ match: null, unsure: false });
      expect(counterpart(one('Vanextasy', 2020), [one('Vanexstasy', 2020), one('Vanextazy', 2020)])).toEqual({ match: null, unsure: true });
    });
  });
});

describe('the same house', () => {
  it('is one written longer or shorter, or with its letters spaced differently', () => {
    expect(sameBrand('Maison Tahité – Officine Creative Profumi', 'Maison Tahité')).toBe(true);
    expect(sameBrand('D.S. & Durga', 'DS&Durga')).toBe(true);
    expect(sameBrand('Le Labo', 'Lab')).toBe(false);
    expect(sameBrand('Dior', 'Diptyque')).toBe(false);
  });
});

describe('another form of a perfume', () => {
  it('is its name followed by nothing but the form', () => {
    expect(formOf('Baccarat Rouge 540 Scented Hair Mist', 'Baccarat Rouge 540')).toBe(true);
    expect(formOf('Philosykos Solid Perfume', 'Philosykos')).toBe(true);
    expect(formOf('Debaser Pocket Perfume', 'Debaser')).toBe(true);
    expect(formOf('Aventus Oil', 'Aventus')).toBe(true);
    expect(formOf('Not a Perfume Hair & Body Mist', 'Not a Perfume')).toBe(true);
  });

  it('is not a version, a flanker or another perfume', () => {
    expect(formOf('Sauvage Parfum', 'Sauvage')).toBe(false);
    expect(formOf('Sauvage Elixir', 'Sauvage')).toBe(false);
    expect(formOf('Aventus Cologne', 'Aventus')).toBe(false);
    expect(formOf('Philosykos Limited Edition', 'Philosykos')).toBe(false);
    expect(formOf('Oil Fiction', 'Oil')).toBe(false);
    expect(formOf('Aventus', 'Aventus')).toBe(false);
    expect(formOf('Body Kouros', 'Kouros')).toBe(false);
  });
});
