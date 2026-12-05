/**
 * OpenAPI 3 description of the API, served at /openapi.json and rendered
 * with Swagger UI at /docs.
 */
import { integrationGuide, API_VERSION } from './guide';

const ok = (schema: object, description = 'Success', more: object = {}) => ({
  description,
  content: {
    'application/json': {
      schema: {
        type: 'object',
        properties: {
          success: { type: 'boolean', example: true },
          data: schema,
          ...more,
          timestamp: { type: 'string', format: 'date-time' },
        },
      },
    },
  },
});

const errors = {
  400: { $ref: '#/components/responses/BadRequest' },
  401: { $ref: '#/components/responses/Unauthorized' },
  404: { $ref: '#/components/responses/NotFound' },
  429: { $ref: '#/components/responses/TooManyRequests' },
};

const item = { $ref: '#/components/schemas/Perfume' };
/** A perfume's notes, from the top of the pyramid to its base */
const notes = {
  type: 'object',
  properties: {
    top: { type: 'array', items: { type: 'string' }, example: ['Saffron', 'Bitter almond'] },
    heart: { type: 'array', items: { type: 'string' }, example: ['Jasmine'] },
    base: { type: 'array', items: { type: 'string' }, example: ['Ambergris', 'Cedarwood', 'Musk'] },
    other: { type: 'array', items: { type: 'string' }, description: 'Notes known without a level; present only when no pyramid is known' },
  },
};
/** A record of a batch answer (`GET /api/perfumes?ids=`) */
const batchItem = {
  allOf: [item, {
    type: 'object',
    properties: {
      notes: { ...notes, description: 'With `include=notes`: the notes the perfume\'s own answer (`GET /api/perfumes/{id}`) gives. Absent without `notesPending` when the sources list none' },
      notesPending: { type: 'boolean', description: 'With `include=notes`, present (true) only while the perfume\'s details are still to be read: "no notes yet", not "no notes"' },
    },
  }],
};
/** Beside `data` on a prices answer that is not final yet */
const notYet = {
  incomplete: { type: 'boolean', description: 'Present (true) only when the answer is not final: prices are still to be read, so a missing estimate is not "no price", and an estimate that is there may be the other market\'s for now' },
  retryAfter: { type: 'integer', description: 'With `incomplete`: seconds after which the same request is worth sending again: 30 to 60 while prices are being read, as long as a market rests (minutes to hours), six hours (21600) after a failed reading of a perfume\'s page', example: 30 },
};
const matched = { allOf: [item, { type: 'object', properties: { confidence: { type: 'number', minimum: 0, maximum: 1, example: 0.93 } } }] };
const matchResult = {
  type: 'object',
  properties: {
    match: { ...matched, nullable: true, description: 'Best match, or null when nothing is close enough' },
    alternatives: { type: 'array', items: matched },
    ml: { type: 'number', nullable: true, example: 100, description: 'The bottle size the text names, in millilitres ("100ml", "3.4 FL.OZ." and "10 cl" are all 100), for the `ml` of the prices call. Null when the text names no size, or different ones.' },
  },
};

