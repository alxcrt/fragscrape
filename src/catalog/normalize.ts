/**
 * Text normalisation and token weighting shared by indexing and matching.
 */

/** Words that carry no identity (packaging, filler). */
const STOPWORDS = new Set([
  'de', 'du', 'des', 'la', 'le', 'les', 'l', 'd', 'the', 'by', 'and', 'of', 'a', 'an', 'pour', 'for', 'et', 'en',
  'spray', 'vaporisateur', 'vaporizer', 'vapo', 'natural', 'naturel', 'ml', 'oz', 'fl', 'tester',
]);

/** Common on labels but also part of real names ("Mon Paris", "Not a Perfume"): low weight, still searched. */
const WEAK_WORDS = new Set([
  'paris', 'london', 'new', 'york', 'perfume', 'perfumes', 'fragrance', 'fragrances', 'parfums', 'homme', 'femme',
  'men', 'women', 'man', 'woman', 'him', 'her',
]);

/** Number words as digits, so "One Million" matches "1 Million". */
const NUMBERS: Record<string, string> = {
  one: '1', two: '2', three: '3', four: '4', five: '5', six: '6', seven: '7', eight: '8', nine: '9', ten: '10',
};

/**
 * Words a product's name carries beside the perfume's own, by what they say. One list for
 * the matcher (which version a label means) and for shop offers (which of them are
 * another product, prices.ownOffers).
 */
const WORDS = {
  /** How strong it is: a label prints it, a catalog entry often leaves it out */
  concentration: ['eau', 'parfum', 'toilette', 'cologne', 'extrait', 'edp', 'edt', 'edc'],
  /** Another perfume of the same line */
  edition: ['elixir', 'absolu', 'concentree', 'concentre', 'intense'],
  /** The scent as something other than perfume */
  form: ['hair', 'mist', 'brume', 'cheveux', 'body', 'lotion', 'oil', 'deodorant', 'aftershave', 'after', 'shave'],
  /** How an edition is marketed */
  marketing: ['limited', 'edition', 'collector'],
  /**
   * What only a shop's page says: more such forms, and the perfume sold other than as its
   * retail bottle (a tester, a refill, a set), in the languages of the shops listed
   */
  shopOnly: [
    'deo', 'shower', 'gel', 'balm', 'soap', 'cream',
    'tester', 'refill', 'recharge', 'recharges', 'nachfullung', 'nachfuellung', 'set', 'sets', 'gift', 'coffret', 'reiseset', 'geschenkset',
  ],
};

/** Concentration/variant words: useful to pick a variant, weak for identity. */
const VARIANT_WORDS = new Set([...WORDS.concentration, ...WORDS.edition, ...WORDS.form, ...WORDS.marketing]);

const ABBREVIATIONS: Record<string, string[]> = {
  edp: ['eau', 'de', 'parfum'],
  edt: ['eau', 'de', 'toilette'],
  edc: ['eau', 'de', 'cologne'],
};

