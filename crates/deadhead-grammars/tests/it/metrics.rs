use crate::support::indexer;

use std::path::Path;

use deadhead_core::{
    FileView, Unit, boolean_complexity, cognitive_complexity, cyclomatic, fan_out, function_length,
    local_count, nesting_depth, npath, parameter_count, return_count,
};
use deadhead_grammars::Registry;
use deadhead_testkit::scan::bundled;
use indexer::{Indexed, Indexer, each_fixture};

impl Indexed {
    /// The only unit, asserting there is one.
    fn only(&self) -> &Unit {
        assert_eq!(self.index.units().len(), 1, "{}", self.source);
        &self.index.units()[0]
    }

    /// `metric` over the only unit.
    fn only_metric(&self, metric: Metric) -> usize {
        metric(&self.view(), self.only())
    }

    /// `metric` over the first unit.
    fn first_metric(&self, metric: Metric) -> usize {
        metric(&self.view(), &self.index.units()[0])
    }

    /// The largest `metric` over any unit, 0 with none.
    fn widest_metric(&self, metric: Metric) -> usize {
        let view = self.view();
        self.index
            .units()
            .iter()
            .map(|u| metric(&view, u))
            .max()
            .unwrap_or(0)
    }

    /// Each of `metrics` over the only unit.
    fn only_metrics<const N: usize>(&self, metrics: [Metric; N]) -> [usize; N] {
        metrics.map(|m| self.only_metric(m))
    }

    /// Each of `metrics` over the first unit.
    fn first_metrics<const N: usize>(&self, metrics: [Metric; N]) -> [usize; N] {
        metrics.map(|m| self.first_metric(m))
    }
}

