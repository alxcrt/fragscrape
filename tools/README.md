# Development tools

Run Rust tests with `cargo test --locked` and module benchmarks with
`cargo bench --locked --bench <name>`. Fixture contents in `tests/golden` are
versioned, so these checks run without the previous service.

The [end-to-end harness](e2e/README.md) compares API responses, stored rows, CPU use,
memory and latency under the same workload. Scripts in `golden` and `bench` use the
same TypeScript checkout when regenerating comparison data. Set `ORACLE` or prepare
the default sibling checkout described there.

The TypeScript matcher and price-search diagnostic scripts are available on the
last TypeScript revision named in the harness guide.
