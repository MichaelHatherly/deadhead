# deadhead

deadhead measures code-maintainability metrics on tree-sitter syntax trees. It is a cheap,
automatic gate for generated code. deadhead walks the parse tree of each file, computes
per-function metrics, and scores each function two ways: against fixed absolute bands and
against the codebase's own distribution. Point it at a git ref and it scores only the
functions a change touched.

deadhead never builds or runs the code. It reads syntax, so it works on a half-finished
branch, on a file that does not compile, and across a dozen languages from one set of
metric definitions. Every metric is a structural approximation: complexity by counting
branch nodes, not by analysing control flow. Cheap and broad over precise and deep.

deadhead does not decide that code is wrong. It decides where a reviewer should look.

deadhead is a Rust rewrite of [Dendro.jl](https://github.com/MichaelHatherly/Dendro.jl). It
ships as one `deadhead` binary with every grammar compiled in. Beside the scan it runs
[project rules written in Lua](how-to/lua-rule.md), and serves [editors](how-to/editor.md) over
the Language Server Protocol and [coding agents](how-to/coding-agent.md) over the Model
Context Protocol.
[Differences from Dendro.jl](reference/divergences.md) lists every place its output can
differ from the Julia package.

## Install

deadhead ships as one binary for macOS, Linux and Windows. Install it from PyPI, which needs
no Rust toolchain:

```sh
uv tool install deadhead
```

`pipx install deadhead` and `pip install deadhead` work as well. With a Rust toolchain,
install it from crates.io instead:

```sh
cargo install --locked deadhead
```

Each [GitHub release](https://github.com/MichaelHatherly/deadhead/releases) also attaches
archives holding the binary. To build it from a checkout of the repository:

```sh
cargo install --locked --path crates/deadhead-cli
```

Check that it runs:

```console
$ deadhead --version
deadhead 0.1.0
```

## Usage

`deadhead check` is the scan. Point it at a folder or a file.

```console,excerpt
$ deadhead check examples/functions
examples/functions/complexity.py:1  shipping_band  cyclomatic 13 (warn)
examples/functions/complexity.py:29  first_fragile  nesting_depth 6 (high)
examples/functions/complexity.py:41  can_ship  parameter_count 6 (warn)
```

Each line starts with a site and the function there, then the metric and its value. Two
scores close it: the absolute band (`ok`, `warn` or `high`) and the corpus percentile, which
a scan adds once it holds 20 functions in a language to rank a metric against.
Several paths scan as one corpus, so the baseline and duplicate detection span all of them.

Three more questions use the same scan:

```console
$ deadhead check --check src
$ deadhead check --base HEAD src
$ deadhead check --check --since origin/main src
```

`--check` keeps only the error-severity findings and exits 1 when any remain, so a clean
codebase passes. `--base` reports only the findings on lines a change touched.
`--since` is the ratchet: it fails only on what the change introduced.
[How to gate CI on deadhead](how-to/gating.md) puts them together.

## Where to read next

New here, [Your first scan](tutorials/first-scan.md) runs one and reads the report line
by line.

To get something done:

- [How to gate CI on deadhead](how-to/gating.md) covers the error floor, the ratchet, and
  the GitHub Actions setup.
- [How to suppress a finding](how-to/suppression.md) covers the inline directives and
  path ignores.

To look something up:

- [Command line](reference/cli.md) documents every subcommand, flag and environment
  variable.
- [Configuration file](reference/configuration.md) documents the `.deadhead.toml` cascade
  and every key it takes.
- [Findings JSON schema](reference/json-schema.md) documents `--format json`.
