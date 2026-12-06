/**
 * The stand-in for everything the service asks outside itself, and the gate in front of it.
 *
 * The service is left exactly as it runs in production: it asks https://www.parfumo.com,
 * https://media.parfumo.com, https://www.fragrantica.com, https://fimgs.net and
 * https://www.ecb.europa.eu, by curl and (photos) by its HTTP client. Its environment sends
 * all of that through an HTTP proxy, the gate, which listens on this machine only:
 *
 *   service --curl/client--> gate (CONNECT host:443) --> stand-in (TLS, 127.0.0.1)
 *
 * The gate hands the five hosts above to the stand-in, which answers with a certificate of
 * a certificate authority made for the run (the service is told to trust it through
 * CURL_CA_BUNDLE, SSL_CERT_FILE and NODE_EXTRA_CA_CERTS). Any other host, and any request
 * that is not a CONNECT, is refused with 403 and written down as an attempt to leave the
 * machine: `violations()` lists them, and every tool of the harness fails when there is one.
 *
 * A second gate is the "proxy in another country" (OFFERS_EU_PROXY): what comes through it
 * sees the stand-in as from the EU (offers pages list EU shops in euros).
 */
const { execFileSync } = require('child_process');
const fs = require('fs');
const http = require('http');
const https = require('https');
const net = require('net');
const path = require('path');
const { makePages, makePhotos } = require('./pages.cjs');

const HOSTS = {
  first: 'www.parfumo.com',
  media: 'media.parfumo.com',
  second: 'www.fragrantica.com',
  secondMedia: 'fimgs.net',
  rates: 'www.ecb.europa.eu',
};
const ALLOWED = new Set(Object.values(HOSTS));

/** A certificate authority for one run, and a certificate for the five hosts signed by it. */
function makeCertificates(dir) {
  fs.mkdirSync(dir, { recursive: true });
  const file = (name) => path.join(dir, name);
  if (!fs.existsSync(file('server.pem'))) {
    const openssl = (...args) => execFileSync('openssl', args, { stdio: ['ignore', 'ignore', 'pipe'] });
    openssl('req', '-x509', '-newkey', 'ec', '-pkeyopt', 'ec_paramgen_curve:prime256v1', '-nodes', '-days', '3', '-subj', '/CN=fragscrape e2e harness (not a real authority)',
      '-addext', 'basicConstraints=critical,CA:TRUE', '-addext', 'keyUsage=critical,keyCertSign', '-keyout', file('ca.key'), '-out', file('ca.pem'));
    openssl('req', '-new', '-newkey', 'ec', '-pkeyopt', 'ec_paramgen_curve:prime256v1', '-nodes', '-subj', `/CN=${HOSTS.first}`, '-keyout', file('server.key'), '-out', file('server.csr'));
    fs.writeFileSync(file('server.ext'), `subjectAltName=${[...ALLOWED].map((h) => `DNS:${h}`).join(',')}\nbasicConstraints=CA:FALSE\nkeyUsage=digitalSignature\nextendedKeyUsage=serverAuth\n`);
    openssl('x509', '-req', '-in', file('server.csr'), '-CA', file('ca.pem'), '-CAkey', file('ca.key'), '-CAcreateserial', '-days', '3', '-extfile', file('server.ext'), '-out', file('server.pem'));
    fs.chmodSync(file('ca.key'), 0o600);
    fs.chmodSync(file('server.key'), 0o600);
  }
  return { ca: file('ca.pem'), cert: file('server.pem'), key: file('server.key') };
}

const listen = (server) => new Promise((resolve, reject) => {
  server.once('error', reject);
  server.listen(0, '127.0.0.1', () => resolve(server.address().port));
});

/**
 * Start the stand-in and its gates. `world` is the made-up world, `sharp` the oracle's
 * image library (photos are drawn with it), `dir` where the run's certificates go.
 */
