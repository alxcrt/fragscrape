#!/usr/bin/env node
/**
 * Golden data of the web search for product pages (src/catalog/web_discovery.rs):
 * tests/golden/web_discovery/*.json.
 * Run: mise exec node@22 -- node tools/golden/web_discovery.cjs
 *
 * The TypeScript asks the Vercel AI Gateway through its SDK; the Rust speaks the gateway's
 * protocol itself. So this records, from the SDK with the network stood in for:
 *  - requests.json: what one search sends (address, method, headers, body), per market;
 *  - answers.json: a corpus of answers (every fixture of tests/adapter/gateway.contract.test.cjs
 *    and tests/catalog/webDiscovery.test.ts, answers in several steps, error statuses with the
 *    gateway's error bodies, timeouts, failed connections, and answers broken from a seed),
 *    each with every request the SDK made for it and what the TypeScript concluded: the
 *    pages found or the failure, whether every search rests, and the log lines.
 * And in bulk, from a seed: registrable domains as tldts answers them, addresses, the pages
 * chosen, the question, search results read, and what failures come to.
 *
 * The key is made up, and is not written into any file. Nothing here reaches the network:
 * the SDK's fetch, the clock's time limit, the log and the database (in memory) are stand-ins.
 */
const corpus = require('./text-corpus.cjs');
const path = require('node:path');

const KEY = 'recording-key-0123456789abcdefghij';
process.env.AI_GATEWAY_API_KEY = KEY;
process.env.NODE_ENV = 'test';

const loggerPath = require.resolve(`${corpus.ORACLE}/dist/utils/logger.js`);
let logged = [];
const quiet = { warn: (m) => logged.push(['warn', String(m)]), error: (m) => logged.push(['error', String(m)]), info: (m, meta) => logged.push(['info', meta === undefined ? String(m) : `${m} ${JSON.stringify(meta)}`]), debug() {} };
require.cache[loggerPath] = { id: loggerPath, filename: loggerPath, loaded: true, exports: { __esModule: true, default: quiet } };

const Database = corpus.pack('better-sqlite3');
const mem = new Database(':memory:');
corpus.load('database/database.js').default.db = mem;
corpus.load('catalog/catalog.js').initCatalog();
const web = corpus.load('catalog/webDiscovery.js');
const askTheGateway = web.finder.leads;
const { getDomain, getDomainWithoutSuffix } = corpus.pack('tldts');

const r = corpus.rng(20261207);
const some = (least, most) => least + r.below(most - least + 1);
const times = (count, make) => Array.from({ length: count }, (_, i) => make(i));
const write = (name, cases) => corpus.write('web_discovery', name, cases);
const fresh = () => { for (const table of ['upstream_requests', 'upstream_state']) mem.prepare(`DELETE FROM ${table}`).run(); logged = []; };

// ---------- registrable domains ----------

/** Every rule of the public suffix list tldts carries, read out of its trie */
function rules() {
  const trie = require(path.join(corpus.ORACLE, 'node_modules', 'tldts', 'dist', 'cjs', 'src', 'data', 'trie.js'));
  const offsets = [];
  for (let edge = 0, offset = 0; edge < trie.edgeLength.length; edge++) { offsets.push(offset); offset += trie.edgeLength[edge]; }
  const found = [];
  const walk = (node, labels, exception) => {
    if (trie.nodeFlags[node] && labels.length) found.push({ rule: [...labels].reverse().join('.'), exception, private: (trie.nodeFlags[node] & 2) !== 0 });
    for (let edge = trie.edgeStart[node]; edge < trie.edgeStart[node + 1]; edge++) {
      walk(trie.edgeChild[edge], [...labels, trie.labelText.slice(offsets[edge], offsets[edge] + trie.edgeLength[edge])], exception);
    }
  };
  walk(trie.rulesRoot, [], false);
  walk(trie.exceptionsRoot, [], true);
  return found;
}
const RULES = rules();
/** A host as a parsed address writes it, or null */
const asHost = (text) => { try { const host = new URL(`https://${text}/`).hostname; return host || null; } catch { return null; } };
const LABELS = ['shop', 'www', 'a', 'x1', 'my-shop', 'de', 'parfum', 'b2', 'store', 'xn--mnchen-3ya', 'm', 'q-9', 'eu', 'cdn', 'a_b', 'under_score', '9', '0x1', 'x'.repeat(63), 'y'.repeat(64)];
const ODD_HOSTS = ['www.dior.com', 'dior.com', 'com', 'shop.co.uk', 'co.uk', 'a.b.shop.co.uk', 'x.github.io', 'github.io', 'a.x.github.io', 'foo.myshopify.com', 'myshopify.com', 'localhost', 'example.invalidtld', 'a.b.example.invalidtld',
  '1.2.3.4', '[::1]', '[2001:db8::1]', 'example.com.', 'example.com..', '.example.com', 'exa_mple.com', '_dmarc.example.com', 'a..b.com', 'xn--p1ai', 'shop.xn--p1ai', 'www.xn--55qx5d.cn', 'xn--55qx5d.cn', 'shop.xn--55qx5d.cn', 'www.公司.cn', 'shop.公司.cn', 'münchen.de', 'shop.рф',
  'city.kawasaki.jp', 'www.city.kawasaki.jp', 'foo.kawasaki.jp', 'a.foo.kawasaki.jp', 'www.ck', 'a.b.ck', 'b.ck', 'a-b.com', '-a.com', 'a-.com', 'a.b-.c.com', 'a.-b.c.com', '1.2.3', '256.1.1.1', '0x7f.0.0.1', '1.2.3.4.5', '017.0.0.1', '4294967295', '1.2.3.a', 'a!b.com', 'a~b.com', "a'b.com", 'a(b).com', 'a*b.com', 'a+b.com', 'a,b.com', 'a;b.com', 'a=b.com', 'a$b.com', 'a&b.com',
  'blogspot.com', 'x.blogspot.com', 'x.s3.amazonaws.com', 'x.cloudfront.net', 'x.pages.dev', 'x.y.pages.dev', 'x.web.app', 'x.vercel.app', 'x.netlify.app', 'shop.com.au', 'x.shop.com.br', 'a.b.c.d.e.f.g.de', `${'a'.repeat(63)}.com`, `${'a'.repeat(64)}.com`, `${`${'a'.repeat(60)}.`.repeat(4)}com`, `${`${'a'.repeat(50)}.`.repeat(5)}com`,
  'www.notino.de', 'notino.fr', 'de.louisvuitton.com', 'x.co.jp', 'x.uk', 'x.org.uk', 'parliament.uk', 'x.sch.uk', 'a.x.sch.uk', 'x.nom.br', 'a.x.nom.br', 'x.compute.amazonaws.com', 'a.eu-west-1.compute.amazonaws.com', 'x.appspot.com', 'a.b.r.appspot.com', 'x.wixsite.com', 'x.shopify.com', '9.com', 'x.9a', 'x.a1', 'a.b.c', 'A.B.Example.COM', 'shop.example', 'www.shop.example', 'x.local', 'x.internal', 'x.onion', 'x.test', 'x.invalid'];

