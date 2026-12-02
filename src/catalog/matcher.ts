import { tokenize, tokenWeight, isVariantWord, isFlankerWord } from './normalize';

export type MatchMode = 'autocomplete' | 'match';

export interface Candidate {
  brand: string;
  name: string;
  variant?: string | null;
  votes?: number | null;
}

/** Damerau-Levenshtein (optimal string alignment) distance, bounded for speed. */
export function editDistance(a: string, b: string, max = 3): number {
  if (Math.abs(a.length - b.length) > max) return max + 1;
  const prev2: number[] = new Array(b.length + 1).fill(0);
  let prev: number[] = Array.from({ length: b.length + 1 }, (_, j) => j);
  for (let i = 1; i <= a.length; i++) {
    const cur: number[] = [i];
    let rowMin = i;
    for (let j = 1; j <= b.length; j++) {
      const cost = a[i - 1] === b[j - 1] ? 0 : 1;
      let v = Math.min(prev[j] + 1, cur[j - 1] + 1, prev[j - 1] + cost);
      if (i > 1 && j > 1 && a[i - 1] === b[j - 2] && a[i - 2] === b[j - 1]) v = Math.min(v, prev2[j - 2] + 1);
      cur[j] = v;
      rowMin = Math.min(rowMin, v);
    }
    if (rowMin > max) return max + 1;
    for (let j = 0; j <= b.length; j++) prev2[j] = prev[j];
    prev = cur;
  }
  return prev[b.length];
}

/** Similarity of one query token to one candidate token, 0..1. */
function tokenSimilarity(q: string, c: string, allowPrefix: boolean): number {
  if (q === c) return 1;
  if (allowPrefix && q.length >= 1 && c.startsWith(q)) return 0.95;
  if (q.length >= 4 && c.length >= 4) {
    const d = editDistance(q, c, 2);
    if (d <= 1) return 0.85;
    if (d === 2 && Math.min(q.length, c.length) >= 7) return 0.75;
    // Typo in the part typed so far, e.g. "avnet" for "aventus"
    if (allowPrefix && c.length > q.length && editDistance(q, c.slice(0, q.length), 1) <= 1) return 0.8;
  }
  return 0;
}

/** A release year the source appends to tell versions apart ("Dior Homme (2020)"); no bottle prints it. */
const TRAILING_YEAR = /\s*\((?:18|19|20)\d{2}\)\s*$/;

/** Similarity given to a house read with this many wrong letters ("Al Anbar" for "Al Ambra"). */
const MISREAD_HOUSE = [0.95, 0.85, 0.75];

/** The most a perfume can score when the label states a version it is not. */
const OTHER_VERSION = 0.89;

/** A score, and whether nothing but the house supports it (no word of the perfume's own name was found). */
export interface Score { score: number; houseOnly: boolean }

/**
 * Score a candidate against free text, 0..1.
 * autocomplete: the query is a prefix being typed (the last word may be partial).
 * match: the query is noisy text such as a label read from a photo; extra words are tolerated.
 *
 * In match mode the perfume's own name is what counts:
 * - A label often shows no house at all, so a missing house costs a fixed amount, never
 *   more for a house with a long name.
 * - A house counts only when it is there as a whole (most of its words, or the whole name
 *   with up to two wrong letters). One shared word ("Dubai" in "Sense Dubai") is no house.
 * - A house alone identifies no perfume: such a candidate stays far below the level of a match.
 * - The name in the label's own word order beats the same words in another order.
 * - A label that states another version ("Elixir", or "Eau de Parfum" for an entry that is the
 *   Eau de Toilette) is not a confident match for this one, however well the rest fits.
 */
