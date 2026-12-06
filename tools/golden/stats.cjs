'use strict';
// Golden data for src/catalog/stats.rs: what the TypeScript's stats.ts answers.
//
//   mise exec node@22 -- node tools/golden/stats.cjs
//
// Writes tests/golden/stats/:
//
//   totals.json         parseTotals over front pages composed here: the page's own markup, the
//                       link and the text around it in every form, numbers at every limit
//   years.json          parseYears over pages of years composed here; the answer as the text
//                       that is stored (so the order of the years is compared too)
//   index_counts.json   parseIndexCounts over answers composed here: every shape that is no
//                       answer, names and counts at every limit, names that sort by the rules
//                       of a language; the answer as the text that is stored
//   world.json          world() over stored counts composed here, at given moments
//   scenarios.json      what `refresh`, `world` and `summary` do with requests, time and the
//                       store: the same steps are played against the TypeScript here and
//                       against Rust in the test (tools/golden/index-stage.cjs tells the steps)
//
// Left out on purpose, because the Rust answers them differently (the report PORTING.md asks
// for lists them): counts beyond 2^53, which JavaScript holds as rounded numbers, and stored
// counts that are no whole numbers (no reader of a source ever stored one).
//
// Reaches nothing but the oracle's dist/ and node_modules/. No page is downloaded: every
// page and answer is composed here from what the Jest tests and the code show of them.

const stage = require('./index-stage.cjs');
const corpus = require('./text-corpus.cjs');

const { stats, mem, T0, DAY, FIRST, SEARCH_PAGE, keyFor, searchPage, serve, page, index, sql, set, search, together, start, spent, advance, op } = stage;
const HOUR = 3600;
const NOW = T0 / 1000;
const write = (name, cases) => corpus.write('stats', name, cases);
const text = (value) => (value === null ? null : JSON.stringify(value));

// ---------- pages, in the sources' own markup (tests/catalog/stats.test.ts) ----------

// The front page's own markup around its totals (29 November 2026)
const frontPage = (perfumes = '240,056', brands = '15,071') => `<html><head><title>Perfumes, Reviews and Fragrance News; 240000+ Fragrance Directory</title></head><body>
<div class="sidebar"><div class="text-xl lightgrey text-center mt-1 mb-3">
	${perfumes} <a href="https://www.parfumo.com/Perfumes" class="lightgrey">Perfumes</a> by<br><a href="https://www.parfumo.com/Brands" class="lightgrey">${brands} Brands</a>
</div>
<div class="text-lg"><a href="https://www.parfumo.com/Recently_added" class="black bold">Recently added</a></div>
<span class="release_year"> <a href="https://www.parfumo.com/Release_Years/2026">(2026)</a></span></div></body></html>`;

// The page of release years: one box per year, in the page's own markup
const yearBox = (year, perfumes, href = `https://www.parfumo.com/Release_Years/${year}`) => `<a href="${href}" class="year_toggle rounded">
	<span class="text-lg mt-0-5 block">${year}</span>
	<span class="block text-2xs leading-6 lightgrey upper">
		${perfumes} ${perfumes === 1 ? 'Perfume' : 'Perfumes'} <i class="fa fa-angle-right" aria-hidden="true"></i>
	</span>
</a>`;
const century = (count = 60) => Array.from({ length: count }, (_, i) => yearBox(1900 + i, 1)).join('\n');
/** A perfume for each of 60 years of the 20th century, and the given years on top */
const yearsPage = (counts) => `<html><title>Years of Release - Perfumes</title><nav class="years-boxes mt-1 mb-1">
${century()}
${Object.entries(counts).map(([year, perfumes]) => yearBox(Number(year), perfumes)).join('\n')}
</nav><div class="lightgrey upper pb-1">Popular from this era</div>
<span class="release_year"><a href="https://www.parfumo.com/Release_Years/1999">(1999)</a></span></html>`;

const sixty = () => Object.fromEntries(Array.from({ length: 60 }, (_, i) => [1900 + i, 2]));
/** The index's answer: all perfumes counted per year, wearer and country; then the most frequent notes and perfumers */
const indexAnswer = (perfumes, years, more = {}, top = {}) => JSON.stringify({
  results: [
    {
      hits: [], nbHits: perfumes, exhaustiveNbHits: true,
      facets: {
        godina: { 0: 26695, ...sixty(), ...years },
        spol: { unisex: 60, female: 30, male: 10 },
        'designer_meta.country': { France: 30, 'United States': 50, Italy: 20 },
        ...more,
      },
    },
    { hits: [], nbHits: perfumes, facets: { 'ingredients.EN': { Vanilla: Math.floor(perfumes / 4), Musk: perfumes / 2 }, nosevi: { 'Alberto Morillas': 562, 'Dominique Ropion': 465 }, ...top } },
  ],
});

// ---------- the front page ----------