{
  const hosts = new Set();
  const add = (text) => { const host = asHost(text); if (host) hosts.add(host); };
  ODD_HOSTS.forEach(add);
  // Of the list's rules: every one with a wildcard or an exception, and a share of the rest
  for (const { rule, exception } of RULES) {
    if (!(rule.includes('*') || exception || r.chance(1, 4))) continue;
    const name = rule.replace(/\*/g, () => r.pick(LABELS));
    add(name);
    add(`${r.pick(LABELS)}.${name}`);
    add(`${r.pick(LABELS)}.${r.pick(LABELS)}.${name}`);
    if (name.includes('.')) add(name.split('.').slice(1).join('.'));
    if (r.chance(1, 10)) add(`${r.pick(LABELS)}.${name}.`);
  }
  // Names of labels put together at random, under endings of all kinds
  const endings = ['com', 'de', 'co.uk', 'fr', 'example', 'shop', 'io', 'github.io', 'com.au', 'ck', 'kawasaki.jp', 'nonexistent', 'xn--p1ai', 'b-1', 'a_b'];
  times(1500, () => add([...times(some(1, 4), () => r.pick(LABELS)), r.pick(endings)].join(r.chance(1, 40) ? '..' : '.') + (r.chance(1, 25) ? '.' : '')));
  write('registrable', [...hosts].map((host) => ({ input: host, output: { domain: getDomain(host, { allowPrivateDomains: true }) ?? null, without: getDomainWithoutSuffix(host, { allowPrivateDomains: true }) ?? null } })));
}

// ---------- addresses ----------

const SHOPS = ['www.shop.example', 'shop.example', 'www.notino.de', 'notino.fr', 'www.dior.com', 'de.louisvuitton.com', 'parfumdreams.de', 'www.flaconi.de', 'shop-b.example', 'xn--mnchen-3ya.example', 'store.co.uk', 'a.b.c.shop.example', 'www.douglas.de', 'fragrancex.com'];
const PATHS = ['', '/', '/Case', '/gray-ash/', '/p/Gray-Ash-100ml.html', '/de_de/a-C1', '/a b/c', '/a%20b', '/a^b/c^', '/%5Ea^', '/ä/ö', '/%C3%A4', '/a|b', '/a"b', '/a<b>', '/a`b', '/a{b}', '/../x', '/a/./b/../c', '/a\\b', '//double', '/日本/香水', '/x;y=z', "/it's", '/a~b', '/[x]', '/a\tb', '/a\nb', '/%zz', '/%2f', '/a%5eb'];
const QUERIES = ['', '?Size=100', '?a=1&b=2', '?q=a b', '?q=ä', '?x=^y', "?q='x'", '?q="x"', '?q=<x>', '?', '?a#b', '?q=%20', '?q=a+b', '?utm_source=x&sku=12345'];
const HASHES = ['', '#top', '#', '#a b', '#/route?x=1'];
const ODD_ADDRESSES = ['https://www.shop.example/Case?Size=100#top', 'https://localhost/a', 'https://127.0.0.1/a', 'https://[::1]/a', 'https://u:p@shop.example/a', 'https://u@shop.example/a', 'https://:@shop.example/a', 'https://:p@shop.example/a', 'https://shop.example:444/a', 'https://shop.example:443/a', 'https://shop.example:/a',
  'https://ebay.de/a', 'https://www.ebay.co.uk/a', 'https://parfumo.com/a', 'https://parfumo.de/a', 'https://www.parfumo.net/Parfums/x', 'https://fragrantica.com/a', 'https://www.fragrantica.de/x', 'https://amazon.de/dp/1', 'https://www.amazon.com/dp/1', 'https://smile.amazon.co.uk/x', 'https://shop.amazon.example/x', 'https://amazonas.example/x', 'https://idealo.de/x', 'https://x.kleinanzeigen.de/y',
  'http://shop.example/x', 'ftp://shop.example/x', 'shop.example/x', '//shop.example/x', 'https:/shop.example/x', 'https:shop.example/x', 'HTTPS://SHOP.EXAMPLE/Path', '  https://shop.example/x  ', '\n\thttps://shop.example/x\n', '\u00a0https://shop.example/x\u00a0', '\ufeffhttps://shop.example/x', 'https://shop.example/x\u2028',
  'https://shop/x', 'https://shop./x', 'https://shop.example./x', 'https://.shop.example/x', 'https://shop..example/x', 'https://-shop.example/x', 'https://shop-.example/x', 'https://sh_op.example/x', 'https://shop.example.123/x', 'https://shop.123a/x', 'https://1.2.3.4/x', 'https://0x7f.1/x', 'https://2130706433/x', 'https://shop.example.0x1/x',
  'https://münchen.example/x', 'https://shop.рф/x', 'https://例え.jp/x', 'https://xn--/x', 'https://xn--a.example/x', 'https://a.xn--zz-/x', 'https://sh%6Fp.example/x', 'https://shop%2Eexample/x', 'https://shop.example%00/x', 'https://sh op.example/x', 'https://shop.example\\x\\y', 'https://shop.example?x', 'https://shop.example#x', 'https://shop.local/x', 'https://x.internal/y', 'https://router.lan/', 'https://a.home/', 'https://x.onion/', 'https://local.shop.example/', 'https://home.shop.example/',
  `https://shop.example/${'a'.repeat(476)}`, `https://shop.example/${'a'.repeat(477)}`, `https://shop.example/${'a'.repeat(480)}`, `https://shop.example/${'ä'.repeat(79)}`, `https://shop.example/${'ä'.repeat(80)}`, `https://shop.example/x#${'a'.repeat(600)}`, `https://${`${'a'.repeat(60)}.`.repeat(4)}example/x`, `https://${`${'a'.repeat(62)}.`.repeat(4)}example/x`, `https://${'a'.repeat(64)}.example/x`,
  '', ' ', 'not an address', 'https://', 'https:///x', 'https://?', 'javascript:alert(1)', 'data:text/html,x', 'mailto:a@shop.example', 'https://shop.example/a^b?c^d#e^f', 'https://shop.example/%5E^%5e', 'https://shop.example/a%5Eb^^'];
{
  const cases = new Set(ODD_ADDRESSES);
  times(2500, () => {
    const host = r.chance(1, 8) ? r.pick(ODD_HOSTS) : r.pick(SHOPS);
    const scheme = r.chance(1, 20) ? r.pick(['http://', 'HTTPS://', 'https:/', '']) : 'https://';
    const user = r.chance(1, 30) ? r.pick(['u@', 'u:p@', ':@']) : '';
    const port = r.chance(1, 30) ? r.pick([':443', ':8443', ':80', ':']) : '';
    cases.add(`${r.chance(1, 30) ? ' ' : ''}${scheme}${user}${host}${port}${r.pick(PATHS)}${r.pick(QUERIES)}${r.pick(HASHES)}`);
  });
  write('address', [...cases].map((raw) => ({ input: raw, output: web.address(raw) })));
}