/// A per-unit metric.
type Metric = fn(&FileView<'_>, &Unit) -> usize;

/// Asserts `metric` over the unit `unit` picks, [`Indexed::only_metric`] or
/// [`Indexed::first_metric`], in each `(language, source, expected)` case.
#[track_caller]
fn assert_metric(
    unit: fn(&Indexed, Metric) -> usize,
    metric: Metric,
    cases: &[(&str, &str, usize)],
) {
    let registry = Registry::new();
    for &(lang, src, want) in cases {
        let i = Indexed::new(&registry, lang, src);
        assert_eq!(unit(&i, metric), want, "{lang}: {src}");
    }
}

/// [`assert_metric`] over cases all in `lang`, each a `(source, expected)` pair.
#[track_caller]
fn assert_metric_in(
    unit: fn(&Indexed, Metric) -> usize,
    metric: Metric,
    lang: &str,
    cases: &[(&str, usize)],
) {
    let cases: Vec<(&str, &str, usize)> = cases.iter().map(|&(src, n)| (lang, src, n)).collect();
    assert_metric(unit, metric, &cases);
}

/// Asserts `metrics` over the only unit of each of `sources`, read as `lang`.
#[track_caller]
fn assert_only_metrics<const N: usize>(
    lang: &str,
    metrics: [Metric; N],
    sources: &[&str],
    want: [usize; N],
) {
    let registry = Registry::new();
    for source in sources {
        let got = Indexed::new(&registry, lang, source).only_metrics(metrics);
        assert_eq!(got, want, "{source}");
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
    assert_only_metrics(
        "bash",
        [cyclomatic, cognitive_complexity, nesting_depth],
        &[
            "f() {\n  for ((i = 0; i < 3; i++)); do\n    for ((j = 0; j < 3; j++)); do g; done\n  done\n}\n",
            "f() {\n  for x in a; do\n    for y in b; do g; done\n  done\n}\n",
        ],
        [3, 3, 2],
    );
}

#[test]
fn rust_while_let_is_a_loop() {
    assert_only_metrics(
        "rust",
        [cyclomatic],
        &["fn f(){ while let Some(x)=it.next() { g(x); } }"],
        [2],
    );
}

#[test]
fn ruby_modifier_forms_branch_like_their_blocks() {
    // A guard clause `return 0 unless a` reads like C's `if (!a) return 0;`.
    assert_only_metrics(
        "ruby",
        [cyclomatic, cognitive_complexity, nesting_depth],
        &[
            "def f(a)\n  return 0 unless a\n  return 1 if a > 1\n  a += 1 while a < 3\n  a -= 1 until a < 2\n  Integer(a) rescue 0\nend\n",
        ],
        [6, 5, 1],
    );
}

#[test]
fn cpp_alternative_operators_short_circuit() {
    assert_only_metrics(
        "cpp",
        [cyclomatic, cognitive_complexity, boolean_complexity],
        &["int f(int a, int b) { return a and b or a; }"],
        [3, 2, 2],
    );
}

#[test]
fn cpp_rvalue_reference_is_no_short_circuit() {
    assert_only_metrics(
        "cpp",
        [cyclomatic, cognitive_complexity, boolean_complexity],
        &[
            "void rv(int&& a, int b) { }",
            "template <class T> void fw(T&& x) { }",
            "void rv(int and a) { }",
        ],
        [1, 0, 0],
    );
}

#[test]
fn npath_counts_a_branch_or_loop_as_two_paths() {
    assert_metric(
        Indexed::only_metric,
        npath,
        &[
            ("c", "int f(int x){ if(x>0){a();} }", 2),
            ("c", "int f(int x){ if(x>0){a();}else{b();} }", 2),
            ("c", "int f(int x){ while(x>0){a();} }", 2),
            ("c", "int f(int x){ return x>0?a():b(); }", 2),
            ("php", "<?php function f($x){ return $x>0?a():b(); }", 2),
            (
                "php",
                "<?php function f($xs){ foreach($xs as $x){ g($x); } }",
                2,
            ),
        ],
    );
}

// A Zig payload binds the value an arm sees, so it is neither an arm nor the condition.
#[test]
fn npath_reads_a_zig_payload_as_neither_arm_nor_condition() {
    assert_metric_in(
        Indexed::only_metric,
        npath,
        "zig",
        &[
            ("fn f(o: ?i32) i32 { return if (o) |v| v else 0; }", 2),
            (
                "fn f(e: anyerror!i32) i32 { return if (e) 1 else |err| g(err); }",
                2,
            ),
            (
                "fn f(e: anyerror!i32) i32 { return if (e) |v| v else |err| g(err); }",
                2,
            ),
            (
                "fn f(e: anyerror!i32, c: bool) i32 { return if (e) |v| v else |_| if (c) 1 else 2; }",
                3,
            ),
        ],
    );
}

#[test]
fn npath_counts_each_arm_of_a_switch() {
    assert_metric(
        Indexed::only_metric,
        npath,
        &[
            (
                "c",
                "int f(int x){ switch(x){case 1:a();break;case 2:b();break;default:c();} }",
                3,
            ),
            (
                "go",
                "func f(x int){ switch x { case 1: a(); default: b() } }",
                2,
            ),
            (
                "java",
                "class C{ void f(int x){ switch(x){ case 1: a(); break; default: b(); } } }",
                2,
            ),
            (
                "javascript",
                "function f(x){ switch(x){ case 1: a(); break; default: b(); } }",
                2,
            ),
            ("rust", "fn f(x: i32){ match x { 1 => a(), _ => b() } }", 2),
        ],
    );
}

#[test]
fn npath_counts_a_short_circuit_as_a_path() {
    assert_metric(
        Indexed::only_metric,
        npath,
        &[("c", "int f(int x){ if(x>0&&x<9){a();} }", 3)],
    );
}

#[test]
fn npath_counts_each_handler_of_a_try() {
    assert_metric(
        Indexed::only_metric,
        npath,
        &[
            ("cpp", "int f(){ try{a();}catch(...){b();} return 0; }", 2),
            (
                "java",
                "class C{ void f(){ try{a();}catch(Exception e){b();}finally{c();} } }",
                3,
            ),
            ("typescript", "function f(){ try{a();}catch(e){b();} }", 2),
        ],
    );
}

#[test]
fn npath_counts_each_link_of_an_else_if_chain() {
    assert_metric(
        Indexed::only_metric,
        npath,
        &[
            (
                "go",
                "func f(x int){ if x>0 {a()} else if x<0 {b()} else {c()} }",
                3,
            ),
            (
                "rust",
                "fn f(x: i32){ if x>0 { a(); } else if x<0 { b(); } else { c(); } }",
                3,
            ),
        ],
    );
}

// An arm written as a bare statement, with no block around it, is a path like a block arm:
// a call, a switch, or a loop whose own body is bare.
#[test]
fn npath_counts_a_bare_statement_arm_as_a_path() {
    let c_like = [
        ("if(c) a();", 2),
        ("if(c) a(); else b();", 2),
        ("if(c) switch(x){case 1:a();break;default:b();}", 3),
        (
            "if(c) a(); else switch(x){case 1:a();break;default:b();}",
            3,
        ),
        ("if(c) while(x) a();", 3),
        ("if(c) if(x) a();", 3),
        ("while(x) switch(x){case 1:a();break;default:b();}", 3),
        ("for(;x;) if(c) a();", 3),
        ("do if(c) a(); while(x);", 3),
        ("if(c);", 2),
        ("if(c); else if(x) a();", 3),
    ];
    let mut cases = Vec::new();
    for (lang, open, close) in [
        ("c", "int f(int c,int x){ ", " return 0; }"),
        ("cpp", "int f(int c,int x){ ", " return 0; }"),
        ("javascript", "function f(c,x){ ", " }"),
        ("typescript", "function f(c,x){ ", " }"),
        ("java", "class C{ void f(boolean c,int x){ ", " } }"),
        ("csharp", "class C{ void f(bool c,int x){ ", " } }"),
    ] {
        for (body, want) in c_like {
            cases.push((lang, format!("{open}{body}{close}"), want));
        }
    }
    let others = [
        ("php", "<?php function f($c){ if($c) a(); }", 2),
        ("php", "<?php function f($c,$d){ if($c) if($d) a(); }", 3),
        ("php", "<?php function f($c){ if($c) a(); else b(); }", 2),
        (
            "php",
            "<?php function f($c,$x){ if($c) switch($x){ case 1: a(); break; default: b(); } }",
            3,
        ),
        ("php", "<?php function f($c){ if($c): a(); endif; }", 2),
        (
            "php",
            "<?php function f($c,$d){ if($c): a(); elseif($d): b(); endif; }",
            3,
        ),
        (
            "php",
            "<?php function f($xs,$c){ foreach($xs as $x) if($c) a(); }",
            3,
        ),
        ("zig", "fn f(c: bool) void { if (c) a(); }", 2),
        ("zig", "fn f(c: bool) void { if (c) a() else b(); }", 2),
        (
            "zig",
            "fn f(c: i32, x: bool) void { while (x) switch (c) { 1 => a(), else => b() }; }",
            3,
        ),
        (
            "zig",
            "fn f(c: bool, x: i32) void { if (c) switch (x) { 1 => a(), else => b() }; }",
            3,
        ),
        (
            "zig",
            "fn f(c: bool, d: bool) void { if (c) if (d) a(); }",
            3,
        ),
        (
            "zig",
            "fn f(c: bool, d: bool) void { if (c) if (d) a() else b(); }",
            3,
        ),
        (
            "zig",
            "fn f(c: bool, d: bool) void { while (c) if (d) a(); }",
            3,
        ),
        (
            "zig",
            "fn f(xs: []i32, c: bool) void { for (xs) |x| if (c) a(x); }",
            3,
        ),
        (
            "zig",
            "fn f(o: ?i32, c: bool) void { if (c) if (o) |v| a(v); }",
            3,
        ),
    ];
    cases.extend(others.map(|(lang, src, want)| (lang, src.to_owned(), want)));
    let cases: Vec<(&str, &str, usize)> = cases
        .iter()
        .map(|(lang, src, want)| (*lang, src.as_str(), *want))
        .collect();
    assert_metric(Indexed::only_metric, npath, &cases);
}

/// Asserts each three-way switch, whose second case holds an `if`, scores a cognitive
/// complexity of 3 and the cyclomatic complexity its case gives.
#[track_caller]
fn assert_switch_scores(cases: &[(&str, &str, usize)]) {
    let cognitive: Vec<_> = cases.iter().map(|&(lang, src, _)| (lang, src, 3)).collect();
    assert_metric(Indexed::only_metric, cognitive_complexity, &cognitive);
    assert_metric(Indexed::only_metric, cyclomatic, cases);
}

#[test]
fn cognitive_complexity_scores_a_switch_once_not_per_case() {
    // SonarSource adds one for the switch and nothing per case, and the switch nests what
    // its cases hold. Each is a three-way switch whose second case holds an `if`: switch(1)
    // + if(1 + 1 nesting) = 3. Cyclomatic still counts each case but the default as a path.
    assert_switch_scores(&[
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
            "typescript",
            "function f(x: number, y: boolean){ switch(x){ case 1: a(); break; case 2: if (y) { b(); } break; default: c(); } }\n",
            4,
        ),
    ]);
}

// Bash's `case`, Go's brace-light `switch` and Ruby's `case`/`when` score the same way.
#[test]
fn cognitive_complexity_scores_a_case_statement_once_not_per_branch() {
    assert_switch_scores(&[
        (
            "bash",
            "f() {\n  case \"$1\" in\n    a) echo a ;;\n    b) if [ -n \"$2\" ]; then echo b; fi ;;\n    *) echo c ;;\n  esac\n}\n",
            4,
        ),
        (
            "go",
            "func f(x int, y bool) {\n\tswitch x {\n\tcase 1:\n\t\ta()\n\tcase 2:\n\t\tif y {\n\t\t\tb()\n\t\t}\n\tdefault:\n\t\tc()\n\t}\n}\n",
            4,
        ),
        (
            "ruby",
            "def f(x, y)\n  case x\n  when 1\n    a\n  when 2\n    if y\n      b\n    end\n  else\n    c\n  end\nend\n",
            4,
        ),
    ]);
}

// A pattern match scores as the switch above does, arm for case.
#[test]
fn cognitive_complexity_scores_a_match_once_not_per_arm() {
    assert_switch_scores(&[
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
            "def f(x, y)\n  case x\n  in 1\n    a\n  in 2\n    if y\n      b\n    end\n  else\n    c\n  end\nend\n",
            4,
        ),
        (
            "rust",
            "fn f(x: i32, y: bool){ match x { 1 => a(), 2 => if y { b() }, _ => c() } }\n",
            4,
        ),
    ]);
}

