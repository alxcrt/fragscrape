#!/usr/bin/env node
const fs = require('node:fs');
const path = require('node:path');
const { spawnSync } = require('node:child_process');
const scratch = process.argv[2];
if (!scratch || fs.existsSync(scratch)) throw new Error('Supply a new scratch directory outside the repository');
const root = path.resolve(__dirname, '..');
if (path.resolve(scratch).startsWith(root + path.sep)) throw new Error('Scratch must be outside the repository');
fs.mkdirSync(scratch, { recursive: true });
for (const name of ['src', 'tests', 'jest.config.js', 'tsconfig.json', 'tsconfig.test.json', 'package.json']) {
  const source = path.join(root, name);
  if (fs.existsSync(source)) fs.cpSync(source, path.join(scratch, name), { recursive: true });
}
fs.symlinkSync(path.join(root, 'node_modules'), path.join(scratch, 'node_modules'), 'dir');
const cases = [
  ['currency binding', 'webSnippets.ts', ' || !priceIn(found[0], price, money)', '', 'webSnippets'],
  ['title identity', 'webSnippets.ts', 'if (identity({ names: [title], brands: [ask.sold.house] }, url, ask) !== null)', 'if (false)', 'webSnippets'],
  ['GTIN independence', 'webSnippets.ts', ' && !gtin(word)', '', 'webSnippets'],
  ['retailer label', 'webSnippets.ts', "import { getDomain, getDomainWithoutSuffix }", "import { getDomain, getDomain as getDomainWithoutSuffix }", 'webSnippets'],
  ['price spread', 'webSnippets.ts', 'Math.round(low.price * 100) * 115', 'Math.round(low.price * 100) * 135', 'webSnippets'],
  ['product condition', 'webProducts.ts', "if (p.conditions.some(c => c !== 'NewCondition'))", 'if (false)', 'webProducts'],
  ['specification validity', 'webProducts.ts', ', ...(priced.spec ? [priced.spec] : [])', '', 'webProducts'],
  ['future offer', 'webProducts.ts', 'if (Date.parse(from) > at)', 'if (false)', 'webProducts'],
  ['validity before conflict', 'webProducts.ts', 'const invalid = why ?? offerRefusal(p, currency, ask.at);', 'const invalid = why;', 'webProducts'],
  ['bottle floor', 'webSnippets.ts', 'if (size.ml >= BOTTLE_ML)', 'if (true)', 'webSnippets'],
  ['two retailers', 'webSnippets.ts', 'if (agreed.length >= 2)', 'if (agreed.length >= 1)', 'webSnippets'],
  ['every DNS answer', 'webPages.ts', 'addresses.every(a => publicIP(a.address))', 'publicIP(addresses[0].address)', 'webPages'],
  ['robots status', 'webPages.ts', "res.status === 404 || res.status === 410 ? '' : null", "''", 'webPages'],
  ['refusal overrides unread', 'webSnippets.ts', 'unread.delete(page.url)', 'undefined', 'webSnippets'],
  ['gone final address', 'webPrices.ts', "if (page.status === 'gone') { snippetPages.push({ url: page.address, status: 'refused' });", "if (page.status === 'gone') {", 'webSearch'],
  ['answered final address', 'webPrices.ts', "    snippetPages.push({ url: page.address, status: 'refused' });", '', 'webSearch'],
  ['6to4 IPv6', 'webPages.ts', "privateV6.addSubnet('2002::', 16, 'ipv6');", '', 'webPages'],
  ['failed robots cache', 'webPages.ts', '      let text: string | null = null;', "      let text: string | null = null;\n      rawDb().prepare('INSERT OR REPLACE INTO upstream_state (key, value) VALUES (?, ?)').run(key, JSON.stringify({ at: Date.now(), text }));", 'webPages'],
  ['real HTTP timeout', 'webPages.ts', 'AbortSignal.timeout(seconds * 1000)', 'AbortSignal.timeout(seconds * 100000)', 'webPages'],
];
function run(name) {
  const test = spawnSync(process.execPath, [path.join(root, 'node_modules/jest/bin/jest.js'), '--runInBand', '--silent', `tests/catalog/${name}.test.ts`], { cwd: scratch, encoding: 'utf8', timeout: 40000, env: { ...process.env, LOG_LEVEL: 'error' } });
  return { status: test.status, signal: test.signal, output: test.stdout + test.stderr };
}
for (const name of [...new Set(cases.map(c => c[4]))]) {
  const baseline = run(name);
  fs.writeFileSync(path.join(scratch, `${name}.baseline.log`), baseline.output);
  if (baseline.status !== 0) throw new Error(`Baseline failed for ${name}`);
}
let survivors = 0;
for (const [name, file, before, after, test] of cases) {
  const at = path.join(scratch, 'src/catalog', file);
  const original = fs.readFileSync(at, 'utf8');
  if (original.split(before).length !== 2) throw new Error(`Expected exactly one mutation site for ${name}`);
  fs.writeFileSync(at, original.replace(before, after));
  let result;
  try { result = run(test); } finally { fs.writeFileSync(at, original); }
  fs.writeFileSync(path.join(scratch, `${name.replaceAll(' ', '-')}.log`), result.output);
  const killed = result.status !== 0 && !result.signal && /Tests:\s+\d+ failed/.test(result.output);
  if (!killed) survivors++;
  console.log(JSON.stringify({ mutation: name, killed, exit: result.status, signal: result.signal }));
}
if (survivors) process.exitCode = 1;