function totals() {
  const cases = [];
  const add = (html) => cases.push({ input: html, output: stats.parseTotals(html) });
  const around = (inside) => `<html><body><div class="sidebar"><div>${inside}</div></div></body></html>`;
  const said = (perfumes, brands, href = 'https://www.parfumo.com/Brands') => around(`${perfumes} <a href="/Perfumes">Perfumes</a> by<br><a href="${href}">${brands} Brands</a>`);

  // The pages of the Jest tests
  add(frontPage());
  add(frontPage('1.240.056', '15.071'));
  add('<html><a href="https://www.parfumo.com/Brands">Brands</a> 240,056 Perfumes</html>');
  add(frontPage('56', '15,071'));
  add(frontPage('240,056', '12'));
  add(frontPage('15,071', '240,056'));
  add('');
  add('<html></html>');

  // Numbers at the limits of what a whole listing can be, and written in every way
  for (const perfumes of ['49999', '49,999', '50000', '50,000', '50.000', '4999999', '4,999,999', '5000000', '5,000,000', '240056', '240 056', '240 056', '0,240,056', '240,056.', '240.056,',
    '2,4,0,0,5,6', '240,056,', '1.2.3', '9'.repeat(15), '9'.repeat(16), '9'.repeat(25), '0', '00000240056', '２４０,056', '240,056٣', '٢٤٠٠٥٦']) {
    add(said(perfumes, '15,071'));
  }
  for (const brands of ['999', '1000', '1,000', '1.000', '240055', '240,055', '240056', '240,056', '240057', '15071', '15 071', '0', '15,071.', '9'.repeat(25), '1e3', '１５０７１']) {
    add(said('240,056', brands));
  }
  // The link to the houses, in every form
  for (const href of ['https://www.parfumo.com/Brands', '/Brands', 'Brands', '/Brands/', '/brands', '/BRANDS', '/Brands?x=1', '/Brands#top', 'https://www.parfumo.com/Popular_Brands', '/x/Brands', '//Brands',
    ' /Brands', '/Brands ', '/Brand', '/Brandss', '/Perfumes/Brands', '']) {
    add(said('240,056', '15,071', href));
  }
  add(around('240,056 Perfumes by <a HREF="/Brands">15,071 Brands</a>'));
  add(around("240,056 Perfumes by <a href='/Brands'>15,071 Brands</a>"));
  add(around('240,056 Perfumes by <a href=/Brands>15,071 Brands</a>'));
  add(around('240,056 Perfumes by <a class="x" href="/Brands" href="/Other">15,071 Brands</a>'));
  add(around('240,056 Perfumes by <A HREF="/Brands">15,071 Brands</A>'));
  add(around('240,056 Perfumes by <span href="/Brands">15,071 Brands</span>'));
  add(around('240,056 Perfumes by <a>15,071 Brands</a>'));
  add(around('240,056 Perfumes by 15,071 Brands'));

  // The text around the link: what stands between the words, and where the link is
  for (const between of [' ', '', '  ', '\n', '\t', '\r\n', ' ', '&nbsp;', ' ', '　', '﻿', '​', '᠎', '-', ' - ', '<br>', '<br/>', '<!-- x -->', '<span> </span>', '<b></b>']) {
    add(around(`240,056${between}Perfumes${between}by${between}<a href="/Brands">15,071${between}Brands</a>`));
  }
  for (const inside of [
    '240,056 perfumes by <a href="/Brands">15,071 brands</a>', '240,056 PERFUMES BY <a href="/Brands">15,071 BRANDS</a>', '240,056 Perfume by <a href="/Brands">15,071 Brands</a>',
    '240,056 Perfumes by <a href="/Brands">15,071 Brand</a>', '240,056 Perfumes from <a href="/Brands">15,071 Brands</a>', 'Over 240,056 Perfumes by <a href="/Brands">15,071 Brands</a> and more',
    'x240,056 Perfumes by <a href="/Brands">15,071 Brandsx</a>', '<a href="/Brands">15,071 Brands</a> with 240,056 Perfumes', 'Perfumes by <a href="/Brands">15,071 Brands</a>',
    '240,056 Perfumes by <a href="/Brands">Brands</a>', '240,056 Perfumes by <span><a href="/Brands">15,071 Brands</a></span>', '<p>240,056 Perfumes by</p><a href="/Brands">15,071 Brands</a>',
    '240,056 <script>var Perfumes = 1;</script>Perfumes by <a href="/Brands">15,071 Brands</a>', '240,056 <style>a { color: red }</style>Perfumes by <a href="/Brands">15,071 Brands</a>',
    '240,056 Perfumes <!-- 99 Perfumes by 9 Brands --> by <a href="/Brands">15,071 Brands</a>', '10 Perfumes by 5 Brands, 240,056 Perfumes by <a href="/Brands">15,071 Brands</a>',
    '240,056 Perfumes by <a href="/Brands">15,071 Brands</a>, 10 Perfumes by 5 Brands', '240,056 Perfumes by <a href="/Brands">15,071 <b>Brands</b></a>', '240,<b>056</b> Perfumes by <a href="/Brands">15,071 Brands</a>',
    '240,056 Perfumes by <a href="/Brands">15,071 Brands</a><a href="/Brands">again</a>', '240,056 Perfumes by <a href="/Brands"><img alt="15,071 Brands"></a> 15,071 Brands',
    '&#50;40,056 Perfumes by <a href="/Brands">15&#44;071 Brands</a>', '240,056 Perfumes by <a href="/Brands">15,071 Brands', '240,056 Perfumes by <a href="/Brands">15,071 Brands</a></div></div><div>',
    '<table><tr><td>240,056 Perfumes by <a href="/Brands">15,071 Brands</a></td></tr></table>', '<table>240,056 Perfumes by <a href="/Brands">15,071 Brands</a></table>',
    // (Not inside a <select>: the oracle's parser drops the link there, by the rules of its day; src/html_test.rs pins that difference)
    '<textarea>240,056 Perfumes by <a href="/Brands">15,071 Brands</a></textarea>',
    '<template>240,056 Perfumes by <a href="/Brands">15,071 Brands</a></template>', '<noscript>240,056 Perfumes by <a href="/Brands">15,071 Brands</a></noscript>',
  ]) add(around(inside));
  // The link with no element around it, and at the top of a page without a body
  add('240,056 Perfumes by <a href="/Brands">15,071 Brands</a>');
  add('<a href="/Brands">15,071 Brands</a>');
  add('<html><head><a href="/Brands">240,056 Perfumes by 15,071 Brands</a></head></html>');

  // Several links to the houses: the first whose surroundings give a whole listing
  const one = (perfumes, brands) => `<div>${perfumes} Perfumes by <a href="/Brands">${brands} Brands</a></div>`;
  add(`<nav><a href="/Brands">Brands</a></nav>${one('240,056', '15,071')}`);
  add(`${one('56', '15,071')}${one('240,056', '15,071')}`);
  add(`${one('240,056', '15,071')}${one('340,056', '25,071')}`);
  add(`${one('240,056', '12')}${one('15,071', '240,056')}${one('340,056', '25,071')}${one('1', '2')}`);
  add(`${one('56', '15,071')}${one('240,056', '12')}`);
  add(`<div>240,056 Perfumes by <a href="/Brands">15,071</a> <a href="/Brands">Brands</a></div>`);

  // Made up from a seed
  const r = corpus.rng(240056);
  const numbers = ['240,056', '1.240.056', '50000', '49999', '5000000', '4,999,999', '56', '15,071', '999', '1000', '12', '240,055', '9'.repeat(18), '0'];
  const gaps = [' ', '', '\n\t', ' ', '<br>', ' <i></i> ', '  '];
  for (let i = 0; i < 300; i++) {
    const parts = [];
    for (let n = 1 + r.below(3); n > 0; n--) {
      const [g1, g2, g3, g4] = [r.pick(gaps), r.pick(gaps), r.pick(gaps), r.pick(gaps)];
      const link = `<a href="${r.pick(['/Brands', 'https://www.parfumo.com/Brands', '/Brands/', '/brands', '/Perfumes'])}">${r.pick(numbers)}${g4}${r.pick(['Brands', 'Brands', 'Brand', 'brands'])}</a>`;
      parts.push(`<${r.pick(['div', 'p', 'span', 'li'])}>${r.pick(['', 'About ', 'x'])}${r.pick(numbers)}${g1}${r.pick(['Perfumes', 'Perfumes', 'Perfume', 'perfumes'])}${g2}by${g3}${r.chance(1, 6) ? `<b>${link}</b>` : link}</div>`);
    }
    add(`<html><body>${parts.join('\n')}</body></html>`);
  }
  return cases;
}

