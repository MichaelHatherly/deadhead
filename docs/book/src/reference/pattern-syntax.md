# Pattern query syntax

What a pattern rule's declaration, query file and fixture may contain. [How to write a pattern
rule](../how-to/patterns.md) walks through writing one.

## Where the files live

| File | Holds |
| --- | --- |
| `.deadhead.toml` | one `[patterns.<name>]` table per rule |
| `.deadhead/patterns/<language>.patterns.scm` | the rule queries for one language |
| `.deadhead/patterns/tests/<language>.<extension>` | a fixture for that language's rules |

`.deadhead/patterns` sits beside the repository's `.deadhead.toml`. A `patterns_dir` key in that
file moves it, resolved against the file's own directory. Rules shared across repositories go
in a `patterns` directory beside the user-global config, `~/.config/deadhead/patterns` by default
or `$XDG_CONFIG_HOME/deadhead/patterns`. deadhead reads both directories. The repository's query
wins for a rule both define in the same language.

`<language>` is a name from [Languages and limitations](languages.md). A `.tsx` file is
`typescript`, so `typescript.patterns.scm` covers both `.ts` and `.tsx` files, and a language
with no query file runs no pattern rules.

## Declaration keys

```toml
[patterns.empty_catch_binding]
message  = "`except` with no exception binding discards the error"
severity = "high"

[patterns.magic_number]
message = "unnamed numeric literals in one function"
kind    = "scalar"
band    = [5, 10]
scope   = "callable"
```

| Key | Values | Default | Meaning |
| --- | --- | --- | --- |
| `message` | string | required | what the rule says when it fires |
| `severity` | `"warn"`, `"high"` | `"warn"` | the band a flag rule's finding carries |
| `kind` | `"flag"`, `"scalar"` | `"flag"` | report each match, or count matches per unit |
| `band` | `[warn, high]` | required for a scalar | the scalar's absolute band; a flag rejects it, and `warn` must be 1 or more |
| `scope` | `"any"`, `"callable"` | `"any"` | which units a scalar counts in: every unit, or callables only |
| `guard` | boolean | `false` | `true` when matching nothing is the wanted result |

A flag rule reports one finding per matched node at its `severity`. A scalar rule counts its
matches per unit and scores the count against its `band` and the corpus percentile. Like every
built-in scalar, it leaves a nested callable's matches to that callable. `[bands]` retunes a scalar's band and
`[rules]` switches either kind off, by the rule's name, as for a built-in.

The MCP server's [`explain`](mcp.md#explain) tool returns the `message` for a finding. An unknown key warns; a
missing `message`, a value outside the listed ones, and a band on a flag are config errors.

deadhead reports a rule that matched nothing anywhere in the corpus after the scan, unless the
rule is a guard:

```text
warning: pattern rule(s) matched nothing: no_such_shape
```

## Captures

```scheme,grammar=python
; A capture names the rule a match reports under.
(except_clause) @bare_except

; `.not` subtracts from the rule of the same name, by node identity.
(except_clause (identifier)) @bare_except.not

; A `_` prefix marks a helper a predicate reads, never a rule.
((call function: (identifier) @_f) @eval_call (#eq? @_f "eval"))
```

| Capture | Meaning |
| --- | --- |
| `@rule` | a match the rule reports, at the captured node |
| `@rule.not` | a node removed from `@rule`'s matches when both capture the same node |
| `@_name` | a node a predicate reads; it reports nothing |

Several patterns may share one capture name, and their matches add up, so one rule can carry
several spellings of a shape. Every capture other than a helper must name a declared rule. A
capture naming no `[patterns.<name>]` table is an error, which catches a typo and a helper that
lost its underscore.

## Predicates

A predicate filters the matches of the pattern it sits in. A predicate deadhead does not know is
an error when the query loads, naming the ones it does.

| Predicate | Arguments | Holds when |
| --- | --- | --- |
| `#eq?` | capture, then a string or a capture | the capture's text equals the string, or the other capture's text |
| `#not-eq?` | as `#eq?` | the texts differ |
| `#any-eq?` | as `#eq?` | some node of a quantified capture equals |
| `#any-not-eq?` | as `#eq?` | some node of a quantified capture differs |
| `#match?` | capture, regex | the regex finds a match in the capture's text |
| `#not-match?` | capture, regex | the regex finds none |
| `#any-match?` | capture, regex | the regex matches some node of a quantified capture |
| `#any-not-match?` | capture, regex | the regex misses some node of a quantified capture |
| `#any-of?` | capture, strings | the capture's text is one of the strings |
| `#not-any-of?` | capture, strings | the capture's text is none of them |
| `#has-ancestor?` | capture, node kinds | some ancestor of the node is one of the kinds |
| `#not-has-ancestor?` | capture, node kinds | no ancestor is |
| `#has-parent?` | capture, node kinds | the node's parent is one of the kinds |
| `#not-has-parent?` | capture, node kinds | its parent is none of them, or it has no parent |
| `#has-previous-sibling?` | capture, node kinds | the sibling just before the node, named or anonymous, is one of the kinds |
| `#not-has-previous-sibling?` | capture, node kinds | it is none of them, or the node is a first child |
| `#nearest-ancestor?` | capture, a wanted kind, other kinds | the closest ancestor of any listed kind is the first one listed |
| `#not-nearest-ancestor?` | capture, a wanted kind, other kinds | it is another one, or no ancestor is of a listed kind |
| `#ancestor-match?` | capture, node kind, regex | some ancestor of that kind has text the regex matches |
| `#not-ancestor-match?` | capture, node kind, regex | no ancestor of that kind has |
| `#has-descendant?` | capture, node kinds | some node below the capture, named or anonymous, is one of the kinds |
| `#not-has-descendant?` | capture, node kinds | no node below it is |
| `#has-between?` | two captures, node kinds | some node after the first capture and before the second is one of the kinds |
| `#not-has-between?` | two captures, node kinds | no node between them is |
| `#structure-eq?` | two captures | the two subtrees are the same code |
| `#not-structure-eq?` | two captures | they differ |
| `#is?` | optional capture, property | the node is `named`, `missing` or `extra` |
| `#is-not?` | optional capture, property | it is not |
| `#set!` | key, optional value | always; deadhead reads no property it sets |

