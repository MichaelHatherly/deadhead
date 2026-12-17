# Differences from Dendro.jl, the Julia original

Places where the Rust port's output can differ from Dendro.jl's, and why.

## A concept holds each node once

Dendro.jl appends every capture to a concept's node list, so a node two patterns tag for
the same concept appears twice and anything counting the list counts it twice. The port
keeps each concept's nodes sorted and distinct, the set its membership test already
treats them as. No bundled query produces such a duplicate over the test fixtures, so the
difference shows only for a query that does.

## The keyword boundary is a capture

Dendro.jl's `parameter_count` stops at a parameter-list child whose node type is Julia's
`;` or Python's `*args`, `**kwargs` or bare `*`, a node-type set held in the metric. The
port reads a `@keyword_boundary` capture instead, which the bundled Julia and Python
queries tag, so metric code never names a node type. Counts match Dendro.jl over every
bundled language; a custom query for another language stops at a keyword boundary only
when it tags one.

## Ignore patterns read brackets as gitignore does

Dendro.jl translates an ignore pattern to a regex of its own, escaping `[` and `]` and
letting a `**` inside a name, as in `a**b`, span directories. The port matches through
`globset`, so `[ab]` is a character class and `a**b` is two ordinary stars that stop at a
separator, both as git reads a `.gitignore`. Braces stay literal in both. Over a grid of
23 patterns and 34 paths the two agree on every case except those two forms.

## A configured language cannot load a grammar from disk

Dendro.jl's `[languages.<name>]` table accepts a `grammar` naming a directory that holds a
tree-sitter grammar repository, which it compiles and loads at run time. The port's
grammars are compiled into the binary, so `grammar` must name a language deadhead ships. The
port rejects a value that reads as a path, one holding a separator or starting with `.` or
`~`, as a config error saying so. A bare name deadhead does not ship errors when the registry
is resolved. The port still accepts a table pairing a shipped grammar with its own queries and
extensions, as Dendro.jl does.

## Config files report malformed values Dendro.jl lets through

A band must be two non-negative integers with `warn` at or below `high`; Dendro.jl takes a
negative one and an inverted one, which reads `high` for values its `warn` calls fine. A
negative or NaN `cut`, a clone or reimplementation `threshold` outside 0 to 1, and a negative
`radius_factor` are errors, in the file and on the command line; Dendro.jl takes them and
silently fires every percentile flag, or none. A `cut` above 1 stays valid, the way to score
against the absolute bands alone. The port reports
invalid TOML as a config error naming the file, where Dendro.jl raises the TOML parser's
own exception. An empty `XDG_CONFIG_HOME` falls back to `~/.config`, as the XDG
specification says, where Dendro.jl reads it as the empty path.

## The port reads source in any encoding, and NUL bytes

Dendro.jl reads a file's raw bytes and hands them to its parser as a C string. Its parser
stops at a NUL byte, so Dendro.jl skips a file holding one, with a warning. The port hands
tree-sitter the bytes with their length, so it analyses such a file like any other. The
port reads a byte sequence that is not valid UTF-8 as U+FFFD before parsing, where Dendro.jl
keeps the raw bytes; line numbers and findings are the same, and a unit name holding such
a byte reports it as U+FFFD.

## The port errors on a forced language it does not know

Dendro.jl silently skips every file when `language` names no known language, returning
no findings. The port errors naming the language, since an empty result there reads as
clean code.

## The command line takes subcommands

Dendro.jl's CLI is one command taking `[options] <path>...`. The port's scan is
`deadhead check [options] <path>...`, and [Command line](cli.md) lists the other
subcommands, none of which Dendro.jl has. The options keep Dendro.jl's names and meanings,
and `check` adds six of its own:

- `--format json`
- `--all`
- `--threads`
- `--trust-repo`
- `--no-cache`
- `--timings`

Exit codes match: 0, or 1 on a usage error, an input error or a failed `--check`. Errors
print as `error: ...` in clap's style where Dendro.jl prefixes them with its command name, and a usage
error prints clap's usage text with it. Dendro.jl's `--check-patterns` is
`deadhead patterns test [path]...`, with the same output and exit code.

`deadhead graph <view>` prints Dendro.jl's `mermaid` diagrams, which Dendro.jl reaches only
from Julia. Each of its options takes the values of the keyword argument with its name.

## The report prints findings sorted

Dendro.jl prints findings in pass order; the port prints the canonical order the JSON
uses (see [Findings JSON schema](json-schema.md)), so a file's findings read top to bottom. The layout of
each line is Dendro.jl's.

Clone clusters sit apart from that order. Dendro.jl prints them after the per-file
findings, widest module distance first, and keeps the distance itself off the finding. The
port records it on the finding as `distance`, so the JSON carries it, and sorts every
clone cluster after the other findings, widest distance first. The text report names each
cluster's spread after its scores, as `within one file` up to `across communities`.
Dendro.jl prints exact clusters before near-miss ones, each pass ranked on its own; the
port ranks both passes' clusters together, so a near-miss pair across communities leads an
exact pair within one file. The findings themselves are identical either way, gate keys included.

## The port anchors a binder chain at its first reader in source order

The within-file view joins the readers of a top-level binder to the callables its value
holds, through one anchor reader. The binder in `const schema1 = toSchema(...)` is one. Dendro.jl takes the first reader its binding table yields, a `Dict` walked in
hash order, so which unit anchors the chain is arbitrary. The port takes the reader earliest
in the file. That changes within-file edge weights, so the communities `:scattered` reads
can differ. Over seven corpora (90,144 units) this moved 13 units in one arrow-js file,
and with Dendro.jl's readers sorted by position the two agree on every unit.

## A misplaced unit's suggested home names the earliest of tied targets

A `:misplaced` finding's second location is the unit in the target file the flagged unit
references most. When several units there tie, Dendro.jl takes the first its edge table
yields, a `Dict` walked in hash order; the port takes the earliest in corpus order. Only
the evidence moves: the target file, the score and the gate key are the same.

## A unit's cross-file mass reaches the floor within rounding

`:misplaced` scores a unit only once its cross-file reference mass reaches 3. A reference
matching several definitions splits its weight. Three references then sum to
2.9999999999999996 or to 3.0 depending on the order deadhead adds the fractions, which in
Dendro.jl is hash order. The port compares to within 1e-9, so a unit with three
definitions' worth of mass is always a candidate. On actionlint this admits one unit
Dendro.jl drops, which moves the percentile of every other candidate slightly.

## A misplaced unit counts each definition it names once

Dendro.jl weighs a unit's coupling by reference: a unit calling one helper in another file
three times carries mass 3, reaches the floor, and scores 100 toward that file. A unit
depends on a definition once however often it names it, so the port counts each definition
a unit names once, at home and away. Repeated use of one helper (an allocator's `free`, a
weight initialiser, a widget rendered several times) no longer reads as belonging beside
it. The unit graph's edges still weigh every reference, so the communities that gate a
candidate are unchanged. Over the snapshot corpora `misplaced` fell from 97 to 40: libuv
49 to 18, 26 of its drops pulled toward `alloc.c` by `uv__free`; caddy 32 to 18; Flux.jl 10
to 2; puma 4 to 0. Ten units joined, each naming several distinct helpers in one file, such
as caddy's `CELLibrary` methods toward `celmatcher.go`.

## A misplaced unit stays beside a file more widely used than its own

Dendro.jl suggests any file a unit leans toward as its home, including a file whose job is
to be used: a UI primitive such as a dialog or tooltip, a queue header, a package's shared
types. The port reads such a file as a provider and leaves the unit where it is when more
other files use the suggested home than use the unit's own file. Over the snapshot corpora
`misplaced` fell from 40 to 16: caddy 18 to 3, most of its drops a `caddyfile.go` parser
reaching into its package's types; libuv 18 to 12, its drops all pulled toward `queue.h`;
Flux.jl 2 to 0; zod 1 to 0. The `CELLibrary` findings went with them, since every matcher
file uses `celmatcher.go`. In TypeScript corpora the drops are mostly components pulled
toward the dialog, tooltip and menu primitives they render.

## A near-miss reads its subtree hashes in true pre-order

`:near_duplicate` compares two units by the LCS of their subtree hashes in source order.
The port puts a node before its only named child when the two cover the same bytes, the
order its node ids already have. Dendro.jl sorts by start and end position over a
post-order walk, so the child comes first there. Both sides of a comparison read the same
order, so most scores are unchanged, but an LCS can move by a few points where one unit
holds such a chain and the other does not. Over codex-rs, 14 of the port's 1338 clusters and 11 of Dendro.jl's 1335 differ in
their weakest score or their membership; with the order flipped the port matches all 1335
of Dendro.jl's exactly. Actionlint, arrow-js and mcp-python-sdk match exactly either way.

The same order decides `:library_near_duplicate`, which reads the LCS of a project unit and a
library unit. The parity check ran three corpora at both grains: Dendro.jl/src against its
Julia dependencies and Julia's `base`, mcp-python-sdk against the ACP Python SDK, and npm-cli's
`lib` against its `@npmcli` packages. The port reproduces 250 of Dendro.jl's 251 findings
exactly, labels included. The other is an npm-cli arrow function whose call statements carry
no semicolon, so each statement and its call share a span. The port scores it 90 against a library function, over
the 0.90 cutoff, and at the anchor grain matches that function's body block as well. Dendro.jl
scores it 86, so it reports the site only at the anchor grain's 0.85 cutoff, with one match.

## The port measures a library match in top-level code against the whole run

`:library_duplicate`'s value is the matched region's share of the project unit enclosing
it. For top-level code, a unit is a run of several statements, and Dendro.jl divides by the
size of the run's last statement alone, so a block inside an earlier statement can report a
coverage of 1125. The port divides by the whole run, as it does for a function, and reports
83 for the same site. Nearly every library match sits in a function, and those read the
same in both.

## The reference cache lives in the user cache directory

Dendro.jl keeps parsed library indices in a Scratch.jl space. The port keeps them under
`deadhead/references` in the platform's user cache directory (`~/Library/Caches` on macOS,
`$XDG_CACHE_HOME` or `~/.cache` elsewhere, `%LOCALAPPDATA%` on Windows), and
`DEADHEAD_CACHE_DIR` overrides it. The two tools cannot read each other's entries: the
port's key folds in the bundled query text where Dendro.jl's folds in the query files' size
and mtime, and its subtree hashes differ. The binary layout, the one-week expiry and the
daily sweep are Dendro.jl's.

## Scans cache file digests on disk

Dendro.jl parses every file on every run. `deadhead check` and `deadhead graph` keep each file's
digest, its flattened tree, concept index, rule readings and directives, under
`deadhead/digests` beside the reference cache, or under `digests` inside `DEADHEAD_CACHE_DIR`.
An entry is named by the hash of everything the digest read:

- the file's bytes, its language and the text of that language's queries;
- the config fingerprint, the active rules and the scripted passes;
- each script's hash, the entry format and the deadhead version.

So any change to those misses, and the cache never invalidates an entry in place. A warm run
also reads back each language's near-clone pairs when none of its functions changed shape.
Every other corpus stage runs in full, so a warm run saves the parse and the near-clone
search, not the exact-clone or graph passes. The
entries sit in pack files named by an index, one pack per writing run, published under a
lock so that concurrent runs share the cache. The cache holds at most 1 GiB and evicts the
least recently read entries first, down to three quarters of the cap. `--no-cache`
skips it, and `deadhead cache info` and `deadhead cache clear` inspect and empty it. The scan treats an
entry it cannot read back or write as a silent miss and rewrites it. `DEADHEAD_DEBUG=1`
reports each one.

## Rust format strings, `main`, commented attributes and associated types

The port's Rust queries differ from Dendro.jl's copies in four places, each a false
positive the port's self-scan found:

- `@reference.braced` tags each string in a format-family macro's arguments. The binding
  collector reads every `{name}`, `{name:spec}` and `name$` placeholder in it as a use, so
  deadhead never reports a variable named only in `eprintln!("{reason}")` as unused.
- A `default` token inside a macro's arguments is a use, since the token tree reads that
  contextual keyword as a keyword rather than an identifier.
- A crate root's `main` is an external root, so it is never `unreferenced`.
- Comments may sit among the attributes that register a definition, so a `#[test]` with an
  `#[allow]` and a trailing comment still roots its function.
- An associated type inside an `impl` or `trait` defines no hoisted name, so it never
  surfaces as an unreferenced top-level type.

Dendro.jl reports all four.

## The port parses TSX, and a rendered component is a callee

Dendro.jl leaves `.tsx` unmapped and skips such a file with a warning, since the
TypeScript grammar it loads parses no JSX. The port ships tree-sitter-typescript's TSX
grammar as a dialect of `typescript`. A `.tsx` file reports as `typescript` and parses with
its own grammar. It shares four corpus-wide readings with the `.ts` files:

- the baseline,
- the clone pools,
- the naturalness model,
- the linkage.

Its concept query is TypeScript's plus `jsx.scm`, and its scopes and imports
queries are TypeScript's unchanged. Forcing the language to `typescript` keeps a `.tsx` file
in its dialect.

The port appends `jsx.scm` to the JavaScript query too, so in `.jsx` and `.tsx` files a
capitalised element name (`<Panel />`, `<Nav.Item>`) is a `@callee`: `fan_out` counts the
components a unit renders and the reimplementation gate reads them as calls. Dendro.jl's
JavaScript query reads no callee in markup. An element name was already a reference in
both, so `:unreferenced`, resolution and placement agree.

## Pattern predicates check their arguments at load

A tree predicate given arguments it cannot read, `#structure-eq?` with one capture or
`#ancestor-match?` with a regex that does not compile, is a config error naming the
predicate when the pattern query loads. Dendro.jl, through TreeSitter.jl, warns at match
time and rejects every match, so the rule reads as clean code. The same goes for a tree
predicate whose first argument is a literal where it needs a capture.

## The port adds `#has-parent?`

`#has-parent?` and `#not-has-parent?` test a node's direct parent. The Rust scopes query
needs them to tell a field access from a bare name. Dendro.jl has no such predicate, so a
pattern rule calling one loads only in the port.

## Pattern regexes are Rust regexes

`#match?`, its negations and `any-` forms, and `#ancestor-match?` compile their pattern with
the `regex` crate, which has no lookaround and no backreferences. Dendro.jl compiles them as
PCRE. A rule using either is a config error at load in the port. The text predicates also
follow the `tree-sitter` crate on a quantified capture: `#eq?` and `#match?` must hold for
every node the capture bound, where TreeSitter.jl reads only the first. `#any-eq?` against a
second capture pairs the two captures' nodes in order, as tree-sitter pairs them for `#eq?`,
where TreeSitter.jl compares each node with the second capture's first. `#any-eq?` takes one
string in the port, as tree-sitter requires, where TreeSitter.jl accepts several.

## The ratchet's base side reads the working tree's pattern rules

`errors` with `since` scores the base revision in a temporary checkout of the scanned paths.
Dendro.jl looks for its pattern directory beside that checkout, finds none, and so reports every
pre-existing high pattern finding as new. The port resolves the pattern directories once,
beside the config files the working tree reads, and scores both sides with them, as it
already scores both under one config.

## `base` counts an untracked file as changed

`analyze` with `base` scopes findings to the lines `git diff <base>` reads as added, and
Dendro.jl reads them the same way, so a file nobody has staged is out of scope. The port
counts every line of an untracked file that is not ignored as changed. A coding agent
creates new files more than anything else, and a duplicate between two of them is a case
`base` exists to catch. The ratchet behind `since` already reads such a file as new, since
the base revision lacks it, so the two scopes now agree on it.

## A given config reads no user-global pattern directory