// ---------- the page of release years ----------

function years() {
  const cases = [];
  const add = (html) => cases.push({ input: html, output: text(stats.parseYears(html)) });
  // Enough years of the 20th century to make a page of years, in short
  const filler = (count) => Array.from({ length: count }, (_, i) => `<a href="/Release_Years/${1900 + i}">1 Perfume</a>`).join('');
  const boxes = (inside, count = 60) => `<html><nav>${filler(count)}\n${inside}</nav></html>`;
  const box = (href, words) => `<a href="${href}">${words}</a>`;

  // The pages of the Jest tests
  add(yearsPage({ 2025: 13239, 1668: 1 }));
  add(yearsPage({ 2025: 13239, 2026: 10011, 1668: 1 }));
  add(`<html>${yearBox(2025, 13239)}${yearBox(2024, 11187)}</html>`);
  add('<html>Years of Release</html>');
  add('');

  // How many years make a page of years
  for (const count of [0, 1, 48, 49, 50, 51, 60]) add(boxes('', count));
  add(boxes(yearBox(1900, 7), 49));
  add(boxes(yearBox(2025, 7), 49));
  add(boxes(`${yearBox(2025, 7)}${yearBox(2025, 9)}`, 49));
  add(boxes(`${yearBox(2025, 7)}${yearBox(2024, 9)}`, 48));

  // The address of a year: every form on one page, each with a year and a number of its own where it has a year
  const addresses = [
    'https://www.parfumo.com/Release_Years/2025', '/Release_Years/2025', 'Release_Years/2025', 'x/Release_Years/2025', '/Release_Years/2025/', '/Release_Years/202', '/Release_Years/20255',
    '/Release_Years/2025?x=1', '/Release_Years/2025#a', '/Perfumes?next=/Release_Years/2025', '/release_years/2025', '/Release_Years//2025', '/Release_Years/ 2025', '/Release_Years/2025 ',
    ' /Release_Years/2025', '/Release_Years/\uff12\uff10\uff12\uff15', '/Release_Years/\u0662\u0660\u0662\u0665', '/Release_Years/20\u00e925', '/Release_Years/\u00e9025', '/Release_Years/abcd',
    '/Release_Years/-025', '/Release_Years/+025', '/Release_Years/2.25', '/Release_Years/0000', '/Release_Years/0999', '/Release_Years/9999', '/Release_Years/1000', '/Release_Years/',
    '/Release_Years/2025\n', '/Release_Years/1999/Release_Years/2025', '/Release_Years/2025/Release_Years/', '/Release_Years/x/2025', '/Release_Years2025', '/Release_Years/02025',
  ];
  add(boxes(addresses.map((href, i) => box(href.replace('2025', String(3000 + i)), `<span>${3000 + i}</span> <span>${100 + i} Perfumes</span>`)).join('\n')));
  for (const href of addresses.slice(0, 6)) add(boxes(box(href, '<span>2025</span> <span>777 Perfumes</span>')));
  add(boxes('<a HREF="/Release_Years/2025">777 Perfumes</a>'));
  add(boxes("<a href='/Release_Years/2025'>777 Perfumes</a>"));
  add(boxes('<a href=/Release_Years/2025>777 Perfumes</a>'));
  add(boxes('<a>777 Perfumes</a><span href="/Release_Years/2025">777 Perfumes</span><area href="/Release_Years/2024" alt="5 Perfumes">'));
  add(boxes('<a href="/Release_Years/2025" href="/Release_Years/2024">777 Perfumes</a>'));

  // The words of a box: every form on one page, each under a year of its own
  const worded = [
    '777 Perfumes', '1 Perfume', '0 Perfumes', '777Perfumes', '777\nPerfumes', '777\u00a0Perfumes', '777&nbsp;Perfumes', '777 \u200b Perfumes', '777 perfumes', '777 PERFUMES', '777 Perfum',
    '777 Perfumery', '777 PerfumesX', '777 Perfumes2', '777 Perfumes_', '777 Perfumes-', '777 Perfumes.', '777 Perfumes\u00e9', '777 Perfume\u00e9', '777 Perfumess', '13,239 Perfumes', '13.239 Perfumes',
    '13 239 Perfumes', '1,5 Perfumes', '13239. Perfumes', '2025 13239 Perfumes', '2025\n\t13239 Perfumes', '202513239 Perfumes', '13239 Perfumes 5 Perfumes', '5 Perfume 13239 Perfumes',
    'Perfumes 777', 'Perfumes', '777', '', 'x777 Perfumes', '-777 Perfumes', '7<b>77</b> Perfumes', '777 <b>Perfumes</b>', '777 Per<i>fumes</i>', '777<!-- x --> Perfumes', '\uff17\uff17\uff17 Perfumes',
    '777\u0663 Perfumes', '9007199254740991 Perfumes', '0000777 Perfumes', '7,7,7,,..7 Perfumes', '<script>5 Perfumes</script>777 Perfumes', '<img alt="5 Perfumes">777 Perfumes',
  ];
  add(boxes(worded.map((words, i) => box(`/Release_Years/${4000 + i}`, words)).join('\n')));
  for (const words of worded.slice(0, 4)) add(boxes(box('/Release_Years/2025', words)));

  // Years in the order an object keeps them in: whole numbers first, by size; the others as they came
  add(boxes(['2025', '1668', '0999', '2024', '0000', '9999', '1000', '0001', '2026'].map((year, i) => box(`/Release_Years/${year}`, `${i + 1} Perfumes`)).join('')));
  add(boxes(['0999', '0001', '0500'].map((year, i) => box(`/Release_Years/${year}`, `${i + 1} Perfumes`)).join(''), 47));
  add(boxes(['2025', '2025', '0999', '2024', '0999'].map((year, i) => box(`/Release_Years/${year}`, `${i + 1} Perfumes`)).join('')));
  add(`<html>${Array.from({ length: 80 }, (_, i) => yearBox(2026 - i, i + 1)).join('')}</html>`);
  add(`<html>${Array.from({ length: 80 }, (_, i) => `<div>${yearBox(1947 + ((i * 37) % 80), i + 1)}</div>`).join('')}</html>`);
  // The year links of perfume cards, and boxes outside the list of years
  add(`${boxes('')}<span class="release_year"><a href="/Release_Years/1999">(1999)</a></span>${yearBox(2025, 4)}`);

  // Made up from a seed
  const r = corpus.rng(1900);
  for (let i = 0; i < 100; i++) {
    const inside = [];
    for (let n = 30 + r.below(50); n > 0; n--) {
      const year = r.pick(['', '0', '1', '2', '20', '9']) + String(r.below(2100)).padStart(r.below(5), '0');
      const href = `${r.pick(['https://www.parfumo.com', '', '', 'x'])}/Release_Years/${year}${r.pick(['', '', '', '', '/', '?p=2'])}`;
      const words = `${r.pick(['', '', `${year} `, 'About '])}${r.pick([String(r.below(20000)), '13,239', '1.239', '0', '1'])}${r.pick([' ', ' ', '', '\n'])}${r.pick(['Perfumes', 'Perfumes', 'Perfume', 'perfumes', 'Perfumery'])}`;
      inside.push(box(href, r.chance(1, 5) ? `<span>${words}</span>` : words));
    }
    add(`<html><nav>${inside.join('\n')}</nav></html>`);
  }
  return cases;
}

