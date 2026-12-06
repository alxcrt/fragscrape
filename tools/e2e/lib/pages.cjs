/**
 * The world as pages: what the stand-in serves for each address of the two sources, the
 * photo hosts and the bank's file of exchange rates. The markup is the least that the
 * service's parsers need, written the way the real pages write it (verify-stub.cjs checks
 * every kind against the oracle's own parsers). Pure: a page depends on the world alone.
 */
const { escapeHtml: esc, hash32 } = require('./common.cjs');
const W = require('./words.cjs');

const FIRST = 'https://www.parfumo.com';
const MEDIA = 'https://media.parfumo.com';
const NO_PHOTO = `${FIRST}/images/no_perfume_bottle.png`;
const GENDER_ICON = { male: 'fa fa-mars', female: 'fa fa-venus', unisex: 'fa fa-venus-mars' };
const thousands = (n) => String(n).replace(/\B(?=(\d{3})+$)/g, ',');
const page = (title, body) => `<!DOCTYPE html>\n<html lang="en"><head><meta charset="utf-8"><title>${esc(title)}</title></head>\n<body>\n${body}\n</body></html>\n`;

function makePages(world, { ratesDay = '2026-11-30' } = {}) {
  const photoSrc = (p, width) => (p.image ? `${MEDIA}/${p.image}?width=${width}&amp;aspect_ratio=1:1` : NO_PHOTO);

  // ---------- first source ----------

  /** One card of a search, ranking or house listing. A house's own page does not repeat its name on the cards. */
  const card = (p, withBrand) => {
    const brand = world.brandOf(p);
    return [
      '<div class="col">',
      `<div class="image"><a href="${FIRST}/Perfumes/${p.path}"><img src="${photoSrc(p, 240)}" alt="${esc(world.title(p))}" loading="lazy"></a></div>`,
      `<div class="name"><a href="${FIRST}/Perfumes/${p.path}">${esc(p.name)}${p.variant ? ` <span class="label_a">${esc(p.variant)}</span>` : ''}</a>${p.gender ? ` <i class="${GENDER_ICON[p.gender]}"></i>` : ''}</div>`,
      withBrand ? `<div class="brand"><a href="${FIRST}/Perfumes/${brand.slug}">${esc(brand.name)}</a></div>` : '',
      p.year ? `<span class="release_year">${p.year}</span>` : '',
      p.votes !== null ? `<div class="av av_scent">${p.rating.toFixed(1)} <span class="tv">${p.votes} Ratings</span></div>` : '',
      '</div>',
    ].filter(Boolean).join('\n');
  };
  const listing = (title, perfumes, withBrand) => page(title, `<div class="pgrid">\n${perfumes.map((p) => card(p, withBrand)).join('\n')}\n</div>`);

  const search = (query) => listing(`Search: ${query}`, world.search(query), true);
  const ranking = (category, pageNo, production, edition) => listing(`Top ${category}`, world.ranking(category, pageNo, production, edition), true);
  const brandPage = (brand, pageNo) => listing(`${brand.name} » Fragrances, Reviews and Information`, world.brandPage(brand, pageNo), false);

  const heading = (p) => {
    const brand = world.brandOf(p);
    return `<h1 class="p_name_h1" itemprop="name">${esc(world.title(p))} <span itemprop="brand" itemscope itemtype="https://schema.org/Brand"><span class="p_brand_name nobold">`
      + `<a href="${FIRST}/Perfumes/${brand.slug}" itemprop="url"><span itemprop="name">${esc(brand.name)}</span></a>`
      + `${p.year ? ` <a href="${FIRST}/Release_Years/${p.year}"><span class="label_a">${p.year}</span></a>` : ''}</span></span></h1>`;
  };
  const mainImage = (p) => `<img class="p-main-img" itemprop="image" src="${photoSrc(p, 720)}" alt="${esc(world.title(p))}">`;
  const scent = (p) => (p.votes === null ? '' : `<div itemprop="aggregateRating" itemscope itemtype="https://schema.org/AggregateRating"><span itemprop="ratingValue">${p.rating.toFixed(1)}</span> <span itemprop="ratingCount">${p.votes} Ratings</span></div>`);

  /** A perfume's own page. */
  const perfume = (p) => {
    const d = world.detail(p);
    const brand = world.brandOf(p);
    const note = (name, level, font) => `<span class="clickable_note_img${font ? ` notefont${font}` : ''}" data-nt="${level}"><img src="${FIRST}/images/notes/n.png" alt="">${esc(name)}</span>`;
    const notes = d.notes
      ? `<div class="notes_list">${[['t', d.notes.top], ['m', d.notes.heart], ['b', d.notes.base]].map(([level, list]) => list.map((n) => note(n, level)).join('')).join('\n')}</div>`
      : d.flat ? `<div class="notes_list">${d.flat.map(([n, font]) => note(n, 'n', font)).join('')}</div>` : '';
    const LABEL = { durability: 'Longevity', sillage: 'Sillage', bottle: 'Bottle', pricing: 'Value for money' };
    const dims = Object.entries(d.dims).map(([type, { value, count }]) =>
      // On separate lines, as the real page has them: the service reads "value for money" from the page's text, figure and count apart
      `<div class="barfiller_element" data-type="${type}">\n  <span class="upper">${LABEL[type]}</span>\n  <span class="text-lg bold blue">${value.toFixed(1)}</span>\n  <span class="lightgrey text-2xs upper">${count} Ratings</span>\n</div>`).join('\n');
    const who = { male: ' for men', female: ' for women', unisex: ' for women and men' }[p.gender] ?? '';
    const made = { 'in-production': ' It is still in production.', discontinued: ' The production was apparently discontinued.' }[p.status] ?? '';
    const about = `${world.title(p)} is a perfume by ${brand.name}${who}${p.year ? ` and was released in ${p.year}` : ''}. The fragrance is ${d.accords.slice(0, 2).join('-').toLowerCase()}.${made}`;
    const sims = d.similar.map(({ w, percent }) => {
      const q = world.all[w];
      return `<div class="sim_item"><img src="${photoSrc(q, 120)}" alt="${esc(`${world.title(q)} by ${world.brandOf(q).name}`)}">`
        + `<div class="text-xs">${esc(q.name)}${q.variant ? ` <span>${esc(q.variant)}</span>` : ''}</div>`
        + `<div class="bar"><div class="fill" data-percentage="${percent}"></div></div></div>`;
    }).join('\n');
    return page(`${world.title(p)} by ${brand.name} » Reviews & Perfume Facts`, [
      '<div itemscope itemtype="https://schema.org/Product">',
      heading(p),
      p.gender ? `<div class="p_gender_big"><i class="${GENDER_ICON[p.gender]}"></i></div>` : '',
      mainImage(p),
      d.barcode ? `<meta itemprop="gtin13" content="${d.barcode}">` : '',
      scent(p),
      `<div class="s-circle-container">${d.accords.map((a) => `<div class="s-circle"></div><div class="text-xs grey">${a}</div>`).join('')}</div>`,
      notes,
      dims,
      d.perfumers.length ? `<h2>Perfumer${d.perfumers.length > 1 ? 's' : ''}</h2>\n<div class="w-100">${d.perfumers.map((n) => `<a href="${FIRST}/Perfumers/${n.replace(/ /g, '_')}">${n}</a>`).join(' ')}</div>` : '',
      `<div class="p_details_desc"><span itemprop="description">${esc(about)}</span></div>`,
      d.rank ? `<div class="rank_line">\nRanked #${d.rank.rank} in ${esc(d.rank.category)}\n</div>` : '',
      d.reviews ? `<div class="stat">${d.reviews} in-depth fragrance descriptions</div>` : '',
      d.statements ? `<div class="stat">${d.statements} short views on the fragrance</div>` : '',
      d.photos ? `<div class="stat">${d.photos} fragrance photos</div>` : '',
      sims ? `<div class="sim_strip">\n${sims}\n</div>` : '',
      '</div>',
    ].filter(Boolean).join('\n'));
  };

  /** A perfume's offers page, as seen from one market. */
  const offers = (p, market, day = 0) => {
    const cards = world.offers(p, market, day).map((o, i) => {
      const [whole, part] = o.price.toFixed(2).split('.');
      const click = `https://www.dpbolvw.net/click-100${(p.w * 7 + i) % 90000 + 10000}-1${(i * 13 + 5) % 9000 + 1000}`;
      const href = o.link ? `${click}?url=${encodeURIComponent(o.link)}` : click;
      return `<a class="card" href="${esc(href)}" rel="nofollow sponsored" target="_blank"><img class="prog_img" src="${FIRST}/images/shops/s.png" alt="${esc(o.shop)}">`
        + `<div class="price">${o.sign ? `<span class="price-cur">${o.sign}</span>` : ''}<span class="price-int">${whole}</span><span class="price-sup">${part}</span> <span class="label_a">${o.label}</span></div></a>`;
    });
    return page(`${world.title(p)} by ${world.brandOf(p).name} » Prices`, [
      heading(p), mainImage(p), scent(p),
      `<div class="prices-header">Offers for ${esc(world.title(p))}</div>`,
      `<div class="prices-grid">\n${cards.join('\n')}\n</div>`,
    ].filter(Boolean).join('\n'));
  };

  /** The front page (how many perfumes and houses there are) and the page of release years. */
  const front = () => {
    const t = world.totals();
    return page('Parfumo - the Perfume Community', `<div class="stats_line">Discover ${thousands(t.perfumes)} Perfumes by <a href="/Brands">${thousands(t.brands)} Brands</a></div>`);
  };
  const years = () => page('Perfumes by Release Year', Object.entries(world.totals().years)
    .map(([year, n]) => `<div class="year"><a href="${FIRST}/Release_Years/${year}" title="${year}">${thousands(n)} Perfumes</a></div>`).join('\n'));

  /**
   * The page for an address of the first source: { status, body }. `market` is whose shops
   * an offers page lists (the country the request seems to come from).
   */
  function first(pathname, query, market = 'us') {
    if (pathname === '/') return { status: 200, body: front() };
    if (pathname === '/Release_Years') return { status: 200, body: years() };
    if (pathname === '/s_perfumes_x.php') {
      if (query.has('filter')) return { status: 200, body: search(query.get('filter')) };
      const category = query.has('g_m') ? 'mens' : query.has('g_f') ? 'womens' : query.has('g_u') ? 'unisex' : null;
      if (!category) return { status: 200, body: listing('Search', [], true) };
      const production = query.has('s_0') ? 'in-production' : query.has('s_1') ? 'discontinued' : 'all';
      const edition = query.has('e_0') ? 'regular' : query.has('e_1') ? 'limited' : query.has('e_2') ? 'collectors' : 'all';
      return { status: 200, body: ranking(category, Number(query.get('current_page') ?? 1) || 1, production, edition) };
    }
    const m = pathname.match(/^\/Perfumes\/([^/]+)(?:\/([^/]+)(\/prices)?)?$/);
    if (!m) return notFound();
    if (!m[2]) {
      const brand = world.brandBySlug(m[1]);
      return brand ? { status: 200, body: brandPage(brand, Number(query.get('page') ?? 1) || 1) } : notFound();
    }
    let slug = `${m[1]}/${m[2]}`;
    try { slug = decodeURIComponent(slug); } catch { /* as written */ }
    const p = world.byPath.get(slug.toLowerCase());
    if (!p) return notFound();
    return { status: 200, body: m[3] ? offers(p, market) : perfume(p) };
  }
  const notFound = () => ({ status: 404, body: page('Page not found | Parfumo', '<h1>Page not found</h1>') });

  // ---------- second source ----------

  const secondBrand = (brand) => {
    const links = world.secondBrand(brand).map((p) => {
      const s = world.second(p);
      return `<div class="prefumeHbox"><a href="${s.path}" title="${esc(`${brand.name} ${world.title(p)} ${s.gender}${p.year ? ` ${p.year}` : ''}`)}"><h3>${esc(world.title(p))}</h3></a></div>`;
    });
    return page(`${brand.name} perfumes and colognes`, `<h1>${esc(brand.name)}</h1>\n${links.join('\n')}`);
  };
  const secondPerfume = (p) => {
    const s = world.second(p);
    const brand = world.brandOf(p);
    const who = { male: 'for men', female: 'for women', unisex: 'for women and men' }[s.gender];
    const label = (n) => `<div><span class="pyramid-note-label">${esc(n)}</span></div>`;
    const notes = s.notes
      ? ['top', 'middle', 'base'].map((level) => `<pyramid-level-new notes="${level}">${s.notes[level].map(label).join('')}</pyramid-level-new>`).join('\n')
      : s.flat ? `<div class="notes-box">${s.flat.map(label).join('')}</div>` : '';
    return page(`${world.title(p)} ${brand.name}`, [
      `<h1 itemprop="name">${esc(world.title(p))} ${esc(brand.name)} <span>${who}</span></h1>`,
      s.rating !== null ? `<div itemprop="aggregateRating"><span itemprop="ratingValue">${s.rating.toFixed(2)}</span> <meta itemprop="ratingCount" content="${s.votes}"></div>` : '',
      `<a href="/accords-search/?${s.accords.map(([name, strength]) => `${encodeURIComponent(name)}=${strength}`).join('&amp;')}">Search by accords</a>`,
      notes,
      s.perfumers.map((n) => `<a href="/noses/${encodeURIComponent(n.replace(/ /g, '_'))}.html">${esc(n)}</a>`).join(' '),
    ].filter(Boolean).join('\n'));
  };
  function second(pathname) {
    const brand = pathname.match(/^\/designers\/([^/]+)\.html$/);
    if (brand) {
      const found = world.secondBrandBySlug(brand[1]);
      return found && world.secondBrand(found).length ? { status: 200, body: secondBrand(found) } : notFound();
    }
    const perfumePage = pathname.match(/^\/perfume\/[^/]+\/[^/]+-(\d+)\.html$/);
    const p = perfumePage ? world.bySid.get(Number(perfumePage[1])) : null;
    return p && world.second(p).path === pathname ? { status: 200, body: secondPerfume(p) } : notFound();
  }

  /** What the second source's index says it lists (the counts behind /api/stats), as the index answers. */
  const indexCounts = () => {
    const n = Math.max(120000, world.all.length + 9000);
    const count = (name, top) => Math.max(1, Math.round(top * (0.25 + (hash32(`${world.seed}/count/${name}`) % 700) / 1000)));
    const godina = {};
    for (let year = 1930; year <= 2026; year++) godina[year] = 30 + count(`y${year}`, 60) + Math.max(0, year - 1970) * 48;
    return JSON.stringify({ results: [
      { nbHits: n, facets: {
        godina, spol: { female: Math.round(n * 0.37), male: Math.round(n * 0.22), unisex: Math.round(n * 0.41) },
        'designer_meta.country': Object.fromEntries(W.COUNTRIES.map((c, i) => [c, Math.round(n / (i + 2.5))])),
      } },
      { nbHits: n, facets: {
        'ingredients.EN': Object.fromEntries(W.NOTES.map((note) => [note, count(note, n * 0.3)])),
        nosevi: Object.fromEntries(W.PERFUMERS.map((who) => [who, count(who, 900)])),
      } },
    ] });
  };

  // ---------- the bank's daily file ----------
  const rates = () => `<?xml version="1.0" encoding="UTF-8"?>\n<gesmes:Envelope xmlns:gesmes="http://www.gesmes.org/xml/2002-08-01" xmlns="http://www.ecb.int/vocabulary/2002-08-01/eurofxref">\n`
    + `<gesmes:subject>Reference rates</gesmes:subject>\n<Cube>\n<Cube time="${ratesDay}">\n${W.RATES.map(([c, r]) => `<Cube currency="${c}" rate="${r}"/>`).join('\n')}\n</Cube>\n</Cube>\n</gesmes:Envelope>\n`;

  return { first, second, rates, indexCounts, perfume, offers, search, ranking, brandPage, secondBrand, secondPerfume, front, years, notFound };
}

