#!/usr/bin/env node
/**
 * Golden data of the reader of shops' pages (src/catalog/web_pages.rs):
 * tests/golden/web_pages/*.json.
 * Run: mise exec node@22 -- node tools/golden/web_pages.cjs
 *
 *  - robots.json: robots files made from a seed, each with addresses of its host: whether
 *    the reader may read them and the delay asked of it, as the package the TypeScript asks
 *    (robots-parser 3.0.1) answers for "PriceCheck";
 *  - labels.json: names of character sets, and the one Node's TextDecoder takes each for;
 *  - fetched.json: answers of shops (status, headers, bytes) and what the TypeScript's shop
 *    client makes of each: the page as text in the character set it declares and where a
 *    redirect points, or no page;
 *  - public.json: what a resolver names for a host, and the addresses a connection may use;
 *  - redirects.json: where a redirect leads from a page, and whether that may be read;
 *  - interstitial.json: answers, and whether they are the wall some shops put up;
 *  - scenarios.json: whole readings replayed under a clock that stands still (tools/golden/
 *    web-clock.cjs): pages that answer, are gone, refuse, redirect, never answer or fail, with
 *    their robots files, read once and again within and after the day things are remembered
 *    for: the readings, every request in order with its time and the seconds it was given,
 *    and the rows left in upstream_state.
 *
 * Nothing here reaches the network: undici's fetch, the shop client, the resolver, the
 * clock, the timers, the log and the database (in memory) are stand-ins.
 */
const corpus = require('./text-corpus.cjs');
const fs = require('node:fs');
const path = require('node:path');

process.env.NODE_ENV = 'test';
const loggerPath = require.resolve(`${corpus.ORACLE}/dist/utils/logger.js`);
const quiet = { warn() {}, error() {}, info() {}, debug() {} };
require.cache[loggerPath] = { id: loggerPath, filename: loggerPath, loaded: true, exports: { __esModule: true, default: quiet } };

const Database = corpus.pack('better-sqlite3');
const mem = new Database(':memory:');
corpus.load('database/database.js').default.db = mem;
corpus.load('catalog/catalog.js').initCatalog();
const undici = corpus.pack('undici');
const iconv = corpus.pack('iconv-lite');
const robotsParser = corpus.pack('robots-parser');
const web = corpus.load('catalog/webDiscovery.js');
const pages = corpus.load('catalog/webPages.js');
const { transport } = corpus.load('catalog/upstream.js');
const fetchPage = pages.shopClient.get;

const r = corpus.rng(20261208);
const some = (least, most) => least + r.below(most - least + 1);
const times = (count, make) => Array.from({ length: count }, (_, i) => make(i));
const write = (name, cases) => corpus.write('web_pages', name, cases);
const ch = (code) => String.fromCodePoint(code);
const hex = (bytes) => Buffer.from(bytes).toString('hex');
const DAY = 86400000;

// ---------- robots.txt ----------