// ---------- the index's answer ----------

function indexCounts() {
  const cases = [];
  const add = (body) => cases.push({ input: body, output: text(stats.parseIndexCounts(body)) });
  const all = (changed = {}, facets = {}) => ({ hits: [], nbHits: 146318, facets: { godina: sixty(), spol: { unisex: 60, female: 30, male: 10 }, 'designer_meta.country': { France: 30 }, ...facets }, ...changed });
  const top = (facets = {}) => ({ hits: [], nbHits: 146318, facets: { 'ingredients.EN': { Musk: 9, Vanilla: 4 }, nosevi: { 'Alberto Morillas': 562 }, ...facets } });
  const answer = (...results) => JSON.stringify({ results });
  const countries = (values) => add(answer(all({}, { 'designer_meta.country': values }), top()));

  // The answers of the Jest tests
  add(indexAnswer(146318, { 2025: 13409 }));
  add(indexAnswer(146318, { 2025: 13409, 2026: 9000, 2027: 12, 1533: 1, 1070: 1 }));
  add(indexAnswer(146318, {}, { 'designer_meta.country': { France: 30, ' ': 9, ['x'.repeat(81)]: 8, Italy: '7', Spain: 2.5, Chile: 0 } }));
  add('<html>error</html>');
  add('{"message":"indexName is not valid"}');
  add(JSON.stringify({ results: [{ hits: [{ naslov: 'Loren' }], nbHits: 3 }] }));
  add(indexAnswer(900, { 2025: 13409 }));
  add(JSON.stringify({ results: [{ nbHits: 146318, facets: { godina: { 2025: 5 } } }, {}] }));
  add('{"results":[{"hits":[],"nbHits":0},{"hits":[]}]}');

  // What is no answer
  for (const body of ['', 'null', '[]', '{}', '5', '"x"', '{"results":null}', '{"results":{}}', '{"results":"xy"}', '{"results":7}', '{"results":[]}', '﻿{"results":[]}', '{"results":[', "{'results':[]}"]) add(body);
  add(answer(all()));
  add(JSON.stringify({ results: { 0: all(), 1: top(), length: 2 } }));
  for (const first of [null, 5, 'x', true, [], [all()], {}]) add(answer(first, top()));
  // ...and what is one all the same: whatever comes second, and whatever comes after
  for (const second of [null, 5, 'x', true, [], {}, { facets: null }, { facets: [] }, { facets: 'x' }, { facets: { 'ingredients.EN': null, nosevi: 5 } }, { facets: { 'ingredients.EN': 'Musk', nosevi: [3, 0, 2] } }]) add(answer(all(), second));
  add(answer(all(), top(), top({ nosevi: { Other: 1 } }), null));
  add(JSON.stringify({ results: [all(), top()], other: 1 }));
  add(JSON.stringify({ results: [all()], results2: 1 }).replace('"results2":1', `"results":[${JSON.stringify(all({ nbHits: 200000 }))},${JSON.stringify(top())}]`));

  // The number of perfumes: a whole listing's, and a whole number
  for (const nbHits of [49999, 50000, 50001, 4999999, 5000000, 5e6 + 1, 146318.5, -146318, 0, '146318', null, true, [146318], { n: 1 }, 1e21, 2 ** 53]) add(answer(all({ nbHits }), top()));
  add(answer(all({ nbHits: undefined }), top()));
  for (const written of ['146318.0', '1.46318e5', '146318E0', '1463180e-1', '146318.50', '0.146318e6', '-0', '5e4', '4.9999e4']) add(answer(all(), top()).replace('"nbHits":146318', `"nbHits":${written}`));

  // The years: four digits, and enough of them
  for (const count of [0, 49, 50, 51]) add(answer(all({}, { godina: Object.fromEntries(Array.from({ length: count }, (_, i) => [1900 + i, i + 1])) }), top()));
  for (const godina of [null, 5, 'x', [], Array.from({ length: 60 }, () => 5), true]) add(answer(all({}, { godina }), top()));
  add(answer(all({ facets: null }), top()));
  add(answer(all({ facets: undefined }), top()));
  add(answer(all({ facets: [] }), top()));
  add(answer(all({ facets: 'godina' }), top()));
  add(answer({ hits: [], nbHits: 146318, facets: { designer_meta: { country: { France: 3 } }, godina: sixty() } }, top()));
  const odd = { 0: 26695, 2025: 13409, ' 2024 ': 7, '\t2023': 8, '02022': 9, 202: 10, 20255: 11, '2021\n': 12, '٢٠٢٠': 13, '２０１９': 14, '2018.0': 15, '0999': 16, '0000': 17, 9999: 18,
    1000: 19, '+2017': 20, '2e03': 21, '': 22, ' ': 23, 'x': 24, '2016 ': 26, ' 2016': 25, 2015: 0, 2014: -3, 2013: 2.5, 2012: '9', 2011: null, 2010: 2 ** 53, 2009: 1e3, '0998': 16 };
  add(answer(all({}, { godina: { ...sixty(), ...odd } }), top()));
  add(answer(all({}, { godina: { ...odd, ...sixty() } }), top()));
  add(answer(all({}, { godina: Object.fromEntries(Array.from({ length: 70 }, (_, i) => [String(1950 + ((i * 29) % 70)), 1 + ((i * 7) % 5)])) }), top()));
  add(answer(all({}, { godina: Object.fromEntries(Array.from({ length: 70 }, (_, i) => [`0${String(100 + ((i * 29) % 70))}`, 1 + ((i * 7) % 5)])) }), top()));
  add(answer(all({}, { godina: Object.fromEntries(Array.from({ length: 70 }, (_, i) => [i % 2 ? `0${String(100 + i)}` : String(1950 + i), 1 + ((i * 7) % 5)])) }), top()));
  // A year written twice (with and without space around it): the one that comes later in the order of counts stays
  add(answer(all({}, { godina: { ...sixty(), 2025: 5, ' 2025': 9, '2025 ': 7, 2024: 3, ' 2024': 3 } }), top()));
  add(answer(all({}, { godina: { ...sixty(), ' 2025': 9, 2025: 5, ' 2024': 3, 2024: 3 } }), top()));

  // Wearers
  for (const spol of [{}, null, 5, [], [7, 8, 9], { female: 1 }, { male: 2, unisex: 3 }, { Female: 4, MALE: 5, unisex: 6 }, { ' female ': 7, male: 0, unisex: '3' }, { female: 5, ' female': 9, 'female ': 2 },
    { female: 9, ' female': 5 }, { female: 5, ' female': 5, male: 2.5 }, { women: 3, men: 4, 'for women and men': 5 }, { unisex: 2 ** 53, male: 1e3, female: 1 }]) add(answer(all({}, { spol }), top()));

  // Names and counts
  countries({ France: 30, ' ': 9, '': 8, ' ': 7, '﻿': 6, '​': 5, ' Italy ': 4, '\tSpain\n': 3, ' Chile　': 2 });
  for (const length of [1, 79, 80, 81, 200]) countries({ ['x'.repeat(length)]: 5, [` ${'y'.repeat(length)} `]: 4, ['\u{1f600}'.repeat(Math.ceil(length / 2))]: 3, [`\u{10437}${'z'.repeat(length - 1)}`]: 2, ['é'.repeat(length)]: 1 });
  countries({ a: 1, b: 2.5, c: '3', d: 0, e: -1, f: null, g: true, h: [4], i: { n: 5 }, j: 1e3, k: 2 ** 53, l: 1.0, m: 7e0, n: 5e-1, o: 2 ** 31, p: 2 ** 32 + 1 });
  countries([5, 0, 3, '2', null, 7, 2.5]);
  countries('France');
  countries(null);
  countries(7);
  countries({});
  // The same number of perfumes: by name, as the language sorts names
  const names = ['France', 'france', 'FRANCE', 'Fränce', 'Francf', 'Franc', 'France ', 'Françe', 'Égypte', 'Egypt', 'egypt', 'Egÿpt', 'Zambia', 'zambia', 'Åland', 'Aland', 'Aaland', 'Østerreich', 'Osterreich',
    'United States', 'United-States', 'United_States', 'UnitedStates', 'United  States', "Cote d'Ivoire", 'Côte d’Ivoire', 'Cote dIvoire', '10', '9', '2', '02', '1e3', '-1', '1.5', '100', 'a1', 'a10', 'a2', 'A1',
    '中国', '日本', '한국', 'Россия', 'Ελλάδα', 'مصر', 'ישראל', '\u{1f600}', '\u{1f1eb}\u{1f1f7}', 'ß', 'ss', 'SS', 'ẞ',
    'ı', 'i', 'I', 'İ', 'æ', 'ae', 'œ', 'oe', 'ﬁ', 'fi', '.', ',', '-', '_', '&', '(x)', '[x]', '"x"', "'x'", 'x', 'X', '×', '+', '#1', '@', '~', '$', '€', '%', '1º', '²', '2²', '½'];
  countries(Object.fromEntries(names.map((name) => [name, 5])));
  countries(Object.fromEntries([...names].reverse().map((name) => [name, 5])));
  countries(Object.fromEntries(names.map((name, i) => [name, 1 + (i % 3)])));
  // Names the language takes for the same, and names that are the same once the space around them is gone: as they came
  countries({ 'á': 5, 'á': 5 });
  countries({ 'á': 5, 'á': 5 });
  countries({ ' a': 5, a: 5, 'a ': 5, b: 5 });
  countries({ 'a​': 5, a: 5, 'a­': 5 });
  countries({ a: 5, 'a­': 5, 'a​': 5 });
  countries({ x: 3, 10: 3, 9: 3, ' 9': 3, 2: 3, '02': 3, ' 2': 3 });

  // The most frequent notes and perfumers: a hundred of each
  const many = (count, of = (i) => 1000 - i) => Object.fromEntries(Array.from({ length: count }, (_, i) => [`Note ${String(i).padStart(3, '0')}`, of(i)]));
  for (const count of [99, 100, 101, 150]) add(answer(all(), top({ 'ingredients.EN': many(count), nosevi: many(count, (i) => 1 + (i % 7)) })));
  add(answer(all(), top({ 'ingredients.EN': many(120, () => 5), nosevi: many(120, (i) => (i % 2 ? 5 : 0)) })));
  add(answer(all(), top({ 'ingredients.EN': [3, 1, 2], nosevi: 'x' })));
  add(answer(all({}, { 'ingredients.EN': { Elsewhere: 5 }, nosevi: { Elsewhere: 5 } }), { hits: [] }));

  // Made up from a seed: each count one of its kinds
  const r = corpus.rng(146318);
  const count = () => r.pick([1, 2, 3, 5, 5, 5, 8, 13, 100, 1000, 0, -1, 2.5, '4', null, 2 ** 40]);
  const named = () => r.pick([...names, ' x ', '', 'y'.repeat(80), 'y'.repeat(81), 'Musk', 'Vanilla', 'Italy', ' Italy']);
  for (let i = 0; i < 300; i++) {
    const godina = {};
    for (let n = r.below(90); n > 0; n--) godina[r.pick(['', '', '', '0', ' '] ) + String(1900 + r.below(140))] = count();
    const some = () => Object.fromEntries(Array.from({ length: r.below(12) }, () => [named(), count()]));
    add(answer({ hits: [], nbHits: r.pick([146318, 146318, 146318, 50000, 49999, 146318.5]), facets: { godina, spol: r.pick([{ unisex: 60, female: 30, male: 10 }, some(), { female: count(), male: count() }]), 'designer_meta.country': some() } },
      r.chance(1, 10) ? null : { facets: { 'ingredients.EN': some(), nosevi: some() } }));
  }
  return cases;
}

