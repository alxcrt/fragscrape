/**
 * The call to the gateway, through the real AI SDK, with the network stood in for.
 *
 * The SDK's packages are ES modules, which the jest suite does not load; so this runs
 * with Node's own test runner against the built service (`npm run test:adapter`). It
 * needs no key and makes no request: `finder.fetch` answers in the gateway's place, in
 * the shapes the SDK's gateway provider reads (a language model's answer: its content
 * parts, why it finished, what it used).
 */
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');

const KEY = 'contract-test-key-0123456789abcdefghij';
const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'fragscrape-adapter-'));
Object.assign(process.env, { AI_GATEWAY_API_KEY: KEY, PRICE_SEARCH_MODEL: 'google/gemini-3.7-flash', DATABASE_PATH: path.join(dir, 'test.db'), NODE_ENV: 'test', LOG_LEVEL: 'error' });

const dist = path.join(__dirname, '..', '..', 'dist');
const database = require(path.join(dist, 'database', 'database.js')).default;
const catalog = require(path.join(dist, 'catalog', 'catalog.js'));
const web = require(path.join(dist, 'catalog', 'webDiscovery.js'));
const { SourceBusyError } = require(path.join(dist, 'catalog', 'upstream.js'));
const logger = require(path.join(dist, 'utils', 'logger.js')).default;

const sold = { house: 'Maison Alhambra', name: 'Gray Ash', version: null };
const usage = { inputTokens: { total: 1200, noCache: 1200, cacheRead: 0, cacheWrite: 0 }, outputTokens: { total: 80, text: 80, reasoning: 0 } };
const stop = { unified: 'stop', raw: 'stop' };
const json = (body, status = 200) => new Response(JSON.stringify(body), { status, headers: { 'content-type': 'application/json' } });
/** The model called the search (the gateway ran it), and what came back */
const searched = (n, output) => [
  { type: 'tool-call', toolCallId: `call-${n}`, toolName: 'search', input: JSON.stringify({ query: `Maison Alhambra Gray Ash ${n}` }), providerExecuted: true },
  { type: 'tool-result', toolCallId: `call-${n}`, toolName: 'search', result: output, providerExecuted: true },
];
const pageOf = (shop, text) => ({ id: `search-${shop}`, results: [{ title: 'Maison Alhambra Gray Ash Eau de Parfum 100 ml', url: `https://www.${shop}/gray-ash/`, snippet: text, lastUpdated: '2026-11-20' }] });
const listed = (pages, offers = []) => ({ type: 'text', text: JSON.stringify({ pages, offers }) });
const offer = (shop) => `https://www.${shop}/gray-ash/`;

/** Every request the service sent, and the stand-in that answers them */
let sent = [];
const answering = (reply) => {
  sent = [];
  web.finder.fetch = async (url, init) => {
    sent.push({ url: String(url), headers: Object.fromEntries(new Headers(init.headers).entries()), body: JSON.parse(init.body) });
    return reply(sent.length);
  };
};
const failure = async (work) => { try { await work(); } catch (err) { return err; } return null; };
const warnings = [];
const realWarn = logger.warn.bind(logger);

test.before(async () => {
  await database.initialize();
  catalog.initCatalog();
  logger.warn = (message) => { warnings.push(String(message)); return logger; };
});
test.beforeEach(() => {
  for (const table of ['upstream_requests', 'upstream_state']) catalog.rawDb().prepare(`DELETE FROM ${table}`).run();
  warnings.length = 0;
});
test.after(() => {
  logger.warn = realWarn;
  web.finder.fetch = undefined;
  database.close?.();
  fs.rmSync(dir, { recursive: true, force: true });
});