An ancestor is a strict one, never the node itself, and a descendant lies strictly below it.
On a capture a quantifier (`+`, `*`) binds to several nodes, `#eq?`, `#match?`, `#any-of?`
and their negations must hold for every node.

The `any-` forms hold when some node passes, so on a capture that bound no node they fail
where `#eq?` and `#match?` hold. Against a second capture, `#eq?` and `#any-eq?` pair the two
captures' nodes in order.

`#structure-eq?` compares node kinds, child for child with anonymous tokens included, and the
text of each leaf. Spacing between tokens drops out of the comparison, and a renamed operand
does not:

```scheme,grammar=python
((if_statement
   condition: (_) @_a
   alternative: (elif_clause condition: (_) @_b)) @repeated_condition
 (#structure-eq? @_a @_b))
```

That reports `if a == b:` followed by `elif a  ==  b:`, and not one followed by
`elif a == c:`.

The tree predicates read the tree around a capture:

```scheme,grammar=python
((call function: (identifier) @_f) @print_in_loop
 (#eq? @_f "print")
 (#has-ancestor? @print_in_loop "for_statement" "while_statement"))

((return_statement) @return_in_loop
 (#nearest-ancestor? @return_in_loop "for_statement" "function_definition"))

((call) @call_in_test
 (#ancestor-match? @call_in_test "function_definition" "^def test_"))

((except_clause) @silent_handler (#not-has-descendant? @silent_handler "call"))
```

A `.not` capture and a negated predicate answer different questions. `.not` removes a narrower
shape anchored at the same node, such as an `except` that binds a name. A negated predicate
asks about what encloses the node or sits below it, which no shape at the same anchor reaches.

`#match?` and the other regex predicates compile their pattern with Rust's `regex` crate,
which has no lookaround and no backreferences. A pattern using either is an error when the
query loads. [Differences from Dendro.jl](divergences.md#pattern-regexes-are-rust-regexes)
covers this.

Cost grows with what a predicate reads. Prefer `#eq?` and `#any-of?` to `#match?` where both
work. `#has-descendant?` walks the whole subtree under its capture on each match, where the
ancestor predicates walk only its depth, so pair it with a narrow capture.

A project can add predicates of its own in Lua: a `[scripts.<name>]` table with `stage =
"predicate"` registers `#<name>?`. [Lua scripting API](lua.md#test) documents the function
it defines.

## Fragments

A `; fragment:` comment names a piece of query text, and `@name` splices it wherever a capture
of that name would go:

```scheme,grammar=python
; fragment: loops = [(while_statement) (for_statement)]

@loops @any_loop
(function_definition body: (block @loops)) @loop_in_function
```

A definition runs to the end of its line. Expansion is one level deep, so a reference inside a
fragment stays as written. A fragment may not share its name with a declared rule. An error
inside an expanded fragment names the fragment, the line defining it and the line using it.

## Fixtures

A fixture is a source file in a `tests/` folder beside the queries, named after its language
with one of that language's extensions: `tests/python.py`, `tests/cpp.cc`, `tests/cpp.hpp`,
`tests/typescript.tsx`. A file whose stem is not a language name, or whose extension the
language does not claim, is skipped.

A comment starting `deadhead-expect:` marks the line it sits on with the rules that must match
there, separated by commas:

```python
try:
    run()
except:  # deadhead-expect: bare_except
    pass
except ValueError as e:
    log(e)
```

`deadhead patterns test` checks every rule against every fixture of a language its queries
cover. It fails a rule on two kinds of line:

- `expected but not matched`: a marked line the rule missed;
- `matched but not expected`: an unmarked line the rule matched.

deadhead reports a match at the line its captured node starts on, so mark a rule capturing a
whole function on the `def` line. Mark a scalar rule at each match, as for a flag. A rule with
no fixture passes.

[Command line](cli.md#deadhead-patterns-test) lists the command's options and exit codes.
