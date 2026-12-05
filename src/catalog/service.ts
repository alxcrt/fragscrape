import sharp from 'sharp';
import * as cheerio from 'cheerio';
import { HtmlExtractor } from '../scrapers/HtmlExtractor';
import database from '../database/database';
import logger from '../utils/logger';
import parfumoScraper from '../scrapers/parfumoScraper';
import { NotFoundError, ValidationError } from '../api/middleware/errorHandler';
import type { Perfume } from '../types';
import * as catalog from './catalog';
import { whiteBorderRatio, refineMatte, withAlpha, photoStats, secondPhotoIsBetter, isPlaceholder } from './imageProcess';
import { IMAGE_SIZES, ImageSize, aspectOf, encode, opaqueBounds } from './cutout';
import { STALE_MODEL } from './pinned';
import * as second from './second';
import { mergeAccords, mergeNotes, mergePerfumers, mergeRating } from './merge';
import type { Notes } from './merge';
import { maskNeedsRefine, modelId } from './imageAi';
import { matteInWorker, sealInWorker } from './imageWorkerClient';
import { Variant, photoBox, remember, remembered, renderVariant, variantKey, CONTENT_TYPES } from './imageVariant';
import type { CatalogRow } from './catalog';
import { rank, scoreCandidate, scoreDetail, MatchMode, SHOWN } from './matcher';
import * as nameSearch from './nameSearch';
import { counterpart, formOf } from './names';
import { identityTokens, normalizeText, searchPhrase, photoBelongs } from './normalize';
import { Market, MARKETS, marketCurrency, marketOrder } from './markets';
import * as priceBook from './prices';
import { ReadingQueue } from './readings';
import * as webPrices from './webPrices';
import {
  ListingItem, searchSource, rankingSource, brandSource, parseSimilar, parseDetailExtras, parseBarcode, fetchHtml, routeTo, HOME_MARKET,
  perfumeUrl, imagePathFromSrc, imageUrl, mediaKeyFromSrc, upstream as firstSource,
} from './source';
import { Asker, Place, SourceBusyError, Urgency } from './upstream';

type ImageStatus = 'ready' | 'pending' | 'none';

/** The public shape of a perfume in lists. */
export interface Item {
  id: number;
  name: string;
  brand: string;
  variant?: string;
  year?: number;
  gender?: string;
  image?: string;
  imageStatus: ImageStatus;
  imageVersion: number;
  /** The bottle alone, no empty space around it: fits a 240 px square */
  imageTrimmed?: string;
  /** Width / height of the trimmed image (ready images only) */
  imageAspect?: number;
  /** Opaque area of the cut-out as fractions of the image (ready images only) */
  imageBounds?: catalog.ImageBounds;
  /** When the final image was rendered (ready images only) */
  imageUpdatedAt?: string;
  rating?: number;
  votes?: number;
}

/** Split a trailing "(2011)" disambiguation out of a name. */
export function cleanName(name: string, year: number | null): { name: string; year: number | null } {
  const m = name.match(/^(.*\S)\s*\(((?:19|20)\d{2})\)$/);
  if (!m) return { name, year };
  return { name: m[1], year: year ?? parseInt(m[2], 10) };
}

/**
 * Whether there is a photo of this perfume: the first source's, or the second's for a linked
 * one, unless that was the second source's "coming soon" graphic not long ago.
 */
function hasPhoto(row: CatalogRow): boolean {
  if (row.image) return true;
  const link = second.linked(row.id);
  return !!link && !link.noPhoto;
}

function imageStatus(row: CatalogRow): ImageStatus {
  if (!hasPhoto(row)) return 'none';
  return catalog.hasFinalImage(row.id, IMAGE_SIZES.small) ? 'ready' : 'pending';
}

function renderEpoch(renderedAt: string | undefined): number | null {
  return renderedAt ? Math.floor(Date.parse(renderedAt.replace(' ', 'T') + 'Z') / 1000) : null;
}

function imageLink(row: CatalogRow, baseUrl: string, size: ImageSize, status = imageStatus(row), renderedAt?: string, trim = false): string {
  const sizeParam = `${trim ? 'fit=trim&' : ''}${size === 'small' ? '' : `size=${size}&`}`;
  // Pending images get their own URL, so clients fetch the cut-out once it is ready.
  // Final URLs carry the render time: a re-render always gets a new URL, so no cache keeps an old copy.
  const t = status === 'ready' ? renderEpoch(renderedAt ?? catalog.getImageMeta(row.id)?.renderedAt) : null;
  return `${baseUrl}/images/${row.id}.webp?${sizeParam}v=${IMAGE_VERSION}${status === 'pending' ? '&pending=1' : ''}${t ? `&t=${t}` : ''}`;
}

export function toItem(row: CatalogRow, baseUrl: string): Item {
  const { name, year } = cleanName(row.name, row.year);
  const status = imageStatus(row);
  const item: Item = { id: row.id, name, brand: row.brand, imageStatus: status, imageVersion: IMAGE_VERSION };
  if (row.variant) item.variant = row.variant;
  if (year) item.year = year;
  if (row.gender) item.gender = row.gender;
  const meta = status === 'ready' ? catalog.getImageMeta(row.id) : null;
  if (status !== 'none') {
    item.image = imageLink(row, baseUrl, 'small', status, meta?.renderedAt);
    item.imageTrimmed = imageLink(row, baseUrl, 'small', status, meta?.renderedAt, true);
  }
  if (meta?.aspect) item.imageAspect = meta.aspect;
  if (meta?.bounds) item.imageBounds = meta.bounds;
  if (meta?.renderedAt) item.imageUpdatedAt = new Date(meta.renderedAt.replace(' ', 'T') + 'Z').toISOString();
  // One rating from both sources, weighted by votes
  const rated = mergeRating(row.rating, row.votes, second.knownDetail(row.id));
  if (rated.rating) item.rating = rated.rating;
  if (rated.votes) item.votes = rated.votes;
  return item;
}

/** `houseOnly`: nothing but the house supports this entry (no word of its own name was found). */
interface Ranked { row: CatalogRow; score: number; houseOnly: boolean }

function rankLocal(query: string, mode: MatchMode, limit: number): Ranked[] {
  return rank(query, catalog.candidates(query), mode, limit);
}

const inflight = new Map<string, Promise<number>>();

/**
 * Look a phrase up at the source once, add every result to the catalog.
 * When the source cannot be asked now, nothing happens (the phrase is tried again later).
 */
async function liveLookup(phrase: string, urgency: Urgency = 'waiting'): Promise<number> {
  const key = normalizeText(phrase);
  if (key.length < 2 || catalog.recentlyQueried(key) || !firstSource.budgetLeft(urgency)) return 0;
  const running = inflight.get(key);
  if (running) return running;
  const task = (async () => {
    try {
      const items = await searchSource(key, urgency);
      catalog.upsertItems(items);
      catalog.markQueried(key, items.length);
      return items.length;
    } catch (err) {
      if (!(err instanceof SourceBusyError)) logger.warn(`Live lookup failed for "${key}": ${(err as Error).message}`);
      return 0;
    } finally {
      inflight.delete(key);
    }
  })();
  inflight.set(key, task);
  return task;
}

/** A score from which the catalog is taken to hold the perfume a text names in full. */
const HELD = 0.9;
/** For a label, search answers this close to the best one are taken as what it could mean. */
const NEAR_BEST = 0.15;

/**
 * Make sure the catalog holds the perfume a search answer names, and return its id.
 *
 * An answer carries the perfume's page at the second source, so nothing is asked anywhere:
 * the entry already linked to that page, or the entry of the same house that is the same
 * perfume by the linking rules (names.ts), or a new entry known from that source alone.
 * Its page at the first source is looked for when the perfume is opened (resolvePath).
 * Null when it gets no entry: a namesake of its house is in the catalog and it cannot be
 * told whether this is that perfume (a second entry for one perfume would be worse than
 * none), or it is another form of a perfume the catalog holds.
 */
function adopt(hit: nameSearch.Hit): number | null {
  if (!hit.sid || !hit.slug) return null;
  const known = second.bySid(hit.sid);
  if (known) return known;
  const page = `/perfume/${hit.slug}-${hit.sid}.html`;
  const house = catalog.candidates(`${hit.brand} ${hit.name}`, 150).filter((row) => second.sameBrand(row.brand, hit.brand));
  const { match, unsure } = counterpart({ name: hit.name, year: hit.year, gender: hit.gender }, house);
  if (match) {
    if (!second.linked(match.id)) second.setLink(match.id, hit.sid, page);
    return match.id;
  }
  // Another form of a perfume the catalog holds (its hair mist, its solid perfume) is no entry of its own
  if (unsure || house.some((row) => formOf(hit.name, row.name))) return null;
  // Under the house's name as the catalog has it ("D.S. & Durga", not "DS&Durga"): one house is one house in lists
  const brand = catalog.houseAtFirst(hit.brand)?.name ?? hit.brand;
  const id = catalog.insertFromSearch({ name: hit.name, brand, year: hit.year, gender: hit.gender });
  second.setLink(id, hit.sid, page);
  return id;
}

/**
 * Ask the second source's search what a text could mean and put its answers in the
 * catalog. That search forgives typos, knows a name while it is still being typed, and
 * finds a perfume behind a misread house ("Al Anbar Loren"); the first source's search
 * does none of that, and lists a perfume called "Loren" under 13 pages of other houses.
 * No request goes to either site: the search is a hosted index.
 *
 * Returns the catalog entries of its answers, best first; null when it could not be asked
 * just now (switched off, no key, pace limit, failure).
 */
async function discover(text: string, mode: MatchMode, urgency: Urgency): Promise<number[] | null> {
  const hits = await nameSearch.search(text, urgency);
  if (!hits) return null;
  const scored = hits.map((hit) => ({ hit, score: scoreCandidate(text, hit, mode) }));
  // For a label, only what it could mean: the search also answers with perfumes that share
  // a single word with a noisy text. While typing, every answer the catalog's own scoring
  // would show, and the search's first few whatever that scoring says: it reads a typo in
  // a half-typed word ("vantex" for Vanextasy) where the scoring here sees nothing
  const best = Math.max(0, ...scored.map((s) => s.score));
  const floor = mode === 'autocomplete' ? SHOWN.autocomplete : Math.max(0.55, best - NEAR_BEST);
  const trusted = mode === 'autocomplete' ? TRUSTED_ANSWERS : 0;
  const ids: number[] = [];
  scored.forEach(({ hit, score }, place) => {
    const id = score >= floor || place < trusted ? adopt(hit) : null;
    if (id !== null && !ids.includes(id)) ids.push(id);
  });
  return ids;
}