// ---------- the pages chosen ----------

{
  const pool = [...SHOPS, ...times(20, (i) => `shop-${i}.example`), 'www.notino.at', 'www.notino.co.uk', 'www.dior.cn', 'dior.com', 'x.myshopify.com', 'y.myshopify.com', 'x.github.io', 'co.uk.example', 'a.co.uk', 'b.co.uk'];
  const cases = times(600, () => {
    const hosts = times(some(1, 6), () => r.pick(pool));
    return times(some(0, 18), () => `https://${r.chance(3, 4) ? r.pick(hosts) : r.pick(pool)}${r.pick(PATHS.slice(0, 8)) || '/'}${r.chance(1, 5) ? r.pick(QUERIES) : ''}`).map((at) => web.address(at)).filter(Boolean);
  });
  write('choose_pages', cases.map((nominated) => ({ input: nominated, output: web.choosePages(nominated) })));
}

// ---------- the question ----------

const SOLD = [{ house: 'Maison Alhambra', name: 'Gray Ash', version: null }, ...corpus.CASES.slice(0, 60).map(({ brand, name, variant }) => ({ house: brand, name, version: variant ?? null })), { house: '', name: 'Nameless', version: '' }, { house: 'Quote "House"', name: 'N°5 – L\'Eau', version: 'Eau de Toilette' }, { house: 'عطر', name: '香水 №1', version: null }];
write('question', SOLD.flatMap((sold) => ['online shops in the European Union', 'online shops in the United States'].map((shops) => ({ input: { sold, shops }, output: web.question(sold, shops) }))));

// ---------- what a search gave ----------

const describe = (err) => (err instanceof web.SearchFailed ? { kind: err.kind, statusCode: err.statusCode, message: err.message } : { thrown: err?.name ?? typeof err });
const RESULT_URLS = [...ODD_ADDRESSES.slice(0, 30), ...SHOPS.map((shop) => `https://${shop}/gray-ash/`), 'https://www.shop.example/gray-ash/#reviews', 'https://www.shop.example/gray-ash/?size=50'];
const ODD_VALUES = [null, 5, 'words', true, [], {}, 0, '', [1], { url: 5 }];
function searchOutput() {
  const kind = r.below(12);
  if (kind === 0) return r.pick([{ error: 'rate_limit' }, { error: 'api_error', statusCode: 500 }, { error: 'x', statusCode: '429' }, { error: 5, results: [] }, { error: null, results: [] }, { error: 'invalid_input', statusCode: 400.5, results: [] }, { statusCode: 404 }, { results: 'none' }, { results: { 0: 'a' } }, 'not a result', {}, null, 5, [], [{ results: [] }], true]);
  const results = times(some(0, 6), () => {
    if (r.chance(1, 12)) return r.pick(ODD_VALUES);
    const result = { url: r.pick(RESULT_URLS) };
    if (r.chance(4, 5)) result.title = r.chance(1, 10) ? r.pick(ODD_VALUES) : `Gray Ash ${some(30, 100)} ml`;
    if (r.chance(4, 5)) result.snippet = r.chance(1, 10) ? r.pick(ODD_VALUES) : `${some(30, 100)} ml ${some(10, 90)},${some(10, 99)} €`;
    if (r.chance(1, 4)) result.lastUpdated = '2026-11-20';
    return result;
  });
  return { ...(r.chance(1, 2) ? { id: `search-${r.below(100)}` } : {}), results };
}
write('read_result', times(1500, () => {
  const outputs = times(some(1, 3), searchOutput);
  const pages = new Map();
  const read = [];
  for (const output of outputs) {
    try { web.readResult(output, pages); read.push(null); } catch (err) { read.push(describe(err)); }
  }
  return { input: outputs, output: { read, pages: [...pages] } };
}));

