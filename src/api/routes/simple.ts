import { Router, Request, Response } from 'express';
import rateLimit from 'express-rate-limit';
import { z } from 'zod';
import config from '../../config/config';
import { asyncHandler } from '../middleware/errorHandler';
import { validate } from '../middleware/validate';
import { sendSuccess, sendError } from '../../utils/apiResponse';
import { positiveIntParam } from '../validation/zodHelpers';
import * as service from '../../catalog/service';
import { parseVariant, variantKey } from '../../catalog/imageVariant';
import { MARKETS, Market } from '../../catalog/markets';
import { sizeInText } from '../../catalog/prices';
import * as stats from '../../catalog/stats';

function baseUrl(req: Request): string {
  return config.api.publicUrl || `${req.protocol}://${req.get('host')}`;
}

const router = Router();

/** How soon an incomplete search answer is worth asking for again: the shortest pace window. */
const SEARCH_RETRY_SECONDS = 30;

const autocompleteQuery = z.object({
  q: z.string().trim().min(1, 'q is required').max(100),
  limit: positiveIntParam('limit', { min: 1, max: 50, default: 8 }),
  brand: z.string().trim().min(1).max(100).optional(),
});

/** GET /api/autocomplete?q=cre&limit=8[&brand=Creed] */
router.get('/autocomplete', validate({ query: autocompleteQuery }), asyncHandler(async (req: Request, res: Response) => {
  const { q, limit, brand } = req.query as unknown as { q: string; limit: number; brand?: string };
  const { ranked, complete } = await service.suggest(q, limit, brand);
  // Keystrokes are frequent: prepare only the top suggestions' images ahead of time
  service.prefetchImages(ranked.slice(0, 3).map((r) => r.row.id));
  // Not everything could be looked up (a pace limit was reached): an empty list is then
  // not "no such perfume", and the same request is worth sending again shortly
  return sendSuccess(res, ranked.map((r) => service.toItem(r.row, baseUrl(req))), 200, complete ? {} : { incomplete: true, retryAfter: SEARCH_RETRY_SECONDS });
}));

const matchInput = z.object({
  text: z.string().trim().min(1, 'text is required').max(500),
  limit: positiveIntParam('limit', { min: 1, max: 10, default: 5 }),
});

async function handleMatch(req: Request, res: Response, text: string, limit: number) {
  const ranked = await service.match(text, limit);
  service.prefetchImages(ranked.slice(0, 1).map((r) => r.row.id));
  return sendSuccess(res, matchResult(req, text, ranked));
}

/** GET /api/match?text=CREED AVENTUS eau de parfum 100ml */
router.get('/match', validate({ query: matchInput }), asyncHandler(async (req: Request, res: Response) => {
  const { text, limit } = req.query as unknown as { text: string; limit: number };
  return handleMatch(req, res, text, limit);
}));

function matchResult(req: Request, text: string, ranked: Array<{ row: import('../../catalog/catalog').CatalogRow; score: number }>) {
  const base = baseUrl(req);
  const top = ranked[0];
  const ok = !!top && top.score >= 0.55;
  return {
    match: ok ? { ...service.toItem(top.row, base), confidence: top.score } : null,
    alternatives: ranked.slice(ok ? 1 : 0).map((r) => ({ ...service.toItem(r.row, base), confidence: r.score })),
    // The size the text names: what the bottle's price is asked for (`ml` of the prices call)
    ml: sizeInText(text),
  };
}

const matchBody = z.union([
  z.object({ text: z.string().trim().min(1).max(2000), limit: z.number().int().min(1).max(10).optional() }),
  z.object({ texts: z.array(z.string().trim().min(1).max(2000)).min(1).max(20), limit: z.number().int().min(1).max(10).optional() }),
]);

/**
 * POST /api/match { "text": "..." } for one text, or { "texts": [...] } (up to 20,
 * e.g. every bottle read from one shelf photo) for one result per text, in order.
 */
router.post('/match', validate({ body: matchBody }), asyncHandler(async (req: Request, res: Response) => {
  const body = req.body as { text?: string; texts?: string[]; limit?: number };
  const limit = body.limit ?? 5;
  if (body.texts) {
    const results = await mapLimit(body.texts, 3, async (text) => {
      const ranked = await service.match(text, limit);
      service.prefetchImages(ranked.slice(0, 1).map((r) => r.row.id));
      return { text, ...matchResult(req, text, ranked) };
    });
    return sendSuccess(res, results);
  }
  return handleMatch(req, res, body.text!, limit);
}));

async function mapLimit<T, R>(items: T[], concurrency: number, fn: (item: T) => Promise<R>): Promise<R[]> {
  const out: R[] = new Array(items.length);
  let next = 0;
  await Promise.all(Array.from({ length: Math.min(concurrency, items.length) }, async () => {
    while (next < items.length) {
      const i = next++;
      out[i] = await fn(items[i]);
    }
  }));
  return out;
}

