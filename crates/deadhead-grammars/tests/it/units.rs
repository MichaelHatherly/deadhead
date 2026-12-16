use crate::support::indexer;

use std::path::Path;

use deadhead_core::{FileView, GrammarSource, LanguageProfile};
use deadhead_grammars::Registry;
use indexer::{Indexer, each_fixture};

fn profile<'r>(registry: &'r Registry, name: &str) -> &'r LanguageProfile {
    registry.language(name).unwrap()
}

/// The names of every unit in `source`.
fn names(registry: &Registry, lang: &str, source: &str) -> Vec<String> {
    let (flat, index) = Indexer::new(profile(registry, lang)).index(source);
    let view = FileView::new(&flat, &index, source);
    index
        .units()
        .iter()
        .map(|u| view.unit_name(u).to_owned())
        .collect()
}

/// Asserts each `(language, source, name)` case's one unit is named `name`.
#[track_caller]
fn assert_names(cases: &[(&str, &str, &str)]) {
    let registry = Registry::new();
    for &(lang, src, want) in cases {
        assert_eq!(names(&registry, lang, src), [want], "{lang}: {src}");
    }
}

#[test]
fn units_are_named_by_their_defining_name_across_languages() {
    assert_names(&[
        // Go: a method's receiver variable precedes its name in the lexical scan.
        ("go", "func (r *T) Foo() {}\n", "Foo"),
        ("go", "func Bar(x int) {}\n", "Bar"),
        // Java: a leading annotation precedes the method or constructor name.
        (
            "java",
            "class C { @Deprecated public int foo(int x) { return 0; } }\n",
            "foo",
        ),
        ("java", "class C { @Deprecated public C() {} }\n", "C"),
        // C: a return-type token or storage-class macro precedes the name, found through a
        // pointer-return wrapper.
        ("c", "void f(int x) {}\n", "f"),
        ("c", "char *g(void) { return 0; }\n", "g"),
        (
            "c",
            "REDIS_STATIC void _quicklistInsert(int x) {}\n",
            "_quicklistInsert",
        ),
        // C++: a member, a qualified method, a destructor and an operator.
        ("cpp", "struct S { void m() {} };\n", "m"),
        ("cpp", "int Foo::bar(int x) { return x; }\n", "bar"),
        ("cpp", "struct S { ~S() {} };\n", "~S"),
        (
            "cpp",
            "struct S { bool operator==(int x) { return true; } };\n",
            "operator==",
        ),
        // PHP: a leading attribute precedes the method or function name.
        (
            "php",
            "<?php class C { #[Attr(1)] public static function pAttr($x) {} }\n",
            "pAttr",
        ),
        ("php", "<?php #[Attr] function f($x) {}\n", "f"),
    ]);
}

#[test]
fn a_julia_functor_is_named_by_the_type_it_makes_callable() {
    assert_names(&[
        // Julia: a functor definition names the type it makes callable, not the instance
        // variable the lexical scan reaches first.
        ("julia", "function (o::Foo)(a, b, c)\n    a\nend\n", "Foo"),
        ("julia", "(o::Foo)(a) = a\n", "Foo"),
        ("julia", "function (::Foo)(a)\n    a\nend\n", "Foo"),
        (
            "julia",
            "function (o::Foo{T})(a) where T\n    a\nend\n",
            "Foo",
        ),
    ]);
}

#[test]
fn an_operator_method_is_named_by_its_operator() {
    assert_names(&[
        // Julia and Ruby: an operator method names the operator, not its first parameter.
        ("julia", "function +(a, b)\n    a\nend\n", "+"),
        ("julia", "|(a::Int, b::Int) = a\n", "|"),
        ("julia", "Base.:*(a, b) = a\n", "*"),
        ("julia", "Base.:(==)(a, b) = a\n", "=="),
        ("julia", "function (+)(a, b)\n    a\nend\n", "+"),
        (
            "julia",
            "function ==(a::X, b::X)::Bool where X\n    a\nend\n",
            "==",
        ),
        ("julia", "function Base.:(<)(a, b)\n    a\nend\n", "<"),
        ("ruby", "def ==(other)\n  true\nend\n", "=="),
        ("ruby", "def [](i)\n  i\nend\n", "[]"),
        ("ruby", "def self.+(o)\n  o\nend\n", "+"),
        ("ruby", "def x=(v)\n  v\nend\n", "x="),
        ("ruby", "def size(v)\n  v\nend\n", "size"),
    ]);
}

