# Fragscrape API

A web scraping API for perfume and fragrance data from Parfumo, built with TypeScript, Express, and optional Decodo rotating residential proxies. Features saved queries with progress tracking, tagging, collection management, and Parfumo account integration.

## Features

- **Saved Queries & Progress Tracking**: Save search queries, review results one by one, pick up where you left off
- **Collection Management**: Tag perfumes ("want to try", "own", "tested", "pass"), add notes and interest ratings
- **Parfumo Account Integration**: Log in to Parfumo via browser handoff, manage collection/wishlist, submit ratings
- **Bidirectional Sync**: Push local tags to Parfumo collections, pull Parfumo data locally
- **Optional Proxy Support**: Decodo rotating residential proxies via `DECODO_PROXY_URL` — works without a proxy using direct connections
- **Data Caching**: SQLite database for caching perfume details and search results
- **Tag-Based Cleanup**: Delete perfumes you've tagged "pass" - no automatic expiry
- **Rate Limiting**: Configurable rate limiting to respect target websites
- **RESTful API**: Clean API endpoints for search, detail, queries, tags, and collections

## Prerequisites

- Node.js v18+ and npm
- Chrome/Chromium (bundled with Puppeteer, or set `BROWSER_EXECUTABLE_PATH`)
- (Optional) Decodo account with residential proxy access

## Installation

### From npm

```bash
npm install fragscrape
```

### From source

```bash
git clone https://github.com/HurleySk/fragscrape.git
cd fragscrape
npm install
```

Create environment file:
```bash
cp .env.example .env
```

Optionally set your Decodo proxy URL in `.env` (scraping works without it via direct connections):
```env
# Optional — omit to use direct connections
DECODO_PROXY_URL=http://user-USERNAME-country-us:PASSWORD@gate.decodo.com:7000
```

