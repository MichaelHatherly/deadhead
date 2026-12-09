# Scoring and metrics

deadhead is a cheap, automatic gate for code nobody has read closely yet. An agent can emit a
200-line function with five levels of nesting and a swallowed exception, and nothing
complains. deadhead complains. It parses each file, measures each function, and points at the
ones that want a second look. It does not decide the code is wrong. It decides where a
reviewer should spend attention first.

## Syntax, not a compiler

deadhead never builds or runs the code it reads. Tree-sitter parses each file, and every
metric counts nodes in the resulting tree. deadhead therefore works on a half-finished branch
and on a file that does not compile. It also covers a dozen languages with one set of
metric definitions.

The cost is precision. Every metric is a structural approximation: cyclomatic complexity
counts branch nodes and never analyses control flow. deadhead trades that precision for
breadth, and every design choice on this page protects the trade.

A tree-sitter query per language maps abstract concepts to that language's node types:
decision points, nesting, comments, catch clauses, parameters. The metrics read the
concepts and never a node type, so a metric defined once runs in every language. A
language that lacks a capture reports nothing for the metric that needs it. Bash names no
parameters, so it reports no `unused_parameter`.

Names resolve the same shallow way. deadhead matches a reference to the definition it
lexically names, within a file and across the `import` and `include` edges a file
declares. It never works out a value's type or which method a call dispatches to. A
request to make a metric smarter by reaching for types gives up the bargain, so the
answer is a better query or a suppression.

## Two scores

deadhead judges each scalar against two standards:

- a fixed band, `[warn, high]`, the same in every codebase;
- the value's percentile in the corpus being scanned.

A finding fires when either one does, and the report prints both:

```console,excerpt
$ deadhead check --config examples/all-rules.toml examples
examples/functions/complexity.py:1  shipping_band  cyclomatic 13 (warn; p100)
```

`warn` is the band reading and `p100` the percentile. Neither score works alone. The band
alone misses the outlier in a uniformly weak codebase, where nothing crosses the line but
one function sits far above its neighbours. The percentile alone calls a uniformly weak
codebase fine, since its median matches itself. Each score closes the trap the other
leaves open.

A finding can fire on its percentile alone. This function stays under the absolute band
for naturalness but reads as the most surprising code in its corpus:

```console,excerpt
$ deadhead check --all --config examples/all-rules.toml examples/reading
examples/reading/hashing.py:1  checksum  unnatural 349 (ok; p100)
```

The text report leaves such findings out unless `--all` asks for them, and closes with a
count of what it left out. The worst few percent of a corpus always exist, so a list of
them is the long tail of triage, never the first thing to read. The JSON keeps them, and
the language server, the agent hooks and the MCP server leave them out by the same rule.

A percentile needs enough readings to mean something. Under 20 readings of a metric in one
language, the highest few rank at the top whatever their value, so deadhead reads that metric
on its band alone there. It also skips the rank of a metric whose readings are mostly 0 or
1, where a single occurrence would already reach the cut, and of a metric whose readings
tie so heavily at the top that the cut leaves out under half the readings it is set to: 35
functions of one length in a 40-function scan would otherwise all rank at p100. In each
case the finding's `percentile` is `null`, and the MCP server's `explain` says which reason
applies.

A corpus pass, which scores a file, a directory or a directory pair rather than a function,
withholds its rank on the same rule. It ranks once it has scored the few entries its pass
declares, five files for `scattered` and twenty for `hub`, and the tie and crowding tests
are the per-unit ones unchanged. Without them nine files that each read 1 for `scattered`
would all rank at p100 and all be reported, though not one of them reaches the band.

## The bands are a standard

The bands are targets drawn from common complexity guidance, so a weak codebase has
something to improve toward beyond its own median. They are opinions, and a project can
retune them in `.deadhead.toml`. deadhead never derives them from the corpus: the percentile is
the reading the corpus supplies.

Only the flagging opinions are configurable: the bands, the percentile `cut`, the clone
thresholds, the file-size floor of `low_cohesion`, which rules run, and which libraries a
scan compares against. The other corpus floors stay fixed, below which
deadhead takes no reading, and so do the internals of the naturalness model.
[Configuration file](../reference/configuration.md) lists the keys.

## The gate floor

The percentile ranks a corpus against itself, so the worst few percent always exist. A gate
on it could never pass. The gate floor is the findings at the `high` band instead, every
flag among them, and a codebase can empty it. `deadhead check --check` fails on the floor, and
`--since` narrows it to the findings a change introduced. A finding fired by its percentile
alone stays in the report and out of the gate.