A request carrying a resolved config, where `analyze` discovers none, reads pattern queries
from the config's `patterns_dir` or the repo's `.deadhead/patterns` alone. Discovery never ran,
so `analyze` knows of no user-global config and no pattern directory beside one. The
CLI resolves its config itself and passes the user-global directory along with it, so
`deadhead check` reads both, as Dendro.jl does.

## Pattern tests read every fixture a language's extensions name

`deadhead patterns test` reads each file in a pattern directory's `tests/` folder whose stem is
a language's name and whose extension that language claims, so `cpp.cc` and `cpp.hpp` are
both fixtures, and `typescript.tsx` runs the TypeScript rules under the TSX grammar. Dendro.jl
tests one fixture per language, the first of its extensions that exists, and silently
ignores a second fixture for the same language.

## A diagram reads the project's config

`deadhead graph` builds its corpus as `deadhead check` does, so the misplaced and scattered overlays
use the configured bands and cut, the reachability roots include `[unreferenced] roots`, the
clone clusters use the configured thresholds, and `ignore` and pattern settings apply. It
runs the config's scripts under the same trust, `--trust-repo` included.
Dendro.jl's `mermaid` reads no config file and scores against built-in defaults plus the
keywords passed to it. `--no-config` reproduces its diagrams.

## A diagram lists its overlay classes in node order

The coupling view at unit granularity classes each scattered unit in node order. Dendro.jl
iterates a `Set`, so its `class uN scattered` lines come in hash order. The same lines appear in
both. A misplaced unit's `move` edge points at the earliest of tied targets, as the finding's
suggested home does, and a focused view keeps the neighbours of that target.

## Every ECMAScript function form is a scope

The port's TypeScript and JavaScript scopes queries mark a function expression, a generator
function and a generator declaration as scopes, as they already marked a function
declaration. Dendro.jl's copies leave them out, so what such a function declares hoists to
the scope around it. A React component written as `forwardRef(function Name(props, ref) {
... })` then puts its local helpers and types at file scope, where `unreferenced` reports
them, and a local in one callback reads as shadowed by a same-named local in a sibling
callback. Over axios this removed 11 `shadowed_variable` findings.

## A parameter is read from its callable's own list

The port's TypeScript, Go and Rust queries tag a parameter name only in the parameter list
of a function, method or closure the language measures as a unit. Dendro.jl's copies tag
any parameter list, so a function type in a return annotation, `(...args: any[]) => any`
or Go's `func(x int) int`, names parameters `unused_parameter` reports. A Go function's
named results are outputs rather than parameters, so the port no longer reports them
either. Over caddy this removed 45 `unused_parameter` findings, all named results; over zod
it removed the one, a function type in a return annotation.

## A tagged template's type argument is a use

tree-sitter-typescript gives a tagged template no type arguments, so `styled.div<P>`...``
parses as `(styled.div < P) > `...``, with `P` a value identifier. The port's TypeScript
scopes query reads an identifier in that position as a type reference, so the interface it
names is used. Dendro.jl reports such an interface `unreferenced`.

## A Rust field is reached only through `.`

The port's Rust scopes query puts struct fields in the second namespace, the one a
TypeScript interface lives in. A `self.name` access and a struct expression's `name: x` or
shorthand `name` read it first, while a bare name reads only the values and a `self.name()`
call reads the methods, as the next section describes. Dendro.jl keeps fields among the values, so a function, local or parameter sharing a
field's name binds to the field: `trigrams(t)` beside `struct M { trigrams }` left the
function `unreferenced`, and `let cmd = self.cmd.clone()` read as shadowing. Over clap this
removed 154 of 199 `shadowed_variable` findings and five `low_cohesion` ones, and added one
where a parameter had linked a constructor to the field it named.

## A C struct tag is reached only as a type

C keeps struct tags apart from variables and functions, so `struct ctx *ctx;` names two
things. Dendro.jl reads a tag among the values, so a variable `ctx` bound to `struct ctx`.
Within a file `struct ctx ctx = ...;` read as shadowing, and a later `sizeof(struct ctx)`
bound to the variable. Across files a parameter's uses reached a header's struct.

The port's C scopes query puts a struct tag with a body in the second namespace, the one a
TypeScript interface lives in. A name in a type position reads it first, then the values. A
bare name or call reads only the values. A macro body may name a tag after `struct`, so its
names read the types first.

C++ puts a class there too, but a C++ name finds a variable, function or class alike. A
variable or function hides a same-named class of its own or an outer scope, and a class
hides a variable of an outer scope. The C++ query reads each bare name, call and
`sizeof(Foo)` as `@reference.value_or_type`: it walks outward scope by scope, checking the
values and then the types in each, so a value wins within one scope. A local lambda `cb`
binds `cb(1)` over a file-level `struct cb`, and an out-of-line `Foo::Foo() {}` reaches the
class `Foo`. A destructor's `~Foo` and a type position read the types first.

A reference reaches a definition in another file under the rule it follows within one: a
bare name never reaches a type, while a C++ name or a type position does. A TypeScript
import or export, `export default Row` included, names a value or a type, so its name reads
the types, then the values. A value use of a name zod declares as both a type and a const,
such as `INVALID`, now weighs only the const.

On libuv `back_edge` drops from 41 to 40: `#define _TCP_INITIAL_RTO_PARAMETERS ...` in
`include/uv/win.h` had reached the struct of that tag in `src/win/winapi.h`. zod's
`divisible_package` goes from 1 to 2 as its communities shift. Catch2's `low_cohesion` count
holds at 92, though its group counts shift. Dendro.jl binds a class name in a type position
inside the class to the nearest value, a constructor the class body defines. The port binds
it to the class. So `ChronometerConcept(ChronometerConcept const&) = default;` no longer
links to the defaulted `ChronometerConcept()` beside it and stands apart, and ten files
gain groups this way. Two lose one: in `catch_decomposer.hpp`, `streamFn`'s
`static_cast<BinaryExpr const*>` had bound `BinaryExpr`'s constructor and now shares the
class with `operator&&` outside it.

## A Rust method is reached only through `self.` or a path

A bare name in Rust never reaches a method or an associated const: a method is called as
`self.name()` or `Type::name()`, and a const read as `Self::NAME`. Dendro.jl hoists an
`impl` or `trait` body's functions into the body's scope among the values, so a bare name
inside the `impl` bound to a same-named method. `let kind = ...` in any method of an `impl`
with `fn kind(&self)` read as `shadowed_variable`, `let term_w = Self::term_w(cmd);` most
plainly, and a pattern binding such as `if let Some(libraries) = ...` linked its function to
the method `libraries` for `low_cohesion`.

The port's Rust scopes query puts the functions and consts of an `impl` or `trait` body in a
third namespace, the members, which a bare name never reads. A `self.name()` call and the
last segment of a path, `Self::name` or `module::name`, read the members first and fall
back to the values. A `fn` nested in a method body stays among the values, since a bare
name does reach it. On clap `shadowed_variable` drops from 72 to 32, every removed finding a
`let` whose only outer binding was a method of the `impl` it sat in. No other count moves
on the twelve sanity corpora.

A macro's arguments are loose tokens, so the query reads them by the token before each name:
one after `self.` or `::` reads the members, one after another receiver's `.` is no use, and
any other is a bare use. A new predicate, `#not-has-previous-sibling?`, makes that split.
`assert!(self.check())` and `format!("{}", Self::width())` keep their edges to the methods.
Dendro.jl reads every token as a bare name, so there `self.check()` in a macro binds a local
`check` before the method, and `other.len()` binds any `len` in scope. No count moves on the
twelve sanity corpora.

## A Python class body's names are reached only through an attribute

Python resolves a bare name in a method against the method, the enclosing functions, the
module and the builtins, never the class body: a method or class attribute is read as
`self.name`, `cls.name` or `Class.name`. Dendro.jl files a method, a class attribute and a
field `__init__` assigns in the class body's scope among the values, and reads every
attribute name as a bare reference. A local `width = ...` in any method of a class with a
`self.width` field or a `def width` read as `shadowed_variable`, and a parameter `data`
linked its method to a `data` method or field for `low_cohesion`.

The port's Python scopes query files every definition whose nearest enclosing class or
function is a class in the member namespace: methods, nested classes, class attributes and
`__init__` fields. An attribute's name, on any receiver, reads the members first and falls
back to the values, as it read every name before. A bare name in a method reads only the
values. The class body itself reads its members first, so `@width.setter` and `y = x + 1`
still resolve. A method's header reads them first too: its defaults and annotations run in
the class body, so `def scaled(self, factor=DEFAULT) -> Kind` reaches the class attribute
and the nested class. A function nested in a method reaches them from its header as well,
which Python would not, since the query cannot tell that header from a method's. A new
predicate, `#not-nearest-ancestor?`, lets the query make that split.
On rich `shadowed_variable` drops from 262 to 95, every sampled removal a local whose only
outer binding was a method, a field or a class attribute. `unused_local` drops from 18 to 10
and `local_count` from 139 to 134, both from dataclass and test-class attributes that were
read as function locals. `low_cohesion`, `unreferenced` and `misplaced` do not move on rich.

## A binding flag names its binding

Dendro.jl reports `unused_parameter`, `unused_local` and `shadowed_variable` with an empty
label, so a report says which line holds the unused parameter but not which of its
parameters it is. The port labels a flag whose node is a binding's name, a scope definition
or a `@parameter_name` capture, with that name, and gives every flag's location the column
its node starts at. The text report prints `flags.py:38  [factor]  unused_parameter (high)`
where Dendro.jl prints `flags.py:38  unused_parameter (high)`, and the language server
ranges the diagnostic over the name. The label is evidence, so the ratchet keys these
findings as Dendro.jl does.

## A flag names the callable holding it, and a handler its variable

Dendro.jl leaves a flag's unit empty unless the flagged node is itself a function, so a
report of `empty_catch` names neither the function nor the error it drops. The port keeps
the unit empty, since it is the finding's identity, and records the innermost callable
holding the node in a new `within` field of the location, omitted when empty. A handler
`empty_catch` reports is labelled with the variable it binds, read from a `@catch_name`
capture the port's queries add for every language with a `@catch`; Dendro.jl's queries have
no such capture. The text report prints `flags.js:12  [err]  empty_catch (high)` where
Dendro.jl prints `flags.js:12  empty_catch (high)`, and the language server reads
`tryParseJson: empty_catch discards err (high)`. Both fields are evidence, so the ratchet keys these
findings as Dendro.jl does.

## The text report hides findings fired by their percentile alone

Dendro.jl's text report lists every unsuppressed finding, an `ok`-band one its corpus
percentile fired included. The port's text report leaves those out and closes with a line
counting them, `N finding(s) ranked by percentile alone hidden; --all shows them`, and
`deadhead check --all` lists them as Dendro.jl does. The language server, the agent hooks and
the MCP server already left them out by default, so the text report now reads the same set
they publish. Over the twelve sanity corpora under the built-in defaults, 11,446 of the
29,541 unsuppressed findings are percentile-only, 39% overall and more than half on axios,
monolog and zod, so they bury the band-fired findings a reviewer acts on. A
percentile-only finding says a unit ranks high against its own corpus, not that it breaches a
standard. The `github` and `json` formats keep every
finding, the JSON schema is unchanged, and `--check` and `--since` gate as before, since
their findings all sit at the `high` band.

## A metric with fewer than 20 readings is not ranked

Dendro.jl ranks a per-unit metric against however many readings the scan holds, so in a
small codebase the highest reading of every metric sits at p100 and fires on its rank
alone. On a five-function test repository it reported 14 findings, 12 of them `(ok; p100)`
lines that ranked the code against itself. The port withholds a metric's rank in a
language until the scan holds 20 readings of it there, the count at which the default cut
of p95 first takes a whole reading. Under that floor the reading is scored on its band
alone, its JSON `percentile` is `null`, and the MCP server's `explain` names the floor as
the reason. That repository now reports its two band findings. Over the twelve bench
corpora the floor removes 19 findings, all in a side language with 1 to 9 readings, such as
libuv's Python and JavaScript build scripts; the smallest distribution still ranked holds 26
readings.

## `low_cohesion` skips small files

Dendro.jl reads every file with two or more units, so four unrelated helpers in 24 lines
report `low_cohesion 4 (warn)`. That is a helper file, and splitting it into four files
would help no reader. The port skips a file with fewer than 5 units or fewer than 40 lines,
and leaves it out of the percentile baseline too. Over the twelve sanity corpora 70 of the
875 findings sat under that floor. A sample of them read as parallel wrappers, interfaces,
platform stubs and short test files. The `[low_cohesion]` table's `min_units` and `min_lines`
move the floor, and setting both to 0 restores Dendro.jl's reading.

## A control-free function clears the clone floor on its body

