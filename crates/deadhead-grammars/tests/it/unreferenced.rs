//! `:unreferenced` over inline sources across the bundled languages. Ports Dendro.jl's
//! `test/unreferenced.jl`: each case builds a tiny corpus and checks which private
//! definitions the dead-code pass reaches.

use crate::support::digests;
use crate::support::findings::{assert_none, owned_pairs};

use std::collections::BTreeSet;

use deadhead_core::{
    Band, Config, CorpusCx, Finding, FindingKind, cluster_unreferenced, corpus_symbols,
    resolve_linkage,
};
use deadhead_lua::LuaHost;
use digests::digest;

fn unreferenced_with(spec: &[(&str, &str, &str)], config: &Config) -> Vec<Finding> {
    let files = digest(spec);
    cluster_unreferenced(&CorpusCx::new(&files, config, &[]))
}

fn unreferenced(spec: &[(&str, &str, &str)]) -> Vec<Finding> {
    unreferenced_with(spec, &Config::default())
}

/// [`unreferenced`] over the one Julia file `a.jl`.
fn unreferenced_julia(src: &str) -> Vec<Finding> {
    unreferenced(&[("julia", "a.jl", src)])
}

/// The `(file, unit)` sites flagged.
fn sites(spec: &[(&str, &str, &str)]) -> BTreeSet<(String, String)> {
    unreferenced(spec)
        .iter()
        .flat_map(|f| &f.locations)
        .map(|l| (l.file.clone(), l.unit.clone()))
        .collect()
}

fn set(items: &[(&str, &str)]) -> BTreeSet<(String, String)> {
    owned_pairs(items).into_iter().collect()
}

/// Asserts that the `(file, unit)` sites `spec` flags are exactly `expected`.
#[track_caller]
fn assert_sites(spec: &[(&str, &str, &str)], expected: &[(&str, &str)]) {
    assert_eq!(sites(spec), set(expected), "{spec:?}");
}

/// Asserts that the units flagged in the one file `src` are exactly `dead`.
#[track_caller]
fn assert_unreferenced(lang: &str, file: &str, src: &str, dead: &[&str]) {
    let expected: Vec<(&str, &str)> = dead.iter().map(|&unit| (file, unit)).collect();
    assert_sites(&[(lang, file, src)], &expected);
}

/// [`assert_unreferenced`] over `src` as each `(language, file)` of `langs`.
#[track_caller]
fn assert_unreferenced_as(langs: &[(&str, &str)], src: &str, dead: &[&str]) {
    for &(lang, file) in langs {
        assert_unreferenced(lang, file, src, dead);
    }
}

/// [`assert_unreferenced`] over `src` as JavaScript `a.js` and as TypeScript `a.ts`.
#[track_caller]
fn assert_unreferenced_ecmascript(src: &str, dead: &[&str]) {
    assert_unreferenced_as(&[("javascript", "a.js"), ("typescript", "a.ts")], src, dead);
}

/// [`assert_unreferenced`] over `src` as C `m.c` and as C++ `m.cpp`.
#[track_caller]
fn assert_unreferenced_c_family(src: &str, dead: &[&str]) {
    assert_unreferenced_as(&[("c", "m.c"), ("cpp", "m.cpp")], src, dead);
}

/// [`assert_sites`] over a corpus of `(file, src)` files all in `lang`.
#[track_caller]
fn assert_sites_in(lang: &str, files: &[(&str, &str)], expected: &[(&str, &str)]) {
    let spec: Vec<(&str, &str, &str)> =
        files.iter().map(|&(file, src)| (lang, file, src)).collect();
    assert_sites(&spec, expected);
}

// `entry` is public; it calls `helper` within the file, so neither is flagged.
#[test]
fn unreferenced_leaves_a_privately_called_helper_alone() {
    assert_none(&unreferenced_julia(
        "export entry\nentry() = helper()\nhelper() = 1\n",
    ));
}

// Declared public, so a root: nothing inside the corpus need reference it.
#[test]
fn unreferenced_leaves_a_public_definition_with_no_caller_alone() {
    assert_none(&unreferenced_julia("export lonely\nlonely() = 1\n"));
}

#[test]
fn unreferenced_leaves_an_exported_typescript_type_alias_alone() {
    assert_none(&unreferenced(&[(
        "typescript",
        "a.ts",
        "export type Row = { a: number };\n",
    )]));
}

// A generator declaration defines its name: a private one nothing calls is dead, an
// exported one is public.
#[test]
fn unreferenced_reads_a_generator_declaration_ecmascript() {
    let src = "export function* kept() {\n  yield 1;\n}\nfunction* dead() {\n  yield 2;\n}\n";
    assert_unreferenced_ecmascript(src, &["dead"]);
}

#[test]
fn unreferenced_flags_a_private_definition_nothing_names() {
    let found = unreferenced_julia("export keep\nkeep() = 1\ndead() = 2\n");
    assert_eq!(found.len(), 1);
    let f = &found[0];
    assert_eq!(f.metric, "unreferenced");
    assert_eq!(f.kind, FindingKind::Flag);
    assert_eq!(f.absolute, Band::High);
    assert_eq!(f.value, None);
    assert!(!f.suppressed);
    assert_eq!(f.locations.len(), 1);
    assert_eq!(f.locations[0].file, "a.jl");
    assert_eq!(f.locations[0].line, 3);
    assert_eq!(f.locations[0].unit, "dead");
}

// `foo` and `bar` reference each other, but no path reaches them from a root.
#[test]
fn unreferenced_flags_a_dead_mutually_recursive_private_cluster() {
    assert_unreferenced(
        "julia",
        "a.jl",
        "export entry\nentry() = 1\nfoo() = bar()\nbar() = foo()\n",
        &["foo", "bar"],
    );
}

// The mutual recursion crosses the splice; `entry`/`shared` stay live through a cross-file
// edge.
#[test]
fn unreferenced_flags_a_dead_cluster_split_across_files() {
    assert_sites_in(
        "julia",
        &[
            ("mod.jl", "include(\"a.jl\")\ninclude(\"b.jl\")\n"),
            ("a.jl", "export entry\nentry() = shared()\nfoo() = bar()\n"),
            ("b.jl", "shared() = 1\nbar() = foo()\n"),
        ],
        &[("a.jl", "foo"), ("b.jl", "bar")],
    );
}

// `entry` names `B.wrapper`, which names `A.callee`: both submodule definitions are live.
#[test]
fn unreferenced_follows_a_reference_qualified_by_its_module() {
    assert_sites_in(
        "julia",
        &[
            (
                "mod.jl",
                "module M\npublic entry\ninclude(\"a.jl\")\ninclude(\"b.jl\")\nentry() = B.wrapper()\nend\n",
            ),
            ("a.jl", "module A\ncallee() = 1\nend\n"),
            ("b.jl", "module B\nwrapper() = A.callee()\nend\n"),
        ],
        &[],
    );
}

// Qualified resolution carries liveness to the name written, not to the whole module.
#[test]
fn unreferenced_flags_a_module_nested_definition_nothing_qualifies() {
    assert_sites_in(
        "julia",
        &[
            (
                "mod.jl",
                "module M\npublic entry\ninclude(\"a.jl\")\nentry() = A.callee()\nend\n",
            ),
            ("a.jl", "module A\ncallee() = 1\ndead() = 2\nend\n"),
        ],
        &[("a.jl", "dead")],
    );
}

// A nested module is reached by either the whole path or its innermost name.
#[test]
fn unreferenced_reads_a_full_module_path_as_a_qualifier() {
    assert_sites_in(
        "julia",
        &[
            (
                "mod.jl",
                "module M\npublic entry\ninclude(\"a.jl\")\nentry() = Outer.Inner.deep() + Inner.shallow()\nend\n",
            ),
            (
                "a.jl",
                "module Outer\nmodule Inner\ndeep() = 1\nshallow() = 2\nend\nend\n",
            ),
        ],
        &[],
    );
}

// `helper` joins M's namespace through the splice, so `M.helper` reaches it.
#[test]
fn unreferenced_follows_a_reference_qualified_by_the_module_a_file_splices_into() {
    assert_sites_in(
        "julia",
        &[
            (
                "mod.jl",
                "module M\npublic entry\ninclude(\"a.jl\")\ninclude(\"b.jl\")\nentry() = B.wrapper()\nend\n",
            ),
            ("a.jl", "helper() = 1\n"),
            ("b.jl", "module B\nwrapper() = M.helper()\nend\n"),
        ],
        &[],
    );
}

// `SCALE` sits in `M`'s own body and `a.jl` is spliced into `M`, so its bare name reaches it.
#[test]
fn unreferenced_follows_a_bare_reference_back_into_the_module_body() {
    assert_sites_in(
        "julia",
        &[
            (
                "mod.jl",
                "module M\npublic entry\nconst SCALE = 2\ninclude(\"a.jl\")\nend\n",
            ),
            ("a.jl", "entry(x) = x * SCALE\n"),
        ],
        &[],
    );
}