/** While typing, this many of the search's best answers are offered on its word alone. */
const TRUSTED_ANSWERS = 3;

/** What suggest() answers: `complete` is false when something could not be looked up just now. */
export interface Suggestions { ranked: Ranked[]; complete: boolean }

/**
 * Suggestions while typing.
 *
 * 1. The catalog, when it answers the typed text well: nothing is asked anywhere.
 * 2. Otherwise the second source's search (discover): its answers are in the catalog a
 *    moment later, typos and half-typed names included. They are ranked with everything
 *    else; its best answers that the scoring here would not show fill the list's end.
 * 3. Only when that gives nothing, or cannot be asked: the first source's own search, for
 *    the phrase as typed. It used to be asked on every keystroke, which used up its pace
 *    limit after two or three names and then left every later search empty.
 */
export async function suggest(q: string, limit: number, brand?: string): Promise<Suggestions> {
  const text = brand ? `${brand} ${q}` : q;
  const brandKey = brand ? normalizeText(brand) : '';
  // With a brand filter, rank a wider pool and keep that brand's perfumes
  const ofBrand = (row: CatalogRow) => !brandKey || normalizeText(row.brand).includes(brandKey);
  let answers: number[] = [];
  const rankNow = (): Ranked[] => {
    const pool = rankLocal(text, 'autocomplete', brand ? limit * 6 : limit);
    const list = pool.filter((r) => ofBrand(r.row)).slice(0, limit);
    for (const id of answers) {
      if (list.length >= limit) break;
      const row = list.some((r) => r.row.id === id) ? undefined : catalog.getById(id);
      if (row && ofBrand(row)) list.push({ row, ...scoreDetail(text, row, 'autocomplete') });
    }
    return list;
  };
  let ranked = rankNow();
  const words = identityTokens(text);
  const phrase = searchPhrase(text);
  if (phrase.length < 3 || words.length === 0) return { ranked, complete: true };
  // A full list led by a good match, and not one that only a house's name speaks for
  // ("loren" lists the houses starting with it; the perfume called Loren is not among them)
  if (ranked.length >= limit && ranked[0].score >= 0.75 && !ranked.every((r) => r.houseOnly)) return { ranked, complete: true };

  const found = await discover(text, 'autocomplete', 'waiting');
  const asked = found !== null;
  answers = found ?? [];
  ranked = rankNow();
  if (asked && ranked.length > 0) return { ranked, complete: true };

  // Typing sends many requests: they use the smaller share, so opening a perfume is never starved
  const lookUp = async (attempt: string): Promise<{ could: boolean; found: number }> => {
    const could = catalog.recentlyQueried(attempt) || firstSource.budgetLeft('background');
    return { could, found: could ? await liveLookup(attempt, 'background') : 0 };
  };
  const whole = await lookUp(phrase);
  let could = whole.could;
  // The source matches whole phrases only; retry with the longest word
  if (could && whole.found === 0 && words.length > 1) {
    const longest = [...words].sort((a, b) => b.length - a.length)[0];
    if (longest.length >= 4) could = (await lookUp(longest)).could;
  }
  return { ranked: rankNow(), complete: asked || could };
}

/** Suggestions while typing, best first (see suggest). */
export async function autocomplete(q: string, limit: number, brand?: string): Promise<Ranked[]> {
  return (await suggest(q, limit, brand)).ranked;
}

/** Most live lookups at the first source for one text in match(). */
const MATCH_LOOKUPS = 4;

/** Best match for noisy text such as a label read from a photo. */
export async function match(text: string, limit: number): Promise<Ranked[]> {
  // Below a confident match, look the text up live too: quality first, the extra lookups take ~0.2 s each
  let ranked = rankLocal(text, 'match', limit);
  const held = () => (ranked[0]?.score ?? 0) >= HELD;
  if (held()) {
    warm(ranked[0].row.id);
    return ranked;
  }

  const words = identityTokens(text).slice(0, 8);
  const attempts: string[] = [];
  const phrase = searchPhrase(text);
  if (phrase) attempts.push(phrase);
  if (words.length > 0) attempts.push(words.join(' '));
  for (let i = 0; i + 1 < words.length && attempts.length < 3; i++) attempts.push(`${words[i]} ${words[i + 1]}`);
  for (const w of [...words].sort((a, b) => b.length - a.length)) {
    if (w.length >= 4 && attempts.length < MATCH_LOOKUPS) attempts.push(w);
  }
  const queue = [...new Set(attempts)].slice(0, MATCH_LOOKUPS);

  // A scanned shelf sends many texts at once: a few lookups each, and none once the pace limit is reached
  let lookups = 0;
  const lookUp = async (attempt: string) => {
    // A phrase asked not long ago costs no request and no turn
    if (catalog.recentlyQueried(attempt) || !firstSource.budgetLeft('waiting')) return;
    lookups++;
    await liveLookup(attempt);
    ranked = rankLocal(text, 'match', limit);
  };
  // First what the text could mean by name (no request to either site), then the text as
  // read and its parts at the first source, for as long as the catalog does not hold it
  if (phrase.length >= 3) {
    await discover(text, 'match', 'waiting');
    ranked = rankLocal(text, 'match', limit);
  }
  while (!held() && queue.length > 0 && lookups < MATCH_LOOKUPS) await lookUp(queue.shift()!);
  warm(ranked[0]?.row.id);
  return ranked;
}

export interface Detail extends Item {
  imageLarge?: string;
  imageXl?: string;
  /** The bottle alone, to fit 720 px and up to 1440 px */
  imageTrimmedLarge?: string;
  imageTrimmedXl?: string;
  concentration?: string;
  description?: string;
  perfumer?: string;
  notes?: { top: string[]; heart: string[]; base: string[] };
  accords?: string[];
  longevity?: number;
  sillage?: number;
  bottle?: number;
  value?: number;
  rank?: { position: number; category?: string };
  status?: string;
  similar: Array<Item & { similarity?: number }>;
}

/**
 * How long stored details count as fresh. A perfume's notes, perfumer and description do
 * not change, and its rating moves slowly (the catalog entry's rating also comes with every
 * listing), so a month. Every refresh is a perfume page asked from the first source, and
 * the fewer of those, the longer the source keeps answering.
 */
const DETAIL_FRESH_SECONDS = 30 * 24 * 60 * 60;
/** Longest a response waits for the second source the first time a perfume is opened. */
const SECOND_WAIT_MS = 2500;
/** ...and when the first source cannot be asked, so the second source's data is the whole answer. */
const SECOND_ALONE_WAIT_MS = 8000;

/** The first source has no page for this entry (searched for not long ago): its data is the second source's. */
class NotAtFirstSource extends NotFoundError {
  constructor(id: number) {
    super(`Details for perfume ${id}`);
    this.name = 'NotAtFirstSource';
    Object.setPrototypeOf(this, NotAtFirstSource.prototype);
  }
}

/** A name that finds its perfume when searched for alone: several words, or one long one. */
const findsAlone = (name: string) => identityTokens(name).length >= 2 || name.length >= 6;

/**
 * The first-source page of an entry that has none yet: one from a "similar" strip (known
 * by its photo), or one found through the second source's search (known by name).
 *
 * Asked for when the perfume is opened, with at most three requests: its name with its
 * house, as the first source writes that house if the catalog knows ("Maison Tahité", not
 * "Maison Tahité – Officine Creative Profumi": the search matches whole phrases); its
 * name alone; then the house's own listing, where a name spelled a letter differently is
 * recognised ("Vanextasy" there is "Vanexstasy" here). Each listing goes into the
 * catalog, and the entry it describes takes the page (catalog.upsertItem). An entry the
 * first source does not have is remembered, so it is not searched for on every view.
 */
async function resolvePath(row: CatalogRow, asker: Asker): Promise<string> {
  if (row.path) return row.path;
  if (catalog.missingAtFirst(row.id)) throw new NotAtFirstSource(row.id);
  const sameEntry = (i: ListingItem) => (!!row.media_key && i.mediaKey === row.media_key)
    || (normalizeText(i.name) === normalizeText(row.name) && normalizeText(i.brand) === normalizeText(row.brand)
      && normalizeText(i.variant ?? '') === normalizeText(row.variant ?? ''));
  // The page, once a listing has brought it: on the entry itself, or (an entry known by its
  // photo, when the photo has changed since) on a listed twin of exactly the same name
  const found = (items: ListingItem[]): string | null => catalog.getById(row.id)?.path
    ?? (row.media_key ? items.find(sameEntry)?.path ?? null : null);
  const search = async (phrase: string): Promise<string | null> => {
    // Asked not long ago: what it lists is in the catalog already
    if (catalog.recentlyQueried(phrase)) return found([]);
    const items = await searchSource(normalizeText(phrase), asker);
    catalog.upsertItems(items);
    catalog.markQueried(phrase, items.length);
    return found(items);
  };
  const house = catalog.houseAtFirst(row.brand);
  const name = searchPhrase(row.name) || normalizeText(row.name);
  let path = await search(`${name} ${house?.name ?? row.brand}`);
  if (!path && findsAlone(name)) path = await search(name);
  if (!path && house) {
    const items = await brandSource(house.name, 1, asker, house.slug);
    catalog.upsertItems(items);
    path = found(items);
  }
  if (!path) {
    catalog.markMissingAtFirst(row.id);
    throw new NotAtFirstSource(row.id);
  }
  return path;
}

/**
 * Since 28 November 2026 the first source answers an address it has marked with another
 * perfume's page under the requested perfume's name: that perfume's photo, notes,
 * perfumer and description, and no ratings. Such a page is told by its main photo, whose
 * file name is the other perfume's (photoBelongs).
 *
 * The mark is on a single address. On the server, requests leave from a pool of
 * addresses, one picked per connection and the pool replaced every few hours, so a
 * second request usually leaves from another address: a foreign page is asked for once
 * more. Two in a row mean more than one address is marked; then perfume pages are left
 * alone for a while (two minutes, doubling up to an hour) and the second source answers.
 */
const FAKE_PAGE_PAUSE_MS = 2 * 60 * 1000;
const FAKE_PAGE_PAUSE_MAX_MS = 60 * 60 * 1000;
let fakePages = 0;
let pagesOffUntil = 0;

/** For tests: forget that a fake page was seen. */
export function forgetFakePages(): void {
  fakePages = 0;
  pagesOffUntil = 0;
}

