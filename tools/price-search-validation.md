# Price-search validation, 2 December 2026

The goal is to price perfumes without shop-list bottle prices. Fetched shop records take precedence. When no record supplies an offer, code can extract labelled fallback offers from the search tool's own snippets for unread pages.

## Rules

The gateway nominates addresses through a `{ pages }` schema. It never supplies offer amounts. The service retains the search tool's title and snippet separately for each returned address. Only nominated addresses that were attempted and could not be read are eligible for fallback. HTTP 404, HTTP 410 and answered pages' record refusals override snippets, including at a redirect's final address. HTTP 200 without supported records also refuses fallback.

A snippet must have a matching result title and pass the record path's house, perfume and own-bottle checks on its title and address. Explicit unavailability, tester, refill, sample, decant and other non-bottle product words refuse it. Amounts must have the market's currency marker immediately beside them. Parsing reuses the earlier `amountOf`, `priceIn`, `UNAVAILABLE`, `NOT_THE_PRICE` and per-measure patterns. It excludes former, recommended, crossed-out, shipping and per-measure prices. Each amount must have a uniquely nearest adjacent size token, with no intervening size or amount. Ambiguous snippets yield nothing. Sizes below `BOTTLE_ML` yield no offers.

A retailer counts once per size. Country domains with the same registrable label count together. Domains sharing a shop product ID also count together. Valid GTIN-8, GTIN-12, GTIN-13 and GTIN-14 tokens never join retailers. Conflicting quotes remove that retailer for that size. The largest group containing at least two retailers and satisfying `highest <= 1.15 * lowest` supplies the offers. Equal-sized groups choose the cheaper group deterministically. Comparison uses integer cents without rounding the permitted spread upward.

Record paths retain product and ancestor conditions, offer validity intervals and the selected price specification's intervals. Explicit non-new conditions, past `priceValidUntil` or `validThrough`, and future `validFrom` refuse the path. Unsupported dates remain unresolved. Disqualified paths are removed before current prices are compared for conflicts. Date-only expiry includes the whole UTC day.

`undici` 7.30.2 is a direct, exact dependency. It was already installed transitively through Cheerio. Its maintained `Agent` and typed `fetch` accept a dispatcher that binds DNS checks to connection creation. The agent's only lookup resolves all addresses, rejects the whole answer if any address is non-public, and returns those same addresses to the socket. TLS retains the original hostname. Each redirect uses that agent. There is no separate preflight resolution. The client decodes the header charset, then the meta charset, or UTF-8 by default.

The reader uses `PriceCheck/1.0` and robots token `PriceCheck`. It honours robots, follows at most three checked redirects, reads at most three pages concurrently and spaces requests to one host by at least two seconds or its longer crawl delay. HTTP 403 and HTTP 429 rest that host for a day. Each reading has a 15-second deadline and a 6 MiB body cap. Robots answers are cached for a day. Failed or still-pending reads do not create a cache entry. The reader uses no browser or wall bypass.

## Cost and limits

The application budget counts discovery calls, including failures. It allows six per ten minutes, twenty per hour and sixty per day. Each has a 90-second limit and no SDK retry. The SDK loop also has a four-step stop condition. The prompt asks for at most two searches, and the search tool requests at most ten results and 600 tokens per page.

Those requests do not impose a hard bound on searches that the provider executes inside one request. A completed call's log records its search count and token usage even when tool output fails or model output is invalid. If no response arrives before failure or timeout, both are logged as `null`, because provider usage is unknown. A timeout does not establish that the provider spent nothing or stopped its own work.

The largest saved call, `live/run1/00.wire.json`, made nine searches. Its normalized usage reports 174,590 input tokens and 798 output tokens, or 175,388 total. These are counts from a saved response, not a fresh measurement of the new prompt. There was no live gateway or shop request in this fix round.

## Saved snippets

Run after `npm run build`.

```sh
node tools/replay-search-snippets.cjs \
  <run-directory> <catalog.jsonl> tools/search-page-readings-run1.json \
  <new-scratch-directory> > snippets.jsonl
```

The replay uses all six saved gateway responses from `live/run1` and the real catalog matcher. All saved model answers contain only `pages`. The replay reads amounts directly from saved tool snippets. There are no hypothetical or manually extracted offer tuples. `search-page-readings-run1.json` contains only the 43 nominated addresses and their later plain-client readability diagnosis from `build/diagnose-run1-fetch.txt`. A diagnosis is historical page state, not a new fetch.

