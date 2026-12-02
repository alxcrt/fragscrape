// Run offline after npm run build, with the saved EU pages and US offer export.
// DATABASE_PATH=:memory: NODE_ENV=test LOG_LEVEL=error node scripts/audit-list-prices.cjs <saved-directory> [dist-directory]
const fs = require('node:fs');
const path = require('node:path');
const saved = path.resolve(process.argv[2]);
const dist = path.resolve(process.argv[3] ?? 'dist');
const prices = require(path.join(dist, 'catalog/prices.js'));
const { photoBelongs } = require(path.join(dist, 'catalog/normalize.js'));
const { imagePathFromSrc } = require(path.join(dist, 'catalog/source.js'));
const { HtmlExtractor } = require(path.join(dist, 'scrapers/HtmlExtractor.js'));
const { load } = require('cheerio');
const extractor = new HtmlExtractor();
const us = JSON.parse(fs.readFileSync(path.join(saved, 'us/us-offers.json'), 'utf8'));
const byPath = new Map(us.map((entry) => [entry.path, entry]));
const lists = [];
const photos = {};
let sparse = 0;
for (const file of fs.readdirSync(path.join(saved, 'eu-pages')).filter((file) => file.endsWith('.html')).sort()) {
  const key = file.slice(0, -5).replace('~', '/');
  const html = fs.readFileSync(path.join(saved, 'eu-pages', file), 'utf8');
  const entry = byPath.get(key);
  const [house, name] = key.split('/').map((part) => part.replace(/[_-]/g, ' '));
  const sold = { house: entry?.brand ?? house, name: entry?.name ?? name, version: html.match(/<title>[^<]*\(([^)]+)\)\s*Preise/)?.[1] ?? null };
  const offers = prices.parseOffers(html, 'eu');
  const photo = extractor.extractMainImage(load(html), 'https://www.parfumo.com');
  const fits = photoBelongs(imagePathFromSrc(photo), { path: key, name: sold.name, brand: sold.house });
  photos[fits] = (photos[fits] ?? 0) + 1;
  if (offers.length && offers.filter((offer) => offer.link).length < 3) sparse++;
  lists.push({ key, market: 'eu', offers, own: prices.ownOffers(offers, sold) });
}
for (const entry of us) {
  const offers = entry.offers.map((offer) => ({ ...offer, ml: prices.sizeInMl(`${offer.ml} ml`) ?? offer.ml }));
  lists.push({ key: entry.path, market: 'us', offers, own: offers });
}
const median = (values) => {
  const sorted = [...values].sort((a, b) => a - b);
  const middle = sorted.length >> 1;
  return sorted.length % 2 ? sorted[middle] : (sorted[middle - 1] + sorted[middle]) / 2;
};
function groups(offers) {
  const sizes = new Map();
  for (const offer of offers) {
    if (!sizes.has(offer.ml)) sizes.set(offer.ml, new Map());
    const shops = sizes.get(offer.ml);
    if (!shops.has(offer.shop)) shops.set(offer.shop, new Set());
    shops.get(offer.shop).add(offer.price);
  }
  return sizes;
}
const select = {
  lowest: (asked) => Math.min(...asked),
  highest: (asked) => Math.max(...asked),
  nearest: (asked, shop, shops) => {
    const peers = [...shops].filter(([name, values]) => name !== shop && values.size === 1).flatMap(([, values]) => [...values]);
    const target = peers.length ? median(peers) : Math.min(...asked);
    return [...asked].sort((a, b) => Math.abs(a - target) - Math.abs(b - target) || a - b)[0];
  },
  exclude: (asked) => asked.size === 1 ? [...asked][0] : null,
};
function table(offers, choice) {
  return [...groups(offers)].sort((a, b) => a[0] - b[0]).flatMap(([ml, shops]) => {
    const asked = [...shops].map(([shop, values]) => select[choice](values, shop, shops)).filter((value) => value !== null);
    return asked.length ? [{ ml, price: median(asked), low: Math.min(...asked), high: Math.max(...asked), shops: asked.length }] : [];
  });
}
const inLine = (size, sizes) => !sizes.some((other) => other.shops > size.shops
  && ((other.ml < size.ml && size.price < other.low) || (other.ml > size.ml && size.price > other.high)));
