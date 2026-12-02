# Compare matcher answers

Build the baseline and proposed revisions with `npm run build -- --outDir <build-folder>` in their respective checkouts. Keep the two build folders outside the repository so lint does not scan their generated declarations.

Run the comparison from a checkout with `npm ci` complete. Supply the catalog JSONL snapshot, an array of autocomplete query strings, and the page measurement JSON with its `offers` array.

```sh
NODE_PATH="$PWD/node_modules" node tools/measure-matcher.cjs \
  <catalog.jsonl> <queries.json> <pages.json> \
  <baseline-build-folder> <proposed-build-folder> <output-folder>
```

The tool imports every catalog entry into a disposable SQLite database and uses `catalog.candidates` for both matchers. It makes no network requests. Standard output contains every case whose first answer changes. The output folder holds all answers and a summary. `beforeWrong` and `afterWrong` count cases whose expected entry is not first. `regressions` counts previously correct first answers that become wrong. `worsenedRank` also counts expected entries that move down while already below first place.

Label cases use each name with and without its house, plus its catalog variant. Trailing release years are omitted because labels do not print them. Shop forms add `100 ml` and abbreviate concentrations. Entries with no variant get both `edp` and `edt` probes. These probes test name identity. They do not establish which concentrations the product actually has. Distinct entries can have identical labels, so the script reports remaining ambiguity as a self-ranking failure.

An optional final argument selects `labels`, `autocomplete`, or `shops` for a focused rerun. The default runs all three lists.

Autocomplete uses the `autocomplete` mode. Bound shop records use the `match` mode and retain their claimed perfume for review. The script adds the house when the record name does not contain all its words. Those lists have no automatic correctness verdict. Inspect every changed answer against the text and the catalog.

# Validate web prices

[Price-search validation](price-search-validation.md) documents the snippet and record replays, cost limits, connection checks and regression mutation probes. Both replays use saved evidence and the real catalog matcher without contacting shops or the gateway.