// `y.jl` is spliced into `X`, itself spliced into `M`, so `deep` answers to `X.deep`.
#[test]
fn unreferenced_reads_a_nested_splice_as_the_innermost_module() {
    assert_sites_in(
        "julia",
        &[
            (
                "mod.jl",
                "module M\npublic entry\ninclude(\"x.jl\")\nentry() = X.deep()\nend\n",
            ),
            ("x.jl", "module X\ninclude(\"y.jl\")\nend\n"),
            ("y.jl", "deep() = 1\n"),
        ],
        &[],
    );
}

// `M.Qual` names a module defined in the same file; `Unused` stays dead.
#[test]
fn unreferenced_follows_a_qualified_reference_into_a_module_in_the_same_file() {
    assert_unreferenced(
        "julia",
        "a.jl",
        "module M\nstruct Unused; a; end\nstruct Qual; a; end\nend\nx = M.Qual(1)\n",
        &["Unused"],
    );
}

// A short-form function binds in its own module, so `A.M.f` reaches it and `A.g` names
// nothing there.
#[test]
fn unreferenced_binds_a_short_form_function_in_its_own_module() {
    assert_unreferenced(
        "julia",
        "a.jl",
        "module A\nmodule M\nf() = 1\ng() = 2\nend\nend\nA.M.f()\nA.g()\n",
        &["g"],
    );
}

// A qualifier may name modules the file does not declare, `Main` or a package module an
// `include` splices this file into, before the module it does declare.
#[test]
fn unreferenced_follows_a_qualifier_through_modules_declared_elsewhere() {
    assert_unreferenced(
        "julia",
        "a.jl",
        "module M\nf() = 1\ng() = 2\nh() = 3\nend\nMain.M.f()\nPkg.M.g()\n",
        &["h"],
    );
}

// A short-form function nested in another is no top-level definition, so only the dead
// outer function reports.
#[test]
fn unreferenced_skips_a_short_form_function_nested_in_another() {
    assert_unreferenced(
        "julia",
        "a.jl",
        "function outer()\n  inner(x) = x\n  inner(1)\nend\n",
        &["outer"],
    );
}

// Inside `A.B`, `M.f` names the sibling `A.M`, found by resolving outward from `B`.
#[test]
fn unreferenced_follows_a_qualifier_into_a_sibling_module() {
    assert_unreferenced(
        "julia",
        "a.jl",
        "module A\nmodule M\nf() = 1\nend\nmodule B\nusing ..M\ng() = M.f()\nend\nend\nA.B.g()\n",
        &[],
    );
}

// A bare `f()` outside `module M` does not reach the `f` inside it.
#[test]
fn unreferenced_does_not_read_a_bare_call_into_a_module() {
    assert_unreferenced("julia", "a.jl", "module M\nf() = 1\nend\nf()\n", &["f"]);
}

// A Julia macro is reached only as `@layer`, so a plain `layer` names something else.
#[test]
fn unreferenced_reaches_a_julia_macro_only_through_its_sigil() {
    let file = |entry: &str| format!("export entry\nmacro layer(x)\n  x\nend\n{entry}\n");
    assert_unreferenced("julia", "a.jl", &file("entry(layer) = layer"), &["layer"]);
    assert_unreferenced("julia", "a.jl", &file("entry() = @layer 1"), &[]);
}

// Across an include, too, a plain `layer` does not reach the macro, and `@layer` does.
#[test]
fn unreferenced_reaches_a_julia_macro_across_files_only_through_its_sigil() {
    let corpus = |entry| {
        [
            ("mod.jl", "include(\"a.jl\")\ninclude(\"b.jl\")\n"),
            ("a.jl", "macro layer(x)\n  x\nend\n"),
            ("b.jl", entry),
        ]
    };
    assert_sites_in(
        "julia",
        &corpus("export entry\nentry(layer) = layer\n"),
        &[("a.jl", "layer")],
    );
    assert_sites_in("julia", &corpus("export entry\nentry() = @layer 1\n"), &[]);
}

// `M.@layer` and `M.N.@layer` name the macro their module holds, as `M.f` names a function,
// and so do `@M.layer` and `@M.N.layer`.
#[test]
fn unreferenced_follows_a_qualified_julia_macro_call_into_its_module() {
    let module =
        "module M\nmacro layer(x)\n  x\nend\nmodule N\nmacro deep(x)\n  x\nend\nend\nend\n";
    for call in ["M.@layer M.N.@deep 1", "@M.layer @M.N.deep 1"] {
        let src = format!("{module}export entry\nentry() = {call}\n");
        assert_unreferenced("julia", "a.jl", &src, &[]);
    }
}

// Across an include, `M.@layer` reaches the macro module `M` holds in another file.
#[test]
fn unreferenced_follows_a_qualified_julia_macro_call_across_files() {
    assert_sites_in(
        "julia",
        &[
            ("mod.jl", "include(\"a.jl\")\ninclude(\"b.jl\")\n"),
            ("a.jl", "module M\nmacro layer(x)\n  x\nend\nend\n"),
            ("b.jl", "export entry\nentry() = M.@layer @M.layer 1\n"),
        ],
        &[],
    );
    for call in ["M.@layer 1", "@M.layer 1"] {
        assert_sites_in(
            "julia",
            &[
                ("mod.jl", "include(\"a.jl\")\ninclude(\"b.jl\")\n"),
                (
                    "a.jl",
                    "module M\nmacro layer(x)\n  x\nend\nmacro dead(x)\n  x\nend\nend\n",
                ),
                ("b.jl", &format!("export entry\nentry() = {call}\n")),
            ],
            &[("a.jl", "dead")],
        );
    }
}

// A macro block can scope `m` apart from a variable `m` in a sibling block, though both sit
// in one scope here, so a reference after both reaches the function as well.
#[test]
fn unreferenced_reaches_a_function_sharing_its_name_with_a_variable_in_its_scope() {
    assert_unreferenced(
        "julia",
        "a.jl",
        "@testset \"a\" begin\n  m = 1\n  f(m)\nend\n@testset \"b\" begin\n  m(x) = x\n  g(m, 2)\nend\n",
        &[],
    );
}

// A PHP method call reads the methods and a property access the properties, so a method
// beside a same-named property is live only when something calls it.
#[test]
fn unreferenced_tells_a_php_method_from_a_same_named_property() {
    let class = |run: &str| {
        format!(
            "<?php\nclass Fmt {{\n  private $parser;\n  public function run($t) {{ return {run}; }}\n  private function parser($t) {{ return $t; }}\n}}\n"
        )
    };
    assert_unreferenced("php", "a.php", &class("$this->parser($t)"), &[]);
    assert_unreferenced("php", "a.php", &class("$this?->parser($t)"), &[]);
    assert_unreferenced("php", "a.php", &class("($this->parser)($t)"), &["parser"]);
    assert_unreferenced("php", "a.php", &class("$this?->parser"), &["parser"]);
    assert_unreferenced("php", "a.php", &class("self::$parser"), &["parser"]);
}

// A promoted constructor parameter declares a property, which a property read reaches.
#[test]
fn unreferenced_tells_a_php_method_from_a_same_named_promoted_property() {
    assert_unreferenced(
        "php",
        "a.php",
        "<?php\nclass Fmt {\n  public function __construct(private $parser) {}\n  public function run($t) { return $this->parser; }\n  private function parser($t) { return $t; }\n}\n",
        &["parser"],
    );
}

// A PHP `$parser` local names no function or method, so a same-named method stays dead.
#[test]
fn unreferenced_flags_a_php_method_beside_a_same_named_local() {
    assert_unreferenced(
        "php",
        "a.php",
        "<?php\nclass Fmt {\n  public function run($t) { $parser = $t; return $parser; }\n  private function parser($t) { return $t; }\n}\n",
        &["parser"],
    );
}

// Only a language that rejects a variable and a function sharing a scope lets a reference to
// the variable reach the function.
#[test]
fn unreferenced_flags_a_ruby_method_beside_a_same_named_local() {
    assert_unreferenced(
        "ruby",
        "m.rb",
        "class C\n  helper = 1\n  puts helper\n  private\n  def helper\n    2\n  end\nend\n",
        &["helper"],
    );
}

// `row.total` reads a field; the same-named definition in another file stays dead.
#[test]
fn unreferenced_does_not_read_a_field_access_as_a_bare_reference() {
    assert_sites_in(
        "julia",
        &[
            ("mod.jl", "include(\"a.jl\")\ninclude(\"b.jl\")\n"),
            ("a.jl", "total() = 1\n"),
            ("b.jl", "read_total(row) = row.total\nread_total(nothing)\n"),
        ],
        &[("a.jl", "total")],
    );
}