// A switch is itself a decision that pays the nesting it sits under: if(1) + switch(2).
#[test]
fn a_switch_pays_the_nesting_it_sits_under() {
    assert_only_metrics(
        "typescript",
        [cognitive_complexity],
        &[
            "function f(x: number, y: boolean){ if (y) { switch(x){ case 1: a(); break; case 2: b(); break; } } }\n",
        ],
        [3],
    );
}

// The default arm is no decision in any spelling; a guarded wildcard still is.
#[test]
fn a_default_arm_is_no_decision() {
    assert_metric(
        Indexed::only_metric,
        cyclomatic,
        &[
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
        ],
    );
}

// A Rust match is exhaustive, so its last arm is the default however it is spelled: a match
// scores as the `if let ... else` it replaces, and a binding catch-all as a `_`.
#[test]
fn an_exhaustive_rust_match_takes_its_last_arm_as_the_default() {
    assert_metric_in(
        Indexed::only_metric,
        cyclomatic,
        "rust",
        &[
            (
                "fn f(x: Option<u8>) -> u8 { match x { Some(v) => v, None => 0 } }\n",
                2,
            ),
            (
                "fn f(x: Option<u8>) -> u8 { if let Some(v) = x { v } else { 0 } }\n",
                2,
            ),
            (
                "fn f(x: u8) -> u8 { match x { 0 => 1, 1 => 2, n => n } }\n",
                3,
            ),
            (
                "fn f(x: u8) -> u8 {\n    match x {\n        0 => 1,\n        // the rest\n        n => n,\n    }\n}\n",
                2,
            ),
        ],
    );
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
        (
            "zig",
            "fn f(a: bool) void { if (a) { } else if (a) { } else if (a) { if (a) { } } }",
        ),
        (
            "csharp",
            "class F { void f(bool a) { if (a) { } else if (a) { } else if (a) { if (a) { } } } }",
        ),
        // Swift's grammar writes no node for empty braces, so its branches each hold a call.
        (
            "swift",
            "func f(_ a: Bool) { if a { g() } else if a { g() } else if a { if a { g() } } }",
        ),
    ];
    for (lang, src) in cases {
        let i = Indexed::new(&registry, lang, src);
        let got = i.first_metrics([nesting_depth, cognitive_complexity, cyclomatic, npath]);
        assert_eq!(got, [2, 5, 5, 5], "{lang}");
    }
}

