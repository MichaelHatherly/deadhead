use crate::support;
use crate::support::bundled;
use crate::support::indexer;

use bundled::bundled;
use deadhead_core::{
    FileView, FlatTree, GrammarSource, QueryIndex, Unit, boolean_complexity, cognitive_complexity,
    cyclomatic, fan_out, function_length, local_count, nesting_depth, npath, parameter_count,
    return_count,
};
use deadhead_grammars::Registry;
use indexer::Indexer;
use support::fixtures;

struct Indexed {
    flat: FlatTree,
    index: QueryIndex,
    source: String,
}

impl Indexed {
    fn new(registry: &Registry, lang: &str, source: &str) -> Self {
        let (flat, index) = Indexer::new(registry.language(lang).unwrap()).index(source);
        Self {
            flat,
            index,
            source: source.to_owned(),
        }
    }

    fn view(&self) -> FileView<'_> {
        FileView::new(&self.flat, &self.index, &self.source)
    }

    /// The only unit, asserting there is one.
    fn only(&self) -> &Unit {
        assert_eq!(self.index.units().len(), 1, "{}", self.source);
        &self.index.units()[0]
    }

    /// `metric` over the only unit.
    fn only_metric(&self, metric: fn(&FileView<'_>, &Unit) -> usize) -> usize {
        metric(&self.view(), self.only())
    }

    /// `metric` over the first unit.
    fn first_metric(&self, metric: fn(&FileView<'_>, &Unit) -> usize) -> usize {
        metric(&self.view(), &self.index.units()[0])
    }
}

#[test]
fn cpp_range_based_for_is_a_loop() {
    let i = Indexed::new(
        &Registry::new(),
        "cpp",
        "int f(std::vector<int> v){ for(auto a:v){ for(auto b:v){ g(a,b); } } return 0; }",
    );
    assert_eq!(i.only_metric(cyclomatic), 3); // base + two range-fors
    assert_eq!(i.only_metric(nesting_depth), 2);
}

#[test]
fn bash_c_style_for_is_a_loop() {
    let registry = Registry::new();
    for source in [
        "f() {\n  for ((i = 0; i < 3; i++)); do\n    for ((j = 0; j < 3; j++)); do g; done\n  done\n}\n",
        "f() {\n  for x in a; do\n    for y in b; do g; done\n  done\n}\n",
    ] {
        let i = Indexed::new(&registry, "bash", source);
        let got = [
            i.only_metric(cyclomatic),
            i.only_metric(cognitive_complexity),
            i.only_metric(nesting_depth),
        ];
        assert_eq!(got, [3, 3, 2], "{source}");
    }
}

#[test]
fn rust_while_let_is_a_loop() {
    let i = Indexed::new(
        &Registry::new(),
        "rust",
        "fn f(){ while let Some(x)=it.next() { g(x); } }",
    );
    assert_eq!(i.only_metric(cyclomatic), 2);
}

#[test]
fn ruby_modifier_forms_branch_like_their_blocks() {
    // A guard clause `return 0 unless a` reads like C's `if (!a) return 0;`.
    let i = Indexed::new(
        &Registry::new(),
        "ruby",
        "def f(a)\n  return 0 unless a\n  return 1 if a > 1\n  a += 1 while a < 3\n  a -= 1 until a < 2\n  Integer(a) rescue 0\nend\n",
    );
    let got = [
        i.only_metric(cyclomatic),
        i.only_metric(cognitive_complexity),
        i.only_metric(nesting_depth),
    ];
    assert_eq!(got, [6, 5, 1]);
}

#[test]
fn cpp_alternative_operators_short_circuit() {
    let i = Indexed::new(
        &Registry::new(),
        "cpp",
        "int f(int a, int b) { return a and b or a; }",
    );
    let got = [
        i.only_metric(cyclomatic),
        i.only_metric(cognitive_complexity),
        i.only_metric(boolean_complexity),
    ];
    assert_eq!(got, [3, 2, 2]);
}

#[test]
fn cpp_rvalue_reference_is_no_short_circuit() {
    let registry = Registry::new();
    for source in [
        "void rv(int&& a, int b) { }",
        "template <class T> void fw(T&& x) { }",
        "void rv(int and a) { }",
    ] {
        let i = Indexed::new(&registry, "cpp", source);
        let got = [
            i.only_metric(cyclomatic),
            i.only_metric(cognitive_complexity),
            i.only_metric(boolean_complexity),
        ];
        assert_eq!(got, [1, 0, 0], "{source}");
    }
}

#[test]
fn npath_per_grammar() {
    let registry = Registry::new();
    let cases = [
        ("c", "int f(int x){ if(x>0){a();} }", 2),
        ("c", "int f(int x){ if(x>0){a();}else{b();} }", 2),
        ("c", "int f(int x){ while(x>0){a();} }", 2),
        (
            "c",
            "int f(int x){ switch(x){case 1:a();break;case 2:b();break;default:c();} }",
            3,
        ),
        ("c", "int f(int x){ return x>0?a():b(); }", 2),
        ("c", "int f(int x){ if(x>0&&x<9){a();} }", 3),
        ("cpp", "int f(){ try{a();}catch(...){b();} return 0; }", 2),
        (
            "go",
            "func f(x int){ switch x { case 1: a(); default: b() } }",
            2,
        ),
        (
            "go",
            "func f(x int){ if x>0 {a()} else if x<0 {b()} else {c()} }",
            3,
        ),
        (
            "java",
            "class C{ void f(int x){ switch(x){ case 1: a(); break; default: b(); } } }",
            2,
        ),
        (
            "java",
            "class C{ void f(){ try{a();}catch(Exception e){b();}finally{c();} } }",
            3,
        ),
        (
            "javascript",
            "function f(x){ switch(x){ case 1: a(); break; default: b(); } }",
            2,
        ),
        ("typescript", "function f(){ try{a();}catch(e){b();} }", 2),
        ("php", "<?php function f($x){ return $x>0?a():b(); }", 2),
        (
            "php",
            "<?php function f($xs){ foreach($xs as $x){ g($x); } }",
            2,
        ),
        ("rust", "fn f(x: i32){ match x { 1 => a(), _ => b() } }", 2),
        (
            "rust",
            "fn f(x: i32){ if x>0 { a(); } else if x<0 { b(); } else { c(); } }",
            3,
        ),
    ];
    for (lang, src, want) in cases {
        let i = Indexed::new(&registry, lang, src);
        assert_eq!(i.only_metric(npath), want, "{lang}: {src}");
    }
}

#[test]
fn cognitive_complexity_scores_a_switch_once_not_per_case() {
    // SonarSource adds one for the switch and nothing per case, and the switch nests what
    // its cases hold. Each is a three-way switch whose second case holds an `if`: switch(1)
    // + if(1 + 1 nesting) = 3. Cyclomatic still counts each case but the default as a path.
    let registry = Registry::new();
    let cases = [
        (
            "bash",
            "f() {\n  case \"$1\" in\n    a) echo a ;;\n    b) if [ -n \"$2\" ]; then echo b; fi ;;\n    *) echo c ;;\n  esac\n}\n",
            4,
        ),
        (
            "c",
            "int f(int x, int y){ switch(x){ case 1: a(); break; case 2: if (y) { b(); } break; default: c(); } return 0; }\n",
            4,
        ),
        (
            "cpp",
            "int f(int x, int y){ switch(x){ case 1: a(); break; case 2: if (y) { b(); } break; default: c(); } return 0; }\n",
            4,
        ),
        (
            "go",
            "func f(x int, y bool) {\n\tswitch x {\n\tcase 1:\n\t\ta()\n\tcase 2:\n\t\tif y {\n\t\t\tb()\n\t\t}\n\tdefault:\n\t\tc()\n\t}\n}\n",
            4,
        ),
        (
            "java",
            "class C { void f(int x, boolean y){ switch(x){ case 1: a(); break; case 2: if (y) { b(); } break; default: c(); } } }\n",
            4,
        ),
        (
            "javascript",
            "function f(x, y){ switch(x){ case 1: a(); break; case 2: if (y) { b(); } break; default: c(); } }\n",
            4,
        ),
        (
            "php",
            "<?php\nfunction f($x, $y){ switch($x){ case 1: a(); break; case 2: if ($y) { b(); } break; default: c(); } }\n",
            4,
        ),
        (
            "php",
            "<?php\nfunction f($x, $y){ return match($x){ 1 => a(), 2 => $y ? b() : d(), default => c() }; }\n",
            4,
        ),
        (
            "python",
            "def f(x, y):\n    match x:\n        case 1:\n            a()\n        case 2:\n            if y:\n                b()\n        case _:\n            c()\n",
            4,
        ),
        (
            "ruby",
            "def f(x, y)\n  case x\n  when 1\n    a\n  when 2\n    if y\n      b\n    end\n  else\n    c\n  end\nend\n",
            4,
        ),
        (
            "ruby",
            "def f(x, y)\n  case x\n  in 1\n    a\n  in 2\n    if y\n      b\n    end\n  else\n    c\n  end\nend\n",
            4,
        ),
        (
            "rust",
            "fn f(x: i32, y: bool){ match x { 1 => a(), 2 => if y { b() }, _ => c() } }\n",
            4,
        ),
        (
            "typescript",
            "function f(x: number, y: boolean){ switch(x){ case 1: a(); break; case 2: if (y) { b(); } break; default: c(); } }\n",
            4,
        ),
    ];
    for (lang, src, cyc) in cases {
        let i = Indexed::new(&registry, lang, src);
        assert_eq!(i.only_metric(cognitive_complexity), 3, "{lang}");
        assert_eq!(i.only_metric(cyclomatic), cyc, "{lang}");
    }

    // A switch is itself a decision that pays the nesting it sits under: if(1) + switch(2).
    let nested = Indexed::new(
        &registry,
        "typescript",
        "function f(x: number, y: boolean){ if (y) { switch(x){ case 1: a(); break; case 2: b(); break; } } }\n",
    );
    assert_eq!(nested.only_metric(cognitive_complexity), 3);

    // The default arm is no decision in any spelling; a guarded wildcard still is.
    let defaults = [
        (
            "java",
            "class C { int f(int x){ return switch (x) { case 1 -> 1; case 2, 3 -> 2; default -> 3; }; } }\n",
            3,
        ),
        (
            "ruby",
            "def f(x, y)\n  case x\n  in 1 then 1\n  in _ if y then 2\n  in _ then 3\n  end\nend\n",
            3,
        ),
        (
            "rust",
            "fn f(x: i32, y: bool) -> i32 { match x { 1 => 1, _ if y => 2, _ => 3 } }\n",
            3,
        ),
    ];
    for (lang, src, cyc) in defaults {
        let i = Indexed::new(&registry, lang, src);
        assert_eq!(i.only_metric(cyclomatic), cyc, "{lang}");
    }
}

#[test]
fn an_else_if_chain_reads_like_an_elif_chain() {
    // Python's flat `elif` is the reference: if(1) + elif(1) + elif(1) + nested if(1 + 1)
    // = 5 cognitive, depth 2 only for the `if` inside the last branch. A grammar that
    // writes `else if` as an `if` inside the `else` must not nest the chain.
    let registry = Registry::new();
    let cases = [
        (
            "python",
            "def f(a):\n    if a:\n        pass\n    elif a:\n        pass\n    elif a:\n        if a:\n            pass\n",
        ),
        (
            "c",
            "int f(int a) { if (a) { } else if (a) { } else if (a) { if (a) { } } }",
        ),
        (
            "cpp",
            "int f(int a) { if (a) { } else if (a) { } else if (a) { if (a) { } } }",
        ),
        (
            "java",
            "class F { void f(int a) { if (a) { } else if (a) { } else if (a) { if (a) { } } } }",
        ),
        (
            "javascript",
            "function f(a) { if (a) { } else if (a) { } else if (a) { if (a) { } } }",
        ),
        (
            "typescript",
            "function f(a) { if (a) { } else if (a) { } else if (a) { if (a) { } } }",
        ),
        (
            "go",
            "package f\nfunc f(a bool) { if a { } else if a { } else if a { if a { } } }",
        ),
        (
            "rust",
            "fn f(a: bool) { if a { } else if a { } else if a { if a { } } }",
        ),
        (
            "php",
            "<?php function f($a) { if ($a) { } else if ($a) { } else if ($a) { if ($a) { } } }",
        ),
    ];
    for (lang, src) in cases {
        let i = Indexed::new(&registry, lang, src);
        let got = [
            i.first_metric(nesting_depth),
            i.first_metric(cognitive_complexity),
            i.first_metric(cyclomatic),
            i.first_metric(npath),
        ];
        assert_eq!(got, [2, 5, 5, 5], "{lang}");
    }
}

/// One language's expected scalar readings of a small function `f`.
struct Profile {
    lang: &'static str,
    src: &'static str,
    cyclomatic: usize,
    cognitive: usize,
    params: usize,
    nesting: usize,
    length: usize,
    boolean: usize,
    returns: usize,
    catches: usize,
    stubs: usize,
}

const PROFILES: &[Profile] = &[
    Profile {
        lang: "bash",
        src: "f() {\n  # TODO\n  if [ \"$1\" -gt 0 ] && [ \"$2\" -gt 0 ]; then\n    for i in 1 2; do echo $i; done\n  fi\n}\n",
        cyclomatic: 4,
        cognitive: 4,
        params: 0,
        nesting: 2,
        length: 6,
        boolean: 1,
        returns: 0,
        catches: 0,
        stubs: 1,
    },
    Profile {
        lang: "c",
        src: "int f(int x, int y) {\n  // TODO\n  if (x > 0 && y > 0) {\n    for (int i = 0; i < x; i++) { }\n  }\n  return 0;\n}\n",
        cyclomatic: 4,
        cognitive: 4,
        params: 2,
        nesting: 2,
        length: 7,
        boolean: 1,
        returns: 1,
        catches: 0,
        stubs: 1,
    },
    Profile {
        lang: "cpp",
        src: "int f(int x, int y) {\n  if (x > 0 && y > 0) { }\n  try { g(); } catch (...) { }\n  return 0;\n}\n",
        cyclomatic: 4,
        cognitive: 3,
        params: 2,
        nesting: 1,
        length: 5,
        boolean: 1,
        returns: 1,
        catches: 1,
        stubs: 0,
    },
    Profile {
        lang: "go",
        src: "func f(x int, y int) int {\n  if x > 0 && y > 0 {\n    for i := 0; i < x; i++ { }\n  }\n  return 0\n}\n",
        cyclomatic: 4,
        cognitive: 4,
        params: 2,
        nesting: 2,
        length: 6,
        boolean: 1,
        returns: 1,
        catches: 0,
        stubs: 0,
    },
    Profile {
        lang: "java",
        src: "class C {\n  int f(int x, int y) {\n    if (x > 0 && y > 0) { }\n    try { g(); } catch (Exception e) { }\n    return 0;\n  }\n}\n",
        cyclomatic: 4,
        cognitive: 3,
        params: 2,
        nesting: 1,
        length: 5,
        boolean: 1,
        returns: 1,
        catches: 1,
        stubs: 0,
    },
    Profile {
        lang: "javascript",
        src: "function f(x, y) {\n  if (x > 0 && y > 0) { }\n  try { g(); } catch (e) { }\n  return 0;\n}\n",
        cyclomatic: 4,
        cognitive: 3,
        params: 2,
        nesting: 1,
        length: 5,
        boolean: 1,
        returns: 1,
        catches: 1,
        stubs: 0,
    },
    Profile {
        lang: "php",
        src: "<?php\nfunction f($x, $y) {\n  if ($x > 0 && $y > 0) { }\n  try { g(); } catch (Exception $e) { }\n  return 0;\n}\n",
        cyclomatic: 4,
        cognitive: 3,
        params: 2,
        nesting: 1,
        length: 5,
        boolean: 1,
        returns: 1,
        catches: 1,
        stubs: 0,
    },
    Profile {
        lang: "ruby",
        src: "def f(x, y)\n  # TODO\n  if x > 0 && y > 0\n    z = 1\n  end\nend\n",
        cyclomatic: 3,
        cognitive: 2,
        params: 2,
        nesting: 1,
        length: 6,
        boolean: 1,
        returns: 0,
        catches: 0,
        stubs: 1,
    },
    Profile {
        lang: "rust",
        src: "fn f(x: i32, y: i32) -> i32 {\n  if x > 0 && y > 0 {\n    while x > 0 { }\n  }\n  0\n}\n",
        cyclomatic: 4,
        cognitive: 4,
        params: 2,
        nesting: 2,
        length: 6,
        boolean: 1,
        returns: 0,
        catches: 0,
        stubs: 0,
    },
    Profile {
        lang: "typescript",
        src: "function f(x: number, y: number): number {\n  if (x > 0 && y > 0) { }\n  try { g(); } catch (e) { }\n  return 0;\n}\n",
        cyclomatic: 4,
        cognitive: 3,
        params: 2,
        nesting: 1,
        length: 5,
        boolean: 1,
        returns: 1,
        catches: 1,
        stubs: 0,
    },
];

#[test]
fn language_profiles_read_the_same_scalars_and_flags() {
    let registry = Registry::new();
    for p in PROFILES {
        let i = Indexed::new(&registry, p.lang, p.src);
        let u = i.only();
        assert_eq!(i.view().unit_name(u), "f", "{}", p.lang);
        let got = [
            i.only_metric(cyclomatic),
            i.only_metric(cognitive_complexity),
            i.only_metric(parameter_count),
            i.only_metric(nesting_depth),
            function_length(&i.view(), u),
            i.only_metric(boolean_complexity),
            i.only_metric(return_count),
            bundled("empty_catch", &i.view()).len(),
            bundled("stub_marker", &i.view()).len(),
        ];
        let want = [
            p.cyclomatic,
            p.cognitive,
            p.params,
            p.nesting,
            p.length,
            p.boolean,
            p.returns,
            p.catches,
            p.stubs,
        ];
        assert_eq!(got, want, "{}", p.lang);
    }
}

#[test]
fn parameter_count_counts_each_name_of_a_grouped_declaration() {
    let registry = Registry::new();
    let cases = [
        ("go", "func f(a, b, c, d, e, g int) int { return a }\n", 6),
        (
            "go",
            "func f(a int, b int, c int, d int, e int, g int) {}\n",
            6,
        ),
        ("go", "func f(a, b int, c string, rest ...int) {}\n", 4),
        // An unnamed parameter names nothing, and still takes a place.
        ("go", "func f(int, string) {}\n", 2),
        // A function-typed parameter's own list is not this signature's.
        ("go", "func f(cb func(x, y int), z int) {}\n", 2),
        (
            "c",
            "int f(int a, int *b, void (*cb)(int x, int y)) { return a; }",
            3,
        ),
        // The receiver is none; the destructured pair takes one place.
        ("rust", "fn f(&self, (a, b): (i32, i32), c: i32) {}", 2),
        (
            "typescript",
            "function f({ a, b }: P, cb: (x: number, y: number) => void) {}",
            2,
        ),
    ];
    for (lang, src, want) in cases {
        let i = Indexed::new(&registry, lang, src);
        assert_eq!(i.first_metric(parameter_count), want, "{lang}: {src}");
    }
}

#[test]
fn parameter_count_reads_a_go_method_signature_not_its_receiver() {
    let registry = Registry::new();
    let src = "package a\ntype T struct{}\nfunc (r *T) m(a, b int) {}\n";
    let i = Indexed::new(&registry, "go", src);
    assert_eq!(i.first_metric(parameter_count), 2);
    let i = Indexed::new(&registry, "go", "package a\nfunc (T) m() {}\n");
    assert_eq!(i.first_metric(parameter_count), 0);
}

#[test]
fn parameter_count_skips_a_marker_that_names_no_parameter() {
    let registry = Registry::new();
    let cases = [
        ("python", "def f(self, a, /, b, *, c):\n    return a\n", 3),
        ("python", "def f(a, /):\n    return a\n", 1),
        ("c", "int f(void) { return 0; }", 0),
        ("cpp", "int f(void) { return 0; }", 0),
        ("c", "int f(void *p) { return 0; }", 1),
    ];
    for (lang, src, want) in cases {
        let i = Indexed::new(&registry, lang, src);
        assert_eq!(i.first_metric(parameter_count), want, "{lang}: {src}");
    }
}

#[test]
fn parameter_count_skips_a_methods_receiver() {
    let registry = Registry::new();
    let cases = [
        // A method's first parameter is its receiver, whatever its name.
        (
            "python",
            "class A:\n    def m(self, a, b):\n        return a\n",
            2,
        ),
        (
            "python",
            "class A:\n    def m(this: 'A', a):\n        return a\n",
            1,
        ),
        (
            "python",
            "class A:\n    def m(  # note\n        self, a\n    ):\n        return a\n",
            1,
        ),
        (
            "python",
            "class A:\n    @classmethod\n    def m(cls, a):\n        return a\n",
            1,
        ),
        (
            "python",
            "class A:\n    @property\n    def m(self):\n        return 1\n",
            0,
        ),
        // A static method has no receiver, and a function outside a class none either.
        (
            "python",
            "class A:\n    @staticmethod\n    def m(a, b):\n        return a\n",
            2,
        ),
        // A comment after the decorator sits inside it and leaves it a static method.
        (
            "python",
            "class A:\n    @staticmethod  # pragma: no cover\n    def m(a, b):\n        return a\n",
            2,
        ),
        (
            "python",
            "class A:\n    @builtins.staticmethod  # note\n    def m(a, b):\n        return a\n",
            2,
        ),
        ("python", "def f(self, a):\n    return a\n", 2),
        // A nested function inside a method is no method.
        (
            "python",
            "class A:\n    def m(self):\n        def g(x, y):\n            return x\n        return g\n",
            2,
        ),
        ("rust", "impl A { fn m(&self, a: i32) -> i32 { a } }", 1),
        (
            "rust",
            "impl A { fn m(mut self: Box<Self>, a: i32) -> i32 { a } }",
            1,
        ),
        (
            "typescript",
            "function f(this: A, a: number) { return a; }",
            1,
        ),
        ("java", "class A { int m(A this, int a) { return a; } }", 1),
    ];
    for (lang, src, want) in cases {
        let i = Indexed::new(&registry, lang, src);
        let view = i.view();
        let got = i
            .index
            .units()
            .iter()
            .map(|u| parameter_count(&view, u))
            .max()
            .unwrap_or(0);
        assert_eq!(got, want, "{lang}: {src}");
    }
}

#[test]
fn parameter_count_stops_at_rubys_keyword_region() {
    // As at Python's `*args`: a splat, keyword, hash-splat, block or forwarding parameter
    // is passed by name or outside the positional list.
    let registry = Registry::new();
    let cases = [
        (
            "ruby",
            "def f(a, b = 1, *rest, c:, d: 2, **opts, &blk)\n  a\nend\n",
            2,
        ),
        ("ruby", "def f(a, c:)\n  a\nend\n", 1),
        ("ruby", "def f(a, &blk)\n  a\nend\n", 1),
        ("ruby", "def f(a, ...)\n  a\nend\n", 1),
        ("ruby", "def f(a, b)\n  a\nend\n", 2),
    ];
    for (lang, src, want) in cases {
        let i = Indexed::new(&registry, lang, src);
        assert_eq!(i.first_metric(parameter_count), want, "{lang}: {src}");
    }
}

#[test]
fn parameter_count_reads_the_definitions_own_list() {
    // A function type in a generic bound or a return type, and a nested callable, carry
    // parameter lists of their own ahead of or in place of the signature's.
    let registry = Registry::new();
    let cases = [
        (
            "typescript",
            "function f<F extends (x: number, y: number, z: number) => void>(cb: F) {}",
            1,
        ),
        (
            "typescript",
            "function f<F extends (...args: any[]) => any>(a: F, b: number) {}",
            2,
        ),
        ("typescript", "const f = x => g((p, q) => p);", 1),
        ("javascript", "const f = x => g((p, q) => p);", 1),
        ("javascript", "const f = (x) => x;", 1),
        (
            "cpp",
            "std::function<void(int, int, int)> f(int a) { return nullptr; }",
            1,
        ),
        (
            "cpp",
            "int g(std::function<void(int x, int y)> cb, void (*)(int p, int q)) { return 0; }",
            2,
        ),
        ("c", "int (*f(int a, int b))(int x) { return 0; }", 2),
        (
            "rust",
            "fn f<F: Fn(i32, i32, i32) -> i32>(f: F) -> i32 { 0 }",
            1,
        ),
        ("rust", "fn f(g: impl Fn(u8, u8), h: fn(u8) -> u8) {}", 2),
        // A definition written without a list has none, whatever list a nested one holds.
        ("ruby", "def f\n  x = 1\n  def g(a)\n    a\n  end\nend\n", 0),
        ("ruby", "def f\n  [1].map { |a, b| a }\nend\n", 0),
    ];
    for (lang, src, want) in cases {
        let i = Indexed::new(&registry, lang, src);
        assert_eq!(i.first_metric(parameter_count), want, "{lang}: {src}");
    }
}

#[test]
fn local_count_across_languages() {
    let registry = Registry::new();
    let cases = [
        (
            "python",
            "def f():\n    a = 1\n    b = 2\n    return a + b\n",
            2,
        ),
        (
            "javascript",
            "function f() { const a = 1, b = 2; return a + b; }",
            2,
        ),
        (
            "rust",
            "fn f() -> i32 {\n  let a = 1;\n  let b = 2;\n  a + b\n}\n",
            2,
        ),
        // PHP's scopes query captures no local bindings, so the count is zero.
        (
            "php",
            "<?php function f() { $x = 1; $y = 2; return $x + $y; }",
            0,
        ),
    ];
    for (lang, src, want) in cases {
        let i = Indexed::new(&registry, lang, src);
        assert_eq!(i.first_metric(local_count), want, "{lang}");
    }
}

#[test]
fn fan_out_across_languages() {
    let registry = Registry::new();
    let cases = [
        ("python", "def f(x):\n    a(x)\n    obj.b(x)\n    a(x)\n", 2),
        ("javascript", "function f(x) { a(x); obj.b(x); a(x); }", 2),
        ("go", "func f() {\n  g()\n  x.M()\n}\n", 2),
        ("java", "class C { void f() { g(); h(); g(); } }", 2),
        ("c", "int f() { g(); s.h(); return 0; }", 2),
        ("cpp", "void f() { g(); x.m(); std::h(); }", 3),
        ("rust", "fn f() { g(); x.m(); a::b::h(); }", 3),
        ("ruby", "def f\n  g(1)\n  x.m(1)\nend\n", 2),
        ("php", "<?php function f() { g(); $x->m(); A\\h(); }", 3),
        ("bash", "f() {\n  echo hi\n  grep foo bar\n}\n", 2),
        // The method name is the callee; the receiver is not part of the fan.
        ("python", "def f(x, y):\n    x.push(1)\n    y.push(2)\n", 1),
    ];
    for (lang, src, want) in cases {
        let i = Indexed::new(&registry, lang, src);
        assert_eq!(i.first_metric(fan_out), want, "{lang}: {src}");
    }
}

#[test]
fn every_fixture_unit_reads_every_metric() {
    let registry = Registry::new();
    for profile in registry.profiles() {
        let mut indexer = Indexer::new(profile);
        for path in fixtures(profile) {
            let source = std::fs::read_to_string(&path).unwrap();
            let (flat, index) = indexer.index(&source);
            let view = FileView::new(&flat, &index, &source);
            for u in index.units() {
                assert!(cyclomatic(&view, u) >= 1, "{}", path.display());
                for metric in [
                    cognitive_complexity,
                    nesting_depth,
                    parameter_count,
                    boolean_complexity,
                    return_count,
                    npath,
                    fan_out,
                    local_count,
                ] {
                    metric(&view, u);
                }
            }
        }
    }
}

// `??` evaluates its right side only when the left is null, a path as `||` is; `?.` is
// member access and adds none.
#[test]
fn nullish_coalescing_short_circuits() {
    let registry = Registry::new();
    for (language, source) in [
        ("javascript", "function f(a, b) { return a ?? b ?? 0; }"),
        ("typescript", "function f(a, b) { return a ?? b ?? 0; }"),
        ("php", "<?php function f($a, $b) { return $a ?? $b ?? 0; }"),
    ] {
        let i = Indexed::new(&registry, language, source);
        let got = [
            i.only_metric(cyclomatic),
            i.only_metric(cognitive_complexity),
            i.only_metric(boolean_complexity),
        ];
        assert_eq!(got, [3, 1, 2], "{language}");
    }
    let i = Indexed::new(&registry, "javascript", "function f(a) { return a?.b?.c; }");
    assert_eq!(i.only_metric(cyclomatic), 1);
}

// Cognitive complexity after SonarSource: a `try` adds no nesting and its body reads at the
// depth around it, while a `catch` costs one plus that depth and nests its own body.
#[test]
fn a_try_nests_only_its_handler() {
    let registry = Registry::new();
    // (language, an `if` inside the try body, an `if` inside the handler)
    let cases = [
        (
            "javascript",
            "function f(a) { try { if (a) g(); } catch (e) { h(); } }",
            "function f(a) { try { g(); } catch (e) { if (a) h(); } }",
        ),
        (
            "typescript",
            "function f(a) { try { if (a) g(); } catch (e) { h(); } }",
            "function f(a) { try { g(); } catch (e) { if (a) h(); } }",
        ),
        (
            "java",
            "class C { void f(int a) { try { if (a > 0) g(); } catch (E e) { h(); } } }",
            "class C { void f(int a) { try { g(); } catch (E e) { if (a > 0) h(); } } }",
        ),
        (
            "cpp",
            "void f(int a) { try { if (a) g(); } catch (E e) { h(); } }",
            "void f(int a) { try { g(); } catch (E e) { if (a) h(); } }",
        ),
        (
            "php",
            "<?php function f($a) { try { if ($a) g(); } catch (E $e) { h(); } }",
            "<?php function f($a) { try { g(); } catch (E $e) { if ($a) h(); } }",
        ),
        (
            "python",
            "def f(a):\n    try:\n        if a:\n            g()\n    except E:\n        h()\n",
            "def f(a):\n    try:\n        g()\n    except E:\n        if a:\n            h()\n",
        ),
        (
            "julia",
            "function f(a)\n    try\n        if a\n            g()\n        end\n    catch e\n        h()\n    end\nend\n",
            "function f(a)\n    try\n        g()\n    catch e\n        if a\n            h()\n        end\n    end\nend\n",
        ),
        (
            "ruby",
            "def f(a)\n  begin\n    if a\n      g\n    end\n  rescue E\n    h\n  end\nend\n",
            "def f(a)\n  begin\n    g\n  rescue E\n    if a\n      h\n    end\n  end\nend\n",
        ),
    ];
    for (language, in_try, in_catch) in cases {
        let i = Indexed::new(&registry, language, in_try);
        let got = [
            i.only_metric(cognitive_complexity),
            i.only_metric(nesting_depth),
        ];
        assert_eq!(got, [2, 1], "{language}: {in_try}");
        let i = Indexed::new(&registry, language, in_catch);
        let got = [
            i.only_metric(cognitive_complexity),
            i.only_metric(nesting_depth),
        ];
        assert_eq!(got, [3, 2], "{language}: {in_catch}");
    }
}

// A definition's length runs from its signature, the line its parameter list opens on, to
// its last line, so decoration never counts in any language: a Java annotation or PHP
// attribute inside the definition node no more than a Python decorator or a C++ template
// header outside it. A C return type on its own line is decoration of the same kind.
#[test]
fn function_length_starts_at_the_signature() {
    let registry = Registry::new();
    for (language, src, want) in [
        (
            "java",
            "class C {\n  @Override\n  public int f(int a) {\n    return a;\n  }\n}\n",
            3,
        ),
        (
            "php",
            "<?php\nclass C {\n  #[Attr]\n  public function f($a) {\n    return $a;\n  }\n}\n",
            3,
        ),
        ("c", "static int\nf(void)\n{\n  return 0;\n}\n", 4),
        ("python", "@dec\ndef f(a):\n    return a\n", 2),
        ("cpp", "template <class T>\nT f(T x) {\n  return x;\n}\n", 3),
        ("rust", "#[inline]\nfn f() -> i32 {\n  0\n}\n", 3),
        ("ruby", "def f\n  1\nend\n", 3),
        // A list inside the body belongs to a nested callable, not the signature.
        ("ruby", "def f\n  x = 1\n  def g(a)\n    a\n  end\nend\n", 6),
    ] {
        let i = Indexed::new(&registry, language, src);
        let first = &i.index.units()[0];
        assert_eq!(function_length(&i.view(), first), want, "{language}: {src}");
    }
}

// Ruby holds a branch's statements in a `then` or `else` node and a loop's in a `do`, so
// with those read as bodies NPath follows the same arithmetic as every other grammar.
#[test]
fn npath_reads_ruby_branches_and_loops() {
    let registry = Registry::new();
    let cases = [
        ("def f(a)\n  if a\n    g\n  end\nend\n", 2),
        ("def f(a)\n  if a\n    g\n  else\n    h\n  end\nend\n", 2),
        (
            "def f(a, b)\n  if a\n    g\n  end\n  if b\n    h\n  end\nend\n",
            4,
        ),
        (
            "def f(a, b)\n  if a\n    g\n  elsif b\n    h\n  else\n    k\n  end\nend\n",
            3,
        ),
        (
            "def f(a, b)\n  if a\n    g\n  elsif b\n    h\n  end\nend\n",
            3,
        ),
        ("def f(a)\n  unless a\n    g\n  end\nend\n", 2),
        ("def f(a)\n  while a\n    g\n  end\nend\n", 2),
        ("def f(xs)\n  for x in xs\n    g(x)\n  end\nend\n", 2),
        (
            "def f(x)\n  case x\n  when 1\n    a\n  when 2\n    b\n  else\n    c\n  end\nend\n",
            3,
        ),
        ("def f(a)\n  a ? g : h\nend\n", 2),
        ("def f(a, b)\n  if a && b\n    g\n  end\nend\n", 3),
    ];
    for (src, want) in cases {
        let i = Indexed::new(&registry, "ruby", src);
        assert_eq!(i.only_metric(npath), want, "{src}");
    }
}

// Bash holds a loop's commands in a `do_group` and a `case` arm's in the item itself, so
// loops and case statements follow the same NPath arithmetic as other grammars. An `if`
// arm has no node of its own and still adds no path.
#[test]
fn npath_reads_bash_loops_and_cases() {
    let registry = Registry::new();
    let cases = [
        ("f() {\n  while a; do g; done\n}\n", 2),
        ("f() {\n  until a; do g; done\n}\n", 2),
        ("f() {\n  for x in a b; do g; done\n}\n", 2),
        ("f() {\n  for ((i = 0; i < 3; i++)); do g; done\n}\n", 2),
        (
            "f() {\n  for x in a; do g; done\n  for y in b; do h; done\n}\n",
            4,
        ),
        (
            "f() {\n  for x in a; do\n    while b; do g; done\n  done\n}\n",
            3,
        ),
        (
            "f() {\n  case $x in\n    a) g ;;\n    b) h ;;\n    *) k ;;\n  esac\n}\n",
            3,
        ),
        ("f() {\n  case $x in\n    a) g ;;\n  esac\n}\n", 1),
    ];
    for (src, want) in cases {
        let i = Indexed::new(&registry, "bash", src);
        assert_eq!(i.only_metric(npath), want, "{src}");
    }
}