// The bare `main()` runs unconditionally, so `main` is a root; `work` is reached through it.
#[test]
fn unreferenced_leaves_a_definition_reached_from_top_level_code_alone() {
    assert_none(&unreferenced_julia("main()\nmain() = work()\nwork() = 1\n"));
}

#[test]
fn unreferenced_respects_deadhead_ignore() {
    let found = unreferenced_julia(
        "export keep\nkeep() = 1\n# deadhead-ignore: unreferenced\ndead() = 2\n",
    );
    assert_eq!(found.len(), 1);
    assert!(found[0].suppressed);
}

// Name resolution cannot tell overloads apart, so reaching one reaches all.
#[test]
fn unreferenced_keeps_every_overload_of_a_referenced_name_alive() {
    assert_none(&unreferenced_julia(
        "export entry\nentry() = render(1)\nrender(x::Int) = 1\nrender(x::String) = 2\n",
    ));
}

// The b.jl method is the same function as the a.jl one the call binds to; a same-named
// function in another module, which the call cannot name, stays dead.
#[test]
fn unreferenced_keeps_a_method_defined_in_another_file_of_the_module_alive() {
    let module: [(&str, &str, &str); 3] = [
        (
            "julia",
            "mod.jl",
            "module M\nexport entry\ninclude(\"a.jl\")\ninclude(\"b.jl\")\nend\n",
        ),
        ("julia", "a.jl", "entry() = render(1)\nrender(x::Int) = 1\n"),
        ("julia", "b.jl", "render(x::String) = 2\n"),
    ];
    assert_sites(&module, &[]);
    let mut with_other = module.to_vec();
    with_other.push((
        "julia",
        "other.jl",
        "module Other\nrender(x::Float64) = 3\nend\n",
    ));
    assert_sites(&with_other, &[("other.jl", "render")]);
}

// A route macro registers `handler`, so it roots the search, and `helper` lives through it.
#[test]
fn unreferenced_roots_a_macro_consumed_definition() {
    assert_none(&unreferenced_julia(
        "@GET \"/x\" function handler(req)\n    helper()\nend\nhelper() = 1\n",
    ));
}

// `@inline` annotates ordinary code, so it does not root.
#[test]
fn unreferenced_flags_a_definition_under_a_transparent_macro() {
    assert_unreferenced(
        "julia",
        "a.jl",
        "export keep\nkeep() = 1\n@inline dead() = 2\n",
        &["dead"],
    );
}

// The macro consumes the `begin` block, not the definition inside it.
#[test]
fn unreferenced_does_not_root_a_helper_nested_in_a_macro_block() {
    assert_unreferenced(
        "julia",
        "a.jl",
        "@testitem \"t\" begin\n    inner() = 1\nend\n",
        &["inner"],
    );
}

#[test]
fn unreferenced_flags_a_dead_private_type_and_const() {
    assert_unreferenced(
        "julia",
        "a.jl",
        "export keep\nkeep() = 1\nstruct Dead end\nconst GONE = 1\n",
        &["Dead", "GONE"],
    );
}

// A class body's references belong to the class, so a helper only a dead class uses dies
// with it: a method, a field initialiser, a static and a getter alike.
#[test]
fn unreferenced_reads_a_class_bodys_references_as_the_classs() {
    let ecmascript = "function viaMethod() { return 1; }\nfunction viaField() { return 2; }\n\
                      function viaStatic() { return 3; }\nfunction viaGetter() { return 4; }\n\
                      class Dead {\n  f = viaField();\n  static s = viaStatic();\n\
                      m() { return viaMethod(); }\n  get g() { return viaGetter(); }\n}\n\
                      export const live = 1;\n";
    assert_unreferenced_ecmascript(
        ecmascript,
        &["Dead", "viaMethod", "viaField", "viaStatic", "viaGetter"],
    );
    assert_unreferenced(
        "python",
        "a.py",
        "def _helper():\n    return 1\nclass _Dead:\n    x = _helper()\n",
        &["_Dead", "_helper"],
    );
}

// A module-level `const` is a definition: an unused one is dead, and so is a helper only a
// dead arrow function calls. An exported one, or one another file imports, is alive.
#[test]
fn unreferenced_reads_a_module_level_const_as_a_definition_ecmascript() {
    for (lang, file, user) in [
        ("javascript", "a.js", "u.js"),
        ("typescript", "a.ts", "u.ts"),
    ] {
        let src = "function helperOfDeadArrow() { return 3; }\n\
                   const deadArrow = () => helperOfDeadArrow();\nconst deadTable = [7];\n\
                   export const live = 1;\nconst shared = 2;\nexport { shared };\n\
                   export function f() { const local = 1; return local; }\n";
        let uses = "import { shared } from './a';\nexport const g = () => shared;\n";
        assert_sites(
            &[(lang, file, src), (lang, user, uses)],
            &[
                (file, "deadArrow"),
                (file, "deadTable"),
                (file, "helperOfDeadArrow"),
            ],
        );
    }
}

// A module-level `local` binds a name nothing outside the file reaches: an unused one is
// dead, whether it holds a function, declared or assigned, or a table. The module table the
// file returns, and a local its members call, are alive. A name starting `_` opts out, as
// it does from `unused_local`: `_` discards a value, and every global access reads `_ENV`.
// A `<close>` local runs its `__close` as its scope ends, so it is used unread.
#[test]
fn unreferenced_reads_a_module_level_lua_local_as_a_definition() {
    let src = "local M = {}\nlocal function dead_decl() return 1 end\n\
               local dead_expr = function() return 2 end\nlocal dead_table = { 3 }\n\
               local function helper() return 4 end\nfunction M.f() return helper() end\n\
               local _, kept = pair()\nlocal _ENV = {}\nfunction M.g() return kept end\n\
               local held <close>, dead_const <const> = guard(), 1\n\
               return M\n";
    assert_unreferenced(
        "lua",
        "a.lua",
        src,
        &["dead_const", "dead_decl", "dead_expr", "dead_table"],
    );
}

// A Zig declaration without `pub` is private to its file, so an unused one is dead, a
// function or a value. An `export` declaration is handed to the linker, and a struct's
// methods are reached through values deadhead does not type. The compiler rejects a `main`
// without `pub`, so a private one is as dead as any function.
#[test]
fn unreferenced_reads_a_private_zig_declaration_as_a_definition() {
    let src = "const std = @import(\"std\");\nconst dead_value = 1;\nconst used = 2;\n\
               fn dead_fn() void {}\nfn helper() i32 { return used; }\n\
               pub fn open() i32 { return helper(); }\nexport fn c_entry() void {}\n\
               fn main() void {}\nconst S = struct {\n    fn get(self: S) void { _ = self; }\n};\n\
               pub const T = S;\n";
    assert_unreferenced(
        "zig",
        "a.zig",
        src,
        &["dead_fn", "dead_value", "main", "std"],
    );
}

// Zig evaluates a container-level declaration only when something uses it, so the names
// its initializer reads, its own through `std.mem.Allocator` or a dead struct's callees
// among them, are used only if it is.
#[test]
fn a_zig_declaration_initializer_runs_only_when_used() {
    let src = "const std = @import(\"std\");\nconst Allocator = std.mem.Allocator;\n\
               const Used = std.mem.Used;\npub fn f(u: Used) void { _ = u; }\n\
               const S = struct {\n    fn get() i32 { return helper(); }\n};\n\
               fn helper() i32 { return 1; }\n";
    assert_unreferenced("zig", "a.zig", src, &["Allocator", "S", "helper"]);
    assert_sites_in(
        "zig",
        &[
            ("b.zig", "pub fn helper() i32 { return 1; }\n"),
            (
                "a.zig",
                "const helper = @import(\"b.zig\").helper;\npub fn f() void {}\n",
            ),
        ],
        &[("a.zig", "helper")],
    );
}

// A field's default value and a type position read a declaration; an error name is its
// own namespace, read by no declaration.
#[test]
fn a_zig_field_default_reads_a_declaration_and_an_error_name_none() {
    let src = "const default_size = 4;\nconst err_name = 1;\n\
               pub const Options = struct {\n    size: u8 = default_size,\n};\n\
               pub const e = error.err_name;\npub const E = error{err_name};\n";
    assert_unreferenced("zig", "a.zig", src, &["err_name"]);
}

// A `repeat` body's locals reach its `until` condition, so the condition reads the body's
// `count` and leaves the module-level one unused.
#[test]
fn a_lua_until_condition_reads_the_repeat_body_locals() {
    let src = "local M = {}\nlocal count = 0\n\
               function M.drain(read)\n  repeat\n    local count = read()\n  until count == nil\nend\n\
               return M\n";
    assert_unreferenced("lua", "a.lua", src, &["count"]);
}

