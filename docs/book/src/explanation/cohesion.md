# Cohesion and placement

These metrics read the graph of units referencing units. They ask whether a file's functions
group by usage, whether a unit sits in the file it belongs in, and whether a file's units pull
in different directions. They also ask who outside a file consumes what it defines, and
whether anything reaches a private definition at all. [Dependencies and
layout](dependencies.md) reads the level above, files depending on files.

Every reading here resolves names the way the rest of deadhead does: lexically, by name, and
within the visibility a file declares. A reference matches the definition it names. deadhead
never works out a value's type or which method a call dispatches to, so these metrics stay
cheap and work the same way in every language.

## Within-file cohesion

`low_cohesion` reports a file whose functions split into independent concerns. deadhead links
two functions when they reference a common file-local name: a helper, type or constant
defined in the file. A TypeScript type the file imports counts too. Each disconnected group
is one concern living beside the others. This is the LCOM4
reading of low cohesion. The value is the number of groups, and each location is one
representative function per group:

```console,excerpt
$ deadhead check examples/audiences
examples/audiences/formats.py:1  read_csv  low_cohesion 6 (high)
    also at examples/audiences/formats.py:9  write_csv
    also at examples/audiences/formats.py:16  read_json
```

The link is on the name's binding, not the bare string. A per-language scopes query resolves
each reference to the definition it refers to within the file. A local `x` in one function and
a same-named `x` in another are different bindings, and an imported value or a builtin name
resolves to nothing. A binding most of the file's functions reference is a cross-cutting
utility, so it links nothing.

