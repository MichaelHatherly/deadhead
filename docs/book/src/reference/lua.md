# Lua scripting API

deadhead runs Lua scripts in LuaJIT. A script declared in a config is a per-file rule, a
corpus pass, or a query predicate. [How to write a Lua rule](../how-to/lua-rule.md) walks
through writing one. deadhead runs a repository's scripts only once they are trusted, as
[Script trust](../explanation/trust.md) describes.

## Configuration

A `[scripts.<name>]` table declares one script. The name is the metric the findings
report under, the key `[rules]` and `[bands]` take, and the name a `deadhead-ignore`
directive spells. It takes ASCII letters, digits and `_`. A name already taken by a
built-in rule, a relational metric or a pattern rule is a config error.

```toml
[scripts.call_count]
script = "lint/call_count.lua"
description = "Calls a function makes."
kind = "scalar"
band = [3, 6]
scope = "callable"
```

| Key | Value | Default | Meaning |
| --- | --- | --- | --- |
| `script` | path | required | the Lua file, relative to the config file that declares it |
| `description` | string | none | one or two sentences on what the rule reads, shown by `config show` and the MCP `explain` tool |
| `stage` | `"file"`, `"corpus"`, `"predicate"` | `"file"` | when the script runs: per file, once over the corpus, or as a query predicate |
| `kind` | `"flag"`, `"scalar"` | `"flag"` | what the findings carry |
| `band` | `[warn, high]` | required for a scalar | the absolute band a scalar scores against; `warn` is 1 or more |
| `severity` | `"warn"`, `"high"` | `"warn"` | a flag's severity |
| `scope` | `"any"`, `"callable"` | `"any"` | the units a file-stage scalar scores; `callable` leaves top-level code out |

Constraints:

- A scalar needs a `band` and cannot carry a `severity`. A flag cannot carry a `band`.
- A corpus pass cannot carry a `scope`.
- A predicate reports nothing of its own, so it takes only `script`, `stage` and
  `description`. Its name is not a `[rules]` or `[bands]` key.
- Any other key warns as an unknown `script key`.

deadhead reads the script when it loads the config and keys every cached digest on the
script's hash, so an edited script re-measures every file. `description` is not part of
that key.

A file or corpus script is on by default. `[rules]` turns it off by name, and `[bands]`
moves a scalar's band.

## Script modules

A script is a Lua chunk that returns a module table. The table holds `layout`, the tree
layout the script was written against, and the function its stage calls.

| Stage | Function | Takes | Returns |
| --- | --- | --- | --- |
| `file` | `measure` | a tree | a sequence of numbers |
| `corpus` | `run` | a corpus | a sequence of findings |
| `predicate` | `test` | a tree, then the predicate's arguments | a boolean |

```lua,file=lint/call_count.lua
local M = { layout = 3 }

function M.measure(t)
  return {}
end

return M
```

### `measure`

A scalar's `measure` returns one non-negative integer per unit, in `t:unit_count()` order.
deadhead stores 0 for a unit outside the declared `scope`, whatever the script returned.

A flag's `measure` returns the node ids it fires at, each a finding at the declared
severity. A finding whose node is a callable names that callable.

### `run`

A corpus pass's `run` returns a sequence of finding tables:

| Key | Value | Meaning |
| --- | --- | --- |
| `value` | integer, 0 or more | a scalar's reading; a flag's finding has none |
| `label` | string | text for the finding's first site |
| `locations` | sequence of sites | where the finding sits, first site first |

A finding with one site can carry the site's keys itself in place of `locations`. A site
is one of:

| Site | Location |
| --- | --- |
| `{ unit = u }` | corpus unit `u`, with its line and name |
| `{ file = f, line = l }` | line `l` of file `f`, lines counted from 1 up to the file's last |
| `{ file = f, node = n }` | node `n` of file `f`, named when `n` is a callable |