function robots() {
  const TOKEN = 'PriceCheck';
  const AGENTS = ['*', '*', '*', '*', 'PriceCheck', 'PriceCheck', 'PriceCheck', 'pricecheck', 'PRICECHECK', 'PriceCheck/1.0', 'pricecheck/2.1 (+https://shop.example/bot)', 'PriceCheckBot', 'Price Check', 'PriceChec', `PriceChec${ch(0x212a)}`, `PR${ch(0x130)}CECHECK`,
    'Googlebot', 'bingbot', 'GPTBot', 'AhrefsBot', '', '/', '*/1', 'price*', '**', `${ch(0xa0)}PriceCheck${ch(0xfeff)}`, 'PriceCheck # ours'];
  const NAMES = {
    agent: ['User-agent', 'User-agent', 'User-agent', 'user-agent', 'USER-AGENT', 'User-Agent', 'uSeR-aGeNt'],
    disallow: ['Disallow', 'Disallow', 'Disallow', 'disallow', 'DISALLOW', 'DisAllow'],
    allow: ['Allow', 'Allow', 'allow', 'ALLOW'],
    delay: ['Crawl-delay', 'crawl-delay', 'Crawl-Delay', 'CRAWL-DELAY'],
  };
  const OTHER = ['Sitemap: https://shop.example/sitemap.xml', 'Host: shop.example', 'Noindex: /x', 'Clean-param: ref /p/', 'Request-rate: 1/5', 'Useragent: PriceCheck', 'User agent: PriceCheck', 'Disallow /p/', 'garbage', ': /p/', ' : x', 'Disallow', '<html><body>404</body></html>',
    'Visit-time: 0600-0845', `Disallo${ch(0x212a)}: /`, `${ch(0x17f)}itemap: /x`, '# a comment', '#', 'sitemap:', 'HOST:'];
  const DELAYS = ['1', '0', '10', '2.5', '0.5', '.5', '5.', '1e3', '1E1', '0x10', 'Infinity', '-Infinity', '-1', '-0', '', 'abc', '1 2', '5s', '1,5', '86400', '2.5005', '+3', '1_000', '0b11', '0o17', 'NaN', ch(0xff11), '007', '3.0', '1e-3', '0X1f', 'infinity', '4 # seconds'];
  const SITE = ['/', '/p', '/p/', '/p/aventus-100ml', '/p/aventus-100ml.html', '/P/Aventus', '/search', '/search?q=aventus', '/search?q=aventus&size=100', '/x?', '/a%2fb', '/a%2Fb', '/a/b', `/${ch(0xe4)}`, '/%C3%A4', '/%c3%a4', '/a b', '/a*b', '/a$', '/a$b', '/index.html', '/index.html?x=1',
    '/shop/creed/aventus.html', '/shop/creed/', '/de_de/parfum/x-C123', '/x.php', '/x.php?y', '/x.php5', '/a^b', "/it's", '/a|b', '/%7Euser', '/~user', '/a%5Eb', '/a+b', '/a%2Bb', '/caf%E9', '/private/', '/private/x', '/private', '/cart', '/checkout/step-1', '/p/x.html?utm=1',
    `/${ch(0x65e5)}${ch(0x672c)}/${ch(0x9999)}${ch(0x6c34)}`, '/a/b/c/d/e/f.html', '/?', '/?q', '/a//b', '/ours', '/private/open', '', '/p?', '/100%', '/%', '/a%zzb', '/x.PHP', '/p/x.html$', '/a?b?c', '/a?b=c$'];
  const RULES = ['/', '/', '/', '', '/p', '/p/', '/p/*', '/p/*.html', '/p/*.html$', '/*.html', '/*.html$', '*.html', '/*?', '/*?*', '/*?q=', '/search', '/search?', '/search?q=', '/search$', '/x$', '/x?$', '/a%2fb', '/a%2Fb', '/a/b', `/${ch(0xe4)}`, '/%C3%A4', '/%c3%a4', '/%c3%A4', '/a b', '/a%20b',
    '/a*b', '/a$', '/a$b', '/a%24', '/index.html', '/shop/', '/shop/*/aventus', '/de_de/', '/x.php', '/x.php$', '/*.php$', '/*.php', '/a^b', '/a%5Eb', '/a%5eb', "/it's", '/it%27s', '/a|b', '/a%7Cb', '/~user', '/%7Euser', '/%7euser', '/a+b', '/caf%E9', '/caf%e9', `/caf${ch(0xe9)}`, '/private',
    '/private/', '/private/*', '/cart', '/checkout', '*', '**', '/*', '/**', '$', '/$', '/*$', '*$', 'p/', '/P', `/${ch(0x65e5)}${ch(0x672c)}/`, '/%', '/%2', '/100%', '/a/*/c/*/e', '/a//b', '/?', '/?q', '/*/', '/p?', '/p$$', '/p/$x', '/ours', '/private/open', '/a:b', 'https://shop.example/p/'];
  const sep = () => r.pick([': ', ': ', ': ', ': ', ':', ' : ', ':\t', ':  ']);
  const file = (urls) => {
    // A rule that speaks of one of the addresses asked about, or one of the list
    const rule = () => {
      if (r.chance(1, 2) || !urls.length) return r.pick(RULES);
      const { pathname, search } = new URL(r.pick(urls));
      let about = (pathname + search).slice(0, some(1, (pathname + search).length));
      if (r.chance(1, 4)) { const at = r.below(about.length + 1); about = `${about.slice(0, at)}*${about.slice(at + some(0, 3))}`; }
      if (r.chance(1, 6)) about += '$';
      if (r.chance(1, 10)) about = about.replace(/%[0-9A-F]{2}/g, (escape) => escape.toLowerCase());
      return about;
    };
    const lines = [];
    if (r.chance(1, 12)) lines.push(r.pick(OTHER));
    times(some(0, 5), () => {
      times(some(1, 3), () => {
        lines.push(`${r.chance(1, 15) ? '  ' : ''}${r.pick(NAMES.agent)}${sep()}${r.pick(AGENTS)}`);
        if (r.chance(1, 14)) lines.push(r.pick(OTHER));
        if (r.chance(1, 10)) lines.push('');
      });
      times(some(0, 6), () => {
        const kind = r.below(10);
        if (kind < 5) lines.push(`${r.pick(NAMES.disallow)}${sep()}${rule()}`);
        else if (kind < 8) lines.push(`${r.pick(NAMES.allow)}${sep()}${rule()}`);
        else if (kind < 9) lines.push(`${r.pick(NAMES.delay)}${sep()}${r.pick(DELAYS)}`);
        else lines.push(r.pick(OTHER));
        if (r.chance(1, 12)) lines[lines.length - 1] += r.pick([' # comment', '#x', '  ', '\t']);
      });
      if (r.chance(2, 3)) lines.push('');
    });
    const end = r.pick(['\n', '\n', '\n', '\r\n', '\r']);
    const text = lines.map((line) => line + (r.chance(1, 20) ? r.pick(['\n', '\r\n', '\r']) : end)).join('');
    return (r.chance(1, 25) ? ch(0xfeff) : '') + text;
  };
  const answer = (text, urls) => {
    const rules = robotsParser('https://shop.example/robots.txt', text);
    const delay = rules.getCrawlDelay(TOKEN);
    return { input: { text, urls }, output: { allowed: urls.map((url) => rules.isAllowed(url, TOKEN) === true), delay: delay === undefined ? null : String(delay) } };
  };
  const all = [...new Set(SITE.map((at) => web.address(`https://shop.example${at}`)).filter(Boolean))];
  const cases = [
    // Those of tests/catalog/webPages.test.ts
    answer('User-agent: *\nDisallow: /private\nAllow: /private/open\n\nUser-agent: PriceCheck\nDisallow: /ours', all),
    answer('User-agent: *\nCrawl-delay: 4', all),
    answer('', all),
    answer('User-agent: *\nDisallow: /', all),
    answer('User-agent: PriceCheck\n\nUser-agent: *\nDisallow: /', all),
    answer('User-agent: *\nUser-agent: PriceCheck\nDisallow: /p\nAllow: /p/$\nCrawl-delay: 7', all),
    answer('User-agent: *\nSitemap: /x\nUser-agent: PriceCheck\nDisallow: /p', all),
    answer('Disallow: /\nUser-agent: *\nAllow: /p', all),
    ...RULES.flatMap((rule) => [answer(`User-agent: *\nDisallow: ${rule}`, all), answer(`User-agent: pricecheck\nAllow: ${rule}\nDisallow: /`, all)]),
    ...DELAYS.map((delay) => answer(`User-agent: *\nCrawl-delay: ${delay}`, all.slice(0, 2))),
  ];
  times(2200, () => {
    const urls = [...new Set(times(some(4, 9), () => r.pick(all)))];
    cases.push(answer(file(urls), urls));
  });
  write('robots', cases);
}

// ---------- the character set of a page ----------

