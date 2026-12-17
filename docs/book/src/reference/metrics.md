# Metrics and rules

Every metric deadhead reports. Its name is what an inline `deadhead-ignore` directive accepts, what
a `[rules]` key switches on or off, and what a `[bands]` key retunes. [Configuration
file](configuration.md) documents both tables.

A band is a `[warn, high]` pair. A value at or above `warn` reads `warn`, and at or above
`high` reads `high`. A scalar finding also fires when its percentile in the corpus reaches the
`cut`, 0.95 by default, and then reads `ok` with the percentile beside it. [Scoring and
metrics](../explanation/scoring.md) explains the two scores.

The gate floor is the findings at `high`, the set `deadhead check --check` fails on and
`--since` narrows to what a change introduced. A finding fired by its percentile alone never
reaches it. [How to gate CI on deadhead](../how-to/gating.md) shows both.

Each entry gives:

- the description the MCP server's [`explain`](mcp.md#explain) tool returns for a finding;
- the band, whether the rule runs by default, and when a finding reaches the gate floor;
- the config keys that change it;
- a finding from a run over the example corpora under `docs/book/fixture/examples`.

`examples/all-rules.toml` turns on every rule that is off by default, so one command reaches
them all.

## Per-unit scalars

Measured on every unit, a callable or a run of top-level code. A rule marked per definition
measures callables only, since top-level code has no signature and no boundary its author
drew.

### `cyclomatic`

Decision points in a unit plus one: each branch, loop and short-circuit operator adds a
path to test. Split the unit or flatten its conditionals.

The short-circuit operators are `&&`, `||` and their spelled forms (`and`, `or`), and the
nullish `??` of JavaScript, TypeScript and PHP, which evaluates its right side only when
the left is null. Optional chaining `?.` is member access and adds nothing.

The default branch of a `switch`, `case` or `match` adds no path, however the language
spells it: `default:`, `*)`, `else`, or an unguarded `_` arm. A Rust `match` is
exhaustive, so one of its arms is always the default, whether the last is `_`, a binding or
a variant: `match x { Some(v) => v, None => 0 }` reads 2, as the `if let` it replaces does.

| Kind | Band | Default | Gate floor | Config |
| --- | --- | --- | --- | --- |
| scalar, per unit | `[11, 21]` | on | at 21 or more | `[bands]`, `[rules]` |

```console,excerpt
$ deadhead check --config examples/all-rules.toml examples/functions
examples/functions/complexity.py:1  shipping_band  cyclomatic 13 (warn)
```

### `cognitive_complexity`

Decision points weighted by the nesting they sit under, so a branch three levels deep costs
more than one at the top. Extract the nested logic or return early.

A `switch` or `match` counts once rather than once per case. An `else if` adds one, at its chain's level, in every
language, however the grammar writes it.

Exception handling follows SonarSource's Cognitive Complexity. A `try` adds nothing and its
body reads at the depth around it, so wrapping a whole function in `try` costs nothing. A
`catch`, `except` or `rescue` costs one plus that depth, and nests its own body.

| Kind | Band | Default | Gate floor | Config |
| --- | --- | --- | --- | --- |
| scalar, per unit | `[15, 25]` | on | at 25 or more | `[bands]`, `[rules]` |

```console,excerpt
$ deadhead check --config examples/all-rules.toml examples/functions
examples/functions/complexity.py:29  first_fragile  cognitive_complexity 21 (warn)
```

### `function_length`

Lines in a definition, from its signature to its last line. Top-level code is not measured.

The signature starts on the line the parameter list opens on, so an annotation, attribute,
decorator, template header or return type on a line of its own does not count, in any
language. A definition with no parameter list, such as Ruby's `def f` or any Swift
function, counts from the line its name sits on.

| Kind | Band | Default | Gate floor | Config |
| --- | --- | --- | --- | --- |
| scalar, per definition | `[50, 100]` | on | at 100 or more | `[bands]`, `[rules]` |

```console,excerpt
$ deadhead check --config examples/all-rules.toml examples/functions
examples/functions/complexity.py:69  summary  function_length 54 (warn)
```

### `nesting_depth`

The deepest nesting of blocks inside a unit. Guard clauses and extracted helpers bring it
down.

An `else if` chain is one level deep, however many links it has. A `try` body sits at the
depth around it; a `catch`, `except` or `rescue` body is one level deeper.

| Kind | Band | Default | Gate floor | Config |
| --- | --- | --- | --- | --- |
| scalar, per unit | `[4, 6]` | on | at 6 or more | `[bands]`, `[rules]` |

```console,excerpt
$ deadhead check --config examples/all-rules.toml examples/functions
examples/functions/complexity.py:29  first_fragile  nesting_depth 6 (high)
```

### `parameter_count`

Parameters in a definition's signature. Many parameters often travel together and belong in
one structure.

