# The end-to-end harness: old and new service under the same conditions

This is the proof that the rewritten service answers as the TypeScript one does, and the
measure of how much faster and lighter it is. It starts a service from a command line,
gives it a seeded database and a stand-in for everything it asks outside itself, sends it a
fixed script of requests, and records the answers; it does the same for the other service
and compares. **Which service is started is the only thing that differs between two runs.**

Node 22 is only needed for comparison with the previous service. Prepare its checkout
from the last TypeScript revision and point the harness at it.

```sh
git worktree add --detach ../fragscrape-typescript b2f1f39992355eb12d1dbea301c83863eb9ce3de
(cd ../fragscrape-typescript && npm ci && npm run build)
cargo build --release --locked
```

The sibling directory is the default. Set `ORACLE` (or use `--oracle DIR` with the
individual scripts) to use another checkout. The harness uses the oracle's
`better-sqlite3` and `sharp`. All replay traffic stays local.

## In one command

```sh
tools/e2e/run.sh old          # seed, check the stand-in, record the old service twice and compare, measure
tools/e2e/run.sh new          # record the new service, compare with the old, measure, compare the numbers
tools/e2e/run.sh all
```

Results land in `tools/e2e/out/` (not in Git): `old.json`, `new.json`, `diff.txt`,
`measure-old.json`/`.md` and `measure-old-ram.json`/`.md` (the database on disk and in memory), the
same for `new`, `compare.md` and `compare-ram.md`. Settings are environment
variables, listed at the top of `run.sh`. `run.sh old` takes about 25 minutes
(two recordings of 4 minutes, two measurements of 6 to 8), `run.sh new` about 20; run them
in the background.

## The pieces

| script | what it does |
|---|---|
| `seed.cjs --perfumes N --seed S --out file.db` | A database in the service's schema that looks like production: N catalog rows, stored pages for a share, offers in both markets with history, exchange rates, lists, the sources' counts, a few hundred cut-outs and photos, a queue. Written through the TypeScript's own store functions from what its own parsers read off the stand-in's pages. The same arguments give the same bytes (`file.db.json` holds the SHA-256). 100,000 rows take about half a minute. |
| `verify-stub.cjs --db file.db` | Puts every kind of page the stand-in serves through the oracle's parsers and compares with the world the seed describes; then asks the running stand-in with curl (the service's arguments) and Node's fetch, and checks that a host outside the five is refused and reported. |
| `make-script.cjs --db file.db --out requests.json` | The fixed script: 36 scenarios, about 1270 requests, made from the same world. The same database gives the same script. |
| `record.cjs --db file.db --script requests.json --out answers.json [--service NAME\|FILE]` | Records a service's answers to the whole script. Per scenario: a fresh copy of the database, its own stand-in, a fresh start of the service. `--scenario a,b`, `--jobs N`, `--keep`. |
| `diff.cjs old.json new.json` | Prints every difference between two recordings. What is not compared as it stands is listed at the top of the file and counted in its last line. `--images pixels` for services whose encoders differ, `--accept FILE` for differences that are wanted. |
| `show.cjs answers.json [--scenario NAME] [--step N]` | A recording at a glance, or one answer in full. |
| `measure.cjs --db file.db --out measure.json [--service ...] [--storage disk\|ram]` | Start time, memory (the service and each child), CPU time, and throughput and latency per endpoint group at 1, 8 and 64 connections. Writes JSON and a Markdown table. |
| `compare.cjs old.json new.json` | Old, new and new/old for every measured row. |
| `replay.cjs --base http://127.0.0.1:PORT --script requests.json --out answers.json` | The plain replayer, against a service started by hand (it resets nothing; see the file). |
| `stub-source.cjs --db file.db` | The stand-in by itself, with a control port, for trying things by hand. |
| `jail.cjs <command>` | Runs a command in a network that has the loopback alone (`jail.cjs bash`). |
| `../../examples/e2e_load.rs` | The load generator of `measure.cjs`: standard library only, built with `rustc` on first use. |