// ---------- what a failure comes to ----------

/** An error as the SDK or Node makes one, from a plain description of it */
function thrown(spec) {
  if (spec.searchFailed) return new web.SearchFailed(spec.searchFailed.kind, spec.searchFailed.statusCode);
  const err = Object.assign(new Error(spec.message), { name: spec.name });
  if (spec.statusCode !== undefined) err.statusCode = spec.statusCode;
  if (spec.code !== undefined) err.code = spec.code;
  // What an error holds inside: its cause first, then the last error it gave up on, then the others
  const [cause, lastError, ...errors] = (spec.inside ?? []).map(thrown);
  if (cause) err.cause = cause;
  if (lastError) err.lastError = lastError;
  if (errors.length) err.errors = errors;
  return err;
}
const NAMES = ['Error', 'TypeError', 'TimeoutError', 'AbortError', 'GatewayError', 'GatewayAuthenticationError', 'GatewayRateLimitError', 'GatewayInternalServerError', 'GatewayResponseError', 'GatewayTimeoutError', 'AI_APICallError', 'AI_RetryError', 'AI_NoObjectGeneratedError', 'AI_NoOutputGeneratedError', 'NoSearchMade', 'SocketError', 'SearchFailed', 'gateway', 'Gatewayish', 'SqliteError', 'SourceBusyError'];
const MESSAGES = ['down', 'fetch failed', 'Fetch Failed: x', 'terminated', 'the model answered without searching', 'No object generated', 'Cannot connect to API', 'Insufficient credit', ''];
const CODES = ['ECONNREFUSED', 'ENOTFOUND', 'ECONNRESET', 'ETIMEDOUT', 'UND_ERR_SOCKET', 'UND_ERR_CONNECT_TIMEOUT', 'E', 'EPIPE', 'E_X', 'UND_ERR_', 'UND_ERR_x', 'Enotfound', 'SQLITE_BUSY', 'ERR_INVALID_URL', 'E2BIG', 'CERT_HAS_EXPIRED', ''];
function failureSpec(depth = 0) {
  if (r.chance(1, 6)) return { searchFailed: { kind: r.pick(['rate_limit', 'api_error', 'timeout', 'unknown', 'unreadable', 'gateway_rate_limit', 'invalid_input', 'a kind of tomorrow', '']), statusCode: r.chance(1, 2) ? null : r.pick([429, 400, 500, 503, 0, 429.5]) } };
  const spec = { name: r.pick(NAMES), message: r.pick(MESSAGES) };
  if (r.chance(1, 5)) spec.statusCode = r.pick([401, 402, 403, 408, 429, 500, 503, 200, 0]);
  if (r.chance(1, 5)) spec.code = r.pick(CODES);
  if (depth < 6 && r.chance(2, 5)) spec.inside = times(r.chance(3, 4) ? 1 : some(2, 4), () => failureSpec(depth + 1));
  return spec;
}
const JEST_FAILURES = [
  { name: 'Error', message: 'down', statusCode: 503 },
  { name: 'GatewayError', message: 'Insufficient credit', statusCode: 402 },
  { name: 'TypeError', message: 'fetch failed', inside: [{ name: 'Error', message: 'getaddrinfo', code: 'ENOTFOUND' }] },
  { name: 'Error', message: 'Cannot connect to API', inside: [{ name: 'TypeError', message: 'fetch failed' }] },
  { name: 'Error', message: 'No object generated', inside: [{ name: 'Error', message: 'Too many requests', statusCode: 429 }] },
  { name: 'TypeError', message: 'terminated', inside: [{ name: 'SocketError', message: 'other side closed', code: 'UND_ERR_SOCKET' }] },
  { name: 'Error', message: 'read ECONNRESET', code: 'ECONNRESET' },
  { name: 'GatewayAuthenticationError', message: 'Unauthenticated request to AI Gateway.' },
  { name: 'AI_NoObjectGeneratedError', message: 'No object generated: response did not match schema.' },
  { name: 'NoSearchMade', message: 'the model answered without searching' },
  { name: 'TimeoutError', message: 'The operation was aborted due to timeout' },
  { name: 'AI_APICallError', message: 'Failed to process successful response', inside: [{ name: 'TimeoutError', message: 'The operation was aborted due to timeout' }] },
  { name: 'GatewayAuthenticationError', message: 'Invalid API key provided', statusCode: 401 },
  ...['rate_limit', 'api_error', 'timeout', 'unknown', 'unreadable', 'gateway_rate_limit', 'configuration_error', 'a kind of tomorrow', 'invalid_input'].map((kind) => ({ searchFailed: { kind, statusCode: kind === 'rate_limit' ? 429 : kind === 'invalid_input' ? 400 : null } })),
];
const ask = { sold: SOLD[0], market: 'eu' };
async function failures() {
  const cases = [];
  for (const spec of [...JEST_FAILURES, ...times(1500, () => failureSpec())]) {
    fresh();
    const err = thrown(spec);
    web.finder.leads = async () => { throw err; };
    const outcome = await web.discover(ask).then(() => 'answered', (handed) => (handed === err ? 'own' : handed.name === 'SourceBusyError' ? 'busy' : `other: ${handed.name}`));
    cases.push({ input: spec, output: { said: web.said(err), outcome, wait: web.waitFor(), log: logged } });
  }
  write('failures', cases);
}

// ---------- the gateway ----------