// ---------- the picture of both sources ----------

const at = (y, m, d, h = 0, min = 0, s = 0, ms = 0) => Date.UTC(y, m - 1, d, h, min, s, ms);
const first = (perfumes, brands, yearCounts, fetched = NOW) => ({ source: 'first', data: JSON.stringify({ perfumes, brands, years: yearCounts }), fetched_at: fetched, tried_at: 0 });
const second = (counts, fetched = NOW) => ({ source: 'second', data: JSON.stringify(counts), fetched_at: fetched, tried_at: 0 });
const secondCounts = (changed = {}) => ({
  perfumes: 146318, years: { 1533: 1, 1900: 2, 2024: 11000, 2025: 13409, 2026: 9000, 2027: 12 }, gender: { female: 30, male: 10, unisex: 60 },
  notes: [['Musk', 73159], ['Vanilla', 36579]], perfumers: [['Alberto Morillas', 562], ['Dominique Ropion', 465]], countries: [['United States', 50], ['France', 30], ['Italy', 20]], ...changed,
});
const firstYears = { 1668: 1, 1900: 1, 2024: 11187, 2025: 13239, 2026: 10011 };

function worlds() {
  const cases = [];
  const set = mem.prepare('INSERT INTO source_counts (source, data, fetched_at, tried_at) VALUES (@source, @data, @fetched_at, @tried_at)');
  const add = (now, ...stored) => {
    stage.reset();
    for (const row of stored) set.run(row);
    stage.clock.base = now;
    cases.push({ input: { now, rows: stored }, output: text(stats.world()) });
  };
  const one = first(240056, 15071, firstYears);
  const two = second(secondCounts());

  // Nothing read yet; one source alone; both
  add(T0);
  add(T0, one);
  add(T0, two);
  add(T0, one, two);
  add(T0, { source: 'first', data: null, fetched_at: null, tried_at: NOW }, two);
  add(T0, one, { source: 'second', data: null, fetched_at: null, tried_at: NOW });
  add(T0, { source: 'first', data: null, fetched_at: null, tried_at: NOW });

  // The larger listing gives the number of perfumes and its day
  const oct = at(2026, 10, 3) / 1000;
  const nov = at(2026, 11, 7, 23, 59, 59) / 1000;
  add(T0, first(240056, 15071, firstYears, oct), second(secondCounts(), nov));
  add(T0, first(240056, 15071, firstYears, oct), second(secondCounts({ perfumes: 300000 }), nov));
  add(T0, first(240056, 15071, firstYears, oct), second(secondCounts({ perfumes: 240056 }), nov));
  add(T0, first(240056, 15071, firstYears, oct), second(secondCounts({ perfumes: 240057 }), nov));
  add(T0, first(240056, 15071, firstYears, at(2026, 1, 1) / 1000 - 1));
  add(T0, first(240056, 15071, firstYears, 0));
  add(T0, first(240056, 15071, firstYears, at(2024, 2, 29, 12) / 1000));

  // The year turns: later years hold announcements, and the last complete year gives the pace
  for (const now of [at(2026, 12, 31, 23, 59, 59, 999), at(2027, 1, 1), at(2027, 6, 1), at(2028, 1, 1), at(2029, 1, 1), at(2025, 1, 1), at(2024, 12, 31, 23, 59, 59), at(1999, 5, 5), at(2100, 1, 1), at(2101, 3, 1)]) {
    add(now, one, two);
    add(now, first(240056, 15071, { 1999: 5, 2000: 366, 2023: 3650, 2024: 3660, 2027: 7300, 2028: 73, 2099: 365, 2100: 3650 }));
  }
  // Years outside what is listed, and years no reader stores but a number reads
  add(T0, first(240056, 15071, { 1499: 9, 1500: 8, 1501: 7, 20: 6, 1070: 5, 2026: 4, 2027: 3, 9999: 2, 0: 1 }));
  add(T0, first(240056, 15071, { '0999': 9, '0000': 8, 1999: 7 }), second(secondCounts({ years: { '01999': 99, 2000: 1 } })));
  add(T0, first(240056, 15071, { 2025: 0, 2024: 5 }), second(secondCounts({ years: { 2025: 0 } })));
  add(T0, first(240056, 15071, { 2025: 0 }));
  add(T0, first(240056, 15071, {}), second(secondCounts({ years: {} })));
  add(T0, first(240056, 15071, { 2025: 7 }), second(secondCounts({ years: { 2025: 7, 2024: 1 } })));
  add(T0, first(240056, 15071, { 2025: 365 }));
  add(T0, first(240056, 15071, { 2025: 36500 }));
  add(T0, first(240056, 15071, { 2025: 18 }));
  add(T0, first(240056, 15071, { 2025: 1 }));
  add(at(2025, 3, 3), first(240056, 15071, { 2024: 18 }));
  add(at(2025, 3, 3), first(240056, 15071, { 2024: 13409 }), second(secondCounts()));

  // Shares: of wearers among those with one, of a note among all perfumes, of a country among those with one
  for (const gender of [{ female: 0, male: 0, unisex: 0 }, { female: 1, male: 1, unisex: 1 }, { female: 1, male: 0, unisex: 0 }, { female: 1, male: 2, unisex: 4 }, { female: 33333, male: 33333, unisex: 33334 },
    { female: 1, male: 19999, unisex: 0 }, { female: 3, male: 19997, unisex: 20000 }, { female: 60457, male: 26301, unisex: 59560 }]) add(T0, second(secondCounts({ gender })));
  for (const perfumes of [146318, 50000, 60001, 4999999]) {
    add(T0, second(secondCounts({ perfumes, notes: [['Musk', perfumes], ['Amber', Math.floor(perfumes / 3)], ['Rose', 1], ['Oud', 2], ['Iris', 3], ['Fig', 7], ['Tea', perfumes - 1], ['Hay', 25]] })));
  }
  for (const countries of [[], [['France', 1]], [['France', 1], ['Italy', 1], ['Spain', 1]], [['France', 2], ['Italy', 1]], [['United States', 31001], ['France', 20999], ['Italy', 3], ['Oman', 1]],
    [['France', 1], ['Italy', 19999]], [['France', 3], ['Italy', 39997]]]) add(T0, second(secondCounts({ countries })));
  add(T0, second(secondCounts({ notes: [], perfumers: [], countries: [] })));
  add(T0, second(secondCounts({ notes: Array.from({ length: 100 }, (_, i) => [`Note ${i}`, 100000 - i * 997]), perfumers: Array.from({ length: 100 }, (_, i) => [`Nose é "${i}"`, 1000 - i]) })));
  // A listing that says it has no perfumes (no reader stores one): its notes have no share
  add(T0, second(secondCounts({ perfumes: 0 })));
  return cases;
}