// Zig writes an `if` as an expression too, whose `else if` continues the chain as the
// statement's does.
#[test]
fn a_zig_else_if_expression_chain_reads_like_an_elif_chain() {
    let registry = Registry::new();
    let src = "fn f(a: bool) i32 {\n    return if (a) 1 else if (a) 2 else if (a) (if (a) 3 else 4) else 5;\n}\n";
    let i = Indexed::new(&registry, "zig", src);
    let got = i.first_metrics([nesting_depth, cognitive_complexity, cyclomatic]);
    assert_eq!(got, [2, 5, 5]);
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
        lang: "elixir",
        src: "def f(x, y) do\n  # TODO\n  if x > 0 and y > 0 do\n    for i <- [1, 2], do: i\n  end\n  0\nend\n",
        cyclomatic: 4,
        cognitive: 4,
        params: 2,
        nesting: 2,
        length: 7,
        boolean: 1,
        returns: 0,
        catches: 0,
        stubs: 1,
    },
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
    assert_metric(
        Indexed::first_metric,
        parameter_count,
        &[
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
        ],
    );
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
    assert_metric(
        Indexed::first_metric,
        parameter_count,
        &[
            ("python", "def f(self, a, /, b, *, c):\n    return a\n", 3),
            ("python", "def f(a, /):\n    return a\n", 1),
            ("c", "int f(void) { return 0; }", 0),
            ("cpp", "int f(void) { return 0; }", 0),
            ("c", "int f(void *p) { return 0; }", 1),
        ],
    );
}