const usage = { inputTokens: { total: 1200, noCache: 1200, cacheRead: 0, cacheWrite: 0 }, outputTokens: { total: 80, text: 80, reasoning: 0 } };
const stop = { unified: 'stop', raw: 'stop' };
const unfinished = { unified: 'tool-calls', raw: 'tool_calls' };
const call = (n, extra = {}) => ({ type: 'tool-call', toolCallId: `call-${n}`, toolName: 'search', input: JSON.stringify({ query: `Maison Alhambra Gray Ash ${n}` }), providerExecuted: true, ...extra });
const result = (n, output, extra = {}) => ({ type: 'tool-result', toolCallId: `call-${n}`, toolName: 'search', result: output, providerExecuted: true, ...extra });
const searched = (n, output) => [call(n), result(n, output)];
const failedSearch = (n, output) => [call(n), result(n, output, { isError: true })];
const pageOf = (shop, text) => ({ id: `search-${shop}`, results: [{ title: 'Maison Alhambra Gray Ash Eau de Parfum 100 ml', url: `https://www.${shop}/gray-ash/`, snippet: text, lastUpdated: '2026-11-20' }] });
const listed = (pages, offers) => ({ type: 'text', text: JSON.stringify(offers ? { pages, offers } : { pages }) });
const offer = (shop) => `https://www.${shop}/gray-ash/`;
const body = (content, extra = {}) => ({ content, finishReason: stop, usage, warnings: [], ...extra });
const json = (value, status = 200) => ({ status, body: JSON.stringify(value) });
const page = pageOf('shop.example', '100 ml 20,29 € Auf Lager');
const ok = [offer('shop.example')];
const good = () => json(body([...searched(1, page), listed(ok)]));
const refusedByGateway = (type, message, status, extra = {}) => json({ error: { message, type, ...extra } }, status);

