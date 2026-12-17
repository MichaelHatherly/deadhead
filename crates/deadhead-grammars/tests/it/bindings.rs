use crate::support;
use crate::support::indexer;

use deadhead_core::{FlatTree, GrammarSource, LanguageProfile, NodeId, QueryIndex, ScopesQuery};
use deadhead_grammars::Registry;
use deadhead_testkit::tree::{Site, site};
use indexer::Indexer;
use support::fixtures;

fn index(profile: &LanguageProfile, source: &str) -> (FlatTree, QueryIndex) {
    Indexer::new(profile).index(source)
}

fn pairs(flat: &FlatTree, pairs: &[(NodeId, NodeId)], source: &str) -> Vec<(Site, Site)> {
    pairs
        .iter()
        .map(|&(r, d)| (site(flat, r, source), site(flat, d, source)))
        .collect()
}

fn helper(ref_line: usize, def_line: usize) -> (Site, Site) {
    (
        ("helper".to_owned(), ref_line),
        ("helper".to_owned(), def_line),
    )
}

/// The `(reference, definition)` sites of each binding in `src`, read as `lang`.
fn bindings(lang: &str, src: &str) -> Vec<(Site, Site)> {
    let (flat, i) = index(Registry::new().language(lang).unwrap(), src);
    pairs(&flat, i.bindings(), src)
}

/// The binding of `name` on line `r` to its definition on line `d`.
fn bind(name: &str, r: usize, d: usize) -> (Site, Site) {
    ((name.to_owned(), r), (name.to_owned(), d))
}

/// Asserts `src` holds each `(name, reference line, definition line)` binding of `present`
/// and none of `absent`.
#[track_caller]
fn assert_binds(
    lang: &str,
    src: &str,
    present: &[(&str, usize, usize)],
    absent: &[(&str, usize, usize)],
) {
    let found = bindings(lang, src);
    for &(name, r, d) in present {
        assert!(
            found.contains(&bind(name, r, d)),
            "{name} {r} {d} in {found:?}"
        );
    }
    for &(name, r, d) in absent {
        assert!(
            !found.contains(&bind(name, r, d)),
            "{name} {r} {d} not in {found:?}"
        );
    }
}

/// Asserts the bindings in `src` of the names `expected` lists are `expected`, in order.
#[track_caller]
fn assert_bindings_of(lang: &str, src: &str, expected: &[(&str, usize, usize)]) {
    let found: Vec<_> = bindings(lang, src)
        .into_iter()
        .filter(|((n, _), _)| expected.iter().any(|&(name, _, _)| name == n))
        .collect();
    let want: Vec<_> = expected.iter().map(|&(n, r, d)| bind(n, r, d)).collect();
    assert_eq!(found, want, "{src}");
}

const LANGUAGE_BINDING_CASES: [(&str, &str, usize, usize); 14] = [
    (
        "bash",
        "helper() {\n  echo $1\n}\nf() {\n  helper $1\n}\n",
        5,
        1,
    ),
    (
        "c",
        "int helper(int x) { return x + 1; }\nint f(int a) { return helper(a); }\n",
        2,
        1,
    ),
    (
        "cpp",
        "int helper(int x) { return x + 1; }\nint f(int a) { return helper(a); }\n",
        2,
        1,
    ),
    (
        "go",
        "package m\nfunc helper(x int) int { return x + 1 }\nfunc f(a int) int { return helper(a) }\n",
        3,
        2,
    ),
    (
        "java",
        "class C {\n  int helper(int x) { return x + 1; }\n  int f(int a) { return helper(a); }\n}\n",
        3,
        2,
    ),
    (
        "javascript",
        "function helper(x) { return x + 1; }\nfunction f(a) { return helper(a); }\n",
        2,
        1,
    ),
    (
        "php",
        "<?php\nfunction helper($x) { return $x + 1; }\nfunction f($a) { return helper($a); }\n",
        3,
        2,
    ),
    (
        "python",
        "def helper(x):\n    return x + 1\ndef f(a):\n    return helper(a)\n",
        4,
        1,
    ),
    (
        "ruby",
        "def helper(x)\n  x + 1\nend\ndef f(a)\n  helper(a)\nend\n",
        5,
        1,
    ),
    (
        "rust",
        "fn helper(x: i32) -> i32 { x + 1 }\nfn f(a: i32) -> i32 { helper(a) }\n",
        2,
        1,
    ),
    (
        "typescript",
        "function helper(x: number): number { return x + 1; }\nfunction f(a: number): number { return helper(a); }\n",
        2,
        1,
    ),
    (
        "zig",
        "fn helper(x: i32) i32 {\n    return x + 1;\n}\nfn f(a: i32) i32 {\n    return helper(a);\n}\n",
        5,
        1,
    ),
    (
        "csharp",
        "class K {\n  int helper(int x) { return x + 1; }\n  int f(int a) { return helper(a); }\n}\n",
        3,
        2,
    ),
    (
        "swift",
        "struct K {\n  func helper(_ x: Int) -> Int { x + 1 }\n  func f(_ a: Int) -> Int { helper(a) }\n}\n",
        3,
        2,
    ),
];