export const openapiSpec = {
  openapi: '3.0.3',
  info: {
    title: 'Fragrance API',
    version: API_VERSION,
    description: [
      'Find perfumes fast: autocomplete while typing, match messy text (for example a label read from a photo),',
      'and get details with notes, accords, ratings and similar perfumes.',
      '',
      '**Auth:** every `/api` request needs an API key, sent as `X-API-Key: <key>` or `Authorization: Bearer <key>`.',
      'Use **Authorize** to try requests here. Images under `/images` need no key, so they work in `<img>` tags.',
      '',
      '**IDs:** every perfume has a numeric `id`; use it with `/api/perfumes/{id}` and `/images/{id}.webp`.',
      '',
      'Responses use `{ success, data, timestamp }`; errors return `{ success: false, error, timestamp }`.',
    ].join('\n') + '\n' + integrationGuide,
  },
  security: [{ ApiKey: [] }, { Bearer: [] }],
  tags: [
    { name: 'Search', description: 'Autocomplete and matching' },
    { name: 'Perfumes', description: 'Details, brands and rankings' },
    { name: 'Prices', description: 'What online shops ask for a perfume' },
    { name: 'Stats', description: 'How many perfumes there are' },
    { name: 'Images', description: 'Optimised WebP images' },
    { name: 'System', description: 'Service health' },
  ],
  paths: {
    '/api/autocomplete': {
      get: {
        tags: ['Search'],
        summary: 'Suggestions while typing',
        description: 'Prefix and typo tolerant, popular perfumes first, also for perfumes nobody has searched for before. Call it on each keystroke (debounce ~150 ms). When `incomplete` is true, part of the search could not be made just now: an empty list is then not "no such perfume"; send the same request again after `retryAfter` seconds.',
        parameters: [
          { name: 'q', in: 'query', required: true, description: 'Text typed so far', schema: { type: 'string', maxLength: 100, example: 'baccarat ro' } },
          { name: 'limit', in: 'query', schema: { type: 'integer', minimum: 1, maximum: 50, default: 8 } },
          { name: 'brand', in: 'query', description: 'Only perfumes from this brand', schema: { type: 'string', example: 'Creed' } },
        ],
        responses: {
          200: ok({ type: 'array', items: item }, 'Success', {
            incomplete: { type: 'boolean', description: 'Present (true) only when part of the search could not be made just now; the list may lack perfumes that exist' },
            retryAfter: { type: 'integer', description: 'With `incomplete`: seconds after which the same request is worth sending again', example: 30 },
          }),
          ...errors,
        },
      },
    },
    '/api/match': {
      get: {
        tags: ['Search'],
        summary: 'Match free text to a perfume',
        description: 'For noisy text such as a label read from a photo: sizes, packaging words, extra words and small typos are tolerated, and so is a missing or misread house. Returns the best match with a confidence score and alternatives, and the bottle size the text names (`ml`). A house alone gives no match, only alternatives.',
        parameters: [
          { name: 'text', in: 'query', required: true, schema: { type: 'string', maxLength: 500, example: 'CREED AVENTUS eau de parfum 100ml vaporisateur' } },
          { name: 'limit', in: 'query', schema: { type: 'integer', minimum: 1, maximum: 10, default: 5 } },
        ],
        responses: { 200: ok(matchResult), ...errors },
      },
      post: {
        tags: ['Search'],
        summary: 'Match one text, or up to 20 at once',
        description: 'Send `text` for one result, or `texts` (up to 20, e.g. every bottle read from one shelf photo) for an array of results in the same order, each with its `text`.',
        requestBody: {
          required: true,
          content: {
            'application/json': {
              schema: {
                oneOf: [
                  {
                    type: 'object', required: ['text'],
                    properties: {
                      text: { type: 'string', maxLength: 2000, example: 'MAISON FRANCIS KURKDJIAN PARIS BACCARAT ROUGE 540 EXTRAIT DE PARFUM 70 ml' },
                      limit: { type: 'integer', minimum: 1, maximum: 10, default: 5 },
                    },
                  },
                  {
                    type: 'object', required: ['texts'],
                    properties: {
                      texts: { type: 'array', maxItems: 20, items: { type: 'string', maxLength: 2000 }, example: ['CREED AVENTUS 100ml', 'Dior Sauvage EDT'] },
                      limit: { type: 'integer', minimum: 1, maximum: 10, default: 5 },
                    },
                  },
                ],
              },
            },
          },
        },
        responses: { 200: ok({ oneOf: [matchResult, { type: 'array', items: { allOf: [{ type: 'object', properties: { text: { type: 'string' } } }, matchResult] } }] }), ...errors },
      },
    },
    '/api/perfumes': {
      get: {
        tags: ['Perfumes'],
        summary: 'Several perfumes at once',
        description: 'Basic records with image state for up to 50 ids, in the order given; unknown ids are left out. Cheap way to check pending images. With `include=notes`, each perfume also has its notes, the same as its own answer gives, read from what is stored: the answer never waits for a source. A perfume whose details are still to be read has `notesPending: true` and no notes; a few of those are read in the background with each call, and `incomplete` with `retryAfter` says to send the same request again.',
        parameters: [
          { name: 'ids', in: 'query', required: true, schema: { type: 'string', example: '1,2,3' }, description: 'Comma-separated ids (up to 50)' },
          { name: 'include', in: 'query', schema: { type: 'string', enum: ['notes'] }, description: 'What to add to each record: `notes`' },
        ],
        responses: {
          200: ok({ type: 'array', items: batchItem }, 'Success', {
            incomplete: { type: 'boolean', description: 'With `include=notes`, present (true) only when some perfume\'s notes are still to be read (`notesPending`)' },
            retryAfter: { type: 'integer', description: 'With `incomplete`: seconds after which the same request is worth sending again', example: 60 },
          }),
          ...errors,
        },
      },
    },
    '/api/perfumes/{id}': {
      get: {
        tags: ['Perfumes'],
        summary: 'Perfume details',
        parameters: [{ name: 'id', in: 'path', required: true, schema: { type: 'integer', minimum: 1, example: 1 } }],
        responses: { 200: ok({ $ref: '#/components/schemas/PerfumeDetail' }), ...errors },
      },
    },
    '/api/perfumes/{id}/prices': {
      get: {
        tags: ['Prices'],
        summary: 'What a perfume costs',
        description: 'What online shops ask for the perfume, per bottle size, and one `estimate` for the size named with `ml` (when left out: the usual bottle, the commonly sold size nearest 100 ml). A size no shop sells is worked out from the sizes they do sell (`basis: scaled`). The prices are those of one market\'s shops, EU or US: the one that fits the currency asked for (or `market`), and the other when the first has no price for the bottle; `market` in the answer says which. While the first market is still to be read, or its page failed, the answer is `incomplete` and may carry the other market\'s price for now: do not keep that one. Stored prices answer at once and are read again when a week old; a perfume asked about for the first time is read while you wait. When `incomplete` is true the prices could not be read just now: "no price yet", not "no price"; send the same request again after `retryAfter` seconds.',
        parameters: [
          { name: 'id', in: 'path', required: true, schema: { type: 'integer', minimum: 1, example: 12 } },
          { name: 'ml', in: 'query', description: 'The bottle size the estimate is for, in millilitres. Default: the usual bottle (of the sizes most shops sell, the one nearest 100 ml)', schema: { type: 'number', minimum: 0.5, maximum: 2000, example: 100 } },
          { name: 'currency', in: 'query', description: 'Three-letter currency code for every amount (EUR, RON, GBP, ...). It also chooses the market: USD, CAD, MXN and BRL the US shops, any other the EU shops. Left out: the currency of the market named with `market`; with neither, USD from the US shops first', schema: { type: 'string', example: 'EUR' } },
          { name: 'market', in: 'query', description: 'Whose shops to ask first, whatever the currency: `eu` (German and other EU online shops, euro prices with VAT) or `us` (US online shops, dollar prices before sales tax)', schema: { type: 'string', enum: ['eu', 'us'] } },
        ],
        responses: { 200: ok({ $ref: '#/components/schemas/Prices' }, 'Success', notYet), ...errors, 503: { $ref: '#/components/responses/Unavailable' } },
      },
    },
    '/api/prices': {
      post: {
        tags: ['Prices'],
        summary: 'Prices for a whole shelf',
        description: 'Up to 50 perfumes in one call, in the order given; unknown ids are left out. Answered at once from what is stored. A perfume asked about for the first time has `pending: true` and no estimate yet: its prices are read in the background, and `incomplete` with `retryAfter` says to send the same request again.',
        requestBody: {
          required: true,
          content: {
            'application/json': {
              schema: {
                type: 'object', required: ['items'],
                properties: {
                  items: {
                    type: 'array', minItems: 1, maxItems: 50,
                    items: {
                      type: 'object', required: ['id'],
                      properties: {
                        id: { type: 'integer', minimum: 1, example: 12 },
                        ml: { type: 'number', minimum: 0.5, maximum: 2000, example: 100, description: 'The bottle size the estimate is for. Default: the usual bottle' },
                      },
                    },
                  },
                  currency: { type: 'string', example: 'EUR', description: 'Three-letter currency code for every amount; it also chooses the market, as in the single call. Left out: the currency of the market named; with neither, USD' },
                  market: { type: 'string', enum: ['eu', 'us'], description: 'Whose shops to ask first, for the whole shelf' },
                },
              },
            },
          },
        },
        responses: {
          200: ok({
            type: 'array',
            items: { allOf: [{ $ref: '#/components/schemas/Prices' }, { type: 'object', properties: { pending: { type: 'boolean', description: 'Present (true) only while this perfume\'s prices are still to be read' } } }] },
          }, 'Success', notYet),
          ...errors,
          503: { $ref: '#/components/responses/Unavailable' },
        },
      },
    },
    '/api/brands/{name}': {
      get: {
        tags: ['Perfumes'],
        summary: 'Perfumes by brand, most popular first',
        parameters: [
          { name: 'name', in: 'path', required: true, schema: { type: 'string', example: 'Tom Ford' } },
          { name: 'page', in: 'query', schema: { type: 'integer', minimum: 1, default: 1 } },
        ],
        responses: { 200: ok({ type: 'array', items: item }), ...errors },
      },
    },
    '/api/rankings': {
      get: {
        tags: ['Perfumes'],
        summary: 'Top-rated perfumes',
        parameters: [
          { name: 'category', in: 'query', required: true, schema: { type: 'string', enum: ['mens', 'womens', 'unisex'] } },
          { name: 'page', in: 'query', schema: { type: 'integer', minimum: 1, maximum: 100, default: 1 } },
          { name: 'limit', in: 'query', schema: { type: 'integer', minimum: 1, maximum: 100, default: 20 } },
          { name: 'production', in: 'query', schema: { type: 'string', enum: ['in-production', 'discontinued', 'all'], default: 'all' } },
          { name: 'edition', in: 'query', schema: { type: 'string', enum: ['regular', 'limited', 'collectors', 'all'], default: 'all' } },
        ],
        responses: {
          200: ok({ type: 'array', items: { allOf: [{ type: 'object', properties: { rank: { type: 'integer', example: 1 } } }, item] } }),
          ...errors,
        },
      },
    },
    '/api/stats': {
      get: {
        tags: ['Stats'],
        summary: 'How many perfumes there are',
        description: 'The number of perfumes and brands listed, how many come out per year and per day, the perfumes of every release year, and the shares of wearers, notes and countries. Answered at once from counts read once a day; every figure is a lower bound. `catalog` is what this service holds itself.',
        responses: { 200: ok({ $ref: '#/components/schemas/Stats' }), 401: errors[401], 429: errors[429] },
      },
    },
    '/images/{id}.webp': {
      get: {
        tags: ['Images'],
        summary: 'Perfume image, in the size, crop and format you need',
        description: [
          'No API key needed. Start from the URLs the API returns and keep their `v` and `t` parameters.',
          '',
          '`imageTrimmed` is the bottle alone with no empty space; `image` keeps the product photo\'s square framing. Any returned URL also takes `w`, `fit`, `pad` and `bg`, and the extension chooses the format, so one perfume image serves a list, a retina card, an email (`.jpg` on a colour) or a share picture.',
          '',
          'Formats: replace `.webp` (transparent, supported everywhere) by `.avif` (smallest), `.png` (lossless) or `.jpg` (no transparency: on `bg`, white by default).',
          '',
          'Background removal runs in a queue: until it is done the URL ends in `&pending=1` and serves the plain product photo, revalidated on every load so the cut-out appears at the same URL as soon as it is ready. Final images are cached for a day and revalidated cheaply.',
        ].join('\n'),
        security: [],
        parameters: [
          { name: 'id', in: 'path', required: true, schema: { type: 'integer', minimum: 1 } },
          { name: 'size', in: 'query', schema: { type: 'string', enum: ['small', 'large', 'xl'], default: 'small' }, description: 'small = 240 px, large = 720 px, xl = up to 1440 px (never upscaled)' },
          { name: 'w', in: 'query', schema: { type: 'integer', minimum: 1 }, description: 'Width in pixels instead of `size`, rounded up to 96, 160, 240, 320, 480, 640, 720, 960, 1200 or 1440. The image fits a square of that width and is never enlarged. Use it for `srcset`.' },
          { name: 'fit', in: 'query', schema: { type: 'string', enum: ['square', 'trim'], default: 'square' }, description: 'trim = cropped to the bottle, no empty space; square = the product photo\'s framing' },
          { name: 'pad', in: 'query', schema: { type: 'number', minimum: 0, maximum: 25 }, description: 'With fit=trim: a margin around the bottle, in percent of its longer side' },
          { name: 'bg', in: 'query', schema: { type: 'string', pattern: '^([0-9a-fA-F]{3}|[0-9a-fA-F]{6})$' }, example: 'f5f2ec', description: 'Background colour as hex digits instead of transparency' },
        ],
        responses: {
          200: { description: 'Image', content: { 'image/webp': { schema: { type: 'string', format: 'binary' } }, 'image/avif': { schema: { type: 'string', format: 'binary' } }, 'image/png': { schema: { type: 'string', format: 'binary' } }, 'image/jpeg': { schema: { type: 'string', format: 'binary' } } } },
          400: { description: 'A parameter is not valid' },
          404: { description: 'No image' },
          429: { description: 'Too many different images requested at once' },
        },
      },
    },
    '/health': {
      get: {
        tags: ['System'],
        summary: 'Health check',
        security: [],
        responses: { 200: { description: 'Healthy' }, 503: { description: 'Unhealthy' } },
      },
    },
  },
  components: {
    securitySchemes: {
      ApiKey: { type: 'apiKey', in: 'header', name: 'X-API-Key' },
      Bearer: { type: 'http', scheme: 'bearer' },
    },
    responses: {
      BadRequest: { description: 'Invalid parameters', content: { 'application/json': { schema: { $ref: '#/components/schemas/Error' } } } },
      Unauthorized: { description: 'Missing or invalid API key', content: { 'application/json': { schema: { $ref: '#/components/schemas/Error' } } } },
      NotFound: { description: 'Not found', content: { 'application/json': { schema: { $ref: '#/components/schemas/Error' } } } },
      TooManyRequests: { description: 'Rate limit exceeded' },
      Unavailable: { description: 'Cannot be answered right now; try again later', content: { 'application/json': { schema: { $ref: '#/components/schemas/Error' } } } },
    },
    schemas: {
      Error: {
        type: 'object',
        properties: {
          success: { type: 'boolean', example: false },
          code: { type: 'string', enum: ['invalid_request', 'unauthorized', 'forbidden', 'not_found', 'rate_limited', 'upstream_error', 'unavailable', 'internal_error'], example: 'not_found' },
          error: { type: 'string', description: 'Human-readable message' },
          timestamp: { type: 'string', format: 'date-time' },
        },
      },
      Perfume: {
        type: 'object',
        required: ['id', 'name', 'brand'],
        properties: {
          id: { type: 'integer', example: 42 },
          name: { type: 'string', example: 'Baccarat Rouge 540' },
          brand: { type: 'string', example: 'Maison Francis Kurkdjian' },
          variant: { type: 'string', example: 'Extrait de Parfum', description: 'Concentration or edition when several share a name' },
          year: { type: 'integer', example: 2017 },
          gender: { type: 'string', enum: ['male', 'female', 'unisex'] },
          image: { type: 'string', example: 'https://fragrance.alexcretu.com/images/42.webp?v=7&t=1795830000', description: '240 px image URL; use as returned' },
          imageTrimmed: { type: 'string', example: 'https://fragrance.alexcretu.com/images/42.webp?fit=trim&v=7&t=1795830000', description: 'The bottle alone, no empty space around it, to fit 240 px. The simplest image to show: `object-fit: contain` in any box' },
          imageAspect: { type: 'number', example: 0.415, description: 'Width / height of the trimmed image (ready only), to reserve its space in a layout' },
          imageStatus: { type: 'string', enum: ['ready', 'pending', 'none'], description: 'ready = background removed (final); pending = plain photo until processed; none = no image' },
          imageVersion: { type: 'integer', example: 6, description: 'Changes when every image is re-rendered; re-mirror stored copies with an older version' },
          imageBounds: {
            type: 'object', description: 'Opaque area of the cut-out as fractions of the square image (ready only); same framing as the pending photo',
            properties: { x: { type: 'number', example: 0.21 }, y: { type: 'number', example: 0.04 }, w: { type: 'number', example: 0.58 }, h: { type: 'number', example: 0.93 } },
          },
          imageUpdatedAt: { type: 'string', format: 'date-time', description: 'When the final image was rendered (ready only)' },
          rating: { type: 'number', description: 'Average rating, 0-10, over the votes of both data sources', example: 8.2 },
          votes: { type: 'integer', description: 'Number of ratings (both data sources together)', example: 3408 },
        },
      },
      Prices: {
        type: 'object',
        required: ['id', 'currency', 'estimate', 'sizes', 'offers'],
        properties: {
          id: { type: 'integer', example: 12 },
          currency: { type: 'string', nullable: true, example: 'EUR', description: 'The currency of every amount; null only when no price is known and none was asked for' },
          market: { type: 'string', enum: ['eu', 'us'], description: 'Whose shops the prices are from: EU online shops (euros, VAT included) or US online shops (dollars, before sales tax). Absent when no usable price is known' },
          asOf: { type: 'string', format: 'date-time', description: 'When these prices were on the shops\' pages' },
          verified: { type: 'boolean', enum: [false], description: 'Present as false only when the estimate uses agreeing search snippet offers from unread shop pages. Those offers expire after seven days. Absent for estimates from fetched shop records or when no estimate is available' },
          via: { type: 'string', enum: ['list', 'search'], description: 'How the prices were found: `list`, on a list of shops that carry the perfume; `search`, by a web search for a perfume no list carries. The verified flag identifies estimates from snippets about unread pages. Absent when no price is known' },
          listed: { type: 'boolean', description: 'False when the shops have stopped listing the perfume since: the prices are then the last ones seen, on `asOf`. Absent when no usable price is known' },
          converted: { type: 'boolean', enum: [true], description: 'Present as true when amounts were converted with the saved exchange rates' },
          rateDay: { type: 'string', format: 'date', example: '2026-12-01', description: 'The day of the exchange rate; present only when amounts were converted' },
          estimate: {
            type: 'object', nullable: true, required: ['ml', 'price', 'basis'],
            description: 'The one number to show: what the size asked for costs. Null when no shop offers the perfume',
            properties: {
              ml: { type: 'number', example: 100 },
              price: { type: 'number', example: 116.38 },
              basis: { type: 'string', enum: ['shops', 'scaled'], description: 'shops = shops sell this size (price is the middle of theirs); scaled = worked out from the sizes they sell' },
              low: { type: 'number', example: 103.88, description: 'The cheapest shop (basis shops only)' },
              high: { type: 'number', example: 122.41, description: 'The dearest shop (basis shops only)' },
              shops: { type: 'integer', example: 6, description: 'How many shops sell this size (basis shops only)' },
            },
          },
          sizes: {
            type: 'array', description: 'Every size shops sell, smallest first (without a size priced the wrong side of one that more shops list: most likely another product)',
            items: {
              type: 'object', required: ['ml', 'price', 'low', 'high', 'shops'],
              properties: {
                ml: { type: 'number', example: 100 },
                price: { type: 'number', example: 116.38, description: 'The middle of the shops\' prices' },
                low: { type: 'number', example: 103.88 },
                high: { type: 'number', example: 122.41 },
                shops: { type: 'integer', example: 6 },
              },
            },
          },
          offers: {
            type: 'array', description: 'Each shop\'s price per size (its lowest), smallest size first, cheapest first. Testers, refills, gift sets and other editions filed under the perfume are left out',
            items: {
              type: 'object', required: ['shop', 'ml', 'price'],
              properties: { shop: { type: 'string', example: 'douglas.de' }, ml: { type: 'number', example: 100 }, price: { type: 'number', example: 116.38 } },
            },
          },
        },
      },
      Stats: {
        type: 'object',
        required: ['world', 'catalog'],
        properties: {
          world: {
            type: 'object', nullable: true, description: 'Null only before the first reading on a new installation',
            required: ['asOf', 'perfumes', 'brands', 'growth', 'years', 'gender', 'notes', 'perfumers', 'countries'],
            properties: {
              asOf: { type: 'string', format: 'date', example: '2026-11-29', description: 'The day the number of perfumes was read' },
              perfumes: { type: 'integer', example: 240056, description: 'Perfumes listed; every concentration and flanker counts once' },
              brands: { type: 'integer', nullable: true, example: 15071 },
              growth: {
                type: 'object', nullable: true, description: 'The last complete year',
                properties: {
                  year: { type: 'integer', example: 2025 },
                  perfumes: { type: 'integer', example: 13409, description: 'Perfumes released in that year' },
                  perDay: { type: 'number', example: 36.7 },
                },
              },
              years: {
                type: 'array', description: 'Perfumes per release year, newest first',
                items: { type: 'object', properties: { year: { type: 'integer', example: 2026 }, perfumes: { type: 'integer', example: 10337 } } },
              },
              gender: {
                type: 'object', nullable: true, description: 'Who perfumes are made for, as shares between 0 and 1',
                properties: { female: { type: 'number', example: 0.3252 }, male: { type: 'number', example: 0.1491 }, unisex: { type: 'number', example: 0.5257 } },
              },
              notes: {
                type: 'array', description: 'The 100 most frequent notes, most frequent first',
                items: { type: 'object', properties: { name: { type: 'string', example: 'Musk' }, share: { type: 'number', example: 0.3317, description: 'Share of perfumes that list the note' } } },
              },
              perfumers: {
                type: 'array', description: 'The 100 perfumers with the most perfumes',
                items: { type: 'object', properties: { name: { type: 'string', example: 'Alberto Morillas' }, perfumes: { type: 'integer', example: 562 } } },
              },
              countries: {
                type: 'array', description: 'Where the brands are from, largest share first',
                items: { type: 'object', properties: { name: { type: 'string', example: 'France' }, share: { type: 'number', example: 0.1743, description: 'Share of perfumes from brands of that country' } } },
              },
            },
          },
          catalog: {
            type: 'object', description: 'What this service holds itself; grows with every search',
            properties: {
              perfumes: { type: 'integer', example: 4861 },
              brands: { type: 'integer', example: 1240 },
              images: { type: 'integer', example: 4815, description: 'Perfumes with a finished image' },
            },
          },
        },
      },
      PerfumeDetail: {
        allOf: [
          { $ref: '#/components/schemas/Perfume' },
          {
            type: 'object',
            properties: {
              imageLarge: { type: 'string', example: 'https://fragrance.alexcretu.com/images/42.webp?size=large&v=7&t=1795830000', description: '720 px' },
              imageXl: { type: 'string', example: 'https://fragrance.alexcretu.com/images/42.webp?size=xl&v=7&t=1795830000', description: 'Up to 1440 px (never upscaled beyond the source)' },
              imageTrimmedLarge: { type: 'string', example: 'https://fragrance.alexcretu.com/images/42.webp?fit=trim&size=large&v=7&t=1795830000', description: 'The bottle alone, to fit 720 px' },
              imageTrimmedXl: { type: 'string', example: 'https://fragrance.alexcretu.com/images/42.webp?fit=trim&size=xl&v=7&t=1795830000', description: 'The bottle alone, up to 1440 px (never upscaled beyond the source)' },
              description: { type: 'string' },
              perfumer: { type: 'string', example: 'Francis Kurkdjian' },
              notes,
              accords: { type: 'array', items: { type: 'string' }, example: ['Sweet', 'Woody', 'Spicy'] },
              longevity: { type: 'number', description: '0-10' },
              sillage: { type: 'number', description: '0-10' },
              bottle: { type: 'number', description: 'Bottle design rating, 0-10' },
              value: { type: 'number', description: 'Value for money, 0-10' },
              rank: { type: 'object', properties: { position: { type: 'integer' }, category: { type: 'string' } } },
              status: { type: 'string', enum: ['in-production', 'discontinued'] },
              similar: {
                type: 'array',
                items: { allOf: [{ $ref: '#/components/schemas/Perfume' }, { type: 'object', properties: { similarity: { type: 'number', minimum: 0, maximum: 1 } } }] },
              },
            },
          },
        ],
      },
    },
  },
};