/** Whether the page is the perfume's own, as far as it can tell. */
function ownPage(perfume: Pick<Perfume, 'imageUrl' | 'rating'>, path: string, row: CatalogRow): boolean {
  const photo = imagePathFromSrc(perfume.imageUrl);
  if (!photo) return true;
  const fits = photoBelongs(photo, { path, name: row.name, brand: row.brand });
  // Another perfume of the same house can share a word: then the missing ratings tell
  return fits === 'yes' || (fits === 'partly' && perfume.rating !== undefined && perfume.rating !== null);
}

/**
 * Fetch and store a detail page: perfume data, similar list, refreshed catalog row. `asker` is the
 * reading (readDetail): its urgency can rise while it waits, and a place held for it is used by its
 * next request only; the requests after that go to the end of the line.
 */
async function fetchDetail(entry: CatalogRow, asker: Asker): Promise<Perfume> {
  if (Date.now() < pagesOffUntil) throw new SourceBusyError();
  const path = await resolvePath(entry, asker);
  // Finding its page may have given the entry the first source's name and house for it
  const row = catalog.getById(entry.id) ?? entry;
  const url = perfumeUrl(path);
  // Every perfume page has this heading (ratings are missing on perfumes nobody rated yet)
  let html = await fetchHtml(url, 'p_name_h1', asker);
  if (!html) throw new NotFoundError(`Perfume ${row.id}`);
  let perfume = parfumoScraper.parseDetailsHtml(html, url);
  if (!ownPage(perfume, path, row)) {
    const foreign = perfume.imageUrl?.split('/').pop()?.split('?')[0];
    // Once more: the next request most likely leaves from an address that is not marked
    html = await fetchHtml(url, 'p_name_h1', asker);
    perfume = html ? parfumoScraper.parseDetailsHtml(html, url) : perfume;
    if (!html || !ownPage(perfume, path, row)) {
      // Nothing of it is kept: what is stored for this perfume stays as it is
      fakePages++;
      const pause = Math.min(FAKE_PAGE_PAUSE_MS * 2 ** (fakePages - 1), FAKE_PAGE_PAUSE_MAX_MS);
      pagesOffUntil = Date.now() + pause;
      logger.warn(`Perfume ${row.id} (${path}): the source answered twice with another perfume's page (${foreign}); nothing kept, perfume pages are left alone for ${Math.round(pause / 60000)} min`);
      throw new SourceBusyError();
    }
    logger.info(`Perfume ${row.id} (${path}): another perfume's page (${foreign}) at first, its own page at the second request`);
  }
  fakePages = 0;
  const barcode = parseBarcode(html);
  if (barcode) catalog.setBarcode(row.id, barcode);
  // Without a pyramid on the page, the note levels are estimated from how prominent each note is
  catalog.setNotesEstimated(row.id, !/data-nt="[tmhb]"/.test(html) && /data-nt="n"/.test(html));
  const extras = parseDetailExtras(html);
  perfume.perfumer = perfume.perfumer || extras.perfumer;
  perfume.description = perfume.description || extras.description;
  database.savePerfume(perfume);
  const sims = parseSimilar(html);
  const simRows = catalog.upsertItems(sims);
  catalog.setSimilar(row.id, simRows.map((r, i) => ({ id: r.id, ...(sims[i]?.similarity !== undefined ? { similarity: sims[i].similarity } : {}) })));
  catalog.upsertItem({
    path, mediaKey: row.path ? mediaKeyFromSrc(perfume.imageUrl) : row.media_key, image: imagePathFromSrc(perfume.imageUrl),
    name: row.name, brand: row.brand, variant: row.variant, year: perfume.year ?? row.year,
    gender: perfume.gender ?? row.gender, rating: perfume.rating ?? row.rating, votes: perfume.totalRatings ?? row.votes,
  } as ListingItem);
  return perfume;
}

/**
 * The perfume pages being read, by catalog id: for whom now (`reading`, read by Upstream when a request's turn comes),
 * whether it was started in the background, and, once someone waiting joined such a reading, what they all wait for.
 */
interface DetailLoad {
  reading: { urgency: Urgency; place?: Place };
  inBackground: boolean;
  load: Promise<Perfume>;
  forWaiting?: Promise<Perfume>;
}
const detailLoads = new Map<number, DetailLoad>();

/**
 * A perfume's page, read once however many ask for it at the same time (fetchDetail): a perfume
 * warmed by a scan and then opened, or opened on two screens, costs the source one request, not two.
 *
 * Someone waiting who joins a reading in the background makes it theirs, as if they had asked for it
 * themselves when they came:
 * - its requests still to come are made for someone waiting (Upstream reads the urgency when a
 *   request's turn comes), in the places they already hold in the source's line;
 * - their own place in the line is held for them (Upstream.hold): the reading's next request is made
 *   there, ahead of requests that came after them;
 * - when the reading fails other than by finding no page (an error page, a time-out, a refusal),
 *   they ask for themselves, also from that place. Nothing is spent while the source rests.
 * Everyone waiting who joined shares that one answer. `place` is a place held for this reading.
 */
function readDetail(entry: CatalogRow, urgency: Urgency, place?: Place): Promise<Perfume> {
  const under = detailLoads.get(entry.id);
  if (under) {
    if (place) firstSource.release(place);
    if (urgency === 'background' || !under.inBackground) return under.load;
    under.reading.urgency = 'waiting';
    if (!under.forWaiting) {
      const held = (under.reading.place = firstSource.hold());
      under.forWaiting = under.load
        .catch((err) => {
          if (err instanceof NotFoundError) throw err;
          return readDetail(catalog.getById(entry.id) ?? entry, urgency, held);
        })
        .finally(() => firstSource.release(held));
    }
    return under.forWaiting;
  }
  const reading = { urgency, place };
  const load: Promise<Perfume> = fetchDetail(entry, reading).finally(() => {
    if (place) firstSource.release(place);
    if (detailLoads.get(entry.id)?.load === load) detailLoads.delete(entry.id);
  });
  detailLoads.set(entry.id, { reading, inBackground: urgency === 'background', load });
  return load;
}

function refreshInBackground(row: CatalogRow): void {
  if (detailLoads.has(row.id)) return;
  readDetail(row, 'background')
    .catch((err) => { if (!(err instanceof SourceBusyError) && !(err instanceof NotAtFirstSource)) logger.warn(`Background refresh of ${row.id} failed: ${(err as Error).message}`); });
}

/** Fetch details ahead of time so the next request is instant. */
function warm(id: number | undefined): void {
  if (!id) return;
  const row = catalog.getById(id);
  if (!row) return;
  const cached = row.path ? database.getPerfumeByUrlAnyAge(perfumeUrl(row.path)) : null;
  if (!cached || cached.ageSeconds > DETAIL_FRESH_SECONDS || !catalog.getSimilar(id)) refreshInBackground(row);
  void second.detailFor(row, 0);
}

/** A perfume's notes from the two sources' details, as its full answer and a batch answer give them. */
function notesFrom(id: number, perfume: Perfume | null, extra: second.SecondDetail | null): Notes | undefined {
  return mergeNotes(
    perfume?.notes ? { top: perfume.notes.top ?? [], heart: perfume.notes.heart ?? [], base: perfume.notes.base ?? [] } : undefined,
    extra, catalog.notesEstimated(id),
  );
}

/** A record of a batch answer: with `include=notes`, the perfume's notes, or `notesPending` while its details are still to be read. */
export interface BatchItem extends Item {
  notes?: Notes;
  notesPending?: true;
}

/**
 * At most this many perfumes are read ahead for batch answers at a time, however many calls come: the rest come with
 * later calls. Reading ahead is background work within the sources' budgets, and a burst of it would queue in front
 * of people waiting. A perfume whose reading failed after asking (its page is gone, the source did not answer) is
 * not read ahead again for this long; one the budget or a pause held back is read at the next call.
 */
const BATCH_READ_AHEAD = 3;
const READ_AHEAD_AGAIN_MS = 15 * 60 * 1000;
const readingAhead = new Map<number, Promise<void>>();
const readAheadFailedAt = new Map<number, number>();

/** For tests: forget which readings ahead failed. */
export function forgetReadAhead(): void {
  readAheadFailedAt.clear();
}

/** For tests: resolves once no perfume page is being read, ahead or otherwise. */
export async function detailsIdle(): Promise<void> {
  while (detailLoads.size > 0 || readingAhead.size > 0) {
    await Promise.allSettled([...[...detailLoads.values()].map((under): Promise<unknown> => under.load), ...readingAhead.values()]);
  }
}

/**
 * Basic records for several ids, in the order given (unknown ids left out). With `withNotes`, each perfume's notes
 * from its stored details, the same notes its full answer gives, and no request made while the caller waits. A
 * perfume whose details have not been read yet has `notesPending` and no notes; a few are read in the background
 * at a time, so asking again later finds them. `pending`: whether any is.
 */
export function batch(ids: number[], baseUrl: string, withNotes: boolean): { items: BatchItem[]; pending: boolean } {
  const rows = catalog.getByIds(ids);
  if (!withNotes) return { items: rows.map((row) => toItem(row, baseUrl)), pending: false };
  const now = Date.now();
  // Only a source that can be asked in the background now is read from: a perfume waiting for one that cannot (it
  // rests, or its background share is used up) takes no place from the ones after it, and starts no reading a
  // person's request for the same perfume would join and fail with
  const askable = new Map<'first' | 'second', boolean>();
  const canAsk = (from: 'first' | 'second') => {
    if (!askable.has(from)) askable.set(from, from === 'first' ? now >= pagesOffUntil && firstSource.budgetLeft('background') : second.upstream.budgetLeft('background'));
    return askable.get(from)!;
  };
  const items = rows.map((row): BatchItem => {
    const item: BatchItem = toItem(row, baseUrl);
    const known = storedNotes(row);
    if (known !== 'first' && known !== 'second') {
      if (known) item.notes = known;
      return item;
    }
    item.notesPending = true;
    if (readingAhead.size < BATCH_READ_AHEAD && !readingAhead.has(row.id) && !detailLoads.has(row.id)
      && now - (readAheadFailedAt.get(row.id) ?? -Infinity) >= READ_AHEAD_AGAIN_MS && canAsk(known)) readAhead(row, known);
    return item;
  });
  if (readAheadFailedAt.size > 5000) for (const [id, at] of readAheadFailedAt) if (now - at >= READ_AHEAD_AGAIN_MS) readAheadFailedAt.delete(id);
  return { items, pending: items.some((item) => item.notesPending) };
}

