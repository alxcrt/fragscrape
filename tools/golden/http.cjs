#!/usr/bin/env node
/**
 * What Express and the middleware of src/index.ts answer, for the Rust server kit
 * (src/http) to answer the same.
 *
 *   mise exec node@22 -- node tools/golden/http.cjs
 *
 * Writes, under tests/golden/http/:
 *   security_headers.json  the headers helmet() sets on every answer
 *   query.json             raw query strings and Express's `req.query` for them
 *   client_ip.json         `req.ip` and `req.protocol` for each 'trust proxy' setting
 *   rate_limit.json        express-rate-limit as index.ts and simple.ts configure it, over a timeline
 *   bodies.json            what express.json() and express.urlencoded() make of a body
 *   fresh.json             `req.fresh` for conditional requests
 *   fresh_lines.json       `req.fresh` when a header comes in several lines, joined as Node joins them
 *
 * Everything runs in this process: no socket is opened, nothing reaches the network.
 */
const fs = require('fs');
const path = require('path');
const { Readable } = require('stream');

const ORACLE = require('../e2e/lib/common.cjs').oraclePath();
const lib = (name) => require(path.join(ORACLE, 'node_modules', name));
const express = lib('express');
const helmet = lib('helmet');
const rateLimit = lib('express-rate-limit');
const qs = lib('qs');
const fresh = lib('fresh');

const out = path.join(__dirname, '../../tests/golden/http');
fs.mkdirSync(out, { recursive: true });
const write = (name, data) => fs.writeFileSync(path.join(out, name), `${JSON.stringify(data, null, 1)}\n`);

/** A response that only remembers its headers */
function fakeResponse() {
  const headers = {};
  return {
    headers,
    headersSent: false,
    statusCode: 200,
    setHeader(name, value) { headers[name.toLowerCase()] = String(value); },
    getHeader(name) { return headers[name.toLowerCase()]; },
    removeHeader(name) { delete headers[name.toLowerCase()]; },
    on() {},
  };
}

