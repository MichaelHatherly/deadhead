# How to suppress a finding

This guide accepts findings deadhead reports on code that is fine in context, without
muting the rule for everything else. Use an inline directive for code you own, and an
ignore pattern for a tree you do not, such as vendored or generated source.

## Accept one finding with a directive

Put a `deadhead-ignore` comment on the flagged line, or on the line directly above it, and
name the metric it accepts:

```python,file=src/receipt_row.py
# deadhead-ignore: parameter_count
def receipt_row(name, sku, price, quantity, discount, total):
    return f"{name} {sku} {price} {quantity} {discount} {total}"
```

```console
$ deadhead check src
No findings.
```

`receipt_row` takes six parameters, over the warning threshold of five, and the report
leaves its finding out. Every other metric still runs on that function.

deadhead reads the directive from comment nodes, so it works in every supported language
with that language's comment syntax:

```rust
// deadhead-ignore: parameter_count
fn receipt_row(name: &str, sku: &str, price: u32, quantity: u32, discount: u32, total: u32) {}
```

The forms are:

| Directive | Suppresses |
| --- | --- |
| `deadhead-ignore` | every finding on its comment's lines and the line below |
| `deadhead-ignore: cyclomatic, parameter_count` | only the named metrics, on its comment's lines and the line below |
| `deadhead-ignore-file` | every finding in the file |
| `deadhead-ignore-file: low_cohesion` | only the named metrics, in the whole file |

Name the metric whenever you can. A bare `deadhead-ignore` also hides every finding a later
edit adds to the same line.

A directive names an active rule, a relational metric such as `low_cohesion`, or a rule
the project declares in its own config. An unknown name prints a warning naming the file
and line, so a typo never disables a check by accident:

```text
warning: src/receipt_row.py:1: unknown metric `paramter_count` in suppression directive
```

In a block comment that spans several lines, such as a doc comment, the directive may sit
on any of its lines, and it reaches the line below the comment's last:

```java
/**
 * Builds one receipt row.
 * deadhead-ignore: parameter_count
 */
String receiptRow(String name, String sku, int price, int quantity, int discount, int total) {
```

The directive must open its comment: only comment punctuation and whitespace may come
before it. deadhead therefore reads no directive from a comment that mentions
`deadhead-ignore` mid-sentence, and the code under it stays checked.

## Accept a finding with several sites

Some findings name more than one site, and the metric decides which of them a directive
has to sit at:

| Finding | Accepted by a directive at |
| --- | --- |
| `dependency_cycle`, `reimplementation` | any one of its sites |
| `duplicate`, `near_duplicate` | every one of its sites |
| every other finding | its first site |

Each copy of a clone is its own edit, so a directive accepts only the copies present when
it was written. A copy added later carries no directive, and the cluster reports again with
every copy listed. A cluster accepted at some copies but not all stays in the report and
the gate, and the report names the copies still missing a directive:

```text
src/a.py:2  total  duplicate 2 (high) within one directory
    also at src/b.py:1  total
    accepted at 1 of 2 sites: add `deadhead-ignore: duplicate` at src/b.py:1 to accept it
```

In `--format json` each accepted site of such a cluster carries `"accepted": true`.
`library_duplicate` and `library_near_duplicate` name one site of your own, so the directive
goes there.

A cycle is one structure. When it is too tangled to name the edges that break it, it lists
its busiest files, and an edit elsewhere in the cycle can change which files those are. Put
the directive in the file most central to the cycle, the one least likely to leave it, as a
`deadhead-ignore-file: dependency_cycle`, since the line a tangle names in a file can move as
well.

The Stop hook and `explain` repeat the rule for the finding in front of them.

## Accept a file that is meant to be a grab bag

`low_cohesion` flags a file whose functions fall into unrelated groups. When the file is a
deliberate collection of helpers, accept it once at the top:

```python
# deadhead-ignore-file: low_cohesion
```

## Check what you suppressed

The text report and `--format github` leave suppressed findings out, and the text report
ends with how many it left out. `--format json` keeps every one, marked
`"suppressed": true`, so a review can list them:

```console
$ deadhead check --format json src
```

A suppressed finding also lifts the gate: `deadhead check --check` and the ratchet ignore it.

## Leave a vendored or generated tree out

A directive mutes code from inside it. For a tree you do not own, exclude it by path in
`.deadhead.toml` at the repository root:

```toml,file=.deadhead.toml
ignore = ["vendor/", "deps/**", "*_pb2.py"]
```

```console
$ deadhead check .
```

deadhead drops an ignored file before parsing it, so the file adds nothing to the findings or
the baseline. That matters even under `--base`: an unchanged vendored tree never shows
in the findings, but left in the corpus it would still shift every percentile.

The patterns follow gitignore rules, matched against each path relative to the scanned
root:

- `*` and `?` stop at a `/`, and `**` spans directories.
- A trailing `/` matches directories only.
- A leading `/`, or a `/` before the last character, anchors the pattern to the root.
  Otherwise it matches at any depth.
- A leading `!` re-includes a path. As in gitignore, `!` cannot bring back a file under an
  excluded directory.

A generated or vendored file needs no pattern either: deadhead skips a file `.gitattributes`
marks `linguist-generated` or `linguist-vendored`, or whose header says it was generated, and
lists it in the report. [Generated, vendored and oversized
files](../reference/configuration.md#generated-vendored-and-oversized-files) gives the markers. A git submodule needs no pattern: deadhead never walks into a directory holding a `.git`
entry, so another repository's code is left out on its own. Nor does a path git ignores:
inside a repository the walk skips what git's ignore rules leave out, `node_modules/`
included.

Patterns apply to the files inside a scanned directory. deadhead always scans a file you
name on the command line. It also scans a directory you name directly: `deadhead check
vendor` reads `vendor` even with `vendor/` in the list, because the patterns match
relative to the root you named.
[Differences from Dendro.jl](../reference/divergences.md#ignore-patterns-read-brackets-as-gitignore-does)
lists the two pattern forms the port reads differently from Dendro.jl.