`lib/world.cjs` is the made-up world everything is derived from (houses, perfumes, what is
stored and what is not), `lib/pages.cjs` its pages as the sources would serve them,
`lib/stub.cjs` the stand-in and its gate, `lib/harness.cjs` the jail, the database of a
run and how a service is started, `lib/replay.cjs` how answers are written down,
`lib/loads.cjs` the request lists of the measurements.

## Plugging in the new service

A service is a small JSON file (`services/typescript.json`, `services/rust.json`) or a
command line:

```sh
node tools/e2e/record.cjs  ... --service rust                       # services/rust.json: {repo}/target/release/fragscrape
node tools/e2e/record.cjs  ... --service my-build.json              # { "name", "command": [...], "env": {...} }
node tools/e2e/measure.cjs ... --service-cmd "/path/to/fragscrape"  # --service-name rust-lto
```

`{repo}`, `{oracle}` and `{node}` are filled in. The service is started in an empty
directory of its own (its working directory: logs go there, no `.env` is found there) with
exactly this environment and nothing inherited but `PATH`:

| variable | value | must be honoured because |
|---|---|---|
| `PORT`, `DATABASE_PATH` | a free port, the run's copy of the database | |
| `API_KEYS` | `e2e-harness-key-0123456789abcdef` (made up) | every `/api` request sends it as `X-API-Key` |
| `RATE_LIMIT_WINDOW_MS`, `RATE_LIMIT_MAX_REQUESTS` | `60000`, `1000000` (a scenario sets 5; `measure.cjs` sets 10^9) | the limit is tested, and must be out of the way otherwise |
| `NODE_ENV=production`, `TZ=UTC`, `LANG=C.UTF-8`, `HOME`, `TMPDIR`, `LOG_LEVEL=info`, `LOG_DIR` | the run's directory | nothing is written outside it |
| `BG_MODEL_DIR` | a directory that does not exist | no model: cut-outs stay pending, photos are served as they are; the queue rests 60 s after the first try |
| `SECOND_SOURCE=false` | | switches off the enrichment timer and the name search |
| `HTTPS_PROXY`, `https_proxy`, `HTTP_PROXY`, `http_proxy`, `ALL_PROXY`, `all_proxy` | `http://127.0.0.1:<gate>` | every request to a source goes through the gate: **curl must be started with the service's environment** (it reads these itself), and the HTTP client that downloads photos must use them |
| `NO_PROXY`, `no_proxy` | empty | |
| `CURL_CA_BUNDLE`, `SSL_CERT_FILE`, `NODE_EXTRA_CA_CERTS` | the run's certificate authority | curl reads the first; **the HTTP client must trust `SSL_CERT_FILE`** (a client with built-in roots only cannot be tested) |
| `NODE_USE_ENV_PROXY=1` | | makes Node's `fetch` follow the proxy variables (the TypeScript's photo downloads) |
| `OFFERS_EU_PROXY` | `http://127.0.0.1:<second gate>` | the EU market: what comes through it sees the first source as from the EU |