A site may carry its own `label`. deadhead scores a scalar pass's readings against the band
and, once the pass returns 5 or more, the corpus percentile. A flag pass reports each
finding at the declared severity. A `deadhead-ignore` directive in the first site's file
suppresses a finding. Scripted passes run after the built-in corpus passes, in name order.

### `test`

A pattern rule's query calls a predicate as `#<name>?`:

```text
((identifier) @arg_name (#in_call? @arg_name "call_expression"))
```

```lua
local M = { layout = 3 }

function M.test(t, n, kind)
  local p = t:parent(n)
  while p ~= nil do
    if t:kind(p) == kind then
      return true
    end
    p = t:parent(p)
  end
  return false
end

return M
```

`test` receives the file's tree, then each argument in order. A capture arrives as the id
of the first node it bound, or `nil` when it bound none, and a string as a string. `test`
returns `true` or `false`.

When a predicate does not run, for lack of trust, deadhead drops every pattern rule whose
query calls it, and lists each one as skipped.

## Environment

Each worker thread keeps one LuaJIT state. A state runs a script's chunk once and keeps the
module table it returned, so module-level locals persist across files on that thread.
Threads take files in no fixed order, so a result that reads such state varies between
runs.

A script sees LuaJIT's standard libraries without `debug` and `ffi`, and these modules
through `require`:

| Module | Holds |
| --- | --- |
| `deadhead.tree` | `LAYOUT`, the layout version this build reads |
| `deadhead.corpus` | `LAYOUT`, the same |
| `deadhead.flags` | helpers the bundled flags share; not a stable API |

`require` finds only these and the modules LuaJIT builds in, such as `bit` and `jit.util`,
never a file: trust covers the declared script's bytes alone, so a helper module found on a
search path would run unread. A tree or corpus arrives as an argument; no module function
opens one. Scripts run with
the permissions of the user running deadhead and can read and write files through `io` and
`os`. The trust check, and nothing in the Lua state, decides which scripts run.

## Time limit

Every callback runs under a time limit: 60 s for a `measure`, a `test` or a script's
top-level chunk, and 600 s for a corpus pass's `run`. `DEADHEAD_SCRIPT_TIMEOUT`, in seconds,
replaces both. A watchdog thread checks each Lua state's running call. Past the limit it
stops the call in one of two ways, depending on where LuaJIT is running it:

- Interpreted code takes a hook at its next instruction. The callback fails as any script
  error does, and the scan reports the file, the rule and the script:

  ```text
  error: src/a.jl: rule `loop` (script lint/loop.lua): `measure` in lint/loop.lua ran past the 60 s limit on a script callback; set DEADHEAD_SCRIPT_TIMEOUT to raise the limit
  ```

- Compiled code takes no hook, since LuaJIT checks hooks only in its interpreter. If the
  call is still running 5 s after the hook was set (or after the limit, when the limit is
  shorter), the watchdog prints the error below and ends the process with exit status 1:

  ```text
  error: `measure` in script lint/loop.lua ran past the 60 s limit on a script callback and could not be interrupted; set DEADHEAD_SCRIPT_TIMEOUT to raise the limit
  ```

A hot loop is compiled after a few dozen iterations, so a script that hangs usually takes
the second path. That holds for an empty `while true do end`, a loop over the tree API and
unbounded recursion. A loop that keeps calling something LuaJIT cannot compile, such as
`pcall`, or a function under `jit.off`, takes the first. Under `deadhead lsp` and `deadhead mcp`
the second path ends the server, which the editor or agent sees as the server exiting with
that error on stderr. The limits sit far above the slowest bundled flag on the sanity
corpora, so only a script that would never finish reaches them.

## Layout version

A script's `layout` names the version of the `deadhead.tree` and `deadhead.corpus` readers its
author wrote it against. This build reads layout 3. A script declaring another layout, or none,
fails to load:

```text
lint/call_count.lua targets tree layout 4, this build reads layout 3
```

