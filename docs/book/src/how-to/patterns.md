# How to write a pattern rule

This guide adds a project rule for a shape deadhead has no metric for, tests it, and sets how
loud it is. A pattern rule is a tree-sitter query in a file beside the config. [Pattern query
syntax](../reference/pattern-syntax.md) lists every key, capture and predicate the steps use.

## Declare the rule

Name the rule in `.deadhead.toml` at the repository root and say what it reports:

```toml,file=.deadhead.toml
[patterns.string_compare]
message = "compares a value with a string literal; name the constant"
```

The declaration holds no language. One rule can have a query in each language the project
writes, and every query reports under this name and message.

## Write the query

Write the shape for each language in `.deadhead/patterns/<language>.patterns.scm`. The capture
names the rule a match reports under:

```scheme,file=.deadhead/patterns/python.patterns.scm
((comparison_operator (string) "==") @string_compare)
((comparison_operator "==" (string)) @string_compare)
```

A query names the grammar's node types, so find them in a parse of a sample file. `tree-sitter
parse sample.py` prints one, as does the playground on the tree-sitter website. Python keeps
`==` as an anonymous token inside `comparison_operator`, so one pattern per operand order
covers both.

## Run it

Pattern rules run with every scan:

```console,excerpt
$ deadhead check src
src/orders.py:6  string_compare (warn)
src/shipping.py:2  string_compare (warn)
```

A malformed query stops the scan with an error naming the file and line. Here the query names
a node type Python's grammar does not have:

```text,file=broken/python.patterns.scm
((comparison_operator (string_literal) "==") @string_compare)
```

```toml,file=broken.toml
patterns_dir = "broken"

[patterns.string_compare]
message = "compares a value with a string literal; name the constant"
```

```console,status=1
$ deadhead check --config broken.toml src
error: node type error at line 1 of broken/python.patterns.scm
```

deadhead also rejects a query that calls an unknown predicate, and one whose capture names no
declared rule.

## Pin it with a fixture

A query can compile and still match the wrong thing. Write a fixture that marks the lines the
rule must match, and leave unmarked the lines it must not:

```python,file=.deadhead/patterns/tests/python.py
if code == "TENOFF":  # deadhead-expect: string_compare
    pass
if "NZ" == country:  # deadhead-expect: string_compare
    pass
if code == other:
    pass
```

```console,excerpt
$ deadhead patterns test
Pattern rules match their fixtures.
```

On a disagreement the command prints one line per failure and exits 1. Each line names the
fixture line, the rule, and `expected but not matched` or `matched but not expected`. Run it in
CI beside `deadhead check`, and CI then fails a query edit that starts matching the wrong lines.

## Set how loud it is

A new rule reports at `warn`, below the gate. Set `severity = "high"` once the
project agrees the shape is an error, and `deadhead check --check` then fails on it.

A rule about how often something happens in one function reads better as a count. Declare it
a scalar with a band, and deadhead scores each unit's count against the band and the corpus, as
it scores `cyclomatic`:

```toml,file=.deadhead.toml
[patterns.string_compare]
message  = "compares a value with a string literal; name the constant"
severity = "high"

[patterns.magic_number]
message = "unnamed numeric literals in one function"
kind    = "scalar"
band    = [3, 5]
scope   = "callable"

[patterns.no_eval]
message = "calls `eval`"
guard   = true
```

```scheme,file=.deadhead/patterns/python.patterns.scm
((comparison_operator (string) "==") @string_compare)
((comparison_operator "==" (string)) @string_compare)
((integer) @magic_number (#not-any-of? @magic_number "0" "1"))
((call function: (identifier) @_f) @no_eval (#eq? @_f "eval"))
```

```console,excerpt
$ deadhead check src
src/orders.py:6  string_compare (high)
src/shipping.py:2  string_compare (high)
src/shipping.py:7  domestic_shipping  magic_number 3 (warn)
src/shipping.py:13  international_shipping  magic_number 5 (high)
```

deadhead warns after the scan about a rule that matched nothing anywhere, since a well-formed
query naming a shape that never occurs reads the same as clean code. `no_eval` names a shape
the project never writes, and silence is what it is for, so `guard = true` keeps it out of
that warning. It still reports the first `eval` anyone adds.

To stop a rule without deleting it, switch it off by name under `[rules]`:

```toml
[patterns.magic_number]
message = "unnamed numeric literals in one function"
kind    = "scalar"
band    = [3, 5]

[rules]
magic_number = false
```

`deadhead-ignore: string_compare` accepts one finding, as for any rule. [How to suppress a
finding](suppression.md) covers the directives.

## Share a rule across repositories

Put the query in `~/.config/deadhead/patterns/` and the declaration in
`~/.config/deadhead/config.toml`. Every repository reads both. A repository's own query wins
over the shared one for the same rule and language.

## When a query cannot say it

A query reads a node's kind, its text and the nodes around it. It cannot tell what a name is
bound to or what type a value has. Write a Lua rule for a check on bindings, such as "this
parameter is never read", as [How to write a Lua rule](lua-rule.md) shows. deadhead has no way to
write a check on types.