export function scoreDetail(query: string, candidate: Candidate, mode: MatchMode): Score {
  const qTokens = tokenize(query);
  const brandTokens = tokenize(candidate.brand);
  const plainName = tokenize(candidate.name.replace(TRAILING_YEAR, ''));
  const nameTokens = plainName.length > 0 ? plainName : tokenize(candidate.name);
  const variantTokens = tokenize(candidate.variant ?? '');
  const cTokens = [...brandTokens, ...nameTokens, ...variantTokens];
  if (qTokens.length === 0 || cTokens.length === 0) return { score: 0, houseOnly: false };

  const prefix = (i: number) => mode === 'autocomplete' && (i === qTokens.length - 1 || qTokens[i].length >= 3);
  // Words merged or split by OCR, e.g. "baccaratrouge" or "aven tus"
  const qJoined = qTokens.join('');
  const brandSet = new Set(brandTokens);
  const qOwnJoined = qTokens.filter((q) => !brandSet.has(q)).join('');
  /** How well the text holds this word; `own` leaves out text words that are the house's name. */
  const similarity = (c: string, own: boolean): number => {
    let s = 0;
    qTokens.forEach((q, i) => {
      if (own && q !== c && brandSet.has(q)) return;
      s = Math.max(s, tokenSimilarity(q, c, prefix(i)));
    });
    if (s < 0.85 && c.length >= 5 && (own ? qOwnJoined : qJoined).includes(c)) s = 0.85;
    return s;
  };
  const memo = new Map<string, number>();
  const best = (c: string): number => {
    if (!memo.has(c)) memo.set(c, similarity(c, false));
    return memo.get(c)!;
  };
  const cover = (tokens: string[], of: (t: string) => number): number | null => {
    let weight = 0, sum = 0;
    for (const t of tokens) {
      const w = tokenWeight(t);
      weight += w;
      sum += w * of(t);
    }
    return weight > 0 ? sum / weight : null;
  };
  const weighted = (tokens: string[]) => tokens.filter((t) => tokenWeight(t) > 0);
  /** The words appear in the text together and in this order (small words and typos aside). */
  const together = (words: string[]): boolean => {
    const text = weighted(qTokens);
    if (words.length < 2) return true;
    for (let i = 0; i + words.length <= text.length; i++) {
      if (words.every((w, j) => tokenSimilarity(text[i + j], w, false) >= 0.75)) return true;
    }
    return false;
  };

  // The words that make the house: each one once, so a house that repeats a word ("Roses are Roses")
  // is not found through that word alone
  const strong = [...brandSet].filter((t) => tokenWeight(t) === 1);
  const houseWords = strong.length > 0 ? strong : weighted([...brandSet]);

  // The house in another form: read with a wrong letter or two ("Al Anbar" for "Al Ambra"; compared
  // as a whole, so short words count too), or as its initials ("YSL")
  const asHouse = new Set<number>();
  let otherForm = 0;
  if (houseWords.some((t) => best(t) < 0.75)) {
    const initials = [brandTokens, weighted(brandTokens)].map((t) => t.map((w) => w[0]).join('')).filter((t) => t.length >= 3);
    const at = qTokens.findIndex((q) => initials.includes(q));
    const houseJoined = brandTokens.join('');
    if (at >= 0) {
      otherForm = 0.9;
      asHouse.add(at);
    } else if (mode === 'match' && houseJoined.length >= 5) {
      for (const size of new Set([brandTokens.length, 1])) {
        for (let i = 0; i + size <= qTokens.length && asHouse.size === 0; i++) {
          const read = qTokens.slice(i, i + size).join('');
          // The same allowance as for one word: two wrong letters only from seven letters up
          const tolerance = Math.min(read.length, houseJoined.length) >= 7 ? 2 : 1;
          const d = editDistance(read, houseJoined, tolerance);
          if (d > tolerance) continue;
          otherForm = MISREAD_HOUSE[d];
          for (let k = i; k < i + size; k++) asHouse.add(k);
        }
      }
    }
  }
  const houseSimilarity = (t: string) => Math.max(best(t), otherForm);
  const houseFound = houseWords.length > 0
    && houseWords.filter((t) => houseSimilarity(t) >= 0.75).length / houseWords.length >= 0.6;

  // How much of the text this perfume explains. A word explains one word: "Sauvage Eau de Toilette"
  // does not explain both "eau" of "Eau Sauvage Eau de Toilette"
  const left = new Map<string, number>();
  for (const c of cTokens) left.set(c, (left.get(c) ?? 0) + 1);
  const hasVariant = variantTokens.some((t) => tokenWeight(t) > 0);
  let qWeight = 0, qScore = 0, named = 0, explained = 0, otherVersion = false;
  qTokens.forEach((q, i) => {
    const w = tokenWeight(q);
    if (w === 0) return;
    let s = asHouse.has(i) ? otherForm : 0;
    if ((left.get(q) ?? 0) > 0) {
      s = 1;
      left.set(q, left.get(q)! - 1);
    } else {
      for (const c of cTokens) if (c !== q) s = Math.max(s, tokenSimilarity(q, c, prefix(i)));
      if (s === 0 && q.length >= 5 && cTokens.join('').includes(q)) s = 0.85;
    }
    qWeight += w;
    qScore += w * s;
    if (w === 1) {
      named++;
      if (s >= 0.75) explained++;
    }
    // A version word this entry does not have. A plain concentration counts only against an
    // entry that states its own: most entries state none, and most labels print one
    if (s < 0.75 && (isFlankerWord(q) || (hasVariant && isVariantWord(q)))) otherVersion = true;
  });
  const queryCoverage = qWeight > 0 ? qScore / qWeight : 0;

  // The perfume's own words, found in text that is not the house's name. A perfume named after
  // its house ("Divine" by Divine) is the one meant only when the text names nothing else
  const ownTokens = nameTokens.filter((t) => !brandSet.has(t));
  const own = cover(ownTokens, (t) => similarity(t, true))
    ?? (cover(nameTokens, best) ?? nameTokens.reduce((sum, t) => sum + best(t), 0) / Math.max(nameTokens.length, 1))
      * (named > 0 ? explained / named : 1);

  const popularity = Math.min(Math.log10((candidate.votes ?? 0) + 1), 4) / 4;
  const round = (score: number) => Math.min(1, Math.round(score * 1000) / 1000);
  const houseOnly = own < 0.25;

  if (mode === 'autocomplete') {
    // Typing: every typed word must match, the rest of the name may still be missing.
    // With only a house typed, all its perfumes are equally complete: popularity orders them
    const candidateCoverage = houseOnly && houseFound ? 0.5 : cover(cTokens, best) ?? 0;
    const base = 0.9 * queryCoverage + 0.1 * candidateCoverage;
    const brand = houseFound && candidateCoverage > 0.5 ? 1 : 0;
    // The typed text is a perfume's whole name: it goes before perfumes that merely start with it
    const wholeName = nameTokens.join(' ') === qTokens.join(' ') ? 1 : 0;
    return { score: round(0.78 * base + 0.06 * brand + 0.16 * popularity + 0.08 * wholeName), houseOnly };
  }

  // Label text: the perfume's own words must all be present; extra label words are noise
  const name = own * (together(weighted(nameTokens)) ? 1 : 0.93);
  const house = houseFound ? cover(brandTokens, houseSimilarity) ?? 1 : 0;
  // The concentration picks between versions of one perfume, and only when the label states one
  // ("Eau" in "Eau Sauvage" is part of that name, not a concentration)
  const nameSet = new Set(nameTokens);
  const stated = qTokens.some((t) => isVariantWord(t) && !nameSet.has(t));
  const variantCover = cover(variantTokens, best);
  const variant = !stated ? 1 : variantCover === null ? 0.5 : variantCover * (together(weighted(variantTokens)) ? 1 : 0.5);
  const candidateCoverage = 0.7 * name + 0.22 * house + 0.08 * variant;
  const base = 0.7 * candidateCoverage + 0.3 * queryCoverage;
  const brand = houseFound && name >= 0.6 ? 1 : 0;
  const unexplained = 0.05 * (named - explained);
  // Popularity is only a tie-breaker here
  const score = round(Math.max(0, 0.9 * base + 0.08 * brand + 0.02 * popularity - unexplained));
  return { score: otherVersion ? Math.min(score, OTHER_VERSION) : score, houseOnly };
}