#[test]
fn a_javascript_unit_bound_to_a_name_takes_it_from_its_binder() {
    assert_names(&[
        // JS/TS: a named function or method names directly; an arrow or function
        // expression bound to a name takes it from its binder.
        ("javascript", "function g(x) {}\n", "g"),
        ("javascript", "class C { foo() {} }\n", "foo"),
        ("javascript", "const f = key => key.toLowerCase();\n", "f"),
        ("typescript", "const f = (key: string) => key;\n", "f"),
        (
            "javascript",
            "const f = function (key) { return key; };\n",
            "f",
        ),
        (
            "typescript",
            "const f = function (key: string) { return key; };\n",
            "f",
        ),
    ]);
}

// Lua wraps each side of an assignment in a list, so a function bound by `local f =` or
// `M.f =` sits two levels below the statement naming it.
#[test]
fn a_lua_unit_takes_its_last_name_component_or_its_binder() {
    assert_names(&[
        ("lua", "function f(x) end\n", "f"),
        ("lua", "local function f(x) end\n", "f"),
        ("lua", "function M.f(x) end\n", "f"),
        ("lua", "function M.sub:f(x) end\n", "f"),
        ("lua", "local f = function(x) end\n", "f"),
        ("lua", "local f <const> = function(x) end\n", "f"),
        ("lua", "M.f = function(x) end\n", "f"),
        ("lua", "local t = { f = function(x) end }\n", "f"),
    ]);
}

// A Zig test is a unit, named by its string or by the declaration it names.
#[test]
fn a_zig_unit_takes_its_name_and_a_test_its_description() {
    assert_names(&[
        ("zig", "fn f(x: i32) void { _ = x; }\n", "f"),
        ("zig", "pub fn f(x: i32) void { _ = x; }\n", "f"),
        (
            "zig",
            "const S = struct {\n    fn f(self: S) void { _ = self; }\n};\n",
            "f",
        ),
        (
            "zig",
            "test \"adds two\" {\n    try std.testing.expect(true);\n}\n",
            "\"adds two\"",
        ),
        (
            "zig",
            "test \"reads \\\"a\\\"\" {\n    try std.testing.expect(true);\n}\n",
            "\"reads \\\"a\\\"\"",
        ),
        (
            "zig",
            "test add {\n    try std.testing.expect(true);\n}\n",
            "add",
        ),
    ]);
}

#[test]
fn an_anonymous_callback_takes_no_name_from_its_body() {
    assert_names(&[
        // An anonymous arrow callback is labelled by the first name the scan reaches, its
        // parameter.
        ("javascript", "arr.map(key => key.x);\n", "key"),
        // A name never comes from the body, where every identifier is a use.
        (
            "typescript",
            "onFrame(() => {\n    if (!box.current) { return; }\n    draw(box.current);\n});\n",
            "",
        ),
        ("javascript", "onFrame(function () { draw(box); });\n", ""),
    ]);
}

// A closure a function returns binds no name, though it is the one statement of the body.
#[test]
fn a_returned_closure_takes_no_name_from_the_function_returning_it() {
    let registry = Registry::new();
    for (lang, src) in [
        (
            "typescript",
            "function make(seed: number) {\n  return () => seed;\n}\n",
        ),
        (
            "lua",
            "local function make(seed)\n  return function() return seed end\nend\n",
        ),
    ] {
        assert_eq!(names(&registry, lang, src), ["make", ""], "{lang}");
    }
}

#[test]
fn top_level_code_is_named_by_a_definition_in_it_never_by_a_call() {
    let registry = Registry::new();
    let src = "@testset \"t\" begin\n    g = (x...) -> +(x...)\n    (l::L1)(x) = x\nend\n";
    assert_eq!(names(&registry, "julia", src), ["L1", "L1"]);
}

#[test]
fn def_name_captures_are_keyed_by_the_node_holding_them() {
    let registry = Registry::new();
    let src = "const f = key => key;\nconst g = (a, b) => a + b;\n";
    let (flat, index) = Indexer::new(profile(&registry, "javascript")).index(src);
    let view = FileView::new(&flat, &index, src);
    let units = index.units();
    assert_eq!(names(&registry, "javascript", src), ["f", "g"]);
    // One entry per binder, keyed by the binder rather than the file, so two arrows declared
    // side by side do not resolve to each other's name.
    let binders: Vec<_> = units
        .iter()
        .map(|u| flat.parent(u.node()).unwrap())
        .collect();
    assert_ne!(binders[0], binders[1]);
    let held: Vec<_> = units
        .iter()
        .map(|u| flat.text(view.binder_name(u.node()).unwrap(), src))
        .collect();
    assert_eq!(held, ["f", "g"]);

    // A language whose query tags no `@def_name` is named by the lexical scan alone.
    let bash = "f() {\n  echo 1\n}\n";
    let (flat, index) = Indexer::new(profile(&registry, "bash")).index(bash);
    let view = FileView::new(&flat, &index, bash);
    assert!(view.binder_name(index.units()[0].node()).is_none());
    assert_eq!(names(&registry, "bash", bash), ["f"]);
}

