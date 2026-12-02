#!/usr/bin/env node
// Offline only. npm run build; node tools/replay-web-offers.cjs <page-data> [catalog.jsonl]
const fs = require('node:fs');
const path = require('node:path');
const crypto = require('node:crypto');
const root = process.argv[2];
if (!root) throw new Error('Expected the saved page-data directory');
const data = JSON.parse(fs.readFileSync(path.join(root, 'results.json'), 'utf8'));
async function replay() {
let catalog, matcher;
const targets = new Set(), priced = new Set(), unique = new Map(), trialPaths = new Set(), shopSizes = new Set();
const catalogFile = process.argv[3];
let scratch;
if (catalogFile) {
  scratch = fs.mkdtempSync(path.join(process.env.TMPDIR || require('node:os').tmpdir(), 'web-replay-'));
  Object.assign(process.env, { DATABASE_PATH: path.join(scratch, 'catalog.db'), NODE_ENV: 'test', LOG_LEVEL: 'error' });
  const database = require('../dist/database/database').default;
  await database.initialize();
  catalog = require('../dist/catalog/catalog'); matcher = require('../dist/catalog/matcher');
  catalog.initCatalog();
  for (const line of fs.readFileSync(catalogFile, 'utf8').trim().split('\n')) {
    const r = JSON.parse(line);
    catalog.upsertItem({ ...r, mediaKey: null, image: null });
  }
}
const { readProducts, judgeProducts } = require('../dist/catalog/webProducts');
const ranks = new Map();
const firstFor = text => { if (!ranks.has(text)) ranks.set(text, matcher.rank(text, catalog.candidates(text), 'match', 1)[0]); return ranks.get(text); };
let bound = 0, prior = 0, kept = 0;
for (const [i, trial] of data.offers.entries()) {
  if (!['shop', 'brand'].includes(trial.kind)) continue;
  const page = data.pages[trial.url];
  const hash = crypto.createHash('sha1').update(trial.url).digest('hex').slice(0, 16);
  const body = path.join(root, 'pages', `${hash}.body`);
  const products = page.state === 'reachable' && fs.existsSync(body) ? readProducts(fs.readFileSync(body, 'utf8')) : [];
  const matching = products.flatMap(p => p.offers).filter(o => o.size === trial.ml && o.price);
  const prices = new Set(matching.map(o => `${o.price.amount}|${o.price.currency}`));
  const binds = prices.size === 1;
  bound += Number(binds); prior += Number(trial.verdict === 'bound');
  let judgement, target;
  if (catalog) {
    target = matcher.rank(`${trial.house} ${trial.perfume}`, catalog.candidates(`${trial.house} ${trial.perfume}`), 'match', 1)[0]?.row;
    if (!target) throw new Error(`Catalog target missing for ${trial.house} ${trial.perfume}`);
    targets.add(target.id);
    const sold = { house: target.brand, name: target.name, version: target.variant };
    judgement = judgeProducts(products, page.finalUrl || trial.url, {
      sold, market: 'eu', at: Date.parse('2026-12-02T12:00:00Z'),
      names: text => { const first = firstFor(text); return !!first && first.row.id === target.id && !first.houseOnly; },
      knowsHouse: brand => catalog.houseAtFirst(brand, true) !== null,
    });
    if (judgement.offers.some(o => o.ml === trial.ml)) kept++;
    if (judgement.offers.length) priced.add(target.id);
    for (const o of judgement.offers) {
      trialPaths.add(`${target.id}|${trial.url}|${o.ml}`);
      shopSizes.add(`${target.id}|${o.shop}|${o.ml}`);
      unique.set(`${target.id}|${o.link}|${o.ml}`, { perfume: `${target.brand} ${target.name} ${target.variant || ''}`.trim(), ...o });
    }
  }
  console.log(JSON.stringify({ row: i, target: target && { id: target.id, name: target.name, brand: target.brand, variant: target.variant }, judgement, perfume: `${trial.house} ${trial.perfume}`, url: trial.url, ml: trial.ml, bound: binds, prior: trial.verdict, records: products }));
}
console.log(JSON.stringify({ summary: { bound, prior, keptTrialSizes: kept, perfumes: targets.size, priced: priced.size, uniqueOffers: unique.size, trialPaths: trialPaths.size, shopSizes: shopSizes.size, of: data.offers.filter(o => ['shop', 'brand'].includes(o.kind)).length } }));

for (const kept of unique.values()) console.log(JSON.stringify({ kept }));
if (scratch) {
  require('../dist/database/database').default.close?.();
  fs.rmSync(scratch, { recursive: true, force: true });
}
}
replay().catch(err => { console.error(err); process.exitCode = 1; });