/** Named answers: each a list of replies, one per request the SDK makes */
const NAMED = {
  // tests/adapter/gateway.contract.test.cjs
  'contract: one search, one request': [json(body([...searched(1, page), listed(ok, [20.29])]))],
  'contract: a search that found no page': [json(body([...searched(1, { id: 's', results: [] }), listed([])]))],
  'contract: several searches in one answer': [json(body([...searched(1, pageOf('shop-a.example', '100 ml 20,29 €')), ...searched(2, pageOf('shop-b.example', '100 ml 22,00 €')), listed([offer('shop-a.example'), offer('shop-b.example')])]))],
  'contract: the search tool reports a failure': [json(body([...searched(1, { error: 'rate_limit', statusCode: 429, message: 'slow down' }), listed([])]))],
  'contract: a search marked failed beside one that worked': [json(body([...searched(1, pageOf('shop-a.example', '100 ml 20,29 €')), ...failedSearch(2, { error: 'api_error', statusCode: 503, message: 'the search is down' }), listed([])]))],
  'contract: the only search marked failed': [json(body([...failedSearch(1, { error: 'gateway_rate_limit', message: 'too many' }), listed([])]))],
  'contract: a failed search that says nothing readable': [json(body([call(1, { input: '{"query":"x"}' }), result(1, 'upstream exploded', { isError: true }), listed([])]))],
  'contract: out of time': [{ hangs: true }],
  'contract: an answer from memory': [json(body([listed(ok, [20.29])]))],
  'contract: an answer that is no list': [json(body([...searched(1, page), { type: 'text', text: 'I could not find any offers.' }]))],
  'contract: handed back unfinished': [json(body(searched(1, page), { finishReason: unfinished }))],
  'contract: no credit (402)': [refusedByGateway('insufficient_funds', 'Insufficient credit', 402)],
  'contract: too many requests (429)': [refusedByGateway('rate_limit_exceeded', 'slow down', 429)],
  'contract: the gateway\'s own failure (503)': [refusedByGateway('internal_server_error', 'upstream down', 503)],
  'contract: a key it does not accept (401)': [refusedByGateway('authentication_error', 'Invalid API key', 401)],
  'contract: not reaching it': [{ fails: 'refused' }],
  'contract: nominations must be tool results': (() => {
    const urls = times(14, (i) => `https://shop-${i}.example/Case/${i}?Size=100#part`);
    const excluded = ['https://www.ebay.de/x', 'https://www.parfumo.com/x', 'https://www.fragrantica.com/x', 'http://shop.example/x', 'https://localhost/x'];
    return [json(body([...searched(1, { results: [...urls, ...excluded].map((url) => ({ url })) }), listed(['https://invented.example/x', ...excluded, ...urls])]))];
  })(),
  'contract: two pages of one retailer': (() => {
    const one = times(5, (i) => `https://www.dior.example/c${i}/vanilla-diorama-C${i}.html`);
    const other = 'https://other.example/vanilla-diorama';
    return [json(body([...searched(1, { results: [...one, other].map((url) => ({ url })) }), listed([...one, other])]))];
  })(),
  'contract: model-supplied offers are not taken': [json(body([...searched(1, pageOf('shop.example', '100 ml 20,29 €')), listed(ok, [{ url: ok[0], ml: 100, price: 999, currency: 'EUR' }])]))],
  'contract: the tool fails, counted': [json(body([...searched(1, { error: 'rate_limit' }), listed([])]))],
  'contract: invalid output, counted': [json(body([...searched(1, pageOf('shop.example', '100 ml 20 EUR')), { type: 'text', text: 'invalid' }]))],
  // Answers in more than one step: a call the gateway did not make itself and that cannot be made
  'steps: an unknown tool, then a search': [json(body([{ type: 'tool-call', toolCallId: 'c1', toolName: 'google_search', input: '{"q":"x"}' }], { finishReason: unfinished })), good()],
  'steps: an unknown tool every time': times(4, () => json(body([{ type: 'tool-call', toolCallId: 'c1', toolName: 'google_search', input: '{"q":"x"}' }], { finishReason: unfinished }))),
  'steps: an unknown tool, then refused (429)': [json(body([{ type: 'tool-call', toolCallId: 'c1', toolName: 'nope', input: '{}' }], { finishReason: unfinished })), refusedByGateway('rate_limit_exceeded', 'slow down', 429)],
  'steps: an unknown tool, then no connection': [json(body([{ type: 'tool-call', toolCallId: 'c1', toolName: 'nope', input: '' }], { finishReason: unfinished })), { fails: 'refused' }],
  'steps: an unknown tool, then out of time': [json(body([{ type: 'tool-call', toolCallId: 'c1', toolName: 'nope', input: 'not json' }], { finishReason: unfinished })), { hangs: true }],
  'steps: an unknown tool, then an answer that is no list': [json(body([{ type: 'tool-call', toolCallId: 'c1', toolName: 'nope', input: '5' }], { finishReason: unfinished })), json(body([...searched(2, page), { type: 'text', text: 'sorry' }]))],
  'steps: everything an answer can hold, then asked again': [json(body([{ type: 'reasoning', text: 'hm' }, { type: 'text', text: 'let me look' }, { type: 'text', text: '' }, ...searched(1, page), { type: 'source', sourceType: 'url', id: 'x', url: 'https://a.example/' }, ...failedSearch(7, { error: 'api_error' }), call(8, { input: '{"max_results":3,"query":["a","b"],"unknown":1,"country":"DE"}' }), result(8, 'plain words'), { type: 'custom', kind: 'gateway.note', providerMetadata: { gateway: { a: 1 } } },
    { type: 'tool-call', toolCallId: 'c9', toolName: 'nope', input: '{"b":[1,2],"10":1,"2":{"z":1,"1":2},"a":1.0}', providerMetadata: { gateway: { k: 1 } } }, { type: 'tool-call', toolCallId: 'c10', toolName: 'other', input: 'null' }, { type: 'tool-call', toolCallId: 'c11', toolName: 'third', input: '[1]', providerExecuted: false }], { finishReason: unfinished, providerMetadata: { gateway: { routing: 1 } } })), good()],
  'steps: a search of the gateway\'s own beside an unknown tool': [json(body([...searched(1, page), { type: 'tool-call', toolCallId: 'c2', toolName: 'nope', input: '{}' }], { finishReason: unfinished })), json(body([listed(ok)]))],
  'steps: a tool of the gateway\'s own that is not known here': [json(body([{ ...call(1), toolName: 'other', dynamic: true }, { ...result(1, page), toolName: 'other' }, listed(ok)]))],
  'steps: an unknown tool the gateway ran': [json(body([{ ...call(1), toolName: 'other' }, { ...result(1, page), toolName: 'other' }, listed(ok)]))],
  'steps: a search not run by the gateway, ended': [json(body([call(1, { providerExecuted: undefined }), listed(ok)]))],
  'steps: a search not run by the gateway, unfinished': [json(body([call(1, { providerExecuted: undefined })], { finishReason: unfinished }))],
  'steps: an unknown tool beside a search not run by the gateway': [json(body([call(1, { providerExecuted: undefined }), { type: 'tool-call', toolCallId: 'c2', toolName: 'nope', input: '{}' }], { finishReason: unfinished }))],
  'steps: interrupted': [json(body([{ type: 'tool-call', toolCallId: 'c1', toolName: 'nope', input: '{}' }], { finishReason: { unified: 'interrupted', raw: 'x' } }))],
  // A search whose input is not what the tool takes: the SDK tells the model in V8's and zod's words
  'input: a search with a query that is none': [json(body([call(1, { providerExecuted: undefined, input: '{"query":5}' })], { finishReason: unfinished })), good()],
  'input: a search with words that are no JSON': [json(body([call(1, { providerExecuted: undefined, input: 'not json' })], { finishReason: unfinished })), good()],
  'input: a search with nothing': [json(body([call(1, { providerExecuted: undefined, input: '  ' })], { finishReason: unfinished })), good()],
  'input: a search of the gateway\'s own with a query that is none': [json(body([call(1, { input: '{"query":5}' }), result(1, page), listed(ok)]))],
  // The answer's form
  'form: the list in fences': [json(body([...searched(1, page), { type: 'text', text: `\`\`\`json\n${JSON.stringify({ pages: ok })}\n\`\`\`` }]))],
  'form: the list in two texts': [json(body([...searched(1, page), { type: 'text', text: '{"pages":' }, { type: 'text', text: `${JSON.stringify(ok)}}` }]))],
  'form: more than was asked for': [json(body([...searched(1, page), { type: 'text', text: JSON.stringify({ pages: ok, offers: [1], more: {} }) }]))],
  'form: pages that are no texts': [json(body([...searched(1, page), { type: 'text', text: JSON.stringify({ pages: [1, ok[0]] }) }]))],
  'form: no pages': [json(body([...searched(1, page), { type: 'text', text: '{}' }]))],
  'form: a list, not an object': [json(body([...searched(1, page), { type: 'text', text: JSON.stringify(ok) }]))],
  'form: null': [json(body([...searched(1, page), { type: 'text', text: 'null' }]))],
  'form: a forbidden key': [json(body([...searched(1, page), { type: 'text', text: `{"pages":${JSON.stringify(ok)},"__proto__":{"x":1}}` }]))],
  'form: a constructor with a prototype': [json(body([...searched(1, page), { type: 'text', text: `{"pages":${JSON.stringify(ok)},"constructor":{"prototype":{}}}` }]))],
  'form: a constructor without': [json(body([...searched(1, page), { type: 'text', text: `{"pages":${JSON.stringify(ok)},"constructor":{"x":1}}` }]))],
  'form: the same page twice, and with a fragment': [json(body([...searched(1, page), listed([ok[0], `${ok[0]}#reviews`, ` ${ok[0]} `, 'https://elsewhere.example/'])]))],
  'form: ended for length, with a list': [json(body([...searched(1, page), listed(ok)], { finishReason: { unified: 'length', raw: 'max_tokens' } }))],
  'form: ended for length, without': [json(body(searched(1, page), { finishReason: { unified: 'length', raw: 'max_tokens' } }))],
  'form: ended in an error, with a list': [json(body([...searched(1, page), listed(ok)], { finishReason: { unified: 'error', raw: 'error' } }))],
  'form: ended, saying nothing': [json(body(searched(1, page)))],
  'form: the list apart from the text': [json(body([...searched(1, page), { type: 'text', text: 'chatter' }], { structuredOutputText: JSON.stringify({ pages: ok }) }))],
  'form: the list apart from the text, unreadable': [json(body([...searched(1, page), listed(ok)], { structuredOutputText: 'chatter' }))],
  'form: the list apart from the text, null': [json(body([...searched(1, page), listed(ok)], { structuredOutputText: null }))],
  'form: thoughts and sources beside': [json(body([{ type: 'reasoning', text: 'thinking' }, ...searched(1, page), { type: 'source', sourceType: 'url', id: 'x', url: 'https://a.example/' }, { type: 'mystery', text: 'x' }, 5, 'words', listed(ok)]))],
  'form: half a character pair in a snippet': [{ status: 200, body: JSON.stringify(body([...searched(1, pageOf('shop.example', 'SNIP')), listed(ok)])).replace('SNIP', '100 ml \\ud83d 20 € \\ud83d\\ude00 \\\\ud83d \\udc00') }],
  'form: a byte order mark first': [{ status: 200, body: `\ufeff${good().body}` }],
  // Searches
  'search: failed, and the answer is no list': [json(body([...searched(1, { error: 'api_error', statusCode: 500 }), { type: 'text', text: 'sorry' }]))],
  'search: failed, and no answer': [json(body(searched(1, { error: 'api_error', statusCode: 500 })))],
  'search: a status that is no whole number': [json(body([...searched(1, { error: 'x', statusCode: 429.5 }), listed(ok)]))],
  'search: the second would not take the question': [json(body([...searched(1, page), ...searched(2, { error: 'invalid_input' }), listed(ok)]))],
  'search: marked failed with words only': [json(body([...failedSearch(1, 'boom'), listed(ok)]))],
  'search: marked failed with a result': [json(body([...failedSearch(1, page), listed(ok)]))],
  'search: a result that is words': [json(body([...searched(1, 'plain words'), listed(ok)]))],
  'search: a result without anything': [json(body([call(1), { type: 'tool-result', toolCallId: 'call-1', toolName: 'search' }, listed(ok)]))],
  'search: a result without its call': [json(body([result(1, page), listed(ok)]))],
  'search: two calls of one name, one result': [json(body([call(1), call(1, { toolName: 'other' }), result(1, page), listed(ok)]))],
  'search: its input given as an object': [json(body([call(1, { input: { query: 'x' } }), result(1, page), listed(ok)]))],
  'search: none, and the answer is no list': [json(body([{ type: 'text', text: 'hello' }]))],
  'search: none, and nothing said': [json(body([]))],
  // What the gateway answers when it refuses
  'refused: 400 invalid_request_error': [refusedByGateway('invalid_request_error', 'bad', 400)],
  'refused: 404 model_not_found': [refusedByGateway('model_not_found', 'no model', 404, { param: { modelId: 'x/y' } })],
  'refused: 404 not_found': [refusedByGateway('not_found', 'nothing', 404)],
  'refused: 424 failed_dependency': [refusedByGateway('failed_dependency', 'provider down', 424)],
  'refused: 403 forbidden': [refusedByGateway('forbidden', 'no', 403, { param: { ruleId: 'r1' } })],
  'refused: 403 access_policy_denied': [refusedByGateway('access_policy_denied', 'no', 403)],
  'refused: 408 a kind not known': [refusedByGateway('timeout', 'timeout', 408)],
  'refused: 500 without a kind': [json({ error: { message: 'x' } }, 500)],
  'refused: 500 a kind that is null, with a code and an id': [json({ error: { message: 'x', type: null, code: 17, param: null }, generationId: 'gen_1' }, 500)],
  'refused: 500 a code that is neither text nor number': [json({ error: { message: 'x', type: 'rate_limit_exceeded', code: {} } }, 500)],
  'refused: 500 an id that is no text': [json({ error: { message: 'x', type: 'rate_limit_exceeded' }, generationId: 5 }, 500)],
  'refused: 500 without a message': [json({ error: { type: 'rate_limit_exceeded' } }, 500)],
  'refused: 500 an error that is words': [json({ error: 'rate_limit_exceeded' }, 500)],
  'refused: 404 another form': [json({ message: 'nope' }, 404)],
  'refused: 502 a page': [{ status: 502, body: '<html>bad gateway</html>' }],
  'refused: 500 nothing': [{ status: 500, body: '' }],
  'refused: 503 spaces': [{ status: 503, body: '  \n' }],
  'refused: 429 a list': [json([{ error: { message: 'x' } }], 429)],
  'refused: 304': [{ status: 304, body: '' }],
  'refused: 401 another kind': [refusedByGateway('invalid_request_error', 'no key', 401)],
  // Answers that are none
  'none: a page with 200': [{ status: 200, body: '<html>oops</html>' }],
  'none: nothing with 200': [{ status: 200, body: '' }],
  'none: nothing with 204': [{ status: 204, body: '' }],
  'none: null': [json(null)],
  'none: a list': [json([])],
  'none: words': [json('abc')],
  'none: a number': [json(5)],
  'none: an answer with 201': [{ ...good(), status: 201 }],
  'none: no usage': [json({ content: [...searched(1, page), listed(ok)], finishReason: stop, warnings: [] })],
  'none: no reason for the end': [json({ content: [...searched(1, page), listed(ok)], usage, warnings: [] })],
  'none: a reason for the end that is words': [json(body([...searched(1, page), listed(ok)], { finishReason: 'stop' }))],
  'none: no content': [json({ finishReason: stop, usage, warnings: [] })],
  'none: warnings that are a number': [json(body([...searched(1, page), listed(ok)], { warnings: 5 }))],
  'none: warnings that are words': [json(body([...searched(1, page), listed(ok)], { warnings: 'abc' }))],
  'none: no warnings': [json({ content: [...searched(1, page), listed(ok)], finishReason: stop, usage })],
  'none: a part that is null': [json(body([null, ...searched(1, page), listed(ok)]))],
  'none: words that are none': [json(body([...searched(1, page), { type: 'text' }, listed(ok)]))],
  'none: usage in totals only': [json(body([...searched(1, page), listed(ok)], { usage: { inputTokens: { total: 5 }, outputTokens: { total: 7 } } }))],
  'none: usage in another form': [json(body([...searched(1, page), listed(ok)], { usage: { inputTokens: 5, outputTokens: 7, totalTokens: 12 } }))],
  'none: usage of one side only': [json(body([...searched(1, page), listed(ok)], { usage: { inputTokens: { total: 5 }, outputTokens: {} } }))],
  'none: usage with halves of a token': [json(body([...searched(1, page), listed(ok)], { usage: { inputTokens: { total: 0.5 }, outputTokens: { total: 1e21 } } }))],
  // Not reaching the gateway
  'way: refused': [{ fails: 'refused' }],
  'way: no connection in time': [{ fails: 'connect-timeout' }],
  'way: out of time': [{ hangs: true }],
};

