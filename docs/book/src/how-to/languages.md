# How to add a language

This guide makes deadhead read a language it does not ship. A project can register one from
its config when a grammar deadhead already compiles parses it. A grammar deadhead does not have
means adding the language to deadhead itself. [Languages and limitations](../reference/languages.md)
lists what ships and what each query captures.

A language is data either way. A query maps the language's node types to deadhead's concepts,
and the metrics read only the concepts. Add a capture to the query when a metric seems to need
a special case for your language.

## Register a language from the config

A `[languages.<name>]` table pairs a grammar deadhead ships with queries of your own. Starlark,
the language of Bazel build files, parses with the Python grammar:

```toml,file=.deadhead.toml
[languages.starlark]
grammar    = "python"
queries    = "queries"
extensions = ["bzl", "star"]
```

`queries` names a directory holding `<name>.scm`, and optionally `<name>.scopes.scm` and
`<name>.imports.scm`, resolved against the config file's directory. `grammar` defaults to the
table's name. `extensions` lists the file types the language claims, with or without a leading
dot.

Write `starlark.scm` with a capture for each concept the language has. Start from the shipped
query for the grammar, here `crates/deadhead-grammars/queries/python.scm`, and keep what applies:

```text,file=queries/starlark.scm
(function_definition) @function
(function_definition name: (identifier) @def_name)

[(if_statement) (elif_clause) (for_statement) (conditional_expression)] @decision
(elif_clause) @continuation
[(if_statement) (for_statement)] @nesting
["and" "or"] @short_circuit

(parameters) @parameter
(parameters (identifier) @parameter_name)
(block) @body
(comment) @comment
(identifier) @name
(return_statement) @return
(call) @call
(call function: (identifier) @callee)
```

```python,file=build/defs.bzl
def py_binary_with_tests(name, srcs, deps, tests, visibility, tags):
    if not srcs:
        fail("no sources")
    for test in tests:
        if test.endswith("_slow"):
            native.py_test(name = test, srcs = [test + ".py"], deps = deps, tags = tags + ["slow"])
        else:
            native.py_test(name = test, srcs = [test + ".py"], deps = deps)
    native.py_binary(name = name, srcs = srcs, deps = deps, visibility = visibility)
```

```console,excerpt
$ deadhead check build
build/defs.bzl:1  py_binary_with_tests  parameter_count 6 (warn)
```

Write the scopes query too. Without one the language reports no cohesion and none of the
binding flags, such as `unused_local`.

A registered language writes its comments as the grammar it names does, so a suggested
`deadhead-ignore` directive, in the Claude Code stop hook or the MCP `explain` tool, uses that
grammar's line comment.

A registered language gets no linkage, since a linkage is Rust code in deadhead. Every rule
that reads one file still runs, and so do the clone passes. Nothing resolves its names across
files, so `misplaced`, `back_edge` and the other cross-file rules report nothing for it.

A table named after a shipped language replaces that language's queries and keeps its
extensions, which retunes a shipped query without forking deadhead:

```toml
[languages.python]
queries = "my-queries"
```

`grammar` must name a grammar deadhead ships, since deadhead compiles its grammars into the
binary. [Differences from
Dendro.jl](../reference/divergences.md#a-configured-language-cannot-load-a-grammar-from-disk)
explains why it cannot load one from disk.

## Add a language to deadhead

A language with no shipped grammar goes into the repository. The steps below use Kotlin.

1. Add the grammar crate. Name it under `[workspace.dependencies]` in the root `Cargo.toml`,
   and add `tree-sitter-kotlin-ng.workspace = true` to `crates/deadhead-grammars/Cargo.toml`.
2. Write the queries in `crates/deadhead-grammars/queries/`: `kotlin.scm` for the concepts,
   `kotlin.scopes.scm` for bindings, and `kotlin.imports.scm` for linkage.
3. Add a profile to `builtin_profiles` in `crates/deadhead-grammars/src/lib.rs`:

   ```rust
   bundled!("kotlin", &["kt", "kts"], tree_sitter_kotlin_ng::LANGUAGE)
       .with_line_comment("//")
       .with_block_comment("/*", "*/"),
   ```

   `bundled!` reads the three queries named after the language.

   `with_line_comment` names a token that opens a line comment. Call it once per token, as
   PHP does for `//` and `#`; a suggested `deadhead-ignore` directive is written in the first. `with_block_comment` names the pair around a block
   comment. Together they say which of a file's opening lines are comments, where the walk
   looks for a generated marker; a language with neither has no marker read.
   `with_file_opener` names a line a file may open with that is no code, PHP's `<?php`, which
   the walk reads past as it does a `#!` line.

4. Add a linkage to `LINKAGES` in `crates/deadhead-core/src/linkage.rs`. Pick the model that
   matches how an Kotlin file sees another's names, and write its resolver, its export and
   visibility rules as functions beside the others. The imports query tags what they read,
   with the captures the other `*.imports.scm` files use.
5. Add Kotlin's test-path conventions to `TEST_PATHS` in `crates/deadhead-core/src/test_paths.rs`,
   so placement never proposes moving an Kotlin test into the code it exercises.
6. Add a fixture corpus in `crates/deadhead-grammars/tests/fixtures/corpus/kotlin/`. Plant one
   instance of each smell the language can have, and mark it with a `deadhead-expect:
   <metric>` comment on its line or the line above, or `deadhead-expect-file: <metric>` for a
   finding about the whole file. Add clean code beside it, which must report nothing. A
   language with an error handler also gets a `swallowed_handler` pattern in
   `crates/deadhead-grammars/tests/fixtures/patterns/`, which the corpus test loads. Raise
   the grammar count in `crates/deadhead-lua/tests/it/predicate.rs` to match.
7. Add `kotlin` to `LANGUAGES` in `crates/deadhead-grammars/tests/it/registry.rs`, and update the
   tables in `docs/book/src/reference/languages.md`, the test-file table included.

Then run the suite:

```text
cargo nextest run -p deadhead-grammars -p deadhead-lua
cargo nextest run -p deadhead docs::
```

`corpus_files.rs` scans every fixture corpus and fails on a finding with no marker and a
marker with no finding. `registry.rs` compiles every query against its grammar. The docs test
compares the language and capture tables with the registry. `predicate.rs` checks each
`swallowed_handler` pattern against a scripted predicate that mirrors it.

## Choices a query has to make

The concept list is closed and a grammar's node types are not, so a query decides which
constructs answer to each concept. The same three decisions come up in most languages.

Not every error construct is a decision point. Zig's `try` forwards an error and does not
choose between paths, and idiomatic code writes it on nearly every fallible call, so counting
it would swamp `cyclomatic`. `catch` and `orelse` do count, since each names an alternative
value or block. The Rust query makes the same call for `?`.

Compile-time builtins are not calls. Zig's `@import` and `@intCast` do not call into the
program, and `@import` alone would dominate every file's callee vocabulary, which the
reimplementation pass reads.

A scopes query binds a declaration, not an assignment. Zig's grammar leaves the `const` or
`var` keyword optional, so a bare `total = 9;` parses as a `variable_declaration` too.
Tagging every one of those reads a rebinding as a fresh definition, and the assigned name
stops counting as a use. The Julia scopes query makes the same split for the same reason.
