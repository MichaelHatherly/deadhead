# Changelog

All notable changes to this project are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Added

- A `[bands.<name>]` table retunes per-unit rule bands for one language or dialect, such as
  `[bands.tsx] function_length = [80, 150]`, so components whose length is mostly markup
  can take a looser band than the language's logic. A unit reads its dialect's band, then
  its language's, then the corpus-wide one. Diagnostics and `explain` state the limit of the
  band a unit's file is judged by. `config show` prints the tables, and a table naming no
  language or dialect that reads a file, or a corpus metric, is an error.
- `.jsx` files read as JavaScript's `jsx` dialect, so a `[bands.jsx]` table can name them.
  They still report as `javascript`.
- Pattern and scopes queries can call `#has-between? @a @b kind...` and its negation: some
  node lying after one capture and before the other is one of the kinds.
- A Lua script reads a unit's byte range with `t:unit_range(i)`. For a C or C++ function
  that the parser runs past its end, the range stops where the function's own code does.

### Fixed

- A C++ function or type defined inside a namespace resolves across files. `A::f()`, a bare
  `f()` from inside `A` or an enclosing namespace, and names a `using` or a namespace alias
  brings in reach it, a `using` in an included header among them; a name another namespace
  qualifies does not. Nested, inline and anonymous namespaces and out-of-line definitions
  such as `int A::f()` read as C++ scopes them, and a function in an anonymous namespace is
  internal to its file. Catch2, which keeps its code in `namespace Catch`, goes from 13 file
  edges to 165.
- A C++ member access or field name, `obj.size()`, no longer reaches a function at namespace
  or file scope, and a qualified name reaches only what its qualifier names, so `std::size(v)`
  no longer reaches a global `size`. A call that only argument-dependent lookup could resolve
  reaches only functions its translation unit defines or declares. On duckdb the file edges
  drop from 10186 to 6813, most of the dropped ones calls such as `size`, `value` and `end`
  that reached the bundled re2 and fmt libraries.
- `unreferenced` judges `static` and anonymous-namespace functions defined inside a named C++
  namespace, which it passed over before. On duckdb its findings go from 160 to 180.
- An Elixir `alias` or `import` holds from where it is written to the end of the module,
  function, block or clause holding it, as Elixir scopes it. In a file defining several
  modules, one module's alias no longer reaches another's calls or expands another's
  `alias B.Inner`. A call written before an alias no longer resolves through it, and one in
  an `else` or `rescue` part no longer resolves through an alias in the `do` part. Where an
  alias of a name's first component holds, the name means only what the latest such alias
  binds, so `A.B.f()` under `alias Ext.A` no longer reaches a corpus module `A.B`.
- Elixir's `import A.{B, C}` and `import __MODULE__.B` now bring their modules' functions
  in, and `require A.B, as: Q` binds `Q`. `__MODULE__` names the module holding it in an
  alias, an import or a call such as `__MODULE__.Inner.f()`. A module nested in `M` as
  `defmodule A.C` binds `A` to `M.A`. An import's `only:` list limits what it brings in, none
  for `only: []`, and its `except:` list drops each name only at the arity it gives.
- A C macro without a semicolon before a function, glibc's `weak_alias (a, b)` or
  `attribute_hidden`, no longer defines a function of its own name. tree-sitter recovers it as
  the function's head, and every macro body naming it reached that definition. A function
  defines its name only when no parse error sits between the name and its parameters or
  between the parameters and the body, and nothing but attributes follows the parameter list.
  An error inside the parameters, from `double _Complex x` or a macro there, leaves the name
  defined. No C keyword names a function: `else if (f (x)) {` under `#ifdef` no longer
  defines `if`.
- A C call to a function defined in several files reaches the definitions one build of
  the calling file could link. One in a file it compiles with wins, as a test's `do_test` for
  the driver the test includes; otherwise the closest by directory, ties kept. libuv's startup
  code no longer calls every example's `main`, and `src/unix` no longer reaches `src/win`'s
  definitions, while `src/uv-common.c` still reaches every platform's.
- A C or C++ `#include <a/b.h>` naming a corpus header now links its file, so a project
  including its own headers in angle brackets is no longer read as unlinked files. It
  searches only the include paths the scan implies, never beside the including file: each
  scan root, and `D` for each include of two or more components resolving to `D/a/b.h`. A
  system header such as `<errno.h>` or `<vector>` links nothing, even where a project header
  of that name sits off those paths, and a header found under two such paths links nothing.
- A C++ function with no return type outside a class, such as `TEST_CASE() {`, no longer
  defines a name that every `TEST_CASE("name")` call reaches. It is still measured as a unit.