let groupCount = 0, conflicts = 0, wide = 0;
for (const list of lists) for (const [ml, shops] of groups(list.own)) for (const [shop, asked] of shops) {
  groupCount++;
  if (asked.size < 2) continue;
  conflicts++;
  if (Math.max(...asked) / Math.min(...asked) > 1.2) wide++;
  console.log(`conflict ${list.market} ${list.key} ${ml}ml ${shop} [${[...asked].sort((a, b) => a - b)}] ${Object.entries(select).map(([name, pick]) => `${name}=${pick(asked, shop, shops)}`).join(' ')}`);
}
console.log(`lists=${lists.length}, nonempty=${lists.filter((list) => list.own.length).length}, offers=${lists.reduce((n, list) => n + list.offers.length, 0)}, own=${lists.reduce((n, list) => n + list.own.length, 0)}`);
console.log(`groups=${groupCount}, conflicts=${conflicts}, over20percent=${wide}, sparseEU=${sparse}, photos=${JSON.stringify(photos)}`);
for (const market of ['eu', 'us']) {
  const marketLists = lists.filter((list) => list.market === market);
  const quoted = marketLists.flatMap((list) => prices.answer(0, { offers: list.own }, {}, null, market).offers);
  console.log(`${market}: selectedShopSizeGroups=${quoted.length}`);
}
for (const choice of Object.keys(select)) {
  let changed = 0, lost = 0;
  const ratios = [];
  for (const list of lists) {
    const before = table(list.own, 'lowest');
    const all = table(list.own, choice);
    const kept = all.filter((size) => inLine(size, all));
    for (const size of before) {
      const after = all.find((other) => other.ml === size.ml);
      if (!after) { lost++; console.log(`${choice} loses ${list.market} ${list.key} ${size.ml}ml`); }
      else if (after.price !== size.price) changed++;
    }
    for (const size of kept) {
      const predicted = prices.estimate(kept.filter((other) => other !== size), size.ml);
      if (predicted) ratios.push({ key: `${list.market} ${list.key} ${size.ml}ml`, ratio: size.price / predicted.price });
    }
  }
  ratios.sort((a, b) => b.ratio - a.ratio);
  console.log(`${choice}: mediansChanged=${changed}, sizesLost=${lost}, topCurveRatios=${JSON.stringify(ratios.slice(0, 5))}`);
}
const errors = [], comparisons = [];
let keptSizes = 0, noPrice = 0;
for (const list of lists) {
  const sizes = prices.bySize(list.own);
  keptSizes += sizes.length;
  if (list.own.length && prices.usualSize(sizes) === null) noPrice++;
  for (const size of sizes) {
    const predicted = prices.estimate(sizes.filter((other) => other !== size), size.ml);
    if (predicted) errors.push(Math.abs(predicted.price / size.price - 1));
  }
  if (list.market !== 'eu') continue;
  const other = lists.find((other) => other.market === 'us' && other.key === list.key);
  if (!other) continue;
  const theirs = prices.bySize(other.own);
  for (const size of sizes.filter((size) => size.ml >= 15)) {
    const same = theirs.find((other) => other.ml === size.ml);
    if (same) comparisons.push({ key: list.key, ml: size.ml, ratio: same.price / 1.09 / size.price });
  }
}
errors.sort((a, b) => a - b);
const quantile = (fraction) => errors[Math.ceil(errors.length * fraction) - 1];
console.log(`runtime: sizes=${keptSizes}, nonemptyListsWithoutBottlePrice=${noPrice}, leaveOneOut=${errors.length}, p50=${quantile(0.5)}, p80=${quantile(0.8)}`);
console.log(`markets: perfumes=${new Set(comparisons.map((row) => row.key)).size}, bottleSizes=${comparisons.length}, min=${Math.min(...comparisons.map((row) => row.ratio))}, max=${Math.max(...comparisons.map((row) => row.ratio))}, USDperEUR=1.09`);
for (const list of lists.filter((list) => list.market === 'eu' && /~?(Delina|Layton)$/.test(list.key))) {
  const result = prices.answer(0, { offers: list.own }, { ml: 2 }, null, 'eu');
  console.log(`${list.key}: estimate2ml=${result.estimate?.price}, sizes=${result.sizes.map((size) => size.ml)}, visibleConflicts=${[...groups(result.offers).values()].flatMap((shops) => [...shops.values()]).filter((asked) => asked.size > 1).length}`);
}