#[test]
fn bindings_link_a_sibling_call_in_every_language() {
    let registry = Registry::new();
    for (lang, src, ref_line, def_line) in LANGUAGE_BINDING_CASES {
        let (flat, i) = index(registry.language(lang).unwrap(), src);
        let found = pairs(&flat, i.bindings(), src);
        assert!(
            found.contains(&helper(ref_line, def_line)),
            "{lang}: {found:?}"
        );
    }
}

#[test]
fn a_type_import_binds_into_imports_not_bindings_typescript() {
    let src =
        "import type { Shape } from \"./shape\";\nfunction area(s: Shape): number { return 0; }\n";
    let (flat, i) = index(Registry::new().language("typescript").unwrap(), src);
    let imports = pairs(&flat, i.imports(), src);
    assert_eq!(
        imports,
        [(("Shape".to_owned(), 2), ("Shape".to_owned(), 1))]
    );
    assert!(
        pairs(&flat, i.bindings(), src)
            .iter()
            .all(|(r, _)| r.0 != "Shape")
    );
}

#[test]
fn a_type_position_reads_the_type_namespace_first_typescript() {
    // An interface and a const share a name; the annotation binds to the interface, the
    // value use to the const.
    let src =
        "interface Point { x: number }\nconst Point = 1;\nfunction f(p: Point) { return Point; }\n";
    let (flat, i) = index(Registry::new().language("typescript").unwrap(), src);
    let found = pairs(&flat, i.bindings(), src);
    let point = |line| ("Point".to_owned(), line);
    assert!(found.contains(&(point(3), point(1))), "{found:?}");
    assert!(found.contains(&(point(3), point(2))), "{found:?}");
}

// A struct tag lives apart from the variables: `struct ctx` binds the struct even where a
// local `ctx` is in scope, and a bare `ctx` binds the local.
#[test]
fn a_struct_tag_and_a_same_named_local_bind_apart_c() {
    let src = "struct ctx { int v; };\nint f(void) {\n  struct ctx ctx = {0};\n\
               \x20 return sizeof(struct ctx) + ctx.v;\n}\n";
    for lang in ["c", "cpp"] {
        let found: Vec<_> = bindings(lang, src)
            .into_iter()
            .filter(|((name, _), _)| name == "ctx")
            .collect();
        assert_eq!(
            found,
            [bind("ctx", 3, 1), bind("ctx", 4, 1), bind("ctx", 4, 3)],
            "{lang}"
        );
    }
}

// A macro body may name a tag after `struct`, a C++ call may construct a class and `~Foo`
// names one, so each still reaches the type.
#[test]
fn a_macro_body_and_a_cpp_call_reach_a_struct_type() {
    let found = bindings("c", "struct q { int v; };\n#define SZ sizeof(struct q)\n");
    assert_eq!(
        found,
        [(("sizeof(struct q)".to_owned(), 2), ("q".to_owned(), 1))]
    );
    assert_binds(
        "cpp",
        "class Foo { public: int v; ~Foo(); };\nint g() { return Foo().v; }\nFoo::~Foo() {}\n",
        &[("Foo", 2, 1), ("Foo", 3, 1)],
        &[],
    );
}

// A C++ name reads the values and the types together, scope by scope outward, so a local
// hides a same-named class, a value beats a type in one scope, and a bare name or a
// constructor's name reaches a class.
#[test]
fn a_cpp_name_finds_the_nearest_value_or_type() {
    assert_binds(
        "cpp",
        "struct cb { int v; };\nint g() {\n  auto cb = [](int x) { return x; };\n  return cb(1);\n}\n",
        &[("cb", 4, 3)],
        &[("cb", 4, 1)],
    );
    for (src, def) in [
        (
            "int stat(int x) { return x; }\nstruct stat { int v; };\nint g() { return stat(1); }\n",
            1,
        ),
        (
            "struct stat { int v; };\nint stat(int x) { return x; }\nint g() { return stat(1); }\n",
            2,
        ),
    ] {
        assert_eq!(bindings("cpp", src), [bind("stat", 3, def)], "{src}");
    }
    assert_binds(
        "cpp",
        "class Foo { public: Foo(int); Foo(); };\nFoo::Foo(int) {}\nFoo::Foo() = default;\n\
         int n = sizeof(Foo) + alignof(Foo);\n",
        &[("Foo", 2, 1), ("Foo", 3, 1), ("Foo", 4, 1)],
        &[],
    );
}

