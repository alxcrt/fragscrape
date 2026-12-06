#!/usr/bin/env node
/**
 * Proof that the stand-in's pages say what the world says, as the service reads them: every
 * kind of page is put through the oracle's own parsers and the result compared with the
 * world it was made from. Then the stand-in is started and asked through the gate with
 * curl, with the arguments the service uses, and with Node's fetch as the service downloads
 * photos; and a host outside the five is asked for, which the gate has to refuse and report.
 *
 *   mise exec node@22 -- node tools/e2e/verify-stub.cjs --db out/seed.db [--sample 400] [--all-brands] [--rust-probe target/debug/examples/e2e_probe]
 *
 * With --db the world is the one the database was seeded from, and stored rows are compared
 * too. Without it: --perfumes N --seed S. Exit status 1 on any difference.
 */
const assert = require('assert');
const { execFile, spawn } = require('child_process');
const fs = require('fs');
const os = require('os');
const path = require('path');
const { parseArgs, oraclePath, loadOracle, readJson, rng, SEED_NOW_DEFAULT } = require('./lib/common.cjs');
const { buildWorld, norm } = require('./lib/world.cjs');
const { makePages } = require('./lib/pages.cjs');
const { startStub } = require('./lib/stub.cjs');
const { enterJail, startTraps } = require('./lib/harness.cjs');