export function scoreCandidate(query: string, candidate: Candidate, mode: MatchMode): number {
  return scoreDetail(query, candidate, mode).score;
}

/** The score from which a candidate is offered at all. */
export const SHOWN: Record<MatchMode, number> = { autocomplete: 0.4, match: 0.3 };

/** Most entries of one house, among those offered, that only the house speaks for. */
const HOUSE_ONLY_SHARE = 3;

/**
 * The best candidates for a text, best first.
 * For label text, a house with many perfumes cannot fill the whole list with entries that
 * only its name supports: after three of them the other candidates get their turn.
 */
export function rank<T extends Candidate>(query: string, rows: T[], mode: MatchMode, limit: number): Array<{ row: T } & Score> {
  const threshold = SHOWN[mode];
  const scored = rows
    .map((row) => ({ row, ...scoreDetail(query, row, mode) }))
    .filter((r) => r.score >= threshold)
    .sort((a, b) => b.score - a.score || (b.row.votes ?? 0) - (a.row.votes ?? 0));
  if (mode === 'autocomplete') return scored.slice(0, limit);
  const first: typeof scored = [], later: typeof scored = [];
  const perHouse = new Map<string, number>();
  for (const r of scored) {
    const house = tokenize(r.row.brand).join(' ');
    const seen = perHouse.get(house) ?? 0;
    if (r.houseOnly && seen >= HOUSE_ONLY_SHARE) later.push(r);
    else {
      first.push(r);
      if (r.houseOnly) perHouse.set(house, seen + 1);
    }
  }
  return [...first, ...later].slice(0, limit);
}