Not set, so the defaults apply: `SCRAPER_BASE_URL` (the service asks the real host names;
the gate takes them), `PUBLIC_URL` (addresses of images follow the request's `Host`),
`TRUST_PROXY`, `AI_GATEWAY_API_KEY` (no web price search), `REQUIRE_API_KEY`.

Whether the Rust crate's two ways out follow this environment is checked without a
service: `cargo build --example e2e_probe`, then
`node tools/e2e/verify-stub.cjs --db out/seed.db --rust-probe target/debug/examples/e2e_probe`
asks the stand-in for a page with the crate's curl (`catalog::upstream::transport`), through
the EU proxy too, and for a photo with its HTTP client (`net::send`), once as it is and once
told to reach public addresses alone. All four reach the stand-in with this environment and
nothing else (the foundation as of 3171adf); run it again when either way out changes.

Beyond the environment, the harness expects of a service:

- `GET /health` answers 200 once it can serve (start time is measured to that moment);
- `SIGTERM` ends it within 10 s (its exit status is recorded and compared: the old one exits 0);
- it opens the database file it is given, in the old service's schema, and leaves it a
  valid database of that schema (the rows per table after each scenario are compared);
- with a trusted proxy, the image limits count per `CF-Connecting-IP` (`measure.cjs`
  uses it to render more than 600 new images a minute).

## What stands in for the sources

The service is not changed and not told a different address. Its environment sends
everything through an HTTP proxy on this machine, the gate, which hands five host names to
a local TLS server whose certificate is signed by an authority made for the run:

| asked for | by | in a run |
|---|---|---|
| `www.parfumo.com` (search, rankings, houses, perfume pages, offers, counts) | curl | stood in: pages built so that the service's parsers read exactly the world of the seed |
| `www.parfumo.com` through `OFFERS_EU_PROXY` | curl | stood in: the same pages, offers from EU shops in euros |
| `media.parfumo.com` (photos) | HTTP client | stood in: JPEGs of drawn bottles |
| `www.fragrantica.com` (house listings, perfume pages) | curl | stood in |
| `fimgs.net` (the second source's photos) | HTTP client | stood in |
| `www.ecb.europa.eu` (exchange rates) | curl | stood in |
| the second source's enrichment timer and its name search (a hosted index) | | **switched off** by `SECOND_SOURCE=false` |
| the web price search (an AI gateway) | | **switched off**: no `AI_GATEWAY_API_KEY` |

A scenario can make the stand-in fail: `refuse` (403), `tooMany` (429), `botCheck` (the
"Just a moment" page), `error` (500), `errorPage` (200 with an error page), `empty`,
`notFound`, `reset` (connection dropped), `hang` (never answered), a delay, or a proxy
that is out (`gate`).

## Nothing leaves the machine

Two layers, and every tool fails if either sees an attempt:

1. **The gate.** A CONNECT to any host but the five, to any port but 443, or any plain
   request through the proxy is answered 403 and written down (exit status 3).
2. **The jail.** `record.cjs`, `measure.cjs`, `verify-stub.cjs` and `stub-source.cjs` run
   themselves again inside a user and network namespace that has the loopback interface and
   nothing else (`unshare`, no privileges needed), with a route that makes every address
   this machine and listeners on ports 53, 80 and 443: a request that went around the proxy
   has no interface to leave through, lands there, and is written down (a name looked up,
   or a connection; exit status 3). `--no-jail` leaves this layer out, and says so.

A recording's `meta` says whether it was jailed and lists every attempt (`leaks`); the
last line `record.cjs` prints says the same.

## How the old service is kept apart from its checkout

It is started as `node <oracle>/dist/index.js` with the working directory set to the run's
own empty directory. The TypeScript reads `.env` and writes `logs/` relative to the working
directory, so the oracle's `.env` is never read and nothing is written into the oracle; the
environment is the table above and nothing else. `seed.cjs` and `verify-stub.cjs` load the
oracle's compiled modules into their own process the same way (an empty working directory,
the service's settings removed from the environment, the logger replaced).

## What makes two recordings equal

A request's answer depends on the database, on the time, and on what was asked of the
sources before (the service keeps a pace towards each source and stores what it reads).
So:

- **Each scenario starts from the same state**: a fresh copy of the seeded database whose
  "freshness" times are moved to the moment of the run (a page read two hours before the
  seed's moment was read two hours ago), a new stand-in, a new start of the service.
- **Requests go one after another**, and what the service does behind an answer is over
  before the next request. After each answer the recorder waits until the service is seen
  to be at rest from outside (every thread of it and of its children asleep, and no child
  it does not have at rest: a curl reading a page is one), and until the sources have been
  asked nothing for 3.6 s (longer than the longest pause the service keeps between two
  requests to one source: a service that waits for its pace is asleep, but has asked
  something less than that pause ago). What was asked of the sources is part of each
  step's record. A request refused with 400, 401 or 429 is not waited on.
- **The first request waits for the service's own start-up work** (the TypeScript looks
  through its stored cut-outs, then downloads the photos of the first queued image). The
  recorder waits for the first request to a source, at most 20 s (`--start-wait SECONDS`),
  and stops waiting once the service has been at rest for 2 s on end: one that asks
  nothing when it starts costs 2 s, not 20. The difference shows in the comparison ("asked
  of the sources at the start").
- **A scenario ends within 52 s of the start.** At 60 s the TypeScript retries image work
  and looks at the sources' counts; the pace windows are 60 s and longer. Inside the limit
  what is counted is a function of the requests alone. A scenario that takes longer (a busy
  machine) is recorded again by itself, up to twice, and fails if it is still late; the
  long scenarios are cut in two for that reason (`make-script.cjs`, CUTS). One scenario
  (`counts`) runs to 90 s on purpose, to see the timer.

What `diff.cjs` does not compare as it stands is the list at the top of `diff.cjs`
(timestamps, uptime, times moved with the database, countdowns, the hash tags of JSON
answers); each is checked in another way where it can be, and counted in the summary line.

### Old against new

```sh
node tools/e2e/diff.cjs out/old.json out/new.json --images pixels --accept tools/e2e/api-v3-differences.json
```

Images of two encoders do not have the same bytes: `--images pixels` compares format, size
and a 16x16 thumbnail of the pixels instead (`shape`: format and size only). A difference
that is wanted goes into a file for `--accept`, with its reason:

```json
[{ "scenario": "validation-search", "step": "match by POST: not JSON", "what": "status", "why": "400 instead of the old 500" }]
```

(`*` in a pattern matches any text. `old: null` or `new: null` means the value is absent.) Accepted differences are printed apart; anything else fails.

## The measurements

`measure.cjs` starts the service `--starts` times (time to the first 200 on `/health`),
lets the last one rest and reads its memory, runs each group of endpoints at 1, 8 and 64
connections (`--duration` seconds after `--warmup`), and reads memory again. The sources
rest for the whole run (the database says "refused a moment ago"), so no request needs one
and every answer comes from the database: what is timed is the service. Each run's row says
how many requests went to a source all the same, and the results name them: no answer of
the load waits for one, a few come from the service's work in the background (the
TypeScript takes an image from its queue about once a minute and downloads its photos; with
no model to cut it out, it stops there).

A run measures a fixed stretch of time: the answers that arrive in it. Requests still
unanswered at its end are not waited for but counted ("unfinished"); the service goes on
working through them, so the next run starts only once it is at rest again (no CPU time
used, nothing written, `/health` answered at once), and how long that took is in the row.
With 64 connections on an endpoint that takes a second, most requests are unfinished and the
latencies are those of the few that made it: read such a row by its requests per second.
The CPU time per request is counted until the service is at rest again and set against every
request it was given, so the work on the unfinished ones is in it.

`--storage ram` puts the run's database in `/dev/shm`. This matters: the TypeScript commits
a row of its image queue for every request that shows a perfume whose cut-out is not made
yet, and on a disk that commit is most of such a request's time. Measure both: `disk` is
what a deployment sees, `ram` is the service's own work. The cost of a small commit on the
storage used is measured and printed with the results.

The numbers of a shared machine are a smoke test. Measured twice in a row on this one, the
same service differed by up to a factor of two in requests per second and latency, row by
row, while its CPU time per request stayed within about a tenth: on a busy machine compare
by that column. For a baseline, run `old` and `new` back to back on a quiet machine with
`DURATION=10` or more.
