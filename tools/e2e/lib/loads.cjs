/**
 * The requests of the measurements (measure.cjs): one fixed list per group of endpoints,
 * made from the world a database was seeded from. The same seed gives the same lists, and
 * every request in them is answered from the database alone (the measured service is
 * started with its sources resting, so none is asked: what is timed is the service).
 *
 * A list is lines of "METHOD <tab> path [<tab> JSON body [<tab> header]]", as
 * examples/e2e_load.rs reads them.
 */
const { rng } = require('./common.cjs');

/** The groups, in the order they are measured. */
const GROUPS = [
  ['autocomplete', 'GET /api/autocomplete: names as they are typed'],
  ['match', 'GET /api/match: one label'],
  ['match-batch-20', 'POST /api/match: twenty labels'],
  ['perfume', 'GET /api/perfumes/:id: stored details'],
  ['perfumes-50', 'GET /api/perfumes?ids=: fifty ids'],
  ['prices', 'GET /api/perfumes/:id/prices: stored offers'],
  ['prices-batch-50', 'POST /api/prices: fifty items'],
  ['stats', 'GET /api/stats'],
  ['image', 'GET /images/:id.webp: stored cut-outs'],
  ['image-variant', 'GET /images/:id.webp?fit=trim&w=&bg=: a new image every time'],
];

function makeLoads(world, facts) {
  const P = world.plan;
  const r = rng(`loads/${facts.seed}`);
  const q = encodeURIComponent;
  const brand = (p) => world.brandOf(p).name;
  const label = (p) => `${brand(p)} ${world.title(p)}`;
  const DAY = 86400;
  const usOffers = new Set(P.offers.us.map((p) => p.w));
  const full = P.details.filter((p) => P.detailAge.get(p.w) < 25 * DAY && P.secondDetails.has(p.w));
  const priced = full.filter((p) => usOffers.has(p.w) && P.offerState(p, 'us') === 'fresh' && world.offers(p, 'us').length >= 2);
  const listed = world.all.filter((p) => p.kind === 'listed');
  const popular = listed.slice().sort((a, b) => (b.votes ?? 0) - (a.votes ?? 0) || a.w - b.w).slice(0, 5000);
  const finals = P.finals.filter((p) => !P.oldModel.has(p.w));
  const get = (target, header) => `GET\t${target}${header ? `\t\t${header}` : ''}`;
  const post = (target, body) => `POST\t${target}\t${JSON.stringify(body)}`;
  const noise = ['', ' 100 ml', ' 50ml', ' EDP 3.4 fl oz', ' eau de parfum spray', ' 1.7 oz natural spray', ' tester'];

  // Typing: a name grows letter by letter, with and without its house
  const autocomplete = [];
  for (const p of r.sample(popular, 90)) {
    const text = r.chance(0.5) ? label(p) : world.title(p);
    for (const length of [3, 5, 8, 12, text.length]) if (length <= text.length) autocomplete.push(get(`/api/autocomplete?q=${q(text.slice(0, length).trim())}`));
  }
  const labels = r.sample(popular, 400).map((p, i) => `${label(p)}${noise[i % noise.length]}`);
  const match = labels.slice(0, 300).map((text) => get(`/api/match?text=${q(text)}`));
  const matchBatch = Array.from({ length: 60 }, () => post('/api/match', { texts: r.sample(labels, 20) }));
  const perfume = r.sample(full, 600).map((p) => get(`/api/perfumes/${p.id}`));
  const perfumes50 = Array.from({ length: 100 }, () => get(`/api/perfumes?ids=${r.sample(listed, 50).map((p) => p.id).join(',')}`));
  const prices = r.sample(priced, 400).map((p, i) => get(`/api/perfumes/${p.id}/prices${i % 4 === 1 ? '?ml=50' : i % 4 === 3 ? '?ml=100' : ''}`));
  const pricesBatch = Array.from({ length: 40 }, () => post('/api/prices', { items: r.sample(priced, 50).map((p, i) => ({ id: p.id, ...(i % 3 === 0 ? { ml: 50 } : {}) })) }));
  const image = r.shuffle(finals).map((p, i) => get(`/images/${p.id}.webp${i % 5 === 4 ? '?size=large' : ''}`));
  // A background colour nobody asked for before makes every request a new image to render.
  // The route allows an address 600 of those a minute, so each 400 come from another one
  // (the service reads the visitor's address from CF-Connecting-IP, as behind Cloudflare)
  const variant = Array.from({ length: 60000 }, (_, i) => {
    const p = finals[i % finals.length];
    const at = Math.floor(i / 400);
    return get(`/images/${p.id}.webp?fit=trim&w=${[160, 320, 480][i % 3]}&pad=4&bg=${(i + 1).toString(16).padStart(6, '0')}`, `CF-Connecting-IP: 10.${(at >> 16) & 255}.${(at >> 8) & 255}.${at & 255}`);
  });
  return {
    autocomplete, match, 'match-batch-20': matchBatch, perfume, 'perfumes-50': perfumes50, prices, 'prices-batch-50': pricesBatch,
    stats: [get('/api/stats')], image, 'image-variant': variant,
  };
}

module.exports = { GROUPS, makeLoads };
