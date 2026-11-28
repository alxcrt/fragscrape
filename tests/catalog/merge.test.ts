import { mergeAccords, mergeNotes, mergePerfumers, mergeRating, noteKey } from '../../src/catalog/merge';
import type { SecondDetail } from '../../src/catalog/second';

const detail = (d: Partial<SecondDetail>): SecondDetail => ({ accords: [], perfumers: [], ...d });

describe('noteKey', () => {
  it('treats spelling variants of an ingredient as one', () => {
    expect(noteKey('Ambrette seed absolute')).toBe(noteKey('Ambrette (Musk Mallow)'));
    expect(noteKey('Helvetolide®')).toBe('helvetolide');
    expect(noteKey('Jasmine')).not.toBe(noteKey('Jasmine Sambac'));
  });
});

describe('mergeNotes', () => {
  const first = { top: ['Bergamot', 'Pear'], heart: ['Jasmine'], base: ['Musk', 'Moss'] };
  it('returns the only source that has notes', () => {
    expect(mergeNotes(first, null)).toEqual(first);
    expect(mergeNotes(undefined, detail({ notes: first }))).toEqual(first);
    expect(mergeNotes(undefined, null)).toBeUndefined();
  });
  it('puts notes both sources list first and keeps the rest', () => {
    const merged = mergeNotes(first, detail({ notes: { top: ['Pear', 'Citruses'], heart: ['Jasmine'], base: ['Cedar', 'Musk'] } }));
    expect(merged).toEqual({ top: ['Pear', 'Bergamot', 'Citruses'], heart: ['Jasmine'], base: ['Musk', 'Moss', 'Cedar'] });
  });
  it('keeps the first source level when both have a pyramid', () => {
    const merged = mergeNotes(first, detail({ notes: { top: ['Musk'], heart: ['Rose'], base: ['Pear'] } }));
    expect(merged!.top).toContain('Pear');
    expect(merged!.base).toContain('Musk');
  });
  it('takes the second source levels when the first ones are estimated', () => {
    const merged = mergeNotes(first, detail({ notes: { top: ['Musk'], heart: ['Rose'], base: ['Pear'] } }), true);
    expect(merged).toEqual({ top: ['Musk', 'Bergamot'], heart: ['Jasmine', 'Rose'], base: ['Pear', 'Moss'] });
  });
});

describe('mergeNotes with notes the second source lists without a pyramid', () => {
  it('returns them as "other" only when no pyramid is known, and never gives them a level', () => {
    expect(mergeNotes(undefined, detail({ flatNotes: ['Vetiver', 'Cedar'] }))).toEqual({ top: [], heart: [], base: [], other: ['Vetiver', 'Cedar'] });
  });
  it('uses them to put confirmed notes first', () => {
    const first = { top: ['Bergamot', 'Pear'], heart: ['Jasmine'], base: ['Musk', 'Moss'] };
    expect(mergeNotes(first, detail({ flatNotes: ['Moss', 'Pear', 'Vetiver'] }))).toEqual({ top: ['Pear', 'Bergamot'], heart: ['Jasmine'], base: ['Moss', 'Musk'] });
  });
});

describe('mergeAccords', () => {
  it('lists agreed accords first, then each source in turn, without weak ones', () => {
    const second = [{ name: 'Musky', strength: 100 }, { name: 'Amber', strength: 74 }, { name: 'Woody', strength: 51 }, { name: 'Fruity', strength: 24 }, { name: 'Powdery', strength: 21 }];
    expect(mergeAccords(['Synthetic', 'Fresh', 'Woody', 'Spicy', 'Fruity'], second)).toEqual(['Woody', 'Fruity', 'Synthetic', 'Musky', 'Fresh', 'Amber', 'Spicy']);
  });
  it('matches "Musk" with "Musky" and respects the limit', () => {
    expect(mergeAccords(['Musk', 'Sweet'], [{ name: 'Musky', strength: 90 }], 1)).toEqual(['Musk']);
    expect(mergeAccords(['Sweet'], undefined)).toEqual(['Sweet']);
    expect(mergeAccords(undefined, undefined)).toEqual([]);
  });
});

describe('mergeRating', () => {
  it('weights both ratings by their votes on a 10-point scale', () => {
    expect(mergeRating(7.5, 1266, detail({ rating: 4.01, votes: 9925 }))).toEqual({ rating: 8, votes: 11191 });
    expect(mergeRating(8, 100, detail({ rating: 4, votes: 100 }))).toEqual({ rating: 8, votes: 200 });
  });
  it('uses whichever source has a rating', () => {
    expect(mergeRating(7.5, 1266, null)).toEqual({ rating: 7.5, votes: 1266 });
    expect(mergeRating(null, null, detail({ rating: 4.2, votes: 50 }))).toEqual({ rating: 8.4, votes: 50 });
    expect(mergeRating(null, null, detail({}))).toEqual({});
  });
});

describe('mergePerfumers', () => {
  it('joins names without repeats', () => {
    expect(mergePerfumers('Nathalie Lorson', ['Nathalie Lorson', 'Jane Doe'])).toBe('Nathalie Lorson, Jane Doe');
    expect(mergePerfumers(undefined, ['Jane Doe'])).toBe('Jane Doe');
    expect(mergePerfumers(undefined, [])).toBeUndefined();
  });
});