/** What a batch answer can carry beyond the basic records */
const BATCH_INCLUDES = ['notes'] as const;
const idsQuery = z.object({
  ids: z.string().regex(/^\d+(,\d+)*$/, 'ids must be comma-separated numbers')
    .transform((v) => [...new Set(v.split(',').map(Number))])
    .refine((v) => v.length <= 50, 'at most 50 ids'),
  include: z.string().optional()
    .transform((v) => (v ?? '').split(',').map((part) => part.trim()).filter(Boolean))
    .pipe(z.array(z.enum(BATCH_INCLUDES, `include must be one of ${BATCH_INCLUDES.join(', ')}`))),
});

/** How soon a batch answer with notes still to be read is worth asking for again */
const NOTES_RETRY_SECONDS = 60;

/** GET /api/perfumes?ids=1,2,3 (up to 50)[&include=notes]: basic records with image state, in the order given */
router.get('/perfumes', validate({ query: idsQuery }), asyncHandler(async (req: Request, res: Response) => {
  const { ids, include } = req.query as unknown as z.infer<typeof idsQuery>;
  const { items, pending } = service.batch(ids, baseUrl(req), include.includes('notes'));
  return sendSuccess(res, items, 200, pending ? { incomplete: true, retryAfter: NOTES_RETRY_SECONDS } : {});
}));

/** GET /api/perfumes/:id */
router.get('/perfumes/:id', validate({ params: z.object({ id: positiveIntParam('id') }) }), asyncHandler(async (req: Request, res: Response) => {
  const detail = await service.detail(Number(req.params.id), baseUrl(req));
  service.prefetchImages([detail.id]);
  return sendSuccess(res, detail);
}));

/** How soon prices that could not be read yet are worth asking for again: one perfume, and a list */
const PRICE_RETRY_SECONDS = 30;
const PRICES_RETRY_SECONDS = 60;

const millilitres = (value: unknown) => (typeof value === 'number' && value >= 0.5 && value <= 2000 ? value : null);
const currencyCode = z.string().trim().regex(/^[A-Za-z]{3}$/, 'a three-letter currency code, e.g. EUR').transform((v) => v.toUpperCase());
/** Whose shops to ask first: one of the markets (catalog/markets.ts) */
const marketCode = z.string().trim().toLowerCase().pipe(z.enum(MARKETS as [Market, ...Market[]], `market must be one of ${MARKETS.join(', ')}`));

const pricesQuery = z.object({
  ml: z.string().optional().transform((value) => {
    if (value === undefined || value === '') return undefined;
    const ml = millilitres(Number(value));
    if (ml === null) throw new Error('ml must be between 0.5 and 2000');
    return ml;
  }),
  currency: currencyCode.optional(),
  market: marketCode.optional(),
});

/** GET /api/perfumes/:id/prices?ml=100&currency=EUR: what shops ask for it, per bottle size */
router.get('/perfumes/:id/prices', validate({ params: z.object({ id: positiveIntParam('id') }), query: pricesQuery }), asyncHandler(async (req: Request, res: Response) => {
  const { ml, currency, market } = req.query as unknown as { ml?: number; currency?: string; market?: Market };
  const { prices, complete, retryAfter } = await service.prices(Number(req.params.id), { ml, currency, market });
  return sendSuccess(res, prices, 200, complete ? {} : { incomplete: true, retryAfter: Math.max(PRICE_RETRY_SECONDS, retryAfter ?? 0) });
}));

const pricesBody = z.object({
  items: z.array(z.object({
    id: z.number().int().positive(),
    ml: z.number().min(0.5).max(2000).optional(),
  })).min(1).max(50),
  currency: currencyCode.optional(),
  market: marketCode.optional(),
});

/**
 * POST /api/prices { "items": [{ "id": 12, "ml": 100 }, { "id": 5 }], "currency": "EUR" }:
 * a whole shelf in one call (up to 50), answered from what is stored.
 */
router.post('/prices', validate({ body: pricesBody }), asyncHandler(async (req: Request, res: Response) => {
  const { items, currency, market } = req.body as z.infer<typeof pricesBody>;
  const { prices: found, retryAfter } = await service.shelf(items, currency, market);
  return sendSuccess(res, found, 200, found.some((p) => p.pending) ? { incomplete: true, retryAfter: Math.max(PRICES_RETRY_SECONDS, retryAfter ?? 0) } : {});
}));

/** GET /api/brands/:name?page=1 */
router.get('/brands/:name', validate({
  params: z.object({ name: z.string().trim().min(1).max(100) }),
  query: z.object({ page: positiveIntParam('page', { min: 1, max: 500, default: 1 }) }),
}), asyncHandler(async (req: Request, res: Response) => {
  const rows = await service.brand(req.params.name, (req.query as unknown as { page: number }).page);
  return sendSuccess(res, rows.map((r) => service.toItem(r, baseUrl(req))));
}));