// ---------- requests, time and the store ----------

const FRONT = `${FIRST}/`;
const YEARS = `${FIRST}/Release_Years`;
const PAGES = {
  search: searchPage(keyFor(NOW + 20 * DAY)),
  front: frontPage(),
  front2: frontPage('240,100', '15,080'),
  front3: frontPage('240,300'),
  other: '<html>Something else</html>',
  years: yearsPage({ 2025: 13239, 2026: 10011, 1668: 1 }),
  noYears: '<html>Years of Release</html>',
  counts: indexAnswer(146318, { 2025: 13409, 2026: 9000, 2027: 12, 1533: 1, 1070: 1 }),
  fewCounts: indexAnswer(146318, { 2025: 5 }),
  counts2: indexAnswer(150000, { 2025: 13500, 2026: 9900 }, { spol: { unisex: 1, female: 1, male: 1 }, 'designer_meta.country': { Oman: 7 } }, { nosevi: { 'Jean-Claude Ellena': 9 } }),
  years2: yearsPage({ 2025: 13240, 2026: 11000, 2027: 3 }),
};
// Every answer takes its time, each source's a different one: a look asks both sources at
// once, and which of them is heard first, and so who asks its next question first, is then
// a matter of time, as it is with the real sources. (With answers that arrive at the same
// instant it is a matter of the order in which the runtime gets to what waits: microtasks
// there, tasks in Rust. Neither promises one.) No two answers of a scenario fall together.
const TAKES = { key: 25, front: 30, years: 20, counts: 40 };
const key = page(SEARCH_PAGE, 'search', { delayMs: TAKES.key });
const front = (name = 'front', more = {}) => page(FRONT, name, { delayMs: TAKES.front, ...more });
const yearsOf = (name = 'years', more = {}) => page(YEARS, name, { delayMs: TAKES.years, ...more });
const counted = (more = {}) => index({ page: 'counts', delayMs: TAKES.counts, ...more });
const works = serve(key, front(), yearsOf(), counted());
const refresh = op('refresh');
const world = op('world');
const summary = op('summary');
const dump = op('dump');