#[test]
fn own_nodes_partition_every_fixture_into_its_units() {
    // Every node under a callable unit's root is that unit's own node or the own node of
    // exactly one callable nested in it, so no metric counts a node twice or drops one.
    each_fixture(assert_own_nodes_partition);
}

/// Asserts each node under a callable unit of the file at `path` is the own node of exactly
/// one callable.
fn assert_own_nodes_partition(indexer: &mut Indexer, path: &Path) {
    let source = std::fs::read_to_string(path).unwrap();
    let (flat, index) = indexer.index(&source);
    let view = FileView::new(&flat, &index, &source);
    let callables: Vec<_> = index
        .units()
        .iter()
        .filter(|u| view.is_callable(u))
        .collect();
    let mut owner = vec![0usize; flat.node_count()];
    for u in &callables {
        for n in view.own_nodes(u.node()) {
            owner[n.index()] += 1;
        }
    }
    for u in &callables {
        for n in flat.descendants(u.node()) {
            assert_eq!(owner[n.index()], 1, "{}", path.display());
        }
    }
}

// A C# property or indexer with code in its accessors is one unit, named by the property;
// an operator is named by its operator.
#[test]
fn a_csharp_unit_takes_its_declared_name() {
    assert_names(&[
        (
            "csharp",
            "class K { [Fact] public int F() { return 1; } }\n",
            "F",
        ),
        ("csharp", "class K { public K(int n) { } }\n", "K"),
        (
            "csharp",
            "class K { int v; public int P { get { return v; } set { v = value; } } }\n",
            "P",
        ),
        ("csharp", "class K { int v; public int Q => v * 2; }\n", "Q"),
        (
            "csharp",
            "class K { public static K operator +(K a, K b) => a; }\n",
            "+",
        ),
        (
            "csharp",
            "class K { public int this[int i] => i; }\n",
            "this",
        ),
    ]);
}

// A C# local function is a unit of its own, beside the method holding it.
#[test]
fn a_csharp_local_function_is_a_unit_of_its_own() {
    let registry = Registry::new();
    let src = "class K { void F() { int Local(int w) => w * 2; } }\n";
    assert_eq!(names(&registry, "csharp", src), ["F", "Local"]);
}

// A Swift computed property, or one with observers, is one unit named by the property; an
// initializer, subscript or deinitializer by its keyword and an operator by its symbol.
#[test]
fn a_swift_unit_takes_its_declared_name() {
    assert_names(&[
        ("swift", "struct K { @objc func f() -> Int { 1 } }\n", "f"),
        ("swift", "struct K { init(n: Int) { } }\n", "init"),
        (
            "swift",
            "struct K { var v = 0\n var p: Int { get { v } set { v = newValue } } }\n",
            "p",
        ),
        (
            "swift",
            "struct K { var v = 0\n var q: Int { v * 2 } }\n",
            "q",
        ),
        (
            "swift",
            "struct K { var v = 0 { didSet { print(v) } } }\n",
            "v",
        ),
        (
            "swift",
            "struct K { static func + (a: K, b: K) -> K { a } }\n",
            "+",
        ),
        (
            "swift",
            "struct K { subscript(i: Int) -> Int { i } }\n",
            "subscript",
        ),
        ("swift", "class K { deinit { } }\n", "deinit"),
    ]);
}

// A Swift local function is a unit of its own, beside the function holding it.
#[test]
fn a_swift_local_function_is_a_unit_of_its_own() {
    let registry = Registry::new();
    let src = "struct K { func f() { func local(_ w: Int) -> Int { w * 2 } } }\n";
    assert_eq!(names(&registry, "swift", src), ["f", "local"]);
}

// Elixir writes a definition as a call to `def`, so the first identifier is `def` itself:
// the unit is named by the head the call defines, with or without a guard or parentheses.
#[test]
fn an_elixir_unit_takes_its_head_name() {
    assert_names(&[
        ("elixir", "def f(x) do\n  x\nend\n", "f"),
        ("elixir", "defp f(x), do: x\n", "f"),
        ("elixir", "def f(x) when x > 0, do: x\n", "f"),
        ("elixir", "def f do\n  1\nend\n", "f"),
        ("elixir", "defmacro m(ast), do: ast\n", "m"),
        ("elixir", "def valid?(x), do: x\n", "valid?"),
    ]);
}

// Each clause of a function is a unit of its own. A module and an anonymous function are
// none: a `fn` is part of the function holding it.
#[test]
fn each_elixir_function_clause_is_a_unit_and_a_module_none() {
    let registry = Registry::new();
    let src = "defmodule A.B do\n  def f(0), do: 1\n  def f(n) do\n    Enum.map([n], fn x -> x end)\n  end\nend\n";
    assert_eq!(names(&registry, "elixir", src), ["f", "f"]);
}