const LABELS = ['unicode-1-1-utf-8', 'unicode11utf8', 'unicode20utf8', 'utf-8', 'utf8', 'x-unicode20utf8', '866', 'cp866', 'csibm866', 'ibm866', 'csisolatin2', 'iso-8859-2', 'iso-ir-101', 'iso8859-2', 'iso88592', 'iso_8859-2', 'iso_8859-2:1987', 'l2', 'latin2',
  'csisolatin3', 'iso-8859-3', 'iso-ir-109', 'iso8859-3', 'iso88593', 'iso_8859-3', 'iso_8859-3:1988', 'l3', 'latin3', 'csisolatin4', 'iso-8859-4', 'iso-ir-110', 'iso8859-4', 'iso88594', 'iso_8859-4', 'iso_8859-4:1988', 'l4', 'latin4',
  'csisolatincyrillic', 'cyrillic', 'iso-8859-5', 'iso-ir-144', 'iso8859-5', 'iso88595', 'iso_8859-5', 'iso_8859-5:1988', 'arabic', 'asmo-708', 'csiso88596e', 'csiso88596i', 'csisolatinarabic', 'ecma-114', 'iso-8859-6', 'iso-8859-6-e', 'iso-8859-6-i', 'iso-ir-127',
  'iso8859-6', 'iso88596', 'iso_8859-6', 'iso_8859-6:1987', 'csisolatingreek', 'ecma-118', 'elot_928', 'greek', 'greek8', 'iso-8859-7', 'iso-ir-126', 'iso8859-7', 'iso88597', 'iso_8859-7', 'iso_8859-7:1987', 'sun_eu_greek',
  'csiso88598e', 'csisolatinhebrew', 'hebrew', 'iso-8859-8', 'iso-8859-8-e', 'iso-ir-138', 'iso8859-8', 'iso88598', 'iso_8859-8', 'iso_8859-8:1988', 'visual', 'csiso88598i', 'iso-8859-8-i', 'logical',
  'csisolatin6', 'iso-8859-10', 'iso-ir-157', 'iso8859-10', 'iso885910', 'l6', 'latin6', 'iso-8859-13', 'iso8859-13', 'iso885913', 'iso-8859-14', 'iso8859-14', 'iso885914', 'csisolatin9', 'iso-8859-15', 'iso8859-15', 'iso885915', 'iso_8859-15', 'l9', 'iso-8859-16',
  'cskoi8r', 'koi', 'koi8', 'koi8-r', 'koi8_r', 'koi8-ru', 'koi8-u', 'csmacintosh', 'mac', 'macintosh', 'x-mac-roman', 'dos-874', 'iso-8859-11', 'iso8859-11', 'iso885911', 'tis-620', 'windows-874', 'cp1250', 'windows-1250', 'x-cp1250', 'cp1251', 'windows-1251', 'x-cp1251',
  'ansi_x3.4-1968', 'ascii', 'cp1252', 'cp819', 'csisolatin1', 'ibm819', 'iso-8859-1', 'iso-ir-100', 'iso8859-1', 'iso88591', 'iso_8859-1', 'iso_8859-1:1987', 'l1', 'latin1', 'us-ascii', 'windows-1252', 'x-cp1252', 'cp1253', 'windows-1253', 'x-cp1253',
  'cp1254', 'csisolatin5', 'iso-8859-9', 'iso-ir-148', 'iso8859-9', 'iso88599', 'iso_8859-9', 'iso_8859-9:1989', 'l5', 'latin5', 'windows-1254', 'x-cp1254', 'cp1255', 'windows-1255', 'x-cp1255', 'cp1256', 'windows-1256', 'x-cp1256', 'cp1257', 'windows-1257', 'x-cp1257',
  'cp1258', 'windows-1258', 'x-cp1258', 'x-mac-cyrillic', 'x-mac-ukrainian', 'chinese', 'csgb2312', 'csiso58gb231280', 'gb2312', 'gb_2312', 'gb_2312-80', 'gbk', 'iso-ir-58', 'x-gbk', 'gb18030', 'big5', 'big5-hkscs', 'cn-big5', 'csbig5', 'x-x-big5',
  'cseucpkdfmtjapanese', 'euc-jp', 'x-euc-jp', 'csiso2022jp', 'iso-2022-jp', 'csshiftjis', 'ms932', 'ms_kanji', 'shift-jis', 'shift_jis', 'sjis', 'windows-31j', 'x-sjis', 'cseuckr', 'csksc56011987', 'euc-kr', 'iso-ir-149', 'korean', 'ks_c_5601-1987', 'ks_c_5601-1989', 'ksc5601', 'ksc_5601', 'windows-949',
  'csiso2022kr', 'hz-gb-2312', 'iso-2022-cn', 'iso-2022-cn-ext', 'iso-2022-kr', 'replacement', 'unicodefffe', 'utf-16be', 'csunicode', 'iso-10646-ucs-2', 'ucs-2', 'unicode', 'unicodefeff', 'utf-16', 'utf-16le', 'x-user-defined'];
const NOT_LABELS = ['', 'utf-7', 'binary', 'utf-32', 'utf-32le', 'utf8mb4', 'none', 'iso-8859-1x', 'cp437', 'cp850', 'ibm850', 'iso-8859-12', 'utf_8', 'latin-1', 'x-mac-greek', 'us', 'unicode-2-0-utf-8', 'iso-8859-17', 'windows-1259', 'cp1252 ', 'utf-8;', 'text/html', 'utf 8', 'u', 'base64', 'hex', 'ucs2', 'utf16le', 'iso-8859-0', 'windows-125', '8859-1', 'iso8859_1', 'cp-1252', 'win1252', 'windows1252', 'euc_jp', 'shiftjis', 'gb-2312', 'big-5', 'tis620'];
/** The character set Node takes a name for, or null */
const named = (label) => { try { return new TextDecoder(label).encoding; } catch { return null; } };

function labels() {
  const all = new Set([...LABELS, ...NOT_LABELS]);
  for (const label of [...LABELS, ...NOT_LABELS]) {
    all.add(label.toUpperCase());
    all.add(label.replace(/[a-z]/g, (letter) => (r.chance(1, 2) ? letter.toUpperCase() : letter)));
    if (r.chance(1, 3)) all.add(`${r.pick([' ', '\t', '\n', '\f', '\r', ' \t '])}${label}${r.pick(['', ' ', '\n', '\r\n'])}`);
    if (r.chance(1, 8)) all.add(`${label}${r.pick([ch(0xa0), ch(0x0b), ch(0), '-', '_', ';', '"'])}`);
    if (r.chance(1, 8)) all.add(`${r.pick([ch(0xa0), ch(0x0b), 'x-', 'cs', '_'])}${label}`);
  }
  write('labels', [...all].map((label) => ({ input: label, output: named(label) })));
}

/** The character sets with characters of two bytes, whose every pair of bytes is asked about */
const TWO_BYTES = ['big5', 'euc-jp', 'shift_jis', 'euc-kr', 'gbk', 'gb18030'];

function decoded() {
  const names = [...new Set(LABELS.map(named).filter(Boolean))];
  write('decoded', names.map((name) => {
    const text = (bytes) => new TextDecoder(name).decode(Buffer.from(bytes));
    // What each byte is alone and, where characters have two bytes, each first byte with each second (a line a pair)
    const single = times(256, (byte) => text([byte]));
    const pairs = TWO_BYTES.includes(name) ? times(0xfe - 0x81 + 1, (lead) => times(0xfe - 0x40 + 1, (trail) => text([0x81 + lead, 0x40 + trail])).join('\n')) : null;
    return { input: name, output: { single, pairs } };
  }));
}