test('one search is one request: the model named, the search tool set for the market\'s country, the question, and a list asked for', async () => {
  answering(() => json({ content: [...searched(1, pageOf('shop.example', '100 ml 20,29 € Auf Lager')), listed([offer('shop.example', 20.29)])], finishReason: stop, usage, warnings: [] }));
  const answer = await web.finder.leads({ sold, market: 'eu' });
  assert.equal(sent.length, 1);
  const [request] = sent;
  assert.match(request.url, /^https:\/\/ai-gateway\.vercel\.sh\/v\d+\/ai\/language-model$/);
  assert.equal(request.headers.authorization, `Bearer ${KEY}`);
  assert.equal(request.headers['ai-language-model-id'], 'google/gemini-3.7-flash');
  assert.deepEqual(request.body.tools, [{ type: 'provider', name: 'search', id: 'gateway.perplexity_search', args: { maxResults: 10, country: 'DE', maxTokensPerPage: 600 } }]);
  const asked = request.body.prompt.map((message) => message.content.map((part) => part.text).join('')).join('\n');
  assert.match(asked, /Find product pages where online shops in the European Union sell a new bottle of the perfume "Maison Alhambra Gray Ash"/);
  assert.equal(request.body.responseFormat.type, 'json');
  assert.deepEqual(Object.keys(request.body.responseFormat.schema.properties), ['pages']);
  assert.equal(request.body.responseFormat.schema.properties.pages.items.type, 'string');
  assert.deepEqual(answer.addresses, [offer('shop.example')]);
  assert.equal(answer.searches, 1);
  assert.equal(answer.tokens, 1280);

});

test('for the US market the search is made as from the United States', async () => {
  answering(() => json({ content: [...searched(1, { id: 's', results: [] }), listed([])], finishReason: stop, usage, warnings: [] }));
  const answer = await web.finder.leads({ sold, market: 'us' });
  assert.equal(sent[0].body.tools[0].args.country, 'US');
  assert.match(JSON.stringify(sent[0].body.prompt), /online shops in the United States/);
  // A search that found no page is an answer: nothing on the web
  assert.equal(answer.searches, 1);
  assert.deepEqual(answer.addresses, []);
});

test('several searches in one answer are read together', async () => {
  answering(() => json({ content: [...searched(1, pageOf('shop-a.example', '100 ml 20,29 €')), ...searched(2, pageOf('shop-b.example', '100 ml 22,00 €')), listed([offer('shop-a.example', 20.29), offer('shop-b.example', 22)])], finishReason: stop, usage, warnings: [] }));
  const answer = await web.finder.leads({ sold, market: 'eu' });
  assert.equal(answer.searches, 2);
  assert.deepEqual(answer.addresses, [offer('shop-a.example'), offer('shop-b.example')]);
  assert.equal(sent.length, 1);
});

test('a search tool that reports a failure is a failure, though the model answers with an empty list: every search rests', async () => {
  answering(() => json({ content: [...searched(1, { error: 'rate_limit', statusCode: 429, message: 'slow down' }), listed([])], finishReason: stop, usage, warnings: [] }));
  const raw = await failure(() => web.finder.leads({ sold, market: 'eu' }));
  assert.equal(raw.name, 'SearchFailed');
  assert.equal(raw.kind, 'rate_limit');
  // Through the paced search: nothing is handed on as "none"
  const paced = await failure(() => web.discover({ sold, market: 'eu' }));
  assert.ok(paced instanceof SourceBusyError);
  assert.ok(web.waitFor() > 9 * 60);
});

test('a search the gateway marks as failed is a failure, also beside one that worked: nothing is handed on as "none"', async () => {
  const failed = (n, output) => searched(n, output).map((part) => (part.type === 'tool-result' ? { ...part, isError: true } : part));
  answering(() => json({ content: [...searched(1, pageOf('shop-a.example', '100 ml 20,29 €')), ...failed(2, { error: 'api_error', statusCode: 503, message: 'the search is down' }), listed([])], finishReason: stop, usage, warnings: [] }));
  const beside = await failure(() => web.finder.leads({ sold, market: 'eu' }));
  assert.equal(beside?.name, 'SearchFailed');
  assert.equal(beside.kind, 'api_error');
  assert.equal(beside.statusCode, 503);
  // The only search failed: that is the tool's trouble, not an answer from memory
  answering(() => json({ content: [...failed(1, { error: 'gateway_rate_limit', message: 'too many' }), listed([])], finishReason: stop, usage, warnings: [] }));
  const alone = await failure(() => web.discover({ sold, market: 'eu' }));
  assert.ok(alone instanceof SourceBusyError);
  assert.ok(web.waitFor() > 9 * 60);
  assert.match(warnings[0], /SearchFailed.*gateway_rate_limit/);
});

