# Duplication against a library

Every other reading deadhead makes judges one corpus against itself. The library passes ask
whether the author wrote something a dependency already does for them. A generated diff adds a
40-line `chunk_by` helper, the project already depends on a package exporting one, and nothing
else in a review points at the overlap. Given the dependency's source, deadhead reports the
helper and names the library function to call instead. [How to compare against a
library](../how-to/libraries.md) shows how to point it at one.

## A library is read and never judged

A library is a reference corpus. deadhead parses it into an index of anchors, each a whole
function or a block inside one, and compares your code against that index. The library takes
part in nothing else:

- not the baseline, so a dependency ten times your project's size leaves your percentiles
  alone;
- not name resolution, so no reference of yours resolves across the package boundary;
- not the unit graph or the file graph;
- not the per-file rules, so nobody sees findings about code they cannot edit;
- not the corpus a diff-scoped scan is built over.

Folding the dependency in as one more scanned root would break each of those.

## What a finding says

A finding has one location, always in your code. Every library fact goes in its label:

```console,excerpt
$ deadhead check --library money=examples/library examples/clones
examples/clones/invoices.py:1  invoice_total  [money.total_with_tax public, money.py:1]  library_duplicate 100 (high)
examples/clones/invoices.py:14  parse_invoice_header  [money.parse_header public, money.py:14]  library_duplicate 56 (warn)
examples/clones/invoices.py:23  retry_fetch  [money.get_json public, money.py:23]  library_near_duplicate 91 (warn)
```

The label names the library-qualified symbol, whether it is public in that library, and where
it sits under the library's root. A finding names up to three matches, best first, and counts
the rest.

The library side stays out of the locations for two reasons. A diff-scoped scan builds its
scope over your corpus alone, and a location outside it has nowhere to point. The gate's
ratchet keys a finding by its locations and ignores the label. Upgrading a dependency moves
the library's path but changes no key, so the ratchet never re-reports an unchanged finding.

