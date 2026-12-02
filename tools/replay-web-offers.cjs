#!/usr/bin/env node
// Offline only. npm run build; node tools/replay-web-offers.cjs <page-data> [catalog.jsonl]
const fs = require('node:fs');
const path = require('node:path');
const crypto = require('node:crypto');
const root = process.argv[2];
if (!root) throw new Error('Expected the saved page-data directory');
const { readProducts } = require('../dist/catalog/webProducts');
const data = JSON.parse(fs.readFileSync(path.join(root, 'results.json'), 'utf8'));
let bound = 0, prior = 0;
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
  console.log(JSON.stringify({ row: i, perfume: `${trial.house} ${trial.perfume}`, url: trial.url, ml: trial.ml, bound: binds, prior: trial.verdict, records: products }));
}
console.log(JSON.stringify({ summary: { bound, prior, of: data.offers.filter(o => ['shop', 'brand'].includes(o.kind)).length } }));
