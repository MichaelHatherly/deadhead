# Duplicate detection

Generated code copies itself. An agent asked for a second parser writes the first one again
with the names changed, and a reviewer reading the diff hunk by hunk never sees both copies at
once. deadhead reads the whole corpus, so it can. Three passes look for duplication, each
weaker in its evidence than the last:

- `duplicate`, code copied exactly up to names and literals;
- `near_duplicate`, code copied and then edited;
- `reimplementation`, code rewritten with a different shape but the same vocabulary.

All three compare structure and words, never meaning. None of them resolves a type or follows
a call, and each stays within one language.

## Exact clones

deadhead hashes each subtree by its node types and ignores the text, so renaming a variable or
changing a literal leaves the hash alone. A string literal hashes and counts as one node
whatever its text and escapes hold, a C++ raw string's delimiter and a heredoc's text
included; an interpolation inside it is code and keeps its own
shape. Comments drop out altogether, so a copy that gained a note is still a copy. Fragments that match this way are Type-2 clones in the clone-detection literature, and
they are what copy-paste-then-rename produces.

The same mechanism works at two scales. A whole function can be the copy, or one block, an
`if` body or a loop, copied between functions that otherwise differ. deadhead indexes every
subtree and keeps only the largest clone, so a duplicated function is reported once and not
again for every block inside it. A diff-scoped scan applies that rule after scoping: when
the edit leaves the function's first line alone, the function drops out of scope and the
largest clone the edit touched reports instead. A cluster of two or more copies comes back as one finding
that lists every member:

```console,excerpt
$ deadhead check examples/clones
examples/clones/invoices.py:1  invoice_total  duplicate 2 (high) within one directory
    also at examples/clones/quotes.py:1  quote_total
```

Small code coincides. Two one-line getters share a shape without one being a copy of the
other, so a whole function must hold at least `min_size` named nodes, 10 by default, to
anchor a clone. A block must hold twice that. A short block of boilerplate turns up across
unrelated code, while a whole function with control flow is already a meaningful unit. A
function with no control flow at all, a dispatch stub or a forwarding overload, is
boilerplate too, so its body has to clear the block floor. The signature does not count
toward it: a typed signature such as `pub fn get(&self, n: usize) -> Option<&usize>` is a
dozen named nodes on its own, and its size follows the types rather than the logic.

A function or block that is one statement with no control flow never anchors, whatever its
size. A test whose body is one call over a table of literal cases shares its shape with every
other table of that length, and two error returns building the same struct differ only in
their data. A copy of such a statement still reports inside a larger clone around it.

A lookup table never anchors either: a function or block that is one `match` or `switch`
mapping each case to a value, with no call, operator, assignment or other control inside.
Two maps from an enum's variants to their names differ only in the literals the hash leaves
out. Set
`min_size` under `[clones]` lower to widen the net, or higher to look only at large clones.

## Near-misses

Exact hashing misses the copy that was then edited. Two functions identical but for one added
statement hash differently and never meet. The `near_duplicate` pass compares each
function's subtree hashes in pre-order by their longest common subsequence, after NiCad. The
similarity is the length of that subsequence over the longer of the two sequences, and a pair
clusters when it reaches `threshold`, 0.85 by default.

The subsequence respects order where a multiset overlap would not. A reordering of the same
statements, or a small fragment matching inside a large function, scores low and stays out.
Comparing every pair of functions would be quadratic, so an index proposes candidate pairs
first. It files each function under its rarest few subtree hashes, enough of them that two
functions able to reach `threshold` always share one, the prefix filter of AllPairs. Each
candidate must then sit within one size band of the other and within a radius of it in
node-type counts, after DECKARD's vector query, and `radius_factor` widens or narrows that
radius. The index and the bands only propose; the subsequence is the verdict. The value is
the cluster's weakest pairwise similarity, in percent:

```console,excerpt
$ deadhead check examples/clones
examples/clones/invoices.py:11  parse_invoice_header  near_duplicate 85 (high) within one directory
    also at examples/clones/quotes.py:11  parse_quote_header
```

The two functions differ by one statement in a loop. Any block they share unchanged is an
exact clone too, but the pair already names both functions, so deadhead reports the block only
when it says something the pair does not: the block sits in only some of the members,
also appears outside them, or repeats within one member. Under `--base` or `--since` the
block yields only to a pair the scope keeps. [Differences from
Dendro.jl](../reference/divergences.md#a-near-miss-reads-its-subtree-hashes-in-true-pre-order)
covers a few scores that move by a point or two.

## Reimplementation candidates

A helper rewritten with a different shape shares no subtrees with the original, so both
structural passes miss it. A loop against straight-line code, or a `for` against a `while`,
leaves nothing to hash alike. What survives the rewrite is the vocabulary: the same callees,
and the same domain words in the identifiers. The `reimplementation` pass reads that and
nothing else.

Each function becomes a fingerprint of its callee names and the word fragments of its
identifiers. deadhead weights every term by its rarity in the scanned corpus, an inverse
document frequency it rebuilds on each scan. Two functions pair when the rare vocabulary they
share outweighs the rest of their combined vocabulary:

```console,excerpt
$ deadhead check --config examples/all-rules.toml examples/clones
examples/clones/invoices.py:23  retry_fetch  reimplementation 75 (high) within one directory
    also at examples/clones/quotes.py:24  fetch_json_with_backoff
```

Vocabulary is weaker evidence than structure. The finding proposes two functions that talk
about the same things in different shapes, so the pass is off by default. Turn it on and set
its one knob in `.deadhead.toml`:

```toml
[rules]
reimplementation = true

[reimplementation]
threshold = 0.6
```

Four gates keep the proposals worth reading:

- The clone passes keep the pairs they report, and this pass never repeats one.
- When one function calls the other by name, the two are a caller and its helper.
- Same-named functions never pair, since overloads and interface implementations share
  vocabulary legitimately.
- When the sizes differ beyond 2:1, the pair is a fragment against a whole.

Deliberately parallel families still pair. Per-language implementations of one operation are
vocabulary twins by design, and the pass reporting them is the mechanism working. Suppress
those with `deadhead-ignore: reimplementation`.

The weights come from the scanned corpus and nowhere else. A pretrained model would import
opinions the finding cannot explain, so deadhead uses none. The pass cannot see a rewrite
that also renames the domain vocabulary.

## Duplication against a library

The three passes above compare a corpus with itself. `library_duplicate` and
`library_near_duplicate` ask a different question: whether the author wrote something a
dependency already provides. [Duplication against a library](libraries.md) covers them.

## Ranking

Every cluster is ordered by how much of the system it implicates. deadhead contracts the corpus
by directory, groups the directories into communities by how they couple, and reads each
cluster's spread:

1. within one file;
2. within one directory;
3. within one community of directories;
4. across communities.

The text report prints the spread after the scores, and the widest spread comes first. Two
copies in one file are a tidy-up one reader makes in one sitting. Unrelated parts of the codebase
built their own copy when the two sit either side of a community boundary. That points at a
missing abstraction.

The spread orders the report and changes nothing else. A cluster's value, band and locations
are the same at any distance, so a duplicate never moves into or out of the gate floor
because of where its copies sit. A gate on that floor reads the same findings either way. [Differences from
Dendro.jl](../reference/divergences.md#the-report-prints-findings-sorted) says how the port
orders the passes against each other.
