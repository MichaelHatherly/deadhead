# Languages and limitations

The languages deadhead parses, what its queries read in each, and where a language reaches less
than the others. [How to add a language](../how-to/languages.md) covers registering one.

## Languages

deadhead compiles seventeen tree-sitter grammars into the binary, plus TypeScript's TSX dialect.
JavaScript's JSX dialect reads `.jsx` files with the JavaScript grammar. A file's extension
picks its language and dialect, case ignored. A file with any other extension is not
scanned.

| Language | Extensions | Scopes query | Imports query | Linkage |
| --- | --- | --- | --- | --- |
| `bash` | `.sh`, `.bash`, `.zsh` | yes | no | none |
| `c` | `.c`, `.h` | yes | yes | splice |
| `cpp` | `.cpp`, `.cc`, `.cxx`, `.hpp`, `.hh`, `.hxx` | yes | yes | splice |
| `csharp` | `.cs` | yes | yes | namespace |
| `elixir` | `.ex`, `.exs` | yes | yes | module |
| `go` | `.go` | yes | yes | directory |
| `java` | `.java` | yes | yes | package |
| `javascript` | `.js`, `.mjs`, `.cjs` | yes | yes | import |
| `javascript` (`jsx` dialect) | `.jsx` | yes | yes | import |
| `julia` | `.jl` | yes | yes | splice |
| `lua` | `.lua` | yes | yes | import |
| `php` | `.php` | yes | yes | import |
| `python` | `.py` | yes | yes | import |
| `ruby` | `.rb` | yes | yes | splice |
| `rust` | `.rs` | yes | yes | import |
| `swift` | `.swift` | yes | yes | namespace |
| `typescript` | `.ts` | yes | yes | import |
| `typescript` (`tsx` dialect) | `.tsx` | yes | yes | import |
| `zig` | `.zig` | yes | yes | import |

Each language has three queries under `crates/deadhead-grammars/queries`:

- `<language>.scm` tags the constructs the metrics read, listed in the next section;
- `<language>.scopes.scm` tags each binding's definition and its uses, which cohesion and
  the binding flags such as `unused_parameter` read;
- `<language>.imports.scm` tags includes, imports and exports, which cross-file resolution
  reads, and the definitions a runtime or framework calls without a syntactic reference.

Go's imports query tags only those entry points, `init` and package `main`'s `main`: every
file in a package directory sees the others' names, so its linkage needs no imports. Bash has
neither an imports query nor a linkage, so nothing resolves across a Bash file's boundary.

The linkage model says how one file sees another's names:

| Linkage | Rule |
| --- | --- |
| splice | an included or required file's top-level names join the includer's namespace |
| import | a file sees the names its import statements bring in |
| directory | every file in a directory shares one namespace |
| package | as import, plus the types of every file in the same directory |
| namespace | a file sees the types of its own namespace, the namespaces enclosing it and those it imports, wherever their files sit; in Swift, every top-level declaration of its module |
| module | a file sees a module's public functions by the name its source declares, wherever its file sits: in full, through an alias, or bare through an import |

C and C++ read a splice per translation unit. A file sees every definition in the files it
includes, transitively, and only the functions not marked `static` from the other files
sharing an include with it. A header compiles inside every file including it, so it also sees
what those files include, though not what they define themselves. A quoted `#include` resolves beside its file first, else to the
corpus file whose path ends in it, since deadhead never sees the `-I` paths a build passes. An
angle-bracket `#include <a/b.h>` searches those paths alone, never beside its file. deadhead
infers them. Each scan root is one, as a build's `-I.` names its project's top: a directory
named, or a named file's parent. So is `D` for every include of two or more components that
resolves to a corpus file `D/a/b.h`: an angle include matching one file by suffix, or a quoted
one, beside its includer or by suffix. An angle include then resolves only to `D/a/b.h` for an
inferred `D`, so libuv's `<errno.h>` names the system header, not `include/uv/errno.h`, and
`<vector>` links nothing. The order of the include paths is unknown, so an angle include found
under two of them resolves to nothing. Where several files end in a quoted include, the one
sharing the most leading directories with the includer wins, then the one sharing the most
trailing directories, and a tie resolves to nothing.

