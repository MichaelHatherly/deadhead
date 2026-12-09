# deadhead

deadhead is a Rust rewrite of [Dendro.jl](https://github.com/MichaelHatherly/Dendro.jl), a cheap,
automatic gate for generated code. deadhead parses each file with tree-sitter, measures
every function, and flags the ones worth a second look: the function that grew long, the
catch that swallows, the block copied between files.
It never builds or runs the code, so it works on a half-finished branch and across a
dozen languages from one set of metric definitions. It does not decide that code is wrong. It
decides where a reviewer should look.

The port ships as a single static binary. It embeds LuaJIT for user-written rules, and serves
an editor over LSP and an agent over MCP.

Install it with `uv tool install deadhead`, `pipx install deadhead` or
`cargo install --locked deadhead`. The [book](docs/book/src/index.md) covers the rest.

Licensed under the MIT license; see `LICENSE`.