// An object literal's key names the property it defines and reads nothing, so it never
// keeps a same-named function alive. A shorthand key reads the variable it names.
#[test]
fn unreferenced_reads_an_object_literal_key_as_no_use_ecmascript() {
    let src = "function keyed() { return 1; }\nfunction shorthand() { return 2; }\n\
               export function f(start) { return start({ keyed: 1, shorthand }); }\n";
    assert_unreferenced_ecmascript(src, &["keyed"]);
}

// A const's initializer runs when the module loads, so what it names is reached from
// top-level code even when nothing reads the const. Only a function the const binds is
// its own.
#[test]
fn unreferenced_roots_what_a_consts_initializer_names() {
    let ts = "function handler() { return 1; }\nconst server = createServer(handler);\n\
              export const live = 1;\n";
    assert_unreferenced("typescript", "a.ts", ts, &["server"]);
    let jl = "export keep\nkeep() = 1\nhelper() = 2\nconst TABLE = helper()\n";
    assert_unreferenced("julia", "a.jl", jl, &["TABLE"]);
}

// A type declaration's references are its edges: a live type keeps the types it names
// alive, and a dead one takes them with it.
#[test]
fn unreferenced_reads_a_type_declarations_references_as_its_own() {
    let src = "interface InMember { n: number }\ninterface Extended { n: number }\n\
               type InAlias = { n: number };\ninterface A { m: InMember }\n\
               interface B extends Extended { k: number }\ntype C = InAlias;\n\
               export function keep(b: B): number { return b.k; }\n";
    assert_unreferenced(
        "typescript",
        "a.ts",
        src,
        &["A", "InMember", "C", "InAlias"],
    );
}

#[test]
fn unreferenced_reads_go_capitalisation_as_the_public_surface() {
    let src = "package m\nfunc Entry() int { return helper() }\nfunc helper() int { return 1 }\nfunc dead() int { return 2 }\n";
    assert_unreferenced("go", "m.go", src, &["dead"]);
}

// The runtime calls every package's `init` and package `main`'s `main`; `main` elsewhere, and
// a method of either name, is an ordinary name.
#[test]
fn unreferenced_roots_a_go_init_and_main() {
    let app = "package main\nfunc init() { register(parse) }\nfunc main() { run() }\nfunc init() {}\n\
               func register(f func()) {}\nfunc parse() {}\nfunc run() {}\nfunc dead() {}\n";
    let lib = "package lib\nfunc init() {}\nfunc main() {}\n";
    let methods = "package main\ntype T struct{}\nfunc (T) init() {}\nfunc (T) main() {}\n";
    assert_sites_in(
        "go",
        &[("app/m.go", app), ("lib/l.go", lib), ("t/t.go", methods)],
        &[
            ("app/m.go", "dead"),
            ("lib/l.go", "main"),
            ("t/t.go", "init"),
            ("t/t.go", "main"),
        ],
    );
}

#[test]
fn unreferenced_reads_a_python_leading_underscore_as_private() {
    let src = "def public_fn():\n    return 1\ndef _dead():\n    return 2\n";
    assert_unreferenced("python", "m.py", src, &["_dead"]);
}

// The cross-file import edge keeps the underscore-private name alive.
#[test]
fn unreferenced_reaches_a_private_python_name_through_an_import() {
    assert_sites_in(
        "python",
        &[
            ("main.py", "from helper import _used\n_used()\n"),
            (
                "helper.py",
                "def _used():\n    return 1\ndef _dead():\n    return 2\n",
            ),
        ],
        &[("helper.py", "_dead")],
    );
}

#[test]
fn unreferenced_reads_a_js_export_list_as_the_public_surface() {
    let src = "export function keep() { return used(); }\nfunction used() { return 1; }\nfunction dead() { return 2; }\n";
    assert_unreferenced("javascript", "m.js", src, &["dead"]);
}

// `Shape` is exported and named only in type positions elsewhere; it is public, and the
// reference resolves. A private interface lives through an annotation in its own file.
#[test]
fn unreferenced_reads_an_exported_typescript_interface_as_public() {
    let spec = [
        (
            "typescript",
            "shapes.ts",
            "export interface Shape { size: number }\n",
        ),
        (
            "typescript",
            "use.ts",
            "import type { Shape } from './shapes';\nexport class Box implements Shape { size = 1; }\nexport const all: Array<Shape> = [];\n",
        ),
    ];
    assert_sites(&spec, &[]);
    let files = digest(&spec);
    let table = corpus_symbols(&files);
    let reached: BTreeSet<&str> = resolve_linkage(&files, &table, &[])
        .references
        .iter()
        .flat_map(|r| r.candidates.clone())
        .map(|di| table.defs[di].name.as_str())
        .collect();
    assert!(reached.contains("Shape"));

    let local = "interface Options { n: number }\ninterface Unused { m: number }\nexport function make(o: Options): number { return o.n; }\n";
    assert_unreferenced("typescript", "m.ts", local, &["Unused"]);
}

// A property key binds no file-scope name, so it is never judged, and `boot` is live.
#[test]
fn unreferenced_reads_an_object_literal_method_as_a_property() {
    let src = "export const hooks = {\n  start() { boot(); },\n};\nfunction boot() { }\nfunction dead() { }\n";
    assert_unreferenced("typescript", "hooks.ts", src, &["dead"]);
}

// `@app.route` hands `_handler` to a route table; `functools.cache` only annotates.
#[test]
fn unreferenced_roots_a_python_definition_a_decorator_registers() {
    let src = "@app.route('/')\ndef _handler():\n    return _helper()\ndef _helper():\n    return 1\n@functools.cache\ndef _dead():\n    return 2\n@register\nclass _Plugin:\n    pass\n";
    assert_unreferenced("python", "m.py", src, &["_dead"]);
}

// A lifecycle or injection annotation hands its method to the framework; a `java.lang`
// annotation only annotates.
#[test]
fn unreferenced_roots_a_java_method_or_class_an_annotation_registers() {
    let src = "public class C {\n  @PostConstruct\n  private void init() { }\n  @javax.inject.Inject private void wire(int a) { }\n  @SuppressWarnings(\"x\")\n  private void dead() { }\n}\n@Component\nclass Registered { }\nclass Unused { }\n";
    assert_unreferenced("java", "C.java", src, &["dead", "Unused"]);
}

// Serialization calls its private hooks by name and signature; a method sharing only the
// name is an ordinary one.
#[test]
fn unreferenced_roots_a_java_serialization_hook() {
    let src = "public class C implements java.io.Serializable {\n  private Object writeReplace() { return this; }\n  private Object readResolve() { return this; }\n  private void readObject(java.io.ObjectInputStream in) { }\n  private void writeObject(java.io.ObjectOutputStream out) { }\n  private void readObjectNoData() { }\n  private void dead() { }\n}\n";
    let other = "public class D {\n  private Object readObject() { return null; }\n  private void writeObject(int x) { }\n  private Object writeReplace(int x) { return this; }\n}\n";
    assert_sites_in(
        "java",
        &[("C.java", src), ("D.java", other)],
        &[
            ("C.java", "dead"),
            ("D.java", "readObject"),
            ("D.java", "writeObject"),
            ("D.java", "writeReplace"),
        ],
    );
}

// A test runner reaches a test class through its test methods; a class whose methods carry
// other annotations, such as `@Override` or `@Nullable`, is not.
#[test]
fn unreferenced_roots_a_java_class_holding_a_registered_method() {
    let src = "class CTest {\n  @Test\n  void checks() { }\n}\nclass PTest {\n  @org.junit.jupiter.params.ParameterizedTest\n  void each(int a) { }\n}\nclass Plain {\n  @Override\n  public String toString() { return \"\"; }\n}\nclass DeadHelper {\n  @Nullable String get() { return null; }\n}\n";
    assert_unreferenced("java", "CTest.java", src, &["Plain", "DeadHelper"]);
}

// JUnit calls a `@MethodSource` factory by the name its string spells; a string naming no
// method, or one in another annotation, references nothing.
#[test]
fn unreferenced_reads_a_java_method_source_string_as_a_call() {
    let src = "class CTest {\n  @ParameterizedTest\n  @MethodSource(\"cases\")\n  void each(int a) { }\n  @ParameterizedTest\n  @org.junit.jupiter.params.provider.MethodSource({\"more\", \"other\"})\n  void again(int a) { }\n  private static int[] cases() { return null; }\n  private static int[] more() { return null; }\n  private static int[] other() { return null; }\n  @SuppressWarnings(\"dead\")\n  private static int[] dead() { return null; }\n}\n";
    assert_unreferenced("java", "CTest.java", src, &["dead"]);
}