Layout 3 hands a script names as ids (see [Names](#names)). `t:scope_definition` takes a name
id where layout 2 took a string, and `t:definition` and `t:reference` return the id as one
more value. A layout 2 script is refused with that note. To update one, declare
`layout = 3` and pass `t:scope_definition` a name id in place of the string. `t:definition`
returns the id beside the node, and `t:name_id` looks a string up.

## `deadhead.tree`

A tree is one file's syntax tree. Node ids are integers from 0, in pre-order, so a node's
subtree is the id range `[n, t:subtree_end(n))`. Every other index counts from 0 too. A
method given an id outside its range raises an error.

### Structure

| Method | Returns |
| --- | --- |
| `t:root()` | 0, the root's id |
| `t:count()` | the number of nodes |
| `t:kind(n)` | the node's type name in the grammar, `ERROR` for a parse error |
| `t:kind_id(n)` | the node's type as the grammar numbers it |
| `t:named(n)` | whether the node is named, as tree-sitter reads it |
| `t:parent(n)` | the parent's id, or `nil` at the root |
| `t:first_child(n)` | the first child's id, or `nil` |
| `t:next_sibling(n)` | the next sibling's id, or `nil` |
| `t:subtree_end(n)` | one past the last id in the node's subtree |
| `t:children(n)` | an iterator over the children |
| `t:named_children(n)` | an iterator over the named children |
| `t:descendants(n)` | an iterator over the node and its subtree, in pre-order |

### Position and text

| Method | Returns |
| --- | --- |
| `t:range(n)` | the start and end byte, 0-based, end exclusive |
| `t:start_point(n)` | the start row and column, 0-based, column in bytes |
| `t:end_point(n)` | the end row and column |
| `t:text(n)` | the node's source text |
| `t:slice(from, to)` | the source bytes `[from, to)` |

### Concepts

| Method | Returns |
| --- | --- |
| `t:is(n, concept)` | whether the language's query tagged the node with `concept` |
| `t:is_function(n)` | whether the node is a callable |
| `t:nodes(concept)` | an iterator over the nodes tagged `concept`, in pre-order |
| `t:tagged_count(concept)` | how many nodes carry `concept` |
| `t:tagged(concept, i)` | the `i`-th node carrying `concept` |

A concept is a capture name from the language queries. An unknown name raises an error.
The concepts are:

| Group | Concepts |
| --- | --- |
| control flow | `decision`, `continuation`, `arm`, `multiway`, `nesting`, `short_circuit`, `conditional`, `loop`, `switch`, `ternary`, `payload`, `case`, `default_arm`, `terminal`, `jump_target`, `label`, `goto`, `conditional_block`, `conditional_attribute`, `return`, `branch` |
| exceptions | `try`, `catch`, `broad_catch`, `finally`, `catch_name` |
| callables | `short_function`, `parameter`, `parameter_name`, `bare_parameter`, `keyword_boundary`, `parameter_marker`, `receiver`, `body`, `statements`, `trivial_body`, `def_name`, `name_attribute`, `init`, `requires_body`, `stub_body`, `outer_name`, `forwards_parameters` |
| expressions | `call`, `callee`, `binary_expr`, `operator`, `name`, `literal_text`, `assignment` |
| file layout | `comment`, `toplevel`, `declaration`, `binder`, `recovered` |

### Units and bindings

A unit is a callable, or a run of top-level code between definitions. The tree numbers
units in file order.

| Method | Returns |
| --- | --- |
| `t:unit_count()` | the number of units |
| `t:unit_node(i)` | the unit's first node, the callable itself for a definition |
| `t:unit_len(i)` | how many sibling nodes the unit's run holds, 1 for a callable |
| `t:unit_nodes(i)` | an iterator over the unit's run of sibling nodes |
| `t:unit_range(i)` | the unit's start and end byte; for a callable the parse ran past its end, such as a C function with unbalanced `#if` braces, the end of its own code |
| `t:binding(n)` | the node of the in-file definition reference `n` binds to, or `nil` |

### Scopes, definitions and references

These read the language's scopes query.

| Method | Returns |
| --- | --- |
| `t:definition_count()` | the number of definitions |
| `t:definition(i)` | the definition's node, its kind and its name id |
| `t:is_definition(n)` | whether the node is a definition site |
| `t:reference_count()` | the number of references |
| `t:reference(i)` | the reference's node, the start and end byte of the name it reads, and its name id |
| `t:scope_count()` | the number of scopes |
| `t:scope_range(i)` | the scope's start and end byte |
| `t:scope_parent(i)` | the smallest scope enclosing scope `i`, or `nil` |
| `t:innermost_scope(from, to)` | the innermost scope holding the byte range, or `nil` |
| `t:scope_definition(i, id, at)` | the node defining the name with id `id` directly in scope `i` where a bare name reaches it, or `nil`; with `at`, the one bound at byte `at` (a `let` binds from the end of its statement) |

`t:innermost_scope` reads byte ranges alone, so it can name a scope nearer than the one
holding a definition: a JavaScript `var` in a block is held by its function. The scope holding
definition `d` is the first on the chain from its innermost scope up whose
`t:scope_definition(i, id)` is `d`, with `id` the name id `t:definition` returned.

A definition's kind is the suffix of its `@definition.<kind>` capture, after any `type.` or
`member.` prefix. The prefix files the name in a namespace a bare name does not read: `type.`
for a language's second namespace, such as a Rust field, and `member.` for a name only a
qualified access or a call reaches, such as a Rust, Java or Go method, a JavaScript class's
method or field, or anything a Python class body defines.

| Kind | Binds |
| --- | --- |
| `local` | a fresh local, such as a `for` or `let` head |
| `assign` | a name bound again, not fresh: a Julia assignment rebinding an enclosing local, or a Go `err :=` |
| `const`, `field`, `property` | a constant, a field, a field a constructor declares |
| `function`, `macro` | a callable |
| `struct`, `class` | a type |
| `import` | a name bound to a definition in another file |

### Names

Every definition, reference and parameter name reads a name. A tree holds each distinct
name once, trims the whitespace at either end as deadhead does, and numbers them from 0. Ids
follow first occurrence: definitions in capture order, then references in capture order,
then parameter names in pre-order. Two entries share an id exactly when their names are
equal, so a script compares names as integers and builds no string.

| Method | Returns |
| --- | --- |
| `t:name_count()` | the number of distinct names in the file |
| `t:name(id)` | the name's text |
| `t:name_len(id)` | the name's length in bytes |
| `t:name_byte(id, k)` | byte `k` of the name, from 0, as a number |
| `t:name_id(s)` | the id of the name spelled `s`, or `nil` when the file reads no such name |
| `t:node_name(n)` | the id of the name node `n` carries, or `nil` |

A definition, a reference naming its whole node and a node tagged `parameter_name` carry a
name. A Rust format string names each placeholder in it as a reference of its own, so its
node carries none. An id belongs to its file: the same text in another file can carry
another id, so a script must not carry ids from one tree to the next. The corpus view's
`c:def_name(k)` stays a string for that reason.

## `deadhead.corpus`

A corpus is the whole scan, passed to a corpus pass's `run`. Every index counts from 0.
Unit numbers run across the corpus, and `c:file_units(f)` returns the range file `f` holds.

deadhead builds each part of the corpus the first time a pass reads it, so a pass that reads
no graph pays for none. The parts are:

- the units;
- the measures;
- the unit graph and its communities;
- the file graph;
- the resolution.

### Files

| Method | Returns |
| --- | --- |
| `c:file_count()` | the number of files |
| `c:path(f)` | the path the scan collected the file under |
| `c:language(f)` | the file's language name |
| `c:tree(f)` | the file's tree, read as `deadhead.tree` reads it |

One tree is open at a time. Opening another makes the last one stale.

### Units

| Method | Returns |
| --- | --- |
| `c:unit_count()` | the number of units in the corpus |
| `c:file_units(f)` | the first unit of file `f`, and one past its last |
| `c:unit_file(u)` | the unit's file |
| `c:unit_line(u)` | the line the unit starts on, from 1 |
| `c:unit_name(u)` | the unit's name |
| `c:is_callable(u)` | whether the unit is a definition, not top-level code |

### Measures

The readings every active per-file rule took, built-in and scripted, by the rule's name.

| Method | Returns |
| --- | --- |
| `c:value(rule, u)` | a scalar rule's value for unit `u` |
| `c:hits(rule, f)` | an iterator over the node ids a flag rule fires at in file `f` |

Both raise an error on a name that is not an active rule, and on a rule of the other
kind.

### Unit graph

A node per callable unit. A directed edge carries the weight of the cross-file references
from one unit to another. An undirected within-file edge links units that name the same
file-local definition.

| Method | Returns |
| --- | --- |
| `c:node_count()` | the number of graph nodes |
| `c:node_unit(n)` | the corpus unit node `n` stands for |
| `c:unit_node(u)` | the graph node of unit `u`, or `nil` |
| `c:edge_count()` | the number of cross-file edges |
| `c:edge(k)` | source node, target node, weight |
| `c:within_count()` | the number of within-file edges |
| `c:within_edge(k)` | the lower node, the higher node, weight |
| `c:community(n)` | node `n`'s community over the cross-file edges |

### File graph

An edge per pair of files a reference crosses, weighted by how many do.

| Method | Returns |
| --- | --- |
| `c:file_edge_count()` | the number of edges |
| `c:file_edge(k)` | source file, target file, weight |

### Resolution

Every top-level definition, and every reference that leaves its file with the definitions
it may name. Each candidate takes an equal share of a reference.

| Method | Returns |
| --- | --- |
| `c:def_count()` | the number of definitions |
| `c:def(k)` | file, node id, line, and corpus unit or `nil` |
| `c:def_name(k)` | the name defined |
| `c:ref_count()` | the number of references |
| `c:ref(k)` | file, node id, and corpus unit or `nil` |
| `c:candidate_count(k)` | how many definitions reference `k` may name |
| `c:candidate(k, j)` | the `j`-th definition reference `k` may name |

## Generation checks

A tree or corpus is valid only until the call that received it returns. Each holds the
number of its callback, and every method compares that number with the callback running
now. When a script keeps a tree past its call and reads it later, it gets an error, never
memory deadhead has freed:

```text
deadhead.tree: tree used after its callback returned
deadhead.corpus: corpus used after its callback returned
```

## Errors

A script error fails the scan, which exits 1. The message names the file being measured,
for a per-file script, then the rule and script, then the reason. A Lua error carries its
traceback.

```text
error: src/orders.py: rule `call_count` (script lint/call_count.lua): `measure` returned 1.5 for unit 0, not a non-negative integer
```

| Error | Cause |
| --- | --- |
| `<script> targets tree layout N, this build reads layout 3` | `layout` missing or different; for layout 2, followed by what changed and how to update |
| `<script> defines no function measure` (or `run`, `test`) | the module lacks its stage's function |
| `` `measure` in <script> ran past the N s limit on a script callback `` (or `run`, `test`) | the call ran past its [time limit](#time-limit) and took the hook |
| `a Lua callback is already running on this thread` | a second Lua call started on a thread before the first returned |
| `` `measure` returned N values for M units `` | a scalar returned a sequence of the wrong length |
| `` `measure` returned V for unit i, not a non-negative integer `` | a scalar value is fractional, negative or not a number |
| `` `measure` returned V, not a node id of this N-node tree `` | a flag returned something other than a node id |
| `` `test` returned T, not a boolean `` | a predicate returned another type |
| `finding i returned by run: ...` | a corpus finding or site is malformed |
| `reading i of a scalar pass has no value` | a scalar pass returned a finding without `value` |
| `reading i of a flag pass has a value (V); a flag has none` | a flag pass returned a `value` |
| `deadhead.tree: node N out of bounds [0, M)` | an id outside the tree; likewise for units, positions, definitions, references and scopes |
| `deadhead.tree: unknown concept X` | a concept name no query captures |
| `deadhead.corpus: no active rule X` | a measure read for a rule that is off or does not exist |
| `deadhead.corpus: rule X is not a scalar` (or `flag`) | `value` on a flag, or `hits` on a scalar |
| `... used after its callback returned` | a tree or corpus read after its call |

## Bundled flags

Eleven built-in flags are Lua scripts compiled into the binary. They load through the same
runtime as a project's scripts, without a trust check, and serve as worked examples. Each
lives at `crates/deadhead-lua/lua/flags/<name>.lua` in the source tree.

| Flag | Shows |
| --- | --- |
| `empty_catch` | a numeric loop over one concept, and a child test with `deadhead.flags` |
| `return_in_finally` | walking parents, stopping at a callable boundary |
| `unreachable_after_jump` | sibling walks after a terminal statement |
| `stub_marker` | text tests on comment nodes |
| `trivial_wrapper` | a unit whose body holds one call, read with `deadhead.flags.function_body` |
| `empty_body` | a loop over units with `unit_node` |
| `duplicate_branches` | comparing normalised branch text |
| `identical_operands` | comparing a binary expression's operands |
| `unused_local` | definitions matched by name id against the references in their unit |
| `shadowed_variable` | scope chains with `scope_parent` and `scope_definition` |
| `unused_parameter` | parameter names matched by name id against the references in their unit |

A project cannot declare a script under a bundled flag's name. To replace one, turn it off
in `[rules]` and declare the script under another name.

## Performance

`deadhead.tree` and `deadhead.corpus` read deadhead's own arrays through LuaJIT's FFI, so a loop
the trace compiler accepts runs at array speed. Measured on one release build
over a 106,494-node C++ file, reading kind, named bit and byte span per node:

| Walk | Time |
| --- | --- |
| Rust, over the id range | 105 µs |
| Lua, numeric `for` over the id range | 516 µs |
| Lua, `t:descendants` iterator | 1.27 ms |
| Lua, `first_child` and `next_sibling` with a stack | 2.22 ms |
| Lua, numeric `for`, without the `named` read | 104 µs |

A corpus pass reads graph edges at about 1 ns per edge, over a 371,617-edge unit graph.
Rust iterating the maps deadhead builds those edges from took longer. The eleven bundled flags together add about 11% to the
per-file stage, measured over twelve open-source repositories against the Rust walks they
replaced.

To keep a script on the fast path:

- Walk a subtree with a numeric `for` over `[n, t:subtree_end(n))`, and a concept with
  `t:tagged_count` and `t:tagged`. Both read no iterator state and beat the iterators.
- Create no closures inside a loop. LuaJIT's trace compiler does not compile a closure's
  creation, and the loop falls back to the interpreter. The iterators deadhead returns are
  closure-free for this reason. `table.sort` with a comparator does not compile either;
  the bundled helpers sort nearly sorted spans by insertion.
- Branch on rare conditions, such as a concept tag. A branch on `t:named(n)` goes each way
  from node to node, and LuaJIT pays about 7 ns per node for it. That branch is most of
  the gap between the two numeric `for` rows above.
- Keep a variable's type stable across iterations. LuaJIT leaves the compiled trace when
  a local changes type part way through a loop.
- Avoid string work in hot loops. Compare node ids, kind ids and name ids, and call
  `t:text` or `t:name` only on the nodes that survive the cheap tests.
- Sum per node before adding into a long-lived accumulator. Lua numbers are doubles, and a
  chain of dependent adds runs several times slower than a grouped one.