C++ lets a function omit its return type only as a constructor, destructor or conversion
function, so a typeless function named by a bare identifier outside a class, such as Catch2's
`TEST_CASE() {`, is a macro invocation before a block. It still counts as a unit, but
defines no name for a call to reach.

A C build links one definition per name, so a C function defined in several files reaches
only those a build of the calling file could link. C++ keeps them all, as overloads and
namespaces let same-named functions coexist. A definition in a file it compiles with wins.
When some translation unit holding the file has none, the definitions closest to it by
directory, ranked as includes are, join them, ties kept, since each platform's port of a
function is one a build may pick.

A C++ namespace narrows what a name reaches within that reach, never past it. A function or
type in `namespace A { ... }` is `A`'s member, in `namespace A::B` or a nested namespace
`A::B`'s, and in an inline or anonymous namespace the enclosing namespace's, so `A::v1::f`
names `A`'s `f` when some file declares `v1` inline. An out-of-line definition, `int A::f()`,
is `A`'s member when the corpus declares a namespace `A` and the file defines no class `A`,
else a class member. `A::f` reaches `A`'s `f` read
from each namespace around the reference outward, the first that holds one winning, and
`::f` reaches the global `f` alone. A bare `f` looks in its own namespace, then each
enclosing one, then the global namespace, stopping at the first holding an `f`. Definitions
the caller's translation unit defines or declares are read first, and the rest only when none
of those fits. A qualified name that fits neither reaches what a header parsed as C defines,
where the caller compiles with the header, since a C parse records no namespace. A name in
`std` reaches only a definition in a namespace `std`.

A `using namespace A;` or `using A::f;` in a block holds to the end of the block. Elsewhere
it holds for the rest of its file within the namespace it is written in, that namespace's
later parts included, and in each file including its file. A namespace alias holds the same
way, and a `using` through an alias opens what the alias names. A `using D::f;` written in `A`
makes `A::f` name `D`'s `f`. A qualified `A::f` that `A` itself lacks looks through the
namespaces `A`'s directives open, and a directive opens those the directives of the namespace
it names open.

A bare call with arguments that ordinary lookup misses stands in for argument-dependent
lookup, which searches the namespaces of the arguments' types. It reaches each namespace's
function of that name that the caller's translation unit defines or declares. Inside a member
function it reaches none, since a member of the class would hide them. A function in an
anonymous namespace has internal linkage, as a `static` one does. Class members are no
cross-file symbols, so a member access such as `obj.size()`, and `T::f` for a class `T`,
reach no function at namespace or file scope.

Julia reads a splice per root, a file nothing includes. A file sees the files including it,
directly or through another include, and everything those files and it include. Two scripts
that include one setup file see the setup file, not each other.

A Julia `include` resolves beside its file, whether it names the path as a string or as a
`joinpath` of string literals, with or without a leading `@__DIR__`. A `joinpath` with any
other argument resolves to nothing.

A Lua module is the table its file returns, and `local m = require("a.b")` binds that table
to `m`. The requiring file sees the module's members, the functions stored in a table by
`function M.f`, `M.f = function` or a table constructor, under the alias: `m.f`, never a bare
`f`. A module's `local function` and its globals stay out of reach. A `local` statement at
the top of a file is private to the file, so `unreferenced` reports an unused name it binds,
unless the name starts with `_` or carries `<close>`, whose `__close` runs unread. The module string
resolves to the corpus file whose path ends in `a/b.lua`, else `a/b/init.lua`, since Lua's
search path is set at run time. A `require` whose result is not bound to a local brings no
name in.