- A C or C++ function whose `#if` branches each open a brace that one shared brace closes no
  longer swallows the rest of its file. The parser runs such a function to the end of the
  file and nests every later function inside it, though neither language defines a function
  in a block. The function now ends before the first definition nested in it, a function
  alone or in a preprocessor conditional, or a template, namespace or linkage specification,
  so its length, complexity and clone shape cover its own code. Code after that point other
  than a function belongs to no unit. The later functions read at the top level: their
  locals hide nothing in the function before them, their names are no use of its parameters
  and locals, and calls from elsewhere in the file reach them, so a static function called
  only from one of them is no longer reported `unreferenced`. Its own parameter list, when
  it declares a name, is left unjudged by `unused_parameter`, and listed, since its real
  body may run on past that end, as when two branches open `wmain` and `main` over one
  shared body. A file-level declaration between the function's real end and the first
  definition nested in it still reads as part of the function, since the parse marks no
  other end.
- A C struct tag lives apart from variables and functions. A variable `ctx` no longer binds
  to `struct ctx`, so `struct ctx ctx = ...;` no longer reads as shadowing,
  `sizeof(struct ctx)` after it reaches the struct, and a bare name in another file no longer
  reaches a header's struct. A macro body still reaches a tag.
- A C++ class lives apart from variables and functions too. A name finds the nearest
  variable, function or class, scope by scope, so a local `cb` hides a class `cb` from
  `cb(1)` and a function beats a same-named class declared beside it. A class name in a type
  position inside the class, such as a copy constructor's parameter, binds the class rather
  than a sibling constructor.
- Across files, a bare name no longer reaches a type, except in C++. A TypeScript import or
  export, `export default Row` included, still reaches an interface.
- The MCP server's `graph` draws only the files the root's scan reads under a named path, so
  a file the root's `ignore` patterns or `.gitattributes` leave out of `check` is no longer
  drawn. The `change` graph reads the base revision the same way, so such a file is not drawn
  as deleted.
- `unused_parameter` leaves a C or C++ parameter list unjudged, and lists it, when a parse
  error sits inside one of its parameters. A macro after a parameter's name, Catch2's
  `T const& lhs CATCH_ATTR_LIFETIMEBOUND`, parses as the name and pushes the real one into
  that error, so the macro was reported as an unused parameter.
- `duplicate_branches` no longer compares the arms of a Rust `match` or of a Bash, Go,
  Java, JavaScript, PHP or TypeScript `switch`. Their arms hold an expression or
  statements, a block only sometimes, so two empty block arms beside a different arm
  were reported as duplicates. A Lua rule calling `t:tagged("conditional")` no longer sees
  these nodes, nor a C or C++ `switch`, and sees a Zig `if` expression with no `else`.
- `npath` counts an `if` arm or loop body written as a bare statement, with no braces, as a
  path in C, C++, C#, Java, JavaScript, PHP, TypeScript and Zig, as it counts a block. It
  read such an arm as part of the condition, so `if (c) a();` was 1 and is 2, and
  `if (c) switch (x) { ... }` with two cases was 1, or 2 in C and C++, and is 3. A query
  marks such a statement with the `@branch` capture. A Zig `if` with no `else` as an arm or
  loop body, `while (c) if (d) a();`, adds its fall-through path too: it was 2 and is 3.
- `npath` reads an `if` or `case` written as an `if`'s first arm as its consequence, never
  as an `else if` that closes the chain. Bash's
  `if a; then if b; then for x in c; do g; done; fi; fi` was 3 and is 4.
- `npath` counts an empty `then` arm ahead of an `else if` as a path in Bash, Julia, Lua,
  Ruby and Swift, so Lua's `if c then elseif d then g() end` was 2 and is 3. Bash counts
  its `then` arm, which has no node of its own, when an `elif` arm holds a loop. A Java
  `if` arm written as the empty statement `;` is a path too, so `if (c);` was 1 and is 2.
- `npath` no longer counts a Zig `if` expression's payload as a path, so
  `if (o) |v| v else 0` was 3 and is 2, and `if (e) |v| v else |err| g(err)` was 4 and
  is 2. The Zig query marks a payload with the `@payload` capture.
- `duplicate_branches` no longer reports a chain of `elif` arms, or a Ruby or Elixir `case`,
  that has no `else` or catch-all arm, since a value no arm takes runs none of the shared
  code. A Ruby `case` with two identical `when` arms and no `else` was reported, as were
  Python's `if c: g()` with `elif d: g()`, and the `elseif` chains of Julia, Lua and PHP.
  An Elixir `cond` needs a truthy literal arm such as `true ->` or `:else ->`, and a `case`
  an arm matching anything. An arm with no body, such as a bare `when 3` or an empty `if`
  arm ahead of `elseif`, keeps its conditional from being reported. Queries mark the
  closing arm with the `@default_arm` capture.