| Perfume | Searches | Nominated pages | Unread pages | Kept snippet offers |
| --- | ---: | ---: | ---: | ---: |
| Armani Code Profumo | 9 | 6 | 1 | 0 |
| La Nuit de L'Homme Bleu Electrique | 7 | 6 | 3 | 0 |
| Gray Ash | 5 | 7 | 0 | 0 |
| Bleu de Chanel Eau de Parfum | 6 | 12 | 12 | 2 |
| N°06 Elegantly Tokyo | 5 | 12 | 12 | 0 |
| APOM Homme | 4 | 0 | 0 | 0 |

Bleu de Chanel keeps 100 ml at EUR 148 from chanel.com and EUR 159 from sephora.fr. Its median is EUR 153.50. Chanel country domains and repeated variants count once. The EUR 70.86 and EUR 83.20 quotes for 50 ml are more than 15% apart, so the former median-band rule's 50 ml result no longer qualifies. The 100 ml ICI quote is EUR 118.40 and falls outside the kept group. No pair qualifies for 150 ml.

The unread Armani snippet has no bottle price. Bleu Electrique has no pair of eligible retailers. Gray Ash's pages answered with record refusals or were gone. Zara's nominated pages all belong to one retailer. APOM Homme has no nominated page. The JSONL output includes each address's original snippets and identity refusals for inspection.

## Saved records

```sh
TMPDIR=<scratch-directory> node tools/replay-web-offers.cjs \
  <saved-page-data-directory> <catalog.jsonl> > records.jsonl
```

The corpus contains 273 shop or house trial offers for 20 perfumes. The current reader binds 103 trial sizes, compared with 108 in the earlier reader. With `origin/main`'s matcher fix included, 71 trial rows have an accepted offer at their stated size. Deduplication by final address and size produces 81 offers for 18 perfumes. There are 82 original-address paths and 78 shop-size combinations. These count different things and must not be interchanged.

Earlier results with the old matcher were 68 accepted trial sizes, 78 deduplicated offers and 17 priced perfumes. The added Armani Code Profumo records account for the difference after the matcher merge. Removing Open Graph, listing items and aggregate amounts had lost seven bindings; ignoring aggregate amounts on recommendations had resolved two previously ambiguous pages. These figures describe saved records. They do not measure current shop availability, purchase restrictions, authenticity or US coverage. Lush Chelsea Morning and Zara Elegantly Tokyo remain unpriced on this record corpus. Bleu de Chanel was measured separately through the snippet replay.

## Regression and mutation checks

`tests/catalog/webSnippets.test.ts` covers size-as-price errors, swapped sizes, USD amounts in EUR results, review counts, former prices beside sale prices, unavailable stock, non-bottle products, unit prices, snippets without money, country domains, shared valid GTINs, retailer conflicts and the exact spread boundary. `webProducts.test.ts` covers inherited conditions, specification expiry, future validity and invalid-path filtering. `webPages.test.ts` checks the actual dispatcher against a local server, declared charsets and a server that never answers. The no-network test guard remains active.

Run the mutation probes on a copy of the current source and tests. The supplied scratch directory must be new and outside the repository. The copy shares installed dependencies. It makes no shop or gateway requests.

```sh
node tools/check-price-search-mutations.cjs <new-scratch-directory>
```

The script first requires clean baseline tests. It then changes one rule at a time, runs the affected tests, restores the copied source and reports whether assertions failed. Compilation errors and killed processes do not count as successful detection. Each mutation has its own log. The ten review probes cover the bottle floor, two-retailer requirement, all DNS answers, robots status handling, refusal precedence, gone and answered final addresses, 6to4 IPv6, failed robots caching and the real HTTP timeout. Further probes cover currency, title identity, GTIN independence, retailer labels, price spread, product condition, specification validity, future offers and filtering before conflict detection.

## Remaining limits

Provider-side search count and token expenditure have no strict per-call application cap. The prompt and page-token request reduce requested work but cannot guarantee its cost. Timeout logs cannot recover usage the provider never returned. Live validation of the changed prompt is deliberately outside this offline round.

Retailer grouping follows the specified label and product-ID rules. It does not prove corporate independence for every brand or subsidiary. Record offers still display a hostname while snippet offers display a registrable domain. The in-memory host scheduling map has no eviction and can grow with distinct hosts over the service lifetime. These review notes are unchanged because the requested fixes concern price evidence, agreement and connection validation. The call budget limits growth rate, not total size.