A Zig file is a struct, and `const m = @import("a/b.zig")` binds it to `m`. The importing file
sees the file's `pub` declarations under the alias, `m.f`, never a bare `f`.
`const f = @import("b.zig").f` brings the one declaration in under its own name. A declaration
without `pub` is private to its file, so `unreferenced` reports an unused one, unless it is
an `export` the linker hands out. Zig evaluates a declaration only when something uses it, so
the names its initializer reads are used only through it: an unused
`const Allocator = std.mem.Allocator` is dead. The path resolves beside the importing file. A package name such as `std`, or a module a build script maps, lies outside the corpus.

A C# namespace names no file or directory. A file sees the types its namespace declares, in
any file, and those of each enclosing namespace and of the global namespace. A
`using A.B;` adds `A.B`, and a `global using` in any file adds it to every file. An alias,
`using IO = System.IO;`, and the static members a `using static` brings in resolve nothing.
A project file can open a namespace in every file, `<Using Include="A.B" />`, which deadhead
never reads, so a type name the file uses that none of these reach resolves to the types of
that name anywhere in the corpus. The parts of a partial class see one another's members,
private ones included, where they share a namespace. A type is private to its project unless marked `public` or `protected`,
and a method unless its access modifier is anything but `private`. An unmarked method in a class is private,
one in an interface public. `unreferenced` reports an unused private one, unless the runtime
calls it as `Main` or an attribute other than one that only annotates, such as `[Obsolete]`,
registers it with a framework. A class named `NameAttribute` is a root, since `[Name]` uses it
without spelling its name, and so is a class declaring an extension method, which a call
reaches through a value, `x.F()`.

A Swift module is a namespace no source declares. A SwiftPM target's module is its directory
under `Sources/` or `Tests/` at the package root, the nearest directory above the file
holding a `Package.swift`, so `Sources/App/Views/V.swift` belongs to `App`. Outside any
package, deadhead takes the root from the first `Sources/` or `Tests/` in the scanned path. A file outside that layout, as in an Xcode
project, belongs to one module with every other such file. A file sees every top-level
declaration of its module, a function or a constant as well as a type. `import Lib` adds
the `public` declarations of the module `Lib`, and `@testable import Lib` its internal ones
too. An extension declares no type, so it and the type's other parts in its module see one
another's members.

A Swift type, function or constant without a modifier is `internal`, private to its module,
so `unreferenced` reports an unused one unless it is `public` or `open`. A member is reached
through a receiver or satisfies a protocol, so only `private` and `fileprivate` make it
private. Those keep a declaration in its file. A `private` or `fileprivate` extension
declares no conformance, so it keeps its members in its file too. A conformance of a
`private` or `fileprivate` type may lean on such an extension's members, so its extensions
keep them public. Code anywhere in that
file may still reach one, so a name no scope in the file binds reaches each definition of
that name there.

`@main` hands a Swift type to the runtime, and `let package = Package(...)` hands a manifest
to SwiftPM. XCTest finds a class whose base name ends in `TestCase`, and Codable synthesis
reads a `CodingKeys` type. An attribute other than one that only annotates, such as `@objc`
or `@Test`, hands its declaration to a framework. A storyboard, an `Info.plist` or a
conformance such as `PreviewProvider` registers a type no source names, so `unreferenced`
reports it.

An Elixir module is named by its `defmodule`, wherever its file sits, and a module nested
in another is named by both, `A.C` for `C` inside `A`. Any file reaches a module's public
functions by its full name, `A.B.f()`. `alias A.B` binds `B`, so the file reaches them as
`B.f()`, and `alias A.B, as: Q` or `require A.B, as: Q` binds `Q` instead. `alias A.{B, C}`
binds each of `B` and `C`. An alias reaches the modules nested under the one it names,
`B.Inner.f()`, and a later alias or import may start from it, `alias B.Inner`, or from
`__MODULE__`, the module holding it. A module nested in `M` as `defmodule A.C` binds `A` to
`M.A` from where it starts. `import A.B` brings them in bare, `f()`, and `import A.{B, C}`
or `import __MODULE__.B` works the same way. An import brings in those its `only:` list
names if it has one, none for `only: []`, less each name and arity its `except:` list
names. A function defined by `defp`, `defmacrop` or `defguardp` is private to its module, so
`unreferenced` reports an unused one. Each clause of a function is a unit, and a call
reaches every clause of its name.