/** Read in the background the one source a perfume's notes wait for. */
function readAhead(row: CatalogRow, from: 'first' | 'second'): void {
  const reading: Promise<unknown> = from === 'first' ? readDetail(row, 'background') : second.fetchDetail(row, 'background');
  const settled = reading.then(() => undefined, (err: unknown) => {
    // Nothing was asked (the budget, a pause), or the first source turned out to have no page: the next call goes on
    if (err instanceof SourceBusyError || err instanceof NotAtFirstSource) return;
    readAheadFailedAt.set(row.id, Date.now());
    logger.warn(`Reading ahead the details of ${row.id} failed: ${(err as Error).message}`);
  }).finally(() => readingAhead.delete(row.id));
  readingAhead.set(row.id, settled);
}

/**
 * A perfume's notes from stored details only, decided as its full answer decides them: undefined when the sources
 * list none; while its details are still to be read, which source they wait for.
 */
function storedNotes(row: CatalogRow): Notes | undefined | 'first' | 'second' {
  const cached = row.path ? database.getPerfumeByUrlAnyAge(perfumeUrl(row.path)) : null;
  const extra = second.knownDetail(row.id);
  if (cached) return notesFrom(row.id, cached.perfume, extra);
  // The first source has no page for it: the second source's details are the whole answer, once they are read or
  // when it has none
  if (row.path || !catalog.missingAtFirst(row.id)) return 'first';
  return extra || second.storedDetail(row.id) || second.linked(row.id) === null ? notesFrom(row.id, null, extra) : 'second';
}

/** Full details for a catalog id: served from storage, refreshed in the background when old. */
export async function detail(id: number, baseUrl: string): Promise<Detail> {
  let row = catalog.getById(id);
  if (!row) throw new NotFoundError(`Perfume ${id}`);

  const cached = row.path ? database.getPerfumeByUrlAnyAge(perfumeUrl(row.path)) : null;
  let perfume: Perfume | null = null;
  let absent = false;
  if (cached && catalog.getSimilar(id)) {
    perfume = cached.perfume;
    if (cached.ageSeconds > DETAIL_FRESH_SECONDS) refreshInBackground(row);
  } else {
    try {
      perfume = await readDetail(row, 'waiting');
      row = catalog.getById(id)!;
    } catch (err) {
      // The first source cannot be asked now, or does not have this perfume: the second may
      if (err instanceof NotAtFirstSource) absent = true;
      else if (!(err instanceof SourceBusyError)) throw err;
    }
  }

  // Second source: stored data at once; a first lookup may wait briefly, then arrives on a later call.
  // With nothing from the first source it is all there is, and worth a longer wait
  const extra = await second.detailFor(row, perfume ? SECOND_WAIT_MS : SECOND_ALONE_WAIT_MS);
  if (!perfume) {
    // Nothing yet: "try again later", unless the first source has no such perfume and the
    // second has been read or has none either (then what the catalog entry says is all there is)
    if (!extra && !(absent && (second.storedDetail(id) || second.linked(id) === null))) throw new SourceBusyError();
    perfume = { name: row.name, brand: row.brand, url: row.path ? perfumeUrl(row.path) : '' } as Perfume;
  }

  const out: Detail = { ...toItem(row, baseUrl), similar: [] };
  if (!out.gender && extra?.gender) out.gender = extra.gender;
  if (out.imageStatus !== 'none') {
    out.imageLarge = imageLink(row, baseUrl, 'large', out.imageStatus);
    out.imageXl = imageLink(row, baseUrl, 'xl', out.imageStatus);
    out.imageTrimmedLarge = imageLink(row, baseUrl, 'large', out.imageStatus, undefined, true);
    out.imageTrimmedXl = imageLink(row, baseUrl, 'xl', out.imageStatus, undefined, true);
  }
  if (perfume.concentration) out.concentration = perfume.concentration;
  if (perfume.description) out.description = perfume.description;
  const perfumer = mergePerfumers(perfume.perfumer, extra?.perfumers);
  if (perfumer) out.perfumer = perfumer;
  const notes = notesFrom(id, perfume, extra);
  if (notes) out.notes = notes;
  const accords = mergeAccords(perfume.accords, extra?.accords);
  if (accords.length) out.accords = accords;
  if (perfume.longevity) out.longevity = perfume.longevity;
  if (perfume.sillage) out.sillage = perfume.sillage;
  if (perfume.bottleRating) out.bottle = perfume.bottleRating;
  if (perfume.priceValue) out.value = perfume.priceValue;
  if (perfume.rank) out.rank = { position: perfume.rank, ...(perfume.rankCategory ? { category: perfume.rankCategory } : {}) };
  if (perfume.productionStatus && perfume.productionStatus !== 'unknown') out.status = perfume.productionStatus;
  out.similar = (catalog.getSimilar(id) ?? []).flatMap(({ id: sid, similarity }) => {
    const r = catalog.getById(sid);
    return r ? [{ ...toItem(r, baseUrl), ...(similarity !== undefined ? { similarity } : {}) }] : [];
  });
  return out;
}

// ---------- prices ----------

/** The markets there is a way to (this server's own view is always one) */
const openMarkets = (): Market[] => MARKETS.filter((market) => routeTo(market) !== null);
/**
 * How each market's shop prices can be asked right now, for /health: `open` (they are
 * read as they are asked for), or `resting` (not for the moment: the source refused, the
 * way to it failed a moment ago, or this server's own perfume pages rest after fake ones).
 * While a market rests, answers that need it are not final; what is stored is answered.
 */
export function priceMarkets(): Partial<Record<Market, 'open' | 'resting'>> {
  return Object.fromEntries(openMarkets().map((market) => {
    return [market, restingFor(market) > 0 ? 'resting' : 'open'];
  }));
}

/** For how many more seconds a market's offers cannot be read at all: its way pauses, or this server's own perfume pages rest */
const restingFor = (market: Market): number => Math.max(
  routeTo(market)!.pausedFor(),
  market === HOME_MARKET ? Math.ceil((pagesOffUntil - Date.now()) / 1000) : 0,
  0,
);

/** For tests: forget the readings that wait, and the look set for them. */
export function forgetQueuedOffers(): void {
  offerQueue.clear();
  searchQueue.clear();
}

/** Resolves once no queued reading or search is being made (readings.idle) */
export async function offersIdle(): Promise<void> {
  await Promise.all([offerQueue.idle(), searchQueue.idle()]);
}

/** How many readings of prices wait as background work (shop lists and web searches), for /health */
export const offersQueued = (): number => offerQueue.size() + searchQueue.size();

/**
 * Whether prices are also looked for on the web, for perfumes no shop list carries, for
 * /health: `open`, `resting` (the search refused or could not be reached a moment ago, or
 * its budget is used up), or undefined where no such search is set up.
 */
export function priceSearch(): 'open' | 'resting' | undefined {
  return webPrices.open() ? (webPrices.waitFor() > 0 ? 'resting' : 'open') : undefined;
}

/**
 * Once, at the first start with markets: what was stored before becomes the home
 * market's (prices.takeOver).
 */
export function takeOverOldOffers(): void {
  const taken = priceBook.takeOver(HOME_MARKET, (id) => {
    const row = catalog.getById(id);
    return row ? soldAs(row) : null;
  });
  if (taken > 0) logger.info(`Shop prices of ${taken} perfumes, stored before there were markets, are now the ${HOME_MARKET} market's`);
}

/** A perfume as shops sell it: house and name, and its version, by which another product among its offers is told */
const soldAs = (row: CatalogRow): priceBook.Sold => ({ house: row.brand, name: row.name, version: row.variant });
const offerKey = (id: number, market: Market) => `${market}:${id}`;

const offerLoads = new Map<string, Promise<void>>();

/**
 * Read what one market's shops ask for a perfume, from the first source, and store it: an
 * empty list when no shop offers it, or when the first source has no page for it. Offers
 * whose main photo belongs to another perfume are asked for once more, as a perfume
 * page is; when they still are, none are kept. Nor are offers of another market than the
 * one asked for: the page was then not answered from where it was asked.
 */
async function readOffers(entry: CatalogRow, market: Market, urgency: Urgency): Promise<void> {
  const way = routeTo(market);
  if (!way) throw new Error(`no way to the ${market} shops is set`);
  // Before anything is asked: a way that cannot be asked now costs no request (finding a
  // perfume's page is one, from here)
  if (!way.budgetLeft(urgency)) throw new SourceBusyError();
  // This server's own perfume pages rest after fake ones, and an offers page is one. A way
  // through another country leaves from another address. (Finding a perfume's page the
  // first time is a search, from here; searches were never answered with fakes.)
  if (market === HOME_MARKET && Date.now() < pagesOffUntil) throw new SourceBusyError();
  let path: string;
  try {
    path = await resolvePath(entry, urgency);
  } catch (err) {
    if (!(err instanceof NotAtFirstSource)) throw err;
    priceBook.store(entry.id, [], market);
    return;
  }
  // Finding its page may have given the entry the first source's name for it
  const row = catalog.getById(entry.id) ?? entry;
  const url = priceBook.offersUrl(perfumeUrl(path));
  const extractor = new HtmlExtractor();
  const read = async () => {
    const html = await fetchHtml(url, priceBook.OFFERS_MARK, urgency, way);
    const $ = cheerio.load(html);
    return {
      offers: priceBook.parseOffers(html, market),
      imageUrl: extractor.extractMainImage($, url),
      rating: extractor.extractAllRatings($).scent,
    };
  };
  let page = await read();
  if (!ownPage(page, path, row)) page = await read();
  if (!ownPage(page, path, row)) {
    logger.warn(`Perfume ${row.id} (${path}): the ${market} offers on its page are another perfume's; none kept`);
    priceBook.storeUnread(row.id, market);
    return;
  }
  const offers = page.offers;
  const currency = priceBook.mainCurrency(offers);
  if (currency && currency !== marketCurrency(market)) {
    logger.warn(`Perfume ${row.id} (${path}): asked for the ${market} shops, answered with prices in ${currency}; none kept`);
    priceBook.storeUnread(row.id, market);
    return;
  }
  priceBook.store(row.id, priceBook.ownOffers(offers, soldAs(row)), market);
}

/**
 * One reading per perfume and market at a time. Rejects only when the source cannot be
 * asked now, or the database cannot be written now (nothing can then be remembered
 * either); any other failure is remembered, so the page is not asked for again on every
 * request.
 */
function loadOffers(row: CatalogRow, market: Market, urgency: Urgency): Promise<void> {
  const key = offerKey(row.id, market);
  let load = offerLoads.get(key);
  if (!load) {
    load = readOffers(row, market, urgency)
      .catch((err) => {
        if (err instanceof SourceBusyError || catalog.databaseBusy(err)) throw err;
        logger.warn(`The ${market} offers of perfume ${row.id} could not be read: ${(err as Error).message}`);
        priceBook.storeUnread(row.id, market);
      })
      .finally(() => offerLoads.delete(key));
    offerLoads.set(key, load);
  }
  return load;
}