const made = [];
/** A scenario with the pages its steps serve. */
function scenario(name, steps) {
  steps = steps.flat();
  const served = new Set(steps.flatMap((step) => (step.routes ?? []).map((route) => route.page)));
  made.push({ name, pages: Object.fromEntries(Object.entries(PAGES).filter(([page]) => served.has(page))), steps });
}

// The Jest tests of tests/catalog/stats.test.ts, step for step

scenario('asks each source once: two pages of the first, one question to the index', [
  world, works, refresh, world, dump,
]);

scenario('does not ask again for a day, then asks again', [
  works, refresh, advance(23 * HOUR), refresh, dump,
  advance(HOUR - 1), refresh, advance(1), serve(key, front('front2'), yearsOf(), counted()), refresh, world, dump,
]);

scenario('keeps the last counts of a source that cannot be read, and tries it again only after six hours', [
  works, refresh, advance(25 * HOUR),
  serve(key, front('other'), yearsOf(), counted({ status: 500, body: 'error' })), refresh, world, dump,
  advance(5 * HOUR), refresh, advance(HOUR - 1), refresh, dump,
  advance(1), serve(key, front('front3'), yearsOf(), counted()), refresh, world, dump,
]);

scenario('takes an index answer without counts as a failed reading: no second question right away', [
  serve(key, front(), yearsOf(), index({ body: '{"results":[{"hits":[],"nbHits":0},{"hits":[]}]}', delayMs: TAKES.counts })), refresh, world, dump, refresh, dump,
]);

scenario('keeps the last release years when only their page cannot be read', [
  works, refresh, advance(25 * HOUR),
  serve(key, front('front2'), yearsOf('noYears'), counted({ page: 'fewCounts' })), refresh, world, dump,
]);

scenario('looks again at the next chance when a source could not be asked at all', [
  works, spent('first', 80), refresh, world, dump, op('forget'), refresh, world, dump,
]);

scenario('the picture of both sources: the larger number, dated by the reading it came from; one source alone', [
  works, refresh, world,
  sql("UPDATE source_counts SET fetched_at = ? WHERE source = 'first'", at(2026, 10, 3) / 1000), world,
  // The other listing has grown past it: its number, and its day
  sql("UPDATE source_counts SET data = json_set(data, '$.perfumes', 300000), fetched_at = ? WHERE source = 'second'", at(2026, 11, 7) / 1000), world,
  sql("DELETE FROM source_counts WHERE source = 'second'"), world, sql("DELETE FROM source_counts WHERE source = 'first'"), world,
]);

const base = { mediaKey: null, image: null, variant: null, year: null, gender: null, rating: null, votes: null };
scenario('summary counts what the catalog itself holds', [
  op('item', { item: { ...base, path: 'Creed/aventus', name: 'Aventus', brand: 'Creed' } }), op('item', { item: { ...base, path: 'Creed/viking', name: 'Viking', brand: 'Creed' } }),
  op('item', { item: { ...base, path: 'Dior/sauvage', name: 'Sauvage', brand: 'Dior' } }), sql('INSERT INTO image_meta (id) VALUES (1)'),
  summary, works, refresh, summary, op('item', { item: { ...base, path: 'Dior/fahrenheit', name: 'Fahrenheit', brand: 'Dior' } }), sql('INSERT INTO image_meta (id) VALUES (3)'), summary,
]);

// What the Jest tests leave open

scenario('the year turns: its perfumes become the pace, and what was announced for it is listed', [
  works, refresh, world, advance(at(2027, 1, 1) / 1000 - 1 - NOW), world, advance(1), world, dump,
]);

