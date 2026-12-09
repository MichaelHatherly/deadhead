# Dependencies and layout

[Cohesion and placement](cohesion.md) reads the graph of units referencing units. The metrics
here read the level above it, files depending on files, contracted by directory where the
question is about packages. The resolution behind both is the same: name-based, gated by the
visibility each file declares, and never typed. A language with no linkage query yields no
file edges, so every metric on this page stays quiet there.

## The file graph

Each node is a corpus file. An edge counts the references crossing from one file to another,
and it carries the definition names behind it and the import statement that admits it. A finding built on it can therefore name an edit.

This graph keeps every reference. Placement drops the references to a definition many units
reach for, since otherwise every caller would be judged to belong wherever a shared helper
lives. Here that cut would be wrong: a file everything reaches for is exactly what an
architecture question looks for. So the file graph is a separate reading over the same
resolved references.

An import statement is evidence on an edge, never an edge on its own. The dependency is the
reference that crossed. Grouping by directory rather than by declared module keeps the rules
the same across languages that have modules and languages that do not. One exception follows
the language's own layout: a Rust file `src/shapes.rs` is the module whose submodules sit in
`src/shapes/`, so it groups with that directory, and its `pub use` of a submodule's item stays
inside one group.

## Dependencies against the grain

`back_edge` reports a reference running against the direction two directories have settled
on. Between any two directories, deadhead counts the reference weight each way. When `A -> B`
carries forty references and `B -> A` carries two, the code has established a direction, and
each of those two runs against it: an import to drop and a definition to move. deadhead infers
the layering from the corpus, so no declared layer map is involved.

The score is the dominance percent, `100 * major / (major + minor)`, and higher is worse. A
pair at 60/40 couples both ways in earnest, which makes it a cycle and not a violated grain. A
pair at 98/2 is an established layering with a few references running backwards. deadhead leaves a
pair unscored when its majority direction carries fewer than 10 references, since it has
settled on no direction.

```console,excerpt
$ deadhead check examples/layers
examples/layers/core/money.py:1  back_edge 91 (warn)
```

deadhead emits one finding per file edge in the minority direction, since the edit is to an
edge. Its locations are the import statement admitting the edge, where the language declares
one, then every reference site across it. That is wider than any per-file metric's locations,
and deliberately so. Adding a use of an already-imported name adds to a back edge without
touching the import's line. A finding located only at the import would drop out under
`deadhead check --base`.

The ratchet follows. `--since` keys a finding by its location set, so a new reference across
an established back edge reports it again. That is the intent: the ratchet catches worsening,
and another reference across a back edge is worsening.

The score is a ratio, so it says the direction is one-way and never that the way back is
small. A pair with a large majority side clears a high band while still carrying dozens of
references home, each its own finding. Count the findings a pair produced to judge the edit.
deadhead therefore reports a pair at `warn`, whatever its dominance, once its
minority side spans more than 5 file edges. Its findings still name every edge, but no single edit fixes the pair, and one
architectural observation should not become a dozen errors in a CI gate.

The width rule has a consequence for the gate. Taking a pair just past 5 edges demotes every finding on the pair at once, so this metric's share of the gate floor can shrink
as the coupling grows. The finding count still grows.

Deliberate callbacks and plugin registration point backwards by design. Accept one with
`deadhead-ignore: back_edge`.

## Dependency cycles

`dependency_cycle` reports a group of files that depend on one another in a loop. Cycle
membership alone describes most of a real codebase. Measured over nine corpora, it covered 319
of 4528 files, and 84% of the files in the worst of them. A rule that fired on membership
would name no edit and flood the gate floor.

So the finding is a feedback arc set: the edges whose removal leaves the group acyclic.
Tarjan's algorithm finds the groups. Each group of two or more files then goes to the
Eades-Lin-Smyth heuristic, weighted by reference count, which orders the heavy dependencies
forward. What points backwards afterwards is the light traffic, the cheaper edit. The
heuristic runs in linear time and bounds the size of the set it returns. It does not promise a
minimum set, and nothing in the report claims one.

The score is the number of files in the group. Under a handful of cuts each location is one
edge to remove, at the import statement admitting it, with the label `cut -> <target>`:

```console,excerpt
$ deadhead check examples/cycle
examples/cycle/ledger.py:1  cut -> customers.py  dependency_cycle 5 (warn)
```

Above 6 cuts the group has no bounded edit. The locations become its busiest members, and
every label reads `tangled: <n> cuts`:

```console,excerpt
$ deadhead check examples/package
examples/package/shop/billing_0.py:8  tangled: 15 cuts  dependency_cycle 6 (warn)
```

Reporting the tangle beats dropping it, and the label tells the two kinds apart without
anyone inferring it from the location count. The label names the target relative to the
source file's directory. It is part of the key the `--since` ratchet matches on, and the
ratchet scores the base revision in a temporary checkout, where an absolute path would make
every cut look new.

Accept a cycle the language's build tolerates by design, such as two mutually recursive
modules, with `deadhead-ignore: dependency_cycle`.

## Hub files

`hub` reports a file that depends on much of the corpus and that much of the corpus depends
on, the Crossing anti-pattern. The score is `min(fan_in, fan_out)` over distinct files. The
conjunction is the whole signal. Fan-in alone marks every utility module, and fan-out alone every
orchestrator. Neither is a smell. A file with both propagates every change in either
direction.

