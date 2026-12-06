#!/usr/bin/env node
/**
 * A seeded database in the service's own schema, the same bytes for the same arguments.
 *
 *   mise exec node@22 -- node tools/e2e/seed.cjs --perfumes 100000 --seed 1 --out out/seed.db
 *
 * Options: --perfumes N (default 100000), --seed S (default 1), --out FILE (required),
 * --now ISO-or-ms (the moment the database describes; default 2026-12-01T12:00:00Z),
 * --oracle DIR (the checkout with the compiled TypeScript; default in lib/common.cjs).
 *
 * The schema is made by the service's own start-up code, and every row is written by the
 * service's own store functions wherever one exists (catalog.upsertItems, database.savePerfume,
 * prices.store, ...), fed with what the service's own parsers read from the stand-in's
 * pages: the database is what the service would hold after reading that source. The clock
 * those functions see is set by this script; the few columns SQLite stamps itself
 * (`datetime('now')`) are set afterwards by rule. Beside the database it writes FILE.json:
 * what was asked for and what came out (row counts, SHA-256).
 */
const fs = require('fs');
const path = require('path');
const { parseArgs, oraclePath, loadOracle, SEED_NOW_DEFAULT, sha256, sqlTime, writeJson, hash32 } = require('./lib/common.cjs');
const { buildWorld } = require('./lib/world.cjs');
const { makePages, makePhotos, bottleSvg, drawingOf, DRAWINGS } = require('./lib/pages.cjs');

const HOUR = 3600, DAY = 86400;