/**
 * Perfumes whose offers are to be read as background work, market by market (readings.ts),
 * inside the share of requests kept for background work. What cannot be asked now (a pace
 * limit reached, a way resting) stays queued for the next look, a minute on; the other
 * market's are still read. A reading that was made meanwhile is not made again.
 */
const offerQueue = new ReadingQueue<Market>(MARKETS, {
  what: 'shop offers',
  max: 1000,
  retryMs: 60 * 1000,
  read: async (id, market) => {
    const row = catalog.getById(id);
    const stored = row ? priceBook.held(id, market) : null;
    if (row && (!stored || stored.due)) await loadOffers(row, market, 'background');
  },
  // A locked database stops every reading alike: the pass ends, and the look tries again
  halts: catalog.databaseBusy,
});

// ---------- prices found by a web search ----------

/** Whether a text (the product as a shop's page names it) names this perfume before any other the catalog knows */
function namesIt(text: string, id: number): boolean {
  const first = rankLocal(text, 'match', 1)[0];
  return !!first && first.row.id === id && !first.houseOnly;
}

/**
 * Look for a perfume's prices in a market on the web (webPrices.ts) and store what holds:
 * an empty list only after readable records were refused or no page was nominated.
 * Unread pages count as failures. Rejects only when no search can be made now, or the
 * database cannot be written now; any other failure is remembered, and the search is
 * tried again after a day, then two, then four.
 */
async function searchOffers(row: CatalogRow, market: Market): Promise<void> {
  const sold = soldAs(row);
  try {
    const reading = await webPrices.search({ sold, market,
      names: (text) => namesIt(text, row.id),
      knowsHouse: (brand) => catalog.houseAtFirst(brand, true) !== null,
    });
    if (reading.status === 'unread') priceBook.storeUnread(row.id, market, 'search');
    else priceBook.store(row.id, reading.status === 'found' ? reading.offers : [], market, 'search');
    logger.info(`Web search for the ${market} price of perfume ${row.id}: ${reading.status} (${reading.report.discovered} pages, ${reading.report.unread} unread, ${reading.report.searches ?? '?'} searches, ${reading.report.tokens ?? '?'} tokens)`);
  } catch (err) {
    if (err instanceof SourceBusyError || catalog.databaseBusy(err)) throw err;
    logger.warn(`The web search for the ${market} price of perfume ${row.id} failed: ${webPrices.said(err)}`);
    priceBook.storeUnread(row.id, market, 'search');
  }
}

/**
 * Whether a perfume's price is still to be looked for on the web: no list gives a price
 * for its usual bottle. A search may wait for hours behind its budget, and a list may
 * come to carry the perfume meanwhile: then the money is not spent. (That no search of
 * the last month is stored is seen to before a search is queued, and a perfume waits in
 * the queue once: nothing else stores one meanwhile.)
 */
function toSearch(id: number): boolean {
  return !openMarkets().some((listed) => priceBook.givesPrice(priceBook.held(id, listed), undefined));
}

/**
 * Perfumes whose prices are to be looked for on the web, as background work: never while
 * a caller waits (a search takes up to a minute and a half). What cannot be searched now
 * (the budget used up, the search resting) stays queued for the next look, a minute on.
 * Only this queue makes searches, one at a time.
 */
const searchQueue = new ReadingQueue<Market>(MARKETS, {
  what: 'web prices',
  max: 200,
  retryMs: 60 * 1000,
  read: async (id, market) => {
    const row = catalog.getById(id);
    if (row && toSearch(id)) await searchOffers(row, market);
  },
  halts: catalog.databaseBusy,
});
/** A search that was just queued is worth asking about again this many seconds on: one took 7 to 32 when tried */
const SEARCH_SOON = 45;
/**
 * A search that can be made within this many seconds is worth an answer that is not
 * final. One that cannot (it failed and is tried again a day on, or every search rests
 * for hours) is made when its time comes, and "no price" stands until then: no caller is
 * kept waiting on a search that may not come.
 */
const SEARCH_PATIENCE = 10 * 60;

export interface PriceOptions {
  /** The bottle size the estimate is for; the usual bottle when left out */
  ml?: number;
  /** Currency of the answer; the one the shops ask in when left out */
  currency?: string;
  /** Whose shops to ask first; when left out, the currency decides (markets.marketOrder) */
  market?: Market;
}

/**
 * What a perfume costs (prices.ts), from one market's shops. Of the markets in the order
 * asked for (markets.marketOrder): the first whose shops list the perfume now with a
 * price for the size; else the first with such a price last seen (the shops list it no
 * longer); else the first that lists it at all. With no currency named the answer is in
 * the currency of the first market asked, whichever answers.
 *
 * A market answers once it is settled (prices.settled): its offers are stored (old ones
 * answer at once and are read again behind the answer), or a reading less than a week
 * old found none, or its page failed too often to wait for. One that is not settled is
 * read now when `wait`, otherwise as background work. A later market is read only once
 * every market before it is settled: no request is spent on it meanwhile, though what is
 * stored of it answers.
 *
 * `complete` is false while a market that could still change the answer is not settled,
 * or an amount could not be converted: the answer is then not the last word (the price
 * may be another market's, or missing), and worth asking for again, in `retryAfter`
 * seconds when that is known. So a price from the second market is final only when the
 * first has really been asked, however long the way to it is closed.
 */
export async function prices(id: number, options: PriceOptions, wait = true): Promise<{ prices: priceBook.Prices; complete: boolean; retryAfter?: number }> {
  const row = catalog.getById(id);
  if (!row) throw new NotFoundError(`Perfume ${id}`);
  // A currency is checked against the exchange rates, which are read now if they never were
  if (options.currency && !priceBook.rates()) await priceBook.refreshRates();
  const supported = priceBook.rates()?.perEuro;
  if (options.currency && supported && !(options.currency in supported)) {
    throw new ValidationError(`currency: not one of ${Object.keys(supported).sort().join(', ')}`);
  }
  const order = marketOrder(options.market, options.currency, openMarkets(), HOME_MARKET);
  type Pick = { market: Market; stored: priceBook.Held };
  let toCome = false;
  /** When to ask again, as far as anything says */
  let retryAfter: number | undefined;
  let listed: Pick | null = null, lastSeen: Pick | null = null, withoutPrice: Pick | null = null;
  for (const market of order) {
    let stored = priceBook.held(id, market);
    if (!toCome && (!stored || stored.due)) {
      if (stored?.offers?.length || !wait) offerQueue.add(id, market);
      else {
        // The source cannot be asked just now: the answer says so (not settled, below), and
        // the reading is made by itself once it can be
        await loadOffers(row, market, 'waiting').catch(() => offerQueue.add(id, market));
        stored = priceBook.held(id, market);
      }
    }
    if (!priceBook.settled(stored)) {
      // The first market that is waited for says when to ask again (the ones after it wait
      // for it): a reading that failed is tried again after a while, and a way that rests
      // is open again after a while. Asking sooner changes nothing; with neither, soon.
      if (!toCome) retryAfter = Math.max(stored?.retryIn ?? 0, restingFor(market)) || undefined;
      toCome = true;
    }
    if (!stored?.offers?.length) continue;
    if (!priceBook.givesPrice(stored, options.ml)) {
      withoutPrice ??= { market, stored };
    } else if (priceBook.listedNow(stored)) {
      listed = { market, stored };
      break;
    } else {
      lastSeen ??= { market, stored };
    }
  }
  // No shop list gives a price: what a web search found for the market asked first
  // answers (webPrices.ts), also while a list is being read again.
  let searched: Pick | null = null;
  if (!listed && !lastSeen && webPrices.open()) {
    const market = order[0];
    const found = priceBook.held(id, market, 'search');
    if (found?.offers?.length && priceBook.givesPrice(found, options.ml)) searched = { market, stored: found };
    // A search is made only once every list has been asked (it costs money, and a list
    // may yet give the price), and it is never waited for. While one can be made within
    // minutes, the answer is not final.
    if (!toCome) {
      const before = !found || found.due ? searchQueue.add(id, market) : null;
      const wait = Math.max(found?.retryIn ?? 0, webPrices.waitFor());
      // "Not final" promises that asking again soon is worth it: only for a search that is
      // in the line, with no more before it than can be made in ten minutes
      if (!priceBook.settled(found) && before !== null && before < webPrices.PER_TEN_MINUTES && wait <= SEARCH_PATIENCE) {
        toCome = true;
        retryAfter = Math.max(wait, SEARCH_SOON * (before + 1));
      }
    }
  }
  const from = listed ?? lastSeen ?? searched ?? withoutPrice;
  const stored = from?.stored ?? null;
  // No currency named: that of the first market asked, whichever answers (a caller from
  // before there were markets reads dollars, and must not be handed euros as such)
  const currency = options.currency ?? (from ? marketCurrency(order[0]) : undefined);
  if (priceBook.needsRates(stored, currency) && !priceBook.rates()) await priceBook.refreshRates();
  const table = priceBook.rates();
  if (!table && priceBook.needsRates(stored, currency)) {
    if (options.currency) throw new SourceBusyError('Exchange rates cannot be read right now; try again later, or leave out `currency`');
    // Prices there are, and no rate to give them in the currency of the answer: not "no price"
    toCome = true;
  }
  const via: priceBook.Via = from !== null && from === searched ? 'search' : 'list';
  return { prices: priceBook.answer(id, stored, { ml: options.ml, currency }, table, from?.market, via), complete: !toCome, ...(toCome && retryAfter ? { retryAfter } : {}) };
}

/**
 * Prices of several perfumes at once (a shelf), in the order given; unknown ids are left
 * out. Nothing is waited for: a perfume whose offers are still to be read is `pending`,
 * and they are read as background work.
 */
export async function pricesOf(items: Array<{ id: number; ml?: number }>, currency?: string, market?: Market): Promise<Array<priceBook.Prices & { pending?: true }>> {
  return (await shelf(items, currency, market)).prices;
}

/**
 * `pricesOf`, with when the shelf is worth asking for again: as soon as any of what is
 * still to be read can be there. Undefined when everything is final, or nothing says when.
 */