test('a failed search that says nothing a program can read still fails the search', async () => {
  answering(() => json({ content: [{ type: 'tool-call', toolCallId: 'call-1', toolName: 'search', input: '{"query":"x"}', providerExecuted: true }, { type: 'tool-result', toolCallId: 'call-1', toolName: 'search', result: 'upstream exploded', isError: true, providerExecuted: true }, listed([])], finishReason: stop, usage, warnings: [] }));
  const err = await failure(() => web.finder.leads({ sold, market: 'eu' }));
  assert.equal(err?.name, 'SearchFailed');
  assert.equal(err.kind, 'unreadable');
});

test('a search that runs out of its time rests every search, and is handed on as that search\'s failure', async () => {
  answering(() => { throw new DOMException('The operation was aborted due to timeout', 'TimeoutError'); });
  const err = await failure(() => web.discover({ sold, market: 'eu' }));
  assert.ok(err && !(err instanceof SourceBusyError));
  assert.ok(web.waitFor() > 9 * 60);
  assert.equal(sent.length, 1);
});

test('an answer from memory, without a search, is that search\'s own failure', async () => {
  answering(() => json({ content: [listed([offer('shop.example', 20.29)])], finishReason: stop, usage, warnings: [] }));
  const err = await failure(() => web.discover({ sold, market: 'eu' }));
  assert.equal(err.message, 'the model answered without searching');
  assert.equal(web.waitFor(), 0);
});

test('an answer that is no list is that search\'s own failure', async () => {
  answering(() => json({ content: [...searched(1, pageOf('shop.example', '100 ml 20,29 €')), { type: 'text', text: 'I could not find any offers.' }], finishReason: stop, usage, warnings: [] }));
  const err = await failure(() => web.discover({ sold, market: 'eu' }));
  assert.match(err.name, /NoObjectGenerated|NoOutputGenerated/);
  assert.equal(web.waitFor(), 0);
  // ...and so is a search the gateway handed back unfinished
  answering(() => json({ content: searched(1, pageOf('shop.example', '100 ml 20,29 €')), finishReason: { unified: 'tool-calls', raw: 'tool_calls' }, usage, warnings: [] }));
  const unfinished = await failure(() => web.discover({ sold, market: 'eu' }));
  assert.match(unfinished.name, /NoObjectGenerated|NoOutputGenerated/);
  assert.equal(sent.length, 1);
});

for (const [name, reply] of [
  ['no credit (402)', () => json({ error: { message: 'Insufficient credit', type: 'insufficient_funds' } }, 402)],
  ['too many requests (429)', () => json({ error: { message: 'slow down', type: 'rate_limit_exceeded' } }, 429)],
  ['the gateway\'s own failure (503)', () => json({ error: { message: 'upstream down', type: 'internal_server_error' } }, 503)],
  ['a key it does not accept (401)', () => json({ error: { message: 'Invalid API key', type: 'authentication_error' } }, 401)],
  ['not reaching it', () => { throw Object.assign(new TypeError('fetch failed'), { cause: Object.assign(new Error('connect ECONNREFUSED 192.0.2.1:443'), { code: 'ECONNREFUSED' }) }); }],
]) {
  test(`the gateway refusing or failing rests every search, after one request and no second try: ${name}`, async () => {
    answering(reply);
    const err = await failure(() => web.discover({ sold, market: 'eu' }));
    assert.ok(err instanceof SourceBusyError, `${name}: ${err && err.name}`);
    assert.equal(sent.length, 1);
    assert.ok(web.waitFor() > 9 * 60);
    // Said once in the log, without the key
    assert.equal(warnings.length, 1);
    assert.match(warnings[0], /The price search cannot be asked \(.*\); none for 10 min/);
    assert.ok(!warnings[0].includes(KEY));
    // While it rests nothing is sent
    await failure(() => web.discover({ sold, market: 'eu' }));
    assert.equal(sent.length, 1);
  });
}