#[test]
fn unreferenced_roots_a_php_method_function_or_class_an_attribute_registers() {
    let src = "<?php\n#[AsCommand('x')]\nclass Cmd {\n  #[Route('/x')]\n  private function handler() { }\n  #[\\Override]\n  private function dead() { }\n}\n";
    assert_unreferenced("php", "C.php", src, &["dead"]);
}

// An injector constructs a decorated class by registration, so nothing need name it.
#[test]
fn unreferenced_roots_a_typescript_or_javascript_class_a_decorator_registers() {
    let src = "@injectable()\nclass Service { }\nclass Dead { }\n";
    assert_unreferenced("typescript", "s.ts", src, &["Dead"]);
    assert_unreferenced("javascript", "s.js", src, &["Dead"]);
}

// `#[test]` roots `checks` through a further attribute; `#[inline]` only annotates; an
// attribute on one item says nothing about the next.
#[test]
fn unreferenced_roots_a_rust_item_an_attribute_registers() {
    let src = "#[test]\n#[allow(unused)]\nfn checks() { helper(); }\nfn helper() {}\n#[inline]\nfn dead() {}\n#[test]\nfn other() {}\nfn after() {}\n";
    assert_unreferenced("rust", "m.rs", src, &["dead", "after"]);
}

// `View#render` overrides `Base#render`; `View#dead` matches nothing in `Base`; `Ext`
// extends a class outside the corpus, so any of its methods may be an override.
#[test]
fn unreferenced_roots_a_ruby_method_its_base_class_plausibly_calls() {
    let src = "class Base\n  def run\n    render\n  end\n  def render\n  end\nend\nclass View < Base\n  private\n  def render\n    1\n  end\n  def dead\n  end\nend\nclass Ext < Outside::Thing\n  private\n  def hook\n  end\nend\n";
    assert_unreferenced("ruby", "v.rb", src, &["dead"]);
}

// A subclass or a class mixing a module in calls the ancestor's methods bare from another
// file, along the whole chain of bases. A file holding no descendant does not reach them.
#[test]
fn unreferenced_reads_a_ruby_call_into_an_ancestor_in_another_file() {
    let base = "class Base\n  private\n  def helper\n  end\n  def deep\n  end\n  def only_base\n  end\n  def unused\n  end\nend\nmodule Paths\n  private\n  def tmp_path\n  end\nend\n";
    let mid = "require_relative 'base'\nclass Mid < Base\n  def run\n    helper\n  end\nend\n";
    let leaf = "require_relative 'mid'\nrequire_relative 'base'\nclass Leaf < Mid\n  include Paths\n  def run\n    deep\n    tmp_path\n  end\nend\n";
    let other = "require_relative 'base'\nclass Other\n  def run\n    only_base\n  end\nend\n";
    assert_sites_in(
        "ruby",
        &[
            ("base.rb", base),
            ("mid.rb", mid),
            ("leaf.rb", leaf),
            ("other.rb", other),
        ],
        &[("base.rb", "only_base"), ("base.rb", "unused")],
    );
}

// A Python, C++, TypeScript, or JavaScript class body is no namespace, so its methods are
// never judged. A Java or PHP private method cannot override, so it is judged.
#[test]
fn unreferenced_leaves_a_subclass_method_alone_where_it_is_no_reachability_node() {
    assert_unreferenced(
        "python",
        "v.py",
        "class V(Base):\n    def render(self):\n        pass\n",
        &[],
    );
    assert_unreferenced(
        "cpp",
        "v.cpp",
        "class V : public Base {\n  void render() { }\n};\nint main() { V v; return 0; }\n",
        &[],
    );
    assert_unreferenced(
        "typescript",
        "v.ts",
        "export class V extends Base {\n  render(): void { }\n}\n",
        &[],
    );
    assert_unreferenced(
        "javascript",
        "v.js",
        "export class V extends Base {\n  render() { }\n}\n",
        &[],
    );
    assert_unreferenced(
        "java",
        "V.java",
        "public class V extends Base {\n  private void render() { }\n}\n",
        &["render"],
    );
    assert_unreferenced(
        "php",
        "V.php",
        "<?php\nclass V extends Base {\n  private function render() { }\n}\n",
        &["render"],
    );
}

// A forward reference names its type in a string. Only a bare quoted name is read.
#[test]
fn unreferenced_reads_a_python_quoted_annotation_as_a_reference() {
    let src = "class _Node:\n    pass\nclass _Dead:\n    pass\ndef run(o: \"_Node\") -> None:\n    pass\n";
    assert_unreferenced("python", "m.py", src, &["_Dead"]);
}

#[test]
fn unreferenced_reads_rust_pub_as_the_public_surface() {
    let src = "pub fn entry() -> i32 { used() }\nfn used() -> i32 { 1 }\nfn dead() -> i32 { 2 }\n";
    assert_unreferenced("rust", "m.rs", src, &["dead"]);
}

#[test]
fn unreferenced_reads_a_c_static_function_as_private() {
    let src = "int entry() { return used(); }\nstatic int used() { return 1; }\nstatic int dead() { return 2; }\n";
    assert_unreferenced("c", "m.c", src, &["dead"]);
}

// A macro body is text the grammar leaves unparsed, and a macro's uses cannot be traced, so
// every name in it is a reference: `work` and `done` live through `POST`, and `run` through
// a macro invoked inside another's body. A name inside a string or a comment is none.
#[test]
fn unreferenced_reads_the_names_in_a_c_macro_body() {
    let src = "static int work(int x) { return x; }\nstatic int done(int x) { return x; }\nstatic int run(void) { return 0; }\nstatic int quoted(void) { return 0; }\nstatic int noted(void) { return 0; }\n#define POST(x) do { work(x); done(x); } while (0)\n#define IMPL(f) int bench_##f(void) { return f(); }\n#define ALL IMPL(run)\n#define NAME \"quoted\" /* noted */\nint entry(void) { return 1; }\n";
    assert_unreferenced_c_family(src, &["quoted", "noted"]);
}

// A field or member a macro body reads after `->` or `.` names no function.
#[test]
fn unreferenced_does_not_read_a_member_in_a_c_macro_body_as_a_call() {
    let src = "static int count(void) { return 0; }\nstatic int size(void) { return 0; }\n#define COUNT(p) ((p)->count)\n#define SIZE(v) ((v).size)\nint entry(void) { return 1; }\n";
    assert_unreferenced_c_family(src, &["count", "size"]);
}

#[test]
fn unreferenced_reads_a_cpp_static_function_as_private() {
    let src = "int entry() { return 1; }\nstatic int dead() { return 2; }\n";
    assert_unreferenced("cpp", "m.cpp", src, &["dead"]);
}

// An anonymous namespace's members are private to their file, and the namespace around it
// calls them bare.
#[test]
fn unreferenced_reads_a_cpp_anonymous_namespace_member_as_private() {
    let src = "namespace N { namespace { int helper() { return 1; } int dead() { return 2; } } int entry() { return helper(); } }\n";
    assert_unreferenced("cpp", "m.cpp", src, &["dead"]);
}

// A namespace reopened later in its file calls the members of its first part bare, and a
// qualified name reaches them from outside it.
#[test]
fn unreferenced_follows_a_cpp_namespace_across_its_parts_in_one_file() {
    let src = "namespace N { static int helper() { return 1; } static int other() { return 2; } static int dead() { return 3; } }\nnamespace N { int entry() { return helper(); } }\nint top() { return N::other(); }\n";
    assert_unreferenced("cpp", "m.cpp", src, &["dead"]);
}

// A type in an anonymous namespace is judged as a C type is: `E::which()` names it in a
// qualifier, which reads as no reference.
#[test]
fn unreferenced_leaves_a_cpp_anonymous_namespace_type_alone() {
    let src = "namespace { struct E { static int which() { return 1; } }; }\nint entry() { return E::which(); }\n";
    assert_unreferenced("cpp", "m.cpp", src, &[]);
}

// `std::size` names `std`'s `size`, so a file's own `size` beside it goes unused.
#[test]
fn unreferenced_reads_a_std_qualified_call_as_no_use_of_a_same_named_function() {
    let src = "static int size(int x) { return x; }\nint u(int v) { return std::size(v); }\n";
    assert_unreferenced("cpp", "m.cpp", src, &["size"]);
}

// A qualified name names a namespace's member, never the local its own initializer declares.
#[test]
fn unreferenced_follows_a_cpp_qualified_name_past_a_same_named_local() {
    let src = "namespace N { namespace { int helper() { return 1; } } int entry() { int helper = N::helper(); return helper; } }\n";
    assert_unreferenced("cpp", "m.cpp", src, &[]);
}