async function main() {
  const args = parseArgs();
  if (!args.out) throw new Error('usage: seed.cjs --perfumes N --seed S --out file.db');
  const out = path.resolve(String(args.out));
  const N = Number(args.perfumes ?? 100000), seed = Number(args.seed ?? 1);
  const now = args.now === undefined ? SEED_NOW_DEFAULT : (/^\d+$/.test(String(args.now)) ? Number(args.now) : Date.parse(String(args.now)));
  if (!Number.isFinite(now)) throw new Error('--now is not a time');
  const NOW = Math.floor(now / 1000);
  const started = process.hrtime.bigint();
  const lap = (() => { let last = started; return (what) => { const t = process.hrtime.bigint(); if (args.verbose) console.error(`  ${what}: ${Number(t - last) / 1e6 | 0} ms`); last = t; }; })();

  fs.mkdirSync(path.dirname(out), { recursive: true });
  for (const suffix of ['', '-journal', '-wal', '-shm', '.json']) fs.rmSync(out + suffix, { force: true });

  const world = buildWorld({ perfumes: N, seed });
  const pages = makePages(world, { ratesDay: new Date((NOW - DAY) * 1000).toISOString().slice(0, 10) });
  lap('world');
  const o = await loadOracle(oraclePath(args), { databasePath: out });
  const { db, catalog, database, source, prices, second, stats, names, cutout, normalize, sharp } = o;
  const photos = makePhotos(sharp);
  db.pragma('journal_mode = MEMORY');
  db.pragma('synchronous = OFF');

  // The clock the service's functions read while they store
  const realNow = Date.now;
  let clock = NOW;
  Date.now = () => clock * 1000;
  const at = (secondsAgo) => { clock = NOW - secondsAgo; };
  const inBatches = (list, size, each) => {
    for (let i = 0; i < list.length; i += size) db.transaction(() => { for (const item of list.slice(i, i + size)) each(item); })();
  };
  const stamp = (table, column, where, value, ...params) => db.prepare(`UPDATE ${table} SET ${column} = ? WHERE ${where}`).run(value, ...params);

  // ---------- the catalog: every listed perfume, and the ones known from a strip alone ----------
  at(0);
  const rows = world.all.filter((p) => p.kind === 'listed' || p.kind === 'strip').sort((a, b) => a.id - b.id);
  for (let i = 0; i < rows.length; i += 5000) {
    const batch = rows.slice(i, i + 5000);
    const stored = catalog.upsertItems(batch.map((p) => (p.kind === 'listed' ? world.asListed(p) : world.asStrip(p))));
    stored.forEach((row, j) => { if (row.id !== batch[j].id) throw new Error(`catalog row ${row.id} where ${batch[j].id} was expected`); });
  }
  lap('catalog rows');

  // ---------- perfumes that were opened: the first source's page of each, as the service stores it ----------
  const storeDetail = (p) => {
    at(world.plan.detailAge.get(p.w));
    const row = catalog.getById(p.id);
    const url = source.perfumeUrl(p.path);
    const html = pages.perfume(p);
    const perfume = o.scraper.parseDetailsHtml(html, url);
    perfume.scrapedAt = new Date(clock * 1000);
    // From here on: what service.fetchDetail does with a page it has read
    const barcode = source.parseBarcode(html);
    if (barcode) catalog.setBarcode(row.id, barcode);
    catalog.setNotesEstimated(row.id, !/data-nt="[tmhb]"/.test(html) && /data-nt="n"/.test(html));
    const extras = source.parseDetailExtras(html);
    perfume.perfumer = perfume.perfumer || extras.perfumer;
    perfume.description = perfume.description || extras.description;
    database.savePerfume(perfume);
    const sims = source.parseSimilar(html);
    const simRows = catalog.upsertItems(sims);
    catalog.setSimilar(row.id, simRows.map((r, i) => ({ id: r.id, ...(sims[i]?.similarity !== undefined ? { similarity: sims[i].similarity } : {}) })));
    catalog.upsertItem({
      path: p.path, mediaKey: row.path ? source.mediaKeyFromSrc(perfume.imageUrl) : row.media_key, image: source.imagePathFromSrc(perfume.imageUrl),
      name: row.name, brand: row.brand, variant: row.variant, year: perfume.year ?? row.year,
      gender: perfume.gender ?? row.gender, rating: perfume.rating ?? row.rating, votes: perfume.totalRatings ?? row.votes,
    });
  };
  inBatches(world.plan.details, 200, storeDetail);
  lap('opened perfumes');

  // ---------- rows known from the second source's search alone ----------
  at(3 * DAY);
  inBatches(world.plan.searchRows, 500, (p) => {
    const s = world.second(p);
    const id = catalog.insertFromSearch({ name: world.title(p), brand: world.brandOf(p).name, year: p.year, gender: p.gender });
    if (id !== p.id) throw new Error(`catalog row ${id} where ${p.id} was expected`);
    second.setLink(id, s.sid, s.path);
    stamp('second_link', 'checked_at', 'id = ?', sqlTime((NOW - 3 * DAY - (id % 1000) * 61) * 1000), id);
  });
  for (const p of world.plan.missingAtFirst) {
    catalog.markMissingAtFirst(p.id);
    stamp('first_missing', 'checked_at', 'id = ?', sqlTime((NOW - 2 * DAY - (p.id % 500) * 13) * 1000), p.id);
  }
  if (catalog.count() !== N) throw new Error(`the catalog has ${catalog.count()} rows, ${N} were asked for`);

  // ---------- the second source: each house's listing, the link of each perfume, its page ----------
  const secondBrands = new Map();
  const unreadable = { accords: [], perfumers: [], empty: true };
  inBatches(world.plan.links, 200, (p) => {
    const age = world.plan.linkAge.get(p.w);
    const brand = world.brandOf(p);
    if (!secondBrands.has(brand.index)) {
      const there = world.secondBrand(brand);
      const entries = there.length ? second.parseBrandPage(pages.secondBrand(brand), world.second(there[0]).brandSlug) : [];
      db.prepare('INSERT OR REPLACE INTO second_brand (key, entries, failed, fetched_at) VALUES (?, ?, 0, ?)')
        .run(names.brandKey(brand.name), JSON.stringify(entries), sqlTime((NOW - age - 40) * 1000));
      secondBrands.set(brand.index, entries);
    }
    const row = catalog.getById(p.id);
    const entry = second.matchEntry(row, secondBrands.get(brand.index));
    db.prepare('INSERT OR REPLACE INTO second_link (id, sid, path, photo, checked_at) VALUES (?, ?, ?, NULL, ?)')
      .run(p.id, entry?.sid ?? null, entry?.path ?? null, sqlTime((NOW - age - 20) * 1000));
    if (!entry || !world.plan.secondDetails.has(p.w)) return;
    const html = pages.second(entry.path).body;
    const readable = html.includes('itemprop="ratingValue"') || html.includes('pyramid-note-label');
    db.prepare('INSERT OR REPLACE INTO second_detail (id, data, fetched_at) VALUES (?, ?, ?)')
      .run(p.id, JSON.stringify(readable ? second.parseDetailPage(html) : unreadable), sqlTime((NOW - age) * 1000));
  });
  lap('second source');

  // ---------- shop offers per market, with the days they were read on ----------
  for (const market of ['us', 'eu']) {
    inBatches(world.plan.offers[market], 200, (p) => {
      const row = catalog.getById(p.id);
      const sold = { house: row.brand, name: row.name, version: row.variant };
      const read = (day) => prices.ownOffers(prices.parseOffers(pages.offers(p, market, day), market), sold);
      const state = world.plan.offerState(p, market);
      const spread = hash32(`${seed}/offer-age/${market}/${p.w}`);
      if (state === 'unread') {
        for (let n = 1 + (spread % 3); n > 0; n--) { at(HOUR + (spread % (4 * HOUR)) + n * 6 * HOUR); prices.storeUnread(p.id, market); }
        return;
      }
      const last = state === 'fresh' ? HOUR + (spread % (6 * DAY - HOUR)) : state === 'stale' ? 8 * DAY + (spread % (12 * DAY)) : 2 * DAY + (spread % DAY);
      for (let day = 1 + (spread % 4); day >= 1; day--) { at(last + day * 7 * DAY); prices.store(p.id, read(day), market); }
      at(last);
      prices.store(p.id, state === 'gone' ? [] : read(0), market);
    });
  }
  lap('offers');

  // ---------- lists: rankings and houses ----------
  const storeList = (key, html, age) => {
    at(age);
    const listed = catalog.upsertItems(source.parseListing(html));
    if (listed.some((row) => row.id > N)) throw new Error(`the list ${key} names a perfume the catalog does not hold`);
    catalog.setList(key, listed.map((row) => row.id));
    stamp('list_cache', 'fetched_at', 'key = ?', sqlTime((NOW - age) * 1000), key);
  };
  world.plan.rankings.forEach((r, i) => storeList(`rank:${r.category}:${r.page}:${r.production}:${r.edition}`, pages.ranking(r.category, r.page, r.production, r.edition), HOUR + i * 1700));
  world.plan.brandLists.forEach((brand, i) => storeList(`brand:${normalize.normalizeText(brand.name)}:1`, pages.brandPage(brand, 1), 2 * HOUR + i * 1300));
  world.plan.queries.forEach((query, i) => {
    at(HOUR + i * 5 * HOUR);
    catalog.markQueried(query, world.search(query).length);
    stamp('live_queries', 'fetched_at', 'query = ?', sqlTime((NOW - HOUR - i * 5 * HOUR) * 1000), normalize.normalizeText(query));
  });
  lap('lists');

  // ---------- pictures: cut-outs, photos waiting for theirs, and the queue ----------
  const plains = [];
  const cutouts = await Promise.all(Array.from({ length: DRAWINGS }, async (_, k) => {
    const cut = await sharp(Buffer.from(bottleSvg(k, 1200, null))).ensureAlpha().raw().toBuffer({ resolveWithObject: true });
    const bounds = cutout.opaqueBounds(cut.data, cut.info.width, cut.info.height);
    return { sizes: await cutout.encode(cut.data, cut.info.width, cut.info.height), bounds, aspect: cutout.aspectOf(bounds, cut.info.width, cut.info.height) };
  }));
  lap('cut-outs drawn');
  const plainOf = async (p) => {
    const k = drawingOf(p.image);
    if (!plains[k]) {
      // As service.image stores a photo whose cut-out is not made yet
      const { data, info } = await sharp(await photos.first(p.image)).resize(cutout.IMAGE_SIZES.xl, cutout.IMAGE_SIZES.xl, { fit: 'inside', withoutEnlargement: true })
        .ensureAlpha().raw().toBuffer({ resolveWithObject: true });
      plains[k] = await cutout.encode(data, info.width, info.height);
    }
    return plains[k];
  };
  await Promise.all([...new Map(world.plan.plainPending.map((p) => [drawingOf(p.image), p])).values()].map(plainOf));
  lap('photos drawn');
  const SIZES = Object.entries(cutout.IMAGE_SIZES);
  const linkedIds = new Set(db.prepare('SELECT id FROM second_link WHERE sid IS NOT NULL').all().map((r) => r.id));
  db.transaction(() => {
    world.plan.finals.forEach((p, i) => {
      const made = cutouts[drawingOf(p.image)];
      const fromSecond = linkedIds.has(p.id) && i % 4 === 1;
      for (const [name, width] of SIZES) catalog.setImage(p.id, width, 'image/webp', made.sizes[name]);
      catalog.setImageMeta(p.id, made.bounds, world.plan.oldModel.has(p.w) ? 'bria-int8' : 'bria+glass3', fromSecond ? 'second' : 'first', made.aspect);
      if (world.plan.pinned.has(p.w)) catalog.setImagePinned(p.id, 'put in by hand (seeded)');
      // The choice between the two sources' photos is made when a cut-out is: it agrees with where this one came from
      if (linkedIds.has(p.id)) second.setPhotoChoice(p.id, fromSecond);
      const rendered = sqlTime((NOW - HOUR - ((p.id * 104729) % (60 * DAY))) * 1000);
      stamp('image_meta', 'rendered_at', 'id = ?', rendered, p.id);
      stamp('image_cache_v4', 'fetched_at', 'id = ?', rendered, p.id);
      db.prepare("UPDATE second_link SET photo_tried_at = ? WHERE id = ? AND photo_tried_at IS NOT NULL").run(rendered, p.id);
    });
    world.plan.plainPending.forEach((p, i) => {
      const plain = plains[drawingOf(p.image)];
      for (const [name, width] of SIZES) catalog.setPlainImage(p.id, width, plain[name]);
      catalog.enqueueImageJob(p.id, [2, 1, 1, 0][i % 4]);
      // Some were tried already; two gave up long ago
      db.prepare('UPDATE image_jobs SET attempts = ?, added_at = ? WHERE id = ?').run(i % 13 === 5 ? 3 : i % 5 === 2 ? 1 : 0, sqlTime((NOW - 2 * HOUR - i * 97) * 1000), p.id);
    });
    world.plan.queued.forEach((p, i) => {
      catalog.enqueueImageJob(p.id, i % 2);
      db.prepare('UPDATE image_jobs SET added_at = ? WHERE id = ?').run(sqlTime((NOW - 3 * DAY - i * 211) * 1000), p.id);
    });
  })();
  lap('pictures stored');

  // ---------- exchange rates, what the sources say they list, the pace kept so far ----------
  db.transaction(() => {
    const rates = prices.parseRates(pages.rates());
    db.prepare("INSERT INTO exchange_rates (base, day, rates, fetched_at) VALUES ('EUR', ?, ?, ?)").run(rates.day, JSON.stringify(rates.perEuro), NOW - 2 * HOUR);
    const firstCounts = { ...stats.parseTotals(pages.front()), years: stats.parseYears(pages.years()) };
    const secondCounts = stats.parseIndexCounts(pages.indexCounts());
    if (!firstCounts.perfumes || !firstCounts.years || !secondCounts) throw new Error('the stand-in\'s counts are not read by the service\'s parsers');
    const put = db.prepare('INSERT INTO source_counts (source, data, fetched_at) VALUES (?, ?, ?)');
    put.run('first', JSON.stringify(firstCounts), NOW);
    put.run('second', JSON.stringify(secondCounts), NOW);
    // Requests of the last two days, all well before the last hour: every budget starts a run with room
    const spent = db.prepare('INSERT INTO upstream_requests (source, at) VALUES (?, ?)');
    for (let i = 0; i < 90; i++) spent.run(['first', 'first', 'second', 'first-eu', 'first', 'first'][i % 6], NOW - 26 * HOUR - i * 911);
    const ran = db.prepare('INSERT OR REPLACE INTO migrations (name, ran_at) VALUES (?, ?)');
    ran.run('offers-by-market', sqlTime((NOW - 20 * DAY) * 1000));
    ran.run('2026-11-28-int8-rerender', sqlTime((NOW - 3 * DAY) * 1000));
    ran.run('2026-12-02-second-photo-same-bottle', sqlTime((NOW - 2 * HOUR) * 1000));
    // The catalog's own time stamp is SQLite's: by rule, later for a perfume that was opened
    db.prepare("UPDATE catalog SET updated_at = datetime(?, 'unixepoch', '-' || ((id * 7919) % 25920000) || ' seconds')").run(NOW - 40 * DAY);
    const opened = db.prepare('UPDATE catalog SET updated_at = ? WHERE id = ?');
    for (const p of world.plan.details) opened.run(sqlTime((NOW - world.plan.detailAge.get(p.w)) * 1000), p.id);
  })();

  // Nothing may be left that says when this script ran
  Date.now = realNow;
  const ranAt = sqlTime(realNow() - 6 * HOUR * 1000);
  if (now < realNow() - DAY * 1000) {
    for (const [table, column] of [['catalog', 'updated_at'], ['list_cache', 'fetched_at'], ['image_cache_v4', 'fetched_at'], ['image_jobs', 'added_at'],
      ['image_meta', 'rendered_at'], ['live_queries', 'fetched_at'], ['second_brand', 'fetched_at'], ['second_link', 'checked_at'], ['second_link', 'photo_tried_at'],
      ['second_detail', 'fetched_at'], ['first_missing', 'checked_at'], ['migrations', 'ran_at']]) {
      const n = db.prepare(`SELECT COUNT(*) AS n FROM ${table} WHERE ${column} >= ?`).get(ranAt).n;
      if (n) throw new Error(`${n} rows of ${table}.${column} carry the time of this run, not the seed's`);
    }
  }
  const count = (sql) => db.prepare(sql).get().n;
  const counts = {
    catalog: count('SELECT COUNT(*) AS n FROM catalog'), brands: count('SELECT COUNT(DISTINCT brand) AS n FROM catalog'),
    perfumes: count('SELECT COUNT(*) AS n FROM perfumes'), second_link: count('SELECT COUNT(*) AS n FROM second_link'),
    second_detail: count('SELECT COUNT(*) AS n FROM second_detail'), second_brand: count('SELECT COUNT(*) AS n FROM second_brand'),
    market_offers: count('SELECT COUNT(*) AS n FROM market_offers'), price_history: count('SELECT COUNT(*) AS n FROM price_history'),
    list_cache: count('SELECT COUNT(*) AS n FROM list_cache'), image_meta: count('SELECT COUNT(*) AS n FROM image_meta'),
    image_cache_v4: count('SELECT COUNT(*) AS n FROM image_cache_v4'), image_plain: count('SELECT COUNT(*) AS n FROM image_plain'),
    image_jobs: count('SELECT COUNT(*) AS n FROM image_jobs'),
  };
  db.pragma('journal_mode = DELETE');
  db.exec('VACUUM');
  database.close();
  lap('finished');
  const bytes = fs.readFileSync(out);
  const seconds = Number(process.hrtime.bigint() - started) / 1e9;
  writeJson(`${out}.json`, { perfumes: N, seed, now: NOW * 1000, nowIso: new Date(NOW * 1000).toISOString(), bytes: bytes.length, sha256: sha256(bytes), counts });
  console.log(`${out}: ${counts.catalog} perfumes of ${counts.brands} houses, ${(bytes.length / 1048576).toFixed(1)} MB, sha256 ${sha256(bytes).slice(0, 16)}…, ${seconds.toFixed(1)} s`);
}

main().catch((err) => { console.error(err.stack || String(err)); process.exit(1); });
