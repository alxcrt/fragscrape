# How fragscrape is built

fragscrape is one executable: an HTTP service over one SQLite file. It answers search,
match, detail and price questions about perfumes from what it has stored, reads what it has
not stored from its sources at a careful pace, and makes background-removed bottle images.

## One thread for the logic

Everything that decides something runs on a single thread (`src/rt.rs`): a tokio
current-thread runtime with a local task set. The rules that pace the sources (a budget per
window, one request at a time, a pause after a refusal, joining a reading that is already
under way) are check-then-act sequences; on one thread they need no locks and cannot race.
State lives in thread-locals. The service spends its time waiting for sources and for
SQLite, not computing, so one thread is also the fastest arrangement: no synchronization,
no contention, a small and steady memory footprint.

What does compute leaves that thread:

- Image work (decoding, resizing, compositing, encoding, sealing glass) runs on tokio's
  blocking pool through `rt::blocking`, as pure functions over owned buffers. The service
  sizes the pool to the available CPUs, up to four workers, to bound concurrent buffers.
- The background-removal model runs in a child process of the same executable, at low
  priority, which exits when it has been idle: its memory (gigabytes for the largest model)
  is held only while images are being made.

## The parts

- `src/http`: the server (hyper), routing, what every answer gets (security headers, rate
  limits, the envelope for errors).
- `src/api`: validation and the routes; `src/api_docs`: the OpenAPI document and guide.
- `src/catalog`: the catalog store and everything that fills it (sources, search and
  matching, prices, images). `service` ties them together for the routes.
- `src/scrapers`, `src/html.rs`: reading the first source's pages.
- `src/pixels`: image decoding, resizing and encoding.
- `src/net.rs`: requests to the web that are not source pages; `catalog/upstream.rs`: source
  pages, asked for with curl because the sources tell clients apart by how they connect.
- `src/database.rs`: the one SQLite connection (WAL, statements prepared once).
- `src/js.rs`: the string and number semantics the rules were written against.
