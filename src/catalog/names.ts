/**
 * Names: when two entries, each from one of the sources, are the same perfume.
 *
 * The sources write names differently (the concentration in the name or beside it, a
 * release year after it, "pour Homme" or "Man"), and houses too ("Kilian", "By Kilian").
 * Everything here is strict on purpose: a wrong pairing would merge two perfumes' data,
 * while a missed one only leaves a perfume with one source.
 */
import { normalizeText } from './normalize';
import { editDistance } from './matcher';

export interface Entry { sid: number; path: string; name: string; year: number | null; gender: string | null }
/** What a perfume is told by: its name (with what the source writes beside it), release year and wearer. */
export interface Named { name: string; variant?: string | null; year: number | null; gender: string | null }

const CONCENTRATIONS: Array<[RegExp, string]> = [
  [/\bextrait de parfum\b|\bextrait\b/, 'extrait'],
  [/\beau de parfum\b|\bedp\b/, 'edp'],
  [/\beau de toilette\b|\bedt\b/, 'edt'],
  [/\beau de cologne\b|\bedc\b|\bcologne\b/, 'edc'],
  [/\bparfum\b|\bperfume\b(?! oil)/, 'parfum'],
];
const GENDER_WORDS = /\b(?:pour homme|pour femme|for men|for women|for him|for her|homme|femme|man|men|woman|women)\b/g;

export interface NameKey { key: string; conc: string; year: number | null }

/**
 * Identity of a perfume name: letters and digits only, without the concentration
 * ("Eau de Parfum") and a trailing release year, which the sources write differently.
 * With `loose`, words for the wearer ("pour Homme", "Man") are set aside too.
 */
export function nameKey(text: string, loose = false): NameKey {
  let s = normalizeText(text);
  let conc = '';
  for (const [re, id] of CONCENTRATIONS) {
    if (re.test(s)) {
      conc = conc || id;
      s = s.replace(new RegExp(re.source, 'g'), ' ');
    }
  }
  if (loose) s = s.replace(GENDER_WORDS, ' ');
  s = s.replace(/\s+/g, ' ').trim();
  let year: number | null = null;
  const m = s.match(/^(.+) ((?:19|20)\d{2})$/);
  if (m) {
    s = m[1];
    year = parseInt(m[2], 10);
  }
  return { key: s.replace(/ /g, ''), conc, year };
}

const brandWords = (brand: string) => normalizeText(brand).split(' ').filter((w) => w && w !== 'and');
export const brandKey = (brand: string) => brandWords(brand).join('');

/**
 * Whether two spellings name the same brand: every word of the shorter one is a word of
 * the longer one ("Kilian" and "By Kilian", "Rabanne" and "Paco Rabanne"). Parts of
 * words do not count: "Lab" is not "Le Labo". The same letters spaced or dotted
 * differently are one spelling ("D.S. & Durga" and "DS&Durga").
 */
export function sameBrand(a: string, b: string): boolean {
  const [short, long] = [brandWords(a), brandWords(b)].sort((x, y) => x.length - y.length);
  return short.length > 0 && (short.every((w) => long.includes(w)) || short.join('') === long.join(''));
}

/**
 * The counterpart of a catalog perfume among a brand's entries, or null.
 *
 * Names must be equal. Among entries with the same name, the one from the same release
 * (year within one) wins, preferring the same concentration, then one that leaves the
 * concentration unstated (from the very same year, if the source lists the wanted
 * concentration under another year). Without a year match, only an entry with the same
 * concentration is accepted (an "Eau de Parfum" is never linked to the original
 * "Eau de Toilette"), and only when the years are unknown or at most five apart: the
 * sources often disagree by a few years on one perfume (1986 and 1990 for one Eau de
 * Parfum), while a relaunch decades later is another perfume. A tie means no link.
 * If nothing has the exact name, wearer words are set aside ("Reflection 45" and
 * "Reflection 45 Man") but then the release year and the gender must agree.
 */
const SAME_NAME_YEAR_SLACK = 5;

export function matchEntry(row: Named, entries: Entry[]): Entry | null {
  const text = `${row.name} ${row.variant ?? ''}`;
  // undefined: no entry has this name. null: some do, but none is this perfume.
  const attempt = (loose: boolean): Entry | null | undefined => {
    const want = nameKey(text, loose);
    if (!want.key) return undefined;
    const year = row.year ?? want.year;
    const same = entries.map((e) => ({ e, k: nameKey(e.name, loose) })).filter(({ k }) => k.key === want.key);
    if (same.length === 0) return undefined;
    const gap = ({ e, k }: { e: Entry; k: NameKey }) => {
      const other = e.year ?? k.year;
      return year && other ? Math.abs(year - other) : null;
    };
    const one = (list: typeof same): Entry | null => {
      if (list.length === 1) return list[0].e;
      const exactYear = list.filter((c) => gap(c) === 0);
      return exactYear.length === 1 ? exactYear[0].e : null;
    };
    const near = same.filter((c) => (gap(c) ?? 9) <= 1);
    if (loose) {
      const gendered = near.filter(({ e }) => !row.gender || !e.gender || e.gender === row.gender);
      const exact = gendered.filter(({ k }) => k.conc === want.conc);
      return one(exact.length ? exact : gendered.filter(({ k }) => k.conc === '' || want.conc === ''));
    }
    if (near.length > 0) {
      const exact = near.filter(({ k }) => k.conc === want.conc);
      if (exact.length > 0) return one(exact);
      // When the source also lists this concentration by name (for another year), an
      // entry that leaves it unstated is the other concentration, unless it is from the
      // very same year: an Eau de Parfum of 2005 is not the unlabelled original of 2004
      const listedByName = want.conc !== '' && same.some(({ k }) => k.conc === want.conc);
      const unstated = near.filter((c) => (c.k.conc === '' || want.conc === '') && (!listedByName || gap(c) === 0));
      if (unstated.length > 0) return one(unstated);
    }
    return one(same.filter((c) => c.k.conc === want.conc && (gap(c) ?? 0) <= SAME_NAME_YEAR_SLACK));
  };
  // Wearer words are set aside only when nothing has the exact name: entries with the
  // exact name that were turned down must not come back through the looser comparison
  const exact = attempt(false);
  return exact !== undefined ? exact : attempt(true) ?? null;
}