// What a seed breaks in an answer that was good: a field gone, or something else in its place
const BROKEN = [null, 5, 'x', [], {}, true, 0, ''];
function broken() {
  const answer = JSON.parse(JSON.stringify(body(r.pick([
    [...searched(1, page), listed(ok)],
    [...searched(1, page), ...searched(2, pageOf('shop-b.example', '50 ml 12 €')), listed([...ok, offer('shop-b.example')])],
    [{ type: 'reasoning', text: 'hm' }, ...searched(1, page), ...failedSearch(2, { error: 'api_error', statusCode: 503 }), listed(ok)],
    [...searched(1, { error: 'rate_limit', statusCode: 429 }), listed([])],
    [listed(ok)],
  ]), r.chance(1, 6) ? { finishReason: r.pick([unfinished, { unified: 'length', raw: 'x' }, { unified: 'other', raw: 'x' }]) } : {})));
  // The places a change can be made: every field of the answer, of its parts, and one level further
  const places = [];
  const visit = (value, depth) => {
    if (value === null || typeof value !== 'object' || depth > 3) return;
    for (const key of Object.keys(value)) { places.push([value, key]); visit(value[key], depth + 1); }
  };
  visit(answer, 0);
  for (let changes = r.chance(4, 5) ? 1 : 2; changes > 0; changes--) {
    const [holder, key] = r.pick(places);
    if (r.chance(1, 4)) { if (Array.isArray(holder)) holder.splice(Number(key), 1); else delete holder[key]; } else holder[key] = r.pick(BROKEN);
  }
  return answer;
}