// ---------- pictures ----------

const DRAWINGS = 24;
/** A bottle, as an SVG drawing: `n` picks one of DRAWINGS shapes and colours. `background` null leaves it transparent (a cut-out). */
function bottleSvg(n, size, background) {
  const k = ((n % DRAWINGS) + DRAWINGS) % DRAWINGS;
  const hue = (k * 47) % 360, wide = 0.26 + (k % 5) * 0.045, tall = 0.42 + (k % 4) * 0.06, round = (k % 3) * 0.05 + 0.02;
  const s = size, cx = s / 2, bodyW = s * wide * 2, bodyH = s * tall, bodyY = s * 0.9 - bodyH, neckW = s * (0.07 + (k % 2) * 0.03), neckH = s * 0.07;
  const capW = neckW * (1.5 + (k % 3) * 0.25), capH = s * (0.09 + (k % 4) * 0.02);
  return `<svg xmlns="http://www.w3.org/2000/svg" width="${s}" height="${s}" viewBox="0 0 ${s} ${s}">`
    + (background ? `<rect width="${s}" height="${s}" fill="${background}"/>` : '')
    + `<defs><linearGradient id="g" x1="0" x2="1" y1="0" y2="0"><stop offset="0" stop-color="hsl(${hue},55%,38%)"/><stop offset="0.45" stop-color="hsl(${hue},60%,62%)"/><stop offset="1" stop-color="hsl(${hue},55%,30%)"/></linearGradient></defs>`
    + `<rect x="${cx - capW / 2}" y="${bodyY - neckH - capH}" width="${capW}" height="${capH}" rx="${s * 0.012}" fill="hsl(${(hue + 180) % 360},12%,${18 + (k % 3) * 22}%)"/>`
    + `<rect x="${cx - neckW / 2}" y="${bodyY - neckH}" width="${neckW}" height="${neckH + 2}" fill="hsl(${hue},25%,70%)"/>`
    + `<rect x="${cx - bodyW / 2}" y="${bodyY}" width="${bodyW}" height="${bodyH}" rx="${s * round}" fill="url(#g)"/>`
    + `<rect x="${cx - bodyW * 0.3}" y="${bodyY + bodyH * 0.38}" width="${bodyW * 0.6}" height="${bodyH * 0.3}" fill="hsl(${hue},20%,92%)"/>`
    + `<rect x="${cx - bodyW * 0.22}" y="${bodyY + bodyH * 0.47}" width="${bodyW * 0.44}" height="${bodyH * 0.035}" fill="hsl(${hue},30%,25%)"/>`
    + '</svg>';
}

/** Which drawing a photo address or a second-source page number shows. */
const drawingOf = (what) => hash32(`drawing/${what}`) % DRAWINGS;

/** Photos as the hosts serve them (JPEG on a plain ground), made once per drawing. `sharp` is the oracle's. */
function makePhotos(sharp) {
  const made = new Map();
  const photo = (n, second) => {
    const k = `${second ? 's' : 'f'}${n}`;
    if (!made.has(k)) {
      made.set(k, sharp(Buffer.from(bottleSvg(n, second ? 500 : 800, second ? '#f1f1f1' : '#ffffff')))
        .flatten({ background: '#ffffff' }).jpeg({ quality: 86 }).toBuffer());
    }
    return made.get(k);
  };
  return { first: (image) => photo(drawingOf(image), false), second: (sid) => photo(drawingOf(`sid${sid}`), true) };
}

module.exports = { makePages, makePhotos, bottleSvg, drawingOf, DRAWINGS, FIRST, MEDIA };