- `duplicate_branches` never compares an Elixir `receive`. Its arms take the message they
  match out of the mailbox, so a `receive` that flushes a message decides what goes even
  when every arm returns `:ok`.
- `duplicate_branches` compares the arms of a Python `match` that has a `case _:` or bare
  capture arm. It read the cases' block as the one arm, so it never reported one.
- `duplicate_branches` compares a PHP `if` arm written as a bare statement or a `:` block,
  and a bare arm reads the same as a braced one. `if ($c) g(); else g();` was not reported.
  A braced chain ending in a bare `else h();` was reported, since only the braced arms were
  compared.
- `cyclomatic` reads an Elixir `cond` arm on any truthy literal, such as `:else ->`, as the
  default and no decision, as it read `true ->`. `cond do c -> a; :else -> b end` was 3 and
  is 2. An arm on `:false` or `:nil` stays a decision.

## [0.4.0] - 2026-12-16

### Added

- deadhead reads Lua (`.lua`), with concept, scopes and imports queries, test-file
  conventions and a linkage. A file reaches a module's members through the local its
  `require` binds, as `m.f()`, so the cross-file rules apply to Lua. A function bound by
  `local f = function` or `M.f = function` is named `f`.
- deadhead reads Zig (`.zig`), with concept, scopes and imports queries, test-file
  conventions and a linkage. A file reaches another's `pub` declarations through the name
  its `@import` binds, as `m.f()`, and `unreferenced` reports an unused declaration
  without `pub`, along with the names only its initializer reads. A `test` block is a
  unit named by its quoted description.
- deadhead reads C# (`.cs`), with concept, scopes and imports queries, test-file
  conventions and a namespace linkage. A file sees the types of its own and enclosing
  namespaces and those its `using` directives open, wherever their files sit, and the parts
  of a partial class see one another's members. `unreferenced` reports an unused `internal`
  type and an unused private method.
- deadhead reads Swift (`.swift`), with concept, scopes and imports queries, test-file
  conventions and a module linkage. A file sees every top-level declaration of its module, a
  SwiftPM target's directory under `Sources/` or `Tests/`, and of each module it imports, and
  an extension sees its type's members across files. `unreferenced` reports an unused
  `internal` type or function and an unused `private` or `fileprivate` method.
- deadhead reads Elixir (`.ex`, `.exs`), with concept, scopes and imports queries, test-file
  conventions and a module linkage. A file reaches a module's public functions by the name
  its `defmodule` declares, wherever the module's file sits: in full, `A.B.f()`, under the
  name an `alias` binds, `B.f()`, or bare through an `import`. Each clause of a function is
  a unit, and `unreferenced` reports an unused `defp`.

### Changed

- The macOS release binaries and wheels are cross-compiled on Linux with cargo-zigbuild, as
  the Linux ones are.

### Fixed

- `identical_operands` reads more operators as ones where equal operands are written on
  purpose, so Catch2's count goes from 45 to 44:
  - `x ^ x`, a power or a xor to zero
  - `x // x`, an identity
  - Lua's `x ~= x`, the NaN check
  - Lua's `s .. s`, a doubling
- A Julia macro is reached only as `@name`, so a plain `name`, such as a parameter, no
  longer counts as a use of a same-named macro, and `@name` no longer reaches a function.
  A macro used only through a plain name now reports `unreferenced`, and Flux's
  `dependency_cycle` count goes from 1 to 2 as false edges into `layers/macro.jl` drop.
- A qualified Julia macro call, with the sigil on the name (`M.N.@name`) or first
  (`@M.N.name`), reaches the macro its module defines, in the same file or across an
  include, so a macro called only that way no longer reports `unreferenced`. In a module
  defining both, a qualified macro call reaches the macro and a qualified `M.name` the
  function, where either could reach whichever came first.
- A Ruby brace block `{ |x| a; b }` counts its statements as a `do ... end` block does, so a
  call carrying one with several statements no longer reports `trivial_wrapper`. Brace
  blocks also count toward NPath, `duplicate_branches` and `duplicate`: puma's
  `trivial_wrapper` count goes from 334 to 328 and its `duplicate` count from 114 to 115.
- A scan publishes its cache while another deadhead process reads the cache index, where
  Windows used to refuse the publish with "Access is denied".
- `unused_parameter` no longer reports a name two parameters of one callable share, which
  Elixir's `f(x, x)` reads as an equality match. In C++ a macro written after a parameter's
  type parses as its name, so Catch2's count goes from 68 to 28 where two parameters carry
  the same macro.

## [0.3.0] - 2026-12-14

### Changed

- Clone detection leaves comments out of a clone's hash and size, so copies differing only
  in their comments are duplicates, and comments no longer carry a short function past the
  clone floor. `duplicate`, `near_duplicate` and `reimplementation` counts move.
