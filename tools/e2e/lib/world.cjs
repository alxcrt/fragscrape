/**
 * The made-up world: every perfume the two stand-in sources know, which of them the seeded
 * database holds, and what is stored about each. One pure function of (perfumes, seed):
 * the seed writes it into a database, the stand-in serves it as pages, and the request
 * script picks its ids from it. Nothing here reads a clock or a file besides the word lists.
 */
const path = require('path');
const { rng, hash32, fold, hyphenated, REPO } = require('./common.cjs');
const W = require('./words.cjs');

/** The service's normalizeText, copied: the world must not need the oracle to exist. verify-stub.cjs compares the two. */
function norm(input) {
  return String(input)
    .replace(/\bn\s*[°º]\s*/gi, 'no ')
    .replace(/\bno\.\s*(?=\d)/gi, 'no ')
    .normalize('NFKD')
    .replace(/[\u0300-\u036f]/g, '')
    .toLowerCase()
    .replace(/&/g, ' and ')
    .replace(/['’`´]/g, '')
    .replace(/\b\d+(?:[.,]\d+)?\s*(?:ml|mls|oz|fl\.?\s*oz|cl|g)\b/g, ' ')
    .replace(/[^a-z0-9]+/g, ' ')
    .trim()
    .replace(/\s+/g, ' ');
}

const RANK_PAGE = 30;
const BRAND_PAGE = 24;
const SEARCH_PAGE = 20;
const SIZES = [30, 50, 75, 100, 125, 200];
const OUNCES = { 30: '1 oz', 50: '1.7 oz', 75: '2.5 oz', 100: '3.4 oz', 125: '4.2 oz', 200: '6.8 oz' };
const DAY = 86400;
const CATEGORY_GENDER = { mens: 'male', womens: 'female', unisex: 'unisex' };

const clamp = (n, lo, hi) => Math.max(lo, Math.min(hi, n));
const cap = (word) => word.charAt(0).toUpperCase() + word.slice(1);

function buildWorld({ perfumes: N = 100000, seed = 1, wordsFile = path.join(REPO, 'tools/bench/text-words.json') } = {}) {
  if (!(N >= 2000)) throw new Error('--perfumes must be at least 2000 (the seed plan needs houses of some size)');
  const words = require(wordsFile);
  const key = (what) => `${seed}/${what}`;

  // ---------- how many of what ----------
  const nStrip = Math.round(N * 0.015);                    // rows known from a "similar" strip only: photo, no page address
  const nSearch = clamp(Math.round(N * 0.0015), 6, 150);   // rows known from the second source's search only
  const nListed = N - nStrip - nSearch;
  const nUnknown = Math.max(60, Math.round(N * 0.01));     // at the sources, not in the database
  const total = N + nUnknown;

  // ---------- houses ----------
  const brands = [];
  const brandKeys = new Set(), brandSlugs = new Set(), brandJoined = new Set(), brandsByWord = new Map();
  const addBrand = (name) => {
    const k = norm(name);
    const slug = fold(name).replace(/&/g, ' ').replace(/[^A-Za-z0-9]+/g, '_').replace(/^_|_$/g, '');
    // A house is one spelling here: "Kilian" beside "By Kilian" would be the same house to the service
    const wordsOf = k.split(' ').filter((w) => w && w !== 'and');
    if (!slug || brandKeys.has(k) || brandSlugs.has(slug.toLowerCase())) return false;
    const near = new Set(wordsOf.flatMap((w) => brandsByWord.get(w) ?? []));
    for (const other of near) {
      const [short, long] = [wordsOf, other.words].sort((a, b) => a.length - b.length);
      if (short.every((w) => long.includes(w))) return false;
    }
    if (wordsOf.length === 0 || brandJoined.has(wordsOf.join(''))) return false;
    brandJoined.add(wordsOf.join(''));
    brandKeys.add(k); brandSlugs.add(slug.toLowerCase());
    const brand = { index: brands.length, name, slug, key: k, words: wordsOf, members: [] };
    brands.push(brand);
    for (const w of new Set(wordsOf)) brandsByWord.set(w, [...(brandsByWord.get(w) ?? []), brand]);
    return true;
  };
  const nBrands = clamp(Math.round(total / 20), 40, 20000);
  for (const house of words.houses) if (brands.length < nBrands) addBrand(house);
  {
    const r = rng(key('houses'));
    const P = W.HOUSE_PARTS;
    for (let guard = 0; brands.length < nBrands && guard < nBrands * 50; guard++) {
      const core = cap(`${r.pick(P.start)}${r.pick(P.middle)}${r.pick(P.end)}`.toLowerCase());
      const shape = r();
      addBrand(shape < 0.4 ? core : shape < 0.7 ? `${r.pick(P.lead)} ${core}` : `${core} ${r.pick(P.tail)}`);
    }
  }
  // Sizes fall off like real houses' do: the largest holds about 3% of everything
  {
    const weights = brands.map((_, i) => 1 / (i + 3) ** 0.9);
    const sum = weights.reduce((a, b) => a + b, 0);
    let given = 0;
    for (const brand of brands) {
      brand.size = 1 + Math.floor((weights[brand.index] / sum) * (total - brands.length));
      given += brand.size;
    }
    for (let i = 0; given < total; i = (i + 1) % brands.length, given++) brands[i].size++;
  }

  // ---------- perfumes ----------
  const all = [];
  const taken = new Set();
  const NAME_WORDS = words.names.filter((w) => !/^(19|20)\d{2}$/.test(w));
  for (const brand of brands) {
    const r = rng(key(`brand/${brand.index}`));
    const slugs = new Set();
    for (let guard = 0; brand.members.length < brand.size && guard < brand.size * 40 + 400; guard++) {
      const count = r() < 0.3 ? 1 : r() < 0.72 ? 2 : 3;
      let line = r.sample(NAME_WORDS, count).join(' ');
      if (r() < 0.04) line += ` ${r.pick(['II', 'III', 'No. 5', 'X', '21', 'Noir', 'Blanc'])}`;
      if (!line.split(/\s+/).some((w) => norm(w).length >= 4)) continue;
      const versions = 1 + (r() < 0.35) + (r() < 0.15) + (r() < 0.05);
      const variants = r.chance(0.6) ? [null, ...r.sample(words.variants, versions - 1)] : r.sample(words.variants, versions);
      const year0 = r.chance(0.15) ? null : 2026 - Math.floor(76 * r() ** 3);
      const gender = (() => { const g = r(); return g < 0.3 ? 'male' : g < 0.68 ? 'female' : g < 0.95 ? 'unisex' : null; })();
      for (const variant of variants) {
        if (brand.members.length >= brand.size) break;
        const search = norm(`${brand.name} ${line} ${variant ?? ''}`);
        if (taken.has(search)) continue;
        const year = year0 === null ? null : Math.min(2026, year0 + (variant ? r.int(4) : 0));
        const yearInSlug = year !== null && r.chance(0.2);
        let slug = hyphenated(`${line} ${variant ?? ''}`) + (yearInSlug ? `-${year}` : '');
        for (const more of ['-ii', '-iii', '-iv', '-v']) { if (!slugs.has(slug)) break; slug += more; }
        if (!slug || slugs.has(slug)) continue;
        taken.add(search); slugs.add(slug);
        const w = all.length;
        all.push({
          w, brand: brand.index, name: line, variant, year, yearInSlug, gender, slug, search,
          votes: null, rating: null, key: null, image: null, path: null, sid: null, id: null, kind: 'unknown',
          status: (() => { const s = r(); return s < 0.7 ? 'in-production' : s < 0.92 ? 'discontinued' : 'unknown'; })(),
          edition: (() => { const e = r(); return e < 0.88 ? 'regular' : e < 0.97 ? 'limited' : 'collectors'; })(),
        });
        brand.members.push(w);
      }
    }
    if (brand.members.length < brand.size) throw new Error(`the word lists cannot name ${brand.size} perfumes of ${brand.name}`);
  }

  // Which perfume is what: drawn over all houses alike
  {
    const order = rng(key('kinds')).shuffle(all.map((p) => p.w));
    order.slice(0, nListed).forEach((w) => { all[w].kind = 'listed'; });
    order.slice(nListed, nListed + nStrip).forEach((w) => { all[w].kind = 'strip'; });
    order.slice(nListed + nStrip, N).forEach((w) => { all[w].kind = 'search'; });
    all.forEach((p) => { p.order = 0; });
    order.forEach((w, i) => { all[w].order = i; });
  }
  for (const p of all) {
    const r = rng(key(`p/${p.w}`));
    const brand = brands[p.brand];
    const u = r();
    const known = p.kind === 'listed';
    // The entries nobody has opened are the little-known ones: they are in no ranking's first pages
    const votes = known ? 2 + Math.floor(30000 * u ** 10) : 2 + Math.floor(u * 24);
    if (!r.chance(0.12)) { p.votes = votes; p.rating = Math.round((5.5 + r() * 3.7) * 10) / 10; }
    p.atFirst = p.kind !== 'search' || r.chance(0.5);
    p.sid = p.kind === 'search' || r.chance(0.65) ? 5001 + p.w * 2 : null;
    p.path = p.atFirst ? `${brand.slug}/${p.slug}` : null;
    if (p.atFirst && (p.kind === 'strip' || r.chance(0.97))) {
      // The source's own numbering of photos: six hex digits, never the same twice (an odd multiple, cut to 24 bits)
      p.key = (Math.imul(p.w + 1, 0x9e3779b1) & 0xffffff).toString(16).padStart(6, '0');
      p.image = `perfumes/${p.key.slice(0, 2)}/${p.key}_${hyphenated(p.name).slice(0, 48)}-${hyphenated(brand.name).slice(0, 30)}_1200.jpg`;
    }
  }
  {
    // Ids in the order the rows are written: listed perfumes with a photo, those without one, then the rows a strip
    // brought, then the rows a search brought. (For every new listing the service looks through all rows that have no
    // photo of the first source: with such rows scattered among the others, writing 100,000 listings takes many minutes.)
    const rank = (p) => (p.kind === 'listed' ? (p.key ? 0 : 1) : p.kind === 'strip' ? 2 : 3);
    all.filter((p) => p.kind !== 'unknown').sort((x, y) => rank(x) - rank(y) || x.order - y.order).forEach((p, i) => { p.id = i + 1; });
  }

  const byId = new Map(), byPath = new Map(), byKey = new Map(), bySid = new Map(), byImage = new Map();
  for (const p of all) {
    if (p.id !== null) byId.set(p.id, p);
    if (p.path) byPath.set(p.path.toLowerCase(), p);
    if (p.key) { byKey.set(p.key, p); byImage.set(p.image, p); }
    if (p.sid) bySid.set(p.sid, p);
  }
  const bySlug = new Map(brands.map((b) => [hyphenated(b.name), b]));

  const world = {
    n: N, seed, brands, all, byId, byPath, byKey, bySid, byImage, norm,
    counts: { listed: nListed, strip: nStrip, search: nSearch, unknown: nUnknown },
    RANK_PAGE, BRAND_PAGE, SEARCH_PAGE,
    brandOf: (p) => brands[p.brand],
    title: (p) => `${p.name}${p.variant ? ` ${p.variant}` : ''}`,
  };

  /** A perfume as one card of a listing gives it to the service (source.parseListing). */
  world.asListed = (p) => ({
    path: p.path, mediaKey: p.key, image: p.image, name: p.name, brand: brands[p.brand].name, variant: p.variant,
    year: p.year, gender: p.gender, rating: p.rating, votes: p.votes,
  });
  /** ...and as a card of a "similar" strip gives it (source.parseSimilar): no page address, no figures. */
  world.asStrip = (p) => ({
    path: null, mediaKey: p.key, image: p.image, name: p.name, brand: brands[p.brand].name, variant: p.variant,
    year: null, gender: null, rating: null, votes: null,
  });

  const popular = (a, b) => (b.votes ?? -1) - (a.votes ?? -1) || a.w - b.w;

  // ---------- the first source's listings ----------
  let index = null;
  /** What its search lists for a phrase: every word has to be one of house, name or version. */
  world.search = (query) => {
    if (!index) {
      index = new Map();
      for (const p of all) {
        if (!p.atFirst) continue;
        for (const token of new Set(p.search.split(' '))) {
          let list = index.get(token);
          if (!list) index.set(token, list = []);
          list.push(p.w);
        }
      }
    }
    const tokens = [...new Set(norm(query).split(' ').filter(Boolean))];
    if (tokens.length === 0) return [];
    const lists = tokens.map((t) => index.get(t) ?? []).sort((a, b) => a.length - b.length);
    let hits = lists[0];
    for (const list of lists.slice(1)) { const has = new Set(list); hits = hits.filter((w) => has.has(w)); }
    return hits.map((w) => all[w]).sort(popular).slice(0, SEARCH_PAGE);
  };
  const ranked = new Map();
  /** A ranking in full: the rated perfumes of one gender, most rated first. */
  world.rankingAll = (category, production = 'all', edition = 'all') => {
    const k = `${category}:${production}:${edition}`;
    if (!ranked.has(k)) {
      ranked.set(k, all.filter((p) => p.atFirst && p.votes !== null && p.gender === CATEGORY_GENDER[category]
        && (production === 'all' || p.status === production) && (edition === 'all' || p.edition === edition)).sort(popular));
    }
    return ranked.get(k);
  };
  world.ranking = (category, page, production, edition) => world.rankingAll(category, production, edition).slice((page - 1) * RANK_PAGE, page * RANK_PAGE);
  /** A house by the part of a page address that names it, however it is spelled there. */
  world.brandBySlug = (slug) => {
    let text = slug;
    try { text = decodeURIComponent(slug); } catch { /* as written */ }
    return bySlug.get(hyphenated(text)) ?? null;
  };
  world.brandList = (brand) => {
    if (!brand.listing) brand.listing = brand.members.map((w) => all[w]).filter((p) => p.atFirst).sort(popular);
    return brand.listing;
  };
  world.brandPage = (brand, page) => world.brandList(brand).slice((page - 1) * BRAND_PAGE, page * BRAND_PAGE);

  // ---------- the seed plan: what the database holds beyond the catalog rows ----------
  const listed = all.filter((p) => p.kind === 'listed');
  const topListed = listed.slice().sort(popular);
  const plan = world.plan = {};
  {
    const r = rng(key('plan'));
    const nDetails = clamp(Math.round(N * 0.03), 40, 3000);
    const top = topListed.slice(0, Math.ceil(nDetails / 3));
    const rest = r.sample(topListed.slice(top.length), nDetails - top.length);
    // In the order they were opened: the order their rows are written in
    plan.details = r.shuffle([...top, ...rest]);
    for (const p of plan.details) p.stored = true;
    // Every strip-only row came from the strip of a page that was opened
    const strips = all.filter((p) => p.kind === 'strip').sort((a, b) => a.w - b.w);
    plan.stripOf = new Map();
    strips.forEach((s, i) => {
      const host = plan.details[(i * 7 + 3) % plan.details.length];
      plan.stripOf.set(host.w, [...(plan.stripOf.get(host.w) ?? []), s.w]);
    });
    // How long ago each page was read: an hour to four weeks, a few of them long ago (read again when opened)
    plan.detailAge = new Map(plan.details.map((p, i) => [p.w, i % 20 === 7 ? (31 + r.int(50)) * DAY + r.int(DAY) : 3600 + r.int(28 * DAY)]));
    // The second source: links for most opened perfumes that it has, details for most of those
    plan.links = plan.details.filter((_, i) => i % 5 !== 4);
    plan.linkAge = new Map(plan.links.map((p) => [p.w, 1800 + r.int(12 * DAY)]));
    plan.secondDetails = new Set(plan.links.filter((p, i) => p.sid && i % 7 !== 6).map((p) => p.w));
    plan.searchRows = all.filter((p) => p.kind === 'search').sort((a, b) => a.id - b.id);
    plan.missingAtFirst = plan.searchRows.filter((p, i) => !p.atFirst && i % 2 === 0);
    // Shop offers, per market
    plan.offers = { us: [], eu: [] };
    plan.details.forEach((p, i) => {
      if (i % 5 < 3) plan.offers.us.push(p);
      if (i % 5 === 1 || i % 5 === 3) plan.offers.eu.push(p);
    });
    for (const p of r.sample(topListed.slice(nDetails), Math.round(nDetails / 6))) plan.offers.us.push(p);
    /** How a perfume's offers are stored: read lately, long ago (read again behind the answer), last seen before, or never readable */
    plan.offerState = (p, market) => {
      const h = hash32(key(`offer-state/${market}/${p.w}`)) % 100;
      return h < 80 ? 'fresh' : h < 88 ? 'stale' : h < 94 ? 'gone' : 'unread';
    };
    // Cut-outs and photos
    const withPhoto = topListed.filter((p) => p.image);
    const nFinal = clamp(Math.round(N / 330), 24, 300);
    plan.finals = [...withPhoto.slice(0, Math.ceil(nFinal / 2)), ...r.sample(withPhoto.slice(Math.ceil(nFinal / 2), nFinal * 20), Math.floor(nFinal / 2))];
    plan.pinned = new Set(plan.finals.filter((_, i) => i % 25 === 3).map((p) => p.w));
    plan.oldModel = new Set(plan.finals.filter((_, i) => i % 60 === 11).map((p) => p.w));
    const finals = new Set(plan.finals.map((p) => p.w));
    const others = r.sample(withPhoto.filter((p) => !finals.has(p.w)).slice(0, nFinal * 30), 60);
    plan.plainPending = others.slice(0, 40);   // photo stored, cut-out queued
    plan.queued = others.slice(40, 50);        // queued, nothing stored yet
    // Lists
    plan.rankings = [];
    for (const category of ['mens', 'womens', 'unisex']) for (const page of [1, 2]) plan.rankings.push({ category, page, production: 'all', edition: 'all' });
    plan.rankings.push({ category: 'mens', page: 1, production: 'in-production', edition: 'all' }, { category: 'womens', page: 1, production: 'all', edition: 'limited' });
    plan.brandLists = brands.slice(0, 16).filter((b) => b.members.length >= 200);
    plan.queries = r.sample(topListed.slice(0, 2000), 30).map((p) => `${norm(p.name)} ${norm(brands[p.brand].name)}`);
  }

  // ---------- one perfume in depth (made when asked for) ----------
  const atFirst = all.filter((p) => p.atFirst);
  const inCatalog = atFirst.filter((p) => p.kind === 'listed');
  const details = new Map();
  world.detail = (p) => {
    if (details.has(p.w)) return details.get(p.w);
    const r = rng(key(`d/${p.w}`));
    const brand = brands[p.brand];
    const shape = r();
    const d = { notes: null, flat: null };
    if (shape < 0.6) d.notes = { top: r.sample(W.NOTES, r.range(2, 4)), heart: r.sample(W.NOTES, r.range(2, 4)), base: r.sample(W.NOTES, r.range(2, 4)) };
    else if (shape < 0.85) d.flat = r.sample(W.NOTES, r.range(4, 9)).map((note, i) => [note, Math.max(1, 5 - Math.floor(i / 2))]);
    d.accords = r.sample(W.ACCORDS, r.range(3, 6));
    d.dims = {};
    for (const dim of ['durability', 'sillage', 'bottle', 'pricing']) {
      const value = Math.round((5 + r() * 4.5) * 10) / 10, count = Math.max(1, Math.round((p.votes ?? 0) * (0.5 + r() * 0.4)));
      if (p.votes !== null && p.votes >= 12 && r.chance(0.96)) d.dims[dim] = { value, count };
    }
    const votes = p.votes ?? 0;
    d.reviews = Math.floor(votes / 40); d.statements = Math.floor(votes / 15); d.photos = Math.floor(votes / 60);
    d.rank = null;
    if (p.votes !== null && p.gender) {
      const category = Object.keys(CATEGORY_GENDER).find((c) => CATEGORY_GENDER[c] === p.gender);
      const at = world.rankingAll(category).indexOf(p);
      if (at >= 0 && at < 300) d.rank = { rank: at + 1, category: { mens: "Men's Perfume", womens: "Women's Perfume", unisex: 'Unisex Perfume' }[category] };
    }
    d.perfumers = r.chance(0.7) ? r.sample(W.PERFUMERS, r.chance(0.25) ? 2 : 1) : [];
    d.barcode = null;
    if (r.chance(0.3)) {
      const digits = Array.from({ length: 12 }, (_, i) => (i === 0 ? 3 : r.int(10)));
      const sum = digits.reduce((s, digit, i) => s + digit * (i % 2 ? 3 : 1), 0);
      d.barcode = `${digits.join('')}${(10 - (sum % 10)) % 10}`;
    }
    // The "similar" strip: perfumes the database already lists for one that was opened before the
    // seed; anything the source has for the others, so opening one of those can add new entries
    const pool = p.stored ? inCatalog : atFirst;
    const family = world.brandList(brand).filter((q) => q !== p && (!p.stored || q.kind === 'listed'));
    const sims = new Set();
    for (let i = r.range(3, 6), guard = 0; i > 0 && guard < 40; guard++) {
      const q = family.length && r.chance(0.5) ? r.pick(family) : r.pick(pool);
      if (q !== p && !sims.has(q)) { sims.add(q); i--; }
    }
    for (const w of plan.stripOf.get(p.w) ?? []) sims.add(all[w]);
    d.similar = [...sims].map((q) => ({ w: q.w, percent: r.range(52, 96) }));
    details.set(p.w, d);
    return d;
  };

  /**
   * What a market's shops ask for a perfume, as its offers page shows it. `day` counts back
   * from today (0): prices move a little from one reading to the next.
   */
  world.offers = (p, market, day = 0) => {
    if (!p.atFirst) return [];
    const r = rng(key(`o/${market}/${p.w}`));
    const votes = p.votes ?? 0;
    const chance = (votes >= 500 ? 0.9 : votes >= 50 ? 0.6 : 0.2) * (market === 'eu' ? 0.85 : 1);
    const brand = brands[p.brand];
    const listedByShops = r.chance(chance);
    const per100 = Math.exp(Math.log(35) + rng(key(`price/${p.w}`))() * Math.log(9)) * (market === 'eu' ? 0.9 : 1);
    const sizes = r.sample(SIZES, r.range(1, 3)).sort((a, b) => a - b);
    const shops = r.sample(W.SHOPS[market], r.range(1, 8));
    const moved = 1 + ((hash32(key(`od/${market}/${p.w}/${day}`)) % 9) - 4) / 100;
    const offers = [];
    if (!listedByShops) return offers;
    const product = hyphenated(`${brand.name} ${world.title(p)}`);
    shops.forEach(([shop, host], s) => {
      for (const ml of r.sample(sizes, r.chance(0.4) ? 2 : 1).sort((a, b) => a - b)) {
        const raw = per100 * (ml / 100) ** 0.75 * (0.86 + r() * 0.3) * moved;
        const price = Math.max(4, Math.floor(raw)) + r.pick([0.99, 0.95, 0.5, 0, 0.49]);
        const twist = r();
        // Some offers are not the perfume's own bottle: the shop's page address says so
        const other = twist < 0.03 ? '-tester' : twist < 0.05 ? '-gift-set' : twist < 0.07 ? '-refill' : '';
        const link = twist > 0.87 ? null : `https://${host}/${product}${other}-${ml}ml/p-${1000 + ((p.w * 13 + s * 7 + ml) % 9000)}`;
        offers.push({
          shop, ml, price: Math.round(price * 100) / 100, link,
          label: market === 'us' && r.chance(0.4) ? OUNCES[ml] : `${ml} ml`,
          sign: market === 'eu' ? '€' : shop === 'Jomashop' || shop === 'Walmart' ? '' : '$',
        });
      }
    });
    return offers;
  };

  /** A perfume at the second source: its page there and what the page says. */
  world.second = (p) => {
    if (!p.sid) return null;
    const r = rng(key(`s/${p.w}`));
    const brand = brands[p.brand];
    const part = (text) => fold(text).replace(/&/g, ' ').replace(/[^A-Za-z0-9]+/g, '-').replace(/^-|-$/g, '');
    const d = world.detail(p);
    const shape = r();
    const s = {
      sid: p.sid, brandSlug: part(brand.name),
      path: `/perfume/${part(brand.name)}/${part(world.title(p)) || 'Perfume'}-${p.sid}.html`,
      rating: null, votes: null, notes: null, flat: null,
      accords: r.sample(W.ACCORDS, r.range(3, 7)).map((name, i) => [name.toLowerCase(), Math.max(8, 100 - i * r.range(8, 16))]),
      perfumers: d.perfumers.length ? d.perfumers : r.chance(0.3) ? [r.pick(W.PERFUMERS)] : [],
      gender: p.gender ?? 'unisex',
      photo: r.chance(0.85),
    };
    if (r.chance(0.85)) { s.rating = Math.round((2.6 + r() * 2.1) * 100) / 100; s.votes = 3 + Math.floor(20000 * r() ** 8); }
    if (shape < 0.65) s.notes = { top: r.sample(W.NOTES, r.range(2, 4)), middle: r.sample(W.NOTES, r.range(2, 4)), base: r.sample(W.NOTES, r.range(2, 4)) };
    else if (shape < 0.9) s.flat = r.sample(W.NOTES, r.range(3, 8));
    return s;
  };
  /** Every perfume of a house that the second source has. */
  world.secondBrand = (brand) => brand.members.map((w) => all[w]).filter((p) => p.sid);
  world.secondBrandBySlug = (slug) => {
    let text = slug;
    try { text = decodeURIComponent(slug); } catch { /* as written */ }
    return bySlug.get(hyphenated(text.replace(/-/g, ' '))) ?? null;
  };

  // ---------- what the sources say of themselves ----------
  /** The first source's totals: far more than this database holds, as in life. */
  world.totals = () => {
    const years = {};
    for (let year = 1920; year <= 2026; year++) years[year] = 40 + ((hash32(key(`year/${year}`)) % 60) + Math.max(0, year - 1960) * 55);
    return { perfumes: Math.max(210000, total * 2 + 1234), brands: Math.max(11800, brands.length * 2 + 17), years };
  };
  world.rates = () => ({ day: null, list: W.RATES });

  return world;
}

module.exports = { buildWorld, norm, RANK_PAGE, BRAND_PAGE, SEARCH_PAGE, CATEGORY_GENDER };