#[test]
fn parameter_count_skips_a_python_methods_receiver() {
    assert_metric_in(
        Indexed::widest_metric,
        parameter_count,
        "python",
        &[
            // A method's first parameter is its receiver, whatever its name.
            ("class A:\n    def m(self, a, b):\n        return a\n", 2),
            ("class A:\n    def m(this: 'A', a):\n        return a\n", 1),
            (
                "class A:\n    def m(  # note\n        self, a\n    ):\n        return a\n",
                1,
            ),
            (
                "class A:\n    @classmethod\n    def m(cls, a):\n        return a\n",
                1,
            ),
            (
                "class A:\n    @property\n    def m(self):\n        return 1\n",
                0,
            ),
        ],
    );
}

#[test]
fn parameter_count_reads_no_receiver_where_python_has_none() {
    assert_metric_in(
        Indexed::widest_metric,
        parameter_count,
        "python",
        &[
            // A static method has no receiver, and a function outside a class none either.
            (
                "class A:\n    @staticmethod\n    def m(a, b):\n        return a\n",
                2,
            ),
            // A comment after the decorator sits inside it and leaves it a static method.
            (
                "class A:\n    @staticmethod  # pragma: no cover\n    def m(a, b):\n        return a\n",
                2,
            ),
            (
                "class A:\n    @builtins.staticmethod  # note\n    def m(a, b):\n        return a\n",
                2,
            ),
            ("def f(self, a):\n    return a\n", 2),
            // A nested function inside a method is no method.
            (
                "class A:\n    def m(self):\n        def g(x, y):\n            return x\n        return g\n",
                2,
            ),
        ],
    );
}

