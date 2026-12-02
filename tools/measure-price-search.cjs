#!/usr/bin/env node
/**
 * Measures the web search for prices on real perfumes, through the built service code.
 *
 *   npm run build
 *   node tools/measure-price-search.cjs <catalog.jsonl> <cases.json> <folder>            # asks the gateway: needs AI_GATEWAY_API_KEY
 *   node tools/measure-price-search.cjs <catalog.jsonl> <cases.json> <folder> --replay   # judges the saved answers again: no key, no request
 *
 * <catalog.jsonl>: the catalog's entries, one JSON object a line (id, path, name, brand,
 *   variant, year, gender, rating, votes): the label matcher has to know what the real
 *   service knows, or "names this perfume first" means nothing.
 * <cases.json>: [{ "brand", "name", "variant", "known": { "100": 94 } }, ...]; `known`
 *   (what a shop list asks per size, when there is one) is only printed beside the result.
 * <folder>: every answer is saved there as it came (the model's list, and the pages the
 *   search handed back), one file a perfume. A run costs one search a perfume; a replay
 *   costs nothing, so the rules can be measured again after every change.
 *
 * The key is read from the environment by the service's own settings and is never printed.
 * Start it through the secret manager, e.g. `op run --env-file <references> -- node tools/…`.
 */
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');

const [catalogFile, casesFile, folder, mode] = process.argv.slice(2);
if (!catalogFile || !casesFile || !folder) {
  console.error('usage: node tools/measure-price-search.cjs <catalog.jsonl> <cases.json> <folder> [--replay]');
  process.exit(2);
}
const replay = mode === '--replay';
if (replay && !process.env.AI_GATEWAY_API_KEY) process.env.AI_GATEWAY_API_KEY = 'not-used-in-a-replay-0123456789';
const scratch = fs.mkdtempSync(path.join(os.tmpdir(), 'fragscrape-measure-'));
Object.assign(process.env, { DATABASE_PATH: path.join(scratch, 'measure.db'), NODE_ENV: 'test', LOG_LEVEL: 'error' });

const dist = path.join(__dirname, '..', 'dist');
const database = require(path.join(dist, 'database', 'database.js')).default;
const catalog = require(path.join(dist, 'catalog', 'catalog.js'));
const matcher = require(path.join(dist, 'catalog', 'matcher.js'));
const priceBook = require(path.join(dist, 'catalog', 'prices.js'));
const web = require(path.join(dist, 'catalog', 'webPrices.js'));

const MARKET = 'eu';
const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
const fileOf = (n, item) => path.join(folder, `${String(n).padStart(2, '0')}-${`${item.brand}-${item.name}`.toLowerCase().replace(/[^a-z0-9]+/g, '-').slice(0, 60)}.json`);