// The time a search may take, shortened: the module asks for 90 seconds
const realTimeout = AbortSignal.timeout.bind(AbortSignal);
AbortSignal.timeout = (ms) => realTimeout(ms === 90000 ? 40 : ms);

async function replay(replies, market, sold) {
  fresh();
  const sent = [];
  web.finder.fetch = (url, init) => {
    const headers = Object.fromEntries(new Headers(init.headers).entries());
    if (headers.authorization !== `Bearer ${KEY}`) throw new Error('the key was not sent as expected');
    sent.push({ url: String(url), method: init.method, headers: { ...headers, authorization: 'Bearer <key>' }, body: JSON.parse(init.body) });
    const reply = replies[sent.length - 1] ?? { status: 500, body: 'the corpus has no further reply' };
    if (reply.hangs) return new Promise((_, reject) => init.signal.addEventListener('abort', () => reject(init.signal.reason)));
    if (reply.fails) return Promise.reject(Object.assign(new TypeError('fetch failed'), { cause: Object.assign(new Error('no connection'), { code: reply.fails === 'refused' ? 'ECONNREFUSED' : 'UND_ERR_CONNECT_TIMEOUT' }) }));
    return Promise.resolve(new Response(reply.status === 204 || reply.status === 304 ? null : reply.body, { status: reply.status, headers: { 'content-type': 'application/json' } }));
  };
  // Half a character pair, which a Rust text cannot hold, is written as the Rust reads it: U+FFFD
  const whole = (value) => JSON.parse(JSON.stringify(value), (_, text) => (typeof text === 'string' ? text.toWellFormed() : text));
  const handed = await web.discover({ sold, market }).then((answer) => ({ answered: whole({ addresses: answer.addresses, truncated: answer.truncated, pages: [...answer.pages], searches: answer.searches, tokens: answer.tokens ?? null }) }),
    (err) => (err.name === 'SourceBusyError' ? { busy: true } : { failed: web.said(err) }));
  if (JSON.stringify([sent, handed, logged]).includes(KEY)) throw new Error('the key would be written');
  return { sent, handed, wait: web.waitFor(), log: logged };
}

async function gateway() {
  const requests = [];
  for (const market of ['eu', 'us']) {
    for (const sold of [SOLD[0], SOLD[1], SOLD[SOLD.length - 2]]) {
      const { sent } = await replay([good()], market, sold);
      requests.push({ input: { sold, market, model: 'google/gemini-3.7-flash' }, output: sent[0] });
    }
  }
  write('requests', requests);

  const answers = [];
  const record = async (name, replies) => {
    const { sent, handed, wait, log } = await replay(replies, 'eu', SOLD[0]);
    answers.push({ input: { name, replies }, output: { requests: sent.map((request) => request.body), handed, wait, log } });
  };
  for (const [name, replies] of Object.entries(NAMED)) await record(name, replies);
  for (let i = 0; i < 700; i++) await record(`broken ${i}`, [json(broken())]);
  write('answers', answers);
}

(async () => {
  const alive = setInterval(() => {}, 1000);
  await failures();
  web.finder.leads = askTheGateway;
  await gateway();
  clearInterval(alive);
})();
