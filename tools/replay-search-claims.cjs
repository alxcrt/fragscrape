#!/usr/bin/env node
const fs = require('node:fs');
const path = require('node:path');
const [run, catalogFile, annotationsFile, scratch] = process.argv.slice(2);
if (!scratch) throw new Error('Expected run directory, catalog.jsonl, reviewed annotations.json, and scratch directory');
fs.mkdirSync(scratch, { recursive: true });
Object.assign(process.env, { DATABASE_PATH: path.join(scratch, 'catalog.db'), NODE_ENV: 'test', LOG_LEVEL: 'error' });
globalThis.fetch = async () => { throw new Error('Offline replay cannot use the network'); };
const database = require('../dist/database/database').default;

async function replay() {
  await database.initialize();
  const catalog = require('../dist/catalog/catalog');
  const matcher = require('../dist/catalog/matcher');
  const { address, readResult } = require('../dist/catalog/webDiscovery');
  const { claimOffers } = require('../dist/catalog/webClaims');
  const { identity } = require('../dist/catalog/webProducts');
  const { bySize } = require('../dist/catalog/prices');
  catalog.initCatalog();
  const ids = new Map();
  catalog.rawDb().transaction(() => {
    for (const line of fs.readFileSync(catalogFile, 'utf8').trim().split('\n')) {
      const row = JSON.parse(line);
      ids.set(JSON.stringify([row.brand, row.name, row.variant ?? null]), catalog.upsertItem({ ...row, mediaKey: null, image: null }));
    }
  })();
  const annotations = JSON.parse(fs.readFileSync(annotationsFile, 'utf8'));
  for (const file of fs.readdirSync(run).filter(f => f.endsWith('.wire.json')).sort()) {
    const item = JSON.parse(fs.readFileSync(path.join(run, file.replace('.wire', '')), 'utf8')).item;
    const id = ids.get(JSON.stringify([item.brand, item.name, item.variant ?? null]));
    if (!id) throw new Error(`Catalog target missing for ${item.brand} ${item.name}`);
    const evidence = new Map();
    const nominated = new Set();
    const saved = [];
    let searches = 0;
    for (const packet of JSON.parse(fs.readFileSync(path.join(run, file), 'utf8'))) {
      const response = JSON.parse(packet.answered);
      for (const part of response.content) {
        if (part.type === 'tool-result') { readResult(part.result, evidence); searches++; }
        if (part.type === 'text') {
          const output = JSON.parse(part.text);
          output.pages.forEach(u => { const url = address(u); if (url) nominated.add(url); });
          saved.push(...(output.offers ?? []));
        }
      }
    }
    const ranks = new Map();
    const ask = {
      sold: { house: item.brand, name: item.name, version: item.variant ?? null }, market: 'eu', at: Date.parse('2026-12-02T12:00:00Z'),
      names: text => { if (!ranks.has(text)) ranks.set(text, matcher.rank(text, catalog.candidates(text), 'match', 1)[0]); const first = ranks.get(text); return !!first && first.row.id === id && !first.houseOnly; },
      knowsHouse: brand => catalog.houseAtFirst(brand, true) !== null,
    };
    const pages = annotations[file];
    if (!pages || pages.length !== nominated.size || pages.some(p => !nominated.has(p.url))) throw new Error(`Annotations must cover each nomination for ${file}`);
    const claims = pages.flatMap(p => p.claims.map(([ml, price, currency]) => ({ url: p.url, ml, price, currency, evidence: evidence.get(p.url) ?? [] })));
    const kept = claimOffers(claims, pages, ask);
    const observed = claimOffers(saved.map(c => ({ ...c, evidence: evidence.get(c.url) ?? [] })), pages, ask);
    console.log(JSON.stringify({ file, item, measured: { searches, toolAddresses: evidence.size, nominations: nominated.size, unread: pages.filter(p => p.status === 'unread').length, savedClaims: saved.length, observedClaimOffers: observed.length },
      reviewed: pages.map(p => ({ ...p, titles: (evidence.get(p.url) ?? []).map(e => e.title), identityRefusals: [...new Set((evidence.get(p.url) ?? []).map(e => identity({ names: [e.title], brands: [item.brand] }, p.url, ask)))] })),
      inferred: { claims: claims.length, unreadPagesWithPriceAndSize: pages.filter(p => p.status === 'unread' && p.claims.length).length, kept, sizes: bySize(kept) } }));
  }
  database.close?.();
}
replay().catch(err => { console.error(err); process.exitCode = 1; });
