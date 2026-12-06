#!/usr/bin/env node
/**
 * The fixed script of requests for the differential replay, made from the world a database
 * was seeded from: the same database gives the same script, byte for byte.
 *
 *   mise exec node@22 -- node tools/e2e/make-script.cjs --db out/seed.db --out out/requests.json
 *
 * The script is a list of scenarios. Each is replayed against a fresh start of the service
 * on a fresh copy of the seeded database (record.cjs), because what a request does to the
 * sources' pace limits and to the database is part of the next request's answer. A scenario:
 *
 *   { name, about, env?: {...extra settings}, db?: [SQL...], slow?: true, steps: [...] }
 *
 * (`slow`: it runs past a minute on purpose.)
 *
 * and a step is one request, or something done to the stand-in between requests:
 *
 *   { name, method, path, auth?: 'key' (default) | 'bearer' | 'none' | 'wrong' | 'wrong-bearer',
 *     headers?, json? | body?, times?: N ({i} in the path counts 1..N) }
 *   { stub: [rules] }           failures and delays of the sources from here on (lib/stub.cjs)
 *   { gate: { view, down } }    a market's proxy goes out, or comes back
 *   { sleepUntil: seconds }     wait until that long after the service's start
 */
const path = require('path');
const { parseArgs, readJson, writeJson, sha256 } = require('./lib/common.cjs');
const { buildWorld } = require('./lib/world.cjs');

const DAY = 86400, HOUR = 3600;

