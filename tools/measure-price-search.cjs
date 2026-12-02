#!/usr/bin/env node
// Live measurement. npm run build; op run --env-file <references> -- node tools/measure-price-search.cjs <catalog.jsonl> <cases.json> <output-folder>
// Offline measurement uses tools/replay-web-offers.cjs instead. Never save headers.
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const [catalogFile, casesFile, folder] = process.argv.slice(2);
if (!catalogFile || !casesFile || !folder) throw new Error('Expected catalog.jsonl, cases.json and an output folder');
const scratch = fs.mkdtempSync(path.join(os.tmpdir(), 'web-measure-'));
Object.assign(process.env, { DATABASE_PATH: path.join(scratch, 'measure.db'), NODE_ENV: 'test', LOG_LEVEL: 'error' });
const database = require('../dist/database/database').default;
const catalog = require('../dist/catalog/catalog');
const matcher = require('../dist/catalog/matcher');
const web = require('../dist/catalog/webPrices');
(async () => {
  if (!web.open()) throw new Error('AI_GATEWAY_API_KEY is required');
  fs.mkdirSync(folder, { recursive: true });
  await database.initialize(); catalog.initCatalog();
  const ids = new Map();
  for (const line of fs.readFileSync(catalogFile, 'utf8').trim().split('\n')) {
    const r = JSON.parse(line);
    ids.set(`${r.brand}|${r.name}|${r.variant ?? ''}`, catalog.upsertItem({ ...r, mediaKey: null, image: null }));
  }
  let wire = [];
  web.finder.fetch = async (input, init) => {
    const response = await fetch(input, init);
    wire.push({ url: String(input?.url ?? input), status: response.status, sent: typeof init?.body === 'string' ? JSON.parse(init.body) : null, answered: await response.clone().text() });
    return response;
  };
  for (const [i, item] of JSON.parse(fs.readFileSync(casesFile, 'utf8')).entries()) {
    const id = ids.get(`${item.brand}|${item.name}|${item.variant ?? ''}`);
    if (!id) throw new Error(`Catalog target missing for ${item.brand} ${item.name}`);
    const file = path.join(folder, `${String(i).padStart(2, '0')}.json`);
    wire = [];
    try {
      const reading = await web.search({
        sold: { house: item.brand, name: item.name, version: item.variant }, market: 'eu',
        names: text => { const first = matcher.rank(text, catalog.candidates(text), 'match', 1)[0]; return !!first && first.row.id === id && !first.houseOnly; },
        knowsHouse: brand => catalog.houseAtFirst(brand, true) !== null,
      });
      fs.writeFileSync(file, JSON.stringify({ item, reading }, null, 2));
      console.log(`${item.brand} ${item.name}: ${reading.status}`);
    } catch (error) {
      fs.writeFileSync(file, JSON.stringify({ item, failed: web.said(error) }, null, 2));
      console.log(`${item.brand} ${item.name}: ${web.said(error)}`);
    } finally {
      fs.writeFileSync(file.replace(/\.json$/, '.wire.json'), JSON.stringify(wire, null, 2));
    }
    const wait = web.waitFor();
    if (wait) await new Promise(resolve => setTimeout(resolve, wait * 1000));
  }
})().catch(error => { console.error(web.said(error)); process.exitCode = 1; }).finally(() => {
  database.close?.(); fs.rmSync(scratch, { recursive: true, force: true });
});