Dendro.jl asks a whole function with no control flow to hold twice `min_size` named nodes,
20 by default, counting its signature. A typed signature is large: in Rust
`pub fn is_definition(&self, n: NodeId) -> bool` is about ten named nodes, so a one-line
accessor, a builder setter or a trait forwarder cleared the floor on its types and paired
with every other of the same shape as a `duplicate` at the `high` band. The port counts the
function's body against the floor and adds the rest, the signature, to it, so a function
with no body to set apart reads as before. A function with control flow is unchanged. Over
the twelve sanity corpora `duplicate` falls from 4,640 to 3,791 and `near_duplicate` from
1,135 to 1,058, every language moving, and `reimplementation` gains 40 pairs the clone
passes no longer claim. A sample of the dropped clusters read as one-line
getters, setters, forwarders and test stubs. Deadhead's own source shed 16 `deadhead-ignore:
duplicate` directives that existed only for this.

## A rank most readings reach is not ranked

Dendro.jl ranks any metric with enough readings, so when many units share the value that
first reaches the cut, every one of them fires on its rank alone: 20 identical two-ternary
stubs all report `(ok; p100)`, and the book's `examples/hub` fixture reported 35
`function_length 2 (ok; p100)` lines. The port withholds the rank when the cut leaves out
under half the readings it is set to, more than 52.5% of them firing at the default p95, and
reads the metric on its band alone there. Its JSON `percentile` is `null`, the MCP server's
`explain` gives the reason `crowded` with the counts, and the cause scales with the cut, so
a cut of p50 still ranks a spread distribution. Over the twelve sanity corpora the firing
share of a ranked distribution has a median of 5.3%, reaches 13 to 15% on large healthy
ones, and peaks at 30%, so the bound withholds nothing there and the corpus snapshot does
not move; it catches the degenerate case, a small scan of near-identical units.

## A Rust `let` binds from the end of its statement, within its block

Dendro.jl's Rust scopes are the file, functions, `impl`, `mod` and `trait`, and every
definition binds throughout its scope. A `let` anywhere in a function therefore bound every
same-named reference in it: a call `sites(out)` written before a closure declaring
`let mut sites = ...` named the closure's local, and `let aliases = aliases();` named
itself, so the function `sites` or `aliases` read as `unreferenced`. A struct declared inside
one test function bound every same-named reference in the file.

The port makes a Rust block a scope, and the scopes query tags a `let` statement
`@binds_after`, so its name binds from the end of the statement to the end of its block:
never before it, in its own initializer, or outside the block. A later `let` of the same
name takes over from its own statement on. `shadowed_variable` asks the same question of an
outer name, so a `let` nested in another's initializer shadows nothing. On clap, the
sanity corpus written in Rust, `unreferenced` loses two false positives, `low_cohesion`
gains 16 test files whose per-test types no longer link every test to the first, and
`shadowed_variable` gains 27 shadows in nested blocks and closures that a function-wide
scope could not see.

Go, Java, C, C++ and Ruby shared the defect and take the same fix. A Go block, closure,
`if`, `for` or `switch` header and case clause, a Java block, lambda, `for` header and switch
body, and a C or C++ compound statement, `for` header and (C++) lambda are scopes. A Go
`:=`, a Java declarator and a Ruby assignment bind from their end; a C or C++ declarator
binds from the end of its name, since C's scope starts there and covers the initializer.
Over the sanity corpora `shadowed_variable` moves on caddy 554 to 1,045 (mostly a nested
`if err :=` hiding an outer `err`, as `go vet`'s shadow check reads it), puma 190 to 21 and
jackson-core 52 to 32 (a later class-level local or a static block's loop counter no longer
"hides" every method's local), Catch2 24 to 19 and libuv 4 to 5. caddy loses one
`unreferenced` false positive (`ceiling := w.ceiling()`), and its `misplaced` count gains
five test functions whose calls now resolve across files. JavaScript and TypeScript take
their own rule, in the next section.

## A JavaScript `let` or `const` binds within its block, and a `var` within its function

Dendro.jl's JavaScript and TypeScript scopes are the file, functions, class bodies and object
literals, so every local bound throughout its function. A `const helper` in a nested block
bound a call `helper()` made outside the block, a loop's `let i` at the top of a script bound
every function's `i`, and a class declared inside a test callback was filed one scope too
far out and read as an unused top-level class.

The port reads a file as an ES module, which is strict. `let`, `const`, `class` and a
function declaration bind throughout their block, hoisted with a temporal dead zone, so a
nested function may read a `const` declared after it, and no `@binds_after` applies. A
`var` binds in its function, past every block. Two captures carry this as data: a block, a
`for` or `catch` header and a switch body are `@scope.block`, and a `var` declaration is
`@function_scoped`, which binds its names in the nearest enclosing scope that is not a block.

`shadowed_variable` follows the same reading. A `var` is held by its function, not the block
it sits in. An outer variable declared after the inner one in the same function is not
hidden, since it is unassigned wherever the inner one is; a function declared later, or a
variable read from inside a closure, still is. ESLint's `no-shadow` makes the same split
by default. That last rule is general: it also stops Julia top-level loops hiding a global
assigned further down, and a Python class attribute hiding a name its function assigns later.

Over the sanity corpora `shadowed_variable` moves on zod 141 to 95, axios 25 to 21, Flux.jl
61 to 28 and rich 265 to 262, and caddy 1,045 to 1,105 from a minified JavaScript test
fixture. `unreferenced` drops zod 17 to 1 and axios 7 to 5, each a class declared inside a
callback or an ambient `declare module`, and caddy 213 to 197 in that same fixture.
`low_cohesion` gains two files on
zod and one on axios, whose functions no longer link through a script's top-level loop
counters.

A `for (const k of xs)` or `for (let k in o)` header declares its loop variable in the
header's block scope, and a `for (var k ...)` declares it in the function. Dendro.jl defines
no loop variable there, so a use of `k` in the body bound whatever `k` was in scope outside
the loop. A destructured header, `for (const [a, b] of xs)`, still defines nothing, as a
destructured `const` does not. `local_count` moves on zod 592 to 637 and axios 328 to 340,
each checked function holding a loop variable it now counts, and caddy's minified fixture
gains three `shadowed_variable` findings.

## A Go `err` declared with `:=` hides nothing

Go code declares its error afresh at each call, `if err := f(); err != nil`, and with block
scopes every such `err` hides the function's own. `go vet`'s shadow check reports them, but
the idiom is deliberate and the reports buried every other Go shadow: caddy's
`shadowed_variable` doubled from 554 to 1,045 when blocks became scopes, nearly all of the
gain an inner `err`. Dendro.jl, scoping only functions, saw none of them.

The port's Go scopes query files an `err` a `:=` binds as an `assign` definition, the kind
Julia uses for a rebinding of an enclosing local, where every other name is a fresh `local`.
It still binds, resolves and counts as a local, and `unused_local` still reports one nothing
reads; only `shadowed_variable`, which asks about fresh locals, passes it by. On caddy
`shadowed_variable` drops from 1,108 to 698 and no `err` finding remains. No other count
moves on the twelve sanity corpora.

## A JavaScript or TypeScript member is reached only through a property

A bare name in a method never reaches a class's methods or fields, nor an object literal's
methods: JavaScript reads them as `this.name` or `obj.name`. Dendro.jl files them in the
class body or object literal scope among the values, so a `const regex = ...` in a method of
a class with a `regex()` method read as `shadowed_variable`, and `static parseParameters(v)
{ return parseParameters(v); }` bound its call to the method itself, leaving the
module-level function it forwards to `unreferenced`.

The port's JavaScript and TypeScript scopes queries file a method definition, a field and a
TypeScript parameter property in the member namespace. A property name, on any receiver,
reads the members first and falls back to the values, as every property name read the values
before. A bare identifier reads only the values. On zod `shadowed_variable` drops from 95 to
64, every removal a local named like a method, getter or field of its class, and
`unreferenced` drops from 1 to 0, a module-level `safeParse` that an object method of the
same name called. On axios `shadowed_variable` drops from 21 to 20 and `unreferenced` from 5
to 2, the `parseParameters` forwarder above and the two helpers only it reaches. The bare
calls that now reach the module-level function move `distant_definition`: zod gains seven
functions in `v4/classic/schemas.ts` whose only use is the forwarding method far above them,
and axios gains one and loses two that fall below the percentile cut. `low_cohesion` moves
in two zod files and one axios file, from bare names that no longer link a function to a
same-named method.

## A Java method is reached only by a call or a method reference

Java keeps methods and variables in separate namespaces (JLS 6.5): a local `size` never hides
a `size()` method, and a call `size()` reaches the method even past that local. Dendro.jl
files a method among the class body's values, so every local named like a method of its
class read as `shadowed_variable`, and a call after such a local bound to the local.

The port's Java scopes query files a method declaration as a member. A call's name, bare,
after any receiver or after type arguments (`this.<T>m()`), and a method reference's name
(`this::m`, `Type::m`) read the members first and fall back to the values. Every other name,
a field access included, reads only the values, so a local hiding a field is still a shadow.
On jackson-core `shadowed_variable` drops from 32 to 0, every one a local named like a method
of its class, such as `final int capacity` beside `capacity()`. `low_cohesion` gains one test
file and rises in two others, whose methods were linked only by locals named like a method.
No other count moves on the twelve sanity corpora.

## A Go method is reached only through a selector

A Go method is named only through a selector, `v.name()`, `v.name` as a method value or
`T.name` as a method expression, yet it hoists to file scope. Dendro.jl files it there among
the values, so a local `ceiling := w.ceiling()` read as `shadowed_variable`, and a type
`*x509.CertPool` in a method's signature bound to a method `CertPool` in the same file.

The port's Go scopes query files a method declaration as a member. Every field name, the
selector's included, reads the members first and falls back to the values, as it read the
values before; a bare identifier or type name reads only the values. On caddy
`shadowed_variable` drops from 698 to 683, every removal a local named like a method.
`distant_definition` gains two (a method whose only nearby "use" was a same-named type in a
signature), `misplaced` gains one test whose `rr.Status()` calls now reach the method in
another file, `low_cohesion` loses one file and two `scattered` values move by one. No other
count moves on the twelve sanity corpora.

Cross-file resolution follows the same rule. A bare name left unbound in its file never
reaches a method in another file, where Dendro.jl matched it to every method of that name in
the package. A parameter `run` called as `run()` drew an edge to each `run` method, and a
composite-literal key such as `adminHandler{allowedOrigins: ...}` pulled a test toward the
method `allowedOrigins`. On caddy `misplaced` drops from 143 to 137, `scattered` from 13 to 12
and `hub` from 15 to 14. `divisible_package` gains one directory, and `unreferenced` gains one
method that only a same-named local in another file had reached.

## A dangling symlink is not a source file

Dendro.jl lists every directory entry whose name a grammar claims, so a symlink whose target
is missing reaches the reader and the scan stops with "No such file or directory". One
broken link, such as a link into a build directory that has not been built, ended the whole
scan. The port counts a symlink only when it resolves to a file, and a dangling one is left
out the way a symlinked directory already was. No count moves on the twelve sanity corpora,
which hold no dangling links.

## A file reached through a symlink is read once

Dendro.jl lists a symlinked file under the link's name as well as the target's, so one file
is measured twice, counts twice in the baseline, and is reported as an exact `duplicate` of
itself. The port drops a symlink whose target the corpus already holds, under its own name
or through an earlier link, and keeps a link to a file outside the corpus under the first
link's name. No count moves on the twelve sanity corpora, which hold no symlinked source.

## A `goto` label ends an unreachable run

Dendro.jl reports the first statement after a `return`, `break`, `continue` or `throw` in
the same block. In C a cleanup label follows a `return` by design, `return 0; fail:
free(p); return -1;`, and the `goto` that lands on it makes it reachable, so every such
function was reported. The port's C, C++, Go and PHP queries tag a label as `@jump_target`,
and `unreachable_after_jump` treats the code from a jump target on as reachable again. On
libuv the count drops from 53 to 4, every removal a label, and on lexbor from 126 to 3.
No other count moves on the twelve sanity corpora.

## A preprocessor line is not unreachable code

Dendro.jl reads a C or C++ preprocessor line as a statement, so `#undef X` or a
`#pragma warning(pop)` block after a `return` was reported as dead code. tree-sitter also ends
a `case` at a preprocessor line, which leaves the case's `break` beside the next `case` label
in the switch body, and the label was reported as dead. The port's C and C++ queries tag a
directive and a conditional block's condition `@trivial_body`, tag a conditional block
`@conditional_block`, and tag a `case` label `@jump_target`. `unreachable_after_jump` skips a
directive, reads through a conditional block to the code inside, and resumes at a case label.
`trivial_wrapper` and `empty_body` skip a directive too, so a `#pragma` no longer hides a
one-call body.
On libuv the count drops from 4 to 1, on Catch2 from 7 to 3, and on lexbor from 3 to 2, every
removal a directive or a split case. A directive no longer hides a dead statement either.
`return x; #ifdef DEBUG log(x); #endif` still reports `log(x)`. No other count moves on the
twelve sanity corpora.

## A root spelled `.` or `./src` resolves like any other

Dendro.jl keys its corpus by each file's path as the walk produced it, `./src/a.jl` under a
root given as `.`, while the resolvers normalise every joined target to `src/b.jl`. The two
never met, so a scan of `.` resolved no `include`, `import` or `require` at all: on Gumbo.jl
`deadhead check .` reported 38 `unreferenced` findings against 1 for the same tree named by its
absolute path, lost its `dependency_cycle`, and `graph change . --base` drew every edge as
gone. The port normalises the corpus keys the same way the joins are normalised, so the
spelling of a root no longer changes the result. No count moves on the twelve sanity
corpora, which the snapshot names by absolute path.

## A moved file keeps its findings under `--since`

Dendro.jl pairs renames for `--base` but keys the ratchet's base findings by the path each
file had at the base revision. A file the change moved therefore matched nothing, and every
error-severity finding it already carried read as new: in a scratch repository, a staged
`git mv` with no edit failed `check --check --since HEAD` on all three of the file's
findings, as did the Claude Code stop hook that gates on the same ratchet. The port reads the
renames off the same diff `--base` uses, keys each base finding under the path its file moved
to, and reads a moved file at its old path when only the new path is scanned. A move made
without `git add` is paired too, for both options: `--base` reads every line of an untracked
file as changed, so an unpaired move put the whole file in scope. No count moves on the twelve
sanity corpora, which have no working-tree changes.

## A renamed file draws nothing in `graph change`

Dendro.jl keys the change view's base edges by the path each file had at the base revision.
A renamed file therefore drew every edge into it twice, once `gone` under the old path and
once `new` under the new one: in a scratch repository, `git mv src/b.jl src/c.jl` with the
include line updated drew `m.jl -.->|gone| b.jl` and `m.jl ==>|new: helper, other| c.jl`,
though no reference changed. At unit granularity a renamed file's own references read the
same way. The port keys the base edges under the path git paired each file with, the renames
the `--since` ratchet follows, so a rename alone draws nothing. A renamed file whose edges did
move is labelled `c.jl (was b.jl)`, the convention a renamed unit already uses.

## A directive in a multi-line comment reaches the line below the comment

Dendro.jl scopes a line directive to the line its comment opens on and the line below. A
directive inside a multi-line block comment, such as a Javadoc or a `#= =#` block above a
function, therefore covered the comment's own first two lines and never the definition under
it, in every language with block comments. The port scopes a directive to every line its
comment spans and the line below the last, so the definition under a doc comment is the one
it accepts. A single-line comment covers its line and the next, as before.

## A grouped Go declaration counts each name

Dendro.jl's `parameter_count` counts the children of a signature's parameter list. Go's
grammar puts `a, b, c int` in one child, so `func f(a, b, c, d, e, g int)` read 1 and the
same signature written with six types read 6. The port counts the `@parameter_name`
captures each child declares, and one for a child that declares none, so an unnamed,
destructured or `self` parameter keeps its place and every other language reads as before.
Names inside a nested parameter list, such as a function-typed parameter's own, belong to
that list. On the twelve sanity corpora only caddy moved, from 383 to 436 `parameter_count`
findings: `SRV` in `modules/internal/network/dynamicupstreams.go` now reads 9 where it read
5, and most of the rest are readings of 2 to 4 that now clear the percentile cut.

## A library holding nothing to compare warns

Dendro.jl checks only that a library root is a directory. An existing directory with no
file in a language the scan reads resolved to nothing all the same: in a scratch project,
`--library x=emptylib` over an empty directory scanned with exit 0 and no word, and
`library_duplicate` could never fire. The same held for a library in another language than
the scanned corpus, and for one whose `ignore` patterns dropped every file. The port warns,
naming the library and its roots, on stderr, in the MCP notes and as an LSP diagnostic on
the config. A warning and not an error, since a polyglot repository can declare a library
for one language and scan a directory holding only another. No count moves on the twelve
sanity corpora, which declare no library.

## A passed-over subdirectory config warns

Dendro.jl reads one config per run, at the git toplevel, and so does the port. A
`.deadhead.toml` in a scanned subdirectory was skipped without a word: in a scratch repository
with no root config, `sub/.deadhead.toml` turning `empty_catch` off, `deadhead check sub` still
reported `empty_catch` and nothing said the file was passed over. The port keeps the one
config per run and warns when the first scanned path's directory holds a `.deadhead.toml` the
cascade did not read, naming both files and the `--config` flag that reads the skipped one.
No count moves on the twelve sanity corpora, which the snapshot scans with `--config`.

## A Go method's parameters are its signature's, not its receiver

Dendro.jl's Go query tags every `parameter_list` as a parameter list, and `parameter_count`
reads the first one in the definition. A method's receiver is a `parameter_list` written
before its signature, so `func (h *Handler) finalizeResponse(rw, req, res, repl, start,
logger, upstreamAddr)` read 1, and so did every other method. The port tags only the
`parameters:` list of a function or method declaration. On the twelve sanity corpora only
caddy moved, from 436 to 317 `parameter_count` findings: `finalizeResponse` now reads 7 and
`serveBrowse` 6, and the 239 two-parameter functions that left had cleared the percentile cut
only because every method sat at 1 beneath them.

## An `else if` continues its chain in every language

Dendro.jl tags `@continuation` only where a grammar has an `elif`-style node: Bash, Julia,
PHP's `elseif`, Python and Ruby. Every other grammar writes `else if` as an `if` inside the
`else`, so each link of the chain nested one level deeper than the last, and cost one more in
`cognitive_complexity` than the one before. A four-link chain in C read depth 4 where the same
chain in Python read 1. The port tags that inner `if` as `@continuation` in C, C++, Go, Java,
JavaScript, TypeScript, Rust and PHP's `else if`, and a continuation adds no nesting level.
`cyclomatic` and `npath` read as before. Catch2's `classify_outliers` now scores
`cognitive_complexity` 6 where it scored 15, and libuv's `search_path_join_test`
`nesting_depth` 2 where it read 4. Lower readings move the percentile cuts down, so counts
rise in some corpora (libuv `nesting_depth` 186 to 561, as its cut fell to depth 2) and fall
in others; every count that moved is in `xtask/corpus-snapshot.tsv`.