(async () => {
  if (!replay && !web.open()) throw new Error('no AI_GATEWAY_API_KEY in the environment');
  fs.mkdirSync(folder, { recursive: true });
  await database.initialize();
  catalog.initCatalog();
  const ids = new Map();
  for (const line of fs.readFileSync(catalogFile, 'utf8').trim().split('\n')) {
    const row = JSON.parse(line);
    ids.set(`${row.brand}|${row.name}|${row.variant ?? ''}`, catalog.upsertItem({ path: row.path, mediaKey: null, image: null, name: row.name, brand: row.brand, variant: row.variant, year: row.year, gender: row.gender, rating: row.rating, votes: row.votes }));
  }
  const cases = JSON.parse(fs.readFileSync(casesFile, 'utf8'));
  // What the gateway was sent and what it answered, as it crossed the wire (never the
  // headers: the key is there). The contract test only assumes this shape.
  let wire = [];
  if (!replay) {
    web.finder.fetch = async (input, init) => {
      const response = await fetch(input, init);
      const sent = typeof init?.body === 'string' ? init.body : null;
      wire.push({ url: String(input?.url ?? input), status: response.status, sent: sent && JSON.parse(sent), answered: await response.clone().text() });
      return response;
    };
  }
  const reasons = {};
  let claims = 0, kept = 0, priced = 0, tokens = 0, searches = 0;
  for (const [n, item] of cases.entries()) {
    const id = ids.get(`${item.brand}|${item.name}|${item.variant ?? ''}`);
    if (!id) { console.log(`\n${item.brand} | ${item.name}: NOT IN THE CATALOG FILE, skipped`); continue; }
    const sold = { house: item.brand, name: item.name, version: item.variant ?? null };
    const file = fileOf(n, item);
    let answer, ms = 0;
    if (replay) {
      if (!fs.existsSync(file)) { console.log(`\n${item.brand} | ${item.name}: no saved answer`); continue; }
      const saved = JSON.parse(fs.readFileSync(file, 'utf8'));
      if (saved.failed) { console.log(`\n${item.brand} | ${item.name}: the search had failed (${saved.failed})`); continue; }
      answer = { offers: saved.offers, pages: new Map(saved.pages), searches: saved.searches, tokens: saved.tokens };
    } else {
      const started = Date.now();
      wire = [];
      try {
        answer = await web.finder.find({ sold, market: MARKET });
      } catch (err) {
        const failed = web.said(err);
        fs.writeFileSync(file, JSON.stringify({ item, failed }, null, 1));
        fs.writeFileSync(file.replace(/\.json$/, '.wire.json'), JSON.stringify(wire, null, 1));
        console.log(`\n${item.brand} | ${item.name}: FAILED: ${failed}`);
        await sleep(3000);
        continue;
      }
      ms = Date.now() - started;
      fs.writeFileSync(file.replace(/\.json$/, '.wire.json'), JSON.stringify(wire, null, 1));
      fs.writeFileSync(file, JSON.stringify({ item, market: MARKET, ms, searches: answer.searches, tokens: answer.tokens, offers: answer.offers, pages: [...answer.pages] }, null, 1));
      await sleep(3000);
    }
    const names = (text) => { const first = matcher.rank(text, catalog.candidates(text), 'match', 1)[0]; return !!first && first.row.id === id && !first.houseOnly; };
    const offers = [];
    console.log(`\n${item.brand} | ${item.name}${item.variant ? ` (${item.variant})` : ''}: ${answer.offers.length} offers listed, ${answer.pages.size} pages, ${answer.searches ?? '?'} searches, ${answer.tokens ?? '?'} tokens${ms ? `, ${(ms / 1000).toFixed(0)} s` : ''}`);
    for (const claim of answer.offers) {
      const verdict = web.judged(claim, answer, sold, MARKET, names);
      claims += 1;
      if (typeof verdict === 'string') reasons[verdict] = (reasons[verdict] ?? 0) + 1;
      else { kept += 1; offers.push(verdict); }
      const page = answer.pages.get(web.sameAddress(claim.url));
      console.log(`   ${typeof verdict === 'string' ? 'OUT ' : 'kept'} ${String(claim.ml).padStart(5)} ml ${String(claim.price).padStart(8)} ${claim.currency} ${claim.kind.padEnd(6)} ${claim.stock.padEnd(7)} ${String(claim.url).replace(/^https?:\/\/(www\.)?/, '').slice(0, 44).padEnd(44)} ${typeof verdict === 'string' ? `| ${verdict}` : ''}`);
      if (typeof verdict === 'string') console.log(`          title ${JSON.stringify((page?.title ?? '').slice(0, 80))} evidence ${JSON.stringify(String(claim.evidence).slice(0, 110))}${page?.updated ? ` changed ${page.updated}` : ''}`);
    }
    const sizes = priceBook.bySize(offers);
    if (sizes.length) priced += 1;
    console.log(`   => ${sizes.map((size) => `${size.ml} ml ${size.price} (${size.shops} shop${size.shops === 1 ? '' : 's'})${item.known?.[size.ml] ? ` [list: ${item.known[size.ml]}, ${size.price >= item.known[size.ml] ? '+' : ''}${Math.round((size.price / item.known[size.ml] - 1) * 100)}%]` : ''}`).join('; ') || 'no price'}`);
    tokens += answer.tokens ?? 0;
    searches += answer.searches ?? 0;
  }
  console.log(`\n${cases.length} perfumes, ${priced} with a price; ${claims} offers listed, ${kept} kept; ${searches} searches, ${tokens} tokens`);
  console.log('left out, by the first rule that says no:');
  for (const [reason, count] of Object.entries(reasons).sort((a, b) => b[1] - a[1])) console.log(`  ${String(count).padStart(4)}  ${reason}`);
})().catch((err) => { console.error(web.said(err)); process.exitCode = 1; }).finally(() => { fs.rmSync(scratch, { recursive: true, force: true }); });