#[test]
fn parameter_count_skips_a_methods_receiver() {
    assert_metric(
        Indexed::widest_metric,
        parameter_count,
        &[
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
        ],
    );
}

#[test]
fn parameter_count_stops_at_rubys_keyword_region() {
    // As at Python's `*args`: a splat, keyword, hash-splat, block or forwarding parameter
    // is passed by name or outside the positional list.
    assert_metric_in(
        Indexed::first_metric,
        parameter_count,
        "ruby",
        &[
            (
                "def f(a, b = 1, *rest, c:, d: 2, **opts, &blk)\n  a\nend\n",
                2,
            ),
            ("def f(a, c:)\n  a\nend\n", 1),
            ("def f(a, &blk)\n  a\nend\n", 1),
            ("def f(a, ...)\n  a\nend\n", 1),
            ("def f(a, b)\n  a\nend\n", 2),
        ],
    );
}

#[test]
fn parameter_count_reads_the_definitions_own_list() {
    // A function type in a generic bound or a return type, and a nested callable, carry
    // parameter lists of their own ahead of or in place of the signature's.
    assert_metric(
        Indexed::first_metric,
        parameter_count,
        &[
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
        ],
    );
}

#[test]
fn local_count_across_languages() {
    assert_metric(
        Indexed::first_metric,
        local_count,
        &[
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
        ],
    );
}

#[test]
fn fan_out_across_languages() {
    assert_metric(
        Indexed::first_metric,
        fan_out,
        &[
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
        ],
    );
}

#[test]
fn every_fixture_unit_reads_every_metric() {
    each_fixture(read_every_metric);
}

/// Reads every metric of every unit of the file at `path`, asserting each unit has a path.
fn read_every_metric(indexer: &mut Indexer, path: &Path) {
    let source = std::fs::read_to_string(path).unwrap();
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
        let got = i.only_metrics([cyclomatic, cognitive_complexity, boolean_complexity]);
        assert_eq!(got, [3, 1, 2], "{language}");
    }
    let i = Indexed::new(&registry, "javascript", "function f(a) { return a?.b?.c; }");
    assert_eq!(i.only_metric(cyclomatic), 1);
}

// Cognitive complexity after SonarSource: a `try` adds no nesting and its body reads at the
// depth around it, while a `catch` costs one plus that depth and nests its own body.
/// (language, an `if` inside the try body, an `if` inside the handler)
const TRY_CASES: [(&str, &str, &str); 8] = [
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

/// Which block of a [`TRY_CASES`] function holds the `if`.
#[derive(Clone, Copy)]
enum IfIn {
    Body,
    Handler,
}

/// Asserts the cognitive complexity and nesting depth of each [`TRY_CASES`] function that
/// holds its `if` in `block`.
#[track_caller]
fn assert_try_scores(block: IfIn, want: [usize; 2]) {
    let registry = Registry::new();
    for (language, in_try, in_catch) in TRY_CASES {
        let src = match block {
            IfIn::Body => in_try,
            IfIn::Handler => in_catch,
        };
        let got = Indexed::new(&registry, language, src)
            .only_metrics([cognitive_complexity, nesting_depth]);
        assert_eq!(got, want, "{language}: {src}");
    }
}

#[test]
fn a_try_body_reads_at_the_depth_around_it() {
    assert_try_scores(IfIn::Body, [2, 1]);
}

#[test]
fn a_try_nests_only_its_handler() {
    assert_try_scores(IfIn::Handler, [3, 2]);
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
        // Swift holds no parameter list, so its name's line opens the signature.
        (
            "swift",
            "@discardableResult\n@MainActor\npublic func f() -> Int {\n  1\n}\n",
            3,
        ),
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
    assert_metric(
        Indexed::only_metric,
        npath,
        &cases.map(|(src, want)| ("ruby", src, want)),
    );
}

// Bash holds a loop's commands in a `do_group` and a `case` arm's in the item itself, so
// loops and case statements follow the same NPath arithmetic as other grammars. An `if`
// arm has no node of its own and adds no path unless it holds one of those.
#[test]
fn npath_reads_bash_loops_and_cases() {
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
        (
            "f() {\n  if a; then\n    if b; then\n      for x in c; do g; done\n    fi\n  fi\n}\n",
            4,
        ),
        (
            "f() {\n  if a; then g\n  elif b; then\n    for x in c; do h; done\n  fi\n}\n",
            4,
        ),
    ];
    assert_metric(
        Indexed::only_metric,
        npath,
        &cases.map(|(src, want)| ("bash", src, want)),
    );
}