A JavaScript or TypeScript import of a relative specifier, `./panel`, resolves beside the
importing file. A bare specifier, `@/components/panel`, resolves through the nearest
`tsconfig.json` or `jsconfig.json` above the file: its `compilerOptions.paths` patterns
first, the longest matching prefix winning, then its `baseUrl`. A relative `extends` chain
is followed, and each setting resolves against the config that sets it. A bare specifier no
config maps names a package, which the corpus does not hold. The search climbs only the
directories the scanned path spells, so a relative scan stops at its own top. `--base` and
`--since` read a base corpus carrying the configs above the scanned paths, but not one an
`extends` reaches elsewhere in the repository.

A `.tsx` file reports as `typescript`. It parses with the TSX grammar and reads TypeScript's
queries with the JSX captures added. Every corpus-wide reading, the baseline and the clone
pools included, takes `.tsx` and `.ts` files together. A `.jsx` file reports as `javascript` in
the `jsx` dialect, read with JavaScript's own grammar and queries, since that grammar parses JSX
in any file. A dialect matters on its own only where a [`[bands.<dialect>]`
table](configuration.md#language-and-dialect-bands) retunes its units. In both, a capitalised element name such as `<Panel />` counts as a call. [Differences from
Dendro.jl](divergences.md#the-port-parses-tsx-and-a-rendered-component-is-a-callee) explains
both choices.

JSON, HTML and other formats without functions or control flow are out of scope, since none
of the metrics apply to them.

## What each query captures

A capture in `<language>.scm` names a concept, and the metrics read concepts, never node
types. The metrics that read a capture report nothing in a language whose query lacks it.

| Capture | Marks | Languages |
| --- | --- | --- |
| `@function` | a callable definition, measured as a unit | all |
| `@short_function` | a callable whose body is one expression, such as an arrow function | only csharp, elixir, javascript, julia, typescript |
| `@decision` | a branch point; each adds a path to `cyclomatic` | all |
| `@continuation` | an `elif`-style link continuing a conditional chain, or an `if` written as another's `else` | all but elixir |
| `@arm` | one arm of a multi-way branch | all but julia, lua |
| `@multiway` | a multi-way branch, which `cognitive_complexity` charges once | all but julia, lua |
| `@nesting` | a construct that deepens nesting | all |
| `@short_circuit` | a short-circuit operator, `&&`, `\|\|`, `and`, `or`, `??` | all |
| `@parameter` | a parameter list | all but bash, swift |
| `@bare_parameter` | a parameter its callable holds directly, with no list around it | only swift |
| `@keyword_boundary` | the parameter-list child after which parameters are named at the call | only julia, python, ruby |
| `@parameter_marker` | a parameter-list child that names no parameter, Python's `/` or C's `(void)` | only c, cpp, python |
| `@receiver` | a method's receiver written in its parameter list, Python's `self`, Rust's `&self`, Zig's `self` or a C# extension method's `this` parameter | only csharp, java, python, rust, typescript, zig |
| `@body` | a callable's body block | all |
| `@branch` | the statement an `if` arm or a loop runs where the grammar allows a bare statement as well as a block, which `npath` reads as a path | only c, cpp, csharp, java, javascript, php, typescript, zig |
| `@statements` | a node that runs its children in order and is no body, a `switch` arm | all but bash, julia, lua, python, ruby, rust, zig |
| `@catch` | an exception handler | all but bash, c, go, lua, rust |
| `@catch_name` | the variable an exception handler binds the caught exception to | all but bash, c, go, lua, ruby, rust |
| `@comment` | a comment, where directives and fixture markers are read | all |
| `@literal_text` | a string's text and escapes, which clone detection reads as part of the one literal | all |
| `@assignment` | a write to a variable or place, including compound and increment forms; in Julia also a keyword argument or named-tuple field | all but elixir |
| `@name` | an identifier | all |
| `@trivial_body` | a statement that runs nothing, such as `pass`, Bash's `:`, a preprocessor directive, a Rust block's label or attribute, or a handler's lone `nil` (Elixir, Ruby) or `nothing` (Julia) | all but csharp, go, java, javascript, php, swift, typescript |
| `@return` | a return statement | all but bash, elixir |
| `@finally` | a `finally` clause | all but bash, c, cpp, go, lua, rust, swift, zig |
| `@call` | a call | all |
| `@binary_expr` | a binary expression, whose operands `identical_operands` compares | all |
| `@conditional` | an `if`, for `npath` and `duplicate_branches`; also an Elixir `unless`, `case` or `cond`, Python `match`, Ruby `unless`, `elsif` or `case`, or Swift `guard` | all |
| `@terminal` | a statement that leaves its block: return, break, continue, throw, Bash's `exit`, a call that never returns (Rust's panicking macros, Go's `panic`) | all |
| `@jump_target` | a label a `goto` or `switch` lands on, a Swift `#if` directive, or an Elixir `else`, `rescue`, `catch` or `after` block, which makes the code after it reachable | only c, cpp, csharp, elixir, lua, php, swift |
| `@label` | a label's name where a label can also name a loop; its statement is a jump target only when a `@goto` in the same callable names it | only go |
| `@goto` | the label name a `goto` jumps to | only go |
| `@conditional_block` | code compiled only under a condition, such as `#if`, which rules read through | only c, cpp, csharp |
| `@conditional_attribute` | an attribute that may compile the statement after it out, Rust's `#[cfg(...)]` | only rust |
| `@operator` | an operator the grammar writes as a named node | only julia |
| `@loop` | a loop, for `npath` | all |
| `@switch` | a switch or match, for `npath` | all but julia, lua |
| `@ternary` | a conditional expression, for `npath` | all but bash, elixir, go, lua, rust |
| `@payload` | a name a conditional expression binds for an arm, Zig's `\|v\|`, which `npath` reads as neither arm nor condition | only zig |
| `@try` | a try statement, for `npath` | all but bash, c, go, lua, ruby, rust, zig |
| `@case` | a switch case, for `npath` | all but julia, lua |
| `@default_arm` | the arm a conditional takes when no other arm's condition holds, an `else` or a `case` arm matching anything; without one, `duplicate_branches` never compares a flat chain or `case` | only bash, elixir, julia, lua, php, python, ruby |
| `@def_name` | a callable's own name where the first identifier is not it | all but bash, python, rust |
| `@name_attribute` | an attribute after a `@def_name` that leaves the name ending its declaration, Lua's `<const>` | only lua |
| `@init` | work done in a signature, such as initialisation or a bound the compiler checks, so a body holding nothing is not empty | only cpp, csharp, php, rust, swift, typescript |
| `@requires_body` | a callable whose syntax delimits its body, so an absent body is empty | only julia, lua, ruby |
| `@stub_body` | a body that only spells a declaration, Python's lone `...`, so the callable reads as bodyless | only python |
| `@outer_name` | a name a statement declares bound outside its function, Python's `global` and `nonlocal`, so an assignment to it rebinds | only python |
| `@forwards_parameters` | a call passing on every argument of its callable without naming them, Ruby's bare `super`, so every parameter is used | only ruby |
| `@parameter_name` | a parameter's name in a signature | all but bash |
| `@broad_catch` | a handler broad enough to swallow interrupts and exits | only cpp, csharp, elixir, java, php, python, ruby |
| `@callee` | a call's target name, which `fan_out` and the vocabulary passes read | all |
| `@toplevel` | a container whose direct children are top-level code, such as a module body | only julia |
| `@declaration` | a top-level form that declares and does not execute | only julia |
| `@binder` | a declaration binding a name to a value, such as `const schema = {...}` | only javascript, typescript |
| `@recovered` | a definition the parse nested in a block, where the language defines none: a function with a type and a function declarator, alone or in a preprocessor conditional nested up to three deep, or a template, namespace or linkage specification; the callable holding it ends just before it, and it reads at the top level | only c, cpp |

A capture missing from a language either has no construct there to tag, such as `finally` in
C or Rust, or reads the language another way. The limitations below list the second kind.

A capture whose name starts with `_` names no concept. It exists for a text predicate to read,
so a pattern can test a node's text without tagging that node. `cpp.scm` and `c.scm` capture
each attribute of a parameter declaration as `@_attribute` and tag its name only when `(#not-match?
@_attribute ...)` finds none of them declares the parameter unused: `[[maybe_unused]]`,
`[[gnu::unused]]` or GNU's `__attribute__((unused))`. The attribute nodes are read rather
than the whole declaration, whose text holds any comment written inside it. `rust.scm` captures the node before a
parameter as `@_previous` and leaves the name untagged when that node is an `#[allow(..)]` or
`#[expect(..)]` naming an `unused` lint. Any other name outside the table is an error.

## What cross-file resolution reaches

Every rule past a single file matches a reference to the definition it names along declared
linkage. These rules read that matching:

| Reads | Rules |
| --- | --- |
| the unit graph | `misplaced`, `scattered`, `incoherent_package` |
| the file graph | `back_edge`, `dependency_cycle`, `hub`, `divisible_package` |
| the resolved references | `unreferenced`, `split_audience` |

Where the matching reaches nothing, those rules go quiet. A quiet report there says nothing about the code.

A language with a linkage resolves a reference to a top-level function, so both graphs fill
in and every rule applies. The exceptions follow.

Java, PHP and C# resolve types, not methods. Code reaches a method through a receiver whose type
deadhead never works out, so one file sees another's class names alone. The file graph fills in
and the rules reading it work. A class definition is not a function unit, so the unit graph
carries no cross-file edge, and the rules reading it stay silent. Swift resolves types
and top-level functions, but not methods.

JavaScript resolves ES modules only. The imports query reads `import ... from` and `export`.
A corpus written with `require()` and `module.exports` resolves nothing across files, so every
cross-file rule is silent on it.

TypeScript resolves the ES module convention where a specifier names the emitted `./a.js` and
the source on disk is `a.ts`.

Ruby resolves `require_relative` only. A plain `require` names a file through a load path the
source does not hold. A method inside a `module` or `class` body does not join the requiring
file's namespace either, so a conventionally written Ruby library resolves nothing.

Lua resolves a call through the local a `require` binds, `m.f()`. A method call `m:f()`, a
module kept in a global or a table field, and a module that returns something other than its
own table resolve nothing. A global function is reachable at run time from any file that
runs after its own, which a name never shows, so it stays in its file.

Zig resolves a call through the name an `@import` binds, `m.f()`. A call through a value,
`s.get()`, reaches a method only from code inside the method's own container, and a nested
path such as `m.S.init()` resolves nothing across files. A struct's methods are no file symbols, so `unreferenced`
leaves them alone, as it leaves a Rust `impl`'s.

Elixir resolves a call to a module's public function by the module's full name, an alias or
an import. A call through `__MODULE__`, `__MODULE__.Inner.f()`, names the module holding
it. A nested module's short name used from another file and the functions a `use` injects
resolve nothing, and an import quoted in `__using__` holds only inside its quote. A qualified call,
`B.f()`, also reaches a same-named function in its own file, as a Lua `m.f()` does. An alias
or import holds from where it is written to the end of the module, function, block or clause
holding it. In a call's `do` part it stops at the call's `else`, `rescue`, `catch` or `after`
part, and a module nested inside takes the aliases in force where it starts. Where an alias
of a name's first component holds, the name means only what the latest such alias binds,
even a module outside the corpus, so neither an earlier alias nor the module the name
spells in full answers it.

## Test files

A test couples to the code it exercises, so the placement rules read a test file as a layer
of its own. `misplaced`, `scattered` and `incoherent_package` score no unit in a test file,
and none of them proposes moving a test. `low_cohesion` scores no test file either, since a
test file is a set of independent tests by design. Its units stay in the unit graph, so a test still pulls
the code it calls into one community. deadhead tells a test file by its path below the scan root,
following each language's convention:

| Language | Test files |
| --- | --- |
| Go | `*_test.go` |
| Python | `test_*.py`, `*_test.py`, `conftest.py`, anything under `tests/` |
| JavaScript, TypeScript | `*.test.*`, `*.spec.*`, `*.stories.*`, anything under `__tests__/`, `test/` or `tests/` |
| Rust | `tests.rs`, anything under `tests/` |
| Java | anything under `src/test/` |
| C# | `*Tests.cs`, `*Test.cs`, anything under `test/` or `tests/` |
| Swift | `*Tests.swift`, `*Test.swift`, anything under `Tests/` |
| Elixir | `*_test.exs`, anything under `test/` |
| Ruby | `*_spec.rb`, `*_test.rb`, anything under `spec/` or `test/` |
| Julia | anything under `test/` |
| Lua | `*_spec.lua`, `*_test.lua`, anything under `spec/`, `test/` or `tests/` |
| PHP | anything under `tests/` |
| Zig | `*_test.zig`, `tests.zig`, anything under `test/` or `tests/` |
| C, C++, Bash | anything under `test/` or `tests/` |

A Storybook story exercises the component beside it as a test does, so a `*.stories.*` file
counts as one. A directory matches as a whole path component, so `src/testing/` holds no tests. A language
registered in a config has no test files. Every other rule reads a test file like any other.

A project's own test helpers often follow no convention. The top-level `tests` key in
`.deadhead.toml` lists more, as gitignore-style patterns matched below the scan root, in any
language. A file matching one, or sitting in a directory that does, is a test file:

```toml
tests = ["*-spec-support.*", "test-utils/"]
```

## Limitations

- A Bash `if`, `elif` or `else` holds its commands directly, beside its condition, with no
  block node. Its loops' `do ... done` groups are bodies and its `case` arms are cases, but an
  `if` adds no `npath` path, `duplicate_branches` never fires, and an `if` arm copied between
  two otherwise different functions is no `duplicate`.
- Ruby reads a branch's `then` and `else` and a loop's `do` as bodies, but a `begin` holds its
  protected statements directly, so `npath` wires no `@try`. A modifier form, `g if a`, holds
  a single statement with no body node and adds no `npath` path.
- Bash has no return statement node, since `return` is a command, and no `finally`.
- Lua raises with the function `error` and catches with `pcall`, so it has no handler or
  `finally` syntax and the rules reading them never fire. A statement calling `error` ends
  its block, read as a `throw`; a call inside an expression, `x or error(m)`, does not.
- Zig returns errors as values. A `catch` with a block is a handler, which `empty_catch`
  reads. The rule skips `catch 0` and `catch |e| return e`, which pick a fallback in an
  expression. `try` only forwards an error, so `cyclomatic` leaves it uncounted. Zig has
  no `finally`.
- The Zig grammar parses an assignment statement, `x = 1;`, as a declaration with no
  `const` or `var`, so the scopes query declares only a name after the keyword. It leaves a
  capture, `|x|`, undeclared, since its scope ends with the body after it and no node spans
  that. The compiler already rejects an unused capture and a shadowing one.
- A C or C++ parameter declared unused through a project macro, `int b UNUSED` with `UNUSED`
  defined as `__attribute__((unused))`, is still judged by `unused_parameter`. The macro's
  expansion lives in another file, often behind a preprocessor condition, and the grammar
  parses its name as an identifier or an error. Only the attribute written out opts it out.
- A C or C++ function whose `#if` branches leave its braces unbalanced ends before the first
  definition the parse nests in it: a function, alone or in a preprocessor conditional, or
  a template, namespace or linkage specification. A file-level declaration between
  the function's real end and that definition still reads as part of the function, since
  the parse marks no other end. Code after the cut other than a function, such as a
  file-level variable, belongs to no unit. `unused_parameter` leaves such a function's
  parameters unjudged, since its real body may run on past that point. A GNU C nested
  function reads as such a definition too: the function holding it ends before it, and the
  nested function reads at the top level.
- A C++ name in a macro body or a parse error, such as a test macro's block, has no reliable
  place. It reaches each definition whose namespace path ends with the qualifier written
  before it, every one for a bare name, and `::f` reaches the global `f` alone. In a macro
  body a name after `.` or `->` reaches nothing. In a parse error only a callee or a type
  reads as a bare name, since the parse recovers parameters and locals there as identifiers.
- A C++ `using` in a header holds in a file including the header wherever the include sits,
  even after a name it would have to precede.
- C++ lookup can find nothing for a name whose scope the parse does not show: a macro opens
  the namespace, a parse error ends it early, an `#include` sits inside it, or only an
  argument's type names it. `unreferenced` then keeps every definition of that name the file
  sees, as it always keeps one in a header parsed as C. No file edge follows from either. A
  member access, `obj.f()`, and a name in `std` keep none.
- C# binds `this.count` like a bare `count`, so a local of the field's name takes the
  reference, as in Java. A `using` local binds nothing, since disposal at its scope's end uses
  it, so `unused_local` never reports one. A lambda is part of the member holding it, as in Java, and
  a property with code in its accessors is one unit named by the property. An empty
  constructor taking no parameters sets who may construct its type, so `empty_body` skips it.
- Swift's grammar writes no node for empty braces. An empty branch adds no `npath` path,
  and `duplicate_branches` compares only branches with code in them. `#if`, `#else` and
  `#endif` sit among the statements they guard. A jump in the branch before
  one leaves the code after it reachable, so each is a jump target. `defer { ... }`
  parses as a call to `defer` and counts as none. A bare `catch` is how Swift ends an
  exhaustive `do`, and an error never carries an interrupt, so no handler is a
  `broad_catch`. A closure is part of the member holding it, and a computed property, or
  one with observers, is one unit named by the property. An optional binding naming the
  value it unwraps, `if let x`, `if let x = x` or `guard let x = self.x`, reads on as that
  name, so it declares no local and hides nothing.
- Elixir writes every construct as a call, so `def`, `if`, `case` and the rest count as
  syntax, never as calls. A function returns its last expression and has no return
  statement. A block `if` holds its `else` inside its `do` block, so `duplicate_branches`
  compares the arms of a keyword `if`, `if(c, do: a, else: b)`, and of a `case`, but never
  of a block `if`. A function's implicit `rescue`, `catch` or `after` sits inside its `do`
  block too, so each is a jump target. A `case` or `receive` arm that binds the whole value,
  `_` or `other`, and a `cond` arm on `true`, match everything and add no path. A pattern
  binds each name it holds up to four levels deep; a pinned `^x` reads `x`. Matching a
  name again rebinds it, in a nested block, an arm or a `fn` clause too, so
  `shadowed_variable` never fires. A module attribute's value reads the names in it, but a
  typespec such as `@spec` names a function without using it. An atom passed to a call,
  `plug :name`, reads a function of its name. A function defined inside a `quote` is a
  template whose `unquote` fills in code deadhead never sees, so `unused_parameter` may
  report a parameter only that code reads.
- Rust's idiomatic return is a bare trailing expression with no node, so `@return` tags only
  an explicit `return`.
- deadhead resolves names lexically, never types or dispatch. A name matching several visible
  definitions splits its weight among them. deadhead follows no dynamic import or re-export.
- Python's `match` adds no path for its cases, since the query tags no `case_clause` as a
  decision.
- A default arm, such as a switch `default`, adds a path to `cyclomatic` where the grammar
  gives it the same node as a case, and none where it has a node of its own.

| Default arm adds a path | Languages |
| --- | --- |
| yes | `bash`, `c`, `cpp`, `java`, `rust` |
| no | `csharp`, `elixir`, `go`, `javascript`, `php`, `ruby`, `swift`, `typescript` |