scenario('only a first reading that failed: nothing to show, and the next try after six hours', [
  serve(key, front('other'), yearsOf(), counted({ status: 500, body: '' })), refresh, world, summary, dump,
  works, refresh, advance(6 * HOUR), refresh, world, dump,
]);

scenario('the front page is not there, fails, or leads elsewhere', [
  serve(key, front('front', { status: 404 }), yearsOf(), counted()), refresh, dump,
  advance(6 * HOUR), serve(key, front('front', { status: 500 }), yearsOf(), counted()), refresh,
  advance(6 * HOUR), serve(key, front('front', { fail: 'request failed: curl: (6) Could not resolve host' }), yearsOf(), counted()), refresh,
  advance(6 * HOUR), serve(key, front('front', { status: 301, redirect: 'https://example.com/' }), yearsOf(), counted()), refresh,
  advance(6 * HOUR), serve(key, front('front', { status: 302, redirect: '/en' }), page(`${FIRST}/en`, 'front2'), yearsOf(), counted()), refresh, world, dump,
]);

scenario('the page of years is not there, or fails', [
  serve(key, front(), yearsOf('years', { status: 404 }), counted()), refresh, world, dump,
  advance(24 * HOUR), serve(key, front('front2'), yearsOf('years', { status: 500 }), counted()), refresh, world, dump,
  advance(6 * HOUR), serve(key, front('front2'), yearsOf('years', { fail: 'request failed: curl: (28) Operation timed out' }), counted()), refresh,
  advance(6 * HOUR), serve(key, front('front2'), yearsOf(), counted()), refresh, world, dump,
  // Its years stay when the page cannot be read later
  advance(24 * HOUR), serve(key, front('front3'), yearsOf('other'), counted()), refresh, world, dump,
]);

scenario('the page of years could not be asked for: the reading is looked at again at the next chance', [
  // The front page takes the last of the first source's share
  works, spent('first', 79), refresh, world, dump, op('forget'), refresh, world, dump,
]);

scenario('the index fails, refuses the key, or says "too many requests"', [
  serve(key, front(), yearsOf(), counted({ status: 500, body: 'error' })), refresh, dump,
  advance(6 * HOUR), serve(key, front(), yearsOf(), counted({ status: 403, body: '{"message":"Invalid Application-ID or API key"}' })), refresh,
  advance(6 * HOUR), serve(key, front(), yearsOf(), counted({ fail: 'request failed: curl: (28) Operation timed out' })), refresh, dump,
  advance(6 * HOUR), serve(key, front(), yearsOf(), counted({ status: 429, body: '' })), refresh, dump,
  // "Too many requests" rests the index: it is not asked, and that is no failed reading
  works, refresh, advance(30 * 60), refresh, world, dump,
]);

scenario('the name search is switched off: only the first source is read', [
  works, op('switch', { off: ['NAME_SEARCH'] }), refresh, world, dump,
  op('switch', { off: ['SECOND_SOURCE'] }), refresh, op('switch', { off: [] }), refresh, world, dump,
]);

scenario('the index cannot be asked: it rests, is at its limit, or has no key', [
  serve(page(SEARCH_PAGE, 'other'), front(), yearsOf(), counted()), refresh, dump,
  works, refresh, advance(HOUR), set('off_until', NOW + HOUR + 60), refresh, advance(60), spent('search', 8), refresh, dump,
  op('forget'), refresh, world, dump,
]);

scenario('the key is read for the counts on the share kept for waiting requests', [
  works, spent('second', 4), refresh, world, dump,
]);

scenario('the first source rests', [
  works, sql("INSERT OR REPLACE INTO upstream_state (key, value) VALUES ('first:paused_until', ?)", String((NOW + 600) * 1000)), refresh, world, dump,
  advance(600), refresh, world, dump,
]);

scenario('the first source refuses the front page, or the page of years', [
  serve(key, front('front', { status: 403 }), yearsOf(), counted()), refresh, dump,
  advance(6 * HOUR), sql("UPDATE upstream_state SET value = '0' WHERE key = 'first:paused_until'"), serve(key, front(), yearsOf('years', { status: 429 }), counted()), refresh, world, dump,
]);

scenario('two looks at the same moment each read what is due', [
  works, together(refresh, refresh), world, dump,
]);

scenario('a look nobody waits for reads and stores all the same', [
  serve(page(SEARCH_PAGE, 'search', { delayMs: 20 }), front('front', { delayMs: 30 }), yearsOf('years', { delayMs: 35 }), counted({ delayMs: 25 })),
  start('look', refresh), op('settle'), world, dump, op('wait', { ms: 50 }), world, dump, op('wait', { ms: 40 }), world, dump,
  // A second look while the first is under way reads again: nothing is stored yet
  advance(24 * HOUR), start('one', refresh), op('wait', { ms: 10 }), start('two', refresh), op('wait', { ms: 100 }), dump,
]);

scenario('a search and a look at the counts begun together read the key once', [
  serve(page(SEARCH_PAGE, 'search', { delayMs: 20 }), front(), yearsOf(), index({ query: '', page: 'counts', delayMs: TAKES.counts }), index({ hits: [{ naslov: 'Loren', dizajner: 'Al Ambra' }], delayMs: 15 })),
  together(search('loren'), refresh, search('lorena', 'background')), world, dump,
]);

scenario('the counts change from one day to the next', [
  works, refresh, world, advance(24 * HOUR),
  serve(key, front('front2'), yearsOf('years2'), counted({ page: 'counts2' })), refresh, world, dump,
]);

scenario('counts the TypeScript stored are read back', [
  sql('INSERT INTO source_counts (source, data, fetched_at, tried_at) VALUES (?, ?, ?, 0)', 'first', JSON.stringify({ perfumes: 240056, brands: 15071, years: firstYears }), NOW - 3 * HOUR),
  sql('INSERT INTO source_counts (source, data, fetched_at, tried_at) VALUES (?, ?, ?, ?)', 'second', JSON.stringify(secondCounts()), NOW - 30 * HOUR, NOW - 7 * HOUR),
  world, summary,
  // The second source's are due, the first's are not; without its page of years the first keeps the stored ones
  serve(key, front('front2'), yearsOf('noYears'), counted()), refresh, dump, advance(21 * HOUR), refresh, world, dump,
]);

async function main() {
  write('totals', totals());
  write('years', years());
  write('index_counts', indexCounts());
  write('world', worlds());
  write('scenarios', await stage.play(made));
}

main().catch((err) => {
  console.error(err);
  process.exit(1);
});