## The default branch adds no path in any language

Dendro.jl leaves the default branch out of `@decision` where the grammar gives it its own
node (Go, JavaScript, TypeScript, PHP, Ruby) and counts it where it does not: C and C++
`default:` is a `case_statement`, Java's `default` a `switch_label`, Bash's `*)` a
`case_item`, and Rust's `_ =>` a `match_arm`. The same three-way switch read 4 in Go and 5 in
C. The port matches the default by its text in those five languages and leaves it out; a
guarded `_ if c =>` arm still counts. On the sanity corpora `cyclomatic` moved in five:
bash-it's `_tmux` reads 38 where it read 49, one less for each of its eleven `*)` items, and
clap's `gen_updater` 12 where it read 16, one less for each `_ =>`. jackson-core's count rose
from 341 to 397 as its percentile cut fell to 7.

A Rust `match` must be exhaustive, so it has a default whatever its last arm says. One that
ends in a binding such as `n =>` or a variant such as `None =>` still counted every arm, so
`match x { Some(v) => v, None => 0 }` read 3 where the `if let ... else` it replaces read 2.
The port tags every arm after the first, N-1 decisions for N arms. On clap `cyclomatic` fell
from 214 to 203.

## `parameter_count` reads the definition's own list

Dendro.jl's `parameter_count` reads the first parameter list in a definition, and in four
languages that can be a list belonging to something else. A TypeScript function type in the
generics, `f<F extends (x: number, y: number, z: number) => void>(cb: F)`, read 3; a C++
return type `std::function<void(int, int, int)> f(int a)` read 3; a Rust bound
`fn f<F: Fn(i32, i32, i32) -> i32>(f: F)` read 3; and a bare JavaScript or TypeScript arrow
`x => g((p, q) => p)` read its nested arrow's 2. Each query now tags only the definition's
own list, and a bare arrow's lone parameter counts one, where it read 0. No count moved on the
sanity corpora.

A definition written with no list at all, Ruby's `def f`, has none of its own, and both read
the first list in its body instead: `def f; x = 1; def g(a); a; end; end` counted `g`'s one
parameter. A list at or after the definition's body start now belongs to the nested callable,
for `parameter_count` and for the parse-error check `unused_parameter` makes, as it already
did for `function_length`.

## Python's `/` and C's `(void)` are not parameters

Dendro.jl's `parameter_count` counts every named child of the parameter list. Python's `/`
is a `positional_separator` node and C's `(void)` a `parameter_declaration`, so
`def f(self, a, /, b)` read 4 and `int f(void)` read 1. The port adds a
`@parameter_marker` capture for a list child that names no parameter, which the count skips:
those read 3 and 0. No count moved on the sanity corpora.

## Ruby's keyword parameters are not positional

Dendro.jl marks a keyword boundary only in Julia and Python, so a Ruby signature counted
every parameter it declared: `def send_http_read_all(req = GET_11, host: nil, port: nil,
path: nil, ctx: nil, ...)` read 8, though seven of those are keywords. The port tags Ruby's
splat, keyword, hash-splat, block and forwarding parameters as `@keyword_boundary`, as at
Python's `*args`, so it reads 1. On the sanity corpora only puma moved, from 141 to 204
`parameter_count` findings: signatures made of keywords left, and two-parameter ones cleared
the lower percentile cut.

## Python's and PHP's `match` count like a `switch`

Dendro.jl's Python and PHP queries predate `match`: neither tags its arms as decisions nor
the construct as a nesting or multi-way branch, so a function made of one eight-arm `match`
read `cyclomatic` 1 and `cognitive_complexity` 0. The port reads `match` as each language's
`switch`: a non-default arm is a decision, the construct charges cognitive complexity once
and nests what it holds, and PHP's arms join NPath's case family, which Python's already
did. Python's `case _:` is the default and no decision. On the sanity corpora only monolog
moved: `cyclomatic` 89 to 106 and `npath` 98 to 111. `Level::toPsrLogLevel` reads 9 for its
eight arms, where it read 1.

## A Ruby modifier branches like its block

Dendro.jl's Ruby query tags `if`, `unless`, `while` and `until` blocks as decisions and
nesting, and not their modifier forms, so the guard clause `return 0 unless a` was no
branch at all where C's `if (!a) return 0;` was one. Idiomatic Ruby writes most guards that
way. The port tags `if_modifier`, `unless_modifier`, `while_modifier` and `until_modifier`
like their blocks, and `rescue_modifier` as a decision like `rescue`. On the sanity corpora
only puma moved: `cyclomatic` 133 to 149, `cognitive_complexity` 155 to 146,
`nesting_depth` 34 to 179 as its percentile cut fell to depth 2, and `duplicate` 104 to 109,
since a function whose only control flow is a modifier guard is now held to the lower clone
floor for functions with control flow (`cert_pem=` and `key_pem=` in `minissl.rb`).

## C++'s `and` and `or` short-circuit

Dendro.jl's C++ query tags `&&` and `||` as short-circuit operators and not their
alternative spellings `and` and `or`, so `a and b or c` added no path to `cyclomatic` and
nothing to `boolean_complexity`. The port tags both spellings. No count moved on the sanity
corpora.

## C++'s rvalue reference is no short-circuit

Dendro.jl's C++ query tags every `&&` token as a short-circuit operator, and tree-sitter-cpp
uses the same token for an rvalue or forwarding reference (`T&& x`) and a `&&`
ref-qualifier. Each one in a signature added a path to `cyclomatic`, a point to
`cognitive_complexity` and one to `boolean_complexity`. The port tags `&&`, `||`, `and` and
`or` only as the operator of a binary expression. On Catch2, `cyclomatic` fell from 267 to
245 and `cognitive_complexity` from 282 to 256 (`run_for_at_least`, taking `Fun&&`, reads 3
where it read 5). `duplicate` fell from 837 to 727 and `near_duplicate` from 23 to 18: a
move constructor or forwarding function with no control flow had read as having some, so it
was held to the lower clone floor for functions with control flow. It now clears the block
floor like any other control-free function.

## Ruby's `case ... in` branches like `case ... when`

Dendro.jl's Ruby query tags `when` arms and `case`, and not the pattern-matching form, which
tree-sitter-ruby parses as a `case_match` with `in_clause` arms. A `case ... in` added
nothing to `cyclomatic`, `cognitive_complexity` or `nesting_depth`. The port tags each
`in_clause` as a decision and an arm, except a bare `in _` (the default, as Python's
`case _:` is), and `case_match` as a multi-way, nesting construct. No count moved on the
sanity corpora: puma's one `case ... in` sits in a block at the top level of a script, which
is no unit.

## Go's unreachable code is read

Dendro.jl's Go query tags `block` as the body, and tree-sitter-go holds a block's statements
in a `statement_list` under it, so `unreachable_after_jump` saw one statement per block and
never fired on Go. The port tags a block's `statement_list` as a body as well. Clone detection
anchors a body that is all its enclosing body holds only once, at the enclosing one, so a
copied Go block is still one anchor. No count moved on the sanity corpora: caddy has no code
after a jump.

## Overlapping roots read a file once

Dendro.jl drops a repeated path only when two roots spell it the same way, so `check . src`
listed `./src/a.py` and `src/a.py` as two files. The file was measured twice, weighed twice
in the percentile baseline, and reported as an exact duplicate of itself. The port compares
collected paths as absolute and normalised, keeping the first spelling, so the file is read
once. `graph`, the MCP server and library roots collect files the same way and share the
fix. No count moved on the sanity corpora, which are each scanned from one root.

## Go's trivial wrappers are read

Dendro.jl's `trivial_wrapper` reads a function body's one statement and asks whether it is a
call or wraps one directly. tree-sitter-go nests a block's statements in a `statement_list`
and a `return`'s values in an `expression_list`, so the rule saw one list where it expected
a call and never fired on Go. The port reads through a body holding only another body and
through a node whose one child is named and stands for it alone. caddy's `trivial_wrapper`
count rose from 144, all of them JavaScript, to 475; hand samples were all one-call bodies
(`init` registering a module, an encoder forwarding to the one it wraps). Flux.jl gained one,
a short-form definition whose `begin ... end` holds a single call.

## A Go loop label is no jump target

The port's C, C++, Go and PHP queries tag a label as a jump target, so the code after it is
reachable past a `return`. A Go label names a loop for `break` and `continue` as often as a
`goto` target, and `return; L: for { ... }` then read as reachable though nothing can enter
it. Go now tags the label's name `@label` and a `goto`'s label name `@goto`, and
`unreachable_after_jump` treats a labelled statement as a jump target only when a `goto` in
the same callable names it. C, C++ and PHP keep every label a jump target, since a label
exists there only for a `goto`, which a macro can hide. No count moved on the sanity corpora.

## Rust's unreachable code is read

Rust writes `return x;` as a `return_expression` inside an `expression_statement`, and
Dendro.jl tags only the expression as a terminator, so the block's child was never one and
`unreachable_after_jump` never fired on Rust. The port tags the statement too. A jump under
`#[cfg(...)]` may be compiled out, as clap's `return (None, None);` under
`#[cfg(not(feature = "wrap_help"))]` is, so a new `@conditional_attribute` capture marks the
attribute and the rule lets no jump after one end its block. No count moved on the sanity
corpora: clap has no dead code after a jump.

## A Bash local is one `local` declares

