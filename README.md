# Fragrance API

A small HTTP API for perfume data: search while typing, match a label read from a photo,
details, prices per bottle size, rankings, counts, and bottle images with the background
removed. It keeps its own catalog in SQLite, which grows with every lookup, and reads two
public fragrance sites only for what it does not hold yet.

Built with Rust, SQLite and ONNX Runtime.

## Running it

Install the Rust toolchain from `rust-toolchain.toml`, a C/C++ toolchain, CMake, NASM,
Perl, pkg-config and a current `curl`. Cargo builds the image codecs and links the CPU
ONNX Runtime.

```bash
cp .env.example .env    # set API_KEYS
cargo run --release --locked
cargo test --locked
```

## Docker / server deployment

The repository includes a `Dockerfile` (Rust on Debian 13) and a `compose.yaml` for running
the API as a hardened, read-only container with a persistent `/app/data` volume.

```bash
API_KEYS="$(openssl rand -hex 32)" docker compose up -d --build
```

Settings (environment variables):

| Variable | Description | Default |
|----------|-------------|---------|
| `API_KEYS` | Comma-separated keys accepted on every `/api/*` request, sent as `X-API-Key: <key>` or `Authorization: Bearer <key>`. Each key must be at least 16 characters. When unset, the API is open. | _(none)_ |
| `REQUIRE_API_KEY` | Refuse to start when `API_KEYS` is empty | `false` (`true` in Docker) |
| `PORT` | Port the server listens on | `3000` |
| `DATABASE_PATH` | SQLite database file | `./data/fragscrape.db` |
| `TRUST_PROXY` | Trusted proxy hops or networks so rate limiting sees the real client IP behind a reverse proxy (`false`, `true`, a hop count, or a subnet list) | off (`1` in Docker) |
| `PUBLIC_URL` | Base URL used for image links in responses | request host |
| `RATE_LIMIT_WINDOW_MS` / `RATE_LIMIT_MAX_REQUESTS` | Requests allowed per client in a time window | `900000` / `100` |
| `LOG_LEVEL` / `LOG_CONSOLE_LEVEL` | Log level of the log files / of the console in production | `info` / `warn` (`info` in Docker) |
| `LOG_FILE_MAX_SIZE_MB` / `LOG_FILE_MAX_FILES` | Size of a log file and how many are kept | `5` / `5` |
| `FRAGSCRAPE_BIND` | Compose host binding for port 3000 | `100.84.38.28:13300` |
| `BG_MODEL` | Background removal model: `bria` (BRIA RMBG-2.0 at full precision, CC BY-NC 4.0, about 9 GB of memory per image at its peak, best on clear glass), `isnet` (ISNet general-use, Apache-2.0, ~1.5 GB, ~2 s) or `birefnet` | `bria` |
| `BG_MODEL_DIR` / `BG_MODEL_THREADS` | Model folder and CPU threads for background removal | `/app/models` / `2` (`4` in `compose.yaml`) |
| `OFFERS_HOME_MARKET` | The market whose shops this server is shown when it asks for prices by itself: `us` or `eu`. It depends on where the server stands | `us` |
| `OFFERS_EU_PROXY`, `OFFERS_US_PROXY` | An HTTP proxy in another market (`http://host:port`) that its shops' prices are asked through, so that they are known beside the home market's. It carries the connection only (CONNECT to the one host); requests through it have their own, slower pace, and a proxy that cannot be reached is tried again by itself. Not for the home market | none: the home market only |
| `AI_GATEWAY_API_KEY` | A key for the Vercel AI Gateway. With it, a perfume no shop list carries is looked for on the web (at most 60 gateway calls a day), and fetched product records supply its prices (`via: "search"`). If no record supplies an offer, agreeing snippet offers from unread pages may answer with `verified: false` for seven days. For the running service only: keep it out of the image build | none: no such search |
| `PRICE_SEARCH_MODEL` | The gateway model that nominates product pages from search results, as `provider/model` | `google/gemini-3.7-flash` |
| `SECOND_SOURCE` | `false` turns off the second data source: the background cross-check (links, details, photo upgrades) and the lookup of new perfumes by name; stored data keeps being served | on |
| `NAME_SEARCH` | `false` turns off only the lookup of new perfumes by name at the second source | on |