The value is coverage: how much of your enclosing function the matched code is, in percent.
Your whole 30-node function matching a 200-node library function scores 100, because all of
what you wrote already exists. A 30-node block inside your 200-node function scores 15. The
number grows with how much code the edit would delete. [Differences from
Dendro.jl](../reference/divergences.md#the-port-measures-a-library-match-in-top-level-code-against-the-whole-run)
covers a match in top-level code.

## Two passes

`library_duplicate` is the exact pass. It indexes every library anchor by its subtree hash and
looks up each of your anchors, so its cost per anchor does not grow with the library. A
maximality filter keeps the largest match, and deadhead reports a duplicated function once, not
again for each block inside it.

`library_near_duplicate` is the near pass. An index over subtree hashes proposes candidate
pairs of whole functions, the size bands and node-type radius narrow them, and the longest
common subsequence of their subtree hashes decides them. The test reads that subsequence
against the shorter function, as the section below explains, so only the shorter side's rarest
hashes are sure to be among the ones a pair shares. The index therefore files each library
function twice, under its rarest hashes and under all of them. A function of yours meets the
library functions whose rarest hashes it holds, and those holding any of its own rarest. It
reports a match at or above `library_threshold`, 0.90 by default. `library_anchor_grain`
widens it to compare blocks as well. That finds a library function pasted, edited, into a much
larger function of yours, which lands in a size band too far from the library's to be paired.
Dendro.jl measured the wider grain at three to four times the candidate pairs and three and a
half to five times the comparison work, for four to twenty percent more findings. The pass
never gates, so the grain is off by default. A function or block of yours that a library
holds exactly is left to the exact pass: its finding already names the code to import, and a
near match against another library function would only add a second import to weigh. Under
`--base`, a function held whole hands its blocks to the near pass only once the diff scope
drops the exact finding at its first line; a block held exactly still stays with the exact
pass. With `library_duplicate` turned off no exact finding names that code, so the near pass
reports it, identical library functions included in its evidence.

Both passes read the size floors the clone passes use. A function with control flow clears
`min_size`; a block, and the body of a function with none, clear twice that. Small helpers such as
`isblank(c) = c == ' ' || c == '\t'` fall under the floor and are never found, since a short
shape coincides across unrelated code.

## What gates and what only warns

| Library side | Coverage | Band |
| --- | --- | --- |
| a public whole function | at or above `library_gate_coverage` | `high` |
| a public whole function | below it | `warn` |
| a private whole function | any | `warn` |
| a block inside a function | any | `warn` |

That table is the exact pass. `library_near_duplicate` always reports at `warn`.

Only the first row reaches the gate, because only that match names an edit to make. A public
whole function is importable, so the finding names a function to call instead. A private one is not, though
the match still says both projects solved the same problem, and the code may belong somewhere
neither has it yet. Nobody can import half a function, so a block match names the function
holding it and leaves the call to you.

`library_gate_coverage` defaults to 50. Below half, importing the library function is an edit
inside a function you keep. That is a suggestion, not a violation.

deadhead reads publicness per language from declared exports or a visibility modifier, as
`unreferenced` does, with the default turned around. A library in a language with no linkage
reads as private, so every match against it warns and none gates. `unreferenced` reads that
case as public, since there the safe direction is not calling a definition dead. Here public
is what promotes a finding into the gate, so the safe direction is the other one.

A match takes its publicness from the top-level definition enclosing it. In a language whose
methods live inside an `impl` or class body, most functions sit under no top-level definition,
so a match inside one reads as private. Dendro.jl scanned four Rust crates against their
registry sources, and every finding came back at `warn` for this reason. A clean gate on such
a project does not mean the exact pass found nothing.

## Where the defaults come from

Dendro.jl measured each default, and the port keeps them. It scanned ten Julia projects
against their direct dependencies at `min_size` 10: 7,208 project units against 559 to 6,067
library units each.

The exact pass produced 74 findings, three of them `high`. One was a true positive, a vendored
copy of a dependency's URI escaping. The other two were short one-line functions whose type
annotations lifted them over the size floor. Zero to two gate findings per project is a gate a
project can satisfy, and each false positive costs one suppression.

The near pass at the first proposed cutoff produced 618 findings, 84 of which would have
gated: eight gate errors in one healthy project. Its precision by hand classification was 11%
at its best cutoff, against the exact pass's 33%. Raising the cutoff does not rescue it,
because the true positives sit below the coincidences and go first. So the near pass reports
at `warn` and proposes, and only new measurement should move it into the gate.

The gap follows from the design. The cross-corpus near test reads the common subsequence
against the shorter of the two units, where the within-corpus test reads the longer. That is
deliberate, since a library function almost wholly inside one of yours is as much a finding as
the reverse. It is also a weaker test, run against thousands of library units where the
within-corpus pass reads hundreds of yours. A weaker test over a larger population needs
stronger evidence to gate, and it does not have it.

`library_threshold` moved from 0.85 to 0.90 on the same data. The findings thin out smoothly
with no gap to place a cutoff in:

| Cutoff | Findings |
| --- | --- |
| 0.85 | 618 |
| 0.90 | 207 |
| 0.95 | 51 |
| 0.98 | 0 |

0.90 is the last cutoff that kept the measured true positives while dropping two thirds of the
noise. `library_gate_coverage` stayed at 50: it demotes five exact findings, four of them false
positives, which lifts the gated findings' precision from about 20% to 33%.

## What it does not do

The passes read subtree hashes and tree shape, never types or dispatch, the same bargain as
the rest of deadhead. A helper rewritten in a different shape shares no subtrees with the library
function and neither pass sees it. `reimplementation` reads vocabulary to catch that case
within one corpus, and it does not compare against a library. None of them sees a rewrite that
also renames the domain vocabulary.

The gate also reads publicness more narrowly than importability. A Julia function reachable as
`Foo.bar` but never exported reads as internal and lands at `warn`. Under-promoting is the
right direction for something a build fails on.