function makeScript(facts) {
  const world = buildWorld({ perfumes: facts.perfumes, seed: facts.seed });
  const P = world.plan;
  const NOW = Math.floor(facts.now / 1000);
  const brand = (p) => world.brandOf(p).name;
  const q = encodeURIComponent;
  const get = (name, target, more = {}) => ({ name, method: 'GET', path: target, ...more });
  const post = (name, target, json, more = {}) => ({ name, method: 'POST', path: target, json, ...more });
  const renderedAt = (p) => NOW - HOUR - ((p.id * 104729) % (60 * DAY));

  // ---------- who is what ----------
  const linked = new Set(P.links.map((p) => p.w));
  const usOffers = new Set(P.offers.us.map((p) => p.w)), euOffers = new Set(P.offers.eu.map((p) => p.w));
  const freshPage = (p) => P.detailAge.get(p.w) < 25 * DAY;
  /** Opened, linked, the second source's page stored: answered from the database alone */
  const full = P.details.filter((p) => freshPage(p) && P.secondDetails.has(p.w));
  const offersAre = (p, market, state) => (market === 'us' ? usOffers : euOffers).has(p.w) && P.offerState(p, market) === state && world.offers(p, market).length >= 2;
  const priced = full.filter((p) => offersAre(p, 'us', 'fresh'));
  const pricedBoth = priced.filter((p) => offersAre(p, 'eu', 'fresh'));
  const noSecondPage = P.links.filter((p) => freshPage(p) && p.sid && !P.secondDetails.has(p.w));
  const unlinked = P.details.filter((p) => freshPage(p) && !linked.has(p.w));
  const stale = P.details.filter((p) => !freshPage(p) && P.secondDetails.has(p.w));
  const opened = new Set(P.details.map((p) => p.w));
  const pictured = new Set([...P.finals, ...P.plainPending, ...P.queued].map((p) => p.w));
  const listed = world.all.filter((p) => p.kind === 'listed' && !opened.has(p.w) && !pictured.has(p.w)).sort((a, b) => (b.votes ?? 0) - (a.votes ?? 0) || a.w - b.w);
  const unopened = listed.filter((p) => p.image && p.votes > 200);
  const unopenedSecond = unopened.filter((p) => p.sid), unopenedAlone = unopened.filter((p) => !p.sid);
  const noPhoto = listed.filter((p) => !p.image);
  const noPhotoAlone = noPhoto.filter((p) => !p.sid);
  const strip = world.all.filter((p) => p.kind === 'strip').sort((a, b) => a.id - b.id);
  const searchAtFirst = P.searchRows.filter((p) => p.atFirst);
  const missingMarked = P.missingAtFirst;
  const marked = new Set(missingMarked.map((p) => p.w));
  const missingUnmarked = P.searchRows.filter((p) => !p.atFirst && !marked.has(p.w));
  const unknown = world.all.filter((p) => p.kind === 'unknown').sort((a, b) => a.w - b.w);
  const finals = P.finals.filter((p) => !P.pinned.has(p.w) && !P.oldModel.has(p.w));
  const pinned = P.finals.filter((p) => P.pinned.has(p.w)), oldModel = P.finals.filter((p) => P.oldModel.has(p.w));
  const accented = full.find((p) => /[^\x00-\x7f]/.test(p.name)) ?? full[0];
  const accentedBrand = full.find((p) => /[^\x00-\x7f]/.test(brand(p))) ?? full[1];
  const apostrophe = full.find((p) => p.name.includes("'")) ?? full[2];
  const bare = (text) => text.normalize('NFKD').replace(/\p{M}/gu, '');
  const typo = (text) => text.replace(/([a-z])([a-z])([a-z]*)$/i, '$2$1$3');
  const label = (p, extra = '') => `${brand(p)} ${world.title(p)}${extra}`;
  const unknownId = facts.perfumes + 4242;
  const [a, b, c, d, e] = full;
  const storedRanking = P.rankings[0], storedBrand = P.brandLists[0];
  const otherBrand = world.brands.find((x) => !P.brandLists.includes(x) && x.members.length >= 30 && x.members.length < 60);

  const scenarios = [];
  // A scenario has to be over well within a minute of the service's start (record.cjs), on a busy machine
  // too: the long ones are cut in two, at a step that does not build on the steps before it. Each part is
  // recorded from its own start.
  const CUTS = {
    'stored-search': 'autocomplete: within a house',
    'stored-match': 'match by POST: one text',
    'stored-images': 'another cut-out',
    'detail-paths': 'known from a search, the first source does not have it (remembered)',
    prices: 'read long ago: answered, and read again behind the answer',
    lists: 'a ranking not stored',
    'source-errors': 'the source has no such page',
  };
  const scenario = (name, about, steps, more = {}) => {
    if (!CUTS[name]) return void scenarios.push({ name, about, ...more, steps });
    let at = steps.findIndex((step) => step.name === CUTS[name]);
    if (at < 1) throw new Error(`${name}: no step "${CUTS[name]}" to cut at`);
    while (at > 0 && !steps[at - 1].name) at--;   // what the stand-in is told for that step goes with it
    scenarios.push({ name: `${name}-1`, about, ...more, steps: steps.slice(0, at) }, { name: `${name}-2`, about, ...more, steps: steps.slice(at) });
  };

  // ---------- answered from the database alone ----------
  scenario('stored-search', 'Health, the documentation, and suggestions while typing, from what the database holds.', [
    get('health', '/health', { auth: 'none' }),
    get('front page redirects to the docs', '/', { auth: 'none' }),
    get('the docs', '/docs/', { auth: 'none' }),
    get('the API description', '/openapi.json', { auth: 'none' }),
    get('autocomplete: a full name', `/api/autocomplete?q=${q(label(a))}`),
    get('autocomplete: a name without its house', `/api/autocomplete?q=${q(world.title(b))}`),
    get('autocomplete: three letters', `/api/autocomplete?q=${q(a.name.slice(0, 3))}`),
    get('autocomplete: a house', `/api/autocomplete?q=${q(brand(a))}`),
    get('autocomplete: limit 1', `/api/autocomplete?q=${q(brand(a))}&limit=1`),
    get('autocomplete: limit 50', `/api/autocomplete?q=${q(brand(a))}&limit=50`),
    get('autocomplete: within a house', `/api/autocomplete?q=${q(c.name.split(' ')[0])}&brand=${q(brand(c))}`),
    get('autocomplete: accents as written', `/api/autocomplete?q=${q(label(accented))}`),
    get('autocomplete: accents left out', `/api/autocomplete?q=${q(bare(label(accented)))}`),
    get('autocomplete: a house with an accent, left out', `/api/autocomplete?q=${q(bare(brand(accentedBrand)))}`),
    get('autocomplete: an apostrophe', `/api/autocomplete?q=${q(label(apostrophe))}`),
    get('autocomplete: upper case', `/api/autocomplete?q=${q(label(d).toUpperCase())}`),
    get('autocomplete: one of a house, limit 3', `/api/autocomplete?q=${q(label(b))}&limit=3`),
    get('autocomplete: asked under another host name (addresses of images follow it)', `/api/autocomplete?q=${q(label(a))}&limit=2`, { headers: { host: 'api.example.test' } }),
  ]);

  scenario('stored-match', 'Labels matched against what the database holds (a label it is not sure of is looked up at the first source).', [
    get('match: a label', `/api/match?text=${q(label(a, ' 100 ml'))}`),
    get('match: a label with ounces and packaging', `/api/match?text=${q(`${label(b)} 3.4 fl oz natural spray vaporisateur`)}`),
    get('match: limit 1', `/api/match?text=${q(label(c))}&limit=1`),
    get('match: limit 10', `/api/match?text=${q(brand(c))}&limit=10`),
    get('match: a concentration, abbreviated', `/api/match?text=${q(`${brand(d)} ${d.name} edp 50ml`)}`),
    get('match: another concentration than stored', `/api/match?text=${q(`${brand(d)} ${d.name} Eau de Toilette`)}`),
    get('match: tester and size noise', `/api/match?text=${q(`TESTER ${label(e)} 2 x 50 ml`)}`),
    post('match by POST: one text', '/api/match', { text: label(a, ' 75ml') }),
    post('match by POST: one text, limit 3', '/api/match', { text: label(b), limit: 3 }),
    post('match by POST: twenty texts', '/api/match', { texts: full.slice(0, 20).map((p, i) => label(p, [' 100 ml', ' edp', ' 50ML', ' 1.7 oz', ''][i % 5])) }),
    post('match by POST: texts with limit 2', '/api/match', { texts: full.slice(20, 24).map((p) => label(p)), limit: 2 }),
  ]);

  scenario('stored-data', 'Perfumes, prices, houses, rankings and the numbers, from what the database holds.', [
    get('perfume: opened before', `/api/perfumes/${a.id}`),
    get('perfume: another', `/api/perfumes/${b.id}`),
    get('perfume: a third', `/api/perfumes/${c.id}`),
    get('perfumes by ids', `/api/perfumes?ids=${full.slice(0, 8).map((p) => p.id).join(',')}`),
    get('perfumes by ids: fifty, with repeats and unknown ones', `/api/perfumes?ids=${[...full.slice(0, 46).map((p) => p.id), full[0].id, unknownId, unknownId + 1, unknownId + 2].join(',')}`),
    get('perfumes by ids with notes', `/api/perfumes?ids=${full.slice(0, 50).map((p) => p.id).join(',')}&include=notes`),
    get('prices: stored', `/api/perfumes/${priced[0].id}/prices`),
    get('prices: for a size', `/api/perfumes/${priced[0].id}/prices?ml=50`),
    get('prices: for a small size', `/api/perfumes/${priced[1].id}/prices?ml=7.5`),
    get('prices: in euros', `/api/perfumes/${pricedBoth[0].id}/prices?currency=EUR`),
    get('prices: in pounds, US shops', `/api/perfumes/${priced[1].id}/prices?currency=GBP&market=us`),
    get('prices: the EU shops', `/api/perfumes/${pricedBoth[0].id}/prices?market=eu`),
    get('prices: the EU shops in dollars', `/api/perfumes/${pricedBoth[0].id}/prices?market=eu&currency=USD&ml=100`),
    get('prices: the market in capitals, no size given', `/api/perfumes/${pricedBoth[0].id}/prices?market=EU&ml=`),
    get('prices: the smallest and the largest size', `/api/perfumes/${priced[2].id}/prices?ml=0.5`),
    get('prices: the largest size', `/api/perfumes/${priced[2].id}/prices?ml=2000`),
    get('prices: lower-case currency', `/api/perfumes/${pricedBoth[1].id}/prices?currency=eur&ml=30`),
    get('prices: in yen, EU shops', `/api/perfumes/${pricedBoth[1].id}/prices?currency=JPY&market=eu`),
    post('prices of a shelf', '/api/prices', { items: pricedBoth.slice(0, 10).map((p, i) => ({ id: p.id, ...(i % 2 ? { ml: 50 } : {}) })) }),
    post('prices of a shelf: fifty, in pounds', '/api/prices', { items: priced.slice(0, 50).map((p) => ({ id: p.id })), currency: 'GBP', market: 'us' }),
    post('prices of a shelf: in euros', '/api/prices', { items: pricedBoth.slice(0, 12).map((p) => ({ id: p.id })), currency: 'EUR' }),
    post('prices of a shelf: EU shops, unknown ids left out', '/api/prices', { items: [...pricedBoth.slice(0, 5).map((p) => ({ id: p.id, ml: 100 })), { id: unknownId }], market: 'eu' }),
    get('a house', `/api/brands/${q(storedBrand.name)}`),
    get('a house, page 1', `/api/brands/${q(storedBrand.name)}?page=1`),
    get('rankings', `/api/rankings?category=${storedRanking.category}`),
    get('rankings: five', `/api/rankings?category=mens&limit=5`),
    get('rankings: page 2', `/api/rankings?category=womens&page=2&limit=100`),
    get('rankings: in production', `/api/rankings?category=mens&production=in-production`),
    get('rankings: limited editions', `/api/rankings?category=womens&edition=limited&limit=3`),
    get('rankings: unisex', `/api/rankings?category=unisex&limit=10`),
    get('stats', '/api/stats'),
    get('health again', '/health', { auth: 'none' }),
  ]);

  const final = finals[0], finalB = finals[1], plain = P.plainPending[0];
  const etag = (p, what) => `"${p.id}-final-${what}-${renderedAt(p)}"`;
  scenario('stored-images', 'Stored cut-outs and photos, in every size, shape and format.', [
    get('cut-out', `/images/${final.id}.webp`, { auth: 'none' }),
    get('cut-out with its current time: cached for a day', `/images/${final.id}.webp?v=7&t=${renderedAt(final)}`, { auth: 'none' }),
    get('cut-out with an old time', `/images/${final.id}.webp?v=7&t=${renderedAt(final) - 5}`, { auth: 'none' }),
    get('cut-out, large', `/images/${final.id}.webp?size=large`, { auth: 'none' }),
    get('cut-out, xl', `/images/${final.id}.webp?size=xl`, { auth: 'none' }),
    get('cut-out, unknown size word', `/images/${final.id}.webp?size=huge`, { auth: 'none' }),
    get('not modified', `/images/${final.id}.webp`, { auth: 'none', headers: { 'if-none-match': etag(final, 'small') } }),
    get('not modified, large', `/images/${final.id}.webp?size=large`, { auth: 'none', headers: { 'if-none-match': etag(final, 'large') } }),
    get('another tag: sent again', `/images/${final.id}.webp`, { auth: 'none', headers: { 'if-none-match': '"something-else"' } }),
    get('as PNG', `/images/${final.id}.png`, { auth: 'none' }),
    get('as JPEG', `/images/${final.id}.jpg`, { auth: 'none' }),
    get('as JPEG, long ending', `/images/${final.id}.jpeg`, { auth: 'none' }),
    get('as AVIF', `/images/${final.id}.avif`, { auth: 'none' }),
    get('trimmed', `/images/${final.id}.webp?fit=trim`, { auth: 'none' }),
    get('trimmed, the old spelling', `/images/${final.id}.webp?trim=1`, { auth: 'none' }),
    get('trimmed, large', `/images/${final.id}.webp?fit=trim&size=large`, { auth: 'none' }),
    get('trimmed with a width', `/images/${final.id}.webp?fit=trim&w=300`, { auth: 'none' }),
    get('trimmed with padding', `/images/${final.id}.webp?fit=trim&w=300&pad=10`, { auth: 'none' }),
    get('trimmed with padding and a ground', `/images/${final.id}.png?fit=trim&w=200&pad=5&bg=ffffff`, { auth: 'none' }),
    get('trimmed, half a percent of padding, short colour', `/images/${final.id}.webp?fit=trim&pad=2.5&bg=0af`, { auth: 'none' }),
    get('trimmed JPEG', `/images/${final.id}.jpg?fit=trim&w=640&pad=25&bg=F0F0F0`, { auth: 'none' }),
    get('trimmed AVIF', `/images/${final.id}.avif?fit=trim&w=160`, { auth: 'none' }),
    get('square with a width', `/images/${final.id}.webp?w=96`, { auth: 'none' }),
    get('square: a width between two steps', `/images/${final.id}.webp?w=500`, { auth: 'none' }),
    get('square: wider than the picture', `/images/${final.id}.webp?w=5000`, { auth: 'none' }),
    get('square on a ground', `/images/${final.id}.webp?fit=square&bg=202020`, { auth: 'none' }),
    get('made to order, not modified', `/images/${final.id}.webp?fit=trim&w=300`, { auth: 'none', headers: { 'if-none-match': etag(final, 'webp-320-trim') } }),
    get('the same once more (from memory)', `/images/${final.id}.webp?fit=trim&w=300`, { auth: 'none' }),
    get('another cut-out', `/images/${finalB.id}.webp?fit=trim`, { auth: 'none' }),
    ...(pinned[0] ? [get('a cut-out put in by hand', `/images/${pinned[0].id}.webp`, { auth: 'none' }), get('its perfume', `/api/perfumes/${pinned[0].id}`)] : []),
    ...(oldModel[0] ? [get('a cut-out from an older recipe (queued again)', `/images/${oldModel[0].id}.webp`, { auth: 'none' })] : []),
    get('a photo waiting for its cut-out', `/images/${plain.id}.webp`, { auth: 'none' }),
    get('...large', `/images/${plain.id}.webp?size=large`, { auth: 'none' }),
    get('...trimmed', `/images/${plain.id}.webp?fit=trim&w=240`, { auth: 'none' }),
    get('...as PNG', `/images/${plain.id}.png?w=96`, { auth: 'none' }),
    get('...not modified', `/images/${plain.id}.webp`, { auth: 'none', headers: { 'if-none-match': `"${plain.id}-plain-small-"` } }),
    get('a perfume without a photo', `/images/${noPhotoAlone[0].id}.webp`, { auth: 'none' }),
    get('an id nobody has', `/images/${unknownId}.webp`, { auth: 'none' }),
    get('id 0', '/images/0.webp', { auth: 'none' }),
    get('not a number', '/images/abc.webp', { auth: 'none' }),
    get('an ending that is not served', `/images/${final.id}.gif`, { auth: 'none' }),
    get('w: not a number', `/images/${final.id}.webp?w=wide`, { auth: 'none' }),
    get('w: zero', `/images/${final.id}.webp?w=0`, { auth: 'none' }),
    get('w: six digits', `/images/${final.id}.webp?w=100000`, { auth: 'none' }),
    get('fit: unknown', `/images/${final.id}.webp?fit=cover`, { auth: 'none' }),
    get('pad: too much', `/images/${final.id}.webp?fit=trim&pad=26`, { auth: 'none' }),
    get('pad: two decimals', `/images/${final.id}.webp?fit=trim&pad=2.55`, { auth: 'none' }),
    get('bg: not a colour', `/images/${final.id}.webp?bg=white`, { auth: 'none' }),
    get('bg: four digits', `/images/${final.id}.png?bg=ffff`, { auth: 'none' }),
    get('with an API key all the same', `/images/${final.id}.webp`),
    get('health: the queue', '/health', { auth: 'none' }),
  ]);

  // ---------- what is refused before anything is looked up ----------
  scenario('validation-search', 'Missing and wrong keys, and every kind of invalid search and match.', [
    get('no key', '/api/stats', { auth: 'none' }),
    get('a wrong key', '/api/stats', { auth: 'wrong' }),
    get('a wrong bearer token', '/api/stats', { auth: 'wrong-bearer' }),
    get('the key as a bearer token', '/api/stats', { auth: 'bearer' }),
    get('a key that is too short', '/api/stats', { auth: 'none', headers: { 'x-api-key': 'short' } }),
    get('an empty Authorization header', '/api/stats', { auth: 'none', headers: { authorization: 'Bearer ' } }),
    get('Basic instead of Bearer', '/api/stats', { auth: 'none', headers: { authorization: 'Basic dXNlcjpwYXNz' } }),
    get('the key in the address is not read', '/api/stats?api_key=e2e-harness-key-0123456789abcdef', { auth: 'none' }),
    get('autocomplete: no q', '/api/autocomplete'),
    get('autocomplete: empty q', '/api/autocomplete?q='),
    get('autocomplete: one letter', '/api/autocomplete?q=a'),
    get('autocomplete: q too long', `/api/autocomplete?q=${'x'.repeat(400)}`),
    get('autocomplete: limit 0', '/api/autocomplete?q=rose&limit=0'),
    get('autocomplete: limit 51', '/api/autocomplete?q=rose&limit=51'),
    get('autocomplete: limit not a number', '/api/autocomplete?q=rose&limit=many'),
    get('autocomplete: limit with a fraction', '/api/autocomplete?q=rose&limit=2.5'),
    get('autocomplete: q twice', '/api/autocomplete?q=rose&q=noir'),
    get('autocomplete: brand too long', `/api/autocomplete?q=rose&brand=${'b'.repeat(300)}`),
    get('match: no text', '/api/match'),
    get('match: empty text', '/api/match?text='),
    get('match: text too long', `/api/match?text=${'y'.repeat(1200)}`),
    get('match: limit 11', '/api/match?text=rose&limit=11'),
    get('match: limit negative', '/api/match?text=rose&limit=-1'),
    post('match by POST: nothing', '/api/match', {}),
    post('match by POST: both text and texts', '/api/match', { text: 'rose', texts: ['noir'] }),
    post('match by POST: twenty-one texts', '/api/match', { texts: Array.from({ length: 21 }, (_, i) => `rose ${i}`) }),
    post('match by POST: no texts in the list', '/api/match', { texts: [] }),
    post('match by POST: texts not a list', '/api/match', { texts: 'rose' }),
    post('match by POST: a number as text', '/api/match', { text: 5 }),
    post('match by POST: an empty text among others', '/api/match', { texts: ['rose', ''] }),
    post('match by POST: limit 0', '/api/match', { text: 'rose', limit: 0 }),
    post('match by POST: a text too long', '/api/match', { text: 'y'.repeat(2001) }),
    post('match by POST: a limit as text', '/api/match', { text: 'rose', limit: '3' }),
    { name: 'match by POST: not JSON', method: 'POST', path: '/api/match', body: '{"text": "rose"', headers: { 'content-type': 'application/json' } },
    { name: 'match by POST: a form', method: 'POST', path: '/api/match', body: 'text=rose', headers: { 'content-type': 'application/x-www-form-urlencoded' } },
    { name: 'match by POST: no body', method: 'POST', path: '/api/match' },
  ]);

  scenario('validation-data', 'Every kind of invalid request for perfumes, prices, houses and rankings; addresses that do not exist.', [
    get('perfumes: no ids', '/api/perfumes'),
    get('perfumes: empty ids', '/api/perfumes?ids='),
    get('perfumes: letters', '/api/perfumes?ids=1,two,3'),
    get('perfumes: a trailing comma', '/api/perfumes?ids=1,2,'),
    get('perfumes: fifty-one ids', `/api/perfumes?ids=${Array.from({ length: 51 }, (_, i) => i + 1).join(',')}`),
    get('perfumes: an unknown include', '/api/perfumes?ids=1,2&include=prices'),
    get('perfumes: include with spaces and an empty part', '/api/perfumes?ids=1&include=%20notes%20,'),
    get('perfume: letters', '/api/perfumes/abc'),
    get('perfume: zero', '/api/perfumes/0'),
    get('perfume: negative', '/api/perfumes/-3'),
    get('perfume: a fraction', '/api/perfumes/1.5'),
    get('perfume: nobody has this id', `/api/perfumes/${unknownId}`),
    get('perfume: a number too large', '/api/perfumes/99999999999999999999'),
    get('prices: nobody has this id', `/api/perfumes/${unknownId}/prices`),
    get('prices: ml too small', `/api/perfumes/${a.id}/prices?ml=0.1`),
    get('prices: ml too large', `/api/perfumes/${a.id}/prices?ml=2001`),
    get('prices: ml not a number', `/api/perfumes/${a.id}/prices?ml=big`),
    get('prices: a four-letter currency', `/api/perfumes/${a.id}/prices?currency=EURO`),
    get('prices: a currency nobody has', `/api/perfumes/${priced[0].id}/prices?currency=XXX`),
    get('prices: digits as a currency', `/api/perfumes/${a.id}/prices?currency=123`),
    get('prices: an unknown market', `/api/perfumes/${a.id}/prices?market=asia`),
    get('prices: letters as id', '/api/perfumes/abc/prices'),
    post('shelf: nothing', '/api/prices', {}),
    post('shelf: no items', '/api/prices', { items: [] }),
    post('shelf: fifty-one items', '/api/prices', { items: Array.from({ length: 51 }, (_, i) => ({ id: i + 1 })) }),
    post('shelf: an item without an id', '/api/prices', { items: [{ ml: 50 }] }),
    post('shelf: an id as text', '/api/prices', { items: [{ id: 'one' }] }),
    post('shelf: ml out of range', '/api/prices', { items: [{ id: 1, ml: 5000 }] }),
    post('shelf: an unknown market', '/api/prices', { items: [{ id: 1 }], market: 'moon' }),
    post('shelf: a currency nobody has', '/api/prices', { items: [{ id: priced[0].id }], currency: 'XXX' }),
    post('shelf: items not a list', '/api/prices', { items: 'all' }),
    get('house: page 0', `/api/brands/${q(storedBrand.name)}?page=0`),
    get('house: page 501', `/api/brands/${q(storedBrand.name)}?page=501`),
    get('house: page not a number', `/api/brands/${q(storedBrand.name)}?page=two`),
    get('house: a name too long', `/api/brands/${'h'.repeat(300)}`),
    get('rankings: no category', '/api/rankings'),
    get('rankings: an unknown category', '/api/rankings?category=kids'),
    get('rankings: page 101', '/api/rankings?category=mens&page=101'),
    get('rankings: limit 101', '/api/rankings?category=mens&limit=101'),
    get('rankings: limit 0', '/api/rankings?category=mens&limit=0'),
    get('rankings: unknown production', '/api/rankings?category=mens&production=sometimes'),
    get('rankings: unknown edition', '/api/rankings?category=mens&edition=rare'),
    get('an address under /api that does not exist', '/api/nothing'),
    get('...with a query', '/api/nothing?here=1&there=2'),
    get('an address outside /api that does not exist', '/nothing/at/all', { auth: 'none' }),
    get('under a perfume', `/api/perfumes/${a.id}/reviews`),
    { name: 'POST where only GET is', method: 'POST', path: '/api/autocomplete?q=rose', json: {} },
    { name: 'PUT', method: 'PUT', path: '/api/match', json: { text: 'rose' } },
    { name: 'DELETE', method: 'DELETE', path: `/api/perfumes/${a.id}` },
    { name: 'GET where only POST is', method: 'GET', path: '/api/prices' },
    { name: 'HEAD of a route', method: 'HEAD', path: '/api/stats' },
    { name: 'HEAD of health', method: 'HEAD', path: '/health', auth: 'none' },
    { name: 'OPTIONS (a browser asking first)', method: 'OPTIONS', path: '/api/stats', auth: 'none', headers: { origin: 'https://example.org', 'access-control-request-method': 'GET', 'access-control-request-headers': 'x-api-key' } },
    get('with an Origin', '/api/stats', { headers: { origin: 'https://example.org' } }),
    get('an unknown address without a key', '/api/nothing', { auth: 'none' }),
    get('a dot-dot address', '/api/perfumes/../stats'),
    get('an encoded slash in a house name', '/api/brands/a%2Fb'),
    get('health with a query', '/health?x=1', { auth: 'none' }),
  ]);

  scenario('rate-limit', 'The limit on /api, set to five a minute for this one start.', [
    ...Array.from({ length: 4 }, (_, i) => get(`request ${i + 1}`, '/api/stats')),
    get('request 5, without a key: counted all the same', '/api/stats', { auth: 'none' }),
    get('request 6: over the limit', '/api/stats'),
    get('request 7: over the limit, another route', `/api/perfumes/${a.id}`),
    post('request 8: over the limit, by POST', '/api/match', { text: 'rose' }),
    get('health is not under the limit', '/health', { auth: 'none' }),
    get('images are not under it either', `/images/${final.id}.webp`, { auth: 'none' }),
    get('nor the API description', '/openapi.json', { auth: 'none' }),
  ], { env: { RATE_LIMIT_MAX_REQUESTS: '5' } });

  scenario('image-limits', 'The two limits of the image route: 300 new images and 600 made-to-order ones a minute.', [
    get('300 images that would start work, then one more', `/images/${noPhotoAlone[1].id}.webp`, { auth: 'none', times: 301 }),
    get('a stored cut-out is still served', `/images/${final.id}.webp`, { auth: 'none' }),
    get('600 different made-to-order images, then one more', `/images/${final.id}.webp?w=96&bg={i:hex6}`, { auth: 'none', times: 601 }),
    get('one made before is still served', `/images/${final.id}.webp?w=96&bg=000001`, { auth: 'none' }),
    get('a stored cut-out is still served', `/images/${final.id}.webp?size=large`, { auth: 'none' }),
  ]);

  // ---------- what needs a source ----------
  const [u1, u2, u3, u4] = unknown.filter((p) => p.name.split(' ').length >= 2);
  scenario('search', 'Texts the database cannot answer by itself: the first source is searched.', [
    get('autocomplete: nothing like it anywhere', '/api/autocomplete?q=zzqx%20vrrkt'),
    get('...asked again: remembered', '/api/autocomplete?q=zzqx%20vrrkt'),
    get('autocomplete: a perfume only the source knows', `/api/autocomplete?q=${q(label(u1))}`),
    get('...asked again: now in the database', `/api/autocomplete?q=${q(label(u1))}`),
    get('autocomplete: a typing error', `/api/autocomplete?q=${q(typo(label(a)))}`),
    get('match: a perfume only the source knows', `/api/match?text=${q(label(u2, ' 100 ml'))}`),
    get('...asked again', `/api/match?text=${q(label(u2, ' 100 ml'))}`),
    post('match by POST: known and unknown ones together', '/api/match', { texts: [label(a), label(u3), 'zzqx vrrkt 50 ml', label(u4, ' edt')] }),
    get('health', '/health', { auth: 'none' }),
  ]);

  scenario('detail', 'Perfumes whose pages are not stored yet, or only in part.', [
    get('opened before, the second source\'s page not read yet', `/api/perfumes/${noSecondPage[0].id}`),
    get('...again', `/api/perfumes/${noSecondPage[0].id}`),
    get('never opened: the first source is asked', `/api/perfumes/${unopenedAlone[0].id}`),
    get('...again: stored now', `/api/perfumes/${unopenedAlone[0].id}`),
    get('never opened, and the second source has it too', `/api/perfumes/${unopenedSecond[0].id}`),
    get('...again', `/api/perfumes/${unopenedSecond[0].id}`),
    get('opened before, never linked to the second source', `/api/perfumes/${unlinked[0].id}`),
    get('...again', `/api/perfumes/${unlinked[0].id}`),
    get('health', '/health', { auth: 'none' }),
  ]);

  scenario('detail-batch', 'Several perfumes at once, some of them never opened: notes are read ahead.', [
    get('ids, some never opened', `/api/perfumes?ids=${[a.id, unopened[2].id, b.id, unopened[3].id, unopened[4].id, unopened[5].id, unknownId].join(',')}`),
    get('the same with notes: some are still to come', `/api/perfumes?ids=${[a.id, unopened[2].id, b.id, unopened[3].id, unopened[4].id, unopened[5].id, unknownId].join(',')}&include=notes`),
    get('...again: more are there', `/api/perfumes?ids=${[a.id, unopened[2].id, b.id, unopened[3].id, unopened[4].id, unopened[5].id, unknownId].join(',')}&include=notes`),
    get('one of them by itself', `/api/perfumes/${unopened[2].id}`),
  ]);

  scenario('detail-paths', 'Entries without a page address: known from a strip, or from the second source\'s search.', [
    get('known from a strip: its page is searched for', `/api/perfumes/${strip[0].id}`),
    get('...again', `/api/perfumes/${strip[0].id}`),
    get('known from a search, and the first source has it', `/api/perfumes/${searchAtFirst[0].id}`),
    get('...again', `/api/perfumes/${searchAtFirst[0].id}`),
    get('known from a search, the first source does not have it (remembered)', `/api/perfumes/${missingMarked[0].id}`),
    get('...again', `/api/perfumes/${missingMarked[0].id}`),
    get('known from a search, not looked for yet', `/api/perfumes/${missingUnmarked[0].id}`),
    get('...again', `/api/perfumes/${missingUnmarked[0].id}`),
  ]);

  scenario('detail-stale', 'A page read long ago: answered at once, read again behind the answer.', [
    get('opened long ago', `/api/perfumes/${stale[0].id}`),
    get('...again', `/api/perfumes/${stale[0].id}`),
    get('ids with notes, one of them old', `/api/perfumes?ids=${[stale[1].id, a.id].join(',')}&include=notes`),
  ]);

  const pricesOf = (state, market) => P.offers[market].filter((p) => P.offerState(p, market) === state && world.offers(p, market).length >= 2);
  const neverPriced = unopened.filter((p) => world.offers(p, 'us').length >= 2 && world.offers(p, 'eu').length >= 2);
  const neverPricedNone = unopened.filter((p) => world.offers(p, 'us').length === 0 && world.offers(p, 'eu').length === 0);
  scenario('prices', 'Offers that are not stored, old, gone, or could not be read.', [
    get('never read: the US shops are asked', `/api/perfumes/${neverPriced[0].id}/prices`),
    get('...again', `/api/perfumes/${neverPriced[0].id}/prices`),
    get('never read, in euros: the EU shops are asked first', `/api/perfumes/${neverPriced[1].id}/prices?currency=EUR`),
    get('never read, no shop lists it', `/api/perfumes/${neverPricedNone[0].id}/prices`),
    get('read long ago: answered, and read again behind the answer', `/api/perfumes/${pricesOf('stale', 'us')[0].id}/prices`),
    get('...again', `/api/perfumes/${pricesOf('stale', 'us')[0].id}/prices`),
    get('no longer listed: the last price seen', `/api/perfumes/${pricesOf('gone', 'us')[0].id}/prices`),
    get('could not be read lately', `/api/perfumes/${P.offers.us.find((p) => P.offerState(p, 'us') === 'unread').id}/prices`),
    get('health', '/health', { auth: 'none' }),
  ]);

  scenario('prices-shelf', 'A shelf with perfumes whose offers are still to be read: nothing is waited for.', [
    post('a shelf, half of it never read', '/api/prices', { items: [priced[0], neverPriced[2], priced[1], neverPriced[3], neverPriced[4]].map((p) => ({ id: p.id })) }),
    post('...again', '/api/prices', { items: [priced[0], neverPriced[2], priced[1], neverPriced[3], neverPriced[4]].map((p) => ({ id: p.id })) }),
    post('the same shelf, EU shops', '/api/prices', { items: [pricedBoth[0], neverPriced[2], neverPriced[3]].map((p) => ({ id: p.id, ml: 50 })), market: 'eu' }),
    post('...again', '/api/prices', { items: [pricedBoth[0], neverPriced[2], neverPriced[3]].map((p) => ({ id: p.id, ml: 50 })), market: 'eu' }),
    get('health: the queue', '/health', { auth: 'none' }),
  ]);

  scenario('prices-rates', 'No exchange rates stored: they are read when a currency is asked for.', [
    get('in dollars: no rates needed', `/api/perfumes/${priced[0].id}/prices`),
    get('in pounds: the rates are read', `/api/perfumes/${priced[0].id}/prices?currency=GBP&market=us`),
    get('...again: stored now', `/api/perfumes/${priced[0].id}/prices?currency=GBP&market=us`),
    get('a currency nobody has', `/api/perfumes/${priced[0].id}/prices?currency=XXX`),
    post('a shelf in francs', '/api/prices', { items: priced.slice(0, 3).map((p) => ({ id: p.id })), currency: 'CHF', market: 'us' }),
  ], { db: ['DELETE FROM exchange_rates'] });

  scenario('prices-no-rates', 'No exchange rates stored, and the bank does not answer.', [
    { stub: [{ host: 'rates', action: 'error' }] },
    get('in dollars: no rates needed', `/api/perfumes/${priced[0].id}/prices`),
    get('in pounds: cannot be given', `/api/perfumes/${priced[0].id}/prices?currency=GBP&market=us`),
    get('...again: the bank is not asked again so soon', `/api/perfumes/${priced[0].id}/prices?currency=GBP&market=us`),
    get('in euros from the EU shops: no rates needed', `/api/perfumes/${pricedBoth[0].id}/prices?currency=EUR`),
    get('EU shops, no currency named', `/api/perfumes/${pricedBoth[0].id}/prices?market=eu`),
    post('a shelf in pounds', '/api/prices', { items: priced.slice(0, 2).map((p) => ({ id: p.id })), currency: 'GBP', market: 'us' }),
  ], { db: ['DELETE FROM exchange_rates'] });

  scenario('lists', 'Houses and rankings that are not stored, or stored long ago.', [
    get('a house not stored', `/api/brands/${q(otherBrand.name)}`),
    get('...again', `/api/brands/${q(otherBrand.name)}`),
    get('its second page', `/api/brands/${q(otherBrand.name)}?page=2`),
    get('a house nobody knows', '/api/brands/Zzqx%20Vrrkt'),
    get('a ranking not stored', '/api/rankings?category=unisex&page=3&limit=5'),
    get('a ranking with both filters', '/api/rankings?category=mens&production=discontinued&edition=collectors&limit=5'),
    get('a ranking stored two days ago: answered, read again behind the answer', '/api/rankings?category=mens&limit=3'),
    get('...again', '/api/rankings?category=mens&limit=3'),
    get('a house stored in lower case', `/api/brands/${q(storedBrand.name.toLowerCase())}`),
  ], { db: ["UPDATE list_cache SET fetched_at = datetime(fetched_at, '-2 days') WHERE key = 'rank:mens:1:all:all'"] });

  const needsSource = [
    get('a perfume never opened', `/api/perfumes/${unopened[6].id}`),
    get('a stored one is answered all the same', `/api/perfumes/${a.id}`),
    get('a text the database cannot answer', '/api/autocomplete?q=zzqx%20vrrkt'),
    get('a match the database cannot answer', `/api/match?text=${q(label(u1))}`),
    get('prices never read', `/api/perfumes/${neverPriced[5].id}/prices`),
    get('prices never read, EU shops', `/api/perfumes/${neverPriced[5].id}/prices?market=eu`),
    post('a shelf never read', '/api/prices', { items: [{ id: neverPriced[6].id }, { id: priced[0].id }] }),
    get('a house not stored', `/api/brands/${q(otherBrand.name)}`),
    get('a ranking not stored', '/api/rankings?category=unisex&page=4'),
    get('ids with notes, one never opened', `/api/perfumes?ids=${[a.id, unopened[7].id].join(',')}&include=notes`),
    get('a photo never downloaded', `/images/${unopened[8].id}.webp`, { auth: 'none' }),
    get('health', '/health', { auth: 'none' }),
  ];
  scenario('busy-paused', 'The first source refused not long ago: it is not asked for another 25 minutes.', needsSource,
    { db: ["INSERT OR REPLACE INTO upstream_state (key, value) VALUES ('first:paused_until', '{anchorMs}' + 1500000), ('first:refusals', '1')"] });
  scenario('busy-budget', 'The first source\'s hourly budget is used up.', needsSource,
    { db: ["WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 140) INSERT INTO upstream_requests (source, at) SELECT 'first', {anchor} - 900 - i FROM n"] });

  for (const [name, action, about] of [['refused-403', 'refuse', 'answers 403'], ['refused-429', 'tooMany', 'answers 429'], ['refused-bot-check', 'botCheck', 'answers with its "Just a moment" page']]) {
    scenario(name, `The first source ${about}: the service stops asking.`, [
      { stub: [{ host: 'first', view: 'us', action, times: 1 }] },
      get('a perfume never opened: the request is refused', `/api/perfumes/${unopened[9].id}`),
      get('another: not asked at all now', `/api/perfumes/${unopened[10].id}`),
      get('a text the database cannot answer', '/api/autocomplete?q=zzqx%20vrrkt'),
      get('prices never read: the EU way is still open', `/api/perfumes/${neverPriced[7].id}/prices?market=eu`),
      get('a stored one', `/api/perfumes/${a.id}`),
      get('health', '/health', { auth: 'none' }),
    ]);
  }

  scenario('source-errors', 'Pages of the first source that are not what was asked for.', [
    { stub: [{ host: 'first', path: `/Perfumes/${unopened[11].path}`, action: 'error', times: 1 }] },
    get('the source answers 500', `/api/perfumes/${unopened[11].id}`),
    get('...again: the page is there now', `/api/perfumes/${unopened[11].id}`),
    { stub: [{ host: 'first', path: `/Perfumes/${unopened[12].path}`, action: 'errorPage', times: 1 }] },
    get('the source answers 200 with an error page', `/api/perfumes/${unopened[12].id}`),
    { stub: [{ host: 'first', path: `/Perfumes/${unopened[13].path}`, action: 'notFound' }] },
    get('the source has no such page', `/api/perfumes/${unopened[13].id}`),
    { stub: [{ host: 'first', path: `/Perfumes/${unopened[14].path}`, action: 'empty', times: 1 }] },
    get('the source answers with an empty page', `/api/perfumes/${unopened[14].id}`),
    { stub: [{ host: 'first', path: `/Perfumes/${unopened[15].path}`, action: 'reset', times: 1 }] },
    get('the connection is dropped', `/api/perfumes/${unopened[15].id}`),
    { stub: [{ host: 'first', latencyMs: 700 }] },
    get('the first source takes 0.7 s', `/api/perfumes/${unopened[16].id}`),
    { stub: [] },
    get('health', '/health', { auth: 'none' }),
  ]);

  scenario('source-errors-offers', 'Offers pages and the second source failing.', [
    { stub: [{ host: 'first', path: '/prices', action: 'error', times: 1 }] },
    get('the offers page answers 500', `/api/perfumes/${neverPriced[8].id}/prices`),
    get('...again: not asked again so soon', `/api/perfumes/${neverPriced[8].id}/prices`),
    { stub: [{ host: 'first', path: '/prices', action: 'empty', times: 1 }] },
    get('the offers page is not an offers page', `/api/perfumes/${neverPriced[9].id}/prices`),
    { stub: [{ host: 'second', action: 'error' }] },
    get('the second source answers 500', `/api/perfumes/${noSecondPage[1].id}`),
    get('...again', `/api/perfumes/${noSecondPage[1].id}`),
    { stub: [{ host: 'second', action: 'refuse' }] },
    get('the second source refuses', `/api/perfumes/${noSecondPage[2].id}`),
    get('another perfume: the second source is left alone', `/api/perfumes/${noSecondPage[3].id}`),
    { stub: [] },
  ]);

  scenario('source-silent', 'A source that does not answer at all.', [
    { stub: [{ host: 'first', path: `/Perfumes/${unopened[17].path}`, action: 'hang', times: 1 }] },
    get('the first source never answers (the service gives up after 25 s)', `/api/perfumes/${unopened[17].id}`),
    { stub: [] },
    get('...again: answered now', `/api/perfumes/${unopened[17].id}`),
  ]);

  scenario('proxy-down', 'The proxy to the EU shops is out.', [
    { gate: { view: 'eu', down: true } },
    get('EU shops, never read', `/api/perfumes/${neverPriced[10].id}/prices?market=eu`),
    get('...again: the way rests', `/api/perfumes/${neverPriced[10].id}/prices?market=eu`),
    get('in euros: the EU shops come first and cannot be asked', `/api/perfumes/${neverPriced[11].id}/prices?currency=EUR`),
    get('US shops are read as ever', `/api/perfumes/${neverPriced[11].id}/prices`),
    get('health: the markets', '/health', { auth: 'none' }),
    { gate: { view: 'eu', down: false } },
    get('the proxy is back, the way still rests', `/api/perfumes/${neverPriced[10].id}/prices?market=eu`),
  ]);

  const queued = P.queued[0], secondPhoto = unopenedSecond.find((p) => world.second(p).photo && p !== unopenedSecond[0]);
  scenario('images-new', 'Photos that have to be downloaded first.', [
    get('queued, nothing stored: the photo is downloaded', `/images/${queued.id}.webp`, { auth: 'none' }),
    get('...again: stored now', `/images/${queued.id}.webp`, { auth: 'none' }),
    get('...large', `/images/${queued.id}.webp?size=large`, { auth: 'none' }),
    get('...trimmed', `/images/${queued.id}.webp?fit=trim&w=240`, { auth: 'none' }),
    get('never asked for, made to order at once', `/images/${unopened[18].id}.png?fit=trim&w=160&bg=fff`, { auth: 'none' }),
    get('a perfume the second source has a photo of too', `/images/${secondPhoto.id}.webp`, { auth: 'none' }),
    { stub: [{ host: 'media', action: 'notFound' }, { host: 'secondMedia', action: 'notFound' }] },
    get('the photo host has no such photo', `/images/${unopenedAlone[3].id}.webp`, { auth: 'none' }),
    { stub: [] },
    get('its perfume says a photo is pending', `/api/autocomplete?q=${q(label(unopenedAlone[3]))}&limit=1`),
    get('health: the queue', '/health', { auth: 'none' }),
  ]);

  scenario('counts', 'What the sources say they list is read again a minute after the start (slow: 90 s; by then the limit\'s first minute is over too).', [
    get('stats: the stored counts', '/api/stats'),
    { sleepUntil: 85 },
    get('stats: read again from the first source', '/api/stats'),
    get('health', '/health', { auth: 'none' }),
  ], { slow: true, db: ["UPDATE source_counts SET fetched_at = fetched_at - 2 * 86400, data = replace(data, '\"brands\":', '\"brands\":1') WHERE source = 'first'"] });

  return { meta: { perfumes: facts.perfumes, seed: facts.seed, now: facts.now, seedSha256: facts.sha256 }, scenarios };
}

if (require.main === module) {
  const args = parseArgs();
  if (!args.db || !args.out) { console.error('usage: make-script.cjs --db seed.db --out requests.json'); process.exit(2); }
  const script = makeScript(readJson(`${path.resolve(String(args.db))}.json`));
  writeJson(String(args.out), script);
  const steps = script.scenarios.reduce((n, s) => n + s.steps.filter((step) => step.path).reduce((m, step) => m + (step.times ?? 1), 0), 0);
  console.log(`${args.out}: ${script.scenarios.length} scenarios, ${steps} requests, sha256 ${sha256(JSON.stringify(script)).slice(0, 16)}`);
}

module.exports = { makeScript };