The first location is the file, at its first unit. deadhead then groups the hub's externally
referenced definitions into audiences, linking two definitions when they share a consumer
file. With two or more audiences, one definition per audience follows, labelled with the files
that consume it. That split is the proposed edit:

```console,excerpt
$ deadhead check examples/hub
examples/hub/session.py:18  hub 15 (warn)
    also at examples/hub/session.py:18  open_session  [used by api_0.py, api_1.py, api_2.py, +5 more]
    also at examples/hub/session.py:26  render_token  [used by view_0.py, view_1.py, view_2.py, +5 more]
```

An audience needs two definitions and two consumer files. A proposal built from singletons
would name every definition its own audience. A hub left with fewer than two audiences is a
warning with no proposal, which beats proposing a split that does not hold. The ratchet
identifies a hub by its file, so a change in who consumes it stays quiet under `--since`
unless the score rises.

Both counts grow with the corpus. The absolute band can only mark the level at which a
crossing reads as central in any corpus, so the percentile does most of the work here. deadhead
reads hubs only in a corpus of 20 files or more: below that every file touches most of the
others, and the count says nothing about the architecture. A deliberate facade sits between
two halves of a system by design. Accept one with `deadhead-ignore-file: hub`.

## Layout against coupling

`incoherent_package` reports a directory whose units mostly belong to communities anchored in
other directories. Placement reads those communities per unit and scattering per file. This
reads them per directory, the level a repository declares its structure at. The score is the
percentage of the directory's units anchored elsewhere, so a directory of forty units compares
with one of four. Each location pairs a unit anchored elsewhere with the unit anchoring its
community, which names the directories the contents belong to:

```console,excerpt
$ deadhead check --config examples/all-rules.toml examples/layout
examples/layout/misc/email_jobs.py:4  refresh_email  incoherent_package 100 (high)
    also at examples/layout/domain/email.py:1  email_load
```

The rule reads the community graph with placement's cross-cutting cut, the one place among
the layout rules that does. Without the cut, community detection collapses the corpus around
its shared helpers. It proposes a rearrangement rather than a bounded edit, and it restates per
directory much of what `scattered` reports per file. Measured over 37 corpora, two of its 24
findings landed in directories `scattered` already covered file by file. So it is off by
default:

```toml
[rules]
incoherent_package = true
```

Over the same corpora 90% of directories score zero and half a percent reach the warn band.
deadhead skips a directory of fewer than 3 units, where the percentage says more about size
than coupling.

## Directories that outgrew one folder

`divisible_package` asks the inward question. Every file in a directory can belong where it is. The directory can
still hold several independent groups that never became subdirectories. The contents
are right, and the internal shape is missing.

deadhead reads the file graph induced on the directory's direct children. A child file is one
node, and a child directory is one node with everything under it contracted in. The
communities of that graph are the candidate groups. The score is the best group's internal
ratio: of the reference weight its members carry inside the directory, the share that stays
inside the group. A group at 95 sends nineteen references in twenty to its own members.

deadhead extracts groups and never partitions the directory. Whatever no folder claims stays at the top level. Two
cohesive subsystems beside a pile of miscellaneous files become two folders and a loose
remainder. The first location stands for the directory, and its label says how much of it the
proposal places. One location per proposed folder follows, with its size and internal ratio:

```console,excerpt
$ deadhead check --config examples/all-rules.toml examples/package
examples/package/shop/billing_0.py:8  [examples/package/shop, 12 of 12 children placed]  divisible_package 100 (high)
    also at examples/package/shop/billing_0.py:8  [6 children, 100% internal]
    also at examples/package/shop/shipping_0.py:8  [6 children, 100% internal]
```

Contracting a child directory into one node lets one rule cover both directions. A directory
of loose files divides into folders, and a directory of subdirectories groups them under new
parents. Scored on its files alone, a fully subdivided directory would have no nodes and never
face the question. A finding proposes one level and stops. A group that itself wants dividing
says so on the next scan, once it is a directory.

Before reading any ratio, deadhead checks that the question applies:

- A directory below 12 children reads at a glance and does not want subdirectories.
- A group below 5 children is a family. A folder needs more.
- A proposal placing under a quarter of the directory leaves too much loose to be worth the
  move.
- A lone folder covering over seven tenths of the directory is a rename, not a split.
- Where under three quarters of the children carry a resolved reference, the rule declines.
  An unreferenced child is either independent or a reference the resolver missed, and nothing
  syntactic tells the two apart.

Before reading the groups, deadhead leaves two kinds of child at the top level. Most siblings reaching for one child is cross-cutting coupling, and
left in, that child would pull the whole directory into one group. A child naming its directory, such as `mod.rs`, `__init__.py` or
`index.ts`, cannot move into a subdirectory of it.

The band comes from generated directories, whose factoring is known by
construction. No
corpus can supply it, since removing nodes raises separation mechanically and any statistic a
cut improves is circular. Three groups of eight files read 100 with nothing crossing between
them, 75 at one cross-reference per file, 59 at two and 44 at four. Warn at 60 sits just
above the level where the groups are too entangled to separate, and high at 85 above the level
where they are nearly independent. Warn is also the ratio a group needs to be proposed, so
retuning the band retunes the proposals with it.

The rule proposes a rearrangement, so it is off by default and never reaches the gate floor
unless a project turns it on:

```toml
[rules]
divisible_package = true
```

Accept a directory kept flat on purpose with
`deadhead-ignore: divisible_package` in the file the finding reports it at. A chain of directories each holding one child is a layout
defect too, but it has nothing to do with coupling, so no reading of this graph finds it.