async function main() {
  const args = parseArgs();
  enterJail(args);
  const facts = args.db ? readJson(`${path.resolve(String(args.db))}.json`) : { perfumes: Number(args.perfumes ?? 20000), seed: Number(args.seed ?? 1), now: SEED_NOW_DEFAULT };
  const world = buildWorld({ perfumes: facts.perfumes, seed: facts.seed });
  const ratesDay = new Date(facts.now - 86400000).toISOString().slice(0, 10);
  const pages = makePages(world, { ratesDay });
  const o = await loadOracle(oraclePath(args));
  const { source, prices, second, stats, normalize, names, scraper } = o;
  const r = rng(`verify/${facts.seed}`);
  const sample = (list, n) => r.sample(list, Math.min(n, list.length));
  const N = Number(args.sample ?? 400);
  const failures = [];
  const checked = {};
  const check = (what, actual, expected, about) => {
    checked[what] = (checked[what] ?? 0) + 1;
    try { assert.deepStrictEqual(actual, expected); } catch {
      if (failures.length < 25) failures.push(`${what} (${about}):\n    read  ${JSON.stringify(actual)?.slice(0, 600)}\n    world ${JSON.stringify(expected)?.slice(0, 600)}`);
      else if (failures.length === 25) failures.push('… more differences not shown');
    }
  };
  const plain = (value) => JSON.parse(JSON.stringify(value));
  const atFirst = world.all.filter((p) => p.atFirst);

  // 1. Words are normalised here as the service does it; every photo is its perfume's own by the service's rule
  for (const p of world.all) {
    if (norm(`${world.brandOf(p).name} ${p.name} ${p.variant ?? ''}`) !== normalize.normalizeText(`${world.brandOf(p).name} ${p.name} ${p.variant ?? ''}`)) check('normalised text', p.search, null, world.title(p));
    if (p.image) check('photo belongs', normalize.photoBelongs(p.image, { path: p.path, name: p.name, brand: world.brandOf(p).name }) === 'no', false, p.image);
  }
  checked['normalised text'] = world.all.length;

  // 2. Listings: search, rankings, houses
  const listed = (html, perfumes, about) => check('listing', source.parseListing(html), perfumes.map(world.asListed), about);
  for (const p of sample(atFirst, N)) {
    const query = `${p.name} ${world.brandOf(p).name}`;
    listed(pages.first('/s_perfumes_x.php', new URLSearchParams({ in: '1', order: '', filter: query })).body, world.search(query), `search ${query}`);
  }
  for (const [category, flag] of [['mens', 'g_m'], ['womens', 'g_f'], ['unisex', 'g_u']]) {
    for (const [production, edition, extra] of [['all', 'all', {}], ['in-production', 'all', { s_0: '1' }], ['discontinued', 'limited', { s_1: '1', e_1: '1' }], ['all', 'collectors', { e_2: '1' }], ['all', 'regular', { e_0: '1' }]]) {
      for (const page of [1, 2, 7]) {
        const query = new URLSearchParams({ in: '1', [flag]: '1', ...extra, o: 'nr_desc', ...(page > 1 ? { current_page: String(page) } : {}) });
        listed(pages.first('/s_perfumes_x.php', query).body, world.ranking(category, page, production, edition), `ranking ${query}`);
      }
    }
  }
  for (const brand of args['all-brands'] ? world.brands : [...world.brands.slice(0, 40), ...sample(world.brands.slice(40), 200)]) {
    for (const page of [1, 2]) listed(pages.first(`/Perfumes/${brand.slug}`, new URLSearchParams({ page: String(page) })).body, world.brandPage(brand, page), `house ${brand.name} page ${page}`);
    // The address the service makes from a house's name alone finds the same page
    check('house by name', pages.first(`/Perfumes/${encodeURIComponent(brand.name.trim().replace(/\s+/g, '_'))}`, new URLSearchParams({ page: '1' })).status, 200, brand.name);
    check('house is itself', names.sameBrand(brand.name, brand.slug.replace(/[_-]/g, ' ')), true, brand.name);
  }

  // 3. A perfume's page
  const some = [...sample(atFirst, N), ...sample(world.plan.details, N), ...sample(world.all.filter((p) => p.kind === 'strip'), 40)];
  for (const p of some) {
    const d = world.detail(p), brand = world.brandOf(p);
    const url = source.perfumeUrl(p.path);
    const html = pages.first(`/Perfumes/${p.path}`, new URLSearchParams()).body;
    const read = scraper.parseDetailsHtml(html, url);
    const extras = source.parseDetailExtras(html);
    const flat = d.flat ? { top: d.flat.filter(([, f]) => f >= 4).map(([n]) => n), heart: d.flat.filter(([, f]) => f >= 2 && f < 4).map(([n]) => n), base: d.flat.filter(([, f]) => f < 2).map(([n]) => n) } : undefined;
    check('perfume page', plain({
      name: read.name, brand: read.brand, year: read.year, url: read.url, image: source.imagePathFromSrc(read.imageUrl), gender: read.gender,
      notes: read.notes, accords: read.accords, rating: read.rating, votes: read.totalRatings,
      longevity: [read.longevity, read.longevityRatingCount], sillage: [read.sillage, read.sillageRatingCount], bottle: [read.bottleRating, read.bottleRatingCount],
      value: [read.priceValue, read.priceValueRatingCount], reviews: read.reviewCount, statements: read.statementCount, photos: read.photoCount,
      rank: read.rank, rankCategory: read.rankCategory, perfumer: read.perfumer || extras.perfumer, status: read.productionStatus,
      barcode: source.parseBarcode(html), estimated: !/data-nt="[tmhb]"/.test(html) && /data-nt="n"/.test(html),
    }), plain({
      name: world.title(p), brand: brand.name, year: p.yearInSlug ? p.year : undefined, url, image: p.image, gender: p.gender ?? undefined,
      notes: d.notes ?? flat, accords: d.accords, rating: p.rating ?? undefined, votes: p.votes ?? undefined,
      longevity: [d.dims.durability?.value, d.dims.durability?.count], sillage: [d.dims.sillage?.value, d.dims.sillage?.count], bottle: [d.dims.bottle?.value, d.dims.bottle?.count],
      value: [d.dims.pricing?.value, d.dims.pricing?.count], reviews: d.reviews || undefined, statements: d.statements || undefined, photos: d.photos || undefined,
      rank: d.rank?.rank, rankCategory: d.rank?.category, perfumer: d.perfumers.join(', ') || undefined, status: p.status,
      barcode: d.barcode, estimated: !!d.flat,
    }), `${p.path}`);
    check('similar strip', source.parseSimilar(html), d.similar.map(({ w, percent }) => ({ ...world.asStrip(world.all[w]), similarity: percent / 100 })), p.path);
    check('description', (extras.description ?? '').startsWith(`${world.title(p)} is a perfume by ${brand.name}`), true, p.path);
  }

  // 4. Offers, as each market sees them
  for (const p of [...sample(atFirst, N), ...sample(world.plan.offers.us, N)]) {
    for (const market of ['us', 'eu']) {
      const html = pages.first(`/Perfumes/${p.path}/prices`, new URLSearchParams({ provider: '', order: 'prog_name', reset: '1' }), market).body;
      check('offers page', html.includes(prices.OFFERS_MARK), true, p.path);
      check('offers', prices.parseOffers(html, market), world.offers(p, market).map((offer) => ({
        shop: offer.shop.replace(/\s*\([A-Z]{2}\)\s*$/, '').toLowerCase(), ml: offer.ml, price: offer.price, currency: market === 'eu' ? 'EUR' : 'USD', link: offer.link,
      })), `${market} ${p.path}`);
    }
  }

  // 5. The second source: a house's listing, and a perfume's page
  let linkedRight = 0, linkable = 0;
  for (const brand of [...world.brands.slice(0, 12), ...sample(world.brands.slice(12), 80)]) {
    const there = world.secondBrand(brand);
    if (!there.length) continue;
    const slug = world.second(there[0]).brandSlug;
    const page = pages.second(`/designers/${slug}.html`);
    const entries = second.parseBrandPage(page.body, slug);
    check('second listing', entries.map((e) => ({ sid: e.sid, path: e.path, year: e.year, gender: e.gender, name: e.name })),
      there.map((p) => ({ sid: p.sid, path: world.second(p).path, year: p.year, gender: world.second(p).gender, name: world.title(p).replace(/\s+/g, ' ') })), brand.name);
    for (const p of sample(there, 12)) {
      linkable++;
      const found = second.matchEntry({ name: p.name, variant: p.variant, year: p.year, gender: p.gender, brand: brand.name }, entries);
      if (found?.sid === p.sid) linkedRight++;
    }
  }
  for (const p of sample(world.all.filter((q) => q.sid), N)) {
    const s = world.second(p);
    const read = second.parseDetailPage(pages.second(s.path).body);
    const title = (text) => text.replace(/(^|[\s-])([a-z])/g, (_, a, b) => a + b.toUpperCase());
    check('second page', plain(read), plain({
      accords: s.accords.map(([name, strength]) => ({ name: title(name), strength })).sort((a, b) => b.strength - a.strength),
      perfumers: s.perfumers, ...(s.rating !== null ? { rating: s.rating, votes: s.votes } : {}),
      ...(s.notes ? { notes: { top: s.notes.top, heart: s.notes.middle, base: s.notes.base } } : s.flat ? { flatNotes: s.flat } : {}), gender: s.gender,
    }), s.path);
  }

  // 6. Rates and counts
  check('rates', prices.parseRates(pages.rates()), { day: ratesDay, perEuro: { EUR: 1, ...Object.fromEntries(require('./lib/words.cjs').RATES) } }, 'the bank\'s file');
  check('totals', { ...stats.parseTotals(pages.first('/', new URLSearchParams()).body), years: stats.parseYears(pages.first('/Release_Years', new URLSearchParams()).body) },
    { perfumes: world.totals().perfumes, brands: world.totals().brands, years: Object.fromEntries(Object.entries(world.totals().years).map(([y, n]) => [y, n])) }, 'front page and years');
  check('index counts', stats.parseIndexCounts(pages.indexCounts()) !== null, true, 'the second source\'s index');

  // 7. The seeded database holds what the world says
  if (args.db) {
    const db = new o.Database(path.resolve(String(args.db)), { readonly: true });
    const row = db.prepare('SELECT id, path, media_key, image, name, brand, variant, year, gender, rating, votes FROM catalog WHERE id = ?');
    const opened = new Set(world.plan.details.map((p) => p.w));
    for (const p of sample(world.all.filter((q) => q.id !== null), 4000)) {
      const listedAs = p.kind === 'listed' ? world.asListed(p) : p.kind === 'strip' ? world.asStrip(p)
        : { path: null, mediaKey: null, image: null, name: world.title(p), brand: world.brandOf(p).name, variant: null, year: p.year, gender: p.gender, rating: null, votes: null };
      const got = row.get(p.id);
      check('catalog row', got && { path: got.path, mediaKey: got.media_key, image: got.image, name: got.name, brand: got.brand, variant: got.variant, year: got.year, gender: got.gender, rating: got.rating, votes: got.votes },
        listedAs, `id ${p.id}${opened.has(p.w) ? ' (opened)' : ''}`);
    }
    for (const p of sample(world.plan.details, N)) {
      const stored = db.prepare('SELECT name, brand, rating, total_ratings, accords, notes_top FROM perfumes WHERE url = ?').get(source.perfumeUrl(p.path));
      const read = scraper.parseDetailsHtml(pages.perfume(p), source.perfumeUrl(p.path));
      check('stored page', stored && { name: stored.name, brand: stored.brand, rating: stored.rating, votes: stored.total_ratings, accords: JSON.parse(stored.accords), top: JSON.parse(stored.notes_top) },
        { name: read.name, brand: read.brand, rating: read.rating ?? null, votes: read.totalRatings ?? null, accords: read.accords, top: read.notes?.top ?? [] }, p.path);
    }
    check('catalog size', db.prepare('SELECT COUNT(*) AS n FROM catalog').get().n, facts.perfumes, 'rows');
    db.close();
  }

  // 8. The stand-in itself, asked the way the service asks
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'fragscrape-e2e-verify-'));
  const traps = await startTraps();
  const stub = await startStub({ world, sharp: o.sharp, dir, ratesDay });
  const env = { PATH: process.env.PATH, HOME: dir, ...stub.env };
  const curl = (url, extra = []) => new Promise((resolve) => {
    execFile('curl', ['--disable', '--globoff', '--silent', '--show-error', '--compressed', '--proto', '=https', '--max-time', '25', '--connect-timeout', '10',
      ...extra, '--write-out', '\n%{http_code} %{http_connect}', url], { env, encoding: 'utf8', maxBuffer: 64 * 1024 * 1024 }, (err, stdout, stderr) => {
      const cut = stdout.lastIndexOf('\n');
      resolve({ body: stdout.slice(0, cut), code: stdout.slice(cut + 1), failed: err ? stderr.trim() : null });
    });
  });
  const p = world.plan.details[0];
  const wanted = [
    [`https://www.parfumo.com/Perfumes/${p.path}`, [], pages.perfume(p)],
    [`https://www.parfumo.com/Perfumes/${p.path}/prices?provider=&order=prog_name&reset=1`, [], pages.offers(p, 'us')],
    [`https://www.parfumo.com/Perfumes/${p.path}/prices?provider=&order=prog_name&reset=1`, ['--proxy', stub.env.OFFERS_EU_PROXY], pages.offers(p, 'eu')],
    [`https://www.parfumo.com/s_perfumes_x.php?in=1&order=&filter=${encodeURIComponent(p.name)}`, [], pages.search(p.name)],
    ['https://www.ecb.europa.eu/stats/eurofxref/eurofxref-daily.xml', [], pages.rates()],
  ];
  const sp = world.plan.details.find((q) => q.sid);
  if (sp) wanted.push([`https://www.fragrantica.com${world.second(sp).path}`, [], pages.secondPerfume(sp)]);
  for (const [url, extra, body] of wanted) {
    const got = await curl(url, extra);
    check('served by curl', { code: got.code, same: got.body === body, failed: got.failed }, { code: '200 200', same: true, failed: null }, url);
  }
  const withPhoto = world.plan.details.find((q) => q.image);
  const fetched = await new Promise((resolve) => {
    const child = spawn(process.execPath, ['-e', `fetch(${JSON.stringify(`https://media.parfumo.com/${withPhoto.image}?width=1200&aspect_ratio=1:1`)}).then(async (r) => console.log(r.status, r.headers.get('content-type'), (await r.arrayBuffer()).byteLength > 1000)).catch((e) => console.log('failed', e.cause?.code ?? e.message))`],
      { env, stdio: ['ignore', 'pipe', 'ignore'] });
    let out = '';
    child.stdout.on('data', (chunk) => { out += chunk; });
    child.on('close', () => resolve(out.trim()));
  });
  check('photo by fetch', fetched, '200 image/jpeg true', withPhoto.image);
  // The Rust crate's two ways out, when its probe is given (examples/e2e_probe.rs): curl
  // as it starts it, and its HTTP client, with the same environment and nothing else
  if (args['rust-probe']) {
    const probe = (...argv) => new Promise((resolve) => execFile(path.resolve(String(args['rust-probe'])), argv, { env, encoding: 'utf8' }, (err, stdout, stderr) => resolve(stdout.trim() || `failed to run: ${(stderr || String(err)).trim()}`)));
    const [page, , body] = wanted[0];
    check('Rust: a page by curl', await probe('page', page), `ok 200 ${Buffer.byteLength(body)}`, page);
    check('Rust: a page through the EU proxy', await probe('page', wanted[2][0], stub.env.OFFERS_EU_PROXY), `ok 200 ${Buffer.byteLength(wanted[2][2])}`, wanted[2][0]);
    const photo = `https://media.parfumo.com/${withPhoto.image}?width=1200&aspect_ratio=1:1`;
    check('Rust: a photo by its HTTP client', (await probe('file', photo)).replace(/ \d+$/, ''), 'ok 200', photo);
    check('Rust: a photo by its HTTP client, public addresses only', (await probe('public-file', photo)).replace(/ \d+$/, ''), 'ok 200', photo);
  }
  check('nothing left so far', stub.violations(), [], 'gate');
  // And a host outside the five: refused, and written down
  const outside = await curl('https://outside.example.invalid/anything');
  check('outside host refused', { failed: /403/.test(outside.failed ?? ''), reported: stub.violations().map((v) => v.attempt) }, { failed: true, reported: ['CONNECT outside.example.invalid:443'] }, 'gate');
  if (traps.jailed) {
    // Around the gate, straight at the network: there is none, and the trap sees the attempt
    await new Promise((resolve) => execFile('curl', ['--disable', '--silent', '--max-time', '5', '--noproxy', '*', 'https://outside.example.invalid/direct'], { env: { PATH: process.env.PATH } }, () => resolve()));
    check('direct attempt trapped', traps.attempts.some((a) => a.kind === 'dns' && a.name === 'outside.example.invalid'), true, JSON.stringify(traps.attempts));
  }
  const asked = stub.log.length;
  await stub.close();
  traps.close();
  fs.rmSync(dir, { recursive: true, force: true });

  console.log(Object.entries(checked).map(([what, n]) => `${String(n).padStart(7)}  ${what}`).join('\n'));
  console.log(`${String(linkedRight).padStart(7)}  of ${linkable} perfumes are linked to their own page of the second source by the service's matcher`);
  console.log(`${String(asked).padStart(7)}  requests answered by the stand-in through the gate; network: ${traps.jailed ? 'jailed (loopback only)' : 'the machine\'s own'}`);
  if (failures.length) {
    console.log(`\n${failures.length} DIFFERENCES between the pages and the world:\n${failures.join('\n')}`);
    process.exit(1);
  }
  console.log('The oracle\'s parsers read from the stand-in exactly what the world describes.');
}

main().catch((err) => { console.error(err.stack || String(err)); process.exit(1); });