// `::duckdb::Suggest` names the namespace's function, never the same-named method around
// the call.
#[test]
fn unreferenced_follows_a_cpp_qualified_call_past_a_same_named_method() {
    let src = "namespace duckdb {\nstatic int Suggest(int c) { return c; }\nstruct Provider {\n    int Suggest() { return ::duckdb::Suggest(1); }\n};\n}\n";
    assert_unreferenced("cpp", "m.cpp", src, &[]);
}

// A header's `using namespace X;` holds in the file including it, so a bare call there
// reaches the file's own internal member of `X`, never the same-named one in `Y`.
#[test]
fn unreferenced_reads_a_header_using_directive_in_its_includers() {
    let header = "void run();\nstruct Foo { void m(); };\nnamespace X { void decl_only(); }\nusing namespace X;\n";
    let main = "#include \"hdr.hpp\"\nint main() { run(); Foo f; f.m(); return 0; }\n";
    let dead = "namespace Y { static int helper() { return 2; } }";
    for helper in [
        "namespace X { static int helper() { return 1; } }",
        "namespace X { namespace { int helper() { return 1; } } }",
    ] {
        for (caller, other) in [
            ("void run() { helper(); }", "void Foo::m() {}"),
            ("void Foo::m() { helper(); }", "void run() {}"),
        ] {
            let impl_src = format!("#include \"hdr.hpp\"\n{helper}\n{dead}\n{caller}\n{other}\n");
            let found = unreferenced(&[
                ("cpp", "hdr.hpp", header),
                ("cpp", "impl.cpp", &impl_src),
                ("cpp", "main.cpp", main),
            ]);
            let lines: Vec<(&str, usize)> = found
                .iter()
                .map(|f| (f.locations[0].file.as_str(), f.locations[0].line))
                .collect();
            assert_eq!(lines, [("impl.cpp", 3)], "{impl_src}");
        }
    }
}

// A `#if` the parse cannot balance ends `namespace N` before `S::run`, so lookup from there
// misses `helper`; an internal definition its own file could be calling stays reached.
#[test]
fn unreferenced_keeps_an_internal_cpp_definition_a_broken_parse_hides() {
    let src = "namespace N {\nnamespace { void helper() {} }\nstruct S { S(); void run(); };\nS::S() {\n    if( on ) {\n        CATCH_TRY { f(); }\n        CATCH_CATCH_ALL { g(); }\n    }\n}\nvoid S::run() { helper(); }\n}\n";
    assert_unreferenced("cpp", "m.cpp", src, &[]);
}

// A C parse of a header sees none of its namespaces or classes, so a qualified C++ call
// can name what it defines.
#[test]
fn unreferenced_follows_a_qualified_cpp_call_into_a_header_parsed_as_c() {
    assert_sites(
        &[
            (
                "c",
                "le.h",
                "static inline int Load32(const void *p) { return 0; }\nstatic inline int dead(void) { return 1; }\n",
            ),
            (
                "cpp",
                "u.cpp",
                "#include \"le.h\"\nint use(const void *p) { return LittleEndian::Load32(p); }\n",
            ),
        ],
        &[("le.h", "dead")],
    );
}

// Each file calls every internal function it or `x.hpp` defines, through a scope C++ lookup
// misses or reads only in part, so none is dead.
#[test]
fn unreferenced_keeps_an_internal_cpp_function_lookup_cannot_place() {
    let helper = "namespace N { struct S {}; struct Foo { struct Impl; }; int f(); static inline int helper(int a) { return a; } }\n";
    let cases = [
        // A macro opens the namespace, or names it.
        (
            "#define BEGIN namespace N {\n#define END }\nBEGIN static inline int helper(int a) { return a; } END\n",
            "int use() { return N::helper(1); }\n",
        ),
        (
            "#define NS N\nnamespace NS { static inline int helper(int a) { return a; } }\n",
            "int use() { return N::helper(1); }\n",
        ),
        // A parse error leaves a function passed as a value looking like a local.
        (
            "static int helper(int a) { return a; }\nint reg(int (*)(int));\n",
            "TEMPLATE_CASE(\"name\", float) {\n    CHECK( reg(helper) == 1 && reg(&helper) == 2 );\n}\n",
        ),
        // A method or a field shares the function's name.
        (
            helper,
            "struct P { int helper() { return N::helper(1); } };\n",
        ),
        (
            helper,
            "namespace N { struct P { int helper; int g() { return N::helper(1); } }; }\n",
        ),
        (
            helper,
            "namespace d = N;\nstruct P { int helper() { return d::helper(1); } };\n",
        ),
        (
            "static inline int helper(int a) { return a; }\n",
            "struct P { int helper() { return ::helper(1); } };\n",
        ),
        // Only the argument's type names the namespace, inside a member function.
        (
            "namespace N { struct S {}; static inline int helper(S s) { return 1; } }\n",
            "struct R { int go(N::S s) { return helper(s); } };\n",
        ),
        (
            helper,
            "struct N::Foo::Impl { int run() { return helper(1); } };\n",
        ),
        (
            helper,
            "int N::f() { struct L { int m() { return helper(1); } }; return 0; }\n",
        ),
        (
            helper,
            "namespace d = N;\nusing namespace d;\nint use() { return helper(1); }\n",
        ),
        (
            "namespace N { static inline int f() { return 1; } static inline int g() { return 1; } }\n",
            "using N::f, N::g;\nint use() { return f() + g(); }\n",
        ),
        (
            "namespace A { inline namespace v1 { int ext(int); } }\n",
            "namespace A { namespace v1 { static int helper() { return 1; } } }\nint use() { return A::helper(); }\n",
        ),
        (
            "",
            "namespace A::inline v1 { static int helper() { return 1; } }\nint use() { return A::helper(); }\n",
        ),
    ];
    for (header, source) in cases {
        let source = format!("#include \"x.hpp\"\n{source}");
        assert_sites(&[("cpp", "x.hpp", header), ("cpp", "u.cpp", &source)], &[]);
    }
    let included_in_namespace =
        "namespace N {\n#include \"x.hpp\"\n}\nint use() { return N::helper(1); }\n";
    let bare = "static inline int helper(int a) { return a; }\n";
    assert_sites(
        &[
            ("cpp", "x.hpp", bare),
            ("cpp", "u.cpp", included_in_namespace),
        ],
        &[],
    );
}

// `Parser` is a class in `a.cpp`, whatever namespace another file gives the name.
#[test]
fn unreferenced_reads_an_anonymous_cpp_class_past_a_namespace_of_its_name() {
    assert_sites_in(
        "cpp",
        &[
            (
                "a.cpp",
                "namespace { struct Parser { void run(); }; void Parser::run() {} }\nvoid go() { Parser p; p.run(); }\n",
            ),
            ("b.cpp", "namespace Parser { int z() { return 1; } }\n"),
        ],
        &[],
    );
}

// The C++ function of the qualified name does not stand in for the header's own, which the C
// parse records without its namespace.
#[test]
fn unreferenced_keeps_a_c_parsed_definition_beside_a_cpp_one_of_its_name() {
    assert_sites(
        &[
            (
                "c",
                "x.h",
                "static inline int Load(const void *p) { return 0; }\n",
            ),
            (
                "cpp",
                "y.cpp",
                "#include \"x.h\"\nnamespace N { int Load(int a) { return a; } }\n",
            ),
            (
                "cpp",
                "u.cpp",
                "#include \"x.h\"\nint use(const void *p) { return N::Load(p); }\n",
            ),
        ],
        &[],
    );
}

#[test]
fn unreferenced_reads_a_ruby_private_method_as_private() {
    let src = "class C\n  def entry\n    used\n  end\n  private\n  def used\n    1\n  end\n  def dead\n    2\n  end\nend\n";
    assert_unreferenced("ruby", "m.rb", src, &["dead"]);
}

#[test]
fn unreferenced_reads_a_ruby_protected_method_as_private() {
    let src = "class C\n  def entry\n    helper\n  end\n  protected\n  def helper\n    1\n  end\n  def dead\n    2\n  end\nend\n";
    assert_unreferenced("ruby", "m.rb", src, &["dead"]);
}

#[test]
fn unreferenced_reads_a_java_private_method_as_private() {
    let src = "public class C {\n  public int e() { return used(); }\n  private int used() { return 1; }\n  private int dead() { return 2; }\n}\n";
    assert_unreferenced("java", "C.java", src, &["dead"]);
}

#[test]
fn unreferenced_reads_a_php_private_method_as_private() {
    let src = "<?php\nclass C {\n  public function e() { return $this->used(); }\n  private function used() { return 1; }\n  private function dead() { return 2; }\n}\n";
    assert_unreferenced("php", "C.php", src, &["dead"]);
}