async function fetched() {
  const SAMPLES = ['Creed Aventus 100 ml: 289,00 EUR', `Cr${ch(0xe8)}me br${ch(0xfb)}l${ch(0xe9)}e ${ch(0x2014)} 100 ml ${ch(0xb7)} 89,90 ${ch(0x20ac)}`, `${ch(0xc5)}ngstr${ch(0xf6)}m Zo${ch(0xeb)} na${ch(0xef)}ve Gr${ch(0xf6)}${ch(0xdf)}e`,
    [0x41f, 0x440, 0x438, 0x432, 0x435, 0x442, 0x2c, 0x20, 0x43c, 0x438, 0x440, 0x21, 0x20, 0x20bd].map(ch).join(''), [0x393, 0x3b5, 0x3b9, 0x3ac, 0x20, 0x3c3, 0x3bf, 0x3c5].map(ch).join(''), [0x5e9, 0x5dc, 0x5d5, 0x5dd, 0x20, 0x5e2, 0x5d5, 0x5dc, 0x5dd].map(ch).join(''),
    [0x645, 0x631, 0x62d, 0x628, 0x627].map(ch).join(''), [0x65e5, 0x672c, 0x8a9e, 0x306e, 0x30c6, 0x30ad, 0x30b9, 0x30c8, 0x20, 0x9999, 0x6c34, 0x20, 0x4fa1, 0x683c].map(ch).join(''), [0x4e2d, 0x6587, 0x6587, 0x672c, 0x20, 0x9999, 0x6c34, 0x20, 0x4ef7, 0x683c].map(ch).join(''),
    [0x7e41, 0x9ad4, 0x4e2d, 0x6587, 0x20, 0x9999, 0x6c34, 0x20, 0x50f9, 0x683c].map(ch).join(''), [0xd55c, 0xad6d, 0xc5b4, 0x20, 0xd5a5, 0xc218, 0x20, 0xac00, 0xaca9].map(ch).join(''), [0xe23, 0xe32, 0xe04, 0xe32, 0x20, 0xe19, 0xe49, 0xe33, 0xe2b, 0xe2d, 0xe21].map(ch).join(''),
    [0x5a, 0x61, 0x17c, 0xf3, 0x142, 0x107, 0x20, 0x67, 0x119, 0x15b, 0x6c, 0x105].map(ch).join(''), [0x130, 0x73, 0x74, 0x61, 0x6e, 0x62, 0x75, 0x6c, 0x20, 0x131, 0x11f].map(ch).join(''), `${ch(0x1f9f4)} parfum ${ch(0x1f338)}`, '', '<html><head><title>x</title></head><body>ok</body></html>'];
  // What iconv-lite calls the character sets Node names
  const writer = { ibm866: 'cp866', 'x-mac-cyrillic': 'maccyrillic', 'iso-8859-8-i': 'iso-8859-8', 'utf-16le': 'utf16le', 'utf-16be': 'utf16be', 'iso-2022-jp': null };
  const encoded = (text, label) => {
    const name = named(label);
    if (name === null) return Buffer.from(text, r.chance(1, 2) ? 'utf8' : 'latin1');
    const known = name in writer ? writer[name] : name;
    return known && iconv.encodingExists(known) ? iconv.encode(text, known) : Buffer.from(text, 'utf8');
  };
  const noise = (length) => Buffer.from(times(length, () => (r.chance(1, 3) ? some(0x20, 0x7e) : r.below(256))));
  const BOMS = [[0xef, 0xbb, 0xbf], [0xff, 0xfe], [0xfe, 0xff], [0xef, 0xbb], [0xef, 0xbb, 0xbf, 0xef, 0xbb, 0xbf]].map((bom) => Buffer.from(bom));
  const HEADERS = [null, null, 'text/html', 'text/html; charset={}', 'text/html; charset={}', 'text/html; charset={}', 'text/html;charset={}', 'text/html; charset="{}"', "text/html; charset='{}'", 'text/html; Charset={}', 'text/html; CHARSET = {}', 'text/html;charset={};x=y', 'text/html; charset={} ; q=1',
    'text/html; xcharset={}', 'charset={}', 'text/html; charset=', 'text/html; charset=;{}', 'text/html; charset=""{}', 'text/html; charset="{};x"', 'text/html; charset={}"', 'text/html; charset=\t{}', 'application/octet-stream', 'text/html; charset={}/x', `text/html; charset=${ch(0xa0)}{}`,
    'text/html; charset=x; charset={}', 'text/html; charset={}, text/plain', 'text/html; charset', 'text/html; char set={}', `text/html; charset={}${ch(0xa0)}`, 'text/html; charset=={}', "text/html; charset='\"{}"];
  const METAS = ['<meta charset="{}">', '<meta charset={}>', '<META CHARSET={}>', "<meta charset='{}'/>", '<meta charset={}/>', '<meta http-equiv="Content-Type" content="text/html; charset={}">', '<meta http-equiv=content-type content=text/html;charset={}>', '<meta name=x content="a>b" charset={}>',
    '<metadata charset={}>', '<meta-x charset={}>', '<meta\ncharset = "{}" >', '<meta charset=>{}', '<meta charset="utf-8" charset="{}">', '<meta x="charset={}">', '<!-- <meta charset={}> -->', '<meta>charset={}', '<meta charset = {} >', '<meta name="charset" content="{}">', '<title>charset={}</title>',
    '<meta charset={};x>', '<meta chars et={}>', `<meta charset=${ch(0xa0)}{}>`, '<meta charset=\f{}\f>', '<Meta\tCharSet\t=\t{}>', '<meta charset="{}', '<meta content="charset" charset={}>', '<body><meta charset={}></body>', '< meta charset={}>', '<meta_ charset={}>', '<meta1 charset={}>', '<meta/charset={}>'];
  const label = () => (r.chance(1, 12) ? r.pick(NOT_LABELS) : r.chance(1, 3) ? r.pick(['utf-8', 'UTF-8', 'utf8', 'iso-8859-1', 'ISO-8859-1', 'windows-1252', 'latin1', 'windows-1251', 'iso-8859-15', 'utf-16', 'shift_jis', 'gbk', 'euc-kr', 'big5', 'windows-1250', 'koi8-r']) : r.pick(LABELS));
  const LOCATIONS = ['https://next.example/page', '/b', 'b?x=1', '', '//other.example/x', '../up', '#top', `https://shop.example/caf${ch(0xe9)}`, 'https://shop.example/a b', 'http://shop.example/', '?q=1', 'https://shop.example/a^b', ' /spaced'];
  const cases = [];
  let left = 0;
  const OTHERWISE = new Map([['ibm866', null], ['koi8-u', [0xae, 0xbe]], ['windows-874', null], ['windows-1253', [0xaa]], ['windows-1255', null], ['big5', null], ['euc-jp', null], ['shift_jis', null], ['euc-kr', null], ['iso-2022-jp', null]]);
  const NOT_PROPER = new RegExp(`[${ch(0xfffd)}${ch(0xe000)}-${ch(0xf8ff)}${ch(0x80)}-${ch(0x9f)}${ch(0x1a)}${ch(0x1c)}${ch(0x7f)}]`);
  const add = async (input) => {
    const headers = new undici.Headers();
    for (const [name, value] of input.headers) headers.append(name, Buffer.from(value, 'hex').toString('latin1'));
    const bytes = Buffer.from(input.body, 'hex');
    const parts = [];
    for (let at = 0; at < bytes.length;) { const size = some(1, Math.max(1, bytes.length)); parts.push(bytes.subarray(at, at + size)); at += size; }
    undici.fetch = async (url, init) => {
      if (url !== 'https://shop.example/page' || init.redirect !== 'manual' || init.headers['User-Agent'] !== pages.PAGE_AGENT) throw new Error('not the request expected');
      const none = [204, 205, 304].includes(input.status) || !bytes.length;
      return new undici.Response(none ? null : new ReadableStream({ start(stream) { for (const part of parts) stream.enqueue(new Uint8Array(part)); stream.close(); } }), { status: input.status, headers });
    };
    let output;
    try { output = await fetchPage('https://shop.example/page', 5); } catch (err) { output = { error: err instanceof RangeError ? 'character set' : String(err.message) }; }
    // Node reads some character sets otherwise than the standard does, which the Rust follows
    // (decoded.json has every byte and pair of bytes, and its test in web_pages_test.rs says
    // where the two part): of pages in those, only what Node read as proper characters is asked
    const type = headers.get('content-type');
    const label = type?.match(/charset\s*=\s*["']?([^\s;"']+)/i)?.[1] ?? bytes.subarray(0, 4096).toString('latin1').match(/<meta\b[^>]*charset\s*=\s*["']?([^\s;"'/>]+)/i)?.[1] ?? 'utf-8';
    const set = named(label);
    if (output.body !== undefined && OTHERWISE.has(set) && (NOT_PROPER.test(output.body) || (OTHERWISE.get(set) ?? []).some((byte) => bytes.includes(byte)))) { left++; return; }
    cases.push({ input, output });
  };
  // A header's value as a client hands it on: without the white space around it
  const header = (name, text) => [name, hex(Buffer.from(text.replace(/^[\t\n\r ]+|[\t\n\r ]+$/g, ''), 'utf8'))];
  // Those of tests/catalog/webPages.test.ts
  await add({ status: 200, headers: [header('content-type', 'text/html')], body: hex('<html>ok</html>') });
  await add({ status: 302, headers: [header('location', 'https://next.example/page')], body: '' });
  await add({ status: 200, headers: [header('content-type', 'text/html; charset=iso-8859-1')], body: hex(Buffer.from(`<html>Gr${ch(0xf6)}${ch(0xdf)}e</html>`, 'latin1')) });
  await add({ status: 200, headers: [], body: hex(Buffer.from(`<meta charset=windows-1252>Gr${ch(0xf6)}${ch(0xdf)}e`, 'latin1')) });
  // A character set named after the first 4096 bytes is not looked for
  for (const before of [4000, 4070, 4071, 4072, 4073, 4080, 4096, 5000]) {
    await add({ status: 200, headers: [], body: hex(Buffer.concat([Buffer.alloc(before, ' '), Buffer.from(`<meta charset="windows-1251">${'ïðèâåò'}`, 'latin1')])) });
  }
  // Every character set, declared in the header, over text written in it and over bytes of any kind
  for (const name of new Set(LABELS.map(named).filter(Boolean))) {
    for (const text of SAMPLES) await add({ status: 200, headers: [header('content-type', `text/html; charset=${name}`)], body: hex(encoded(text, name)) });
    for (const length of [1, 2, 3, 5, 8, 13, 21, 34, 55]) await add({ status: 200, headers: [header('content-type', `text/html; charset=${name}`)], body: hex(noise(length)) });
    for (const bom of BOMS) await add({ status: 200, headers: [header('content-type', `text/html; charset=${name}`)], body: hex(Buffer.concat([bom, encoded('ok', name)])) });
  }
  for (let n = 0; n < 2200; n++) {
    const status = r.chance(4, 5) ? 200 : r.pick([301, 302, 303, 307, 308, 404, 410, 403, 429, 500, 503, 204, 304, 201, 206]);
    const headers = [];
    const said = label();
    const inHeader = r.pick(HEADERS);
    if (inHeader !== null) headers.push(header('content-type', inHeader.replace('{}', said)));
    if (r.chance(1, 30)) headers.push(header('content-type', r.pick(HEADERS.filter(Boolean)).replace('{}', label())));
    if (status >= 300 && status < 400 ? r.chance(9, 10) : r.chance(1, 20)) headers.push(header('location', r.pick(LOCATIONS)));
    if (r.chance(1, 40)) headers.push(header('location', r.pick(LOCATIONS)));
    if (r.chance(1, 5)) headers.push(header(r.pick(['x-charset', 'content-language', 'content-location']), r.pick(['utf-16', 'de', '/x'])));
    const inMeta = r.chance(1, 2) ? label() : null;
    const meta = inMeta === null ? '' : r.pick(METAS).replace('{}', inMeta);
    // The text is written in the character set that will be found (or in another, now and then)
    const written = r.chance(1, 10) ? label() : inHeader !== null && inHeader.includes('{}') && !r.chance(1, 6) ? said : inMeta ?? 'utf-8';
    const text = `${r.chance(1, 4) ? `${' '.repeat(some(0, 30))}<html><head>` : ''}${meta}${r.pick(SAMPLES)}${r.chance(1, 4) ? r.pick(SAMPLES) : ''}`;
    let body = encoded(text, written);
    if (r.chance(1, 12)) body = Buffer.concat([r.pick(BOMS), body]);
    if (r.chance(1, 10)) body = Buffer.concat([body, noise(some(1, 12))]);
    if (r.chance(1, 25)) body = body.subarray(0, some(0, body.length));
    // An answer of these statuses has no body
    if ([204, 205, 304].includes(status)) body = Buffer.alloc(0);
    await add({ status, headers, body: hex(body) });
  }
  // ISO-2022-JP, which iconv-lite does not write: the characters of EUC-JP between the marks that begin and end them
  for (const text of SAMPLES) {
    const parts = [];
    for (const one of text) {
      const bytes = iconv.encode(one, 'euc-jp');
      if (bytes.length === 1 && bytes[0] < 0x80) parts.push(bytes);
      else if (bytes.length === 2 && bytes[0] >= 0xa1 && bytes[1] >= 0xa1) parts.push(Buffer.from([0x1b, 0x24, 0x42, bytes[0] - 0x80, bytes[1] - 0x80, 0x1b, 0x28, 0x42]));
    }
    await add({ status: 200, headers: [header('content-type', 'text/html; charset=iso-2022-jp')], body: hex(Buffer.concat(parts)) });
  }
  console.log(`(${left} answers left out: in a character set Node reads otherwise than the standard)`);
  write('fetched', cases);
}

// ---------- only public hosts ----------

async function publicHosts() {
  const V4 = [['0.0.0.0', 8], ['10.0.0.0', 8], ['100.64.0.0', 10], ['127.0.0.0', 8], ['169.254.0.0', 16], ['172.16.0.0', 12], ['192.0.0.0', 24], ['192.0.2.0', 24], ['192.168.0.0', 16], ['198.18.0.0', 15], ['198.51.100.0', 24], ['203.0.113.0', 24], ['224.0.0.0', 4], ['240.0.0.0', 4]];
  const number = (ip) => ip.split('.').reduce((sum, part) => sum * 256 + Number(part), 0);
  const dotted = (n) => [24, 16, 8, 0].map((shift) => Math.floor(n / 2 ** shift) % 256).join('.');
  const v4 = new Set(['93.184.216.34', '8.8.8.8', '1.1.1.1', '255.255.255.255', '0.0.0.0', '127.0.0.1', '10.0.0.1', '100.64.0.1', '169.254.169.254', '192.168.1.1', '223.255.255.255', '1.0.0.0']);
  for (const [base, bits] of V4) {
    const first = number(base);
    const last = first + 2 ** (32 - bits) - 1;
    for (const n of [first - 1, first, first + 1, last - 1, last, last + 1, first + r.below(last - first + 1)]) if (n >= 0 && n <= 0xffffffff) v4.add(dotted(n));
  }
  times(60, () => v4.add(dotted(r.next())));
  const v6 = new Set(['::', '::1', '2000::', '3fff:ffff:ffff:ffff:ffff:ffff:ffff:ffff', '1fff:ffff:ffff:ffff:ffff:ffff:ffff:ffff', '4000::', '2001::1', '2001:1ff:ffff:ffff:ffff:ffff:ffff:ffff', '2001:200::1', '2001:db8::1', '2001:db8:ffff:ffff:ffff:ffff:ffff:ffff',
    '2001:db7:ffff:ffff:ffff:ffff:ffff:ffff', '2001:db9::', '2002::1', '2002:5db8:d822::1', '2002:ffff:ffff:ffff:ffff:ffff:ffff:ffff', '2003::', '2001:ffff::1', 'fc00::1', 'fd12:3456:789a::1', 'fe80::1', 'ff02::1', '::ffff:127.0.0.1', '::ffff:8.8.8.8', '::ffff:93.184.216.34',
    '64:ff9b::808:808', '2606:4700:4700::1111', '2a00:1450:4001:81b::200e', '2620:fe::fe', '100::1', '2001:4860:4860::8888', '2001:0:1::1', '2001:1::1', '2001:2::1', '2001:20::1', '3000::1', '2400:cb00::1', '2a03:2880:f12f:83:face:b00c:0:25de']);
  times(40, () => v6.add(times(8, (i) => (i === 0 ? 0x2000 + r.below(0x2000) : r.below(0x10000)).toString(16)).join(':')));
  times(20, () => v6.add(times(8, () => r.below(0x10000).toString(16)).join(':')));
  const pool = [...v4].map((address) => ({ address, family: 4 })).concat([...v6].map((address) => ({ address, family: 6 })));
  const lookup = pages.network.lookup;
  const cases = [];
  const ask = async (addresses, options) => {
    pages.network.lookup = async () => addresses;
    const output = await new Promise((resolve) => pages.publicLookup('shop.example', options, (err, found, family) => resolve(err ? { error: err.message } : { addresses: options.all ? found.map((one) => one.address) : [found] })));
    cases.push({ input: { addresses: addresses.map((one) => one.address), all: options.all === true, family: options.family ?? 0 }, output });
  };
  const options = () => r.pick([{ all: true }, { all: true }, { family: 0 }, { family: 4 }, { family: 6 }, {}]);
  for (const one of pool) await ask([one], { all: true });
  await ask([], { all: true });
  await ask([], {});
  const open = pool.filter((one) => cases.some((made) => made.input.addresses.length === 1 && made.input.addresses[0] === one.address && !made.output.error));
  for (let n = 0; n < 1500; n++) {
    const from = r.chance(3, 4) ? open : pool;
    await ask(times(some(1, 4), () => r.pick(from)), options());
  }
  pages.network.lookup = lookup;
  write('public', cases);
}

// ---------- where a redirect leads ----------

function redirects() {
  const AT = ['https://shop.example/a', 'https://shop.example/', 'https://www.shop.example/de/p/aventus-100ml.html?size=100', 'https://shop.example/a/b/c', 'https://shop.example/a/b/', 'https://shop.example/a^b/c', 'https://shop.example/x?y=^', 'https://shop.example/robots.txt', 'https://xn--mnchen-3ya.example/p'];
  const TO = ['', '/', '/again', 'again', './x', '../x', '../../x', '../../../x', '/a/./b/../c', '?size=50', '#top', '/Case?Size=50#top', 'https://next.example/Case?Size=50#top', '//next.example/x', '///next.example/x', 'https:next.example/x', 'https:/next.example/x', 'https:x', 'HTTPS://NEXT.EXAMPLE/X',
    'http://shop.example/a', 'https://localhost/a', 'https://127.0.0.1/a', 'https://www.parfumo.de/a', 'https://www.fragrantica.com/a', 'https://www.ebay.de/a', 'https://shop.example:8443/a', 'https://shop.example:443/a', 'https://u:p@shop.example/a', 'ftp://shop.example/a', 'javascript:alert(1)',
    'mailto:a@shop.example', 'data:text/html,x', 'https://', 'https:///', 'http://[', 'https://[::1]/a', 'https://exa mple.com/', 'https://exa^mple.com/', 'https://a b/', '\\\\next.example\\x', '/a\\b', 'a^b', '/a^b?c^d#e^f', '/%5E^%5e', '^', '?^', ' /spaced ', '\t/tab\n', '/a\tb', '/a b', '/a%20b',
    `/caf${ch(0xe9)}`, `/caf${ch(0xc3)}${ch(0xa9)}`, `https://m${ch(0xfc)}nchen.example/x`, `https://shop.${ch(0x440)}${ch(0x444)}/x`, '/a|b', '/a"b', '/a<b>', '/a`b', '/a{b}', "/it's", '/[x]', '/%zz', '/%2f', '/a%5eb', '/x;y=z', '/a~b', `/${'a'.repeat(480)}`, `/${'a'.repeat(470)}`, '.', '..', '/..', '/.', '//', '/?', '/#',
    '?', '#', 'x#', 'x?', ':', 'a:b', '/a:b', '1:2', 'shop.example/x', 'www.next.example', './/x', '/..//x', 'https://next.example', 'https://next.example?x', 'https://next.example#x', 'https://NEXT.example./x', 'https://next..example/x', 'https://-next.example/x', 'https://next.example/a/../b/./c',
    `https://next.example/${ch(0x65e5)}${ch(0x672c)}`, `/${ch(0x1f338)}`, `${ch(0xa0)}/nbsp`, `${ch(0xfeff)}/bom`, '%2e%2e/x', '/%2e%2e/x', '/a/%2E./x', '/x/.%2e', 'blob:https://shop.example/1', 'file:///etc/passwd', 'about:blank', 'ws://shop.example/', 'wss://shop.example/', 'https://shop.example/a?b#c?d#e'];
  const cases = new Map();
  const add = (at, redirect) => {
    let href = null;
    try { href = new URL(redirect, at).href; } catch { /* no address */ }
    cases.set(`${at}\n${redirect}`, { input: { at, redirect }, output: { href, address: href === null ? null : web.address(href) } });
  };
  for (const at of AT) for (const to of TO) add(at, to);
  const PARTS = ['/', '/', '/', '..', '.', 'a', 'b', 'p', 'x.html', '^', '%5E', '%5e', '?', '?', '#', '=', '&', ' ', '%20', '\\', ':', '//', 'https:', 'http:', 'next.example', 'shop.example', '@', '~', '|', '%', ch(0xe9), ch(0x65e5), '\t', "'", '"', '<', '>', '`', '{', '}', '[', ']', ';', ',', '+', '*', '$', '!', '(', ')'];
  times(3000, () => add(r.pick(AT), times(some(1, 7), () => r.pick(PARTS)).join('')));
  write('redirects', [...cases.values()]);
}

// ---------- the wall some shops put up ----------

function interstitial() {
  // The expression as webPages.ts has it, taken from the compiled file
  const source = fs.readFileSync(path.join(corpus.ORACLE, 'dist', 'catalog', 'webPages.js'), 'utf8');
  const found = source.match(/const interstitial = (.*);\n/g);
  if (!found || found.length !== 1) throw new Error('the expression is not where it was');
  const wall = new Function('res', `return ${found[0].slice('const interstitial = '.length, -2)};`);
  const VERIFY = ['/_sec/verify?provider=interstitial', '/_sec/verify?provider=interstitial', '/_sec/verify?provider=Interstitial', '/_sec/verify?provider=other', '', '/_SEC/verify?provider=interstitial', 'xhr.open("POST", "/_sec/verify?provider=interstitial", false)'];
  const FRAMES = ['<iframe src="/interstitial/ic.html"></iframe>', "<iframe src='/interstitial/ic.html'></iframe>", '<IFRAME SRC="/INTERSTITIAL/IC.HTML"></IFRAME>', '<iframe id="sec-if" style="x" src="https://shop.example/_sec/interstitial/ic.html">', '<iframe src=/interstitial/ic.html>',
    '<iframe src="/interstitial/ic.html?x=1">', '<iframe src="/interstitial/ic_html">', '<iframes src="/interstitial/ic.html">', '<iframe-x src="/interstitial/ic.html">', '<iframe data-src="/interstitial/ic.html">', '<iframe>src="/interstitial/ic.html"', '<iframe title="a>b" src="/interstitial/ic.html">',
    '<iframe\nsrc="/interstitial/ic.html"\n>', '<iframe src="a\'/interstitial/ic.html">', '<iframe src="interstitial/ic.html">', '<iframe src="/x/interstitial/ic.html\'>', '<iframe xsrc="/interstitial/ic.html">', '<iframe src = "/interstitial/ic.html">', '', '<frame src="/interstitial/ic.html">',
    `<${ch(0x130)}frame src="/interstitial/ic.html">`, `<iframe src="/interstitial/ic.html${ch(0x201d)}>`, `<iframe src="/${ch(0x131)}nterstitial/ic.html">`, `<iframe src="/interstitial/ic.html">`.replace('s', ch(0x17f)), `<iframe src="/intersti${ch(0x212a)}tial/ic.html">`, '<iframe src="/interstitial/ic.htm"><a href="/interstitial/ic.html">'];
  const FILL = ['<html>', '<meta http-equiv="refresh" content="5; URL=?bm-verify=challenge">', '<script>', '</script>', '</html>', 'x', '\n', ' ', '<p>ok</p>'];
  const cases = [{ status: 200, body: '<html><meta http-equiv="refresh" content="5; URL=?bm-verify=challenge"><iframe src="/interstitial/ic.html"></iframe><script>xhr.open("POST", "/_sec/verify?provider=interstitial", false)</script></html>' }];
  times(1500, () => cases.push({ status: r.chance(9, 10) ? 200 : r.pick([201, 403, 404, 500, 302]), body: times(some(1, 6), () => r.pick([r.pick(FILL), r.pick(FRAMES), r.pick(VERIFY)])).join('') }));
  write('interstitial', cases.map((input) => ({ input, output: wall(input) })));
}

// ---------- whole readings ----------

async function scenarios() {
  const clock = require('./web-clock.cjs');
  const TEXTS = ['', 'User-agent: *\nDisallow:', 'User-agent: *\nDisallow: /private/', 'User-agent: PriceCheck\nDisallow: /\n\nUser-agent: *\nAllow: /', 'User-agent: *\nDisallow: /\n\nUser-agent: pricecheck\nAllow: /p/\nDisallow: /', 'User-agent: *\nCrawl-delay: 3', 'User-agent: *\nCrawl-delay: 5.5\nDisallow: /private/',
    'User-agent: *\nCrawl-delay: 20', 'User-agent: *\nCrawl-delay: 0.5', 'User-agent: *\nCrawl-delay: Infinity', 'User-agent: *\nCrawl-delay: 2.5005', 'User-agent: *\nCrawl-delay: 4\n\nUser-agent: PriceCheck\nCrawl-delay: 1', '<html><body>Not found</body></html>', 'User-agent: *\nDisallow: /*.html$',
    'User-agent: *\nDisallow: /*?', 'User-agent: *\nDisallow: /', 'User-agent: *\nCrawl-delay: 7\nDisallow: /de/', 'User-agent: *\nCrawl-delay: -3'];
  const WALL = '<html><meta http-equiv="refresh" content="5; URL=?bm-verify=challenge"><iframe src="/interstitial/ic.html"></iframe><script>xhr.open("POST", "/_sec/verify?provider=interstitial", false)</script></html>';
  const LATENCIES = [3, 17, 41, 97, 233, 487, 911, 1499, 2203, 3301, 4703, 7919];
  const latency = () => (r.chance(1, 25) ? some(9000, 16000) : r.pick(LATENCIES) + r.below(40));
  const FORBIDDEN = ['http://shop.example/a', 'https://localhost/a', 'https://127.0.0.1/a', 'https://www.parfumo.de/a', 'https://www.fragrantica.com/a', 'https://www.ebay.de/a', 'https://shop.example:8443/a', 'https://u:p@shop.example/a', 'not an address', '', 'https://', 'javascript:alert(1)'];

  const make = (n) => {
    const hosts = times(some(1, 3), (i) => `${r.chance(1, 6) ? 'www.' : ''}shop${n}${'abc'[i]}.example`);
    const routes = {};
    const all = [];
    let moved = 0;
    // What a page answers, one time
    const answer = (url, depth) => {
      const kind = r.below(100);
      if (kind < 56) return { ms: latency(), status: 200, body: `<html>${url}</html>` };
      if (kind < 62) return { ms: latency(), status: r.pick([404, 410]) };
      if (kind < 68) return { ms: latency(), status: r.pick([403, 429]) };
      if (kind < 73) return { ms: latency(), status: r.pick([500, 503, 202, 204, 401]), body: 'x' };
      if (kind < 88) return { ms: latency(), status: r.pick([301, 302, 303, 307, 308]), redirect: target(url, depth) };
      if (kind < 92) return { hangs: true };
      if (kind < 95) return { ms: latency(), error: r.pick(['request failed: connection reset', 'page too large', 'request failed: host is not public']) };
      if (kind < 97) return { ms: latency(), status: 200, body: WALL };
      return { ms: latency(), status: 200, body: '' };
    };
    // Where a redirect points: a page there is, a new one (which then answers too), nowhere that may be read
    const target = (url, depth) => {
      const kind = r.below(20);
      if (kind < 5 && all.length) return r.pick(all);
      if (kind < 6) return url;
      if (kind < 7) return '';
      if (kind < 9) return r.pick(FORBIDDEN).replace('shop.example', new URL(url).hostname);
      const host = r.chance(2, 3) ? new URL(url).hostname : r.pick(hosts);
      const to = `/moved/${moved++}${r.pick(['', '.html', '?from=1', '#top'])}`;
      const written = r.pick([to, to, `https://${host}${to}`, `//${host}${to}`, `..${to}`]);
      let href = null;
      try { href = web.address(new URL(written, url).href); } catch { /* nowhere */ }
      if (href && !routes[href]) routes[href] = depth < 5 ? times(some(1, 2), () => answer(href, depth + 1)) : [{ ms: latency(), status: 200, body: `<html>${href}</html>` }];
      return written;
    };
    const robotsAnswer = (host, depth) => {
      const kind = r.below(100);
      if (kind < 66) return { ms: latency(), status: 200, body: r.pick(TEXTS) };
      if (kind < 76) return { ms: latency(), status: r.pick([404, 404, 410]) };
      if (kind < 81) return { ms: latency(), status: r.pick([401, 500, 503]), body: 'no' };
      if (kind < 85) return { ms: latency(), status: r.pick([403, 429]) };
      if (kind < 92) {
        const to = r.pick([`/robots-${depth}.txt`, `https://www.${host}/robots.txt`, `http://${host}/robots.txt`, '/robots.txt', '', `https://${r.pick(hosts)}/robots.txt`, 'https://127.0.0.1/robots.txt']);
        let href = null;
        try { href = web.address(new URL(to, `https://${host}/robots.txt`).href); } catch { /* nowhere */ }
        if (href && !routes[href] && depth < 5) routes[href] = [robotsAnswer(new URL(href).hostname, depth + 1)];
        return { ms: latency(), status: r.pick([301, 302, 307, 308]), redirect: to };
      }
      if (kind < 95) return { hangs: true };
      if (kind < 98) return { ms: latency(), error: 'request failed: connection reset' };
      return { ms: latency(), status: 200, body: WALL };
    };
    for (const host of hosts) {
      for (let i = some(1, 4); i > 0; i--) all.push(`https://${host}${r.pick(['/p/', '/p/', '/private/', '/', '/de/'])}item-${i}${r.pick(['', '', '.html', '?size=100'])}`);
    }
    for (const host of hosts) routes[`https://${host}/robots.txt`] ??= times(some(1, 2), () => robotsAnswer(host, 0));
    for (const url of all) routes[url] ??= times(some(1, 3), () => answer(url, 0));
    const asked = () => times(r.pick([1, 1, 2, 3, 4, 5, 6, 8]), () => (r.chance(1, 14) ? r.pick([...FORBIDDEN, `${r.pick(all)}#top`, ` ${r.pick(all)} `, r.pick(all).replace('https://', 'HTTPS://')]) : r.pick(all)));
    const steps = [{ wait: 0, read: asked() }];
    times(r.pick([0, 0, 1, 1, 1, 2, 3]), () => steps.push({ wait: r.pick([0, 1, 500, 1999, 2000, 2001, 14000, 60000, 3600000, DAY - some(0, 20000), DAY - 1, DAY, DAY + 1, DAY + some(0, 20000), 2 * DAY]), read: asked() }));
    return { no_gap: r.chance(1, 10), routes, steps };
  };

  const replay = async (input) => {
    clock.set(clock.T0);
    mem.prepare('DELETE FROM upstream_state').run();
    transport.noGap = input.no_gap;
    const left = new Map(Object.entries(input.routes).map(([url, answers]) => [url, [...answers]]));
    let requests = [];
    pages.shopClient.get = (url, seconds) => new Promise((resolve, reject) => {
      requests.push([clock.now() - clock.T0, url, seconds]);
      const answers = left.get(url);
      const answer = !answers ? { ms: 11, status: 404 } : answers.length > 1 ? answers.shift() : answers[0];
      if (answer.hangs) setTimeout(() => reject(new Error(`timed out after ${seconds} s`)), seconds * 1000);
      else setTimeout(() => (answer.error ? reject(new Error(answer.error)) : resolve({ status: answer.status, body: answer.body ?? '', redirect: answer.redirect ?? '' })), answer.ms);
    });
    const output = [];
    for (const step of input.steps) {
      await clock.wait(step.wait);
      requests = [];
      const began = clock.now();
      const ended = await clock.until(() => pages.readPages(step.read));
      if (ended.error) throw ended.error;
      if (clock.pending()) throw new Error('timers are left when the pages are read');
      output.push({ readings: ended.value, requests, rows: mem.prepare('SELECT key, CAST(value AS TEXT) AS value FROM upstream_state ORDER BY key').all().map((row) => [row.key, row.value]), took: clock.now() - began });
    }
    return output;
  };

  const cases = [];
  for (let n = 0; n < 900; n++) {
    const input = make(n);
    cases.push({ input, output: await replay(input) });
  }
  transport.noGap = false;
  pages.shopClient.get = fetchPage;
  write('scenarios', cases);
}

(async () => {
  robots();
  labels();
  decoded();
  await fetched();
  await publicHosts();
  redirects();
  interstitial();
  await scenarios();
})().catch((err) => { console.error(err); process.exit(1); });