deadhead stops counting at a keyword boundary: Julia's `;`, Python's `*`, or the first splat,
keyword, block or forwarding parameter in Ruby. [Differences from
Dendro.jl](divergences.md#the-keyword-boundary-is-a-capture) says how a language query
marks the boundary.

A definition with no list of its own, such as Ruby's `def f`, reads 0, whatever list a
callable nested in its body declares. Each name counts, so Go's `func f(a, b, c int)` reads 3. A parameter that declares no
name, unnamed or destructured, still counts as one. Python's `/` and C's `(void)` name no parameter and
count nothing. A method's receiver counts nothing either, since the call binds it: Python's
first parameter of a method in a class body, `self` or `cls` under any name, Rust's `self`,
TypeScript's `this:` and Java's explicit `A this`. Go's receiver sits outside the list. A
Python `@staticmethod` has no receiver, whatever comment follows it on its line. [Differences from
Dendro.jl](divergences.md#a-grouped-go-declaration-counts-each-name) gives the measurement.

| Kind | Band | Default | Gate floor | Config |
| --- | --- | --- | --- | --- |
| scalar, per definition | `[5, 8]` | on | at 8 or more | `[bands]`, `[rules]` |

```console,excerpt
$ deadhead check --config examples/all-rules.toml examples/functions
examples/functions/complexity.py:41  can_ship  parameter_count 6 (warn)
```

### `boolean_complexity`

The most short-circuit operators (`&&`, `||`, `??`) joined into one expression in a unit.
Name the parts as variables or a predicate function.

| Kind | Band | Default | Gate floor | Config |
| --- | --- | --- | --- | --- |
| scalar, per unit | `[4, 6]` | on | at 6 or more | `[bands]`, `[rules]` |

```console,excerpt
$ deadhead check --config examples/all-rules.toml examples/functions
examples/functions/complexity.py:41  can_ship  boolean_complexity 6 (high)
```

### `return_count`

Return points in a definition. Many exits make the result hard to trace.

Off by default: the band wants tuning per project.

| Kind | Band | Default | Gate floor | Config |
| --- | --- | --- | --- | --- |
| scalar, per definition | `[4, 8]` | off | at 8 or more | `[bands]`, `[rules]` |

```console,excerpt
$ deadhead check --config examples/all-rules.toml examples/functions
examples/functions/complexity.py:1  shipping_band  return_count 13 (high)
```

### `npath`

Acyclic execution paths through a unit, which multiply with each sequential branch where
cyclomatic complexity adds.

NPath after Nejmeh's measure as PMD computes it: a sequence multiplies, a branch adds, and
each short-circuit operator (`&&`, `||`, `??`) in a condition adds a path. The count saturates where it would overflow.
An `if` arm or loop body written as a bare statement, with no braces, is a path like a block,
and so is an empty `then` arm ahead of an `else if`.
Off by default: the band wants tuning per project. Bash reads a loop's `do ... done` as its body
and each `case` arm as a case, but an `if` adds no path, since its arms are not block nodes. Ruby reads `then`, `else` and `do` as bodies; its
modifier forms (`g if a`) and a `begin`'s protected statements add no path.

| Kind | Band | Default | Gate floor | Config |
| --- | --- | --- | --- | --- |
| scalar, per unit | `[200, 1000]` | off | at 1000 or more | `[bands]`, `[rules]` |

```console,excerpt
$ deadhead check --config examples/all-rules.toml examples/functions
examples/functions/complexity.py:46  label  npath 512 (warn)
```

### `local_count`

Distinct local names a definition binds, a proxy for how much state a reader holds at once.

A name bound twice counts once, after pylint's `too-many-locals`. Off by default: the band
wants tuning per project.

| Kind | Band | Default | Gate floor | Config |
| --- | --- | --- | --- | --- |
| scalar, per definition | `[10, 15]` | off | at 15 or more | `[bands]`, `[rules]` |

```console,excerpt
$ deadhead check --config examples/all-rules.toml examples/functions
examples/functions/complexity.py:69  summary  local_count 12 (warn)
```

### `fan_out`

Distinct callables a unit invokes, read by name. High fan-out marks an orchestrator or a
unit doing several jobs.

A member call counts by its final name. In `.jsx` and `.tsx` files a capitalised element
counts as a call; [Differences from
Dendro.jl](divergences.md#the-port-parses-tsx-and-a-rendered-component-is-a-callee)
explains. Off by default: idiomatic corpora put their p99 anywhere from 9 to 26, so no
fixed band separates a smell from a legitimate orchestrator.

| Kind | Band | Default | Gate floor | Config |
| --- | --- | --- | --- | --- |
| scalar, per unit | `[12, 20]` | off | at 20 or more | `[bands]`, `[rules]` |

```console,excerpt
$ deadhead check --config examples/all-rules.toml examples/functions
examples/functions/complexity.py:69  summary  fan_out 13 (warn)
```

## Per-unit flags

Presence is the finding. A flag carries no band and reports at `high`, so every flag
reaches the gate floor.

### `identical_operands`

An operator applied to two identical operands, such as `x == x` or `a && a`, which is
almost always a typo for a different name. Operators where equal operands are ordinary
report nothing: `x + x`, `x * x`, `x ** x` and `x ^ x`, the shifts, the `x != x` NaN check
and Lua's `x ~= x`, Lua's `s .. s`, `x / x`, `x // x` and `x - x`, which numeric code writes
on purpose to build a NaN, a one or a zero, and `=>`.
Without types the rule cannot tell a float `x - x` from an integer one, so an integer typo
of that form goes unreported.

deadhead runs this rule from Lua it bundles: [`crates/deadhead-lua/lua/flags/identical_operands.lua`](https://github.com/MichaelHatherly/deadhead/blob/main/crates/deadhead-lua/lua/flags/identical_operands.lua).

| Kind | Band | Default | Gate floor | Config |
| --- | --- | --- | --- | --- |
| flag | none | on | always | `[rules]` |

```console,excerpt
$ deadhead check --config examples/all-rules.toml examples/functions
examples/functions/flags.py:5  identical_operands (high)
```

### `duplicate_branches`

A conditional whose branches are all identical, so the condition decides nothing.

Arms are compared from their first statement, so a keyword a grammar keeps inside the arm,
Ruby's `else`, does not tell two arms apart. A Ruby `case` is compared like an `if`, its
`when` arms and `else` alike, and so are a Python `match` and an Elixir `case` or `cond`. An
Elixir `receive` takes the message its arm matches out of the mailbox, so it is never
compared. Any other `switch` or `match` is never compared: its arms hold statements or an
expression, a block only sometimes. A PHP `if` arm written as a bare statement compares
with a braced one.

A chain of `elif` arms, or a `case`, is compared only when it has an `else` or an arm that
matches anything, and only when every arm holds code. Otherwise a value that no arm takes,
or that takes an empty arm, runs nothing, so the condition still decides whether the code
runs. A Ruby `case` with only `when` arms is never reported, nor is a Python `if c: g()`
followed by `elif d: g()` with no `else`. A Python `match` compares its `case` arms when one
is `case _:` or a bare capture. An Elixir `cond` takes any truthy literal arm, such as
`true ->` or `:else ->`, as its default.

deadhead runs this rule from Lua it bundles: [`crates/deadhead-lua/lua/flags/duplicate_branches.lua`](https://github.com/MichaelHatherly/deadhead/blob/main/crates/deadhead-lua/lua/flags/duplicate_branches.lua).

| Kind | Band | Default | Gate floor | Config |
| --- | --- | --- | --- | --- |
| flag | none | on | always | `[rules]` |

```console,excerpt
$ deadhead check --config examples/all-rules.toml examples/functions
examples/functions/flags.py:9  duplicate_branches (high)
```

### `empty_body`

A definition whose body does nothing. Fill it in, delete it, or say why it is empty in a
comment.

A bodyless declaration, such as an interface method, is not empty. Neither is a body whose
work happens in the signature: a constructor's member-initializer list or promoted parameters,
or the trait bounds of a Rust function taking no arguments, such as
`fn assert_send_sync<T: Send + Sync>() {}`, which the compiler checks at each call.

deadhead runs this rule from Lua it bundles: [`crates/deadhead-lua/lua/flags/empty_body.lua`](https://github.com/MichaelHatherly/deadhead/blob/main/crates/deadhead-lua/lua/flags/empty_body.lua).

| Kind | Band | Default | Gate floor | Config |
| --- | --- | --- | --- | --- |
| flag | none | on | always | `[rules]` |

```console,excerpt
$ deadhead check --config examples/all-rules.toml examples/functions
examples/functions/flags.py:15  placeholder  empty_body (high)
```

### `empty_catch`

A catch clause that discards the error it caught, so a failure passes silently.

A comment in the handler saying why explains it, as one does an empty body.

A handler counts as empty when it holds nothing, or holds only a no-op: Python's `pass` or
`...`, Ruby's `nil`, or Julia's `nothing`. The last two are the value an empty handler
returns anyway. Idioms that discard an error with no handler at all, such as Ruby's
`x rescue nil`, PHP's `@f()`, Bash's `cmd || true` or Python's `contextlib.suppress`, are
deliberate and visible, so the rule leaves them to a project's own
[pattern rules](../how-to/patterns.md).

deadhead runs this rule from Lua it bundles: [`crates/deadhead-lua/lua/flags/empty_catch.lua`](https://github.com/MichaelHatherly/deadhead/blob/main/crates/deadhead-lua/lua/flags/empty_catch.lua).

| Kind | Band | Default | Gate floor | Config |
| --- | --- | --- | --- | --- |
| flag | none | on | always | `[rules]` |

```console,excerpt
$ deadhead check --config examples/all-rules.toml examples/functions
examples/functions/flags.py:22  empty_catch (high)
```

### `stub_marker`

A `TODO`/`FIXME`/`XXX`/`HACK` comment: work the author marked as unfinished.

deadhead runs this rule from Lua it bundles: [`crates/deadhead-lua/lua/flags/stub_marker.lua`](https://github.com/MichaelHatherly/deadhead/blob/main/crates/deadhead-lua/lua/flags/stub_marker.lua).

| Kind | Band | Default | Gate floor | Config |
| --- | --- | --- | --- | --- |
| flag | none | on | always | `[rules]` |

```console,excerpt
$ deadhead check --config examples/all-rules.toml examples/functions
examples/functions/flags.py:27  stub_marker (high)
```

### `return_in_finally`

A `return` inside a finally clause, which discards any error or earlier return in flight.

deadhead runs this rule from Lua it bundles: [`crates/deadhead-lua/lua/flags/return_in_finally.lua`](https://github.com/MichaelHatherly/deadhead/blob/main/crates/deadhead-lua/lua/flags/return_in_finally.lua).

| Kind | Band | Default | Gate floor | Config |
| --- | --- | --- | --- | --- |
| flag | none | on | always | `[rules]` |

```console,excerpt
$ deadhead check --config examples/all-rules.toml examples/functions
examples/functions/flags.py:35  return_in_finally (high)
```

### `unused_parameter`

A parameter that nothing in its unit references.

A use anywhere in the unit counts, a nested closure included. A name with a leading
underscore opts out, and so does a method's receiver, Python's `self` or `cls` under any
name, which `parameter_count` describes. So does a parameter declared unused by its
language's attribute: `[[maybe_unused]]` in C23 and C++, GNU's `__attribute__((unused))` in
C and C++ when written out rather than through a macro, `#[allow(..)]` or `#[expect(..)]`
naming an `unused` lint right before it in Rust. deadhead never reports a parameter inside a function type, a bodyless
declaration's parameters, or a TypeScript parameter property. A Python function whose body holds
only `...`, after an optional docstring, is a declaration too: a Protocol member or an
`@overload` signature. A Ruby method calling a bare `super`, which passes every argument on,
uses all its parameters, `super.merge(...)` included. Bash parameters carry no
names, so Bash reports nothing. The finding's label is the parameter's name, and its
location carries the column the name starts at.

A parameter list holding a parse error is not judged. A project macro standing in for a
qualifier, C's `xxh_u64 *XXH_RESTRICT acc`, parses with the macro as the parameter's name
and the real name in an `ERROR` node, so every name the list yields is suspect. A macro
after the name, `T const& lhs ATTR`, does the same with the `ERROR` node inside the
parameter. An `ERROR` node inside a nested parameter list, such as a function pointer's or
a default lambda's, leaves the outer list judged. Nor is the list of a C or C++ function
the parser ran past its end judged: when `#if` branches leave its braces unbalanced, the
function ends before the first function nested in it, but its real body may run on past
that point, as when two branches open `wmain` and `main` over one shared body. Only a list
declaring a name counts there. The report lists each such list after the findings, in the
text output's closing notes and in the JSON's `unjudged_parameters`, so the count stays
visible.

deadhead runs this rule from Lua it bundles: [`crates/deadhead-lua/lua/flags/unused_parameter.lua`](https://github.com/MichaelHatherly/deadhead/blob/main/crates/deadhead-lua/lua/flags/unused_parameter.lua).

| Kind | Band | Default | Gate floor | Config |
| --- | --- | --- | --- | --- |
| flag | none | on | always | `[rules]` |

```console,excerpt
$ deadhead check --config examples/all-rules.toml examples/functions
examples/functions/flags.py:38  [factor]  unused_parameter (high)
```

### `unused_local`

A local binding that nothing in its unit references.

A use anywhere in the unit counts, and a leading underscore opts out. A top-level binding
is `unreferenced`'s question instead. The finding's label is the local's name. PHP reports nothing.
A Bash local is a `local`, `declare` or `typeset` that assigns a value inside a function: a
bare assignment there writes the global of that name. In Rust a name read only inside
a format string counts as a use; [Differences from
Dendro.jl](divergences.md#rust-format-strings-main-commented-attributes-and-associated-types)
explains.

deadhead runs this rule from Lua it bundles: [`crates/deadhead-lua/lua/flags/unused_local.lua`](https://github.com/MichaelHatherly/deadhead/blob/main/crates/deadhead-lua/lua/flags/unused_local.lua).

| Kind | Band | Default | Gate floor | Config |
| --- | --- | --- | --- | --- |
| flag | none | on | always | `[rules]` |

```console,excerpt
$ deadhead check --config examples/all-rules.toml examples/functions
examples/functions/flags.py:43  [width]  unused_local (high)
```

### `broad_catch`

A catch-all handler, which also catches interrupts and exits. Catch the narrower error type
the code expects.

It flags a bare `except:` or `except BaseException`, Java's `catch (Throwable)`, C++'s
`catch (...)`, C#'s `catch` without a type or `when` filter, Ruby's `rescue Exception`,
PHP's `catch (Throwable)` and Elixir's `catch kind, value` whose kind is a variable or
`:exit`. It passes Python's `except Exception`, which lets interrupts
through.

| Kind | Band | Default | Gate floor | Config |
| --- | --- | --- | --- | --- |
| flag | none | on | always | `[rules]` |

```console,excerpt
$ deadhead check --config examples/all-rules.toml examples/functions
examples/functions/flags.py:50  broad_catch (high)
```

### `trivial_wrapper`

A definition whose body is one delegating call, a layer that adds a name and nothing else.
A body that leaves without returning, such as `raise E(x)`, `throw E(x)`, Go's `panic(x)` or
Bash's `exit`, delegates nothing and does not report, even when a call builds what it throws.
A call whose arguments branch, loop or handle an error is the function's logic and does not
report either: a Ruby `xs.each do ... end`, a JavaScript `forEach((k) => { if ... })` or a Go
`go func() { for ... }()` whose block or closure holds an `if`, a loop, a `rescue` or a
modifier such as `x.close unless x.closed?`, and Rust's `Some(match self { ... })`. Neither
does a call whose block or closure holds more than one statement, such as a test framework's
`describe('...', () => { it(...); it(...) })`; a comment counts as a statement, as it does in
the definition's own body. A block holding one statement, such as `xs.map { |k| self[k] }`,
still reports, and so does a conditional value such as `g(a || b)` or a ternary.

Off by default: its false-positive rate is higher than the flags that ship on.

deadhead runs this rule from Lua it bundles: [`crates/deadhead-lua/lua/flags/trivial_wrapper.lua`](https://github.com/MichaelHatherly/deadhead/blob/main/crates/deadhead-lua/lua/flags/trivial_wrapper.lua).

| Kind | Band | Default | Gate floor | Config |
| --- | --- | --- | --- | --- |
| flag | none | off | always | `[rules]` |

```console,excerpt
$ deadhead check --config examples/all-rules.toml examples/functions
examples/functions/flags.py:54  fetch  trivial_wrapper (high)
```

### `unreachable_after_jump`

Code after an unconditional `return`, `break`, `continue` or `throw` in the same block, or
after a call that never returns such as Rust's `panic!`, which never runs.

The calls that end a block are those the language guarantees never return: Rust's `panic!`,
`unreachable!`, `todo!` and `unimplemented!` and Go's `panic` builtin. A library exit such
as C's `exit`, Python's `sys.exit` or Julia's `error` is an ordinary name a program can
rebind, so it ends nothing. A label a `goto` lands on, in C, C++, Go or PHP, makes the code after it
reachable again. A Go label also names loops for `break` and `continue`, so it counts only
when a `goto` in the same function names it. A C or C++ preprocessor line runs nothing and is never reported, and the
rule reads through an `#if` block to the code inside, which is dead whenever it is compiled.
A Rust jump under `#[cfg(...)]` may be compiled out, so it ends nothing. A `switch` arm in C,
C++, Go, Java, JavaScript, TypeScript or PHP runs its statements in order like a block and is
read the same way, except that a jump closing the arm right after a jump, as in
`return x; break;`, runs nothing and is not reported.

One finding per block or arm, at the first statement that cannot run.

deadhead runs this rule from Lua it bundles: [`crates/deadhead-lua/lua/flags/unreachable_after_jump.lua`](https://github.com/MichaelHatherly/deadhead/blob/main/crates/deadhead-lua/lua/flags/unreachable_after_jump.lua).

| Kind | Band | Default | Gate floor | Config |
| --- | --- | --- | --- | --- |
| flag | none | off | always | `[rules]` |

```console,excerpt
$ deadhead check --config examples/all-rules.toml examples/functions
examples/functions/flags.py:60  unreachable_after_jump (high)
```

### `shadowed_variable`

A local binding that hides one of the same name in an enclosing scope.

A parameter counts as an enclosing binding. A local in a block or closure inside the body
hides it, such as Go's `x := 2` in an `if` within `func f(x int)`. A local in the body itself
rebinds the parameter, as Rust's `let x = x + 1;` does, and does not report, nor does a
closure's own parameter of the same name.

A Julia assignment in a nested scope rebinds and never reports, and so does a Python
assignment to a name its function declares `global` or `nonlocal`. A method local named like a
class attribute does, an idiom some codebases use routinely, so the rule is off by default.
A Rust `let` named like a method or associated const of its `impl` does not, since a bare
name never reaches either.
The finding's label is the shadowing local's name.

deadhead runs this rule from Lua it bundles: [`crates/deadhead-lua/lua/flags/shadowed_variable.lua`](https://github.com/MichaelHatherly/deadhead/blob/main/crates/deadhead-lua/lua/flags/shadowed_variable.lua).

| Kind | Band | Default | Gate floor | Config |
| --- | --- | --- | --- | --- |
| flag | none | off | always | `[rules]` |

```console,excerpt
$ deadhead check --config examples/all-rules.toml examples/functions
examples/functions/flags.py:67  [count]  shadowed_variable (high)
```

## Duplication

Computed across the corpus, within one language. A clone or reimplementation cluster lists
every member as a location, and the text report ends it with how far apart the members sit.

### `duplicate`

Code copied exactly, a whole function or a block, at every listed site. The value is the
number of copies. Extract the shared code once and call it from each site.

The scan ranks clusters by how far apart their copies sit. See [Duplicate
detection](../explanation/duplicates.md).

| Kind | Band | Default | Gate floor | Config |
| --- | --- | --- | --- | --- |
| corpus, per cluster | none | on | always | `[clones]` `min_size` |

```console,excerpt
$ deadhead check --config examples/all-rules.toml --library money=examples/library examples/clones
examples/clones/invoices.py:1  invoice_total  duplicate 2 (high) within one directory
    also at examples/clones/quotes.py:1  quote_total
```

### `near_duplicate`

Code copied with small edits at every listed site, matched by tree shape. The value is the
weakest pairwise similarity in the cluster, in percent. Extract the shared part and pass
what differs as parameters.

See [Duplicate detection](../explanation/duplicates.md). [Differences from
Dendro.jl](divergences.md#a-near-miss-reads-its-subtree-hashes-in-true-pre-order) lists
where a score can move by a few points.

| Kind | Band | Default | Gate floor | Config |
| --- | --- | --- | --- | --- |
| corpus, per cluster | none | on | always | `[clones]` `min_size`, `threshold`, `radius_factor` |

```console,excerpt
$ deadhead check --config examples/all-rules.toml --library money=examples/library examples/clones
examples/clones/invoices.py:11  parse_invoice_header  near_duplicate 85 (high) within one directory
    also at examples/clones/quotes.py:11  parse_quote_header
```

### `reimplementation`

Two units with the same rare vocabulary in different shapes, so one may rewrite the other.
The vocabulary is callee names and identifier words, and the value is the share of that
vocabulary the two hold in common, in percent. It is a proposal, off by default.

A pair the clone passes report, a caller and its callee, two same-named functions, and a
pair whose sizes differ by more than 2:1 never pair. See [Duplicate
detection](../explanation/duplicates.md).

| Kind | Band | Default | Gate floor | Config |
| --- | --- | --- | --- | --- |
| corpus, per cluster | none | off | always | `[rules]`, `[reimplementation]` `threshold` |

```console,excerpt
$ deadhead check --config examples/all-rules.toml --library money=examples/library examples/clones
examples/clones/invoices.py:23  retry_fetch  reimplementation 75 (high) within one directory
    also at examples/clones/quotes.py:24  fetch_json_with_backoff
```

### `library_duplicate`

A function whose code a configured library already provides. The value is the percentage of
your function the library code covers, and the label names the library function. A high
band means a public whole function matched: call it instead.

Needs a library, from `[libraries]` or `--library`. See [Duplication against a
library](../explanation/libraries.md). [Differences from
Dendro.jl](divergences.md#the-port-measures-a-library-match-in-top-level-code-against-the-whole-run)
covers a match in top-level code.

| Kind | Band | Default | Gate floor | Config |
| --- | --- | --- | --- | --- |
| corpus, per unit | none | on | a match against a public whole library function covering `library_gate_coverage` or more | `[rules]`, `[libraries]`, `[clones]` `library_gate_coverage`, `library_anchor_grain` |

```console,excerpt
$ deadhead check --config examples/all-rules.toml --library money=examples/library examples/clones
examples/clones/invoices.py:1  invoice_total  [money.total_with_tax public, money.py:1]  library_duplicate 100 (high)
```

### `library_near_duplicate`

A function that repeats library code with edits, matched by tree shape. The value is the
coverage of your function, in percent. It only proposes a match and never reaches the error
floor.

Needs a library, from `[libraries]` or `--library`. It always reports at `warn`: measured
against ten Julia projects, its precision was a third of the exact pass's. See [Duplication
against a library](../explanation/libraries.md).

| Kind | Band | Default | Gate floor | Config |
| --- | --- | --- | --- | --- |
| corpus, per unit | none | on | never | `[rules]`, `[libraries]`, `[clones]` `library_threshold`, `library_anchor_grain` |

```console,excerpt
$ deadhead check --config examples/all-rules.toml --library money=examples/library examples/clones
examples/clones/invoices.py:23  retry_fetch  [money.get_json public, money.py:23]  library_near_duplicate 91 (warn)
```

## Naturalness

Computed per language across the corpus.

### `unnatural`

Code that is surprising against the rest of the corpus: the cross-entropy of a unit's
tokens under an n-gram model of the corpus, in hundredths of a bit per token. Unusual code
is not wrong, but it is where a reviewer slows down.

deadhead models a language once the corpus holds 1000 of its tokens, and scores units of 30
tokens or more; a shorter one still trains the model. The example fires on its percentile
alone, so the text report lists it only under `--all`. See [Scoring and
metrics](../explanation/scoring.md).

| Kind | Band | Default | Gate floor | Config |
| --- | --- | --- | --- | --- |
| corpus, per unit | `[400, 500]` | on | at 500 or more | `[bands]` |

```console,excerpt
$ deadhead check --all --config examples/all-rules.toml examples/reading
examples/reading/hashing.py:1  checksum  unnatural 349 (ok; p100)
```

## Cohesion and placement

Read off the graph of units referencing units, within a file and across files. [Cohesion
and placement](../explanation/cohesion.md) explains each one.

### `low_cohesion`

A file holding several independent groups of definitions that never reference each other.
The value is the number of groups; each could be its own file.

The locations are one representative unit per group. A file with fewer than 5 units or
fewer than 40 lines is skipped, and so is a [test file](languages.md#test-files). See
[Cohesion and placement](../explanation/cohesion.md).

| Kind | Band | Default | Gate floor | Config |
| --- | --- | --- | --- | --- |
| corpus, per file | `[4, 6]` | on | at 6 or more | `[bands]`, `[low_cohesion]` |

```console,excerpt
$ deadhead check --config examples/all-rules.toml examples/audiences
examples/audiences/formats.py:1  read_csv  low_cohesion 6 (high)
    also at examples/audiences/formats.py:9  write_csv
    also at examples/audiences/formats.py:16  read_json
    also at examples/audiences/formats.py:23  write_json
    also at examples/audiences/formats.py:31  read_xml
    also at examples/audiences/formats.py:38  write_xml
```

### `scattered`

A file whose units each belong with a different other module. The value counts the modules
anchored elsewhere that its units are pulled toward.

Each location is one representative unit per community, and its label names the file
anchoring that community. deadhead skips a [test file](languages.md#test-files).

| Kind | Band | Default | Gate floor | Config |
| --- | --- | --- | --- | --- |
| corpus, per file | `[7, 10]` | on | at 10 or more | `[bands]` |

```console,excerpt
$ deadhead check --config examples/all-rules.toml examples/placement
examples/placement/utils.py:10  refresh_pricing  [belongs with pricing.py]  scattered 7 (warn)
    also at examples/placement/utils.py:14  refresh_stock  [belongs with stock.py]
    also at examples/placement/utils.py:18  refresh_email  [belongs with email.py]
    also at examples/placement/utils.py:22  refresh_audit  [belongs with audit.py]
    also at examples/placement/utils.py:26  refresh_search  [belongs with search.py]
    also at examples/placement/utils.py:30  refresh_export  [belongs with export.py]
    also at examples/placement/utils.py:34  refresh_billing  [belongs with billing.py]
```

### `split_audience`

A file whose definitions serve separate groups of consumers that share nothing. The value
is the number of groups; splitting the file along them shrinks every consumer's dependency.

deadhead scores a file only when two or more other files consume it. Each location is one
representative definition per audience, and its label names the consumers.

| Kind | Band | Default | Gate floor | Config |
| --- | --- | --- | --- | --- |
| corpus, per file | `[3, 5]` | on | at 5 or more | `[bands]` |

```console,excerpt
$ deadhead check --config examples/all-rules.toml examples/audiences
examples/audiences/formats.py:1  read_csv  [used by import_csv.py, report_csv.py]  split_audience 3 (warn)
    also at examples/audiences/formats.py:16  read_json  [used by import_json.py, report_json.py]
    also at examples/audiences/formats.py:31  read_xml  [used by import_xml.py, report_xml.py]
```

### `misplaced`

A unit whose references land mostly in one other file. The label names that file as its
suggested home, and the value is the share of its coupling there, in percent.

The second location is the suggested home. deadhead scores a unit only once its cross-file
references weigh 3 or more, and never a unit in a [test
file](languages.md#test-files). [Differences from
Dendro.jl](divergences.md#a-misplaced-units-suggested-home-names-the-earliest-of-tied-targets)
covers ties.

| Kind | Band | Default | Gate floor | Config |
| --- | --- | --- | --- | --- |
| corpus, per unit | `[60, 80]` | on | at 80 or more | `[bands]` |

```console,excerpt
$ deadhead check --config examples/all-rules.toml examples/layers
examples/layers/app/checkout.py:4  checkout  misplaced 100 (high)
    also at examples/layers/core/money.py:4  [most referenced: to_cents]
```

### `distant_definition`

A definition far from its nearest use in the same file. The value counts the top-level
definitions between them.

The second location is the nearest use. Off by default: turn it on with the band set to the
convention the project keeps. [Cohesion and
placement](../explanation/cohesion.md#within-file-placement) explains the default.

| Kind | Band | Default | Gate floor | Config |
| --- | --- | --- | --- | --- |
| corpus, per definition | `[25, 50]` | off | at 50 or more | `[bands]`, `[rules]` |

```console,excerpt
$ deadhead check --config examples/all-rules.toml examples/reading
examples/reading/contacts.py:1  clip  distant_definition 45 (warn)
    also at examples/reading/contacts.py:317  render  [nearest use of clip]
```

### `unreferenced`

A private definition that nothing reachable from the public surface references, matched by
name. It is likely dead code.

Name `roots` for entry points called from outside the scan. In Rust a crate root's `main`
is a root, in Go every `init` and package `main`'s `main`, and in Java the serialization
hooks and a class holding a test method. A JUnit `@MethodSource` string names the method it
calls; [Differences from
Dendro.jl](divergences.md#rust-format-strings-main-commented-attributes-and-associated-types)
lists the other Rust differences.

| Kind | Band | Default | Gate floor | Config |
| --- | --- | --- | --- | --- |
| corpus, per definition | none | on | always | `[unreferenced]` `roots` |

```console,excerpt
$ deadhead check --config examples/all-rules.toml examples/reading
examples/reading/contacts.py:5  _legacy_header  unreferenced (high)
```

## Dependencies and layout

Read off the graph of files depending on files, contracted by directory. A language without
a linkage query reports none of these. [Dependencies and
layout](../explanation/dependencies.md) explains each one.

### `back_edge`

References from one directory back into another when nearly all references between the two
run the other way, against the layering the code established. The value is the majority
direction's share, in percent; the locations are the import and each reference to move.

deadhead scores a pair only when its majority direction carries 10 references or more.

| Kind | Band | Default | Gate floor | Config |
| --- | --- | --- | --- | --- |
| corpus, per file edge | `[85, 95]` | on | at 95 or more, unless the directory pair spans more than 5 file edges | `[bands]` |

```console,excerpt
$ deadhead check --config examples/all-rules.toml examples/layers
examples/layers/core/money.py:1  back_edge 91 (warn)
    also at examples/layers/core/money.py:17  format_price
```

### `dependency_cycle`

Files that depend on each other in a cycle through their references. The value is the
number of files in the cyclic group; break the cycle at its weakest edge.

Each location is an edge to cut, with the label `cut -> <file>`. A cycle needing more than
6 cuts lists its busiest files instead, each with the label `tangled: <n> cuts`.

| Kind | Band | Default | Gate floor | Config |
| --- | --- | --- | --- | --- |
| corpus, per cycle | `[5, 10]` | on | at 10 or more | `[bands]` |

```console,excerpt
$ deadhead check --config examples/all-rules.toml examples/cycle
examples/cycle/ledger.py:1  cut -> customers.py  dependency_cycle 5 (warn)
```

### `hub`

A file that much of the corpus depends on and that depends on much of it, so a change
propagates both ways. The value is the smaller of its distinct fan-in and fan-out files.

deadhead reads hubs only in a corpus of 20 files or more. The locations after the first
propose a split, one definition per audience.

| Kind | Band | Default | Gate floor | Config |
| --- | --- | --- | --- | --- |
| corpus, per file | `[15, 30]` | on | at 30 or more | `[bands]` |

```console,excerpt
$ deadhead check --config examples/all-rules.toml examples/hub
examples/hub/session.py:18  hub 15 (warn)
    also at examples/hub/session.py:18  open_session  [used by api_0.py, api_1.py, api_2.py, +5 more]
    also at examples/hub/session.py:26  render_token  [used by view_0.py, view_1.py, view_2.py, +5 more]
```

### `incoherent_package`

A directory whose contents mostly belong to communities anchored in other directories. The
value is the share anchored elsewhere, in percent.

deadhead scores a directory only once it holds 3 units outside [test
files](languages.md#test-files), and a test unit counts toward no directory's score. The
locations pair each unit anchored elsewhere with the unit anchoring its community.

| Kind | Band | Default | Gate floor | Config |
| --- | --- | --- | --- | --- |
| corpus, per directory | `[50, 75]` | off | at 75 or more | `[bands]`, `[rules]` |

```console,excerpt
$ deadhead check --config examples/all-rules.toml examples/layout
examples/layout/misc/email_jobs.py:4  refresh_email  incoherent_package 100 (high)
    also at examples/layout/domain/email.py:1  email_load
    also at examples/layout/misc/pricing_jobs.py:4  refresh_pricing
    also at examples/layout/domain/pricing.py:1  pricing_load
    also at examples/layout/misc/stock_jobs.py:4  refresh_stock
    also at examples/layout/domain/stock.py:1  stock_load
```

### `divisible_package`

A directory whose children fall into independent groups that never became subdirectories.
The value is how self-contained the best group is, in percent; the label proposes the
folders.

deadhead scores a directory only once it holds 12 children. The first location's label says
how much of the directory the proposal places, and each folder follows with its size and
internal ratio. Warn is also the ratio a group needs to be proposed.

| Kind | Band | Default | Gate floor | Config |
| --- | --- | --- | --- | --- |
| corpus, per directory | `[60, 85]` | off | at 85 or more | `[bands]`, `[rules]` |

```console,excerpt
$ deadhead check --config examples/all-rules.toml examples/package
examples/package/shop/billing_0.py:8  [examples/package/shop, 12 of 12 children placed]  divisible_package 100 (high)
    also at examples/package/shop/billing_0.py:8  [6 children, 100% internal]
    also at examples/package/shop/shipping_0.py:8  [6 children, 100% internal]
```

## Names a project adds

A `[patterns.<name>]` or `[scripts.<name>]` table declares a rule whose name joins this
namespace. A directive suppresses it, `[rules]` switches it, and for a scalar `[bands]`
retunes it, as for a built-in. Its description is the pattern's `message` or the script's
`description`.

A name deadhead does not know warns wherever it appears, in a `deadhead-ignore` directive or a
`[bands]` or `[rules]` key, so a typo shows instead of silently disabling a check.
