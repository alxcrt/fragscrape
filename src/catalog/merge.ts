/**
 * Combining the two sources into one record.
 *
 * Rule of thumb: what both sources agree on comes first, what only one of them says is
 * kept after it, and nothing is invented. The first source stays the identity (name,
 * brand, id); the second one confirms, fills gaps and adds its votes.
 */
import { normalizeText } from './normalize';
import type { Accord, SecondDetail } from './second';

export interface Notes {
  top: string[];
  heart: string[];
  base: string[];
  /** Notes known without a level; only when no source gives a pyramid */
  other?: string[];
}
const LEVELS = ['top', 'heart', 'base'] as const;

/** Words that describe the form of an ingredient, not the ingredient. */
const NOTE_QUALIFIERS = new Set(['absolute', 'essence', 'extract', 'oil', 'accord', 'note', 'notes', 'co2', 'seed', 'seeds']);

/** Same ingredient under slightly different spellings ("Ambrette seed absolute", "Ambrette (Musk Mallow)"). */
export function noteKey(note: string): string {
  return normalizeText(note.replace(/\([^)]*\)/g, ' ').replace(/[®™]/g, '')).split(' ').filter((w) => w && !NOTE_QUALIFIERS.has(w)).join(' ');
}

const hasPyramid = (n: Notes | undefined): n is Notes => !!n && LEVELS.filter((l) => n[l].length > 0).length >= 2;

/**
 * Notes from both sources.
 * - A note both sources list comes first in its level.
 * - When the sources put a note on different levels, the source with a real pyramid
 *   decides; with two pyramids, the first source does.
 * - Notes only one source lists follow, on the level that source gave them.
 * - Notes the second source lists without a pyramid have no level and are never given
 *   one: they confirm the first source's notes (those come first), and when there is no
 *   pyramid at all they are returned as `other`.
 * `firstIsGuess`: the first source had no pyramid and its levels were only estimated.
 */
export function mergeNotes(first: Notes | undefined, second: SecondDetail | null, firstIsGuess = false): Notes | undefined {
  const a = first && LEVELS.some((l) => first[l].length > 0) ? first : undefined;
  const b = second?.notes && LEVELS.some((l) => second.notes![l].length > 0) ? second.notes : undefined;
  const flat = second?.flatNotes ?? [];
  if (!a && !b) return flat.length ? { top: [], heart: [], base: [], other: flat } : undefined;
  if (!b && a && flat.length) {
    const confirmed = new Set(flat.map(noteKey));
    const order = (list: string[]) => [...list.filter((n) => confirmed.has(noteKey(n))), ...list.filter((n) => !confirmed.has(noteKey(n)))];
    return { top: order(a.top), heart: order(a.heart), base: order(a.base) };
  }
  if (!b) return a;
  if (!a) return b;

  const levelOf = (notes: Notes) => {
    const map = new Map<string, { level: typeof LEVELS[number]; name: string }>();
    for (const level of LEVELS) for (const name of notes[level]) if (!map.has(noteKey(name))) map.set(noteKey(name), { level, name });
    return map;
  };
  const inA = levelOf(a), inB = levelOf(b);
  // The second source decides the level only when the first one's levels are a guess
  const bDecides = (firstIsGuess || !hasPyramid(a)) && hasPyramid(b);
  const out: Notes = { top: [], heart: [], base: [] };
  const both: Notes = { top: [], heart: [], base: [] };
  const single: Notes = { top: [], heart: [], base: [] };
  for (const [key, { level, name }] of inA) {
    const other = inB.get(key);
    if (other) both[bDecides ? other.level : level].push(name);
    else single[level].push(name);
  }
  for (const [key, { level, name }] of inB) if (!inA.has(key)) single[level].push(name);
  for (const level of LEVELS) out[level] = [...both[level], ...single[level]];
  return out;
}

const accordKey = (name: string) => normalizeText(name).replace(/y$/, '');

/**
 * Accords from both sources, at most `limit`: those both sources name first (strongest
 * first), then the remaining ones from each source in turn. The second source's weak
 * accords (strength under 25 of 100) are left out unless the first source names them too.
 */
export function mergeAccords(first: string[] | undefined, second: Accord[] | undefined, limit = 8): string[] {
  const a = first ?? [];
  const b = second ?? [];
  if (b.length === 0) return a.slice(0, limit);
  const keysA = new Map(a.map((name) => [accordKey(name), name]));
  const keysB = new Set(b.map((x) => accordKey(x.name)));
  const both = b.filter((x) => keysA.has(accordKey(x.name))).map((x) => keysA.get(accordKey(x.name))!);
  const onlyA = a.filter((name) => !keysB.has(accordKey(name)));
  const onlyB = b.filter((x) => !keysA.has(accordKey(x.name)) && x.strength >= 25).map((x) => x.name);
  const rest: string[] = [];
  for (let i = 0; i < Math.max(onlyA.length, onlyB.length); i++) {
    if (i < onlyA.length) rest.push(onlyA[i]);
    if (i < onlyB.length) rest.push(onlyB[i]);
  }
  return [...both, ...rest].slice(0, limit);
}

/**
 * One rating out of 10 from both sources, weighted by how many people voted on each
 * (the second source rates out of 5). Votes are added up.
 */
export function mergeRating(rating: number | null | undefined, votes: number | null | undefined, second: SecondDetail | null):
{ rating?: number; votes?: number } {
  const r1 = rating && rating > 0 ? rating : null;
  const v1 = votes && votes > 0 ? votes : 0;
  const r2 = second?.rating ? second.rating * 2 : null;
  const v2 = second?.votes ?? 0;
  if (r1 === null && r2 === null) return {};
  if (r2 === null || v2 === 0) return { ...(r1 !== null ? { rating: r1 } : {}), ...(v1 ? { votes: v1 } : {}) };
  if (r1 === null) return { rating: Math.round(r2 * 10) / 10, votes: v2 };
  // A rating without a vote count still counts, as a single vote
  const w1 = v1 || 1;
  return { rating: Math.round(((r1 * w1 + r2 * v2) / (w1 + v2)) * 10) / 10, votes: v1 + v2 };
}

const personKey = (name: string) => normalizeText(name).split(' ').sort().join(' ');

/** Perfumer names from both sources, without repeats. */
export function mergePerfumers(first: string | undefined, second: string[] | undefined): string | undefined {
  const names = (first ?? '').split(/\s*,\s*/).filter(Boolean);
  const seen = new Set(names.map(personKey));
  for (const name of second ?? []) {
    if (!seen.has(personKey(name))) {
      seen.add(personKey(name));
      names.push(name);
    }
  }
  return names.length ? names.join(', ') : undefined;
}