/** Lowercase, strip accents and punctuation; keep letters, digits and single spaces. */
export function normalizeText(input: string): string {
  return input
    // "N°5", "Nº 5", "No.5" all become "no 5"
    .replace(/\bn\s*[°º]\s*/gi, 'no ')
    .replace(/\bno\.\s*(?=\d)/gi, 'no ')
    .normalize('NFKD')
    .replace(/[̀-ͯ]/g, '')
    .toLowerCase()
    .replace(/&/g, ' and ')
    .replace(/['’`´]/g, '')
    // Sizes such as 100ml, 3.4 fl oz, 50 ML are packaging, not identity
    .replace(/\b\d+(?:[.,]\d+)?\s*(?:ml|mls|oz|fl\.?\s*oz|cl|g)\b/g, ' ')
    .replace(/[^a-z0-9]+/g, ' ')
    .trim()
    .replace(/\s+/g, ' ');
}

export function tokenize(input: string): string[] {
  const normalized = normalizeText(input);
  if (!normalized) return [];
  const tokens: string[] = [];
  for (const token of normalized.split(' ')) {
    tokens.push(...(ABBREVIATIONS[token] ?? [NUMBERS[token] ?? token]));
  }
  return tokens;
}

/** Concentration or product-form word ("parfum", "elixir", "mist"). */
export const isVariantWord = (token: string): boolean => VARIANT_WORDS.has(token);

const CONCENTRATION_WORDS = new Set(WORDS.concentration);

/**
 * A variant word that names another product ("elixir", "intense", "hair mist"), unlike a plain
 * concentration, which a label prints and a catalog entry often leaves out.
 */
export const isFlankerWord = (token: string): boolean => VARIANT_WORDS.has(token) && !CONCENTRATION_WORDS.has(token);

const OTHER_PRODUCT_WORDS = new Set([...WORDS.edition, ...WORDS.form, ...WORDS.shopOnly]);
/**
 * A word that, in a shop's page address, says the offer is not a bottle of the perfume it
 * is filed under: another edition, another form, a tester, a refill, a set. How an
 * edition is marketed ("limited edition") says no such thing.
 */
export const isOtherProductWord = (token: string): boolean => OTHER_PRODUCT_WORDS.has(token);

export function tokenWeight(token: string): number {
  if (STOPWORDS.has(token)) return 0;
  if (VARIANT_WORDS.has(token) || WEAK_WORDS.has(token)) return 0.3;
  return 1;
}

/** Tokens worth sending to a live search: identity words plus weak name words, no packaging or concentration. */
export function identityTokens(input: string): string[] {
  return tokenize(input).filter((t) => tokenWeight(t) === 1 || WEAK_WORDS.has(t));
}

const PACKAGING = new Set(['spray', 'vaporisateur', 'vaporizer', 'vapo', 'natural', 'naturel', 'ml', 'oz', 'fl', 'tester', 'edp', 'edt', 'edc']);

/**
 * Phrase for a live search: the words as written (no digit mapping, small words
 * kept, so "Not a Perfume" and "CK One" search well), minus sizes, packaging and
 * concentration phrases that make exact-phrase search fail.
 */
export function searchPhrase(input: string): string {
  return normalizeText(input)
    .replace(/\b(?:eau de (?:parfum|toilette|cologne)|extrait de parfum|eau fraiche|parfum intense)\b/g, ' ')
    .split(' ')
    .filter((w) => w && !PACKAGING.has(w))
    .join(' ');
}

/** Words in a photo's file name that say nothing about which perfume it is. */
const PHOTO_FILLER = new Set('eau de parfum parfums perfume perfumes toilette cologne extrait edp edt edc the of and pour la le les du des l d by for a'.split(' '));

const photoWords = (text: string | null | undefined): string[] => (text ?? '')
  .normalize('NFD').replace(/[\u0300-\u036f]/g, '').toLowerCase().replace(/ß/g, 'ss').replace(/&/g, ' and ')
  .replace(/[^a-z0-9]+/g, ' ').trim().split(' ').filter(Boolean);

/**
 * Whether a photo of the first source belongs to a perfume, judged by its file name.
 *
 * The source names every photo after its perfume ("perfumes/66/66dd48_aventus-creed_1200.jpg").
 * Since 28 November 2026 its perfume pages sometimes show another perfume's photo as their
 * main image (a different one on every request), so a photo address is not taken on trust:
 * - 'yes': the file name has a word of the perfume's name and a word of its house;
 * - 'partly': one of the two (houses are renamed, names misspelt), or a file name that
 *   cannot be read;
 * - 'no': nothing in common. That photo shows another perfume.
 * Checked on the catalog: of 3,972 addresses stored before the decoys began, 3,969 are
 * 'yes' and 3 'partly'; all 26 decoys that had been stored are 'no'.
 */
export function photoBelongs(
  image: string | null | undefined,
  perfume: { path?: string | null; name: string; brand: string },
): 'yes' | 'partly' | 'no' {
  const file = (image ?? '').match(/perfumes\/[0-9a-f]{2}\/[0-9a-f]{6}[-_](.+?)(?:_\d+)?\.(?:jpe?g|png|webp)$/i);
  const slug = file ? photoWords(file[1]) : [];
  if (slug.length === 0) return 'partly';
  // Long file names are cut off, so the last word may be the start of one
  const last = slug[slug.length - 1];
  const has = (word: string) => slug.includes(word)
    || (word.length >= 4 && slug.some((s) => s.length >= 4 && (s.startsWith(word) || word.startsWith(s))))
    || (last.length >= 2 && word.startsWith(last));
  // The path is the source's own spelling of house and name ("Creed/aventus")
  const [pathBrand, pathName] = (perfume.path ?? '/').split('/');
  const telling = (words: string[]) => {
    const kept = words.filter((w) => !PHOTO_FILLER.has(w));
    return kept.length ? kept : words;
  };
  const name = telling([...photoWords(perfume.name), ...photoWords(pathName)]).some(has);
  const house = telling([...photoWords(perfume.brand), ...photoWords(pathBrand)]).some(has);
  return name && house ? 'yes' : name || house ? 'partly' : 'no';
}