A small file is never read. Four short helpers that share no name are a helper file, and
splitting them into four files would help no reader. So `low_cohesion` skips a file with fewer
than 5 units or fewer than 40 lines. A skipped file is not ranked either, so tiny files do not
pull the percentile down. A project moves the floor with the [`[low_cohesion]`
table](../reference/configuration.md#low_cohesion).

A [test file](../reference/languages.md#test-files) is skipped the same way. It holds
independent tests by design, so its split says nothing a reviewer would act on.

In class-based code the shared definition is often a field. A field declared in the class body
binds there, and an access through the receiver uses it, so two methods touching one field
link. So do a method and another it calls through the receiver. Python and Ruby declare no
fields, so the assignments in `__init__` and `initialize` declare them. A closure belongs to
the callable enclosing it, and a callable bound to a name, such as `const f = () => ...`,
owns that name.

The resolution stays lexical even here. A field matches by name within the class body, never
by the receiver's type. Rust reads a field only through `self`, since `other.x` on another
value would conflate types, and Go is left out because its receiver is an ordinary named
parameter. A constructor that initialises every field links the whole class, the standard
LCOM4 caveat.

## Cross-file placement

`misplaced` reports a unit that couples more to another file than to its own. The within-file
resolver leaves a reference unbound when its definition lives in another file, and placement
resolves those references across the corpus. A per-language linkage query tags how files see
each other's names, in four models:

- A splice joins included files into one namespace: Julia `include`, C `#include`, Ruby
  `require_relative`. C and C++ splice per translation unit. A file sees what the files it
  includes define, directly or through another include, and the linker joins a function
  without `static` across the files sharing a header. A header also sees what the files
  including it include, since it compiles inside each of them. A `static` function or a type
  stays with the files including it. Julia splices per root: a file sees the files including
  it and everything they include, so two scripts including one setup file stay apart.
- An import brings named definitions of a resolved module in. Python, Rust and PHP read
  imports, and so do JavaScript and TypeScript.
- A directory shares a package's names across its files: Go.
- A package adds the same-directory types a language resolves without an import: Java.

A reference that leaves its file resolves to the definition it names in a file its linkage
exposes. The result is a corpus-wide graph of which unit references which.

The score is the envy percent, the share of a unit's whole coupling that lands in the single
other file it leans toward most. Coupling counts the distinct definitions a unit names, at
home and away. A unit depends on a definition once however often it names it, so freeing
memory in five places, or rendering one widget three times, is a single dependency. A unit
devoted to one other file scores near 100, and a coordinator reaching into several files
spreads its weight and stays low. The first location is the unit, the second its suggested
home:

```console,excerpt
$ deadhead check examples/layers
examples/layers/app/checkout.py:4  checkout  misplaced 100 (high)
    also at examples/layers/core/money.py:4  [most referenced: to_cents]
```

The deciding gate is the graph's communities, found by modularity optimisation. A unit is a
candidate only when its community is anchored in a file other than its own, the module its
references say it belongs to.

A reference matching several visible definitions splits its weight across them rather than
picking one by dispatch. A definition many units reach for counts as infrastructure and loses
its pull, so a shared helper does not drag every caller toward its file. A file that more
other files use than use the unit's own is a provider, such as a dialog component or a
queue header, and the unit stays where it is. A language with no
linkage query contributes no cross-file edges, and so no placement findings.

A test is the exception. It couples to the code it exercises and to the helpers it calls, so
scoring it would send every test into the module it tests. Its language's test layout places
it, so placement scores no unit in a [test file](../reference/languages.md#test-files). A test
still sits in the graph, where it draws the code it calls together.

A splice carries namespaces in some languages. An included file can declare a Julia `module`, and a
definition inside it does not join the includer's namespace. Nothing reaches it by bare
name, only by qualifying it as `Mod.f`, so it resolves under its qualified name. A definition
at file scope answers to both forms, since the `include` spliced its file into the module
enclosing it. Reading a qualified reference this way also stops a field read such as
`row.total` resolving as a bare `total`.

## Scattered files

`scattered` reports a file whose units belong to several different modules, the cross-file
companion to `low_cohesion`. The corpus graph alone holds only cross-file edges, so its
communities would split every layered file. deadhead folds each file's within-file binding
edges into the graph first, the same edges cohesion links on. A cohesive file's units then
settle into one community, and only a file whose units each lean toward a different other file
scatters.

A binding relates every unit naming it, so its edges join each such unit to every other. An
edge's weight is how many definitions its two units share, so calling one helper ten times
counts the same as calling it once. The score is the number of communities the file's units
occupy whose anchor is another file. A file that stays home scores zero. A bag of unrelated
functions has low cohesion but does not scatter, since each function is its own
self-anchored community.

Each location is one representative unit per community anchored elsewhere, and its label names
the file anchoring that community:

```console,excerpt
$ deadhead check examples/placement
examples/placement/utils.py:10  refresh_pricing  [belongs with pricing.py]  scattered 7 (warn)
    also at examples/placement/utils.py:14  refresh_stock  [belongs with stock.py]
    also at examples/placement/utils.py:18  refresh_email  [belongs with email.py]
```

A test file is not scored, for the reason `misplaced` skips a test: each test pulls toward
the code it exercises, which is what a test file is for.

The labels are the edit. Two units pulled toward the same file say where the boundary between
the two files sits wrongly, and recovering that without them would mean rebuilding the graph
by hand.

## Within-file placement

`distant_definition` reports a definition a long way from the code that uses it. Where `misplaced`
asks for the file, this asks for the place inside it. The score is how many
top-level definitions lie between a definition and the nearest unit naming it, so a
definition written beside a use scores zero. The first location is the definition, the second
its nearest use:

```console,excerpt
$ deadhead check --config examples/all-rules.toml examples/reading
examples/reading/contacts.py:1  clip  distant_definition 45 (warn)
    also at examples/reading/contacts.py:317  render  [nearest use of clip]
```

The nearest use decides, not the mean or the median, and that keeps the rule quiet on a
file-wide helper with no ubiquity cut to write. A name most of the file reaches for has a use
close by wherever it sits. A median would score it by the distance to the middle of the file
and report every such helper. Distance counts definitions, because a reader
crossing one 200-line function has crossed one thing, and `function_length` reads the 200.

The rule is off by default, for a measured reason. Over 5798 scored definitions in nine
corpora, half sit within one definition of a use, but the tail is long: the per-corpus p95
runs from 12 to 44. Hand reading every definition separated by 4 to 15 found ordinary
declaration order throughout, a helper or a documented constant written above the one
function that reads it. Nothing syntactic separates a helper hoisted for reading order from
one an edit stranded. The size of the gap is all there is to read, so the default band marks
only what is beyond argument. Turn the rule on and set the band to the convention the project
keeps:

```toml
[rules]
distant_definition = true

[bands]
distant_definition = [5, 10]
```

## Audience splits

`split_audience` reports a file whose definitions serve two or more groups of consumers that
never overlap. Cohesion reads inward and splits a file by the bindings its functions share.
This reads outward and splits it by the files consuming its definitions. The two are
independent: a file can share helpers throughout, and so read as cohesive, while serving two
audiences that never meet.

For each definition something outside the file references, deadhead collects the consumer
files. It links two definitions whose consumer sets meet and takes the connected groups as the
file's audiences. The score is the number of audiences holding at least two definitions, so a
helper with one caller is not an audience. Each location is one definition per audience, and
its label names the consumers:

```console,excerpt
$ deadhead check examples/audiences
examples/audiences/formats.py:1  read_csv  [used by import_csv.py, report_csv.py]  split_audience 3 (warn)
    also at examples/audiences/formats.py:16  read_json  [used by import_json.py, report_json.py]
    also at examples/audiences/formats.py:31  read_xml  [used by import_xml.py, report_xml.py]
```

Across ten measured corpora 85% of scored files serve a single audience and 5% serve three.
The band of `[3, 5]` puts three separated interfaces in the tail and keeps five, which is
rare, for the gate. Two audiences are common enough that the percentile carries them. The
audience comes from resolved references and never from declared exports. A language with no
export marker, such as Python, Go or C, exposes every top-level name, so an export count would
collapse into file size.

## Unreferenced definitions

`unreferenced` reports a private top-level definition that no path reaches from the corpus's
public surface. Dead code needs reachability: a private cluster that only
calls itself is still dead, whatever its caller count. deadhead builds a reference graph over every top-level definition
and walks forward from the roots. A definition is a root when its file declares it public or
top-level code references it, since top-level code runs unconditionally.

```console,excerpt
$ deadhead check examples/reading
examples/reading/contacts.py:5  _legacy_header  unreferenced (high)
```

The edges are each file's within-file bindings and the cross-file references placement
resolves, with nothing discounted. A reference belongs to the innermost top-level definition
holding it: a field initialiser or method in a class body is the class's edge, and a type
named in an interface or alias is that type's. A const's initialiser runs when its module
loads, so it is top-level code, and only a function the const binds is the const's own. A definition many units reach for is as alive as anything
can be, so this graph keeps the cross-cutting utilities placement drops.

The public surface is per language. Python treats a name as public unless it leads with an
underscore, and Go treats a capitalised name as public. Julia, JavaScript and TypeScript read a
file's `export` list. The rest read a modifier on each definition, such as Rust's `pub`, a C
function's `static`, or Java's `private`. A name matching several definitions keeps all of
them alive, since name resolution cannot tell a type from its constructor or one method from
its overload.

The reading assumes the scan covers a whole module, so a private definition
called from a file outside the scan reads as dead. And a runtime-only entry point, such as a
test function or a dispatch-table callback, carries no syntactic reference. Frameworks call
definitions by registration, so a definition a decorator, annotation or attribute wraps is a
root. The linkage query names the wrappers that only annotate ordinary code, such as Python's
`functools.cache` or Rust's `#[inline]`, and those root nothing. A Java class holding a test
method is a root, as a test runner reaches a test class through its `@Test` methods. The
runtime's own entry points are roots too: Go's `init` and package `main`'s `main`, Java's
serialization hooks such as `readObject`, and a Rust crate root's `main`; [Differences from
Dendro.jl](../reference/divergences.md#rust-format-strings-main-commented-attributes-and-associated-types)
lists the Rust differences.

A project names its own entry points under `[unreferenced]` in `.deadhead.toml`. Each name roots
every top-level definition carrying it, in any scanned file:

```toml
[unreferenced]
roots = ["connect", "listing"]
```

A name matching nothing roots nothing, so the findings stay visible.
Accept a single finding with `deadhead-ignore: unreferenced`.