const rankingsQuery = z.object({
  category: z.enum(['mens', 'womens', 'unisex']),
  page: positiveIntParam('page', { min: 1, max: 100, default: 1 }),
  limit: positiveIntParam('limit', { min: 1, max: 100, default: 20 }),
  production: z.enum(['in-production', 'discontinued', 'all']).optional().default('all'),
  edition: z.enum(['regular', 'limited', 'collectors', 'all']).optional().default('all'),
});

/** GET /api/rankings?category=unisex */
router.get('/rankings', validate({ query: rankingsQuery }), asyncHandler(async (req: Request, res: Response) => {
  const { category, page, limit, production, edition } = req.query as unknown as z.infer<typeof rankingsQuery>;
  const rows = await service.rankings(category, page, production, edition);
  const base = baseUrl(req);
  return sendSuccess(res, rows.slice(0, limit).map((r, i) => ({ rank: (page - 1) * rows.length + i + 1, ...service.toItem(r, base) })));
}));

/** GET /api/stats: how many perfumes there are, and how many this service holds */
router.get('/stats', (_req: Request, res: Response) => {
  // The counts are read once a day
  res.setHeader('Cache-Control', 'private, max-age=3600');
  return sendSuccess(res, stats.summary());
});

export default router;

/**
 * Public image route (no API key, for <img> tags): GET /images/:id.webp?size=small|large|xl,
 * and made to order: .webp|.avif|.png|.jpg with w, fit=trim, pad, bg (imageVariant.ts).
 */
export const imagesRouter = Router();

const imageSize = (req: Request): service.ImageSize => (req.query.size === 'xl' ? 'xl' : req.query.size === 'large' ? 'large' : 'small');

/**
 * Stored images are served without limit. A request that starts work (a photo download
 * and a place in the cut-out queue) is limited per visitor, so one client cannot walk
 * every id at once. The limit is far above a real page: a shelf of 300 new bottles fits.
 * Behind Cloudflare the visitor's address is in CF-Connecting-IP; `req.ip` is the edge.
 */
const imageWorkLimiter = rateLimit({
  windowMs: 60 * 1000,
  max: 300,
  standardHeaders: true,
  legacyHeaders: false,
  keyGenerator: (req) => req.get('cf-connecting-ip') || req.ip || 'unknown',
  skip: (req) => {
    const id = parseInt(req.params.id, 10);
    return !Number.isFinite(id) || service.imageStored(id, imageSize(req));
  },
  handler: (_req, res) => sendError(res, 'Too many new images requested at once; retry shortly', 429),
});

/**
 * Made-to-order images (a width, a crop, a format) cost a little computing each the first
 * time. Far above what a page needs; repeats are answered by the CDN and from memory.
 */
const variantLimiter = rateLimit({
  windowMs: 60 * 1000,
  max: 600,
  standardHeaders: true,
  legacyHeaders: false,
  keyGenerator: (req) => req.get('cf-connecting-ip') || req.ip || 'unknown',
  skip: (req) => {
    const { variant } = parseVariant(req.query as Record<string, unknown>, req.params.ext);
    const id = parseInt(req.params.id, 10);
    return variant === null || !Number.isFinite(id) || service.imageVariantReady(id, variant);
  },
  handler: (_req, res) => sendError(res, 'Too many different images requested at once; retry shortly', 429),
});

imagesRouter.get('/:id.:ext(webp|avif|png|jpg|jpeg)', imageWorkLimiter, variantLimiter, asyncHandler(async (req: Request, res: Response) => {
  const id = parseInt(req.params.id, 10);
  if (!Number.isFinite(id) || id < 1) return sendError(res, 'Invalid image id', 400);
  const size = imageSize(req);
  const { variant, error } = parseVariant(req.query as Record<string, unknown>, req.params.ext);
  if (error) return sendError(res, error, 400);
  const img = variant ? await service.imageVariant(id, variant) : await service.image(id, size);
  if (!img) return sendError(res, 'Image not found', 404);
  res.setHeader('Content-Type', img.type);
  // Images are meant for <img> tags on other sites; the default policy would block them there
  res.setHeader('Cross-Origin-Resource-Policy', 'cross-origin');
  // - Plain photo while the cut-out is queued: revalidate every time, so the same URL
  //   shows the cut-out as soon as it is ready.
  // - Cut-out requested with its current render time (`t`): cache for a day. Not
  //   "immutable": a re-render (better model or repair) must reach apps that saved the URL.
  // - Cut-out requested without `t` or with an older one (a saved link): cache briefly, so
  //   it picks up re-renders within minutes.
  // The ETag carries the real render time, so revalidation is a cheap 304.
  const current = img.final && img.version !== undefined && String(img.version) === String(req.query.t ?? '');
  res.setHeader('Cache-Control', !img.final ? 'no-cache' : current ? 'public, max-age=86400' : 'public, max-age=300');
  res.setHeader('ETag', `"${id}-${img.final ? 'final' : 'plain'}-${variant ? variantKey(variant) : size}-${img.version ?? ''}"`);
  if (req.fresh) return res.status(304).end();
  return res.send(img.body);
}));
