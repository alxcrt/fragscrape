#!/usr/bin/env node
const fs = require('node:fs');
const path = require('node:path');
const [catalogFile, queriesFile, pagesFile, beforeDir, afterDir, outputDir, only = 'all'] = process.argv.slice(2);
if (!outputDir) throw new Error('Expected catalog.jsonl, queries.json, pages.json, before-dist, after-dist and output-folder');
if (!['all', 'labels', 'autocomplete', 'shops'].includes(only)) throw new Error('Unknown case list');
fs.mkdirSync(outputDir, { recursive: true });
const scratch = fs.mkdtempSync(path.join(path.resolve(outputDir), 'catalog-'));
Object.assign(process.env, { DATABASE_PATH: path.join(scratch, 'catalog.db'), NODE_ENV: 'test', LOG_LEVEL: 'error' });
const load = (dir, file) => require(path.resolve(dir, file));
const database = load(afterDir, 'database/database').default;
const catalog = load(afterDir, 'catalog/catalog');
const { normalizeText } = load(afterDir, 'catalog/normalize');
const before = load(beforeDir, 'catalog/matcher');
const after = load(afterDir, 'catalog/matcher');
const entries = fs.readFileSync(catalogFile, 'utf8').trim().split('\n').map(line => JSON.parse(line));
const queries = JSON.parse(fs.readFileSync(queriesFile, 'utf8'));
const pages = JSON.parse(fs.readFileSync(pagesFile, 'utf8')).offers.filter(row => row.verdict === 'bound');
const plain = name => name.replace(/\s*\((?:18|19|20)\d{2}\)\s*$/, '');
const label = row => [row.brand, row.name, row.variant].filter(Boolean).join(' ');
const view = ranked => ranked ? { id: ranked.row.id, label: label(ranked.row), score: ranked.score } : null;
(async () => {
  await database.initialize();
  catalog.initCatalog();
  const rows = entries.map(row => catalog.getById(catalog.upsertItem({ ...row, mediaKey: null, image: null })));
  if (catalog.count() !== entries.length) throw new Error(`Imported ${catalog.count()} of ${entries.length} rows`);
  const lists = { labels: [], autocomplete: queries.map(text => ({ text, mode: 'autocomplete' })), shops: [] };
  for (const row of rows) {
    const name = plain(row.name);
    const variant = row.variant ?? '';
    for (const house of [true, false]) {
      const start = [house ? row.brand : '', name].filter(Boolean).join(' ');
      lists.labels.push({ text: `${start} ${variant}`.trim(), mode: 'match', expected: row.id, form: house ? 'house' : 'name' });
      const versions = variant ? [variant.replace(/eau de parfum/gi, 'edp').replace(/eau de toilette/gi, 'edt').replace(/eau de cologne/gi, 'edc')] : ['edp', 'edt'];
      for (const version of versions) lists.labels.push({ text: `${start} 100 ml ${version}`, mode: 'match', expected: row.id, form: house ? 'house-shop' : 'name-shop' });
    }
  }
  for (const page of pages) {
    const name = page.bound.recordName;
    if (!name) throw new Error('A bound page has no recordName');
    const houseWords = normalizeText(page.house).split(' ');
    const nameWords = new Set(normalizeText(name).split(' '));
    lists.shops.push({
      text: houseWords.every(word => nameWords.has(word)) ? name : `${page.house} ${name}`,
      mode: 'match', claim: `${page.house} ${page.perfume}`, shop: page.shop,
    });
  }
  const cache = new Map();
  const summary = { catalog: entries.length, lists: {} };
  for (const [kind, cases] of Object.entries(lists)) {
    if (only !== 'all' && only !== kind) continue;
    let changed = 0, beforeWrong = 0, afterWrong = 0, regressions = 0, worsenedRank = 0;
    const results = cases.map((test, index) => {
      if (index % 1000 === 0) console.error(JSON.stringify({ kind, processed: index, total: cases.length }));
      const key = `${test.mode}|${test.text}`;
      if (!cache.has(key)) {
        const candidates = catalog.candidates(test.text);
        cache.set(key, {
          before: before.rank(test.text, candidates, test.mode, candidates.length),
          after: after.rank(test.text, candidates, test.mode, candidates.length),
          candidates: candidates.length,
        });
      }
      const ranked = cache.get(key);
      const firstBefore = view(ranked.before[0]), firstAfter = view(ranked.after[0]);
      const position = list => { const i = list.findIndex(result => result.row.id === test.expected); return i < 0 ? null : i + 1; };
      const beforeRank = test.expected ? position(ranked.before) : null;
      const afterRank = test.expected ? position(ranked.after) : null;
      if (test.expected) {
        if (beforeRank !== 1) beforeWrong++;
        if (afterRank !== 1) afterWrong++;
        if (beforeRank === 1 && afterRank !== 1) regressions++;
        if ((afterRank ?? Infinity) > (beforeRank ?? Infinity)) worsenedRank++;
      }
      const result = {
        ...test, expectedLabel: test.expected ? label(catalog.getById(test.expected)) : undefined,
        before: firstBefore, after: firstAfter, beforeRank, afterRank, candidates: ranked.candidates,
      };
      if (firstBefore?.id !== firstAfter?.id) { changed++; console.log(JSON.stringify({ kind, ...result })); }
      return result;
    });
    summary.lists[kind] = { total: cases.length, changed, ...(kind === 'labels' ? { beforeWrong, afterWrong, regressions, worsenedRank } : {}) };
    fs.writeFileSync(path.join(outputDir, `${kind}.json`), JSON.stringify(results, null, 2));
    console.error(JSON.stringify({ kind, ...summary.lists[kind] }));
  }
  fs.writeFileSync(path.join(outputDir, 'summary.json'), JSON.stringify(summary, null, 2));
})().catch(error => { console.error(error); process.exitCode = 1; }).finally(() => {
  database.close();
  fs.rmSync(scratch, { recursive: true, force: true });
});