// The `:package` linkage resolves `Helper` without an import.
#[test]
fn unreferenced_resolves_a_java_class_across_its_package() {
    assert_none(&unreferenced(&[
        (
            "java",
            "p/Main.java",
            "package p;\npublic class Main { int run() { return new Helper().work(); } }\n",
        ),
        (
            "java",
            "p/Helper.java",
            "package p;\nclass Helper { public int work() { return 1; } }\n",
        ),
    ]));
}

#[test]
fn unreferenced_flags_a_dead_package_private_java_class() {
    assert_sites_in(
        "java",
        &[
            (
                "p/Main.java",
                "package p;\npublic class Main { int run() { return 1; } }\n",
            ),
            (
                "p/Dead.java",
                "package p;\nclass Dead { public int work() { return 1; } }\n",
            ),
        ],
        &[("p/Dead.java", "Dead")],
    );
}

// The runtime calls `__init__` by name; only that exact name is the runtime's.
#[test]
fn unreferenced_roots_a_modules_init() {
    assert_unreferenced(
        "julia",
        "a.jl",
        "module M\nfunction __init__()\n    setup()\nend\nsetup() = 1\nend\n",
        &[],
    );
    assert_unreferenced(
        "julia",
        "ext.jl",
        "module FooExt\n__init__() = nothing\nend\n",
        &[],
    );
    assert_unreferenced("julia", "b.jl", "module M\ninit() = 1\nend\n", &["init"]);
}

const ENTRY_SRC: &str =
    "module M\nconnect() = serve()\nserve() = helper()\nhelper() = 1\ndead() = 2\nend\n";

// `connect` is called from outside the scanned roots, so nothing in the corpus reaches it;
// naming it a root reaches it and everything it reaches.
#[test]
fn unreferenced_roots_the_entry_points_a_config_names() {
    assert_unreferenced(
        "julia",
        "a.jl",
        ENTRY_SRC,
        &["connect", "serve", "helper", "dead"],
    );
    let toml = "[unreferenced]\nroots = [\"connect\"]\n";
    let config = Config::from_toml(toml, std::path::Path::new("c.toml"))
        .unwrap()
        .config;
    let flagged = unreferenced_with(&[("julia", "a.jl", ENTRY_SRC)], &config);
    let units: Vec<&str> = flagged
        .iter()
        .map(|f| f.locations[0].unit.as_str())
        .collect();
    assert_eq!(units, ["dead"]);
}

// `analyze` reads the names from `[unreferenced] roots`.
#[test]
fn unreferenced_reads_its_roots_from_the_config_through_analyze() {
    let dir = tempfile::TempDir::new().unwrap();
    std::fs::write(dir.path().join("a.jl"), ENTRY_SRC).unwrap();
    let cfg = dir.path().join("c.toml");
    std::fs::write(&cfg, "[unreferenced]\nroots = [\"connect\"]\n").unwrap();
    let req = deadhead_core::AnalyzeRequest {
        config: deadhead_core::ConfigChoice::Discover(deadhead_core::ConfigSources {
            global: None,
            toplevel: None,
            explicit: Some(cfg),
        }),
        ..deadhead_core::AnalyzeRequest {
            scripts: Some(LuaHost::builtin()),
            ..deadhead_core::AnalyzeRequest::new(vec![dir.path().to_owned()])
        }
    };
    let found = deadhead_core::analyze(&req, &deadhead_grammars::Registry::new())
        .unwrap()
        .findings;
    let dead: Vec<&str> = found
        .iter()
        .filter(|f| f.metric == "unreferenced")
        .map(|f| f.locations[0].unit.as_str())
        .collect();
    assert_eq!(dead, ["dead"]);
}

// `main` is the binary's entry point; a `main` nested in a function is not.
#[test]
fn unreferenced_roots_a_rust_main() {
    let src = "fn main() { run(); }\nfn run() {}\nfn dead() { fn main() {} }\n";
    assert_unreferenced("rust", "m.rs", src, &["dead"]);
}

// Comments, doc comments included, may sit among an item's attributes.
#[test]
fn unreferenced_roots_a_rust_test_with_comments_among_its_attributes() {
    let src = "#[test]\n#[allow(unused)] // why\nfn checks() {}\n#[bench]\n/// Times it.\nfn times() {}\n";
    assert_unreferenced("rust", "m.rs", src, &[]);
}

// A trait impl's associated type is consumed through the trait, never named bare.
#[test]
fn unreferenced_leaves_a_rust_associated_type_alone() {
    let src = "pub struct S;\nimpl Iterator for S {\n  type Item = u8;\n  fn next(&mut self) -> Option<u8> { None }\n}\n";
    assert_unreferenced("rust", "m.rs", src, &[]);
}

// A const named only by a format string's placeholder is used.
#[test]
fn unreferenced_follows_a_rust_format_string_placeholder() {
    let src = "const ODD: &str = \"x\";\npub fn f() -> String { format!(\"{ODD}\") }\n";
    assert_unreferenced("rust", "m.rs", src, &[]);
}

// A named function expression is a scope, as a declaration is: what it declares inside stays
// local and reaches the file only through it. `forwardRef(function X(props, ref) { ... })`
// holds a whole component that way.
#[test]
fn unreferenced_keeps_a_function_expressions_locals_inside_it() {
    let ts = "const X = forwardRef(function X(props: P, ref: R) {\n  type Uncommon = 'a' | 'b';\n  \
              const common: Omit<P, Uncommon> = props;\n  \
              function helper(a: number) { return far(a) + common.n; }\n  \
              return wrap(() => helper(1));\n});\nfunction far(a: number) { return a; }\n\
              export function Outer() { return X; }\n";
    let found = sites(&[("typescript", "a.ts", ts)]);
    assert!(found.is_empty(), "{found:?}");
    let js = "const X = forwardRef(function X(props, ref) {\n  const common = props;\n  \
              function helper(a) { return far(a) + common.n; }\n  \
              return wrap(() => helper(1));\n});\nfunction far(a) { return a; }\n\
              export function Outer() { return X; }\n";
    let found = sites(&[("javascript", "a.js", js)]);
    assert!(found.is_empty(), "{found:?}");
}

// tree-sitter-typescript reads a tagged template's type argument, `styled.div<P>`...``, as
// two comparisons around a bare identifier. The identifier still names the type.
#[test]
fn unreferenced_reads_a_tagged_templates_type_argument_as_a_use() {
    let src = "interface P { a: number }\nexport const B = styled.div<P>`color: red;`;\n";
    for path in ["a.ts", "a.tsx"] {
        let found = sites(&[("typescript", path, src)]);
        assert!(found.is_empty(), "{path} {found:?}");
    }
}

// A bare name never reaches a Rust field, which is read only through `.`: a call to a
// function sharing a field's name binds the function.
#[test]
fn unreferenced_never_binds_a_bare_rust_name_to_a_field() {
    let src = "struct M { trigrams: u8 }\nfn trigrams(t: u8) -> u8 { t }\n\
               pub fn run(m: M) -> u8 { trigrams(m.trigrams) }\n";
    assert_unreferenced("rust", "m.rs", src, &[]);
}

// A C# method is private when marked so or left unmarked, and a type when `internal` or
// unmarked. The runtime calls `Main`, and an attribute hands its method to a framework;
// `[My]` names the class `MyAttribute`, which no reference spells.
#[test]
fn unreferenced_reads_a_private_csharp_declaration_as_a_definition() {
    let src = "public class Open {\n  void Dead() {}\n  void Used() {}\n  public void Run() { Used(); }\n\
               static void Main() {}\n  [Fact] void Registered() {}\n}\nclass Closed {}\n\
               internal class Kept {}\npublic class User { Kept k; }\nclass MyAttribute : Attribute {}\n";
    assert_unreferenced("csharp", "a.cs", src, &["Closed", "Dead"]);
}

// A type is used from any file of a namespace that sees it, and a partial class's private
// method from its other parts.
#[test]
fn a_csharp_type_is_used_across_its_namespace_and_a_partial_class_across_its_parts() {
    assert_sites_in(
        "csharp",
        &[
            ("Lib/Helper.cs", "namespace N;\nclass Helper {}\n"),
            (
                "App/User.cs",
                "namespace N;\npublic class User { Helper h; }\n",
            ),
            ("Other/Lonely.cs", "namespace M;\nclass Lonely {}\n"),
            (
                "a.cs",
                "namespace N;\npublic partial class P { private void Helper2() {} }\n",
            ),
            (
                "b.cs",
                "namespace N;\npublic partial class P { public void Run() { Helper2(); } }\n",
            ),
        ],
        &[("Other/Lonely.cs", "Lonely")],
    );
}

// A call reaches an extension method through a value, `x.Twice()`, never naming its class,
// so a class declaring one is a root.
#[test]
fn a_csharp_extension_class_is_reached_through_its_methods() {
    let src = "static class Ext {\n  public static int Twice(this int x) => x * 2;\n}\n\
               static class Plain {\n  public static int Twice(int x) => x * 2;\n}\n";
    assert_unreferenced("csharp", "a.cs", src, &["Plain"]);
}