// C++ lets only a class's constructor go without a type, so a typeless `TEST_CASE() {` outside
// a class is a macro invocation and binds no later `TEST_CASE("name")`.
#[test]
fn a_cpp_typeless_function_defines_a_name_only_as_a_constructor() {
    assert_binds(
        "cpp",
        "struct Foo {\n  Foo() {}\n  Foo make() { return Foo(); }\n};\n",
        &[("Foo", 3, 2)],
        &[],
    );
    assert_binds(
        "cpp",
        "TEST_CASE() {\n}\nint g() {\n  return TEST_CASE(1);\n}\n",
        &[],
        &[("TEST_CASE", 4, 1)],
    );
}

// A C bare name or call reads only the values, so it never reaches a struct tag.
#[test]
fn a_c_call_never_reaches_a_struct_tag() {
    assert_eq!(
        bindings(
            "c",
            "struct cb { int v; };\nint g(void) { return cb(1); }\n"
        ),
        []
    );
}

// Every function form is a scope: a local function it declares binds the calls inside it,
// and a file-level function of the same name binds the calls outside.
#[test]
fn every_function_form_scopes_its_locals_ecmascript() {
    let forms = [
        "const e = function () {",
        "const e = function named() {",
        "const e = function* () {",
        "function* e() {",
    ];
    for lang in ["javascript", "typescript"] {
        for open in forms {
            let src = format!(
                "{open}\n  function twin() {{ return 1; }}\n  return twin();\n}};\n\
                 function twin() {{ return 2; }}\nfunction f() {{ return twin(); }}\n"
            );
            let (flat, i) = index(Registry::new().language(lang).unwrap(), &src);
            let found = pairs(&flat, i.bindings(), &src);
            let twin = |r, d| (("twin".to_owned(), r), ("twin".to_owned(), d));
            assert!(found.contains(&twin(3, 2)), "{lang} `{open}`: {found:?}");
            assert!(found.contains(&twin(6, 5)), "{lang} `{open}`: {found:?}");
        }
    }
}

#[test]
fn a_generator_declaration_defines_its_name_ecmascript() {
    let src = "function* helper() { yield 1; }\nfunction f() { return helper(); }\n";
    for lang in ["javascript", "typescript"] {
        let (flat, i) = index(Registry::new().language(lang).unwrap(), src);
        let found = pairs(&flat, i.bindings(), src);
        assert!(found.contains(&helper(2, 1)), "{lang}: {found:?}");
    }
}

#[test]
fn every_scopes_query_compiles_against_the_binding_contract() {
    for profile in Registry::new().profiles() {
        if let Some(scopes) = profile.scopes.as_deref()
            && let Err(e) = ScopesQuery::new(&profile.language, scopes)
        {
            panic!("{}: {e}", profile.name);
        }
    }
}

#[test]
fn the_scopes_pass_runs_on_every_fixture() {
    for profile in Registry::new().profiles() {
        if profile.scopes.is_none() {
            continue;
        }
        let mut indexer = Indexer::new(profile);
        for file in fixtures(profile) {
            let source = std::fs::read_to_string(&file).unwrap();
            let (flat, i) = indexer.index(&source);
            let label = file.display();
            let caps = i.scope_captures();
            assert!(!caps.scopes().is_empty(), "{label}: scopes");
            assert!(!caps.references().is_empty(), "{label}: references");
            for &(r, d) in i.bindings().iter().chain(i.imports()) {
                assert!(
                    !caps.is_definition(r),
                    "{label}: a definition bound as a use"
                );
                assert!(caps.is_definition(d), "{label}: bound to a non-definition");
                assert_eq!(
                    flat.text(r, &source).trim(),
                    flat.text(d, &source).trim(),
                    "{label}: a reference binds to its own name"
                );
            }
            assert!(i.bindings().is_sorted(), "{label}: bindings sorted");
        }
    }
}

// A Rust field and a method may share a name: `self.name` binds the field and `self.name()`
// the method, and a bare `name` neither.
#[test]
fn a_rust_field_access_and_method_call_bind_apart() {
    assert_binds(
        "rust",
        "struct S { name: u8 }\nimpl S {\n    fn name(&self) -> u8 { self.name }\n    \
               fn twice(&self) -> u8 { self.name() * 2 }\n}\n",
        &[("name", 3, 1), ("name", 4, 3)],
        &[("name", 4, 1)],
    );
}