async function main() {
  // --- helmet(), with the options index.ts passes (none) ---
  {
    const res = fakeResponse();
    res.setHeader('X-Powered-By', 'Express');
    await new Promise((resolve) => helmet()({ headers: {} }, res, resolve));
    write('security_headers.json', res.headers);
  }

  // --- req.query ---
  {
    const raw = [
      '', 'a=1', 'a=1&b=2', 'a=1&a=2', 'a=1&a=2&a=3', 'a[]=1', 'a[]=1&a[]=2', 'a[0]=1', 'a[1]=x&a[0]=y', 'a[b]=1', 'a[b][c]=1', 'a=1&a[b]=2', 'a[b]=1&a=2', 'a[]=1&a[b]=2',
      'a[21]=1', 'a[20]=1', 'a[19]=1', 'a[5]=1', 'a[05]=1', 'a[-1]=1', 'a[1.5]=1', 'a[ ]=1', 'a[x]=1&a[y]=2', 'a', 'a=', 'a&b', '=1', '&&a=1&&', 'a=1&', 'a=b=c', 'a==', 'a=%20x%20', 'a=x+y', 'a+b=1', 'a%20b=1', 'a=%E2%9C%93', 'a=%zz', 'a=100%',
      'a=%E0%A4%A', 'a=%ff', '%61=1', 'a%5Bb%5D=1', 'a%5B%5D=1', 'a=1;b=2', 'a.b=1', 'a[=1', 'a]=1', 'a[b=1', '[a]=1', '[]=1', 'a[]', 'a[b]', 'A=1&a=2', 'a=%00', 'a=%0A',
      'q=cre&limit=8&brand=Creed', 'text=CREED%20AVENTUS%20eau%20de%20parfum%20100ml', 'ids=1,2,3&include=notes', 'ids=1%2C2', 'w=480&fit=trim&pad=8&bg=f5f2ec&v=7&t=1795830000',
      'size=xl', 'size=xl&size=small', 'size[]=xl', 'a=1&b=2&a=3', 'a[b]=1&a[c]=2', 'a[][b]=1', 'a[0][b]=1&a[0][c]=2', 'a[b]=', 'a[]=', 'a=&a=', 'a[', 'a]', 'a[]x=1', 'a[b]c=1',
      'ab=1&a=2', 'a=2&ab=1', 'a=%2B', 'a=%26%3D', 'toString=1', 'constructor=x', '__proto__=1', 'hasOwnProperty=1', 'a=é', 'é=1', 'a=1#frag',
    ];
    write('query.json', raw.map((input) => ({ input, output: qs.parse(input, { allowPrototypes: true }) })));
  }

  // --- req.ip, req.protocol ---
  {
    const settings = [false, true, 1, 2, 3, 'loopback', 'loopback, 10.0.0.0/8', '10.0.0.1', 'uniquelocal', 'loopback,linklocal,uniquelocal', '::1', 'fc00::/7',
      '192.168.0.0/255.255.0.0', '10.0.0.1, 10.0.0.2', '127.0.0.1/8', '::ffff:10.0.0.0/104', '172.16.0.0/12'];
    const sockets = ['127.0.0.1', '::1', '::ffff:127.0.0.1', '10.0.0.1', '::ffff:10.0.0.1', '203.0.113.9', '2001:db8::1', 'fe80::1', '169.254.3.4', '192.168.1.5', 'fd12:3456::1', '172.20.1.1'];
    const forwarded = [undefined, '198.51.100.7', '198.51.100.7, 10.0.0.2', '198.51.100.7,10.0.0.2,127.0.0.1', ' 198.51.100.7 ,  10.0.0.2 ', '198.51.100.7, , 10.0.0.2', 'unknown, 10.0.0.2',
      '2001:db8::7, ::1', '198.51.100.7, 10.0.0.2, 10.0.0.1', '::ffff:10.0.0.2', 'garbage', '', ',', '1.2.3.4,', 'fe80::2, 192.168.3.3, fd00::9, 172.16.5.5', '198.51.100.7, 2001:DB8::A'];
    const cases = [];
    let n = 0;
    for (const trust of settings) {
      const app = express();
      app.set('trust proxy', trust);
      for (const socket of sockets) {
        // Not every pairing: each setting and socket address with four of the headers in turn, and the protocol on the first
        for (let k = 0; k < 4; k++) {
          const header = forwarded[(n + k * 5) % forwarded.length];
          for (const proto of k === 0 ? [undefined, 'https', 'https, http', ' HTTPS ,http'] : [undefined]) {
            const req = Object.create(app.request);
            req.app = app;
            req.connection = req.socket = { remoteAddress: socket, encrypted: false };
            req.headers = {};
            if (header !== undefined) req.headers['x-forwarded-for'] = header;
            if (proto !== undefined) req.headers['x-forwarded-proto'] = proto;
            cases.push({ input: { trust, socket, forwarded: header ?? null, proto: proto ?? null }, output: { ip: req.ip, protocol: req.protocol } });
          }
        }
        n++;
      }
    }
    write('client_ip.json', cases);
  }

  // --- express-rate-limit ---
  {
    const realNow = Date.now;
    let now = 1_796_500_000_000;
    Date.now = () => now;
    const limiters = {
      // index.ts: the /api limiter (the limits here are small so that a timeline reaches them)
      api: { windowMs: 900_000, max: 3, standardHeaders: true },
      // simple.ts: the image limiters
      images: { windowMs: 60_000, max: 2, standardHeaders: true, legacyHeaders: false },
      // a window that is no whole number of seconds
      odd: { windowMs: 2_500, max: 1, standardHeaders: true },
    };
    const timeline = {
      api: [[0, 'a'], [10, 'a'], [20, 'b'], [999, 'a'], [1000, 'a'], [1001, 'a'], [450_000, 'a'], [450_000, 'b'], [899_999, 'a'], [900_000, 'a'], [900_001, 'a'], [900_019, 'b'], [900_020, 'b'],
        [900_021, 'b'], [900_022, 'b'], [1_000_000, 'b'], [1_799_999, 'a'], [1_800_000, 'a'], [5_000_000, 'a'], [5_000_001, 'c'], [5_000_002, 'c'], [5_000_003, 'c'], [5_000_004, 'c'], [5_000_005, 'c']],
      images: [[0, 'x'], [1, 'x'], [2, 'x'], [59_000, 'x'], [59_001, 'y'], [59_999, 'x'], [60_000, 'x'], [60_001, 'x'], [60_002, 'x'], [119_001, 'y'], [119_002, 'y'], [119_003, 'y'], [300_000, 'x']],
      odd: [[0, 'k'], [1, 'k'], [2499, 'k'], [2500, 'k'], [2501, 'k'], [4999, 'k'], [5000, 'k'], [5001, 'k']],
    };
    const cases = [];
    for (const [name, options] of Object.entries(limiters)) {
      const start = now;
      let limited = false;
      const limiter = rateLimit({ ...options, validate: false, handler: () => { limited = true; } });
      for (const [at, key] of timeline[name]) {
        now = start + at;
        limited = false;
        const res = fakeResponse();
        const passed = await new Promise((resolve) => {
          Promise.resolve(limiter({ ip: key, headers: {}, app: { get: () => false } }, res, () => resolve(true))).then(() => resolve(false));
        });
        delete res.headers.date;
        cases.push({ input: { limiter: name, windowMs: options.windowMs, max: options.max, legacyHeaders: options.legacyHeaders !== false, startMs: start, atMs: at, key }, output: { passed: passed && !limited, headers: res.headers } });
      }
    }
    Date.now = realNow;
    write('rate_limit.json', cases);
  }

  // --- express.json(), express.urlencoded({ extended: true }) ---
  {
    const parsers = [express.json(), express.urlencoded({ extended: true })];
    const read = (headers, body) => new Promise((resolve) => {
      const req = Readable.from(body.length ? [body] : []);
      req.headers = { ...headers };
      if (!('transfer-encoding' in req.headers)) req.headers['content-length'] = String(body.length);
      req.method = 'POST';
      let i = 0;
      const next = (err) => {
        if (err) return resolve({ refused: err.status, type: err.type });
        if (i === parsers.length) return resolve({ body: req.body });
        parsers[i++](req, {}, next);
      };
      next();
    });
    const json = 'application/json';
    const form = 'application/x-www-form-urlencoded';
    /** A JSON object of exactly `bytes` bytes */
    const sized = (bytes) => `{"a":"${'x'.repeat(bytes - 8)}"}`;
    const inputs = [
      [json, '{"text":"Creed Aventus"}'], [json, ' {"a":1} '], [json, '[]'], [json, '[1,2]'], [json, '{}'], [json, ''], [json, '   '], [json, '{nope'], [json, '"text"'], [json, '5'], [json, 'null'], [json, 'true'],
      [json, '{"a":1}x'], [json, '{"a":1,}'], [json, "{'a':1}"], [json, '{"a":01}'], [json, '{"a":1e2,"b":-0,"c":1.50}'], [json, '{"a":"\\u00e9\\ud83d\\ude00"}'], [json, '{"a":1,"a":2}'],
      [json, '﻿{"a":1}'], [json, '{"a":"é😀"}'], [json, '\n\t{"a":[{"b":null}]}\r\n'], [json, '{"__proto__":{"x":1},"a":1}'], [json, '{"a":NaN}'], [json, '{"a":Infinity}'], [json, '{"a":1e999}'],
      ['application/json; charset=utf-8', '{"a":1}'], ['application/json;charset=UTF-8', '{"a":1}'], ['application/json; charset=latin1', '{"a":1}'], ['application/json; charset=utf-16', '{"a":1}'],
      ['APPLICATION/JSON', '{"a":1}'], ['application/vnd.api+json', '{"a":1}'], ['application/json-patch+json', '{"a":1}'], ['text/json', '{"a":1}'], ['text/plain', '{"a":1}'], [undefined, '{"a":1}'],
      ['application/jsonx', '{"a":1}'], ['application/json ; charset=utf-8', '{"a":1}'], ['application/json; foo=bar', '{"a":1}'], ['json', '{"a":1}'], ['multipart/form-data; boundary=x', 'x'],
      [form, 'text=Creed+Aventus'], [form, 'text=a&texts[]=b&texts[]=c'], [form, 'texts=a&texts=b'], [form, 'a[b]=1&a[c]=2'], [form, ''], [form, 'a=%E2%9C%93&b=%zz'], [form, 'limit=3&text=x'],
      ['application/x-www-form-urlencoded; charset=utf-8', 'a=1'], ['application/x-www-form-urlencoded; charset=latin1', 'a=1'], [form, 'a'], [form, '=x&&b=1'], [form, 'a[0]=x&a[1]=y'], [form, 'a[b][c]=1'],
      [form, Array.from({ length: 1000 }, (_, i) => `k${i}=1`).join('&')], [form, Array.from({ length: 1001 }, (_, i) => `k${i}=1`).join('&')],
    ];
    const cases = [];
    for (const [type, body] of inputs) {
      const headers = type === undefined ? {} : { 'content-type': type };
      cases.push({ input: { type: type ?? null, body }, output: await read(headers, Buffer.from(body)) });
    }
    // Sizes around the limit (100kb = 102400 bytes): only the size is kept, not the body
    for (const bytes of [102_399, 102_400, 102_401, 200_000]) {
      const answer = await read({ 'content-type': json }, Buffer.from(sized(bytes)));
      cases.push({ input: { type: json, jsonOfBytes: bytes }, output: answer.body ? { bodyBytes: JSON.stringify(answer.body).length } : answer });
    }
    for (const bytes of [102_400, 102_401]) {
      const answer = await read({ 'content-type': form }, Buffer.from(`a=${'x'.repeat(bytes - 2)}`));
      cases.push({ input: { type: form, formOfBytes: bytes }, output: answer.body ? { bodyBytes: answer.body.a.length + 2 } : answer });
    }
    for (const encoding of ['gzip', 'deflate', 'br', 'identity', 'IDENTITY', 'zstd']) {
      // The body is not really compressed: only whether the encoding is taken at all is recorded
      const answer = await read({ 'content-type': json, 'content-encoding': encoding }, Buffer.from('{"a":1}'));
      cases.push({ input: { type: json, encoding, body: '{"a":1}' }, output: answer });
    }
    write('bodies.json', cases);
  }

  // --- req.fresh ---
  {
    const etag = '"12-final-small-1795830000"';
    const cases = [];
    const requests = [
      {}, { 'if-none-match': etag }, { 'if-none-match': `W/${etag}` }, { 'if-none-match': '"other"' }, { 'if-none-match': `"other", ${etag}` }, { 'if-none-match': `"other" ,${etag} , "more"` },
      { 'if-none-match': '*' }, { 'if-none-match': etag, 'cache-control': 'no-cache' }, { 'if-none-match': etag, 'cache-control': 'max-age=0' }, { 'if-none-match': etag, 'cache-control': 'max-age=0, no-cache' },
      { 'if-none-match': etag, 'cache-control': 'no-cache=x' }, { 'if-none-match': etag.slice(1, -1) }, { 'if-none-match': '' }, { 'if-none-match': `${etag},` }, { 'if-none-match': 'W/"other", W/' + etag },
      { 'if-none-match': etag.toUpperCase() }, { 'cache-control': 'no-cache' },
    ];
    for (const method of ['GET', 'HEAD', 'POST']) {
      for (const status of [200, 404]) {
        for (const headers of requests) {
          for (const sent of [etag, `W/${etag}`, null]) {
            if ((method !== 'GET' || status !== 200) && sent !== etag) continue;
            // As Express's `req.fresh`
            const isFresh = (method === 'GET' || method === 'HEAD') && ((status >= 200 && status < 300) || status === 304) && fresh(headers, { etag: sent ?? undefined });
            cases.push({ input: { method, status, headers, etag: sent }, output: isFresh });
          }
        }
      }
    }
    write('fresh.json', cases);
  }

  // --- req.fresh, for headers sent in several lines ---
  {
    const http = require('http');
    const etag = '"12-final-small-1795830000"';
    const monday = 'Mon, 30 Nov 2026 10:00:00 GMT';
    const tuesday = 'Tue, 01 Dec 2026 10:00:00 GMT';
    /** `req.headers` as Node makes it of the lines of a request */
    const joined = (lines) => {
      const request = new http.IncomingMessage(null);
      request._addHeaderLines(lines.flat(), lines.length * 2);
      return request.headers;
    };
    const requests = [
      [['If-None-Match', '"other"'], ['If-None-Match', etag]],
      [['If-None-Match', etag], ['If-None-Match', '"other"']],
      [['If-None-Match', '"other"'], ['If-None-Match', '"more"']],
      [['If-None-Match', '"other"'], ['If-None-Match', '*']],
      [['If-None-Match', ''], ['If-None-Match', '']],
      [['If-None-Match', ''], ['If-None-Match', etag]],
      [['If-None-Match', ''], ['If-None-Match', etag], ['If-None-Match', '']],
      [['If-None-Match', ''], ['If-None-Match', '']],
      [['If-None-Match', ','], ['If-None-Match', ',']],
      [['If-None-Match', etag], ['Cache-Control', 'max-age=0'], ['Cache-Control', 'no-cache']],
      [['If-None-Match', etag], ['Cache-Control', 'no-cache'], ['Cache-Control', 'max-age=0']],
      [['If-None-Match', etag], ['Cache-Control', 'max-age=0'], ['Cache-Control', 'no-store']],
      [['If-None-Match', etag], ['Cache-Control', '\tno-cache']],
      [['If-None-Match', etag], ['Cache-Control', 'max-age=0,\u00a0no-cache\u00a0']],
      [['If-None-Match', etag], ['Cache-Control', 'max-age=0, no-cache\u00e9']],
      [['If-None-Match', etag], ['Cache-Control', 'm\u00e9x, no-cache']],
      [['If-None-Match', etag], ['Cache-Control', 'NO-CACHE']],
      [['If-None-Match', etag], ['Cache-Control', 'no-cache ; x']],
      [['If-Modified-Since', tuesday], ['If-Modified-Since', 'Sun, 29 Nov 2026 10:00:00 GMT']],
      [['If-Modified-Since', 'Sun, 29 Nov 2026 10:00:00 GMT'], ['If-Modified-Since', tuesday]],
      [['If-Modified-Since', ''], ['If-Modified-Since', tuesday]],
      [['If-Modified-Since', tuesday], ['If-None-Match', '"other"'], ['If-None-Match', etag]],
      [['If-Modified-Since', tuesday], ['Cache-Control', 'max-age=0'], ['Cache-Control', 'no-cache']],
    ];
    const cases = [];
    for (const lines of requests) {
      for (const sent of [etag, '']) {
        const headers = joined(lines);
        // As Express's `req.fresh`, for a GET answered 200 (`res.get` of a header that is not set is undefined)
        const isFresh = fresh(headers, { etag: sent, 'last-modified': monday });
        cases.push({ input: { lines, etag: sent, lastModified: monday }, output: isFresh });
      }
    }
    write('fresh_lines.json', cases);
  }
}

main().then(() => console.log('written'), (err) => { console.error(err); process.exit(1); });