// A top-level local function's name falls back to no type elsewhere, so a same-named type
// in a namespace nobody opens stays dead.
#[test]
fn a_csharp_local_function_hides_no_same_named_type() {
    assert_sites_in(
        "csharp",
        &[
            ("Program.cs", "Helper();\nvoid Helper() {}\n"),
            ("h.cs", "namespace Far;\nclass Helper { }\n"),
        ],
        &[("h.cs", "Helper")],
    );
}

// A file's own member blocks no type the file reads by the same name from a namespace a
// project file opens: the member is out of the reader's reach.
#[test]
fn a_csharp_own_member_leaves_a_same_named_type_to_the_fallback() {
    assert_sites_in(
        "csharp",
        &[
            (
                "a.cs",
                "namespace A;\npublic partial class P { public void Retry() {} }\n\
                 public class V { public object M() { return new Retry(); } }\n",
            ),
            ("b.cs", "namespace Lib;\nclass Retry { }\n"),
        ],
        &[],
    );
}

// A Swift type or top-level function is private to its module unless `public` or `open`,
// and a member unless anything but `private` or `fileprivate`. `@main` hands its type to
// the runtime, and an attribute such as `@objc` its declaration to a framework.
#[test]
fn unreferenced_reads_a_private_swift_declaration_as_a_definition() {
    let src = "public struct Open {\n  private func dead() {}\n  private func used() {}\n\
               public func run() { used() }\n  @objc private func registered() {}\n}\n\
               struct Closed {}\nstruct Kept {}\npublic struct User { let k: Kept }\n\
               @main struct App { static func main() {} }\n";
    assert_unreferenced("swift", "Sources/App/a.swift", src, &["Closed", "dead"]);
}

// A top-level declaration is used from any file of its module, and from a module importing
// it; a module that does not import it reaches nothing. A test target is a module too.
#[test]
fn a_swift_declaration_is_used_across_its_module_and_from_an_importer() {
    assert_sites_in(
        "swift",
        &[
            ("Sources/Core/a.swift", "func helper() {}\n"),
            ("Sources/Core/b.swift", "public func run() { helper() }\n"),
            (
                "Sources/Lib/H.swift",
                "struct Hidden {}\nstruct Unseen {}\n",
            ),
            (
                "Tests/LibTests/T.swift",
                "@testable import Lib\npublic func check() { _ = Hidden() }\n",
            ),
            ("Tests/LibTests/Helpers.swift", "func fixture() {}\n"),
            (
                "Sources/App/A.swift",
                "public func go() { _ = Unseen(); fixture() }\n",
            ),
        ],
        &[
            ("Sources/Lib/H.swift", "Unseen"),
            ("Tests/LibTests/Helpers.swift", "fixture"),
        ],
    );
}

// SwiftPM reads a manifest's `let package = Package(...)`, which nothing in the source names.
#[test]
fn a_swift_package_manifest_is_a_root() {
    let src = "import PackageDescription\nlet package = Package(name: \"Acme\")\nlet unused = 1\n";
    assert_unreferenced("swift", "Package.swift", src, &["unused"]);
}

// A `fileprivate` member, or a `private` one in an extension, is reached through a value from
// anywhere in its file, and a static one through an implicit member, `.make()`. A type calls
// a private member of its extension in the same file bare. A method named as an enum case is
// called bare beside it.
#[test]
fn a_swift_member_is_reached_through_a_value_in_its_file() {
    let src = "public func g(_ s: String) -> String { s.ind() }\n\
               public func h() -> Q { .make() }\n\
               extension String {\n  fileprivate func ind() -> String { self }\n  \
               fileprivate func gone() {}\n}\n\
               extension Q {\n  fileprivate static func make() -> Q { Q() }\n}\n\
               public struct M {\n  public func run() -> String { mime() }\n}\n\
               extension M {\n  private func mime() -> String { \"x\" }\n}\n\
               public enum K {\n  case snake\n  \
               public func apply(_ k: String) -> String { snake(k) }\n  \
               private func snake(_ k: String) -> String { k }\n}\n";
    assert_unreferenced("swift", "Sources/A/a.swift", src, &["gone"]);
}

// A `private` or `fileprivate` declaration, or a member of a `private` extension, never
// leaves its file, so another file's use of its name does not reach it. A member of a `private`
// type may satisfy one of its conformances, which no name shows.
#[test]
fn a_swift_file_private_declaration_is_used_only_in_its_file() {
    assert_sites_in(
        "swift",
        &[
            (
                "Sources/App/A.swift",
                "private func helper() {}\nprivate enum Keys {}\n\
                 extension String {\n  fileprivate func trimmed() -> String { self }\n}\n\
                 public func run() { helper(); _ = Keys.self; _ = \"\".trimmed() }\n",
            ),
            (
                "Sources/App/B.swift",
                "private func helper() {}\nprivate enum Keys {}\n\
                 extension String {\n  fileprivate func trimmed() -> String { self }\n}\n\
                 public struct P {}\nprivate extension P {\n  func unused() {}\n}\n\
                 public func show() { print(Shown()) }\n\
                 private struct Shown: CustomStringConvertible {\n  var description: String { \"\" }\n}\n",
            ),
        ],
        &[
            ("Sources/App/B.swift", "helper"),
            ("Sources/App/B.swift", "Keys"),
            ("Sources/App/B.swift", "trimmed"),
            ("Sources/App/B.swift", "unused"),
        ],
    );
}

// A plain `import` reaches another module's `public` declarations; `@testable` its internal
// ones too. A package target sees no file outside the package layout.
#[test]
fn a_swift_import_reaches_internal_declarations_only_when_testable() {
    assert_sites_in(
        "swift",
        &[
            (
                "Sources/Lib/L.swift",
                "func helper() {}\nfunc tested() {}\n",
            ),
            (
                "Sources/App/A.swift",
                "import Lib\npublic func run() { helper() }\n",
            ),
            ("Sources/App/H.swift", "func helper() {}\n"),
            (
                "Tests/LibTests/T.swift",
                "@testable import Lib\npublic func check() { tested() }\n",
            ),
            ("Example/E.swift", "func shared() {}\n"),
            ("Sources/App/S.swift", "public func go() { shared() }\n"),
        ],
        &[
            ("Sources/Lib/L.swift", "helper"),
            ("Example/E.swift", "shared"),
        ],
    );
}

// XCTest finds a test case class at run time, and Codable synthesis reads a type's
// `CodingKeys` by name, so neither needs a reference.
#[test]
fn a_swift_test_case_and_coding_keys_are_roots() {
    assert_unreferenced(
        "swift",
        "Tests/AppTests/FooTests.swift",
        "import XCTest\nfinal class FooTests: XCTestCase {\n  func testA() {}\n}\n\
         class SlowTests: BaseTestCase {}\n\
         public struct User: Codable {\n  public let fullName: String\n  \
         private enum CodingKeys: String, CodingKey { case fullName = \"full_name\" }\n}\n\
         struct Unused {}\n",
        &["Unused"],
    );
}

// A `private` type's conformance may be declared in one extension and satisfied in a
// `fileprivate` one, whose members then stay public.
#[test]
fn a_swift_private_types_extension_may_satisfy_its_conformance() {
    assert_unreferenced(
        "swift",
        "Sources/App/B.swift",
        "protocol Greeter { func greet() -> String }\n\
         private struct Other: Greeter {}\n\
         fileprivate extension Other {\n  func greet() -> String { \"y\" }\n}\n\
         public func make() -> Greeter { Other() }\n\
         public struct Open {}\nprivate extension Open {\n  func unused() {}\n}\n",
        &["unused"],
    );
}

// A `defp` is private to its module: unused, it is dead, while a `def` is public. Each clause
// of a function is a definition, and calling the name reaches every clause. A `@spec` names
// the function without calling it.
#[test]
fn unreferenced_reads_an_elixir_defp_as_a_private_definition() {
    let src = "defmodule A do\n  @spec dead(integer) :: integer\n  defp dead(x), do: x\n\
               defp used(0), do: 0\n  defp used(n), do: n\n  def run(x), do: used(x)\nend\n";
    assert_unreferenced("elixir", "lib/a.ex", src, &["dead"]);
}

// `plug :name` calls the module's own function `name`, so the atom reaches it.
#[test]
fn an_elixir_atom_argument_reaches_a_function_of_its_name() {
    let src = "defmodule A do\n  plug :kept\n  defp kept(conn, _), do: conn\n\
               defp dead(conn, _), do: conn\nend\n";
    assert_unreferenced("elixir", "lib/a.ex", src, &["dead"]);
}