## Endpoints

A fast, source-neutral API backed by a local SQLite catalog that grows with every lookup:

| Endpoint | Purpose |
|---|---|
| `GET /api/autocomplete?q=` | Suggestions while typing (prefix and typo tolerant, popular first) |
| `GET/POST /api/match` | Best match for noisy text, e.g. a label read from a photo, with confidence, and the bottle size the text names |
| `GET /api/perfumes/{id}` | Details: notes, accords, ratings, perfumer, similar perfumes |
| `GET /api/brands/{name}` | Perfumes by brand |
| `GET /api/rankings?category=` | Top-rated perfumes |
| `GET /api/perfumes?ids=` | Up to 50 perfumes at once, with image state, and their notes with `include=notes` |
| `GET /api/stats` | How many perfumes and brands there are, per year, with shares of notes, wearers and countries |
| `GET /api/perfumes/{id}/prices` | What online shops ask for a perfume, per bottle size, with one estimate for the size named |
| `POST /api/prices` | The same for up to 50 perfumes at once (a shelf) |
| `GET /api/changes?since=&limit=` | Cursor-based feed of catalog records, details and pictures updated since the last read |
| `GET /images/{id}.webp?size=small\|large\|xl` | Optimised WebP images (public, cached) |

Answers come from the local catalog first; only missing data is fetched live, then stored. Details
and lists are served from storage and refreshed in the background when old. Requests to the two sites
are paced by a budget per site, shared by everything the service does.

Images are served from this API as WebP (240 px and 720 px). White studio backgrounds are removed with an
AI segmentation model (ONNX Runtime, CPU) in a persistent queue (SQLite), run by a separate worker process at
the lowest CPU priority so API requests are never slowed down. Images people view go first, then images
prefetched for results. Requests never wait: until an image is processed, its URL ends in `&pending=1` and
serves the plain product photo; afterwards the API returns the final URL. `/health` reports `imageQueue`.
Image URLs carry a version (`?v=`) that changes with the pipeline.

A few bottles come out wrong whatever the model does (clear or white glass on a white background). For
those, a cut-out that someone has looked at can be pinned with `/app/fragscrape` inside the container; the pipeline then
leaves it alone until it is unpinned:

```bash
fragscrape pin file <id> [origin] < cutout.png   # any picture with transparency
fragscrape pin second <id>...                     # the second data source's own cut-out
fragscrape pin list
fragscrape pin unpin <id>...                      # back to the pipeline's cut-out
```

The pipeline cuts out one of the two sources' photos. The second one is used only when it shows the same
lone bottle as the first, on a studio background, and is clearly sharper or less washed out. When the two
photos show different things (a travel spray, a box, another edition) and the rule keeps the wrong one,
choose by hand after looking at both; the pipeline then renders that photo and keeps the choice:

```bash
fragscrape pin photo <id> first|second            # this source's photo, from now on
fragscrape pin photo <id> auto                    # back to the rule
```

`GET /health` stays unauthenticated for container health checks. Interactive API docs (Swagger UI) are at `/docs`, and the OpenAPI spec at `/openapi.json`; both are public, but requests made from the docs page still need a key (**Authorize**).

```bash
curl -H "X-API-Key: $KEY" "https://your-host/api/autocomplete?q=Aventus&limit=5"
```

## Integration guide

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
- **Notes for a whole list in one call**: `GET /api/perfumes?ids=…&include=notes` (up to 50)
  gives each perfume its notes, the same as `GET /api/perfumes/{id}` gives, from what is
  stored, at once. A perfume whose details have not been read yet has `notesPending: true`
  and no notes ("no notes yet", not "no notes"); a few are read in the background with
  each call, and the answer then carries `incomplete: true` with `retryAfter` (60 s): send
  the same request again then. Use it instead of one details call per perfume whenever many
  perfumes' notes are needed at once.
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
  sizes they do sell (183 estimates on saved shop lists: half were within 11%
  of the listed price, four in five within 24%). Show every price as "about".