## What the per-unit metrics read

Cyclomatic complexity counts decision points. Cognitive complexity weights the same points
by the nesting they sit under, so a deeply nested function scores worse than a flat one
with the same number of paths. It charges a `switch` once and not once per case. NPath
multiplies the paths of sequential branches, so it catches the run of independent `if`
statements that the other two rate as moderate.

The length, parameter, return and local counts measure definitions only. Top-level code has
no signature and no boundary its author drew, so these rules stay quiet there.

A definition's length runs from the line its parameter list opens on to its last line. Decoration
before the signature never counts, whatever the grammar does with it: a Java annotation or
PHP attribute sits inside the definition's node, a Python decorator or C++ template header
outside, and a C return type on a line of its own before the name. Counting from the node's
first line would charge two identical bodies differently by language.

A closure folds into the function around it: Go's `func` literals, Python's `lambda`, Rust
closures, Java and C++ lambdas, PHP closures and Ruby blocks are part of the function a
reviewer reads, so their branches, short-circuits and `return`s count there. JavaScript and
TypeScript function expressions and arrow functions are units of their own, as in Dendro.jl:
those languages pass whole components and handlers as callbacks, and folding them in would
fold most of a module into the call that registers it.

`unused_parameter` and `unused_local` read the lexical bindings. A parameter or local whose
name nothing in its unit references is dead weight. The test is by name over the whole unit,
the conservative reading, so a same-named reference in a nested closure counts as a use. A
leading underscore opts a name out, the convention most languages share for a deliberate
unused binding. A top-level binding is `unreferenced`'s question, and an empty body is
`empty_body`'s, so neither double-reports.

`broad_catch` flags only the handlers that also swallow interrupts and exits, such as
Python's bare `except:` and Java's `catch (Throwable)`. Python's `except Exception` is
merely wide, and the rule leaves it alone.

## Rules that wait to be asked

Some rules ship off. Each one has a reason a fixed default would mislead:

- `return_count`, `npath` and `local_count` want a band tuned to the project.
- `trivial_wrapper` reports more false positives than the flags that ship on.
- `shadowed_variable` reads a name collision that some idioms make routine, such as a
  method local named like a class attribute.
- `fan_out` has no band that separates a smell from a legitimate orchestrator. Idiomatic
  corpora put their p99 anywhere from 9 to 26.
- `reimplementation`, `library_duplicate` and `library_near_duplicate` propose candidates
  rather than measure defects.
- `distant_definition`, `incoherent_package` and `divisible_package` propose a
  rearrangement rather than a bounded edit.

[Metrics and rules](../reference/metrics.md) lists every rule with its default.

## Naturalness

`unnatural` scores how surprising a unit's tokens are. deadhead builds a trigram model of each
language's tokens across the corpus and reads each unit's cross-entropy under it, in bits
per token. The corpus model mixes with a model of the unit's own file, after Tu et al., "On
the Localness of Software". The mix reads a function against its file's idiom as well as the
corpus's, which sharpens real outliers and quiets patterns a whole file shares.

Surprise correlates with bugs, and unusual code is where a reviewer slows down. The model
needs 1000 tokens of a language before it scores anything. A unit shorter than 30 tokens
trains the model and goes unscored: its score would be a mean over a handful of trigrams,
and at that length the noise alone reaches the band. The value is in centibits, so the
default band of `[400, 500]` is 4 and 5 bits per token.

## Honest over silent

An inline `deadhead-ignore` directive accepts one finding without muting the tool. deadhead marks
a suppressed finding and keeps it, so the count stays visible, and the JSON report still
lists it. A directive or config key naming a metric deadhead does not know prints a warning,
so a typo cannot silently turn a check off. deadhead also reports a pattern rule that matches
nothing anywhere in the corpus, unless its author declared it a
[guard](../how-to/patterns.md#set-how-loud-it-is). [How to suppress a
finding](../how-to/suppression.md) shows the directives.

## Readings across the corpus

The scalars and flags above read one unit at a time. Other metrics read the corpus as a
whole:

- [Duplicate detection](duplicates.md) covers code copied between functions and files.
- [Cohesion and placement](cohesion.md) covers whether a unit sits in the right file.
- [Dependencies and layout](dependencies.md) covers files depending on files.
