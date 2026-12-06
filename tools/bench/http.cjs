#!/usr/bin/env node
/**
 * Timings of Express with the middleware of src/index.ts, for benches/http.rs to be read
 * against: the same requests, the same names.
 *
 *   mise exec node@22 -- node tools/bench/http.cjs            # one line per case: name<TAB>ns per call
 *   mise exec node@22 -- node tools/bench/http.cjs --listen 3901   # serve it, for tools/bench/http-load.sh
 *
 * The application is a minimal one: helmet, the body parsers, the rate limit and the key
 * for /api as index.ts has them (the limit out of reach, one key), three routes written
 * as the routes of simple.ts are (the oracle's own `validate`, `positiveIntParam`,
 * `sendSuccess`), the 404 and the error handler. Timed without a connection: a request
 * object goes into `app.handle` and the time stops when the answer's body is handed to
 * `res.end` (so writing to the wire is on neither side of the comparison).
 *
 * Everything is loaded from the oracle's checkout (its node_modules and dist), which is
 * only read. Nothing reaches the network.
 */
const path = require('path');
const http = require('http');

const KEY = 'bench-key-0123456789abcdef';
process.env.API_KEYS = KEY;
process.env.NODE_ENV = 'production';

const ORACLE = require('../e2e/lib/common.cjs').oraclePath();
const lib = (name) => require(path.join(ORACLE, 'node_modules', name));
const dist = (file) => path.join(ORACLE, 'dist', file);
const quiet = { error() {}, warn() {}, info() {}, debug() {} };
const logger = require.resolve(dist('utils/logger.js'));
require.cache[logger] = { id: logger, filename: logger, loaded: true, exports: { __esModule: true, default: quiet } };

const express = lib('express');
const helmet = lib('helmet');
const rateLimit = lib('express-rate-limit');
const { z } = lib('zod');
const { validate } = require(dist('api/middleware/validate.js'));
const { positiveIntParam } = require(dist('api/validation/zodHelpers.js'));
const { apiKeyAuth } = require(dist('api/middleware/apiKeyAuth.js'));
const { errorHandler, notFoundHandler } = require(dist('api/middleware/errorHandler.js'));
const { sendSuccess, sendError } = require(dist('utils/apiResponse.js'));

function makeApp() {
  const app = express();
  app.set('trust proxy', false);
  app.use(helmet());
  app.use(express.json());
  app.use(express.urlencoded({ extended: true }));
  app.use('/api', rateLimit({
    windowMs: 900_000,
    max: 4294967295,
    standardHeaders: true,
    handler: (_req, res) => sendError(res, 'Too many requests, please slow down and retry shortly', 429),
  }));
  app.use('/api', apiKeyAuth);

  const router = express.Router();
  router.get('/perfumes/:id', validate({
    params: z.object({ id: positiveIntParam('id') }),
    query: z.object({ limit: positiveIntParam('limit', { min: 1, max: 50, default: 8 }) }),
  }), (req, res) => sendSuccess(res, { id: req.params.id, name: 'Aventus', brand: 'Creed', year: 2010, rating: 4.32, votes: 18234, limit: req.query.limit }));
  // matchBody of simple.ts
  const matchBody = z.union([
    z.object({ text: z.string().trim().min(1).max(2000), limit: z.number().int().min(1).max(10).optional() }),
    z.object({ texts: z.array(z.string().trim().min(1).max(2000)).min(1).max(20), limit: z.number().int().min(1).max(10).optional() }),
  ]);
  router.post('/match', validate({ body: matchBody }), (req, res) => sendSuccess(res, { texts: req.body.texts ?? [req.body.text], limit: req.body.limit ?? 5 }));
  router.get('/stats', (_req, res) => {
    res.setHeader('Cache-Control', 'private, max-age=3600');
    return sendSuccess(res, { world: null });
  });
  app.use('/api', router);
  app.use(notFoundHandler);
  app.use(errorHandler);
  return app;
}

const socket = { remoteAddress: '127.0.0.1', encrypted: false, destroy() {}, on() {}, once() {}, removeListener() {} };

/** One request through `app`, without a connection: resolves with the status when the answer is ended */
function ask(app, { method, url, body }) {
  return new Promise((resolve) => {
    const req = new http.IncomingMessage(socket);
    req.method = method;
    req.url = url;
    req.headers = { host: 'localhost', 'x-api-key': KEY };
    if (body !== undefined) {
      req.headers['content-type'] = 'application/json';
      req.headers['content-length'] = String(body.length);
    }
    const res = new http.ServerResponse(req);
    res.end = (chunk) => {
      resolve([res.statusCode, chunk]);
      return res;
    };
    app.handle(req, res);
    if (body !== undefined) {
      // As the parser of a connection hands a body over: all of it, and "that was all"
      req.complete = true;
      req.push(body);
      req.push(null);
    }
  });
}

const get = (url) => ({ method: 'GET', url });
const post = (url, body) => ({ method: 'POST', url, body: Buffer.from(body) });
const cases = [
  ['get_validated', 200, get('/api/perfumes/9828?limit=5')],
  ['get_refused', 400, get('/api/perfumes/abc?limit=5')],
  ['get_plain', 200, get('/api/stats')],
  ['post_json', 200, post('/api/match', '{"text":"CREED AVENTUS eau de parfum 100ml","limit":3}')],
  ['post_json_list', 200, post('/api/match', '{"texts":["Creed Aventus","Dior Sauvage EDT 100 ml","Tom Ford Oud Wood","Chanel No 5"]}')],
  ['not_found', 404, get('/nowhere')],
];

async function time() {
  for (const [name, status, request] of cases) {
    const app = makeApp();
    const [answered, body] = await ask(app, request);
    if (answered !== status) throw new Error(`${name}: ${answered} ${body}`);
    const rounds = [];
    const calls = 20_000;
    for (let i = 0; i < calls; i++) await ask(app, request);
    for (let round = 0; round < 7; round++) {
      const start = process.hrtime.bigint();
      for (let i = 0; i < calls; i++) await ask(app, request);
      rounds.push(Number(process.hrtime.bigint() - start) / calls);
    }
    rounds.sort((a, b) => a - b);
    console.log(`http/${name}\t${Math.round(rounds[3])}`);
  }
}

const listen = process.argv.indexOf('--listen');
if (listen > 0) {
  const port = Number(process.argv[listen + 1] || 3901);
  makeApp().listen(port, () => console.log(`listening on ${port}, pid ${process.pid}`));
} else {
  time().then(() => process.exit(0), (err) => {
    console.error(err);
    process.exit(1);
  });
}