export async function shelf(items: Array<{ id: number; ml?: number }>, currency?: string, market?: Market): Promise<{ prices: Array<priceBook.Prices & { pending?: true }>; retryAfter?: number }> {
  const out: Array<priceBook.Prices & { pending?: true }> = [];
  /** The soonest time any pending answer names; 0 once one names none (it can be there at any moment) */
  let soonest: number | undefined;
  for (const item of items) {
    if (!catalog.getById(item.id)) continue;
    const found = await prices(item.id, { ml: item.ml, currency, market }, false);
    out.push(found.complete ? found.prices : { ...found.prices, pending: true });
    if (!found.complete) soonest = Math.min(soonest ?? Infinity, found.retryAfter ?? 0);
  }
  return { prices: out, ...(soonest ? { retryAfter: soonest } : {}) };
}

const LIST_FRESH_SECONDS = 12 * 60 * 60;
const listRefreshing = new Set<string>();

/** Lists (brands, rankings): stored permanently, refreshed in the background when old. */
async function cachedList(key: string, load: (urgency: Urgency) => Promise<ListingItem[]>, urgency: Urgency = 'waiting'): Promise<CatalogRow[]> {
  const refresh = async (how: Urgency) => {
    const rows = catalog.upsertItems(await load(how));
    if (rows.length > 0) catalog.setList(key, rows.map((r) => r.id));
    return rows;
  };
  const hit = catalog.getList(key);
  if (hit && hit.ids.length > 0) {
    if (hit.ageSeconds > LIST_FRESH_SECONDS && !listRefreshing.has(key)) {
      listRefreshing.add(key);
      refresh('background').catch((err) => { if (!(err instanceof SourceBusyError)) logger.warn(`List refresh ${key} failed: ${(err as Error).message}`); })
        .finally(() => listRefreshing.delete(key));
    }
    return hit.ids.map((i) => catalog.getById(i)!).filter(Boolean);
  }
  return refresh(urgency);
}

export function brand(name: string, page: number): Promise<CatalogRow[]> {
  // The house's page address, when the catalog knows it: it cannot always be told from the name
  return cachedList(`brand:${normalizeText(name)}:${page}`, (urgency) => brandSource(name, page, urgency, catalog.houseAtFirst(name, true)?.slug));
}

export function rankings(category: string, page: number, production: string, edition: string, urgency: Urgency = 'waiting'): Promise<CatalogRow[]> {
  return cachedList(`rank:${category}:${page}:${production}:${edition}`, (how) => rankingSource(category, page, production, edition, how), urgency);
}

export { opaqueBounds };
export type { ImageSize };
/** `version` is the cut-out's render time (the `t` in its URL); a re-render changes it. */
export interface ImageResult { body: Buffer; type: string; final: boolean; version?: number }

type PhotoSource = 'first' | 'second';
interface Original { body: Buffer; source: PhotoSource }
const originals = new Map<number, Promise<Original | null>>();
const MAX_PHOTO_BYTES = 25 * 1024 * 1024;

const MAX_DOWNLOADS = 3;
let downloading = 0;
const downloadQueue: Array<() => void> = [];

/**
 * Download a photo, a few at a time however many images are asked for at once, and only
 * from the host it was asked from (a redirect elsewhere is refused).
 */
async function download(url: string): Promise<Buffer | null> {
  if (downloading >= MAX_DOWNLOADS) await new Promise<void>((resolve) => downloadQueue.push(resolve));
  downloading++;
  try {
    const res = await fetch(url, { signal: AbortSignal.timeout(20000) });
    if (!res.ok || new URL(res.url).host !== new URL(url).host) return null;
    if (!(res.headers.get('content-type') ?? '').startsWith('image/')) return null;
    if (Number(res.headers.get('content-length') ?? 0) > MAX_PHOTO_BYTES) return null;
    const body = Buffer.from(await res.arrayBuffer());
    return body.length > 0 && body.length <= MAX_PHOTO_BYTES ? body : null;
  } catch {
    return null;
  } finally {
    downloading--;
    downloadQueue.shift()?.();
  }
}

/**
 * The better of the two sources' photos for a perfume. The choice is made once per link
 * (both photos are measured) and stored; without a link, the first source's photo is used,
 * and a perfume the first source has no photo of is shown with the second's.
 * A photo that does not download never decides anything: the other one is used for now
 * and the choice stays open (tried again a day later), so a cut-out is never re-rendered
 * over and over because of a file that is gone.
 */
async function pickPhoto(row: CatalogRow): Promise<Original | null> {
  const first = async (): Promise<Original | null> => {
    // Never another perfume's bottle: an address stored before photos were checked may be one
    if (!row.image || photoBelongs(row.image, row) === 'no') return null;
    const body = await download(imageUrl(row.image, 1200));
    return body ? { body, source: 'first' } : null;
  };
  // null: did not download (tried again later); 'none': the source's "coming soon" graphic,
  // which is no photo (and is remembered as such, see second.setNoPhoto)
  const secondPhoto = async (sid: number): Promise<Buffer | 'none' | null> => {
    const body = await download(second.photoUrl(sid));
    if (!body) return null;
    const none = await isPlaceholder(body).catch(() => false);
    second.setNoPhoto(row.id, none);
    return none ? 'none' : body;
  };
  let link = second.linked(row.id);
  // Link now when the brand listing is already stored (no request to the source needed)
  if (link === undefined && !second.linkNeedsRequest(row)) link = await second.link(row, 'background').catch(() => undefined);
  if (!link) return first();
  if (link.photo === false) return first();
  if (link.photo === true) {
    const body = await secondPhoto(link.sid);
    if (body instanceof Buffer) return { body, source: 'second' };
    second.setPhotoChoice(row.id, body === 'none' ? false : null);
    return first();
  }
  const [a, b] = await Promise.all([first(), secondPhoto(link.sid)]);
  if (b === 'none') {
    // No second photo: the first is the one, when there is one
    if (a) second.setPhotoChoice(row.id, false);
    return a;
  }
  if (!a || !b) {
    // A photo did not download: tried again a day later. A perfume found through the search has
    // no first photo yet, which is no try: the choice is made once that photo comes
    if (row.image) second.setPhotoChoice(row.id, null);
    return a ?? (b ? { body: b, source: 'second' } : null);
  }
  const [statsA, statsB] = await Promise.all([photoStats(a.body).catch(() => null), photoStats(b).catch(() => null)]);
  const useSecond = !!statsA && !!statsB && secondPhotoIsBetter(statsA, statsB, IMAGE_SIZES.xl);
  second.setPhotoChoice(row.id, useSecond);
  return useSecond ? { body: b, source: 'second' } : a;
}

/**
 * Download the source photo once (shared by the quick and AI paths). A failure is kept
 * too, for a while: a photo that is gone must not be asked for again on every view.
 */
function original(id: number): Promise<Original | null> {
  let task = originals.get(id);
  if (!task) {
    const fresh: Promise<Original | null> = (async () => {
      const row = catalog.getById(id);
      return row ? pickPhoto(row) : null;
    })();
    task = fresh;
    originals.set(id, fresh);
    const forget = () => { if (originals.get(id) === fresh) originals.delete(id); };
    fresh.then((result) => { setTimeout(forget, result ? 120000 : IDLE_PAUSE_MS).unref(); }, forget);
  }
  return task;
}


/** Bump to make clients and caches fetch freshly rendered images. */
export const IMAGE_VERSION = 7;

/**
 * Cut out the product with the AI model and encode both sizes as WebP.
 * Returns null when a white-background image could not be cut out (no model).
 */
async function renderImage(source: Buffer): Promise<{ sizes: Record<ImageSize, Buffer>; bounds: catalog.ImageBounds | null; aspect: number | null } | null> {
  const max = IMAGE_SIZES.xl;
  const { data, info } = await sharp(source)
    .resize(max, max, { fit: 'inside', withoutEnlargement: true })
    .ensureAlpha()
    .raw()
    .toBuffer({ resolveWithObject: true });
  let rgba = data;
  // BRIA handles any background; the lighter models only cut out white studio shots
  if (!maskNeedsRefine() || whiteBorderRatio(data, info.width, info.height) >= 0.5) {
    const alpha = await matteInWorker(source, info.width, info.height);
    if (!alpha) return null;
    // BRIA's mask is used as it is, apart from the repair of clear glass (glassSeal.ts)
    const mask = maskNeedsRefine() ? refineMatte(alpha, info.width, info.height, data) : await sealInWorker(alpha, info.width, info.height, data);
    if (!mask) return null;
    rgba = withAlpha(data, mask);
  }
  const bounds = opaqueBounds(rgba, info.width, info.height);
  return { sizes: await encode(rgba, info.width, info.height), bounds, aspect: aspectOf(bounds, info.width, info.height) };
}

const PRIORITY = { viewed: 2, prefetch: 1, upgrade: 0, idle: -1 } as const;

/**
 * Identifies how a cut-out was made: the model plus the post-processing applied to its mask.
 * Stored cut-outs made another way get re-rendered.
 */
function renderId(): string {
  return maskNeedsRefine() ? modelId() : `${modelId()}+glass3`;
}

/**
 * The recipe before this one. Nearly all of its cut-outs come out the same today, so they
 * stay current until each has been checked against its photo (recheckGlass).
 */
const EARLIER_RECIPE = `${modelId()}+glass2`;
/** A cut-out that the check found would come out differently: rendered again when its turn comes. */
const STALE = STALE_MODEL;

/**
 * A stored cut-out that should be made again: by a different model or recipe (e.g. the
 * retired INT8 build), or from the other source's photo now that it was chosen. Never one
 * that was put in by hand (pinned.ts): that one stays until it is unpinned.
 */
function outdated(id: number): boolean {
  const meta = catalog.getImageMeta(id);
  if (!meta || meta.pinned) return false;
  if (meta.model !== renderId() && meta.model !== EARLIER_RECIPE) return true;
  // Only a made choice counts: while it is open, the cut-out stays as it is
  const choice = second.linked(id)?.photo;
  return choice !== null && choice !== undefined && choice !== (meta.source === 'second');
}
let draining = false;
let restUntil = 0;

/** Queue the background removal for an image (persisted, survives restarts). */
function enqueueImage(id: number, priority: keyof typeof PRIORITY): void {
  if (catalog.hasFinalImage(id, IMAGE_SIZES.small) && !outdated(id)) return;
  catalog.enqueueImageJob(id, PRIORITY[priority]);
  void drainImages();
}

/**
 * Next image to cut out. When nothing is requested, the most popular perfumes without a
 * cut-out are queued, so a perfume someone adds later usually has its image ready.
 */
function nextJob(): number | null {
  const id = catalog.nextImageJob();
  if (id !== null) return id;
  // Not right after a failure: with the photo host or the model down, every job would only fail
  if (Date.now() < idleAfter) return null;
  return catalog.enqueueUnrendered(10, PRIORITY.idle) > 0 ? catalog.nextImageJob() : null;
}
let idleAfter = 0;
const IDLE_PAUSE_MS = 10 * 60 * 1000;
/** After the model gave no mask (it is missing, or its worker died): the queue rests this long. */
const NO_MASK_PAUSE_MS = 60 * 1000;