/** Names one letter apart count as one name only from this length up ("Liu" and "Lui" are two perfumes). */
const NEAR_NAME_LENGTH = 7;

/**
 * Which of `others`, all of the same house, is the perfume `one`.
 *
 * `match` is chosen by the linking rules above. When none of them carries the name at
 * all, one whose name differs by a single letter is taken for the same perfume if both
 * sources give the same release year: the sources do spell names differently ("Vanextasy"
 * and "Vanexstasy", "Azzure Oud" and "Azzure Aoud"). Never for short names, and never when
 * a digit differs ("Hersh 1" and "Hersh 2").
 *
 * `unsure`: none was chosen although it could be one of them: two namesakes fit it
 * equally well, or a namesake differs from it in nothing but the year (the sources give
 * one perfume years a decade apart, so that is no proof of a relaunch). Then it is not a
 * perfume the others lack, only one that cannot be told apart. A namesake that states
 * another concentration is another version, and does not make it unsure.
 */
export function counterpart<T extends Named>(one: Named, others: T[]): { match: T | null; unsure: boolean } {
  const text = (n: Named) => `${n.name} ${n.variant ?? ''}`.trim();
  const entries: Entry[] = others.map((o, i) => ({ sid: i, path: '', name: text(o), year: o.year, gender: o.gender }));
  // As written, wearer words included: "Reflection Man" and "Reflection Woman" are two perfumes.
  // The linking rules pair names that differ only in such words when year and wearer agree;
  // here the wearer must be known on both sides for that, not merely not known to differ
  const want = nameKey(text(one));
  const keys = others.map((o) => nameKey(text(o)));
  const fits = (among: Entry[]): number | null => {
    const found = matchEntry(one, among);
    if (!found) return null;
    const other = others[found.sid];
    return keys[found.sid].key === want.key || (!!one.gender && one.gender === other.gender) ? found.sid : null;
  };
  const found = fits(entries);
  if (found !== null) return { match: others[found], unsure: false };
  // Nothing to tell it by, or several that each would be it if the others were not there
  if (!want.key || entries.some((entry) => fits([entry]) !== null)) return { match: null, unsure: true };
  // Namesakes, turned down by the rules above: a look-alike name is not weighed against them
  const namesakes = keys.filter((k) => k.key === want.key);
  if (namesakes.length > 0) return { match: null, unsure: namesakes.some((k) => k.conc === want.conc || k.conc === '' || want.conc === '') };
  const digits = (key: string) => key.replace(/\D/g, '');
  const year = one.year ?? want.year;
  const near = others.filter((o, i) => {
    const k = keys[i];
    return year !== null && (o.year ?? k.year) === year
      && Math.min(k.key.length, want.key.length) >= NEAR_NAME_LENGTH
      && digits(k.key) === digits(want.key)
      && (k.conc === want.conc || k.conc === '' || want.conc === '')
      && editDistance(k.key, want.key, 1) === 1;
  });
  return { match: near.length === 1 ? near[0] : null, unsure: near.length > 1 };
}

/** Words for another form of a perfume, as the sources add them to its name. */
const FORMS = new Set([
  'solid', 'hair', 'mist', 'scented', 'body', 'spray', 'oil', 'pocket', 'travel', 'size', 'lotion', 'shower', 'gel', 'cream',
  'creme', 'deodorant', 'deo', 'stick', 'soap', 'candle', 'refill', 'rollerball', 'roll', 'on', 'set', 'coffret', 'aftershave',
  'after', 'shave', 'balm', 'brume', 'cheveux', 'huile', 'savon', 'bougie', 'powder', 'talc',
]);
/** ...and the words that may stand with them ("Pocket Perfume", "Hair & Body Mist"). */
const FORM_FILLERS = new Set(['perfume', 'parfum', 'and', 'de', 'pour', 'le', 'la']);

/**
 * Whether `name` is another form of the perfume called `base`: that name followed by
 * nothing but words like "Hair Mist", "Solid Perfume" or "Oil". The second source lists
 * such products as perfumes of their own; the first lists them under the perfume.
 * A concentration alone ("Sauvage Parfum") is a version, not a form.
 */
export function formOf(name: string, base: string): boolean {
  const words = normalizeText(name).split(' ').filter(Boolean);
  const stem = normalizeText(base).split(' ').filter(Boolean);
  if (stem.length === 0 || words.length <= stem.length || stem.some((w, i) => words[i] !== w)) return false;
  const rest = words.slice(stem.length);
  return rest.every((w) => FORMS.has(w) || FORM_FILLERS.has(w)) && rest.some((w) => FORMS.has(w));
}