async function startStub({ world, sharp, dir, ratesDay }) {
  const pages = makePages(world, { ratesDay });
  const photos = makePhotos(sharp);
  const certs = makeCertificates(dir);
  const started = Date.now();
  const log = [];          // every request the stand-in answered
  const violations = [];   // every attempt to reach anything else
  let rules = [];          // failures and delays asked for (setRules)
  let inFlight = 0;
  let lastActivity = Date.now();
  const sockets = new Set();

  /** The first rule that fits a request and has uses left. */
  const ruleFor = (host, target, view) => rules.find((rule) => (rule.times === undefined || rule.times > 0)
    && (!rule.host || rule.host === host || HOSTS[rule.host] === host)
    && (!rule.view || rule.view === view)
    && (!rule.path || target.includes(rule.path)));

  const answer = async (req, res, view) => {
    const host = String(req.headers.host ?? '').replace(/:\d+$/, '').toLowerCase();
    const url = new URL(req.url, `https://${host}`);
    const entry = { at: Date.now() - started, view, host, method: req.method, target: url.pathname + url.search, status: 0 };
    log.push(entry);
    inFlight++;
    lastActivity = Date.now();
    const done = (status, type, body, headers = {}) => {
      entry.status = status;
      res.writeHead(status, { 'content-type': type, 'content-length': Buffer.byteLength(body), ...headers });
      res.end(body);
    };
    res.on('close', () => { inFlight--; entry.hanging = false; lastActivity = Date.now(); });
    const rule = ruleFor(host, entry.target, view);
    if (rule) {
      if (rule.times !== undefined) rule.times--;
      entry.rule = rule.action ?? 'delay';
      if (rule.latencyMs) await new Promise((r) => setTimeout(r, rule.latencyMs));
      switch (rule.action) {
        case 'refuse': return done(403, 'text/html', '<html><head><title>403 Forbidden</title></head><body><h1>Forbidden</h1></body></html>');
        case 'tooMany': return done(429, 'text/html', '<html><head><title>429 Too Many Requests</title></head><body>slow down</body></html>');
        case 'botCheck': return done(200, 'text/html', '<html><head><title>Just a moment...</title></head><body>Checking your browser</body></html>');
        case 'error': return done(500, 'text/html', '<html><head><title>500 Internal Server Error</title></head><body><h1>Internal Server Error</h1></body></html>');
        case 'errorPage': return done(200, 'text/html', '<html><head><title>Error 503 - Service Unavailable</title></head><body><h1 class="p_name_h1">Error 503</h1><div class="prices-header"></div></body></html>');
        case 'empty': return done(200, 'text/html', '<html><head><title>Parfumo</title></head><body></body></html>');
        case 'notFound': return done(404, 'text/html', pages.notFound().body);
        case 'reset': entry.status = -1; return void req.socket.destroy();
        case 'hang': entry.status = -2; entry.hanging = true; return undefined; // never answered: the service's own time limit ends it
        default: break; // a delay only
      }
    }
    if (req.method !== 'GET') return done(405, 'text/plain', 'the stand-in only answers GET');
    if (host === HOSTS.first) {
      const page = pages.first(url.pathname, url.searchParams, view);
      return done(page.status, 'text/html; charset=utf-8', page.body);
    }
    if (host === HOSTS.second) {
      const page = pages.second(url.pathname);
      return done(page.status, 'text/html; charset=utf-8', page.body);
    }
    if (host === HOSTS.media) {
      const image = decodeURIComponent(url.pathname.slice(1));
      return world.byImage.has(image) ? done(200, 'image/jpeg', await photos.first(image)) : done(404, 'text/plain', 'no such photo');
    }
    if (host === HOSTS.secondMedia) {
      const sid = Number(url.pathname.match(/^\/mdimg\/perfume\/o\.(\d+)\.jpg$/)?.[1]);
      const p = world.bySid.get(sid);
      return p && world.second(p).photo ? done(200, 'image/jpeg', await photos.second(sid)) : done(404, 'text/plain', 'no such photo');
    }
    if (host === HOSTS.rates && url.pathname === '/stats/eurofxref/eurofxref-daily.xml') return done(200, 'text/xml', pages.rates());
    return done(404, 'text/plain', 'nothing here');
  };

  const tls = { key: fs.readFileSync(certs.key), cert: fs.readFileSync(certs.cert) };
  const site = (view) => {
    const server = https.createServer(tls, (req, res) => {
      answer(req, res, view).catch((err) => { res.destroy(); log.push({ at: Date.now() - started, view, error: String(err && err.message) }); });
    });
    server.on('connection', (socket) => { sockets.add(socket); socket.on('close', () => sockets.delete(socket)); });
    return server;
  };
  const sites = { us: site('us'), eu: site('eu') };
  const sitePorts = { us: await listen(sites.us), eu: await listen(sites.eu) };

  /** A gate: an HTTP proxy that knows the five hosts and nothing else. `down` answers every CONNECT with 502 (a proxy that is out). */
  const gateState = { us: { down: false }, eu: { down: false } };
  const gate = (view) => {
    const refuse = (what) => { violations.push({ at: Date.now() - started, gate: view, attempt: what }); };
    const server = http.createServer((req, res) => {
      // A plain request through the proxy: http://, which nothing of the service may use
      refuse(`${req.method} ${req.url}`);
      res.writeHead(403, { 'content-type': 'text/plain' });
      res.end('the harness lets nothing out\n');
    });
    // A connection to the gate is the first sign of a request to a source
    server.on('connection', () => { lastActivity = Date.now(); });
    server.on('connect', (req, client, head) => {
      sockets.add(client);
      client.on('close', () => sockets.delete(client));
      client.on('error', () => {});
      const [host, port] = String(req.url).split(':');
      lastActivity = Date.now();
      if (gateState[view].down) return void client.end('HTTP/1.1 502 Bad Gateway\r\n\r\n');
      if (!ALLOWED.has(host.toLowerCase()) || port !== '443') {
        refuse(`CONNECT ${req.url}`);
        return void client.end('HTTP/1.1 403 Forbidden\r\n\r\n');
      }
      const upstream = net.connect(sitePorts[view], '127.0.0.1', () => {
        client.write('HTTP/1.1 200 Connection Established\r\n\r\n');
        if (head.length) upstream.write(head);
        client.pipe(upstream);
        upstream.pipe(client);
      });
      sockets.add(upstream);
      upstream.on('close', () => { sockets.delete(upstream); client.destroy(); });
      upstream.on('error', () => client.destroy());
      client.on('close', () => upstream.destroy());
    });
    server.on('connection', (socket) => { sockets.add(socket); socket.on('close', () => sockets.delete(socket)); });
    return server;
  };
  const gates = { us: gate('us'), eu: gate('eu') };
  const gatePorts = { us: await listen(gates.us), eu: await listen(gates.eu) };

  const proxy = `http://127.0.0.1:${gatePorts.us}`;
  return {
    certs, ports: { sites: sitePorts, gates: gatePorts },
    /**
     * What a service started against this stand-in needs in its environment, whatever it is
     * written in: where its requests go (every spelling of the proxy variables, for curl and
     * for HTTP clients), which authority to trust, and the proxy "in another country".
     */
    env: {
      HTTPS_PROXY: proxy, https_proxy: proxy, HTTP_PROXY: proxy, http_proxy: proxy, ALL_PROXY: proxy, all_proxy: proxy,
      NO_PROXY: '', no_proxy: '',
      CURL_CA_BUNDLE: certs.ca, SSL_CERT_FILE: certs.ca, NODE_EXTRA_CA_CERTS: certs.ca,
      // Node's own fetch (photo downloads of the TypeScript service) follows the proxy variables only when told to
      NODE_USE_ENV_PROXY: '1',
      OFFERS_EU_PROXY: `http://127.0.0.1:${gatePorts.eu}`,
    },
    log, violations: () => violations.slice(),
    /** Failures and delays: [{ host?, view?, path?, action?, latencyMs?, times? }], the first that fits wins. [] ends them. */
    setRules(next) { rules = (next ?? []).map((rule) => ({ ...rule })); },
    /** A proxy that is out: every CONNECT through that gate is answered 502. */
    setGateDown(view, down) { gateState[view].down = !!down; },
    /** Requests logged since `from` (an index into the log), and where the log ends now. */
    since(from) { return { entries: log.slice(from), next: log.length }; },
    /** Resolves once nothing is being answered and nothing has been for `quietMs`; false if that takes longer than `maxMs`. */
    async quiet(quietMs, maxMs = 60000) {
      const until = Date.now() + maxMs;
      while (Date.now() < until) {
        const hanging = log.filter((e) => e.hanging).length;
        const wait = lastActivity + quietMs - Date.now();
        if (inFlight - hanging <= 0 && wait <= 0) return true;
        await new Promise((r) => setTimeout(r, Math.max(20, Math.min(wait, 200))));
      }
      return false;
    },
    async close() {
      for (const server of [...Object.values(sites), ...Object.values(gates)]) server.close();
      for (const socket of sockets) socket.destroy();
    },
  };
}

module.exports = { startStub, makeCertificates, HOSTS, ALLOWED };