/** Process queued images one at a time in the low-priority worker. */
export async function drainImages(): Promise<void> {
  if (draining || Date.now() < restUntil) return;
  draining = true;
  try {
    for (let id = nextJob(); id !== null; id = nextJob()) {
      try {
        if (catalog.hasFinalImage(id, IMAGE_SIZES.small) && !outdated(id)) {
          catalog.finishImageJob(id);
          continue;
        }
        const source = await original(id);
        if (!source) {
          // No photo (the download failed, or the perfume has none). The job gives up at
          // once, since another try right away would get the same answer, and stays in the
          // queue so nothing queues it again; it gets new tries when asked for an hour later
          idleAfter = Date.now() + IDLE_PAUSE_MS;
          catalog.failImageJob(id, true);
          continue;
        }
        const rendered = await renderImage(source.body);
        if (!rendered) {
          // No mask: one failed try for this image, then the whole queue rests, so an
          // outage of the model does not use up every queued image's tries
          idleAfter = Date.now() + IDLE_PAUSE_MS;
          restUntil = Date.now() + NO_MASK_PAUSE_MS;
          catalog.failImageJob(id);
          setTimeout(() => void drainImages(), NO_MASK_PAUSE_MS + 50).unref();
          return;
        }
        for (const [name, w] of Object.entries(IMAGE_SIZES) as Array<[ImageSize, number]>) {
          catalog.setImage(id, w, 'image/webp', rendered.sizes[name]);
        }
        catalog.setImageMeta(id, rendered.bounds, renderId(), source.source, rendered.aspect);
        catalog.finishImageJob(id);
      } catch (err) {
        logger.warn(`Image ${id} failed: ${(err as Error).message}`);
        catalog.failImageJob(id);
      }
    }
  } finally {
    draining = false;
  }
}

/**
 * One-time cleanup: images stored before every background was cut out (grey or
 * coloured studio backgrounds) have no transparency; drop them so they re-render.
 */
async function purgeUncutImages(): Promise<number> {
  let purged = 0;
  for (const id of catalog.finalImageIds(IMAGE_SIZES.small)) {
    const img = catalog.getImage(id, IMAGE_SIZES.small);
    if (!img) continue;
    const { channels, isOpaque } = await sharp(img.data).stats();
    if (isOpaque || (channels[3] && channels[3].min === 255)) {
      catalog.deleteFinalImages(id);
      purged++;
    }
  }
  if (purged) logger.info(`Re-rendering ${purged} images that kept their background`);
  return purged;
}

/** Queue images for items about to be shown, behind images people are viewing. */
export function prefetchImages(ids: number[]): void {
  for (const id of ids) enqueueImage(id, 'prefetch');
}

/** Whether an image request for this id and size is answered from storage (no download, nothing queued). */
export function imageStored(id: number, size: ImageSize): boolean {
  const width = IMAGE_SIZES[size];
  if (catalog.hasFinalImage(id, width)) return !outdated(id);
  return catalog.getPlainImage(id, width) !== null && catalog.imageJobQueued(id);
}

/**
 * Image for a catalog id, never waiting for the model: the final cut-out when it
 * is stored, otherwise the plain product photo (and the cut-out is queued).
 */
export async function image(id: number, size: ImageSize): Promise<ImageResult | null> {
  const width = IMAGE_SIZES[size];
  const stored = catalog.getImage(id, width);
  if (stored) {
    // Keep serving an older model's cut-out, but move its re-render up the queue
    if (outdated(id)) enqueueImage(id, 'viewed');
    return { body: stored.data, type: stored.type, final: true, version: renderEpoch(catalog.getImageMeta(id)?.renderedAt) ?? undefined };
  }
  const row = catalog.getById(id);
  if (!row || !hasPhoto(row)) return null;

  // Rendered before the xl size existed: build it from the original and the stored cut-out's mask
  if (size === 'xl' && catalog.hasFinalImage(id, IMAGE_SIZES.large) && !outdated(id)) {
    const xl = await xlFromStoredMask(id);
    if (xl) return { body: xl, type: 'image/webp', final: true };
  }

  enqueueImage(id, 'viewed');
  const plain = catalog.getPlainImage(id, width);
  if (plain) return { body: plain, type: 'image/webp', final: false };
  const source = await original(id);
  if (!source) return null;
  const { data, info } = await sharp(source.body)
    .resize(IMAGE_SIZES.xl, IMAGE_SIZES.xl, { fit: 'inside', withoutEnlargement: true })
    .ensureAlpha().raw().toBuffer({ resolveWithObject: true });
  const encoded = await encode(data, info.width, info.height);
  for (const [name, w] of Object.entries(IMAGE_SIZES) as Array<[ImageSize, number]>) catalog.setPlainImage(id, w, encoded[name]);
  return { body: encoded[size], type: 'image/webp', final: false };
}

/**
 * An image in the size, crop and format the URL asks for (imageVariant.ts), made from the
 * largest stored cut-out; while that is not ready, from the plain photo. Never waits for
 * the model, and starts nothing a plain image request would not start.
 */
export async function imageVariant(id: number, variant: Variant): Promise<ImageResult | null> {
  const source = await variantSource(id);
  if (!source) return null;
  const type = CONTENT_TYPES[variant.format];
  const key = variantCacheKey(id, source, variant);
  const known = remembered(key);
  if (known) return { body: known, type, final: source.final, version: source.version };
  // The same image asked for twice at once is made once
  let making = variantsInTheMaking.get(key);
  if (!making) {
    making = (async () => {
      let box: catalog.ImageBounds | null = null;
      if (variant.trim) {
        box = source.final ? catalog.getImageMeta(id)?.bounds ?? null : await photoBox(source.body);
        if (!box && source.final) {
          // Rendered before boxes were recorded: measure it
          const { data, info } = await sharp(source.body).ensureAlpha().raw().toBuffer({ resolveWithObject: true });
          box = opaqueBounds(data, info.width, info.height);
        }
      }
      const body = await renderVariant(source.body, variant, box);
      // A plain photo is replaced by the cut-out within seconds to minutes: not worth keeping
      if (source.final) remember(key, body);
      return body;
    })().finally(() => variantsInTheMaking.delete(key));
    variantsInTheMaking.set(key, making);
  }
  return { body: await making, type, final: source.final, version: source.version };
}

const variantsInTheMaking = new Map<string, Promise<Buffer>>();

/** The largest stored cut-out; while there is none, the plain photo (which starts what any image request starts). */
async function variantSource(id: number): Promise<ImageResult | null> {
  const stored = catalog.getImage(id, IMAGE_SIZES.xl) ?? catalog.getImage(id, IMAGE_SIZES.large) ?? catalog.getImage(id, IMAGE_SIZES.small);
  if (!stored) return image(id, 'xl');
  if (outdated(id)) enqueueImage(id, 'viewed');
  return { body: stored.data, type: stored.type, final: true, version: renderEpoch(catalog.getImageMeta(id)?.renderedAt) ?? undefined };
}

const variantCacheKey = (id: number, source: ImageResult, variant: Variant) => `${id}:${source.final ? source.version ?? 'final' : 'plain'}:${variantKey(variant)}`;

/** Whether this variant is answered from memory: nothing to compute. */
export function imageVariantReady(id: number, variant: Variant): boolean {
  if (!catalog.hasFinalImage(id, IMAGE_SIZES.small)) return false;
  const version = renderEpoch(catalog.getImageMeta(id)?.renderedAt) ?? 'final';
  return remembered(`${id}:${version}:${variantKey(variant)}`) !== null;
}

async function xlFromStoredMask(id: number): Promise<Buffer | null> {
  const large = catalog.getImage(id, IMAGE_SIZES.large);
  const source = await original(id);
  // The stored mask only fits the photo it was made from
  if (!large || !source || (source.source === 'second') !== (catalog.getImageMeta(id)?.source === 'second')) return null;
  const { data, info } = await sharp(source.body)
    .resize(IMAGE_SIZES.xl, IMAGE_SIZES.xl, { fit: 'inside', withoutEnlargement: true })
    .ensureAlpha().raw().toBuffer({ resolveWithObject: true });
  const alpha = await sharp(large.data).ensureAlpha().extractChannel(3)
    .resize(info.width, info.height, { fit: 'fill', kernel: 'lanczos3' }).raw().toBuffer();
  const body = await sharp(withAlpha(data, alpha), { raw: { width: info.width, height: info.height, channels: 4 } })
    .webp({ quality: 85, alphaQuality: 95, effort: 5 }).toBuffer();
  catalog.setImage(id, IMAGE_SIZES.xl, 'image/webp', body);
  return body;
}

/** Record the trimmed image's proportions for cut-outs rendered before they were. */
export async function backfillImageAspect(): Promise<void> {
  for (const id of catalog.imagesWithoutAspect()) {
    const img = catalog.getImage(id, IMAGE_SIZES.small) ?? catalog.getImage(id, IMAGE_SIZES.large);
    const bounds = catalog.getImageMeta(id)?.bounds;
    if (!img || !bounds) continue;
    // One unreadable image must not stop the rest
    const size = await sharp(img.data).metadata().catch(() => null);
    const aspect = size?.width && size.height ? aspectOf(bounds, size.width, size.height) : null;
    if (aspect) catalog.setImageAspect(id, aspect);
  }
}

/** Measure opaque bounds for images rendered before bounds were recorded. */
async function backfillImageMeta(): Promise<void> {
  for (const id of catalog.finalImageIdsWithoutMeta(IMAGE_SIZES.large)) {
    const img = catalog.getImage(id, IMAGE_SIZES.large);
    if (!img) continue;
    const { data, info } = await sharp(img.data).ensureAlpha().raw().toBuffer({ resolveWithObject: true });
    catalog.setImageBounds(id, opaqueBounds(data, info.width, info.height), catalog.imageRenderedAt(id) ?? new Date().toISOString().slice(0, 19).replace('T', ' '));
  }
}

/**
 * One-time (28 Nov): cut-outs rendered by the retired INT8 build (from its deploy at
 * 00:54 UTC) notched clear-glass edges. Record each image's model and real render
 * time, and queue the INT8 ones for a full-precision re-render (served until replaced).
 */
