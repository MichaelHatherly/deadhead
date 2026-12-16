# Testing

CI runs four gates, and a change should pass all of them locally before it is pushed:

- `cargo fmt --all --check`;
- `cargo xtask docs`, which builds this book with `mdbook`;
- `cargo clippy --workspace --all-targets -- -D warnings`;
- `cargo nextest run --workspace`.

No crate has doctests, so nextest runs every test there is. Install it once with
`cargo install cargo-nextest --locked`.

## Running the suite

Each crate links its integration tests as one binary, `tests/it/main.rs`, with one module per
file and the shared helpers in `tests/it/support`. One binary per crate keeps the link step
short. `crates/deadhead-testkit` holds the helpers that the tests and benches of several crates
share. It is unpublished, and each crate takes it as a dev-dependency only. A test's name starts with its module, so a filter picks out a file or a single test:

```bash
cargo nextest run -p deadhead-grammars -E 'test(/^cohesion::/)'
cargo nextest run -p deadhead docs::book_commands_run
```

`.config/nextest.toml` runs four tests at a time, so the suite leaves a laptop usable while it
runs. Each test runs in its own process, so a cache held in a `static` saves work only within
one test. `crates/deadhead-testkit/src/queries.rs` caches compiled queries that way.

The dev profile builds dependencies at `opt-level = 3`. Nearly every test runs tree-sitter's
query compiler and a parser, and many run LuaJIT; unoptimised, the suite took four times as
long. A dependency bump costs an optimised rebuild of about two minutes. An edit to a
workspace crate still rebuilds in seconds.

Tests that scan large corpora are `#[ignore]`d and run on request:

```bash
cargo nextest run --workspace --run-ignored only
```

## The dogfood gate

deadhead checks its own source. `crates/deadhead-cli/tests/it/dogfood.rs` runs
`deadhead check --check` over every crate's `src` and `xtask` as one
corpus, and fails on any finding in the error floor: every high-band scalar and every flag
that no `deadhead-ignore` accepts. The floor ignores percentiles, so the result does not move
with the size or quality of the rest of the corpus. Tests and fixtures are left out, since
many of them are bad on purpose.

When a change trips it, fix the code: extract the duplicate, split the long function, delete
the dead definition. Some shapes are deliberate, such as one accessor per field or one
forwarder per trait method. Accept those with a [directive](../how-to/suppression.md) on the
line above the site, and give the reason a reviewer would accept:

```rust
// deadhead-ignore: duplicate -- builder setters, one per optional field
pub fn with_scopes(mut self, scopes: impl Into<Cow<'static, str>>) -> Self {
```

A clone finding needs a directive at every one of its sites, since each copy is its own
edit. Never suppress a whole file to pass the gate.

The gate runs with the rest of the suite. Run it alone with
`cargo nextest run -p deadhead dogfood`. On failure it prints the report `deadhead check` would.

## The corpus snapshot

`xtask/corpus-snapshot.tsv` records how many findings of each metric deadhead reports on each
of the seventeen bench corpora under `$DEADHEAD_CORPORA`, with every rule on, and the commit
each corpus was read at. A refactor should leave every count where it was:

```bash
cargo xtask snapshot
```

The command builds the release binary, scans each corpus, and prints every count that moved. It exits
non-zero on any move, including a corpus checked out at a different commit. A change that
moves findings on purpose runs `cargo xtask snapshot --update` and commits the new file with
the change, so the diff shows which counts it moved. CI does not run it, since the corpora
live outside the repository.