// A `case` arm that binds the whole value, `_` or `other`, and a `cond` arm on a truthy
// literal such as `true` or `:else` match every value, so neither is a decision. A `case` arm
// on `true`, `false` or `nil` is one, and so is a `cond` arm on `:nil`.
#[test]
fn an_elixir_catch_all_arm_is_no_decision() {
    assert_metric_in(
        Indexed::only_metric,
        cyclomatic,
        "elixir",
        &[
            (
                "def f(x) do\n  case x do\n    1 -> :a\n    _ -> :b\n  end\nend\n",
                2,
            ),
            (
                "def f(x) do\n  case x do\n    1 -> :a\n    other -> other\n  end\nend\n",
                2,
            ),
            (
                "def f(x) do\n  case x do\n    1 -> :a\n    2 -> :b\n  end\nend\n",
                3,
            ),
            (
                "def f(x) do\n  cond do\n    x > 1 -> :a\n    true -> :b\n  end\nend\n",
                2,
            ),
            (
                "def f(x) do\n  cond do\n    x > 1 -> :a\n    :else -> :b\n  end\nend\n",
                2,
            ),
            (
                "def f(x) do\n  cond do\n    x > 1 -> :a\n    1 -> :b\n  end\nend\n",
                2,
            ),
            (
                "def f(x) do\n  cond do\n    x > 1 -> :a\n    :nil -> :b\n  end\nend\n",
                3,
            ),
            (
                "def f(x) do\n  case x do\n    true -> 1\n    false -> 2\n  end\nend\n",
                3,
            ),
            (
                "def f(x) do\n  case x do\n    nil -> 1\n    _ -> 2\n  end\nend\n",
                2,
            ),
        ],
    );
}

// A default, a pattern and a guard each leave one parameter per argument.
#[test]
fn elixir_parameter_count_reads_one_per_argument() {
    assert_metric_in(
        Indexed::only_metric,
        parameter_count,
        "elixir",
        &[
            ("def f(a, b \\\\ 1), do: a\n", 2),
            ("def f(%{k: v}, [h | t]), do: {v, h, t}\n", 2),
            ("def f(a, b) when a > b, do: a\n", 2),
            ("def f, do: 1\n", 0),
        ],
    );
}

// Several grammars write no node for an empty `then` arm, so the `else if` comes first; the
// empty arm is still a path.
#[test]
fn npath_counts_an_empty_then_arm_before_an_else_if() {
    assert_metric(
        Indexed::only_metric,
        npath,
        &[
            (
                "swift",
                "func f(c: Bool, d: Bool) { if c { } else if d { g() } }",
                3,
            ),
            (
                "lua",
                "function f(c, d) if c then elseif d then g() end end",
                3,
            ),
            (
                "julia",
                "function f(c, d)\n  if c\n  elseif d\n    g()\n  end\nend\n",
                3,
            ),
            (
                "ruby",
                "def f(c, d)\n  if c\n  elsif d\n    g\n  end\nend\n",
                3,
            ),
        ],
    );
}