test('nominations must be tool results, preserve path case and query, exclude catalog sources and marketplaces, and stop at twelve', async () => {
  const urls = Array.from({ length: 14 }, (_, i) => `https://shop-${i}.example/Case/${i}?Size=100#part`);
  const excluded = ['https://www.ebay.de/x', 'https://www.parfumo.com/x', 'https://www.fragrantica.com/x', 'http://shop.example/x', 'https://localhost/x'];
  answering(() => json({ content: [...searched(1, { results: [...urls, ...excluded].map(url => ({ url })) }), listed(['https://invented.example/x', ...excluded, ...urls])], finishReason: stop, usage, warnings: [] }));
  const answer = await web.finder.leads({ sold, market: 'eu' });
  assert.deepEqual(answer.addresses, urls.slice(0, 12).map(u => u.split('#')[0]));
  assert.equal(answer.truncated, true);
});

test('of one retailer\'s nominated pages, two are read: the rest of the allowance goes to other shops', async () => {
  const one = Array.from({ length: 5 }, (_, i) => `https://www.dior.example/c${i}/vanilla-diorama-C${i}.html`);
  const other = 'https://other.example/vanilla-diorama';
  answering(() => json({ content: [...searched(1, { results: [...one, other].map(url => ({ url })) }), listed([...one, other])], finishReason: stop, usage, warnings: [] }));
  const answer = await web.finder.leads({ sold, market: 'eu' });
  assert.deepEqual(answer.addresses, [one[0], one[1], other]);
  assert.equal(answer.truncated, false);
});


test('retains the tool snippets without accepting model-supplied offers', async () => {
  const url = offer('shop.example');
  answering(() => json({ content: [...searched(1, pageOf('shop.example', '100 ml 20,29 €')), listed([url], [{ url, ml: 100, price: 999, currency: 'EUR' }])], finishReason: stop, usage, warnings: [] }));
  const answer = await web.finder.leads({ sold, market: 'eu' });
  assert.deepEqual(answer.addresses, [url]);
  assert.deepEqual(answer.pages.get(url), [{ title: 'Maison Alhambra Gray Ash Eau de Parfum 100 ml', snippet: '100 ml 20,29 €' }]);
  assert.equal(answer.offers, undefined);
  assert.deepEqual(Object.keys(sent[0].body.responseFormat.schema.properties), ['pages']);
  assert.match(JSON.stringify(sent[0].body.prompt), /at most two searches/);
});

test('logs searches and tokens even when the tool fails or output is invalid', async () => {
  const logs = [];
  const real = logger.info;
  logger.info = (message, meta) => { logs.push({ message, meta }); return logger; };
  try {
    answering(() => json({ content: [...searched(1, { error: 'rate_limit' }), listed([])], finishReason: stop, usage, warnings: [] }));
    await failure(() => web.finder.leads({ sold, market: 'eu' }));
    assert.deepEqual(logs.pop().meta, { outcome: 'failed', searches: 1, tokens: 1280 });
    answering(() => json({ content: [...searched(1, pageOf('shop.example', '100 ml 20 EUR')), { type: 'text', text: 'invalid' }], finishReason: stop, usage, warnings: [] }));
    await failure(() => web.finder.leads({ sold, market: 'eu' }));
    assert.deepEqual(logs.pop().meta, { outcome: 'failed', searches: 1, tokens: 1280 });
    answering(() => { throw new DOMException('timeout', 'TimeoutError'); });
    await failure(() => web.finder.leads({ sold, market: 'eu' }));
    assert.deepEqual(logs.pop().meta, { outcome: 'failed', searches: null, tokens: null });
    answering(() => json({ content: [...searched(1, { results: [] }), listed([])], finishReason: stop, usage, warnings: [] }));
    await web.finder.leads({ sold, market: 'eu' });
    assert.deepEqual(logs.pop().meta, { outcome: 'answered', searches: 1, tokens: 1280 });
  } finally { logger.info = real; }
});