Dendro.jl's Bash scopes query reads every `variable_assignment` as a fresh local, but Bash
scopes variables dynamically: a bare assignment inside a function writes the global of that
name (`PS1=...` in a theme's prompt function, `COMPREPLY=()` in a completion), and a command's
environment prefix (`IFS=: read -r x`) binds for that command alone. bash-it reported 518
`unused_local` findings, most of them globals. The port binds a function's local only at a
`local`, `declare` or `typeset` that assigns a value, keeps a top-level assignment a global,
and no longer reads an assignment's target as a use. A local declared without a value is left
out, since it often exists for a callee to write through dynamic scope, as zsh's `_arguments`
writes `state` and `line`. bash-it `unused_local` fell to 54 and `shadowed_variable` from 26
to 0 (each a global written from a function), clap's completion scripts dropped 15
`COMPREPLY`s, and puma's benchmarks two globals and one shadowing.

## A comment explains an empty body in Python, Ruby and Julia

`empty_body` and `empty_catch` count a comment as the body's content, so a brace-delimited
`{ /* why */ }` is explained and not reported. tree-sitter-python ends a block at its last
statement, so the comment above a lone `pass` is a child of the definition or `except` clause,
not of the block; Ruby's grammar gives an empty `def` or `rescue` no body node at all and
hangs the comment on the definition; Julia's leaves the comment under a bodyless `catch` as
the clause's next sibling. Dendro.jl reports all of these. The port counts a comment that is a
child of the definition or handler, and for a handler one between it and the construct's next
clause. A comment deeper down, such as a commented-out parameter name, explains nothing.
rich's `empty_catch` fell from 10 to 5, each one a commented `except ...: pass`. Catch2's
`empty_body` fell from 135 to 133: both were one struct tree-sitter-cpp fails to parse,
whose error recovery made it a unit holding comments.

## Python's `...` handler is an empty catch

Python's `pass` is a no-op statement, so a handler holding only `pass` reports
`empty_catch`. A handler holding only `...` discards the error the same way but read as doing
work. The port tags a lone `...` in an `except` block as a no-op. A function whose body is
`...` stays unreported: that is a stub or protocol method, Python's spelling of a bodyless
declaration. No count moved on the sanity corpora.

## A Python `...` stub keeps its parameters

Dendro.jl reports `unused_parameter` on a function whose body is only `...`, though it never
reports a bodyless declaration's parameters in the languages that can write one, such as a
TypeScript overload. `...` is how Python writes a Protocol member or an `@overload`
signature, so its parameters are the declared interface and the body cannot use them. The
port tags such a body `@stub_body`, after an optional docstring and with a comment allowed on
the `...` line, and the flag rules read the function as bodyless. `raise
NotImplementedError` is a body and still reports. rich `unused_parameter` fell from 183 to
155, pandas from 3,572 to 1,862 and mcp-python-sdk from 2,391 to 2,084 with every rule on;
every finding removed sat in a `...` stub, and no other count moved.

## A body that throws is no trivial wrapper

Dendro.jl reads a body as one delegating call when its only statement has one call as its
only child, so `raise UnsupportedOperation("write")` and `throw std::runtime_error("x")`
reported `trivial_wrapper`: the call there builds the exception, and the function throws it
rather than delegating. The port skips a statement tagged `@terminal` unless it returns,
which covers `raise`, `throw`, Go's `panic`, Rust's `panic!` and Bash's `exit` and `return`.
A Rust `return g(x);` still reports. On the twelve corpora `trivial_wrapper` fell by 34:
Catch2 681 to 672, jackson-core 832 to 817, rich 97 to 92, caddy 475 to 473, axios 883 to
881 and bash-it 52 to 51. Every removed site was a throw, a panic or a Bash `return`.

## A Rust function asserting its bounds has no empty body

`fn assert_send_sync<T: Send + Sync>() {}` asserts at compile time that a type meets its
bounds, and a test calls it as `assert_send_sync::<Digest>()`. Dendro.jl reads only the
block, so it reports `empty_body`. The port tags the trait bounds and `where` clause of a
Rust function taking no arguments `@init`, as it tags a constructor's initializer list, and
the rule skips its body. A function taking arguments, or carrying no bounds, still reports.
No count moved on the twelve corpora.

## A string literal is one node to clone detection

Dendro.jl folds every named node into a subtree's hash and size, and most grammars parse a
string's text into named pieces: Rust's `"a\nb"` holds `string_content`, `escape_sequence`
and `string_content`, while `"ab"` holds one piece and `""` none. Two copies differing only
in a message's line breaks hashed apart, and a call passing a long multi-line literal grew
past the clone floor on the literal's escapes alone. The port tags a string's text and
escapes `@literal_text` and leaves them out of the hash, the size and the near-miss
sequence, so a literal is one node whatever it holds. An interpolation stays in, since it is
code. On the twelve corpora `duplicate` moved in nine: axios fell from 238 to 228 and zod
from 588 to 568, and jackson-core rose from 586 to 602, its new pairs differing only in a
literal such as `""` against `"alpha"`. A block one literal piece over the floor falls under
it. `near_duplicate` moved in ten, and `reimplementation`, which reads the same sizes for
its floor and its size ratio, in eleven.

## A lone statement never anchors a clone

Dendro.jl anchors any function or block that clears the size floor, so a function whose body
is one call over a long table of literal cases anchors, and two such tables of equal length
hash alike although they share only their shape. The port leaves out a function or block
holding one statement without control flow, comments aside: a short function's expression,
a curried arrow and a component returning one element tree are lone statements too. A copy
of one still reports inside a larger clone around it. On the twelve corpora `duplicate` fell
in all of them, by 76 in zod and 60 in caddy, where the clusters that went are error
returns building one struct, iterator accessors and single-call blocks. `near_duplicate`
fell in nine, and `reimplementation` moved by a few in six.

## A lookup table never anchors a clone

Dendro.jl anchors a function whose body is one `match` or `switch`, since the branch is
control flow. With a literal's text out of the hash, two maps from an enum's variants to
their names then hash alike whenever they have as many arms. The port leaves out a function
or block that is one multiway branch holding no call, operator, assignment or other control
besides its arms, and the block holding such a branch's cases, as Python's `match` does. A
branch whose arms assign changes state and still anchors. On the twelve corpora `duplicate`
fell by seven in five of them:

- enum-to-value maps in clap, monolog and libuv;
- a generated parser's `goto` tables in puma;
- three switches in Catch2 that its amalgamated source copies verbatim from `src`.

## Comments are no part of a clone

Dendro.jl folds every named node into a subtree's hash and size, comments included, so two
copies differing only in a note hash apart, and a short function clears the clone floor on
the comments around its code. The port leaves comments out of the hash, the size and the
near-miss sequence, as the clone literature defines Type-1 and Type-2 clones. On the twelve
corpora near pairs that differed only in comments became exact: in jackson-core
`near_duplicate` fell from 230 to 199 and `duplicate` rose from 588 to 618, its new clusters
mostly copies joining a cluster they had been split from by a comment. `duplicate` moved in
all twelve, `near_duplicate` in eleven and `reimplementation` in eight.

## A Python `global` or `nonlocal` assignment rebinds

`nonlocal x` or `global x` in a function makes `x = ...` there assign the outer variable, but
Dendro.jl reads every Python assignment as a fresh local, so `shadowed_variable` reported the
very variable the declaration names. The port tags the declared names `@outer_name`, and the
rule skips a local its own function declares outer. A function nested inside still binds its
own. mcp-python-sdk `shadowed_variable` fell from 105 to 61 with every rule on, rich from 96
to 91 and Catch2's Python tools from 19 to 17; each removed finding was a name its function
declared `global` or `nonlocal`.

## Ruby's bare `super` uses every parameter

A bare `super`, with no argument list, calls the parent method with every argument the
current one received, so `def error(*codes, &block); result = super; ...` uses `codes` and
`block`. Dendro.jl reads only named references, so it reported each such parameter as
unused. The port tags a bare `super` `@forwards_parameters`, and `unused_parameter` reports
no parameter of a method that holds one, inside a block too. `super()` and `super(a)` pass
only what they name and change nothing. A bare `super` that is a receiver, as in
`super.merge(extra: 1)` or `super.tap { ... }`, forwards every argument too: only a `super`
that is itself the called method, `super(a)` or `super do ... end`, leaves its call to decide.
puma `unused_parameter` fell from 37 to 32 and sinatra from 22 to 9 with every rule on; every
removed finding sat in a method calling a bare `super`.

## A PHP file's open tag does not end its leading comments

The walk reads a generator's note anywhere in the comments that open a file, so a note below
a license block still marks it. A PHP file opens with `<?php`, which is no comment, so the
search stopped there and only a note in the first five lines counted: the same header that
skipped a JavaScript file left a PHP file in the corpus. A profile now names a line its files
may open with that is no code, PHP's `<?php`, and the walk reads past it as it does a `#!`
line. No corpus count moved; neither monolog nor Slim has a generated file.

## Ruby's empty `rescue` is an empty catch

Dendro.jl's Ruby query tags no `@catch`, reasoning that a `rescue` keeps its handler inline
rather than in a block. tree-sitter-ruby holds a handler's statements in a `then` node, absent
when the handler is empty, which fits the model every other language uses. The port tags
`rescue` as a handler and its `then` as the body, so `rescue Errno::ESRCH` followed directly by
`end` reports `empty_catch`. puma's count rose from 0 to 66, each a bodiless `rescue` around a
`close` or `Process.kill`. A `rescue` holding only `nil` and the modifier `x rescue nil` stay
unreported, since both yield a value.

## Rust's `return g(x);` is a trivial wrapper

`trivial_wrapper` reads a statement whose only named child is a call. Rust's explicit
`return g(x);` is a return expression inside an expression statement, a level deeper, so only
the tail-expression form `g(x)` reported. The rule now reads through a return an expression
statement wraps. No count moved on the sanity corpora: clap writes its wrappers as tail
expressions.

The shell reads some variables itself: `IFS` for word splitting, `LC_*`, `LANG` and `TZ` for
the locale, `OPTIND` for `getopts`. A function sets them locally to change what its commands
do, never to expand them, so `local IFS=:` is not a binding `unused_local` reads. bash-it's
`unused_local` fell from 54 to 32 (16 `IFS`, three each of `LC_COLLATE` and `LC_CTYPE`), and
`local_count` from 64 to 62.

## Bash comparisons are read

Dendro.jl's Bash query tags no binary expression, so `identical_operands` never fired on Bash.
The port tags the `binary_expression` in a `[[ ]]` or `(( ))` test, so `[[ $1 == $1 ]]` reports.
No count moved on the sanity corpora.

## Bash's `:` is a no-op

Bash cannot write an empty function body, so `f() { :; }` is how it stubs one. `:` read as a
call, so the stub reported `trivial_wrapper` and never `empty_body`. The port tags a bare `:`
command, one with no argument, as a statement that runs nothing, as Python's `pass` is;
`: "${X:=1}"` expands its argument and still counts. bash-it's four `{ :; }` stubs moved from
`trivial_wrapper` (56 to 52) to `empty_body` (0 to 4).

## Bash's jump commands end a block

Bash's `return`, `exit`, `break` and `continue` are commands, and Dendro.jl's Bash query tags no
terminator, so `unreachable_after_jump` never fired on Bash. The port tags a command whose
text opens with one of the four. `[ -n "$1" ] && return 1` is a list rather than a command and
stays conditional. No count moved on the sanity corpora.

## Bash's arithmetic `for` is a branch

Dendro.jl's Bash query tags `for x in ...` and `while` as decisions and nesting but not the
arithmetic loop `for ((i = 0; i < n; i++))`, a different node in tree-sitter-bash, so that loop
added nothing to `cyclomatic`, `cognitive_complexity` or `nesting_depth`. The port reads both
loop forms alike. bash-it's `cyclomatic` rose from 55 to 56 and its `nesting_depth` from 54 to
55, each a function whose arithmetic loop now counts.

## Bash's arithmetic command is no body

tree-sitter-bash parses an arithmetic command `(( i++ ))` as a `compound_statement`, the
node a `{ }` group is, and Dendro.jl tags every `compound_statement` as a body. So
`duplicate_branches` compared two `case` arms that each opened with `((++index))` as
identical bodies, and NPath read an `if (( $# == 0 ))` condition as the `if`'s branch. The
port tags only a group opened by `{`. bash-it `duplicate_branches` fell from 2 to 0 and its
`npath` from 57 to 54; on bats-core `bats_pipe` read 216 rather than 960 and `bats_sort` 8
rather than 16.

## A PHP attribute or a Julia functor instance does not name its unit

Dendro.jl names a unit by its first identifier when the query tags no defining name. A PHP
method with an attribute, `#[DataProvider('cases')] public function testX()`, was named
`DataProvider`, and a Julia functor definition `function (m::Chain)(x)` was named `m`. The
port names the PHP method or function by its declared name and the functor by its type,
`Chain`. Labels moved on 89 of monolog's 1578 findings and 101 of Flux.jl's 1776, so a
ratchet keyed before the change reports those findings once more. Three `reimplementation`
pairs on monolog that the same-name gate hid while both tests were named `DataProvider` now
report (353 to 356).

## C++ `[[maybe_unused]]` parameters are not unused

Dendro.jl reports `int f(int a, [[maybe_unused]] int b)` as an unused `b`, though the attribute
is C++'s declared opt-out, as a leading underscore is. The port leaves the name of a parameter
declaration carrying `[[maybe_unused]]` untagged, so `unused_parameter` never reads it. The
port reads the declaration's attribute nodes, not its whole text, so a comment that mentions the
attribute (`int /* not [[maybe_unused]] */ b`) opts nothing out. For
that, a concept query may carry a `_`-prefixed helper capture for a text predicate to read,
which tags nothing; Dendro.jl rejects one as an unknown capture. No count moved on the sanity
corpora: Catch2's uses sit in macro bodies.

## Code after a jump in a `switch` arm is read

A `case` arm in C, C++, Go, Java, JavaScript, TypeScript and PHP holds its statements with no
body node around them, and Dendro.jl's `unreachable_after_jump` reads only body nodes, so
`case 1: return 1; g();` reported nothing while the same code in a block did. The port tags
an arm `@statements`, a new capture for a node that runs its children in order and is no body,
and the rule reads it as it reads a block. Tagging the arm `@body` would also have made
`duplicate_branches` compare switch arms and made each arm a clone anchor. A jump closing an
arm right after a jump, the C idiom `return x; break;`, runs nothing and is not reported: on
duckdb/src and glibc it was 11 of the 24 new findings. No count moved on the sanity corpora;
duckdb/src went from 8 to 9 and glibc from 15 to 24, where most of the rest are macros hiding
a pragma or a `case` label, as they already do in blocks.

## Operator methods are named by their operator

Dendro.jl names a Ruby `def ==(other)` or `def [](i)` after its first parameter, and a Julia
`function +(a, b)` or `Base.:*(a, b) = ...` likewise, since the first identifier the lexical
scan reaches is the parameter. A Ruby setter `def x=(v)` took the stem `x`. The port tags the
operator or setter as the callable's `@def_name`, so the units read `==`, `[]`, `+`, `*` and
`x=`. A `@def_name` names only the callable holding it: top-level code takes one from a
definition inside it, never from a prefix call such as `+(x...)`. Labels moved on 27 of
puma's 2306 finding sites and none on Flux.jl. On Catch2, 8 sites under a misparsed
`struct Benchmark` read `operator=` where they read the nested constructor's `Benchmark`.
No count moved.

## A nested callable's clone is covered only by its enclosing copies

Dendro.jl drops a clone when its nearest enclosing anchor has at least as many copies,
assuming every copy of the enclosing code holds a copy of it. A callable's hash leaves its
nested callables out, so two copies of a function can hold different closures, and a closure
copied elsewhere went unreported whenever the function around it had a twin. The port drops a
cluster only when every member sits directly inside a copy of one larger clone with at least
as many copies. On the twelve corpora `duplicate` rose on axios from 246 to 263 and on zod
from 614 to 622, test callbacks and getters such as zod's five `get defaultValue()` copies.
Nothing else moved.

## The text report counts suppressed findings

Dendro.jl's command line filters suppressed findings out before it prints, so its closing
count of what directives suppressed shows only in the REPL display. `deadhead check` prints the
count after the text report, as [scoring](../explanation/scoring.md#honest-over-silent)
promises.

## A method's receiver is no parameter

Dendro.jl counts Python's `self` and `cls`, Rust's `&self`, TypeScript's `this:` and Java's
explicit `A this` in `parameter_count`, and `unused_parameter` reports a `self` the method
never reads. Go's receiver sits outside the parameter list and counts nothing, so the same
method read one higher in Python than in Go. A receiver is bound by the call and cannot be
dropped, so the port tags it `@receiver`, and neither rule reads it. In Python the receiver is
the first parameter of a function directly in a class body, under any name. A `@staticmethod`
has none, also with a comment after it on its line (`@staticmethod  # pragma: no cover`, read
by the decorator's expression rather than its whole text), and neither has a function outside a
class. With every rule on, pandas
`unused_parameter` fell from 16,275 to 3,572, monty from 681 to 368 and rich from 325 to 183;
every finding removed was a receiver, 12,630 of pandas' named `self`. On the twelve corpora
`parameter_count` fell on zod from 1302 to 1283 and rose on clap from 224 to 317 and on rich
from 100 to 143, where methods reading one lower lowered the percentile cut.

## A local hiding a parameter is shadowing

Dendro.jl's `shadowed_variable` reads scope definitions alone, and a parameter is none, so a
local hiding a parameter went unseen: Go's `x := 2` in an `if` inside `func f(x int)`, the
classic shadowing bug, or Python's `x = 1` in a function nested in `def f(x)`. The port counts
a parameter as an outer binding for a fresh local in a scope nested inside the callable's
body, or inside a nested callable. A local in the body itself rebinds the parameter, and a
nested callable's own parameter of the same name is the closure idiom, so neither reports. On
the twelve corpora `shadowed_variable` rose on caddy from 683 to 737, on clap from 32 to 52,
on zod from 64 to 67 and on rich from 95 to 96. On caddy 49 of the 54 sit in one minified
test-data JavaScript file. Every sample read elsewhere was a real hide. On clap
most are Rust `let arg = arg.map(...)` inside a nested block, which the rule already reports
when the outer `arg` is a local. The rule is off by default.

## Placement never scores a unit in a test file

Dendro.jl scores every unit for `misplaced`, so a test that exercises one module is told to
move into it: pandas' `test_extract_array_rangeindex` into `pandas/core/construction.py`, at
the gate floor. A test couples to the code it exercises and to the helpers it calls, and
neither is where it belongs, since its language's test layout places it. The port reads each
language's [test-path conventions](languages.md#test-files) and scores no unit in a test file
for `misplaced`, `scattered` or `incoherent_package`. A test unit stays in the graph and still
anchors communities, so the score of every other unit is unchanged. Proposing a test only to
another test file was measured and rejected. Of the 20 such moves on sixteen corpora, 9 sent a
test into a test-helper module it calls and 2 into a sibling test file defining the helper it
calls. The other 9 came from a C name collision. None moved a test anywhere a reviewer would.
With every rule on, `misplaced` fell from 534 to 242 over the twelve corpora, actionlint,
pandas, redun and renovate, its `high` findings from 279 to 82, and no `misplaced` finding
outside a test file changed. `scattered` fell from 101 to 79 and `incoherent_package`
from 20 to 17. On rich, `scattered` rose from 5 to 9: with the test files gone, every remaining
file scores 1, and the top of a tied population clears the percentile cut.

## A submodule is not part of the corpus

Dendro.jl's walk descends into every directory whose name does not start with a dot, so a
checked-out git submodule is read as the project's own code. The port never wrote a
submodule's files into the base corpus that `--base` and `--since` read from git, since the
tree records only the commit it points at. The two corpora disagreed, and `--since HEAD`
reported every error inside an unchanged submodule as new. The walk now leaves out any
directory below a scanned root that holds a `.git` entry, a file for a submodule and a
directory for a nested clone, which is the boundary git itself draws. Reading the index for
gitlinks would need a repository in the walk and would miss a nested clone that was never
added; the `.git` entry is in the directory listing the walk reads anyway, so the test costs
nothing. The walk still reads a root named on the command line when it is a repository. None of the
twelve corpora nor the twenty bug-hunt repositories has a submodule checked out, so no count
moved.

## The walk skips generated and oversized files and lists them

Dendro.jl parses every file a grammar claims. A generated file costs the most and says the
least: tree-sitter-julia's generated `parser.c` is 24 MB, and its findings measure the length
and complexity of a lexer nobody edits. The port skips a file that a
`.gitattributes` marks `linguist-generated`, or whose first five lines hold a comment
carrying `@generated`, `<auto-generated>`, or `generated` followed by `do not edit` or
`do not modify`. It also skips any file over `max_file_bytes`, 5 MB by default, since
generated tables often carry no marker. Every output format lists each skipped file with its
reason, and `scan_generated = true` reads the marked ones again.

The markers were chosen by searching the twelve corpora and twenty bug-hunt repositories.
Every real marker in a source file sat on line 1, and rustfmt reads `@generated` within the
first five lines too. The marker has to open a comment line, because Julia's `@generated`
macro and a generator's string literal contain the same words. With the defaults, the walk skips no file in
the twelve corpora, so the snapshot did not move. The bug-hunt repositories lose 43 files,
and a hand check found every one generated. They are 18 tree-sitter-julia files marked in its
`.gitattributes`, 22 with a header marker (13 in actionlint, 6 in monty, 2 in renovate, 1 in
esbuild), and 3 lexbor tables of 6 to 13 MB over the size limit. With the default rules
and `--threads 2`, peak memory fell from 808 MB to 21 MB on tree-sitter-julia. On lexbor it
fell from 754 MB to 283 MB. At first the walk still read lexbor's smaller generated files,
whose "generated by the script" note sits at line 9, below a license. Reading each file's head costs one more
open per file: the walk over renovate's 2,961 files went from 0.17 s to 0.41 s at two
threads. A marker is also read anywhere in the comments that open a file, within the first
4 KiB, and may span one comment block, so lexbor's 129 generated files are now skipped. A
survey of the twelve corpora and twenty other repositories found 228 newly skipped files, all
generated: 129 in lexbor, 73 in duckdb, one each in glibc, codex and opencode. That first
version took any line opening with a comment leader of any language, `#` included, and joined
`generated` to any later `do not edit`, `modify` or `change` in the block. A C file whose
`#include` names a generated header, then `// Do not change the order of these includes`, was
skipped, as was a Python test file noting `# Tests for the generated parser.` above `# Do not
modify test names`. A line now counts as a comment only by the file's language, its line-comment
tokens and block-comment delimiters from the profile, and a wrapped note joins only a warning
that ends there or names the file (`this file`, `it`, `manually`, `by hand`). The same survey
skips the same 228 files at the same lines, and neither false skip. The digest
cache now keeps each file's marker verdict, keyed by the file's path,
size and modification time, and on Unix its inode and change time too. A later walk of an
unchanged file reads none of its bytes, and renovate's warm walk takes 0.12 s. The walk of a
base revision, under `--since`, the Stop hook and `graph --base`, caches no verdict: it reads a
checkout written afresh on every run, whose metadata names a new entry each time, so its
verdicts were never read back and only grew the cache by one entry per base file per run.
PHP opens a line comment with `#` as well as `//`, so its profile declares both and a note
written `# Code generated by x. DO NOT EDIT.` marks a PHP file; a suggested `deadhead-ignore` is
still written with `//`, the first token declared. No other shipped language has two.

## A directive anywhere in a dependency cycle accepts it

Dendro.jl reads a `dependency_cycle` directive at the finding's first location only. When a
cycle is too tangled to name its cuts, that location is the busiest file in the tangle, and an
edit elsewhere in the cycle can promote another file. deadhead's own accepted cycle moved its
anchor twice in one refactor series, from `analyze.rs` to `digest.rs` to `report.rs`, and each
move reported the same cycle again. The port accepts the finding when a directive sits at any of
its locations, since the cycle is one structure and no one of its sites is stable. deadhead's own
directive is now a `deadhead-ignore-file: dependency_cycle` in `report.rs`, which holds the
`Finding` every pass returns. The Stop hook and `explain` say where a directive goes for each
finding with several sites. No count in the snapshot moved, since a directive changes only
whether a finding is marked suppressed.

## A clone needs a directive at every copy

Dendro.jl marks a `duplicate` or `near_duplicate` cluster suppressed when any member carries
a directive. One directive above one copy then accepts the whole cluster, and it also
accepts a third copy added later, which nobody reviewed. In testing, an agent
could not tell from the Stop message whether one directive covered both sites. The port
suppresses a clone cluster only when every member carries the directive, so a directive
accepts the copies present when it was written. A cluster accepted at some copies but not
all stays in the report and the gate. Each accepted site carries `"accepted": true` in the
JSON, and the text report, the GitHub annotations, the Stop hook and `explain` name the
copies still missing a directive. `library_duplicate` and `library_near_duplicate` have one
site in the corpus, so nothing changes for them. deadhead's own source needed a directive at 23 more
sites, each a copy the old rule had accepted silently. No count in the snapshot
moved, since a directive changes only whether a finding is marked suppressed.

## An identical block inside a near-duplicate pair is reported once

Dendro.jl keeps only the maximal clone within the exact pass, and the near pass never sees
it, so two functions that differ by one statement report a `near_duplicate` for the pair
and a `duplicate` for each loop or branch they share unchanged. Both name the same edit.
The port drops an exact cluster whose copies sit one inside each member of a single near
cluster, after both passes have run. The block yields because the pair names the larger
redundancy, the same rule that keeps a duplicated function from reporting each block
inside it. An exact cluster still reports when it says something the pair does not: it
covers only some of the members, it has a copy outside them, or it repeats within one
member, such as a loop copied twice into each of two near functions, which reports with
four copies.

Over the twelve corpora `duplicate` fell by 234, from 3711 to 3477: jackson-core lost 82,
zod 39, caddy and axios 25 each, and clap 20. A hand check of samples from clap and
jackson-core found every dropped cluster inside the pair that names it. Examples are the
`_readBinary` loop shared by jackson-core's two JSON parsers, which already pair at 87,
and the four `from_str` bodies in clap that pair at 90.

The yield runs the other way too. When an edit pulls a pair apart, its similarity falls under
the threshold and the block it hid reports again. At first `--since` and the Stop hook read
that block as new, though the edit reduced duplication, because the base never reported it.
A near pair crosses its threshold far more easily than an exact clone splits, so this fired
more often than the same ordering in Dendro.jl's exact maximality. A scan now keeps the exact
clusters it hides, and the ratchet reads them as part of the base. A block hidden at the base,
by a near pair or by a larger exact clone, is not new when it reports at the head. The
reported findings do not change, and the snapshot did not move.

## A clone yields only to a finding the diff scope keeps

A near pair reports at its members' first lines, so under `--base` an edit inside both
functions that leaves those lines alone scopes the pair out. When the yield above ran
before scoping, the block inside the pair was gone too and the edit reported nothing.
Dendro.jl's exact maximality has the same ordering: a block inside a duplicated function
never reports, even when the edit touched only the block. The port decides every yield
against the scope. A block drops in favour of a near pair, a larger exact clone, or a larger
library match only when that finding survives the scope; otherwise the block reports in its
place. Without a scope nothing changes, and the snapshot did not move.

## A function a library holds exactly is not also a near match

Dendro.jl's library near pass drops a pair only when the two sides hash equal. A function of
yours that matches library function A exactly is still reported as a near match of a similar
library function B. Scanning rich against a copy of itself, every one of its 170
`library_near_duplicate` sites also carried a whole `library_duplicate`. One example is
`time_wrapping_unicode_heavy`, exact against its copy and 96 against
`time_wrapping_unicode_heavy_warm_cache`. The exact finding already names the edit, an import
to make, and the near one adds a second import to weigh for the same code. The port drops
every near finding in a unit that a library holds exactly, the same rule that drops a block
inside a unit the near pass matched whole. Against the copy, rich's near findings fell from
170 to none, and its 1391 exact findings did not change. Against pandas, a real dependency,
both passes found the same 17 near and 3 exact sites as before, since no site carried both.
The snapshot scans no library, so it did not move.

The rule covers a block too, and is decided against the diff scope. A block a library holds
exactly is `library_duplicate`'s even when its function is not held whole. Unscoped, such a
block usually sits under its own function's near match and never reported. Under `--base`,
an edit below the function's first line scopes that match out, and the block reported twice,
exact against one library function and near against another. The drop for a function held
whole now applies only while the scope keeps that function's exact finding, as every other
clone yield does. Against pandas at `library_anchor_grain`, rich's near findings fell from
103 to 101. The two dropped sites are blocks in `render` in `rich/progress.py`, lines 631
and 757, each also an exact match of `_postprocess_for_cut`. The default grain and the copy
of rich did not move.

Every one of these drops hands the code to the exact pass, so each holds only while that pass
runs. At first they were decided from the library's digests alone, and `[rules]
library_duplicate = false` left a function a library holds whole reported by neither pass,
where Dendro.jl would still report its near match against a second library function. With the
exact pass off, the near pass now drops nothing for an exact match, and an identical library
function is a candidate like any other, so the finding lists it at 100 beside the similar ones.

## `??` is a short-circuit operator

Dendro.jl tags only `&&`, `||`, `and` and `or` as short-circuit operators, so `a ?? b ?? 0`
reads as straight-line code with a `cyclomatic` of 1. The nullish `??` of JavaScript,
TypeScript and PHP evaluates its right side only when the left is null, which is the same
extra path `||` adds. The port tags it in all three languages, so it counts toward
`cyclomatic`, `cognitive_complexity`, `boolean_complexity` and `npath` as `||` does.
Optional chaining `?.` stays out, since it is member access and not a boolean.

Over the twelve corpora `cyclomatic` rose in zod (502 to 527) and monolog (106 to 110)
and fell in axios (295 to 276) and caddy's web assets (396 to 393), where the corpus
percentile cut rose with the counts. `cognitive_complexity` rose by 17 in axios and 22 in
zod. A function holding `??` now has control flow, so it clears the lower clone floor: zod
gained 5 `duplicate` clusters, among them the one-line `getSizing` helper copied into 54
locale files. Hand-checked samples, such as zod's `_stringbool` with two `??` defaults,
each count a real path.

## A parameter list holding a parse error is not judged, and is listed

Dendro.jl reads parameter names from whatever tree the parser returns. tree-sitter-c reads
xxHash's `xxh_u64 *XXH_RESTRICT acc` with the macro `XXH_RESTRICT` as the parameter's name
and `acc` in an `ERROR` node, so `unused_parameter` reported `XXH_RESTRICT` 93 times of its
97 findings on xxHash. The port leaves every parameter of a list with an `ERROR` child
unjudged, and lists those lists with the findings (`unjudged_parameters` in the JSON, a
closing note in text, a notice in GitHub annotations) so the drop is counted rather than
silent. On xxHash `unused_parameter` fell from 97 to 2 and 45 lists are listed. The 93
macro names went, and so did two genuinely unused siblings in broken lists, the cost of not
trusting a list the parser could not read. No count in the snapshot moved.

A macro after the name leaves the `ERROR` node inside the parameter, not beside it in the
list: Catch2's `MatcherBase<T> const& lhs CATCH_ATTR_LIFETIMEBOUND` parses with the macro as
the reference's name and `lhs` in an `ERROR` node under the declarator. The port reads an
`ERROR` node anywhere in the list. Catch2's `unused_parameter` fell from 28 to 2, every
dropped finding the macro's name, and its unjudged lists rose from 4 to 54.

## A call that never returns ends its block

Dendro.jl's `unreachable_after_jump` reads the jump statements alone, so `panic("x"); g()`
reports nothing. The port also ends a block at a call the language guarantees never
returns: Rust's `panic!`, `unreachable!`, `todo!` and `unimplemented!` macros and Go's
`panic` builtin, tagged `@terminal` in the queries by the callee's name. Library exits such
as C's `exit`, Python's `sys.exit` and Julia's `error` stay out: each is an ordinary name a
program can rebind, and without types nothing tells the library function from a local one.
No count in the snapshot moved, since none of the twelve corpora writes a statement after
one of these calls.

## A handler returning only `nil` or `nothing` is an empty catch

Dendro.jl's `empty_catch` reads a handler with no statements, or only a no-op such as
Python's `pass`. A Ruby `rescue` whose only statement is `nil`, or a Julia `catch` whose
only statement is `nothing`, returns the value an empty handler returns anyway, so it
swallows the error the same way and read as handled. The port tags each as a no-op inside a
handler only, so a method returning `nil` is untouched. Handler-less idioms, Ruby's
`x rescue nil`, PHP's `@`, Bash's `|| true` and Python's `contextlib.suppress`, stay out:
each is a deliberate, visible opt-out in idiomatic code, and a project that wants them
reported writes a pattern rule. Over the twelve corpora puma's `empty_catch` rose from 66
to 71, five test helpers each rescuing a named error class with `nil`. Flux.jl writes no
`catch; nothing`.

## A `try` nests only its handler

Dendro.jl tags the whole `try` construct (Ruby's `begin`) as nesting, so code wrapped in a
`try` reads one level deeper everywhere: an `if` in the body costs 2 and a top-level `catch`
costs 2. SonarSource's Cognitive Complexity, which the metric follows, adds no nesting for
`try` and charges a `catch` one plus its nesting, with the handler's body nested under it.
The port moves the nesting from the `try` to the handler clause in C++, Java, JavaScript,
TypeScript, PHP, Python, Julia and Ruby, so `nesting_depth` follows the same rule. Python's
`with` still nests.

Over the twelve corpora `cognitive_complexity` fell in axios (324 to 293), zod (611 to 596)
and monolog (89 to 84) and rose in jackson-core (343 to 378), puma (146 to 160) and rich
(93 to 98). `nesting_depth` fell everywhere it moved, jackson-core 420 to 405 and puma 179
to 162 the largest. The rises are the percentile cut falling with the distribution: a
function whose body sits in a `try`, such as jackson-core's `getString` overloads, dropped
from 14, and functions with no handler at 9 now clear the lower cut.

## A definition's length starts at its signature

Dendro.jl measures `function_length` from the definition node's first line, and grammars
disagree on what that node holds. Java annotations, PHP attributes and TypeScript modifiers
sit inside it and count; Python decorators, JavaScript and TypeScript class-member
decorators, Rust attributes and a C++ `template <...>` header sit outside it and do not. The
port counts from the line the parameter list opens on, so decoration counts in no language,
and a C return type written on its own line counts no more than a Python decorator. A list
inside the body belongs to a nested callable and is never read as the signature.
Closures keep their reading, folded into the enclosing function except in JavaScript and
TypeScript; the per-unit section of [Scoring](../explanation/scoring.md) now says so.

Over the twelve corpora `function_length` moved little: jackson-core fell from 337 to 330
(test methods under `@Test` lose a line), Catch2 from 233 to 231 and zod from 510 to 509,
while monolog rose from 84 to 91 as its percentile cut fell from 32 lines to 31.

## Ruby's branch arms are bodies, so its NPath is wired

tree-sitter-ruby holds an `if`, `elsif` or `unless` arm in a `then` or `else` node, a `when`
or `in` arm in a `then`, and a loop's statements in a `do`. Dendro.jl tags none of them as a
body, so Ruby's `npath` reduced to a sequence count, `duplicate_branches` never fired on
`if c; g; else; g; end`, and a branch copied between two functions was never a block clone.
The port tags them as bodies and wires Ruby's NPath construct families: `while`, `until`
and `for` as loops, `case` and `case ... in` as switches with their arms and `else` as cases,
the `?:` conditional as a ternary, and `elsif` as a conditional of its own, as C's `else if`
is. A `begin` holds its protected statements with no body node, so no `@try` is wired, and a
modifier form such as `g if a` adds no path. `duplicate_branches` now compares arms from their
first statement, since Ruby's `else` node holds its keyword; no other language moved.

Over the twelve corpora puma's `npath` rose from 12 to 160 with every rule on. Hand checks
found the large values real: `Cluster#run` branches 24 times across 160 lines. Its
`duplicate` rose from 107 to 117, each a branch body copied with renamed variables, such as
the two `rescue` arms of `Launcher#setup_signals` and the inherited and activated listener
arms of `Binder#parse`.

## C23 and Rust parameter attributes opt out of `unused_parameter`

The C++ `[[maybe_unused]]` opt-out above carries over to C, whose C23 standard took the
attribute and whose grammar parses it inside the parameter declaration as C++'s does. In Rust
the opt-out is a lint attribute on the parameter, `#[allow(unused_variables)]` or
`#[expect(unused)]`, which tree-sitter-rust places beside the parameter in the list rather
than inside it. `rust.scm` tags a parameter's name when it comes first or when the node
right before it is anything but an `allow` or `expect` naming an `unused` lint, so only the
attribute nearest the parameter is read. Dendro.jl reports all three. No count moved on the
sanity corpora, which hold no such attribute on a parameter.

Most C code spells the opt-out the GNU way, `int argc __attribute__ ((unused))`, which the
grammar parses as an `attribute_specifier` before the type or after the declarator. The port
reads it there too, with `[[gnu::unused]]` and the `__unused__` spelling. On glibc's `elf`,
`misc`, `nptl` and `support` directories `unused_parameter` fell from 491 to 457, every
removed finding a parameter carrying the attribute. The same attribute behind a project macro
(`UNUSED`, `UV__UNUSED`) still reports: the macro's expansion is outside the file's syntax, and
matching a macro by its name would be a guess at what it expands to. libuv uses its macros on
functions only, and the twelve corpora carry the attribute on no parameter, so the snapshot
holds.

## `deadhead graph` warns when a diagram is too large to render

A mermaid renderer refuses a diagram past 50,000 characters or 500 links unless its
`maxTextSize` and `maxEdges` are raised, and Dendro.jl's `mermaid` returns such a diagram
without comment. clap's unit-granularity clones view is 161,276 characters with 1162 links,
so GitHub, mermaid.live and `mmdc` show an error where the diagram should be. `deadhead graph`
prints the same diagram and adds a warning on stderr naming both sizes and the way round
them, `--granularity file` for a unit diagram. stdout does not change.

## A Lua script runs under a time limit

Dendro.jl has no Lua scripting, so nothing there bounds a rule. A deadhead script that never
returns hung `deadhead check` and wedged the language and MCP servers. A watchdog thread now
limits each callback, 60 s for a per-file call and 600 s for a corpus pass, or
`DEADHEAD_SCRIPT_TIMEOUT` seconds for both. Past the limit it sets a LuaJIT hook, which stops
interpreted code with an ordinary script error. LuaJIT never runs a hook inside a compiled
trace, so a call still running a grace period later ends the process with exit status 1 and
an error naming the script. Measured with a 1 s limit: an empty `while true do end`, a loop
over the tree API, unbounded recursion, a string-building loop and a looping top-level chunk
all took the exit path, at 2.0 to 2.6 s. A `pcall` loop and a function under `jit.off`
took the hook at 1.3 s. The slowest bundled flag call on the twelve sanity corpora, lexbor,
pandas and glibc took 12 ms, so the default limits leave a wide margin.

## Bash loops and `case` arms are read for NPath

Dendro.jl wires none of Bash's NPath constructs, so its `npath` is a count of command
sequences. tree-sitter-bash holds a `for`, `select`, `while` or `until` loop's commands in a
`do_group`, and a `case` arm's commands in the arm itself. The port tags the `do_group` as a
body, the loops as loops, `case` as a switch and its arms, the `*)` default included, as
cases. A loop or loop body copied between two functions is now a block clone. An `if` arm's
commands sit directly in the `if`, `elif` or `else` node beside the condition, so `if` stays
unwired: no body node separates the arm from the condition, and reading one would need the
query to say where the condition ends, which it cannot.

Over the twelve corpora bash-it's `npath` findings rose from 55 to 57 and its `duplicate` from
53 to 57, each new duplicate a loop copied with its body: the three `for-each-ref | while
read` loops of `git_flow_avh.completion.bash`, the `for seg in ...` loops of the atomic theme
and the two powerline prompt loops. The `npath` findings moved from short sequence counts (3
to 6) to `case`-heavy completion functions, `_defaults` at 105. clap's Bash completion
snapshots added one `duplicate`, 325 to 326.

## `identical_operands` reads `x - x` as deliberate

Dendro.jl exempts `x / x` from `identical_operands`, since numeric code divides a value by
itself to build a NaN or a one, but reports `x - x`. Numeric code subtracts a value from
itself for the same reason: musl's libm writes `(x - x) / (x - x)` to raise invalid and
return NaN, and `y - y` for a zero that is NaN when `y` is infinite or NaN. With every rule
on, 94 of musl's 95 `identical_operands` findings were self-subtraction, all deliberate,
and so were pandas' 33, tests of subtraction itself. No sampled `x - x` was a typo. The
port exempts `-` as it does `/`. An integer `a - a` typo goes unreported, since the rule
cannot read an operand's type. On the twelve corpora only Flux.jl moved, 6 to 4: both
removed findings were tree-sitter-julia reading a matrix literal's `[1 -1 ...]` as a
subtraction.

## The walk skips vendored files and lists them

Dendro.jl reads no `.gitattributes`, and the port's walk first read only `linguist-generated`
from it. jq's `.gitattributes` says `vendor/** linguist-vendored`, yet its copy of decNumber
entered the corpus. With every rule on it held 559 of jq's 1,430 findings and moved every
percentile jq's own code is scored against. Marking a tree vendored makes the statement
`linguist-generated` makes: the code is not the repository's own to review. The walk now
skips a file `linguist-vendored` marks, reading the attribute as it reads
`linguist-generated`, and lists it in `skipped_files` with reason `linguist_vendored`.
`scan_vendored = true` reads such files again, apart from `scan_generated`, since a project
checking its generator's output still has no reason to review a dependency. A file marked
both is listed as generated. With every rule on, jq now skips 30 vendored files and reports
899 findings, down from 1,430. Its own code gained 28 findings, from 871 to 899, as the
percentiles stopped ranking it against decNumber. None of the twelve corpora marks a file
vendored, so the snapshot did not move. Ten of the other cloned repositories do, among them
quarto-cli, typst, Pkg.jl and tree-sitter.

## A call that carries control flow is no trivial wrapper

Dendro.jl reads a body as one delegating call when its only statement is a call, whatever
the call's arguments hold. A Ruby `@listeners.each do |l, io| begin ... rescue ... end end`
or a JavaScript `KEYS.forEach((key) => { if ...; if ... })` is one call by syntax, but the
block is the function's logic, and the method is no layer adding a name and nothing else.
The port reports such a call only when nothing tagged `@nesting`, a branch, loop or handler,
sits inside it. One concept covers every language's blocks and closures, Ruby's untagged
blocks included. A straight-line block still reports, and so does an argument holding a
conditional value such as `a || b` or a ternary, which nest nothing. On the twelve corpora
`trivial_wrapper` fell by 110: axios 881 to 829, puma 373 to 351, caddy 473 to 456, clap 822
to 811 and zod 3,329 to 3,320. A hand check of the removals found a block or closure
branching, looping or rescuing in each, among them puma's `close_listeners` and
`StateFile#load`, axios' `setRedirectDefaults` and caddy's `go func()` goroutines and CEL
matcher factories. Four clap removals were a `match` written as an argument,
`Some(match self { ... })`, a dispatch table rather than a delegation.

A block or closure holding more than one statement is the function's logic too, so the port
also refuses a call when a `@body` inside it holds several statements, a comment counting as
one as it does in the definition's own body. On the twelve corpora `trivial_wrapper` fell by
a further 134: axios 829 to 752, puma 351 to 334, zod 3,320 to 3,303, caddy 456 to 442, clap
811 to 805, Flux.jl 529 to 527 and jackson-core 817 to 816. A hand check of 30 removals found
real logic in each, among them puma's `ThreadPool#stats` and `fire_background`, axios'
`describe` callbacks holding whole test suites, and clap closures such as
`get_matches_from`'s `drop(self); e.exit()`. Seven of caddy's removals sit in one minified
JavaScript fixture.

## The MCP server names a path its scan never read

Dendro.jl has no MCP server, so this departs from the port's own first behaviour. `check`
scans the whole root and keeps the findings under `paths`, so a path the walk left out
answered `No findings`, the answer clean code gets: jq's `vendor/oniguruma` submodule, or a
test directory a project's `ignore` names. An agent reads that as "this code is fine", the
silent failure the honest-over-silent principle exists to prevent. `graph`, meanwhile, walked
each named path as a root and drew the submodule `check` called clean. Both now ask the
root's scan. A path under which it read and listed no file gets a note naming the reason:
another repository, a hidden directory, an `ignore` pattern, or no language claiming what it
holds. A directory the walk enters but whose every source file an `ignore` file pattern drops
names the patterns, not the languages, since a language does claim those files. `check` adds the note to its answer, and `graph` leaves the path out of the diagram
and gives the same note in a second text block, or as its whole answer when it read none of
the paths. The command line is unchanged: `deadhead check` and `deadhead graph` read a path named
to them whatever the walk from the root would do. `graph` draws the files the root's scan
read under each named path, so the root's `ignore` patterns and `.gitattributes` leave out
what they leave out of `check`. The change view walks the base revision from the root too,
with the `.gitattributes` above the named paths written into its checkout, so a file left out
at both revisions is not drawn as deleted.

## A corpus pass withholds a tied or crowded rank

Dendro.jl ranks a corpus pass's reading once the pass has scored its few entries, five
files for `scattered`, whatever those readings are. A pass whose readings all tie then
ranks every one of them at p100 and reports the whole population: on rich, the nine files
`scattered` scores each read 1, no file reaches the band, and all nine were reported. The
port withholds a corpus pass's rank on the rule it already applies to a per-unit metric,
one function for both. Under the pass's own floor the rank is thin. When a reading of 1
already ranks at the cut, or the readings tie so heavily at the top that the cut leaves out
under half of what it is set to, the rank names a crowd. Either way the pass reads its band
alone. The pass floors stay the per-pass counts Dendro.jl uses, rather than the 20 a
per-unit metric needs. Over the twelve snapshot corpora only rich moves: `scattered` 9 to
0 and `split_audience` 1 to 0, every removal a reading under its band. The MCP server's
`explain` names the cause, counting the pass's readings across every language.

## A C or C++ type needs a body to define it

Dendro.jl's C and C++ scopes queries read every named `struct_specifier` and `class_specifier`
as a definition, so a forward declaration (`struct fwd;`) and a struct tree-sitter recovers
from a macro body each define the type again. A reference to the type then splits its weight
across every file that mentions it. On libuv, `include/uv/tree.h` defined `struct type` twice
from inside `RB_ENTRY`, and `struct epoll_event` resolved to its forward declarations as well
as to `src/unix/os390-syscalls.h`. The port's queries define a type only where it has a field
list. Over the twelve snapshot corpora only libuv moves: `hub` 16 to 15, `low_cohesion` 70 to
69, `distant_definition` 93 to 94, and four `misplaced` proposals swap for four others naming
the type's real definition.

## A C `static` stays in its translation unit

Dendro.jl joins every C and C++ file an `#include` links into one undirected component and
shares every file-scope name across it. Two files sharing `uv.h` then see each other's `static`
functions and structs, and a parameter or local with the same name resolves to them. On libuv,
`uv_timer_start`'s parameter `cb` reached `static void cb` in `test/test-loop-time.c`, and 28
`misplaced` findings proposed moving `src/` functions into test files (27 once a type needs a
body). The port reads C and C++ per translation unit. A file sees the definitions of the files
it includes, following the include edges in their direction, and a function without `static`
across the rest of the component. A `static inline` in a header stays visible to every file
including it. A quoted `#include` that names no file beside its own resolves to any corpus file
whose path ends in it, since the build's `-I` paths are outside the scan; without that, libuv's
`src/unix/internal.h` never reached `src/uv-common.h`.

Over the twelve snapshot corpora only libuv moves. `back_edge` 153 to 37: every removed site
was a parameter or local resolving to a test file's static, and the 37 left are `src/` calling
platform hooks in `src/unix` and `src/win`. `misplaced` 76 to 49, all 27 proposals into test
files gone. `hub` 15 to 10, among them `test/test-ipc-send-recv.c`, which read as a hub because
`src/` parameters named its statics. `unreferenced` 59 to 72: thirteen statics whose only
callers sit inside macro bodies, which deadhead does not parse, and which a same-named static in
another file had kept alive. `scattered` 25 to 27, `split_audience` 13 to 14 and
`incoherent_package` 1 to 2 reshuffle with the graph. On jq, `misplaced` 28 to 32, the
proposals now naming `jv.c` and `execute.c` where a `static value` in `jv_parse.c` used to
attract every local named `value`.

## A quoted C include picks one header

A quoted `#include` that finds nothing beside its file resolves by path suffix (see above). A
build picks one header off its `-I` paths, so the port resolves to the one candidate closest
to the includer: the most leading directories shared, then the most trailing. A tie resolves
to nothing, since joining two unrelated translation units, and every same-named function
between them, costs more than one missing edge. Resolving to every candidate let `src/` code
reach a `tests/util.h` static and merged duckdb's tpcds and tpch generators through two
`config.h` files.

On glibc 224 quoted includes match several files: 153 now pick one and 71 tie (`math_config.h`
12, `gmp.h` 11, `pthreadP.h` 6). `back_edge` 58 to 49 and `hub` 32 to 27, `misc/error.c` and
`stdlib/qsort.c` among the hubs that leaned on a wrong header. `misplaced` 259 to 250.
`unreferenced` 4667 to 4675, seven `static inline` helpers in tied headers such as
`semaphoreP.h` and `ifreq.h`, whose includers now reach neither copy. `scattered` 25 to 26 and
`incoherent_package` 4 to 5 reshuffle with the graph. On duckdb 59 of 62 pick one, and no
finding moves: both `config.h` files hold only macros, which define nothing deadhead reads. The twelve
snapshot corpora hold no ambiguous include and do not move.

## An angle-bracket include of a corpus header links

Dendro.jl reads only quoted `#include`s, so a project including its own headers as
`#include <catch2/catch_test_macros.hpp>` links none of its files. The port reads an
angle-bracket include as a compiler searches one: off the `-I` paths alone, never beside the
including file. Those paths are outside the scan, so the port infers them. Each scan root is
one, as a build's `-I.` names its project's top. Every include of two or more components that
resolves to a corpus file `D/path` implies another, `D`: an angle include matching one file by
suffix, or a quoted one, beside its includer or by suffix. A one-component include implies
nothing, since any directory holding a same-named file would satisfy it. An angle include
resolves only to `D/path` for an inferred `D`. The order of the `-I` paths is unknown and the
includer's place says nothing, so one found under two inferred paths resolves to nothing.

On libuv, `include/uv.h` includes `"uv/errno.h"`, which implies `include`, so `<uv.h>` reaches
`include/uv.h`. Nothing implies `include/uv`, so `<errno.h>` stays the system header and does
not reach `include/uv/errno.h`. On Catch2, `<catch2/...>` implies `src`, and about 1300
includes link. `<vector>` and `<stdio.h>` link nothing.

Catch2 declares its functions inside `namespace Catch`, which no cross-file reference reaches,
so its placement rules, file-graph rules and `unreferenced` do not move. On libuv the example
programs under `docs/code` include `<uv.h>` and now reach libuv's functions.
`incoherent_package` 2 to 12: each new finding is one of those example directories, whose
callbacks group with the tests calling the same functions. `misplaced` 10 to 11, as
`uv__inotify_read` in `src/unix/linux.c` proposes `src/queue.h`. `scattered` and
`split_audience` keep their counts but move between functions, `uv_thread_create` among them
now that the examples call it. The `dependency_cycle` tangle grows from 65 to 72 files and from 75 to 79 cuts. Each
example's `main` stays its own program, since a C call keeps the definitions one build of its
file links: `test/freertos/mps2/startup.c` still calls only `test/freertos/main.c`.

glibc includes its own headers in angle brackets throughout, so most of its files join one
translation-unit component. `back_edge` rises from 30 to 806, `hub` from 22 to 202, `scattered`
from 29 to 120, `incoherent_package` from 5 to 48, `misplaced` from 13 to 26,
`divisible_package` from 0 to 9 and `split_audience` from 1 to 3. `unreferenced` falls from
3256 to 2727 and `dependency_cycle` from 11 to 8. Of the
`back_edge` findings, 160 run from `support/test-driver.c` to a test's `do_test`, 128 of them
into a test including the driver. 102 more run from an included file, mostly a header, into a
file including it. A sample of the rest found mostly real calls across directories, such as `elf`
calling `_exit` and `munmap`.

## A typeless C++ function outside a class defines no name

Catch2's `TEST_CASE() {` parses as a function named `TEST_CASE` with no return type, and
`TEST_CASE("name") {` as a call to `TEST_CASE`. Dendro.jl defines the name. Once angle includes
put the test files in one translation-unit component, every `TEST_CASE("name")` would reach
one of the three files holding a `TEST_CASE()`, and Catch2 would report 26 false `back_edge`
findings. C++ lets a function omit its type only as a constructor, destructor or conversion
function, which sit in a class or carry a qualified name. A typeless function named by a bare
identifier outside a class is therefore a macro invocation before a block. The port keeps it as
a unit, so its body is still measured, but it defines no name. Catch2's `distant_definition`
goes from 8 to 7: the `CHECKED_ELSE(flag)` call in `Misc.tests.cpp` had reached a
`CHECKED_ELSE(true) {` block.

## A C header sees its translation units

Reading a C file's reach along its own includes alone left a header blind to what its
includers bring in before it. `main.c` includes `types.h` and then `api.h`, and `api.h` calls a
`static inline` from `types.h` without including it, which C allows and headers do often. The
call bound nothing, and `types.h`'s function was reported `unreferenced` at the `high` band.
A header compiles inside every file including it, so the port reads its reach as the union over
those translation units: everything the header, and every file including it directly or
through another include, includes. An includer's own definitions stay out, as a compiler sees
them only below the include. A `.c` file nothing includes reaches what it did before, so `src/`
still sees no test file's static.

Over the twelve snapshot corpora only libuv moves: `back_edge` 37 to 38, where
`include/uv/win.h` renames `TCP_INITIAL_RTO_PARAMETERS` to dodge the typedef in
`src/win/winapi.h`, a public header naming a type that `src/win` defines. On glibc, whose
`regex.c` and `malloc.c` build by including other `.c` files, `unreferenced` 4675 to 4650: the
`regex_internal.h` bitset helpers and `regex_internal.c` statics called from `regexec.c`, a
sibling in the same unit. `misplaced` 250 to 257 and `scattered` 26 to 32 follow, the graph now
linking `regexec.c`, `regcomp.c` and `malloc.c` to their unit siblings, and `split_audience` 0
to 1 (`malloc.c` used by `malloc-check.c`). jq does not move.

## A C macro body names what it calls

tree-sitter keeps a `#define` body as unparsed text, so Dendro.jl reads no name in it, and a
`static` called only through a macro reports `unreferenced`. A macro's uses cannot be traced
either. The port reads every identifier token in a C or C++ macro body as a reference from
where the macro is defined, outside its string and character literals and comments. A name
after `.` or `->` is a field the macro reads, so it names nothing. A
`static` that a macro body names is therefore live whether or not anything expands the macro.

Over the twelve snapshot corpora only libuv moves. `unreferenced` 72 to 52: the thirteen
statics reached through `POST` and `BENCHMARK_IMPL`, and seven more such as
`uv__queue_insert_head` and `isreallyatty`, each called from a macro. `unused_parameter` 1236 to
1234, a `VK_CASE` macro inside `get_vt100_fn_key` reading its `shift` and `ctrl`. `back_edge`
38 to 41: the field macros of `include/uv/unix.h`, `win.h` and `freertos.h` name
`struct uv__queue` from `include/uv.h`.

## A C function head that error recovery built defines nothing

glibc ends symbol macros without a semicolon: `weak_alias (a, b)` and `libc_hidden_def (a)`
after a definition, `attribute_hidden` between a return type and a name. tree-sitter-c recovers
each as the head of a function, so `weak_alias`, `attribute_hidden`, `__typeof` and
`attribute_compat_text_section` became function names that every macro body naming them
reached. Each such head holds a parse error between the name and the parameters, or between
the parameters and the body, or the next function's head trailing the parameter list, where a
definition allows only attributes. The port's C scopes query defines a function name only
without any of these, and never a C keyword: `else if (f (x)) {` under an `#ifdef` parses as a
function named `if`. An error inside the parameters, from `double _Complex x` or a macro such
as `__getopt_argv_const`, leaves the name defined, as does one before the name, an `#endif`
between an attribute and its function. The block stays a unit and is still measured. A
signature an `#ifdef` and `#else` choose between leaves its `#endif` as an error before the
body, so `__vfscanf_internal` still defines nothing.

## A C name defined in several files reaches one build's definition

A linked C program holds one definition per external name, so a name with non-static definitions
in several files of a component names several programs, as each example's `main`, or several
builds, as each platform's port of one function. Joining them all let libuv's
`test/freertos/mps2/startup.c` call every `main` in the corpus. The port keeps, per namespace,
the definitions a build of the referencing file could link:

- a definition in a file the referencing file compiles with, the files it includes and those
  including it, wins, as glibc's `support/test-driver.c`, included into each test, calls each
  includer's `do_test` and no other test's;
- when those leave some translation unit holding the file without a definition, as a header's
  includers mostly do, the candidates closest to the file by directory join them: the most
  leading directories shared, then the most trailing.

Ties stay, unlike a quoted include's: a portable file links whichever platform's port a build
picks. libuv's `src/uv-common.c` reaches `uv__loop_close` in `src/unix/loop.c`, `src/win/core.c`
and `src/rtos/freertos.c`, while `src/unix/core.c` reaches only the `uv__io_poll` beside it in
`src/unix`, of every platform there, and no `src/win` definition. `startup.c` reaches
`test/freertos/main.c`. C++ keeps every same-named function, since overloads and namespaces
let them coexist in one program.

Over the seventeen snapshot corpora only libuv moves, as `src/unix` and `src/win` stop reaching
each other: `hub` 10 to 7 (`src/unix/fs.c`, `src/unix/stream.c` and `src/win/handle.c` lose
the other platform's callers) and `split_audience` 14 to 15 (`src/unix/stream.c`, its
`uv__stream_init` now used by `src/unix` alone). `misplaced` 12 to 10: four proposals toward
`src/queue.h` go (`uv__inotify_read` in `src/unix/linux.c`, `src/unix/stream.c` lines 439 and
715, `uv_walk` in `src/uv-common.c`), and two arrive, `src/unix/stream.c:145` toward
`src/unix/thread.c` and `src/win/core.c:121` toward `src/win/thread.c`, now that `uv_sem_wait`
and `uv_mutex_lock` resolve to the caller's platform alone. On glibc `back_edge` 59 to 30,
`hub` 30 to 22, and `dependency_cycle` 8 to 11 as two tangles of 123 and 60 cuts fall into
smaller ones. The removed sites sampled are macro bodies naming `__typeof` or `if`, `#define
free _hurd_free`, and calls such as `__fmodf` whose sysdeps variants now resolve to the closest
port.

## A Ruby class reaches its ancestors' methods across files

Dendro.jl makes only a Ruby file's top-level names visible across a `require_relative`, so a
method inside a class never reaches another file, and a subclass calling its base's private
helper bare leaves the helper `unreferenced`. The port lets a file see the methods of every
class and module its own classes extend, `include`, `prepend` or `extend`, then theirs in turn,
each matched by name across the files the `require_relative` component joins. Visibility is
per file, so a class in the same file as a subclass sees the base's methods too.

Over the twelve snapshot corpora only puma moves. `unreferenced` 36 to 3: 30 private helpers of
`TestIntegration` called from its subclasses, the `TmpPath` mixin's `tmp_path`, and two
`Runner` methods its `Cluster` and `Single` subclasses call. `back_edge` 0 to 1, from
`TestIntegration` in `test/helpers/` to its base `PumaTest` in `test/`. `misplaced` 0 to 1 for a
`Client` method reading the `ClientEnv` mixin, and `scattered` 2 to 4 and `divisible_package`
0 to 1 reshuffle with the graph.

## A qualified reference reaches a module in its own file

Dendro.jl resolves a qualified `M.f` only against other files, so a file that defines
`module M` and calls `M.f` outside it leaves `f` `unreferenced`: the scope walk climbs from the
reference and never enters `M`. The port binds such a reference in the file to the
definition `M` holds directly, beside the cross-file candidates it already had. It resolves the
qualifier outward from the modules around the reference, so `B.M.f` reaches `B`'s `M` when
another module of the file holds an `M` too, and `M.f` inside `A.B` reaches a sibling `A.M`.
Failing that, it drops the qualifier's leading modules, which can be `Main` or declared in
another file, so `Main.M.f` still reaches `M`. A module another package declares under the
same name is read as the file's own, so `Other.M.f` keeps `M`'s `f` live too.

Over the twelve snapshot corpora only Flux.jl moves: `unreferenced` 44 to 43, for
`MacroTest.TwoThirds`.

## A Julia short-form function has its own scope

Dendro.jl gives a long-form `function f ... end` a scope but not a short-form `f(x) = ...`,
so hoisting the short form's name lifts it past the scope around it: out of `module M` into
the module enclosing `M`, or out of a function into the file. A bare `f()` outside `M` then
reaches `M`'s `f`, and a helper nested in a function reads as top-level. The port scopes the
short form as it does the long one.

Over the twelve snapshot corpora only Flux.jl moves. `unreferenced` 42 to 39 for three helpers
nested in functions. `back_edge` 2 to 1 and `scattered` 2 to 3 follow, partly because a
reference to an overloaded name now resolves to another of its methods.

## A definition sharing its name with a variable stays in its scope

Dendro.jl files only the first definition of a name bound throughout a scope, so a function
sharing its name with an earlier variable never enters the scope. The port keeps every one,
and a lookup still takes the first. Julia rejects a variable and a function sharing a name
in one scope, so the pair appears only where a macro such as `@testset` scopes each block
apart. There `unreferenced` lets a reference to the variable reach the same-named function;
other languages keep the variable alone.

Over the twelve snapshot corpora only Flux.jl moves: `unreferenced` 43 to 42, for a function
`m` beside a variable `m` in an earlier `@testset`.

## A PHP property read names a member

Dendro.jl reads every PHP name in one namespace, so a `$this->parser($e)` call beside a
property `$parser` declared first binds to the property, and the method reports
`unreferenced`. The port binds properties as members and reads `$this->name`,
`$object?->name` and `Class::$name` as member references. A call then reaches the method and
a property read the property. A bare `$name` reads a variable namespace of its own, which no
function, method or constant shares, in its file or another.

Over the twelve snapshot corpora only monolog moves. `unreferenced` goes 4 to 2, for a
`stacktracesParser` method beside its same-named property and the helper it calls.
`distant_definition` goes 17 to 23: a parameter such as `$useAttachment` no longer counts as
a use of the method `useAttachment`, and the percentile cutoff falls with those false uses.

## A Rust module file groups with its submodules' directory

Dendro.jl contracts the file graph by each file's own directory, so a Rust `src/shapes.rs`
sits in `src/` while its submodules sit in `src/shapes/`. A `pub use circle::area` in
`shapes.rs`, the usual way a module re-exports its children, then reads as `src/` depending
on `src/shapes/`, against a grain set by the submodules' own `use crate::...` references, and
`back_edge` reports the module's own facade. The port groups a Rust `X.rs` with `X/` when the
corpus holds files there, the layout `rust_resolve` already reads `X.rs` and `X/mod.rs` as one
module by. On deadhead's own source the four `back_edge` findings, all such re-exports, clear.
The twelve snapshot corpora do not move.

## Go and Java runtime entry points are roots

Dendro.jl roots no Go definition beyond the capitalised public surface, and in Java only an
annotated method or class. The Go runtime calls every package's `init` and package `main`'s
`main`, and Java serialization calls the private `writeReplace`, `readResolve`,
`readObject`, `writeObject` and `readObjectNoData` by name and signature, so the port roots
each. A test runner reaches a JUnit class through its test methods, so the port also roots a
class holding a `@Test`, `@ParameterizedTest`, `@RepeatedTest`, `@TestFactory` or
`@TestTemplate` method. Other method annotations, such as `@Nullable`, root only their
method. Over the snapshot corpora `unreferenced` drops on
caddy from 198 to 1 (95 `init` functions, the parsers and commands they register, and
`main`) and on jackson-core from 248 to 5 (239 test classes and 6 serialization hooks). No
other count moves.

JUnit calls a `@MethodSource("cases")` factory by the name its string spells, so the port
reads a bare name there as a call of that method. A `Class#method` name reaches another file
and stays unread. jackson-core's `unreferenced` drops from 7 to 5.

## `low_cohesion` never scores a test file

Dendro.jl scores every file for `low_cohesion`, and a test file, a set of independent tests by
design, reads as several concerns. On the twelve corpora 482 of the 822 findings sat in test
files. A sample of 50 found none a reviewer would act on: 24 drawn at random, mostly files of
test cases, and 26 test helpers, runners, mocks and fixture banks, of which 3 were borderline
grab-bags (jackson-core's `JacksonTestUtilBase`, puma's `test/helper.rb`, axios'
`tests/setup/server.js`). The port skips a test file as the placement rules do, and it leaves
the percentile baseline as `scattered` does, so a source file is ranked against source files.
`low_cohesion` fell from 822 to 340, losing only test-file findings. No remaining finding
changed value or band, and their percentiles moved by at most 0.32.

## A Rust block's label or attribute is not a statement

tree-sitter-rust puts a block's label (`'a: { ... }`) and its attributes (`#[allow(...)]`,
`#![...]`) among the block's statements. Dendro.jl counts them as statements, so a one-call
body with an attribute on its call, or a closure holding a labelled block, read as more than
one statement and `trivial_wrapper` let it pass. The port's Rust query tags them
`@trivial_body`, as the C query tags a preprocessor line, so `trivial_wrapper`, `empty_body`,
`empty_catch` and `unreachable_after_jump` read past them. The snapshot corpora do not move.

## A reference belongs to the declaration holding it

Dendro.jl's reachability graph attributes a reference to the top-level function whose body
holds it, and reads any other reference as top-level code, which roots its target. A field
initialiser or method in a TypeScript class body and a type named in an interface or alias
all rooted what they named, so a helper only a dead class used stayed alive and a type
declaration had no edges. The port gives each top-level type or class an extent, the
declaration its name sits in widened to its unit, and attributes a reference to the
innermost extent or unit holding it. A const's initialiser still reads as top-level code,
since it runs when the module loads. `unreferenced` gains clap 10 to 15 (test types reached
only from dead types, and an unused alias) and jackson-core 5 to 7 (two unused nested test
classes).

## A JavaScript or TypeScript module-level `const` is a definition

Dendro.jl reads every `const` as a local, so a module-level one is no corpus symbol: nothing
resolves to it, an unused one is never reported, and a function bound to one
(`const f = () => ...`) is a coupling unit nothing calls. The port reads a `const` at module
scope, exported or not, as a definition, and binds it to the callable it names, so a call to
`f` reaches `f`'s unit. A `let`, and a `const` inside a function or block, stay locals.
`unreferenced` gains axios 2 to 46 and zod 0 to 6, nearly all consts in type-checking test
fixtures that nothing reads. zod's placement rules see its arrow-function exports:
`split_audience` 3 to 6, `hub` 0 to 2, `misplaced` 0 to 1 and `scattered` 2 to 1, and axios'
`split_audience` 0 to 1.

## A JavaScript or TypeScript object key or JSX attribute name reads nothing

Dendro.jl reads every property name as a member reference that falls back to the values, so
the key in `{ name: value }` resolved to a function or member called `name` in scope. It kept
that function alive, drew a coupling edge to it, and linked the functions holding such keys
for `low_cohesion`. A JSX attribute's name, `<Panel name={value} />`, did the same. The port
reads a key or attribute name as the property it sets, a use of nothing; a shorthand
`{ name }` still reads the variable. `low_cohesion` moves on axios 6 to 7, and
`distant_definition` on zod 55 to 53.

## A diagram labels a file by its path and a community by its number

Dendro.jl's diagrams label a file by its basename and title a coupling subgraph with the
basename of the file most of its units sit in. Two files sharing a basename read as one, and
a file sits in its own plurality community, so a subgraph's title could name a file it does
not hold and two subgraphs could share a title. The port labels a file by its path below the
scan root that holds it, or in the change view by its path in the repository, and titles a
subgraph `community 3 (mostly src/agents.ts)`.