- A function or block that is one statement without control flow no longer anchors a clone,
  so tests over tables of literal cases and single-call error returns of the same shape stop
  reporting as duplicates. A component returning one element tree is such a statement too.
  `duplicate`, `near_duplicate` and `reimplementation` counts move.
- A function or block that is one lookup table, a lone `match` or `switch` mapping each case
  to a value with no call, operator or assignment in it, no longer anchors a clone. Two
  enum-to-name maps with as many variants hashed alike once literal text left the hash.
  `duplicate` counts move.
- Clone detection reads a string literal as one node whatever its text and escapes hold, in
  every grammar and for raw strings and heredocs too, so copies differing only in a literal's
  line breaks are duplicates, and a long multi-line literal no longer carries a block past
  the clone floor. `duplicate`, `near_duplicate` and
  `reimplementation` counts move.
- `cyclomatic` counts a Rust `match` of N arms as N-1 decisions whatever its last arm is, so
  a match ending in `None =>` or a binding reads as one ending in `_ =>` does.
- `empty_body` no longer reports a Rust function that takes no arguments and carries trait
  bounds, such as `fn assert_send_sync<T: Send + Sync>() {}`: the compiler checks the bounds.

### Fixed

- `unreferenced` no longer reports a JUnit factory that a `@MethodSource` string names.
- `unreferenced` no longer reports a C or C++ function or type named in a macro body, which
  deadhead now reads as references, outside a field read after `.` or `->`.
- `unreferenced` no longer reports a Ruby method that a subclass or a class mixing in its
  module calls from another file.
- `unreferenced` no longer reports a Julia definition that a qualified `M.f` names from the
  file defining module `M`.
- A Julia short-form `f(x) = ...` now binds in its own module, as a long-form definition does,
  so a bare `f()` outside the module no longer reaches it, and one nested in a function is no
  longer a top-level definition.
- `unreferenced` no longer reports a Julia function sharing its name with a variable in its
  scope, as when sibling `@testset` blocks hold each.
- A PHP method call no longer binds to a same-named property, nor a property read or a
  `$name` variable to a method or function, so `unreferenced` reports a method only a
  property's or a variable's name matches.

## [0.2.0] - 2026-12-12

### Added

- GitHub release archives for `x86_64-unknown-linux-musl` and `aarch64-unknown-linux-musl`.
- A top-level `tests` key in `.deadhead.toml` lists gitignore-style patterns for a project's
  own test files, beside each language's conventions.
- JavaScript and TypeScript imports written through a `tsconfig.json` or `jsconfig.json`
  `paths` or `baseUrl` now resolve, so files linked by aliases such as `@/components` couple.

### Changed

- The Linux release binaries are cross-compiled with cargo-zigbuild and need glibc 2.30 or later.
- `trivial_wrapper` no longer reports a call whose block or closure holds more than one
  statement, such as a `describe` callback holding a test suite.
- `low_cohesion` no longer scores test files, nor counts them in its percentile baseline.
- A directory walk leaves out what git ignores, such as `node_modules/`, but still reads a file
  git tracks. `scan_gitignored = true` reads the ignored paths again.
- Storybook `*.stories.*` files count as test files, so placement never proposes moving a story.
- `misplaced` counts each definition a unit names once, however often it calls it, and leaves a
  unit alone when more files use its suggested home than use the unit's own file.
- A module-level JavaScript or TypeScript `const` is a definition: an unused one reports as
  `unreferenced`, and a call to `const f = () => ...` reaches `f` in the coupling graph.
- A reference inside a class or type declaration belongs to that declaration, so a helper
  only a dead class uses reports as `unreferenced` with it.
- Diagrams label a file by its path below the scan root, and title a coupling subgraph
  `community N (mostly path)`.
- The MCP server reuses compiled queries between scans, so a repeated `check` returns sooner.

### Fixed

- A Rust block's label or attribute no longer counts as a statement, so `trivial_wrapper`
  reports a one-call body with an attribute on its call.
- `unreferenced` no longer reports Go `init` functions, package `main`'s `main`, Java
  serialization hooks, or a JUnit test class, nor what those reach.
- A Julia `include(joinpath(@__DIR__, "a", "b.jl"))` now joins the included file, so its
  helpers no longer report as `unreferenced`.
- Two Julia scripts that include one shared file no longer see each other's definitions, so a
  definition only a sibling script's namesake uses reports as `unreferenced`.
- The musllinux wheels no longer print a `libunwind: __unw_add_dynamic_fde` line on every scan.
- A JavaScript or TypeScript object key, or a JSX attribute name, no longer counts as a use of a
  same-named function.
- A curried arrow such as `(a) => (b) => a + b` no longer panics debug builds, and can anchor
  a clone.

## [0.1.0] - 2026-12-09

### Added

- Initial release.