// A bare name never reaches a Rust method or associated const: only `self.name()` and a
// path `Self::name` do. Inside the impl a bare `name` reads the free function, and a nested
// `fn` in a method body is an ordinary item a bare name finds.
#[test]
fn a_rust_impl_item_is_reached_only_through_self_or_a_path() {
    let src = "fn name() -> u8 { 0 }\nstruct S;\nimpl S {\n    fn name(&self) -> u8 { name() }\n    \
               const K: u8 = 1;\n    fn twice(&self) -> u8 { self.name() + Self::name(self) + Self::K }\n    \
               fn nested(&self) -> u8 {\n        fn inner() -> u8 { 1 }\n        inner()\n    }\n}\n";
    let (flat, i) = index(Registry::new().language("rust").unwrap(), src);
    let found = pairs(&flat, i.bindings(), src);
    assert!(found.contains(&bind("name", 4, 1)), "{found:?}");
    assert!(!found.contains(&bind("name", 4, 4)), "{found:?}");
    assert!(found.contains(&bind("name", 6, 4)), "{found:?}");
    assert_eq!(
        found.iter().filter(|p| **p == bind("name", 6, 4)).count(),
        2,
        "{found:?}"
    );
    assert!(found.contains(&bind("K", 6, 5)), "{found:?}");
    assert!(found.contains(&bind("inner", 9, 8)), "{found:?}");
}

// A macro's arguments are loose tokens, read as they read outside one: the token after
// `self.` or a path's `::` reads the members, a bare token the values, where a local wins and
// a method never answers, and the token after another receiver's `.` is no use at all.
#[test]
fn a_rust_macro_reaches_a_method_only_through_self_or_a_path() {
    assert_bindings_of(
        "rust",
        "struct S { v: u32 }\nimpl S {\n    fn a(&self) -> bool {\n        let b = 1;\n        \
               assert!(self.b());\n        assert!(b > 0);\n        format!(\"{}\", Self::c()).is_empty()\n    \
               }\n    fn b(&self) -> bool { self.v > 0 }\n    fn c() -> u32 { 3 }\n    \
               fn d(&self, other: &S) -> bool {\n        assert!(c > 0);\n        let b = 2;\n        \
               assert!(other.b());\n        true\n    }\n}\n",
        &[("b", 5, 9), ("b", 6, 4), ("c", 7, 10)],
    );
}

// A turbofish call reads as the plain call does: `self.get::<T>()` and `Self::make::<T>()`
// reach the methods, never a same-named local.
#[test]
fn a_rust_turbofish_call_reaches_the_method() {
    assert_bindings_of(
        "rust",
        "struct S;\nimpl S {\n    fn a(&self) -> u32 {\n        let get = 0;\n        \
               self.get::<u32>() + Self::make::<u32>() + get\n    }\n    \
               fn get<T: Default>(&self) -> T { T::default() }\n    \
               fn make<T: Default>() -> T { T::default() }\n}\n",
        &[("get", 5, 7), ("make", 5, 8), ("get", 5, 4)],
    );
}

// A struct expression initializes the fields it names, so a constructor links to the
// methods reading them: `name: x` and the shorthand `name` both bind the field.
#[test]
fn a_rust_struct_expression_binds_the_fields_it_names() {
    assert_binds(
        "rust",
        "struct S { a: u8, b: u8 }\nimpl S {\n    fn new(a: u8, x: u8) -> Self {\n        \
               Self { a, b: x }\n    }\n    fn sum(&self) -> u8 { self.a + self.b }\n}\n",
        &[("a", 4, 1), ("b", 4, 1)],
        &[],
    );
}

// A Rust `let` binds from the end of its statement to the end of its block: a call written
// before it, inside its initializer, or outside its block names the enclosing definition.
#[test]
fn a_rust_let_binds_only_after_its_statement_within_its_block() {
    assert_binds(
        "rust",
        "fn explain(xs: &[u32]) {\n    sites(xs);\n    let ours = |e: &u32| {\n        \
               let mut sites = xs.iter();\n        sites.any(|l| l == e)\n    };\n    \
               let granularity = granularity(ours);\n    granularity.len();\n}\n\
               fn sites(xs: &[u32]) {}\nfn granularity(f: u8) {}\n",
        &[
            ("sites", 2, 10),
            ("sites", 5, 4),
            ("granularity", 7, 11),
            ("granularity", 8, 7),
        ],
        &[],
    );
}

// A shadowing `let` takes over from its statement on: uses before it read the first.
#[test]
fn a_rust_shadowing_let_binds_the_uses_after_it() {
    assert_binds(
        "rust",
        "fn f() {\n    let x = 1;\n    let x = x + 1;\n    x;\n}\n",
        &[("x", 3, 2), ("x", 4, 3)],
        &[],
    );
}