- `estimate` is `null` when neither market nor a search of the web can give a usable price for
  the size: show no money figure for it. The perfume may be unavailable, its shop quotes may
  conflict, or the pages found could not be read. A collection total can say "9 of 10 bottles priced".
- **Two markets.** Prices are those of one market's shops: **`eu`**, German and other EU
  online shops (euros, VAT included, up to 18 shops for a perfume), or **`us`**, US
  online shops (dollars, before sales tax). The market follows the currency you ask
  for: `USD` (also `CAD`, `MXN`, `BRL`) means the US shops, any other currency the EU
  shops. `market=eu` or `market=us` chooses it yourself. When the first market's shops
  have no price for the bottle, the other market's answer. `market` in the answer says
  whose shops the numbers are from: say so in your app when it is not the one you
  expected ("US shop price"), and ask again another day.
- `priceMarkets` in `/health` says how each market can be asked just now: `open`, or
  `resting` (not for the moment: answers that need a new reading from it are
  `incomplete` until it is back, which is tried by itself). Prices already stored are
  answered regardless. `priceQueue` is how many readings wait.
- A perfume no shop list carries is searched in the background. Its answer says `via: "search"`; shop-list prices say `via: "list"`. Fetched product records must identify the bottle, its orderable stock and a current price. Explicit non-new conditions and expired or future prices are refused.
- When records in the preferred currency supply no offer, code may read size, price and currency from unread pages' search snippets. A house's own shop counts alone. Each of its country storefronts is an offer of its own (`shop` names it, as `lush.com/de`) at the price it asks; the size's price is their middle, as for any shops. Other snippets need two independent retailers within 15%, compared after conversion. Such estimates say `verified: false`, including when scaled or converted, and expire after seven days. Show them as unverified. Answered pages' refusals take precedence.
- Web offers prefer the market's currency. Without it, currencies in the saved ECB table count. Stored offers keep their currency. Answers convert them and report `converted: true` and `rateDay`. Ambiguous currency signs need a country domain or an adjacent currency code. Without saved rates, only the market's currency counts.
- The first answer is `incomplete` with `retryAfter` while a search can run within ten minutes. Retry then. Otherwise "no price" is final for now. Fetched records refresh after a month. Unread pages preserve prices within their lifetime and retry later. `priceSearch` in `/health` reports whether searches are `open` or `resting`.
- Gateway calls cost money. Limits are six calls per ten minutes, twenty per hour and sixty per day, with 90 seconds per call. The request asks for at most two searches and 600 tokens per result page. Provider-side searches have no hard count or token cap. The largest measured call made nine searches and used about 175,000 tokens. Offline evidence and fetch rules are in [the price-search notes](https://github.com/alxcrt/fragscrape/blob/feat/price-search/tools/price-search-validation.md).
- The two are never mixed in one figure, and a converted price of one is not the price
  in the other. Measured on 64 bottle sizes of 28 perfumes sold in both,
  at a fixed comparison rate of 1 EUR = 1.09 USD: the US price
  is between 0.54 and 2.18 times the EU price. Designer perfumes cost far more in the
  US list, some niche ones far less.
- `currency=EUR` (or `RON`, `GBP`; about 30 currencies) gives every amount in that
  currency. Amounts from shops that ask in another one are converted at the European
  Central Bank's reference rate of `rateDay`; `rateDay` is absent when nothing was
  converted. With neither `currency` nor `market`, the answer is as it was before
  2.10: from the shops this service sees from where it stands first, which are the US
  shops, and in their currency, dollars. A perfume only EU shops sell is then given
  in dollars too, converted.
- `sizes` lists every size shops sell (a ready size picker), `offers` each shop's price
  per size, and `asOf` when those prices were on the shops' pages. Samples and travel
  sizes from shop lists are sizes too. Web offers start at 15 ml; a smaller size can
  still be estimated from bottles. Name the bottle's own `ml`.
- What is filed under a perfume and is not its bottle is left out where the shop's
  page address says so: a tester, a refill, a gift set, a deodorant; another edition
  (an "Intense" beside it) when other shops' pages for the perfume do without the
  word; an eau de toilette under the parfum of the same name, and the other way
  round. A shop whose page address says nothing is taken at its word. A size priced
  the wrong side of a size that more shops list (a 150 ml refill for less than the
  100 ml bottle) is most likely another product too: it is left out of `sizes`, and
  its offer stays in `offers`. A size above five times the estimate from the other
  sizes is also left out of `sizes`, so a mislabeled bottle does not price a sample.
  When a shop gives several distinct prices for one size, the offers whose shop page
  names the perfume count and the others are another product. When the pages cannot tell,
  none of that shop's prices for the size counts; the shop still counts as selling it when
  the usual bottle is chosen. This can reduce the shop count or leave a size without a
  direct quote. The price then comes from the remaining sizes, or is `null` when none
  can price it.
- **`listed: false`** means the shops have stopped listing the perfume since: the
  numbers are then the last ones seen, on `asOf`. Show them as "last sold for about".
  A perfume that goes out of production keeps its last shop price this way. Shops of
  the other market that list it today come before such a last price.
- **A whole shelf in one call:** `POST /api/prices` with
  `{ "items": [{ "id": 12, "ml": 100 }, { "id": 5 }], "currency": "EUR" }` (up to 50).
  It answers at once from what is stored. A perfume asked about for the first time has
  `pending: true` and no estimate yet; `incomplete: true` with `retryAfter` beside
  `data` says to send the same request again. A new shelf fills in over some minutes:
  first each perfume's own market, then the other market for those without a price,
  so expect two or three rounds. `market` in the body applies to the whole shelf.
- The single call reads a new perfume's prices while you wait, usually in about a
  second. When that cannot be done just now it answers `incomplete: true` with
  `retryAfter` too: "no price yet", not "no price".
- **`incomplete` also means "this may be the other market's price".** A price from the
  second market is final only once the first market has really been asked. While the
  first is still to be read, or its page failed, the answer is `incomplete`, with the
  second market's price if one is stored (see `market`) and `retryAfter` saying when
  to ask again: half a minute to a minute while it is being read; as long as the
  market rests (minutes after the way to it failed, hours after it refused); six
  hours after a failed reading of the perfume's page. Show such a price as provisional
  if you like; do not keep it as the bottle's. After three failed readings of a
  perfume's page in a row the other market's price is final, and the first market is
  still tried again.
- Prices are read again when a week old, the next time they are asked for. Store the
  estimate with the bottle when it is added ("about what it cost"), and ask again
  whenever you want today's price: a stored answer costs nothing, so asking once a
  week for a whole shelf keeps it current.
- With `currency`, a request answers `unavailable` (503) in the rare case that the
  exchange rates are needed and cannot be read (a shelf as a whole, when one of its
  bottles needs them).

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
The deployed API version is shown in OpenAPI's `info.version` and in `/health`
`apiVersion` field. API 3.0 preserves the successful response fields used by 2.12 clients.

- **3.0.2**: notes, accords and a second photo for perfumes that the second source has and that were said to be missing there: a perfume is looked for again when its entry gains a year, a concentration or another name, and is also found when the first source writes its house in front of its name, or a concentration the second source never writes for that house. Answers have the same shape.
- **3.0.1**: `GET /api/perfumes?ids=…&include=notes` gives the notes that `GET /api/perfumes/{id}` gives also while one of the two sources cannot be asked (and reads ahead from the other then); they were `notesPending` until it could.
- **3.0.0**: The Rust service opens the existing SQLite database in place. Perfume records include `label` and `picture`. Batch answers include `missing` when requested IDs are absent, price answers include `pricingRevision`, and busy responses carry `Retry-After`. The new `/api/changes` route provides a cursor for targeted cache refreshes. Invalid JSON now returns 400 and unsupported methods on known routes return 405.
- **2.12.0**: `GET /api/perfumes?ids=…&include=notes` adds each perfume's notes to the batch answer, the same notes its own answer gives, from what is stored; a perfume whose details are still to be read has `notesPending: true`, and the answer `incomplete` with `retryAfter`. Without `include` the answer is unchanged. Opening a perfume while its details are being read in the background no longer answers 503 when the background's share of requests runs out.
- **2.11.7**: perfumes of the five largest houses (The Dua Brand, Avon, Zara, Victoria's Secret, Bath & Body Works) are now matched with the second source, which confirms and fills their notes, accords and votes and offers a second photo: each house's listing had been too large to read. A perfume first found by search has its photo chosen (and its cut-out made again, if the other photo wins) as soon as its page is found, not a day later. Answers keep their shape.
- **2.11.6**: a perfume opened while its page is already being read (opened on two screens at once, or warmed by a scan or search and then opened) waits for that one reading instead of asking the source a second time. Answers are unchanged.
- **2.11.5**: a snippet price is not read with a size that opens a new section after it (a size list cut short).
- **2.11.4**: snippet prices are read more strictly: a "from" price or a free-delivery threshold is no bottle's price, and a price followed by a list of sizes (the page's selected size, which the text does not name) is not read.
- **2.11.3**: a perfume whose only photo is a data source's "coming soon" graphic answers `imageStatus: "none"` and no image URLs, where 2.11.2 answered `pending` with a URL that found no image. It is looked at again weekly and gets its image once the source has a photo. No fields changed.
- **2.11.2**: a cut-out no longer shows the bottle's box, a second bottle or the room it was photographed in when a studio photo of the bottle alone exists, and a "coming soon" graphic is no longer cut out as if it were a bottle. The affected cut-outs are rendered again in the background over the next hours; their URLs change (`&t=`). No fields changed.
- **2.11.1**: a house's own web shop can price a perfume alone; each of its country storefronts is an offer at the price it asks. Web offers in other currencies use saved ECB rates when the market's currency has no offer.
- **2.11.0**: perfumes without shop-list prices can get background web prices, marked `via: "search"`. Agreeing snippet offers from unread pages say `verified: false` and expire after seven days. Shop-list prices say `via: "list"`. Retry an `incomplete` answer after `retryAfter` seconds. See section 7.
- **2.10.2**: prices exclude a shop's conflicting quotes for one size (unless the
  shop's own pages tell which is the perfume) and sizes far above the other sizes' price
  curve. This corrects sample estimates inflated by bottles labeled as samples, and a
  price taken from another perfume listed by the same shop. Shop lists now use the same photo ownership check as perfume
  pages, including lists with few readable shop addresses. Fields are unchanged.
- **2.10.1**: answers are unchanged. A reading of shop prices that waits in the
  background and fails for a reason of its own no longer holds up the readings
  behind it.
- **2.10.0**: prices come from two markets, EU shops and US shops (section 7). With
  `currency=EUR`, or any currency other than `USD`, `CAD`, `MXN` and `BRL`, the
  numbers are now what EU shops ask, where they used to be US prices converted: expect other figures (the same
  bottle costs between half and twice as much across the two), more shops, and prices
  for perfumes the US shops do not carry. New in a prices answer: `market` (whose
  shops) and `listed` (false: the last prices seen, the shops list it no longer). New
  parameter `market`; `priceMarkets` in `/health`. Testers, refills, gift sets and
  other editions filed under a perfume are left out where the shop's page says what
  they are, and a shop's "74 ml" or "1.6 oz" is the 75 or 50 ml bottle it is. A
  reading that failed is now `incomplete` with a `retryAfter` of up to six hours,
  where it used to be a final "no price"; so `retryAfter` can be hours. An
  `incomplete` answer can now carry the other market's price for the moment: do not
  keep that one. Requests that name neither a currency nor a market still answer in
  dollars, from the US shops first; a perfume that only EU shops sell now has a
  price there too, converted. Ask once more for the prices you stored.
- **2.9.1**: the text of `error` in a refused request (400) is worded differently, and
  a refused `POST /api/match` now names the field that is wrong where it used to say
  only "Invalid input". Status codes and `code` are unchanged: branch on those, not on
  the text. Under the hood, the old endpoints that had been switched off since 2.0 and
  the libraries only they used were removed.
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
  // No estimate means no usable price is known. With `incomplete`, ask again later.
  return { about: data.estimate as { ml: number; price: number; basis: 'shops' | 'scaled' } | null, currency: data.currency as string, pending: incomplete === true };
}
```

## License

MIT

## Disclaimer

This tool is for educational and research purposes only. Always respect website terms of service and robots.txt files.