function migrateInt8Renders(): void {
  const done = catalog.runOnce('2026-11-28-int8-rerender', () => {
    const db = catalog.rawDb();
    db.exec(`
      UPDATE image_meta SET
        rendered_at = COALESCE((SELECT fetched_at FROM image_cache_v4 i WHERE i.id = image_meta.id AND i.width = 240), rendered_at),
        model = CASE WHEN (SELECT fetched_at FROM image_cache_v4 i WHERE i.id = image_meta.id AND i.width = 240) >= '2026-11-28 00:54:00'
                     THEN 'bria-int8' ELSE 'bria' END
    `);
    db.exec(`
      INSERT OR IGNORE INTO image_jobs (id, priority)
      SELECT id, 0 FROM image_meta WHERE model = 'bria-int8'
    `);
  });
  if (done) logger.info('Queued INT8 cut-outs for a full-precision re-render');
}

/**
 * One-time (2 December 2026): the second photo used to win when its "product" was larger,
 * and a photo of the bottle in front of its box, or in a scene, was larger. The choices
 * for the second photo are made again under the rule that it must show the same lone
 * bottle (secondPhotoIsBetter); the enrichment does that in the background, most popular
 * first, and queues a new cut-out for each perfume whose choice changes.
 */
function redoSecondPhotoChoices(): void {
  let reopened = 0;
  catalog.runOnce('2026-12-02-second-photo-same-bottle', () => { reopened = second.reopenSecondPhotoChoices(); });
  if (reopened) logger.info(`Choosing again between the photos of ${reopened} perfumes`);
}

const RECHECK_GAP_MS = 700;
/** Before what could not be checked is tried once more at the end of a pass */
const RECHECK_RETRY_MS = 60 * 1000;
/** After this many cut-outs in a row that could not be checked, the photo host or the worker is down... */
const RECHECK_FAILURES = 5;
/** ...and the check waits this long, this many times, before it leaves the rest for the next start */
const RECHECK_PAUSE_MS = 10 * 60 * 1000;
const RECHECK_PAUSES = 12;
/** A change of the mask by more than this is one to render again for (a new fill moves a pixel by 128 or more) */
const MASK_DIFFERENCE = 40;
/** Mean colour difference per channel up to which a stored cut-out shows the photo it is compared with */
const SAME_PHOTO = 8;

/**
 * What the current glass repair makes of a stored cut-out: 'same', 'changed', or 'unknown'
 * when its photo or the worker cannot be had right now. The stored mask already carries
 * the earlier repair, so only what the repair newly restores shows as a change (the haze
 * it clears around a restored part comes with it; haze around a part the earlier repair
 * had already filled is cleared only when the cut-out is rendered again for another
 * reason).
 */
async function recheckOne(id: number): Promise<'same' | 'changed' | 'unknown'> {
  const meta = catalog.getImageMeta(id);
  const stored = catalog.getImage(id, IMAGE_SIZES.xl) ?? catalog.getImage(id, IMAGE_SIZES.large);
  // Nothing stored to compare: the next view renders it afresh anyway
  if (!meta || !stored) return 'same';
  // Rendered again anyway, from the other source's photo
  if (outdated(id)) return 'changed';
  // The photo this cut-out was made from, and only that one: no photo is chosen here
  const row = catalog.getById(id);
  const sid = second.linked(id)?.sid;
  const url = meta.source === 'second' ? (sid ? second.photoUrl(sid) : null) : row?.image && photoBelongs(row.image, row) !== 'no' ? imageUrl(row.image, 1200) : null;
  const body = url ? await download(url) : null;
  if (!body) return 'unknown';
  const { data, info } = await sharp(stored.data).ensureAlpha().raw().toBuffer({ resolveWithObject: true });
  const { width, height } = info, n = width * height;
  const photo = await sharp(body).resize(width, height, { fit: 'fill' }).ensureAlpha().raw().toBuffer();
  const alpha = Buffer.alloc(n);
  let opaque = 0, off = 0;
  for (let p = 0; p < n; p++) {
    alpha[p] = data[p * 4 + 3];
    if (alpha[p] !== 255) continue;
    opaque++;
    off += Math.abs(data[p * 4] - photo[p * 4]) + Math.abs(data[p * 4 + 1] - photo[p * 4 + 1]) + Math.abs(data[p * 4 + 2] - photo[p * 4 + 2]);
  }
  // Not the photo this cut-out shows. Whatever the reason (the catalog entry may point at
  // the wrong photo), the cut-out that is stored is not replaced on that evidence
  if (!opaque || off / opaque / 3 > SAME_PHOTO) return 'unknown';
  const repaired = await sealInWorker(alpha, width, height, photo);
  if (!repaired) return 'unknown';
  for (let p = 0; p < n; p++) if (Math.abs(repaired[p] - alpha[p]) > MASK_DIFFERENCE) return 'changed';
  return 'same';
}

let rechecking = false;

/**
 * Cut-outs made by the glass repair as it was before its last change: check each one's
 * stored mask against its photo, and render again only those the repair now changes (a
 * few dozen of some 4,800 each time so far). The rest are marked as current. One photo
 * download per cut-out, the most popular perfumes first, spaced out. What could not be
 * checked in passing (a download refused, the worker busy) is tried once more at the end;
 * a cut-out whose photo cannot be had stays as it is and is tried again after the next
 * start. When nothing can be checked (the photo host or the worker is down) the check
 * waits instead of running through the catalog.
 */
export async function recheckGlass(gapMs = RECHECK_GAP_MS, pauseMs = RECHECK_PAUSE_MS): Promise<void> {
  if (maskNeedsRefine() || rechecking) return;
  rechecking = true;
  try {
    const db = catalog.rawDb();
    const rows = db.prepare(`
      SELECT m.id FROM image_meta m LEFT JOIN catalog c ON c.id = m.id
      WHERE m.model = ? ORDER BY c.votes DESC
    `).all(EARLIER_RECIPE) as Array<{ id: number }>;
    if (!rows.length) return;
    const mark = db.prepare('UPDATE image_meta SET model = ? WHERE id = ? AND model = ?');
    const wait = (ms: number) => new Promise((r) => setTimeout(r, ms).unref());
    let same = 0, changed = 0;
    /** One round over `ids`: those that could not be checked, or null when the round was given up. */
    const round = async (ids: number[], patient: boolean): Promise<number[] | null> => {
      const unknown: number[] = [];
      let failures = 0, pauses = 0;
      for (const id of ids) {
        const verdict = await recheckOne(id).catch((err) => {
          logger.warn(`Glass check of image ${id} failed: ${(err as Error).message}`);
          return 'unknown' as const;
        });
        if (verdict === 'unknown') {
          unknown.push(id);
          if (patient && ++failures >= RECHECK_FAILURES) {
            if (++pauses > RECHECK_PAUSES) {
              logger.warn('Glass repair: the stored cut-outs still cannot be checked; the rest waits for the next start');
              return null;
            }
            failures = 0;
            await wait(pauseMs);
          }
        } else {
          failures = 0;
          // Marked only if it still has the earlier recipe: it may have been rendered anew meanwhile
          const marked = mark.run(verdict === 'same' ? renderId() : STALE, id, EARLIER_RECIPE).changes > 0;
          if (verdict === 'same') same++;
          else if (marked) {
            enqueueImage(id, 'upgrade');
            changed++;
          }
        }
        if (gapMs > 0) await wait(gapMs);
      }
      return unknown;
    };
    let unknown = await round(rows.map((r) => r.id), true);
    // Once more for what failed in passing. Not when nothing at all could be checked: then
    // the photo host or the worker is down, and asking again changes nothing
    if (unknown?.length && same + changed > 0) {
      if (gapMs > 0) await wait(RECHECK_RETRY_MS);
      unknown = await round(unknown, false);
    }
    const left = unknown ? `${unknown.length} could not be checked${unknown.length ? ` (${unknown.slice(0, 20).join(', ')}${unknown.length > 20 ? ', ...' : ''})` : ''}` : 'the rest could not be checked';
    logger.info(`Glass repair: of ${rows.length} stored cut-outs, ${same} are unchanged, ${changed} are queued for a re-render, ${left}`);
  } finally {
    rechecking = false;
  }
}

/**
 * For a linked perfume that already has a cut-out: choose between the two photos and
 * queue a new cut-out when the second photo wins. (Without a cut-out yet, the choice
 * is made when the image is first needed.)
 */
async function choosePhoto(row: CatalogRow): Promise<void> {
  originals.delete(row.id);
  await original(row.id);
  if (outdated(row.id)) enqueueImage(row.id, 'upgrade');
}

/**
 * Background enrichment from the second source, one small step at a time: links first
 * (free once a brand's listing is stored), then details, inside the request budget.
 */
function startEnrichment(): void {
  const tick = async () => {
    const state = await second.enrichStep(choosePhoto).catch((err) => {
      logger.warn(`Enrichment step failed: ${(err as Error).message}`);
      return 'waiting' as const;
    });
    // A photo choice downloads two photos: those are spaced out more than plain steps
    const delay = state === 'worked' ? 3000 : state === 'chose' ? 30 * 1000 : state === 'waiting' ? 2 * 60 * 1000 : 30 * 60 * 1000;
    setTimeout(() => void tick(), delay).unref();
  };
  setTimeout(() => void tick(), 20000).unref();
}

/** Fill an empty catalog with the most popular perfumes, slowly, in the background. */
export async function seed(): Promise<void> {
  if (modelId() === 'bria') migrateInt8Renders();
  redoSecondPhotoChoices();
  await backfillImageMeta().catch((err) => logger.warn(`Image bounds backfill failed: ${(err as Error).message}`));
  await backfillImageAspect().catch((err) => logger.warn(`Image proportions backfill failed: ${(err as Error).message}`));
  if (!maskNeedsRefine()) await purgeUncutImages().catch((err) => logger.warn(`Image cleanup failed: ${(err as Error).message}`));
  void drainImages();
  // Takes an hour or two for a full catalog: beside everything else, not before it
  void recheckGlass().catch((err) => logger.warn(`Glass check failed: ${(err as Error).message}`));
  if (process.env.SECOND_SOURCE !== 'false') startEnrichment();
  if (catalog.count() >= 300) return;
  for (const category of ['unisex', 'mens', 'womens']) {
    for (let page = 1; page <= 5; page++) {
      try {
        await rankings(category, page, 'all', 'all', 'background');
      } catch (err) {
        logger.warn(`Seeding ${category} page ${page} failed: ${(err as Error).message}`);
        // The source cannot be asked now: the catalog fills up through searches instead
        if (err instanceof SourceBusyError) return;
      }
      await new Promise((r) => setTimeout(r, 8000));
    }
  }
  logger.info(`Catalog seeded: ${catalog.count()} perfumes`);
}