// Where a local binds from its declaration on, within its block, a same-named call before
// it, in its initializer, or after its block names the function: (language, source, the
// (reference line, definition line) pairs `helper` must bind).
type DeclaredLocalCase = (&'static str, &'static str, &'static [(usize, usize)]);

const DECLARED_LOCAL_CASES: [DeclaredLocalCase; 14] = [
    (
        "go",
        "package m\nfunc helper() int { return 1 }\nfunc f() int {\n\thelper()\n\tif true {\n\
         \t\thelper := helper()\n\t\treturn helper\n\t}\n\treturn helper()\n}\n",
        &[(4, 2), (6, 2), (7, 6), (9, 2)],
    ),
    (
        "java",
        "class C {\n  int helper() { return 1; }\n  int f() {\n    helper();\n    if (true) {\n\
         \x20     int helper = helper();\n      return helper;\n    }\n    return helper();\n  }\n}\n",
        &[(4, 2), (6, 2), (7, 6), (9, 2)],
    ),
    (
        "c",
        "int helper(void) { return 1; }\nint f(void) {\n  helper();\n  if (1) {\n\
         \x20   int helper = 2;\n    return helper;\n  }\n  return helper();\n}\n",
        &[(3, 1), (6, 5), (8, 1)],
    ),
    (
        "cpp",
        "int helper() { return 1; }\nint f() {\n  helper();\n  auto g = [] {\n\
         \x20   int helper = 2;\n    return helper;\n  };\n  return helper();\n}\n",
        &[(3, 1), (6, 5), (8, 1)],
    ),
    (
        "ruby",
        "def helper\n  1\nend\ndef f\n  helper\n  helper = helper()\n  helper\nend\n",
        &[(5, 1), (6, 1), (7, 6)],
    ),
    (
        "go",
        "package m\nfunc helper() int { return 1 }\nfunc f() int {\n\
         \tif helper := helper(); helper > 0 {\n\t\treturn helper\n\t}\n\treturn helper()\n}\n",
        &[(4, 2), (4, 4), (5, 4), (7, 2)],
    ),
    (
        "go",
        "package m\nfunc helper() int { return 1 }\nfunc f() int {\n\
         \tfor helper := helper(); helper < 2; helper++ {\n\t}\n\treturn helper()\n}\n",
        &[(4, 2), (4, 4), (4, 4), (6, 2)],
    ),
    (
        "go",
        "package m\nfunc helper() int { return 1 }\nfunc f(x int) int {\n\
         \tswitch helper := helper(); x {\n\tcase 1:\n\t\thelper := 2\n\t\t_ = helper\n\
         \tdefault:\n\t\thelper := 3\n\t\t_ = helper\n\tcase 2:\n\t\treturn helper\n\t}\n\
         \treturn helper()\n}\n",
        &[(4, 2), (7, 6), (10, 9), (12, 4), (14, 2)],
    ),
    (
        "go",
        "package m\nfunc helper() int { return 1 }\nfunc f(v any) int {\n\
         \tswitch helper := helper(); v.(type) {\n\tcase int:\n\t\thelper := 2\n\t\t_ = helper\n\
         \tcase string:\n\t\treturn helper\n\t}\n\treturn helper()\n}\n",
        &[(4, 2), (7, 6), (9, 4), (11, 2)],
    ),
    (
        "go",
        "package m\nfunc helper() int { return 1 }\nfunc f(a, b chan int) int {\n\tselect {\n\
         \tcase <-a:\n\t\thelper := 2\n\t\t_ = helper\n\tcase <-b:\n\t\treturn helper()\n\t}\n\
         \treturn helper()\n}\n",
        &[(7, 6), (9, 2), (11, 2)],
    ),
    (
        "go",
        "package m\nfunc helper() int { return 1 }\nfunc f() int {\n\t{\n\t\thelper := 2\n\
         \t\t_ = helper\n\t}\n\treturn helper()\n}\n",
        &[(6, 5), (8, 2)],
    ),
    (
        "java",
        "class C {\n  int helper() { return 1; }\n  int f(int x) {\n    {\n      int helper = 2;\n    }\n\
         \x20   for (int helper = helper(); helper < 2; helper++) {}\n    switch (x) {\n\
         \x20     case 1:\n        int helper = 3;\n        break;\n    }\n    return helper();\n  }\n}\n",
        &[(7, 2), (7, 7), (7, 7), (13, 2)],
    ),
    (
        "c",
        "int helper(void) { return 1; }\nint f(void) {\n  for (int helper = 0; helper < 2; helper++) {}\n\
         \x20 return helper();\n}\n",
        &[(3, 3), (3, 3), (4, 1)],
    ),
    (
        "cpp",
        "int helper() { return 1; }\nint f() {\n  {\n    int helper = 2;\n    (void)helper;\n  }\n\
         \x20 for (int helper = 0; helper < 2; helper++) {}\n  return helper();\n}\n",
        &[(5, 4), (7, 7), (7, 7), (8, 1)],
    ),
];

#[test]
fn a_declared_local_binds_only_after_its_declaration_within_its_block() {
    let registry = Registry::new();
    for (lang, src, expected) in DECLARED_LOCAL_CASES {
        let (flat, i) = index(registry.language(lang).unwrap(), src);
        let found: Vec<_> = pairs(&flat, i.bindings(), src)
            .into_iter()
            .filter(|((name, _), _)| name == "helper")
            .collect();
        let want: Vec<_> = expected.iter().map(|&(r, d)| helper(r, d)).collect();
        assert_eq!(found, want, "{lang}");
    }
}

// ECMAScript as a module reads it: `let`, `const`, `class` and a function declaration bind
// throughout their block, so a nested function may read a `const` declared after it and a
// call outside the block names the outer function; `var` binds throughout its function,
// whatever block it sits in. (source, the (name, reference line, definition line) pairs.)
/// A name with the lines of a reference and the definition it binds.
type NamedBinding = (&'static str, usize, usize);

const ECMASCRIPT_BLOCK_CASES: [(&str, &[NamedBinding]); 5] = [
    (
        "function helper() { return 1; }\nfunction f() {\n  helper();\n  {\n    \
         const helper = 2;\n    return helper;\n  }\n}\n",
        &[("helper", 3, 1), ("helper", 6, 5)],
    ),
    (
        "function f() {\n  function g() { return CONFIG; }\n  const CONFIG = 1;\n  return g();\n}\n",
        &[("CONFIG", 2, 3), ("g", 4, 2)],
    ),
    (
        "function f() {\n  if (a) {\n    var x = 1;\n  }\n  for (let i = 0; i < 2; i++) {}\n  \
         return x + i;\n}\nconst i = 0;\n",
        &[("i", 5, 5), ("i", 5, 5), ("x", 6, 3), ("i", 6, 8)],
    ),
    (
        "function helper() {}\nclass K {}\nfunction f() {\n  {\n    function helper() {}\n    \
         class K {}\n    helper(); new K();\n  }\n  helper(); new K();\n}\n",
        &[("helper", 7, 5), ("K", 7, 6), ("helper", 9, 1), ("K", 9, 2)],
    ),
    (
        "function k() {}\nfunction f(xs) {\n  for (const k of xs) {\n    k;\n  }\n  \
         for (var v in xs) {}\n  return k + v;\n}\n",
        &[("k", 4, 3), ("k", 7, 1), ("v", 7, 6)],
    ),
];

#[test]
fn a_lexical_declaration_binds_throughout_its_block_and_var_its_function_ecmascript() {
    for lang in ["javascript", "typescript"] {
        for (src, expected) in ECMASCRIPT_BLOCK_CASES {
            let (flat, i) = index(Registry::new().language(lang).unwrap(), src);
            let found = pairs(&flat, i.bindings(), src);
            let want: Vec<_> = expected
                .iter()
                .map(|&(n, r, d)| ((n.to_owned(), r), (n.to_owned(), d)))
                .collect();
            assert_eq!(found, want, "{lang}: {src}");
        }
    }
}

// A Python method body never sees its class's names by bare name: a method, a class
// attribute or a nested class is reached through an attribute, `self.name`, `cls.name` or
// `S.name`. The class body itself reads them bare, and a function nested in a method stays an
// ordinary local.
#[test]
fn a_python_class_body_name_is_reached_only_through_an_attribute() {
    let src = "def name():\n    return 0\nclass S:\n    def name(self):\n        return name()\n    \
               K = 1\n    def twice(self):\n        return self.name() + S.name(self) + self.K\n    \
               def nested(self):\n        def inner():\n            return 1\n        return inner()\n    \
               x = K\n";
    let (flat, i) = index(Registry::new().language("python").unwrap(), src);
    let found = pairs(&flat, i.bindings(), src);
    let want = [
        bind("name", 5, 1),
        bind("name", 8, 4),
        bind("S", 8, 3),
        bind("name", 8, 4),
        bind("K", 8, 6),
        bind("inner", 12, 10),
        bind("K", 13, 6),
    ];
    assert_eq!(found, want);
}

// A method's defaults and annotations are evaluated in the class body, so they read its
// members as the body does; the body and a module-level function's header read the values,
// and a parameter's own name is no member use.
#[test]
fn a_python_method_header_reads_the_class_body() {
    let src = "DEFAULT = 0\nclass Kind:\n    pass\nclass Config:\n    DEFAULT = 5\n    \
               class Kind:\n        A = 1\n    def name(self):\n        pass\n    \
               def scaled(self, name, factor=DEFAULT, kind: Kind = None, mode=Kind.A) -> Kind:\n        \
               return factor + DEFAULT\ndef free(x=DEFAULT) -> Kind:\n    return x\n";
    let (flat, i) = index(Registry::new().language("python").unwrap(), src);
    let found: Vec<_> = pairs(&flat, i.bindings(), src)
        .into_iter()
        .filter(|((n, _), _)| ["DEFAULT", "Kind", "name"].contains(&n.as_str()))
        .collect();
    let want = [
        bind("DEFAULT", 10, 5),
        bind("Kind", 10, 6),
        bind("Kind", 10, 6),
        bind("Kind", 10, 6),
        bind("DEFAULT", 11, 1),
        bind("DEFAULT", 12, 1),
        bind("Kind", 12, 2),
    ];
    assert_eq!(found, want);
}

// An inline `mod` body holds items a bare name reaches, as a file's top level does.
#[test]
fn a_rust_inline_mod_defines_its_items() {
    let src =
        "mod m {\n    const K: u8 = 1;\n    fn f() -> u8 { K }\n    fn g() -> u8 { f() }\n}\n";
    let (flat, i) = index(Registry::new().language("rust").unwrap(), src);
    let found = pairs(&flat, i.bindings(), src);
    assert_eq!(found, [bind("K", 3, 2), bind("f", 4, 3)]);
}

// A field `__init__` assigns is a member: `self.count` reads it, a bare `count` does not.
#[test]
fn a_python_init_field_is_reached_only_through_an_attribute() {
    let src = "class S:\n    def __init__(self):\n        self.count = 0\n    \
               def bump(self):\n        return self.count + count\n";
    let (flat, i) = index(Registry::new().language("python").unwrap(), src);
    let found: Vec<_> = pairs(&flat, i.bindings(), src)
        .into_iter()
        .filter(|((n, _), _)| n == "count")
        .collect();
    assert_eq!(found, [(("count".to_owned(), 5), ("count".to_owned(), 3))]);
}

// A JavaScript or TypeScript method or field is reached only through a property access,
// `this.name` or any other receiver, never by bare name, however the access is written: in a
// template literal, an arrow function, a chained call or an object literal's method.
#[test]
fn an_ecmascript_member_is_reached_only_through_a_property() {
    let src = "function regex() { return 0; }\nclass S {\n  width = 1;\n  regex() { return regex(); }\n  \
               f() {\n    const regex = this.regex();\n    const width = this.width;\n    \
               return `${this.regex()}` + [1].map(() => this.regex()).length + this.g().regex() + regex + width;\n  \
               }\n  g() { return this; }\n}\nconst o = {\n  h() { return 1; },\n  k() { return h() + this.h(); },\n};\n";
    for lang in ["javascript", "typescript"] {
        let (flat, i) = index(Registry::new().language(lang).unwrap(), src);
        let found: Vec<_> = pairs(&flat, i.bindings(), src)
            .into_iter()
            .filter(|((n, _), _)| ["regex", "width", "g", "h"].contains(&n.as_str()))
            .collect();
        let want = [
            bind("regex", 4, 1),
            bind("regex", 6, 4),
            bind("width", 7, 3),
            bind("regex", 8, 4),
            bind("regex", 8, 4),
            bind("g", 8, 10),
            bind("regex", 8, 4),
            bind("regex", 8, 6),
            bind("width", 8, 7),
            bind("h", 14, 13),
        ];
        assert_eq!(found, want, "{lang}");
    }
}

// A Java method lives apart from the variables: a call names it, bare, through `this`, any
// receiver, a type argument list or a method reference, and a local of the same name never
// catches the call. A field stays a variable, reached bare or through `this`.
#[test]
fn a_java_method_is_reached_only_by_a_call_or_method_reference() {
    assert_bindings_of(
        "java",
        "class S {\n  int width;\n  int size() { return 0; }\n  S other() { return this; }\n  \
               int f() {\n    int size = this.size() + size();\n    Runnable r = () -> size();\n    \
               IntSupplier s = this::size;\n    int g = this.<Integer>size() + other().size() + S.this.size();\n    \
               int width = this.width;\n    return size + width + g;\n  }\n}\n",
        &[
            ("size", 6, 3),
            ("size", 6, 3),
            ("size", 7, 3),
            ("size", 8, 3),
            ("size", 9, 3),
            ("other", 9, 4),
            ("size", 9, 3),
            ("size", 9, 3),
            ("width", 10, 2),
            ("size", 11, 6),
            ("width", 11, 10),
        ],
    );
}

// A Go method is reached only through a selector, on any receiver, however the selector is
// written: chained, in a closure, a method value, a method expression or a generic call's
// operand. A bare name reaches a function, never a method.
#[test]
fn a_go_method_is_reached_only_through_a_selector() {
    assert_bindings_of(
        "go",
        "package m\nfunc size() int { return 0 }\ntype S struct{}\nfunc (s S) size() int { return size() }\n\
               func (s S) self() S { return s }\nfunc (s S) f() int {\n\tsize := s.size() + s.self().size()\n\
               \tg := func() int { return s.size() }\n\th := s.size\n\tk := S.size\n\
               \treturn size + g() + h() + k(s) + Map[int](s.size)\n}\n",
        &[
            ("size", 4, 2),
            ("size", 7, 4),
            ("self", 7, 5),
            ("size", 7, 4),
            ("size", 8, 4),
            ("size", 9, 4),
            ("size", 10, 4),
            ("size", 11, 7),
            ("size", 11, 4),
        ],
    );
}

// A Zig container's declarations are in scope across it, so a method calls a sibling bare
// or through `self`, and a field is reached only after `.`. A destructuring declaration
// binds each name after its keyword.
#[test]
fn a_zig_container_reaches_its_declarations_bare_and_its_fields_after_a_dot() {
    assert_bindings_of(
        "zig",
        "const S = struct {\n    count: i32,\n    fn get(self: S) i32 {\n        return self.count + twice(self);\n    }\n\
               fn twice(self: S) i32 {\n        return self.get() * 2;\n    }\n};\n\
               fn f(o: ?i32) i32 {\n    const a, const b = pair();\n    if (o) |count| return count + a + b;\n    return 0;\n}\n",
        &[
            ("count", 4, 2),
            ("twice", 4, 6),
            ("get", 7, 3),
            ("a", 12, 11),
            ("b", 12, 11),
        ],
    );
}

/// Asserts the in-file bindings of the names `expected` lists in the Julia file `src` are
/// `expected`, in order, the qualified ones a digest binds into the file's own modules
/// included.
#[track_caller]
fn assert_julia_digest_binds(src: &str, expected: &[(&str, usize, usize)]) {
    let file = &support::digests::digest(&[("julia", "a.jl", src)])[0];
    let found: Vec<_> = pairs(file.tree(), file.index().bindings(), src)
        .into_iter()
        .filter(|((n, _), _)| expected.iter().any(|&(name, _, _)| name == n))
        .collect();
    let want: Vec<_> = expected.iter().map(|&(n, r, d)| bind(n, r, d)).collect();
    assert_eq!(found, want, "{src}");
}

// `M.@layer` binds the macro its module holds and `M.layer` the same-named function.
#[test]
fn a_julia_qualified_macro_call_binds_the_macro_not_a_same_named_function() {
    assert_julia_digest_binds(
        "module M\nlayer(x) = x\nmacro layer(x)\n  x\nend\nend\na = M.@layer 1\nb = M.layer(1)\n",
        &[("layer", 7, 3), ("layer", 8, 2)],
    );
}

// `@M.N.deep` names the macro `M.N` holds, as `M.N.@deep` does, not the one in `M`.
#[test]
fn a_julia_sigil_first_macro_call_binds_the_module_its_whole_path_names() {
    assert_julia_digest_binds(
        "module M\nmacro deep(x)\n  x\nend\nmodule N\nmacro deep(x)\n  x\nend\nend\nend\na = @M.N.deep 1\nb = M.N.@deep 1\nc = @M.deep 1\n",
        &[("deep", 11, 6), ("deep", 12, 6), ("deep", 13, 2)],
    );
}

// A qualifier resolves outward from where the reference sits, as Julia looks a module up, so
// two same-named modules in one file each keep their own members.
#[test]
fn a_julia_qualified_reference_reaches_the_module_its_whole_path_names() {
    assert_julia_digest_binds(
        "module A\nmodule M\nstruct Q; a; end\nend\nend\nmodule B\nmodule M\nstruct Q; a; end\nend\nx = M.Q(1)\nend\ny = B.M.Q(2)\nz = A.M.Q(3)\n",
        &[("Q", 10, 8), ("Q", 12, 8), ("Q", 13, 3)],
    );
}

// A C# simple name finds a local, then a member of any kind, so a method passed as a
// delegate reads it as a call does.
#[test]
fn a_csharp_type_body_binds_its_members_bare_and_after_this() {
    let src = "class K {\n  int count;\n  int Get() {\n    var count = 1;\n    return count + this.count + Twice(count);\n  }\n  int Twice(int x) => Helper(x) * 2;\n  static int Helper(int x) => x;\n  void Pass() { Run(Twice); }\n}\n";
    assert_binds(
        "csharp",
        src,
        &[
            ("count", 5, 4),
            ("Twice", 5, 7),
            ("Helper", 7, 8),
            ("Twice", 9, 7),
        ],
        &[],
    );
}

// A Swift simple name finds a local, then a member of any kind, so a method passed as a
// function value reads it as a call does.
#[test]
fn a_swift_type_body_binds_its_members_bare() {
    let src = "struct K {\n  var count = 0\n  func get() -> Int {\n    let count = 1\n    return count + self.count + twice(count)\n  }\n  func twice(_ x: Int) -> Int { K.helper(x) * 2 }\n  static func helper(_ x: Int) -> Int { x }\n  func pass() { run(twice) }\n}\n";
    assert_binds(
        "swift",
        src,
        &[
            ("count", 5, 4),
            ("twice", 5, 7),
            ("helper", 7, 8),
            ("twice", 9, 7),
        ],
        &[],
    );
}

// A `guard let` binds after the guard: its `else` never reads the local, and the code after
// it does.
#[test]
fn a_swift_guard_binds_after_itself() {
    let src = "func f(_ n: Int, _ o: Int?) -> Int {\n  guard let n = o else {\n    return n\n  }\n  return n\n}\n";
    assert_binds("swift", src, &[("n", 5, 2)], &[("n", 3, 2)]);
}