Get proxy credentials from your [Decodo dashboard](https://dashboard.decodo.com) under residential proxy settings.

## Usage

### Development Mode

```bash
npm run dev
```

### Production Build

```bash
npm run build
npm start
```

### Quick Start

```bash
# Search for perfumes
curl "http://localhost:3000/api/search?q=Aventus&limit=10"

# Save a search query
curl -X POST http://localhost:3000/api/queries \
  -H "Content-Type: application/json" \
  -d '{"query": "oud rose", "name": "Summer research"}'

# List saved queries with progress
curl http://localhost:3000/api/queries

# Get next unreviewed item
curl http://localhost:3000/api/queries/1/next

# Mark item as reviewed
curl -X PATCH http://localhost:3000/api/queries/1/items/3 \
  -H "Content-Type: application/json" \
  -d '{"reviewed": true}'

# Tag a perfume
curl -X POST http://localhost:3000/api/perfumes/5/tags \
  -H "Content-Type: application/json" \
  -d '{"tag": "want to try"}'

# Set notes and interest
curl -X PUT http://localhost:3000/api/perfumes/5/user-data \
  -H "Content-Type: application/json" \
  -d '{"notes": "Smoky, leathery. Try in winter.", "interest": 4}'

# View your wishlist
curl "http://localhost:3000/api/collection?tag=want+to+try"

# See all tags with counts
curl http://localhost:3000/api/tags

# Cleanup perfumes tagged 'pass'
curl -X DELETE http://localhost:3000/api/cleanup
```

### Parfumo Account Integration

Fragscrape can manage your Parfumo collection directly. A visible Chrome browser is used for authentication and all Parfumo actions (Parfumo detects and blocks headless browsers). The browser stays running in the background after login.

```bash
# 1. Log in to Parfumo (opens a visible browser window - log in manually)
curl -X POST http://localhost:3000/api/auth/login

# 2. Check session status
curl http://localhost:3000/api/auth/status

# 3. Add a perfume to your Parfumo wishlist
curl -X POST http://localhost:3000/api/parfumo/collection \
  -H "Content-Type: application/json" \
  -d '{"perfumeId": 5, "category": "wishlist"}'

# 4. Remove from collection
curl -X DELETE http://localhost:3000/api/parfumo/collection \
  -H "Content-Type: application/json" \
  -d '{"perfumeId": 5, "category": "wishlist"}'

# 5. Submit a rating
curl -X PUT http://localhost:3000/api/parfumo/rating \
  -H "Content-Type: application/json" \
  -d '{"perfumeId": 5, "scent": 8.5, "longevity": 7}'

# 6. Read your rating
curl http://localhost:3000/api/parfumo/rating/5

# 7. Push all local tags to Parfumo collections
curl -X POST http://localhost:3000/api/sync/push \
  -H "Content-Type: application/json" \
  -d '{"scope": "all"}'

# 8. Preview what would sync
curl http://localhost:3000/api/sync/diff
```

**Collection categories:**

| Category | Parfumo Label | data-type |
|----------|---------------|-----------|
| `i_have` | I have | 1 |
| `i_had` | I had | 2 |
| `wishlist` | Wish List | 3 |
| `tested` | Tested | 5 |

## API Endpoints

### Search & Perfume Data

| Method | Endpoint | Description |
|--------|----------|-------------|
| GET | `/api/search?q={query}&limit=20&cache=true` | Search perfumes |
| GET | `/api/perfume/{brand}/{name}?year=2020&cache=true` | Get perfume details |
| POST | `/api/perfume/by-url?cache=true` | Get perfume by URL |
| GET | `/api/brand/{brand}?page=1` | Get perfumes by brand |

### Rankings

| Method | Endpoint | Description |
|--------|----------|-------------|
| GET | `/api/rankings?category=mens&page=1&limit=20` | Get ranked fragrances by category |

**Parameters:**

| Param | Values | Default | Description |
|-------|--------|---------|-------------|
| `category` | `mens`, `womens`, `unisex` | _(required)_ | Gender category |
| `page` | 1-100 | 1 | Page number |
| `limit` | 1-100 | 20 | Max results per page |
| `production` | `in-production`, `discontinued`, `all` | `all` | Filter by production status |
| `edition` | `regular`, `limited`, `collectors`, `all` | `all` | Filter by edition type |

### Saved Queries

| Method | Endpoint | Description |
|--------|----------|-------------|
| POST | `/api/queries` | Save a query and snapshot results |
| GET | `/api/queries` | List saved queries with progress stats |
| GET | `/api/queries/:id` | Get query with all items and their data |
| PATCH | `/api/queries/:id` | Update query name |
| DELETE | `/api/queries/:id` | Delete a saved query |
| POST | `/api/queries/:id/refresh` | Re-run search, sync results |

### Query Progress

| Method | Endpoint | Description |
|--------|----------|-------------|
| PATCH | `/api/queries/:id/items/:itemId` | Mark item reviewed/skipped |
| GET | `/api/queries/:id/next` | Get next unreviewed item |

### Tags

| Method | Endpoint | Description |
|--------|----------|-------------|
| POST | `/api/perfumes/:id/tags` | Add a tag to a perfume |
| DELETE | `/api/perfumes/:id/tags/:tag` | Remove a tag |
| GET | `/api/perfumes/:id/tags` | List tags on a perfume |
| GET | `/api/tags` | List all tags with counts |

### User Data

| Method | Endpoint | Description |
|--------|----------|-------------|
| PUT | `/api/perfumes/:id/user-data` | Set notes and/or interest (1-5) |
| GET | `/api/perfumes/:id/user-data` | Get notes and interest |
| DELETE | `/api/perfumes/:id/user-data` | Clear user data |

### Collection & Cleanup

| Method | Endpoint | Description |
|--------|----------|-------------|
| GET | `/api/collection?tag={tag}` | Get perfumes by tag (wishlist, collection) |
| DELETE | `/api/cleanup` | Delete all perfumes tagged "pass" |

### Authentication

| Method | Endpoint | Description |
|--------|----------|-------------|
| POST | `/api/auth/login` | Launch browser for Parfumo login |
| GET | `/api/auth/status` | Check session validity |
| POST | `/api/auth/logout` | Logout instructions |

### Parfumo Collection

| Method | Endpoint | Description |
|--------|----------|-------------|
| POST | `/api/parfumo/collection` | Add perfume to Parfumo collection |
| DELETE | `/api/parfumo/collection` | Remove perfume from Parfumo collection |

### Parfumo Ratings

| Method | Endpoint | Description |
|--------|----------|-------------|
| PUT | `/api/parfumo/rating` | Submit/update rating on Parfumo |
| GET | `/api/parfumo/rating/:perfumeId` | Read rating from Parfumo |

### Parfumo Reviews

| Method | Endpoint | Description |
|--------|----------|-------------|
| GET | `/api/parfumo/reviews/:perfumeId` | Read review from Parfumo |
| PUT | `/api/parfumo/reviews` | Create/update review on Parfumo |
| DELETE | `/api/parfumo/reviews/:perfumeId` | Delete review from Parfumo |

### Sync

| Method | Endpoint | Description |
|--------|----------|-------------|
| GET | `/api/sync/diff` | Preview sync changes |
| POST | `/api/sync/push` | Push local data to Parfumo |
| POST | `/api/sync/pull` | Pull Parfumo data locally |

### Cache

| Method | Endpoint | Description |
|--------|----------|-------------|
| DELETE | `/api/cache?type=all` | Clear all cached data |
| DELETE | `/api/cache?type=perfumes` | Clear perfume cache only |
| DELETE | `/api/cache?type=search` | Clear search cache only |
| DELETE | `/api/cache?type=expired` | Clear only expired entries |
| DELETE | `/api/cache/error-pages` | Purge cached error page entries |

### System

| Method | Endpoint | Description |
|--------|----------|-------------|
| GET | `/health` | Health check |
| GET | `/api/proxy/test` | Test proxy connection |

## Default Tags

Tags aligned with Parfumo's collection categories:

| Tag | Purpose | Parfumo Equivalent |
|-----|---------|-------------------|
| `want to try` | Wishlist | Wish List |
| `tested` | Tried but don't own | Tested |
| `own` | In your collection | I have |
| `pass` | Not interested (eligible for cleanup) | - |

Custom tags are supported - use any string.

## Perfume Data Fields

Each perfume response includes:

**Basic Information**: brand, name, year, url, imageUrl, concentration, gender, description

**Fragrance Notes**: top, heart, and base notes arrays (categorized by prominence when Parfumo uses flat note lists)

**Ratings** (with vote counts):
- `rating` / `totalRatings` - Overall scent rating
- `longevity` / `longevityRatingCount` - How long the fragrance lasts
- `sillage` / `sillageRatingCount` - Projection strength
- `bottleRating` / `bottleRatingCount` - Bottle design quality
- `priceValue` / `priceValueRatingCount` - Value for money

**Community**: reviewCount, statementCount, photoCount

**Rankings**: rank, rankCategory

**Status**: productionStatus (`in-production`, `discontinued`, or `unknown`)

**Cache Metadata**: `_cached` (boolean, present only when `cache=true` and data was served from cache - allows callers to skip rate-limiting delays)

**Additional**: perfumer, similarFragrances, scrapedAt

## Configuration

All configuration is done through environment variables:

| Variable | Description | Default |
|----------|-------------|---------|
| `DECODO_PROXY_URL` | Full proxy URL with credentials (optional) | _(direct mode)_ |
| `PORT` | API server port | 3000 |
| `NODE_ENV` | Environment mode | development |
| `DATABASE_PATH` | SQLite database path | ./data/fragscrape.db |
| `CACHE_PERFUME_DURATION_SECONDS` | Freshness window for perfume data | 21600 (6h) |
| `CACHE_SEARCH_DURATION_SECONDS` | Freshness window for search results | 3600 (1h) |
| `LOG_LEVEL` | Logging level (error/warn/info/debug) | info |
| `LOG_FILE_MAX_SIZE_MB` | Max size per log file | 5 |
| `LOG_FILE_MAX_FILES` | Number of rotated log files to keep | 5 |
| `LOG_RETENTION_DAYS` | Keep database request logs for N days | 30 |
| `CLEANUP_INTERVAL_HOURS` | Run automatic cleanup every N hours | 24 |
| `SCRAPER_BASE_URL` | Base URL for Parfumo | https://www.parfumo.com |
| `BROWSER_EXECUTABLE_PATH` | Custom Chrome/Chromium path | (bundled) |
| `RATE_LIMIT_WINDOW_MS` | Rate limit window | 900000 (15m) |
| `RATE_LIMIT_MAX_REQUESTS` | Max requests per window | 100 |
| `PARFUMO_LOGIN_TIMEOUT_MS` | Login flow timeout | 300000 (5 min) |
| `PARFUMO_ACTION_TIMEOUT_MS` | Per-action browser timeout | 30000 (30s) |
| `PARFUMO_SESSION_VERIFY_INTERVAL_MS` | Session revalidation interval | 1800000 (30 min) |

## Architecture Notes

### Browser Session Management

Parfumo detects headless browsers and blocks automated access. Fragscrape uses a **singleton visible Chrome browser** that stays alive between API calls:

1. `POST /api/auth/login` opens a visible browser window for manual login
2. After login, the browser stays running (minimized off-screen)
3. Subsequent API calls (collection, rating, etc.) open new tabs in the same browser
4. The session persists as long as the server process is running
5. If the server restarts, you need to log in again

The browser uses `puppeteer-extra-plugin-stealth` to reduce detection and a persistent Chrome profile (`data/chrome-profile/`) for cookie storage.

## Project Structure

```
fragscrape/
  src/
    api/
      routes/         # perfume, queries, perfumeData, proxy, auth, parfumo*
      middleware/      # errorHandler, validate
      validation/      # schemas, querySchemas, parfumoSchemas
    auth/              # authBrowserClient, parfumoActions
    scrapers/          # Web scraping logic
    proxy/             # Proxy configuration and clients
    database/          # database.ts (SQLite), queries.ts, parfumoDb.ts
    types/             # TypeScript type definitions
    utils/             # Logger, retry, validation, apiResponse
    constants/         # Scraping constants, parfumoSelectors
    config/            # Configuration
  tests/               # Jest test files
  data/                # SQLite database, Chrome profile
```

## Docker / server deployment

The repository includes a `Dockerfile` (Node 22 + system Chromium) and a `compose.yaml`
for running the API as a hardened, read-only container with a persistent `/app/data` volume.

```bash
API_KEYS="$(openssl rand -hex 32)" docker compose up -d --build
```

Server-specific settings:

| Variable | Description | Default (Docker) |
|----------|-------------|------------------|
| `API_KEYS` | Comma-separated keys accepted on every `/api/*` request, sent as `X-API-Key: <key>` or `Authorization: Bearer <key>`. Each key must be at least 16 characters. When unset, the API is open. | _(none)_ |
| `REQUIRE_API_KEY` | Refuse to start when `API_KEYS` is empty | `true` |
| `TRUST_PROXY` | Express `trust proxy` setting so rate limiting sees the real client IP behind a reverse proxy (`false`, `true`, a hop count, or a subnet list) | `1` |
| `PARFUMO_AUTH_ENABLED` | Parfumo account features (login, collection, ratings, reviews, sync push/pull) need a visible browser. Set `false` on headless servers to return `503` for those routes | `false` |
| `LOG_CONSOLE_LEVEL` | Console log level in production | `info` |
| `FRAGSCRAPE_BIND` | Compose host binding for port 3000 | `100.84.38.28:13300` |
| `LEGACY_API` | Keep the original endpoints (search, saved queries, tags, account sync). `false` serves only the simple API | `true` (`false` in `compose.yaml`) |
| `PUBLIC_URL` | Base URL used for image links in responses | request host |
| `BG_MODEL` | Background removal model: `bria` (BRIA RMBG-2.0 quantized to INT8 in the Docker build, CC BY-NC 4.0, ~8 GB RAM, ~8-15 s per image on CPU, best on clear glass), `isnet` (ISNet general-use, Apache-2.0, ~1.5 GB, ~2 s) or `birefnet` | `bria` |
| `SECOND_SOURCE` | `false` turns off the second data source: the background cross-check (links, details, photo upgrades) and the lookup of new perfumes by name; stored data keeps being served | on |
| `NAME_SEARCH` | `false` turns off only the lookup of new perfumes by name at the second source | on |
| `BG_MODEL_DIR` / `BG_MODEL_THREADS` | Model folder and CPU threads for background removal | `/app/models` / `3` |

### Simple API

A fast, source-neutral API backed by a local SQLite catalog that grows with every lookup:

| Endpoint | Purpose |
|---|---|
| `GET /api/autocomplete?q=` | Suggestions while typing (prefix and typo tolerant, popular first) |
| `GET/POST /api/match` | Best match for noisy text, e.g. a label read from a photo, with confidence, and the bottle size the text names |
| `GET /api/perfumes/{id}` | Details: notes, accords, ratings, perfumer, similar perfumes |
| `GET /api/brands/{name}` | Perfumes by brand |
| `GET /api/rankings?category=` | Top-rated perfumes |
| `GET /api/perfumes?ids=` | Up to 50 perfumes at once, with image state |
| `GET /api/stats` | How many perfumes and brands there are, per year, with shares of notes, wearers and countries |
| `GET /api/perfumes/{id}/prices` | What online shops ask for a perfume, per bottle size, with one estimate for the size named |
| `POST /api/prices` | The same for up to 50 perfumes at once (a shelf) |
| `GET /images/{id}.webp?size=small\|large\|xl` | Optimised WebP images (public, cached) |

Answers come from the local catalog first; only missing data is fetched live (plain HTTP, browser fallback),
then stored. Details and lists are served from storage and refreshed in the background when old.

Images are served from this API as WebP (240 px and 720 px). White studio backgrounds are removed with an
AI segmentation model (ONNX Runtime, CPU) in a persistent queue (SQLite), run by a separate worker process at
the lowest CPU priority so API requests are never slowed down. Images people view go first, then images
prefetched for results. Requests never wait: until an image is processed, its URL ends in `&pending=1` and
serves the plain product photo; afterwards the API returns the final URL. `/health` reports `imageQueue`.
Image URLs carry a version (`?v=`) that changes with the pipeline.

A few bottles come out wrong whatever the model does (clear or white glass on a white background). For
those, a cut-out that someone has looked at can be pinned from inside the container; the pipeline then
leaves it alone until it is unpinned:

```bash
node dist/cli/pin.js file <id> [origin] < cutout.png   # any picture with transparency
node dist/cli/pin.js second <id>...                     # the second data source's own cut-out
node dist/cli/pin.js list
node dist/cli/pin.js unpin <id>...                      # back to the pipeline's cut-out
```

`GET /health` stays unauthenticated for container health checks. Interactive API docs (Swagger UI) are at `/docs`, and the OpenAPI spec at `/openapi.json`; both are public, but requests made from the docs page still need a key (**Authorize**).

```bash
curl -H "X-API-Key: $KEY" "https://your-host/api/search?q=Aventus&limit=5"
```

## Integration guide (simple API)

### 1. Keep the key on your server
Call this API from your backend (or a server route / edge function) and forward
results to the browser. Never ship the API key in client-side code. Images under
`/images` are public, so the browser can load them directly.

### 2. Autocomplete
- Start at **2 characters**, debounce **150–200 ms**, request `limit=8`.
- **Cancel stale requests** (e.g. `AbortController`) so an older, slower answer
  never replaces a newer one. Results are usually ~0.1–0.3 s.
- Typos and half-typed names are fine, also for perfumes nobody has searched for
  before: "vantextasy" finds *Vanextasy*. A perfume found this way is a full result
  (it has an `id`, an image and details); see "Picking a result" for what it may lack
  at first.
- **`incomplete: true`** beside `data` means part of the search could not be made just
  now (searches for new perfumes are paced). An empty or short list is then **not**
  "no such perfume": show "still searching" instead of "no match", and send the same
  request again after `retryAfter` seconds. Without `incomplete`, the list is the answer.
- Show `name`, `variant` (e.g. *Extrait de Parfum*, important when names repeat),
  `brand` and `year`, plus the small `image`. Results are ranked: the first is the
  best guess, popular perfumes first. `name` never contains the year; use `year`.
- Build one label the same way everywhere (suggestions, pickers, saved items):
  `name`, then `variant` if present, then `(year)` if present. Either can be missing,
  so never show the year or the variant on its own.
- Narrow to one brand with `brand=`; `limit` goes up to 50.
- Keyboard: arrow keys move, Enter picks the highlighted (default: first) result.

### 3. Picking a result
- Store the numeric `id` **and** a snapshot of `name`, `brand`, `variant`. If an id
  ever returns 404 (catalog reset), re-find it with `/api/match` using the snapshot.
- Load full details with `GET /api/perfumes/{id}` when the user opens or selects it
  (notes, accords, ratings, perfumer, similar perfumes). Repeat calls are instant.
- Details are cross-checked between two independent data sources: what both agree on
  comes first, gaps in one are filled from the other, and `rating` is one average over
  everyone who voted (`votes` is the total). The second check is added in the
  background, so a perfume opened for the first time can gain notes, accords or votes
  on a later call. Refresh details you store from time to time (e.g. weekly).
- A perfume only one source knows is a result like any other, with fewer fields: no
  `rating` in lists until it has been opened, and its details can lack `description`,
  `similar` and the detailed ratings. Treat every field except `id`, `name`, `brand`
  and `imageStatus` as optional, as the schema says.

### 4. Matching text from a photo or label
- Send the raw text you have (OCR output, a pasted name) to `POST /api/match`;
  sizes, packaging words, extra words and small typos are fine.
- `ml` beside the match is the bottle size the text names, in millilitres: "100 ml",
  "3.4 FL.OZ." (an ounce size comes back as the round size it stands for: 100) or
  "10 cl". Pass it as `ml=` to the prices call, so that a scanned bottle is priced for
  its own size. It is `null` when the text names no size, or different ones (a set:
  "100 ml + 10 ml"). The size is printed on the box and under the bottle, rarely on the
  front label: send that text along when you have it.
- Use `confidence`: **≥ 0.9** pick automatically, **0.6–0.9** ask the user to
  confirm (show `alternatives`), **below 0.6 / no match** open autocomplete with the
  text prefilled.
- Send what the label says and nothing else. A label with no house still matches by
  its name, with a `confidence` under 0.85 because other houses may use the same
  name: ask the user to confirm. A house read with a wrong letter or two, a wrong house,
  or initials ("YSL") do not hide the perfume.
- A house alone is never a `match`: `match` is null and `alternatives` lists that
  house's best-known perfumes (at most three of one house) next to perfumes with the
  word in their name. `alternatives` are candidates to choose from and can have a
  low `confidence` (down to 0.3).
- A perfume the catalog does not hold yet is looked up while you wait, by the text and
  by its name, so an unknown label can take a few seconds once; after that it is instant.
- Several bottles (a shelf photo): send `{ "texts": [...] }` (up to 20) in one call;
  results come back in the same order, each with its `text`.

### 5. Images
- **The short way:** show `imageTrimmed` in an `<img>` with
  `object-fit: contain`. It is the bottle alone, cropped to its edges, transparent
  WebP: it fills whatever box you give it, on any background. `imageAspect` is its
  width / height, so a layout can reserve the space before it loads. Details add
  `imageTrimmedLarge` (720 px) and `imageTrimmedXl` (up to 1440 px).
- **Any size, format or framing** from one URL: take a returned image URL and set
  - `w=` a width in pixels (rounded up to 96, 160, 240, 320, 480, 640, 720, 960, 1200
    or 1440; never enlarged), for `srcset`;
  - `fit=trim` for the bottle alone, and `pad=` (0–25) for a margin around it in
    percent of its longer side;
  - `bg=` a colour as hex digits (`bg=f5f2ec`) instead of transparency;
  - the extension for the format: `.webp`, `.avif` (smallest), `.png`, or
    `.jpg` (always on a background; white unless `bg` is set).
  Example, a share image: `/images/42.jpg?fit=trim&w=640&pad=8&bg=f5f2ec`. Keep the
  `v` and `t` parameters of the URL you started from: they make caches pick up a
  new render.
- Read `imageStatus`: **ready** (background removed, final), **pending** (plain
  product photo until processed), **none**. Use the URLs exactly as returned.
- Background removal runs once per image in a queue. Pending images are revalidated
  on every load, so the same URL switches to the cut-out by itself.
- Popular perfumes are processed ahead of time, so most images are **ready** at once.
  A new one takes about 15 seconds, and several added together (a scanned shelf) are
  done one after another: 20 new bottles can take a few minutes. While pending, show
  the plain photo as it is (a clean studio shot, same framing); do not blur it or
  promise "a few seconds". Poll `GET /api/perfumes?ids=…` to swap each one in.
- The sharper of the two sources' photos is used. When a better photo is found for a
  perfume later, its cut-out is rendered again and its URL changes (`&t=`).
- **Mirroring images?** Store the image URL (or `imageUpdatedAt`) with your copy.
  Poll with `GET /api/perfumes?ids=…` (up to 50 per call, e.g. every 1–2 minutes)
  and re-download whenever the URL changes: it changes when an image turns `ready`
  and whenever it is re-rendered (final URLs carry the render time, `&t=`).
- Saved image URLs always show the latest cut-out: a link with the current `&t=` is
  cached for a day, an older or `t`-less link for 5 minutes (ETag revalidation). For
  the freshest image right after a re-render, re-read URLs from the API when you display
  a saved item (e.g. one `GET /api/perfumes?ids=…` call for a whole list).
- The square images: `image` 240 px, `imageLarge` 720 px, `imageXl` up to
  1440 px (never upscaled beyond the source) keep the product photo's framing, with
  empty space around the bottle. Use them when a pending photo must be swapped for its
  cut-out without the bottle moving; `imageBounds` gives the bottle's box in them
  (fractions of the square). For everything else the trimmed images are simpler.
- While an image is pending, the trimmed URL serves the plain photo cropped to the
  product, so the frame changes little when the cut-out arrives.

### 6. How many perfumes there are
- `GET /api/stats` answers at once from counts that are read once a day. `world.perfumes`
  is the number of perfumes listed (every concentration and flanker counts once),
  `world.brands` the number of brands, and `world.asOf` the day they were read. Every
  figure is a lower bound: at least that many are listed. Show them rounded and dated
  ("about 240,000 perfumes, November 2026").
- `world.growth` is the last complete year: the `perfumes` released in it and the same
  `perDay`. `world.years` gives the perfumes of every release year, newest first (a
  decade is a sum of ten of them).
- The sums apps usually want:
  - a collection of *n* perfumes is 1 in `world.perfumes / n` (reads better than a
    tiny percentage);
  - one new perfume a day takes `world.perfumes / 365` years to smell them all;
  - at fewer than `world.growth.perDay` a day, nobody ever catches up.
- `world.gender`, `world.notes` and `world.countries` are shares between 0 and 1: who
  perfumes are made for, how many list a note (the 100 most frequent), and where
  their brand is from. `world.perfumers` counts the perfumes of the 100 perfumers with
  the most. Set them beside the same share in a user's collection ("vanilla is in 25%
  of all perfumes and 60% of yours"); compare names ignoring case.
- `catalog` is what this service holds itself: it grows with every search and is not
  the number of perfumes that exist.
- `world` is `null` only on a new installation, before the first reading; `brands`,
  `growth` and `gender` can be `null`, and the lists empty, while a part of the counts
  could not be read yet.

### 7. What a perfume costs
- `GET /api/perfumes/{id}/prices` gives what online shops ask for the perfume, per bottle
  size. `estimate` is the one number to show: the price of the size you name with
  `ml=` (the collector's bottle). With `ml` left out it is for the usual bottle: of the
  sizes most shops sell, the one nearest 100 ml.
- Always ask for the bottle's own size instead of scaling a price yourself: a bottle
  twice the size costs about one and a half times as much, not twice. `/api/match`
  reads the size from a label's text (`ml` in its answer); `sizes` is the list to choose
  from when the size is not known.
- `estimate.basis` says where the number comes from. **`shops`**: shops sell exactly
  this size; `price` is the middle of their prices, with `low`, `high` and the number of
  `shops`. **`scaled`**: no shop sells this size, and the price is worked out from the
  sizes they do sell (measured on real offers: half of such estimates were within 15%
  of the real price, four in five within 35%). Show every price as "about".
- `estimate` is `null` when no shop offers the perfume: show no money figure for it. In
  a check of 30 perfumes, 9 of the 10 best known had prices, 6 of 10 less known ones
  and 2 of 10 little-known ones (discontinued, rare and very new perfumes are the ones
  without). A collection total can say "9 of 10 bottles priced".
- `sizes` lists every size shops sell (a ready size picker), `offers` each shop's price
  per size, and `asOf` when they were read. Samples and travel sizes are sizes too, so
  a decant can be priced: name its `ml`. A size that a single shop lists at a price out
  of line with the other sizes (cheaper than every shop's smaller bottle, say) is most
  likely another product: it is left out of `sizes`, and its offer stays in `offers`.
- The shops are US online shops and ask in US dollars. `currency=EUR` (or `RON`, `GBP`;
  about 30 currencies) converts every amount at the European Central Bank's reference
  rate of `rateDay`. Shop prices in other countries differ with taxes and discounts:
  one more reason for "about".
- **A whole shelf in one call:** `POST /api/prices` with
  `{ "items": [{ "id": 12, "ml": 100 }, { "id": 5 }], "currency": "EUR" }` (up to 50).
  It answers at once from what is stored. A perfume asked about for the first time has
  `pending: true` and no estimate yet; `incomplete: true` with `retryAfter` beside
  `data` says to send the same request again. A new shelf fills in over some minutes.
- The single call reads a new perfume's prices while you wait, usually in about a
  second. When that cannot be done just now it answers `incomplete: true` with
  `retryAfter` too: "no price yet", not "no price".
- Prices are read again when a week old, the next time they are asked for. Store the
  estimate with the bottle when it is added ("about what it cost"), and ask again
  whenever you want today's price.
- With `currency`, a request answers `unavailable` (503) in the rare case that the
  exchange rates cannot be read; without it, the answer comes in dollars regardless.

### 8. Limits and errors
- Errors are `{ success: false, code, error }` with a stable `code`:
  `invalid_request` (400), `unauthorized` (401), `not_found` (404),
  `rate_limited` (429: back off and retry), `unavailable` (503),
  `upstream_error` / `internal_error`.
- `unavailable` (503) on `GET /api/perfumes/{id}` means this perfume's details are not
  stored yet and neither data source can be asked right now; perfumes opened before keep
  answering. Retry after a few minutes and show what you have meanwhile. When only one
  source can be asked, the answer comes from that one and can lack `description`,
  `similar` or the detailed ratings until the other is back. Searching and matching
  never fail for this reason: they answer from the stored catalog.
- Looking up new perfumes is paced. A large scan (20 texts) can come back with some
  bottles unmatched that a later, smaller request finds: offer a retry for those.
  Autocomplete says so itself: `incomplete: true` with `retryAfter` (see "Autocomplete").
- An image request that starts new work is limited per visitor (300 a minute, far
  above a real page); stored images are never limited.

### 9. Compatibility and changelog
Changes only **add** fields or endpoints; existing ones keep working, so apps don't
need updating for each release. A breaking change would bump the major version
(`info.version` here, `apiVersion` in `/health`) and be announced.

- **2.9.0**: `/api/match` answers with `ml`, the bottle size the text names
  (millilitres; ounces and centilitres are converted), ready for the prices call. It is
  `null` when the text names no size or several. Nothing else changed.
- **2.8.1**: prices, two corrections. With `ml` left out, the estimate is for the
  commonly sold size nearest 100 ml (it could be for the smallest bottle before). A
  size that a single shop lists at a price out of line with the other sizes is left
  out of `sizes` and is no longer answered as that size's price.
- **2.8.0**: prices. `GET /api/perfumes/{id}/prices` gives what online shops ask for a
  perfume per bottle size, with one `estimate` for the size you name (worked out from
  the other sizes when no shop sells that one), in the currency you ask for.
  `POST /api/prices` answers a whole shelf in one call. Nothing else changed.
- **2.7.4**: a perfume that another perfume's page lists without a photo no longer gets
  a second, empty entry in search. A cut-out that was checked and put in by hand stays
  as it is when the pictures are next rendered.
- **2.7.3**: autocomplete offers what the search finds for a typo in a half-typed word
  too ("vantex" for *Vanextasy*): it answered with an empty list until the word was
  typed further.
- **2.7.2**: a house keeps its name. Listing a house's perfumes could file them under
  the house's page address ("maison-tahite") instead of its name ("Maison Tahité").
- **2.7.1**: a few bottles that showed a bite out of a pale or clear part (the liquid, a
  clear cap) are whole again; their cut-outs are rendered again and their URLs change
  (`&t=`). No fields changed.
- **2.7.0**: search finds what is typed. Autocomplete forgives typos and knows
  half-typed names for perfumes the catalog did not hold yet, answers them in a fraction
  of a second, and no longer runs out of look-ups after a few searches (it used to
  answer with an empty list then). New: `incomplete` and `retryAfter` beside `data`
  when part of a search could not be made. Perfumes that only one data source knows
  are results too, with that source's photo and details. `GET /api/brands/{name}` finds
  houses whose page address differs from their name. Nothing was removed.
- **2.6.0**: `GET /api/stats`: how many perfumes and brands there are, how many come
  out per year and per day, the perfumes of every release year, and the shares of
  wearers, notes and countries, with the most prolific perfumers; plus what this
  service holds itself.
- **2.5.1**: perfumes that nobody has rated, described or photographed yet have
  details too (they answered with an error before), and a perfume without a photo of
  its own never gets one of another perfume of the same house.
- **2.5.0**: images without the empty space: `imageTrimmed`, `imageTrimmedLarge`,
  `imageTrimmedXl` and `imageAspect`; any image URL takes `w`, `fit=trim`,
  `pad` and `bg`, and the extensions `.avif`, `.png` and `.jpg` beside
  `.webp`. The URLs and fields there were are unchanged.
- **2.4.2**: details and photos are taken only from a page that is verifiably the
  perfume's own (a data source had begun to answer with other perfumes' data, which
  was stored for 35 perfumes between 28 and 29 November and has been removed); when
  one source cannot be asked, details come from the other alone instead of
  `unavailable`. No fields changed.
- **2.4.1**: bottles with a heavy clear-glass base no longer show a hole in it, and
  pieces of clear glass missing from a cut-out are restored (affected cut-outs are
  rendered again within a few hours of the release; their URLs change, `&t=`). No
  fields changed.
- **2.4.0**: matching reads labels with no house, a misread or wrong house, or
  initials; a house alone no longer returns a `match`, only `alternatives`, which
  are more varied and can have a lower `confidence`; a name that is the same in the
  label's word order wins over the same words in another order; suggestions put a
  perfume with exactly the typed name first and order a house's perfumes by
  popularity; new perfumes are also found by name alone (typing "loren" finds a
  perfume called Loren, not only houses starting with it). No fields changed.
- **2.3.0**: details are cross-checked between two data sources (notes, accords and
  perfumers combined; one `rating` weighted by `votes` from both); the sharper product
  photo of the two is used, with affected cut-outs re-rendered; images for the whole
  catalog are prepared ahead of time; images can be embedded on any site
  (`Cross-Origin-Resource-Policy: cross-origin`); `notes.other` lists notes known
  without a level (only when no pyramid is known); looking up new perfumes is paced, and
  uncached details can answer `unavailable` (503). No perfume fields were removed or
  renamed; `/health` now reports only status, uptime, database, queue length and version.
- **2.2.1**: clear-glass bottles no longer show bites in their walls (affected
  cut-outs re-rendered); final images are no longer cached "forever", so saved links
  pick up re-renders.
- **2.2.0**: final image URLs carry the render time (`&t=`); background removal back
  to full precision (cut-outs re-render in the background, old ones served until then).
- **2.1.0**: `imageStatus`, `imageVersion`, `imageBounds`, `imageUpdatedAt`;
  `GET /api/perfumes?ids=`; `POST /api/match {texts}`; `size=xl`; error `code`;
  names without the year; autocomplete `brand` filter and `limit` up to 50.
- **2.0.0**: simple API (autocomplete, match, details, brands, rankings, images).

### Example (TypeScript, server side)
```ts
const BASE = 'https://fragrance.alexcretu.com';
const headers = { 'X-API-Key': process.env.FRAGRANCE_API_KEY! };

export async function suggest(q: string, signal?: AbortSignal) {
  if (q.trim().length < 2) return { items: [], incomplete: false };
  const res = await fetch(`${BASE}/api/autocomplete?q=${encodeURIComponent(q)}&limit=8`, { headers, signal });
  const { data, incomplete, retryAfter } = await res.json();
  // `incomplete`: not everything could be searched just now. Ask again after `retryAfter` s
  // before telling the user there is no match
  return { items: data as Array<{ id: number; name: string; brand: string; variant?: string; year?: number; imageTrimmed?: string; imageAspect?: number }>, incomplete: incomplete === true, retryAfter: retryAfter as number | undefined };
}

export async function matchLabel(text: string) {
  const res = await fetch(`${BASE}/api/match`, {
    method: 'POST', headers: { ...headers, 'Content-Type': 'application/json' }, body: JSON.stringify({ text }),
  });
  // `ml`: the bottle size the label names, or null. Pass it to priceOf
  const { match, alternatives, ml } = (await res.json()).data;
  if (match?.confidence >= 0.9) return { pick: match, ml };
  if (match) return { confirm: [match, ...alternatives], ml };
  return { search: text };
}

export async function priceOf(id: number, ml?: number, currency = 'EUR') {
  const res = await fetch(`${BASE}/api/perfumes/${id}/prices?currency=${currency}${ml ? `&ml=${ml}` : ''}`, { headers });
  const { data, incomplete } = await res.json();
  // No estimate: no shop offers it. With `incomplete`, it has not been read yet: ask again later
  return { about: data.estimate as { ml: number; price: number; basis: 'shops' | 'scaled' } | null, currency: data.currency as string, pending: incomplete === true };
}
```

## Testing

```bash
npm test
```

## Troubleshooting

### Proxy Connection Failed
1. Check `DECODO_PROXY_URL` in `.env` (omit to use direct connections without a proxy)
2. Test connection: `GET /api/proxy/test` — response includes `proxyEnabled` to confirm whether proxy is active
3. Verify credentials on the [Decodo dashboard](https://dashboard.decodo.com)

### Parfumo Login Issues
- The login browser must be visible (not headless) - Parfumo blocks headless browsers
- If login times out, restart the server and try again
- The browser stays running after login - don't close it manually
- If the server restarts, the session is lost and you need to log in again

### Stale Data
- Perfume data is re-scraped when older than the configured freshness window (default 6 hours)
- To force fresh data, use `?cache=false` on any endpoint

### Cleanup
- Tag unwanted perfumes with "pass": `POST /api/perfumes/:id/tags` with `{"tag": "pass"}`
- Run cleanup: `DELETE /api/cleanup`
- Full database reset: delete `data/fragscrape.db`

## License

MIT

## Disclaimer

This tool is for educational and research purposes only. Always respect website terms of service and robots.txt files.
