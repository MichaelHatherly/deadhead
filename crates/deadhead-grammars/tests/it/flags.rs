use crate::support::indexer;

use deadhead_core::{ConceptName, FileView, GrammarSource, NodeId, broad_catches};
use deadhead_grammars::Registry;
use deadhead_testkit::scan::bundled;
use indexer::Indexer;

type Flag = fn(&FileView<'_>) -> Vec<NodeId>;

fn unused_parameters(view: &FileView<'_>) -> Vec<NodeId> {
    bundled("unused_parameter", view)
}

fn shadowed_variables(view: &FileView<'_>) -> Vec<NodeId> {
    bundled("shadowed_variable", view)
}

fn unused_locals(view: &FileView<'_>) -> Vec<NodeId> {
    bundled("unused_local", view)
}

fn identical_operands(view: &FileView<'_>) -> Vec<NodeId> {
    bundled("identical_operands", view)
}

fn duplicate_branches(view: &FileView<'_>) -> Vec<NodeId> {
    bundled("duplicate_branches", view)
}

fn empty_bodies(view: &FileView<'_>) -> Vec<NodeId> {
    bundled("empty_body", view)
}

fn unreachable_statements(view: &FileView<'_>) -> Vec<NodeId> {
    bundled("unreachable_after_jump", view)
}

fn trivial_wrappers(view: &FileView<'_>) -> Vec<NodeId> {
    bundled("trivial_wrapper", view)
}

fn empty_catches(view: &FileView<'_>) -> Vec<NodeId> {
    bundled("empty_catch", view)
}

fn returns_in_finally(view: &FileView<'_>) -> Vec<NodeId> {
    bundled("return_in_finally", view)
}

/// Asserts `flag` hits `expected` nodes in each `(language, source, expected)` case.
fn check(flag: Flag, cases: &[(&str, &str, usize)]) {
    let registry = Registry::new();
    for &(lang, src, expected) in cases {
        let (tree, index) = Indexer::new(registry.language(lang).unwrap()).index(src);
        let got = flag(&FileView::new(&tree, &index, src)).len();
        assert_eq!(got, expected, "{lang}: {src}");
    }
}

/// [`check`] over cases all in `lang`, each a `(source, expected)` pair.
fn check_in(flag: Flag, lang: &str, cases: &[(&str, usize)]) {
    let cases: Vec<(&str, &str, usize)> = cases.iter().map(|&(src, n)| (lang, src, n)).collect();
    check(flag, &cases);
}

#[test]
fn identical_operands_across_languages() {
    check(
        identical_operands,
        &[
            ("javascript", "y = x === x", 1),
            ("ruby", "y = a && a", 1),
            // `x / x` builds a NaN or an identity; an equality check still fires.
            ("c", "int f() { return x / x; }", 0),
            // `x - x` builds a zero that is NaN when `x` is infinite or NaN.
            ("c", "double f() { return (x - x) / (x - x); }", 0),
            ("c", "int f() { return x == x; }", 1),
        ],
    );
}

#[test]
fn duplicate_branches_across_languages() {
    check(
        duplicate_branches,
        &[
            ("javascript", "if (c) { a(); } else { a(); }", 1),
            ("javascript", "if (c) { a(); } else { b(); }", 0),
            // tree-sitter-bash parses an arithmetic command `(( ))` as a compound statement,
            // like a `{ }` group, but it is a command and no arm's body.
            (
                "bash",
                "f() {\n  case $x in\n    a) ((++i)); g ;;\n    b) ((++i)); h ;;\n  esac\n}\n",
                0,
            ),
            // A switch arm holds statements or an expression, a block only sometimes, so a switch
            // is never compared: two empty block arms beside a different arm are no duplicates.
            (
                "javascript",
                "function f(x) { switch (x) { case 1: { } break; case 2: { } break; default: g(x); } }",
                0,
            ),
            (
                "typescript",
                "function f(x) { switch (x) { case 1: { } break; case 2: { } break; default: g(x); } }",
                0,
            ),
            (
                "php",
                "<?php function f($x) { switch ($x) { case 1: { } break; case 2: { } break; default: g($x); } }",
                0,
            ),
            (
                "java",
                "class A { void f(int x) { switch (x) { case 1 -> {} case 2 -> {} default -> g(x); } } }",
                0,
            ),
            (
                "go",
                "package p\nfunc f(x int) {\n\tswitch x {\n\tcase 1:\n\t\t{\n\t\t}\n\tcase 2:\n\t\t{\n\t\t}\n\tdefault:\n\t\tg(x)\n\t}\n}\n",
                0,
            ),
            (
                "bash",
                "f() {\n  case $x in\n    a) { :; } ;;\n    b) { :; } ;;\n    *) g ;;\n  esac\n}\n",
                0,
            ),
        ],
    );
}

// A chain or `case` with no default arm runs nothing for a value no arm takes, and an arm
// with no statements runs nothing, so the conditional still decides whether its code runs.
#[test]
fn duplicate_branches_need_a_closing_else_and_every_arm_filled() {
    check(
        duplicate_branches,
        &[
            (
                "ruby",
                "def f(x)\n  case x\n  when 1\n    g\n  when 2\n    g\n  end\nend\n",
                0,
            ),
            (
                "ruby",
                "def f(x)\n  case x\n  when 1\n    g\n  when 2\n    g\n  else\n    g\n  end\nend\n",
                1,
            ),
            (
                "ruby",
                "def f(x)\n  case x\n  when 1\n    g\n  when 2\n    g\n  when 3\n  else\n    g\n  end\nend\n",
                0,
            ),
            (
                "ruby",
                "def f(x)\n  case x\n  when 1\n    g\n  when 2\n    g\n  else\n  end\nend\n",
                0,
            ),
            (
                "python",
                "def f(c, d):\n    if c:\n        g()\n    elif d:\n        g()\n",
                0,
            ),
            (
                "python",
                "def f(c, d):\n    if c:\n        g()\n    elif d:\n        g()\n    else:\n        g()\n",
                1,
            ),
            (
                "julia",
                "function f(c, d)\n    if c\n        g()\n    elseif d\n        g()\n    end\nend\n",
                0,
            ),
            (
                "julia",
                "function f(c, d)\n    if c\n        g()\n    elseif d\n    else\n        g()\n    end\nend\n",
                0,
            ),
            (
                "julia",
                "function f(c, d)\n    if c\n        g()\n    elseif d\n        g()\n    else\n        g()\n    end\nend\n",
                1,
            ),
            (
                "lua",
                "function f(c, d)\n  if c then\n    g()\n  elseif d then\n    g()\n  end\nend\n",
                0,
            ),
            (
                "lua",
                "function f(c, d)\n  if c then\n    g()\n  elseif d then\n  else\n    g()\n  end\nend\n",
                0,
            ),
            (
                "lua",
                "function f(c, d)\n  if c then\n    g()\n  elseif d then\n    g()\n  else\n    g()\n  end\nend\n",
                1,
            ),
            (
                "julia",
                "function f(c, d)\n    if c\n    elseif d\n        g()\n    else\n        g()\n    end\nend\n",
                0,
            ),
            (
                "lua",
                "function f(c, d)\n  if c then\n  elseif d then\n    g()\n  else\n    g()\n  end\nend\n",
                0,
            ),
            (
                "bash",
                "f() {\n  if c; then { g; }; elif d; then { g; }; else { g; }; fi\n}\n",
                1,
            ),
            (
                "bash",
                "f() {\n  if c; then { g; }; elif d; then { g; }; fi\n}\n",
                0,
            ),
        ],
    );
}

// PHP chains `elseif` flat. An arm may be a bare statement or a `:` block, and compares with
// a braced one. An `else if` is an `if` of its own: only it is reported, never the chain
// around it.
#[test]
fn php_duplicate_branches() {
    check_in(
        duplicate_branches,
        "php",
        &[
            (
                "<?php function f($c, $d) { if ($c) { g(); } elseif ($d) { g(); } }",
                0,
            ),
            (
                "<?php function f($c, $d) { if ($c) { g(); } elseif ($d) { g(); } else { g(); } }",
                1,
            ),
            (
                "<?php function f($c, $d, $e) { if ($c) { g(); } elseif ($d) { g(); } else if ($e) { g(); } }",
                0,
            ),
            (
                "<?php function f($c, $d, $e) { if ($c) { g(); } elseif ($d) { g(); } else if ($e) { g(); } else { g(); } }",
                1,
            ),
            (
                "<?php function f($c, $d) { if ($c) g(); elseif ($d) g(); else g(); }",
                1,
            ),
            (
                "<?php function f($c, $d) { if ($c) { g(); } elseif ($d) { g(); } else g(); }",
                1,
            ),
            (
                "<?php function f($c, $d) { if ($c) g(); elseif ($d) g(); else h(); }",
                0,
            ),
            (
                "<?php function f($c, $d) { if ($c) { g(); } elseif ($d) { g(); } else h(); }",
                0,
            ),
            (
                "<?php function f($c) { if ($c): g(); else: g(); endif; }",
                1,
            ),
        ],
    );
}

// A `match` compares its `case` arms, and only with a default: `case _:` or a bare capture.
// A guard or a dotted value matches only some values.
#[test]
fn python_duplicate_branches_read_match_arms() {
    check_in(
        duplicate_branches,
        "python",
        &[
            (
                "def f(x):\n    match x:\n        case 1:\n            g()\n        case _:\n            g()\n",
                1,
            ),
            (
                "def f(x):\n    match x:\n        case 1:\n            g()\n        case y:\n            g()\n",
                1,
            ),
            (
                "def f(x):\n    match x:\n        case 1:\n            g()\n        case 2:\n            g()\n",
                0,
            ),
            (
                "def f(x):\n    match x:\n        case 1:\n            g()\n        case _ if x:\n            g()\n",
                0,
            ),
            (
                "def f(x):\n    match x:\n        case 1:\n            g()\n        case Color.RED:\n            g()\n",
                0,
            ),
            (
                "def f(x):\n    match x:\n        case 1:\n            g()\n        case _:\n            h()\n",
                0,
            ),
        ],
    );
}

#[test]
fn unreachable_statements_across_languages() {
    check(
        unreachable_statements,
        &[
            ("javascript", "function f() { return 1; g(); }", 1),
            ("javascript", "function f() { return 1; }", 0),
            // Go holds a block's statements in a `statement_list` under the block.
            (
                "go",
                "package p\nfunc f() int {\n\tx := 1\n\treturn x\n\tx = 2\n\treturn x\n}\n",
                1,
            ),
            (
                "go",
                "package p\nfunc f(xs []int) {\n\tfor range xs {\n\t\tbreak\n\t\tg()\n\t}\n}\n",
                1,
            ),
            ("go", "package p\nfunc f() int {\n\tg()\n\treturn 1\n}\n", 0),
            // PHP `throw` is an expression wrapped in a statement, still a terminator.
            (
                "php",
                "<?php function f() { throw new Exception(); g(); }",
                1,
            ),
        ],
    );
}

#[test]
fn a_goto_label_makes_the_code_after_it_reachable() {
    check(
        unreachable_statements,
        &[
            ("c", "int f() { return 1; fail: g(); return 0; }", 0),
            ("c", "int f() { return 1; h(); fail: g(); return 0; }", 1),
            ("cpp", "int f() { return 1; fail: g(); return 0; }", 0),
            (
                "go",
                "package p\nfunc f() int {\n\tgoto fail\n\treturn 1\nfail:\n\tg()\n\treturn 0\n}\n",
                0,
            ),
            ("php", "<?php function f() { return 1; fail: g(); }", 0),
            // A JavaScript label names a loop for `break`; nothing jumps to it from outside.
            ("javascript", "function f() { return 1; l: for (;;) {} }", 1),
        ],
    );
}

// Rust writes a jump as an expression inside an expression statement.
#[test]
fn a_rust_jump_statement_ends_its_block() {
    check_in(
        unreachable_statements,
        "rust",
        &[
            ("fn f() -> i32 { return 1; g(); }", 1),
            ("fn f() { loop { break; g(); } }", 1),
            ("fn f() { for x in y { continue; g(x); } }", 1),
            ("fn f() -> i32 { if c { return 1; } g(); 0 }", 0),
            ("fn f() -> i32 { g(); return 1; }", 0),
            // An attributed jump may be compiled out, as clap's `#[cfg(not(feature))]` is.
            (
                "fn f() -> i32 {\n    #[cfg(not(feature = \"a\"))]\n    return 1;\n    #[cfg(feature = \"a\")]\n    g()\n}\n",
                0,
            ),
        ],
    );
}

// A Go label names a loop for `break` and `continue` as often as a `goto` target, so only a
// label some `goto` in the function names makes the code after a jump reachable.
#[test]
fn a_go_loop_label_is_no_jump_target() {
    check_in(
        unreachable_statements,
        "go",
        &[
            (
                "package p\nfunc f() {\n\treturn\nl:\n\tfor {\n\t\tbreak l\n\t}\n}\n",
                1,
            ),
            (
                "package p\nfunc f() {\n\tgoto l\n\treturn\nl:\n\tfor {\n\t\tbreak l\n\t}\n}\n",
                0,
            ),
            // A `goto` in another function names a different label.
            (
                "package p\nfunc f() {\n\treturn\nl:\n\tg()\n}\nfunc h() {\n\tgoto l\nl:\n\tg()\n}\n",
                1,
            ),
        ],
    );
}

#[test]
fn preprocessor_lines_are_not_unreachable_code() {
    check(
        unreachable_statements,
        &[
            // A directive after a return runs nothing.
            ("c", "int f() { return 1;\n#undef X\n}\n", 0),
            ("cpp", "int f() { return 1;\n#pragma warning(pop)\n}\n", 0),
            // A conditional block holding only directives runs nothing either.
            (
                "cpp",
                "int f() { return 1;\n#if defined(A)\n#pragma warning(pop)\n#endif\n}\n",
                0,
            ),
            // Code inside a conditional block after a return is dead whenever compiled.
            ("c", "int f() { return 1;\n#ifdef A\ng();\n#endif\n}\n", 1),
            (
                "c",
                "int f() { return 1;\n#ifdef A\n#else\ng();\n#endif\n}\n",
                1,
            ),
            // tree-sitter ends a case at a directive, leaving the case's `break` beside the
            // next case label in the switch body; the label is a jump target.
            (
                "c",
                "int f(int t) { switch (t) { case 1:\n#ifdef A\nif (t) return 2;\n#endif\nbreak; case 2: g(); } return 0; }\n",
                0,
            ),
            (
                "cpp",
                "int f(int t) { switch (t) { case 1:\n#ifdef A\nif (t) return 2;\n#endif\nbreak; case 2: g(); } return 0; }\n",
                0,
            ),
        ],
    );
    check_in(
        trivial_wrappers,
        "c",
        &[
            ("int f(int a) { return g(a); }\n", 1),
            ("int f(int a) {\n#pragma inline\nreturn g(a); }\n", 1),
            (
                "int f(int a) {\n#ifdef A\nreturn g(a);\n#else\nreturn h(a);\n#endif\n}\n",
                0,
            ),
        ],
    );
}

#[test]
fn trivial_wrapper_reads_a_body_nested_in_a_body() {
    check(
        trivial_wrappers,
        &[
            // Go holds a block's statements in a `statement_list` under the block.
            (
                "go",
                "package p\nfunc f(x int) int {\n\treturn g(x)\n}\n",
                1,
            ),
            ("go", "package p\nfunc f(x int) {\n\tg(x)\n}\n", 1),
            (
                "go",
                "package p\nfunc f(x int) int {\n\tx++\n\treturn g(x)\n}\n",
                0,
            ),
            // Rust's explicit return is an expression inside an expression statement.
            ("rust", "fn f(x: i32) -> i32 { return g(x); }", 1),
            ("rust", "fn f(x: i32) -> i32 { g(x) }", 1),
            ("rust", "fn f(x: i32) -> i32 { return -g(x); }", 0),
        ],
    );
}

// A body that raises, throws, panics or exits leaves rather than delegates, even when the
// value it throws is built by a call.
#[test]
fn trivial_wrapper_skips_a_body_that_leaves() {
    check(
        trivial_wrappers,
        &[
            ("python", "def f(a):\n    raise ValueError(a)\n", 0),
            ("python", "def f(a):\n    return g(a)\n", 1),
            ("cpp", "int f(int a) { throw std::runtime_error(a); }", 0),
            ("go", "package p\nfunc f(x int) {\n\tpanic(g(x))\n}\n", 0),
            ("rust", "fn f(x: i32) { panic!(\"{x}\"); }", 0),
            ("bash", "f() {\n  exit 1\n}\n", 0),
            ("bash", "f() {\n  g \"$@\"\n}\n", 1),
        ],
    );
}

// A call carrying a block or closure that branches, loops or handles is the function's logic,
// so only a block holding no control flow leaves the call a delegation.
#[test]
fn trivial_wrapper_skips_a_call_whose_block_holds_control_flow() {
    check(
        trivial_wrappers,
        &[
            (
                "ruby",
                "def f\n  @xs.each do |x|\n    begin\n      x.close\n    rescue IOError\n    end\n  end\nend\n",
                0,
            ),
            (
                "ruby",
                "def f\n  @xs.each { |x| x.close unless x.closed? }\nend\n",
                0,
            ),
            ("ruby", "def f\n  @xs.map { |k| self[k] }\nend\n", 1),
            (
                "javascript",
                "function f(o) {\n  KEYS.forEach((k) => {\n    if (o[k]) { g(k); }\n  });\n}\n",
                0,
            ),
            (
                "javascript",
                "function f(xs) {\n  return xs.map((x) => x.id);\n}\n",
                1,
            ),
            (
                "rust",
                "fn f(xs: &[i32]) {\n    xs.iter().for_each(|x| for _ in 0..*x { g(); });\n}\n",
                0,
            ),
            ("python", "def f(a):\n    return g(a or b)\n", 1),
        ],
    );
}

// A block or closure holding several statements is the function's logic too; one holding a
// single statement still delegates. A comment counts as a statement, as in the unit's body.
#[test]
fn trivial_wrapper_skips_a_call_whose_block_holds_several_statements() {
    check(
        trivial_wrappers,
        &[
            (
                "ruby",
                "def f\n  with_mutex do\n    t = @a\n    @a = 0\n  end\nend\n",
                0,
            ),
            (
                "ruby",
                "def f\n  with_mutex do\n    @a = 0\n  end\nend\n",
                1,
            ),
            ("ruby", "def f\n  with_mutex { t = @a; @a = 0 }\nend\n", 0),
            ("ruby", "def f\n  with_mutex { @a = 0 }\nend\n", 1),
            (
                "javascript",
                "function f() {\n  describe('x', () => {\n    it('a', g);\n    it('b', h);\n  });\n}\n",
                0,
            ),
            // The arrow is a unit of its own, and a wrapper too.
            (
                "javascript",
                "function f() {\n  describe('x', () => {\n    it('a', g);\n  });\n}\n",
                2,
            ),
            (
                "javascript",
                "function f() {\n  describe('x', () => {\n    // why\n    it('a', g);\n  });\n}\n",
                0,
            ),
        ],
    );
}

#[test]
fn trivial_wrapper_counts_the_statements_of_a_rust_closure_block() {
    check_in(
        trivial_wrappers,
        "rust",
        &[
            ("fn f() {\n    run(|| { a(); b(); });\n}\n", 0),
            ("fn f() {\n    run(|| { a(); });\n}\n", 1),
            // A block's label or attribute is no statement.
            ("fn f() {\n    run(|| { #[allow(unused)] a(); });\n}\n", 1),
            ("fn f() {\n    run('a: { a() });\n}\n", 1),
            ("fn f() {\n    #[allow(unused)]\n    g();\n}\n", 1),
        ],
    );
}

#[test]
fn trivial_wrapper_counts_the_statements_of_a_go_or_julia_closure() {
    check(
        trivial_wrappers,
        &[
            (
                "go",
                "package p\nfunc f() {\n\trun(func() {\n\t\ta()\n\t\tb()\n\t})\n}\n",
                0,
            ),
            (
                "go",
                "package p\nfunc f() {\n\trun(func() {\n\t\ta()\n\t})\n}\n",
                1,
            ),
            (
                "julia",
                "function f(xs)\n    map(xs) do x\n        g(x)\n    end\nend\n",
                1,
            ),
            (
                "julia",
                "function f(xs)\n    map(xs) do x\n        y = g(x)\n        h(y)\n    end\nend\n",
                0,
            ),
        ],
    );
}

// A grammar that ends a block at its last statement leaves a comment explaining an empty one
// outside it: on the definition or handler, or after a Julia `catch` as its sibling.
#[test]
fn a_comment_explains_an_empty_body_or_handler() {
    check(
        empty_bodies,
        &[
            ("python", "def f():\n    pass\n", 1),
            ("python", "def f():\n    # Hook.\n    pass\n", 0),
            // A comment heading the next definition explains nothing about this one.
            (
                "python",
                "def f():\n    pass\n\n# Next.\ndef g():\n    return 1\n",
                1,
            ),
            ("ruby", "def f\nend\n# Next.\ndef g\n  1\nend\n", 1),
            // A commented-out parameter name says nothing about the body.
            ("cpp", "void f(int /*unused*/) {}\n", 1),
            ("ruby", "def f\nend\n", 1),
            ("ruby", "def f\n  # Hook.\nend\n", 0),
            ("julia", "function f()\nend\n", 1),
            ("julia", "function f()\n    # Hook.\nend\n", 0),
        ],
    );
    check(
        empty_catches,
        &[
            ("python", "try:\n    g()\nexcept E:\n    pass\n", 1),
            (
                "python",
                "try:\n    g()\nexcept E:\n    # Optional.\n    pass\n",
                0,
            ),
            ("julia", "try\n    g()\ncatch\nend\n", 1),
            ("julia", "try\n    g()\ncatch\n    # Optional.\nend\n", 0),
            // A comment past the next clause explains that clause, not this one.
            (
                "julia",
                "try\n    g()\ncatch\nfinally\n    # Cleanup.\n    h()\nend\n",
                1,
            ),
        ],
    );
}

// Python's `...` is a stub's body, the spelling of a declaration, but a handler holding only
// `...` discards the error as `pass` does. A Ruby `rescue` keeps its statements in a `then`.
#[test]
fn idiomatic_empty_handlers_are_empty_catches() {
    check(
        empty_catches,
        &[
            ("python", "try:\n    g()\nexcept E:\n    ...\n", 1),
            ("python", "try:\n    g()\nexcept E:\n    h()\n", 0),
            ("ruby", "def f\n  g\nrescue StandardError\nend\n", 1),
            (
                "ruby",
                "def f\n  g\nrescue StandardError => e\n  h(e)\nend\n",
                0,
            ),
            (
                "ruby",
                "def f\n  g\nrescue StandardError\n  # Optional.\nend\n",
                0,
            ),
            ("ruby", "begin\n  g\nrescue IOError\nend\n", 1),
        ],
    );
    check(
        empty_bodies,
        &[("python", "def f(self) -> int:\n    ...\n", 0)],
    );
}

// Lua spells inequality `~=`, power `^` and floor division `//`, and repeats a string with
// `..`: the NaN check, a square, an identity and a doubling, none a typo.
#[test]
fn lua_operators_where_equal_operands_are_ordinary() {
    check_in(
        identical_operands,
        "lua",
        &[
            ("local nan = x ~= x\n", 0),
            ("local sq = x ^ x\n", 0),
            ("local one = x // x\n", 0),
            ("local twice = s .. s\n", 0),
            ("local same = x == x\n", 1),
            ("local v = a and a or b\n", 1),
        ],
    );
}

// A Zig `catch` with a block is a handler; one with a value or a jump handles the error
// in that expression, which is no empty handler.
#[test]
fn a_zig_catch_block_is_a_handler() {
    check_in(
        empty_catches,
        "zig",
        &[
            ("fn f() void {\n    g() catch {};\n}\n", 1),
            (
                "fn f() void {\n    g() catch |e| {\n        log(e);\n    };\n}\n",
                0,
            ),
            (
                "fn f() void {\n    g() catch {\n        // Best effort.\n    };\n}\n",
                0,
            ),
            ("fn f() i32 {\n    return g() catch 0;\n}\n", 0),
            ("fn f() !void {\n    g() catch |e| return e;\n}\n", 0),
        ],
    );
}

// `unreachable` and `@panic` never return, as `return` and a labelled `break` leave.
#[test]
fn a_zig_jump_statement_ends_its_block() {
    check_in(
        unreachable_statements,
        "zig",
        &[
            ("fn f() void {\n    return;\n    g();\n}\n", 1),
            ("fn f() void {\n    unreachable;\n    g();\n}\n", 1),
            ("fn f() void {\n    @panic(\"no\");\n    g();\n}\n", 1),
            ("fn f() void {\n    @setCold(true);\n    g();\n}\n", 0),
            (
                "fn f() i32 {\n    return blk: {\n        break :blk 1;\n        g();\n    };\n}\n",
                1,
            ),
        ],
    );
}

// Zig writes a method's receiver first, by the name `self` or as the container's own type;
// a call through a value binds it.
#[test]
fn unused_parameters_skip_a_zig_receiver() {
    check_in(
        unused_parameters,
        "zig",
        &[
            (
                "const S = struct {\n    fn f(self: S, a: i32) i32 {\n        return a;\n    }\n};\n",
                0,
            ),
            (
                "const S = struct {\n    fn f(s: *const Self) i32 {\n        return 1;\n    }\n};\n",
                0,
            ),
            ("fn f(a: i32, b: i32) i32 {\n    return a;\n}\n", 1),
            // A container names itself: the struct a declaration binds, or a file's `@This()`.
            (
                "const S = struct {\n    fn f(s: *const S) i32 {\n        return 1;\n    }\n};\n",
                0,
            ),
            (
                "const Server = @This();\ncount: u32,\nfn f(server: ?*Server) u32 {\n    return 1;\n}\n",
                0,
            ),
            (
                "const S = struct {\n    fn f(a: i32, s: S) i32 {\n        return a;\n    }\n};\n",
                1,
            ),
            (
                "const Other = @This();\nconst S = struct {\n    fn f(o: Other) i32 {\n        return 1;\n    }\n};\n",
                1,
            ),
            // A comptime type parameter is used where it types another parameter or a field.
            ("fn f(U: type, u: U) U {\n    return u;\n}\n", 0),
            (
                "fn List(comptime T: type) type {\n    return struct {\n        items: T,\n    };\n}\n",
                0,
            ),
        ],
    );
}

// The grammar parses an assignment statement as a declaration without `const` or `var`,
// so only a name after the keyword is declared, and the assignment reads the local.
#[test]
fn zig_locals_bind_only_after_const_or_var() {
    check_in(
        unused_locals,
        "zig",
        &[
            ("fn f() i32 {\n    const x = 1;\n    return 2;\n}\n", 1),
            (
                "fn f() i32 {\n    var x: i32 = 1;\n    x = 2;\n    return x;\n}\n",
                0,
            ),
            (
                "fn f(o: ?i32) i32 {\n    if (o) |v| return v;\n    return 0;\n}\n",
                0,
            ),
            (
                "fn f() i32 {\n    const a, const b = pair();\n    return a;\n}\n",
                1,
            ),
            // A field's default value reads the local.
            (
                "fn f() type {\n    const n = 4;\n    return struct {\n        size: u8 = n,\n    };\n}\n",
                0,
            ),
        ],
    );
}

#[test]
fn zig_duplicate_branches() {
    check_in(
        duplicate_branches,
        "zig",
        &[
            (
                "fn f(c: bool) i32 {\n    if (c) {\n        return 1;\n    } else {\n        return 1;\n    }\n}\n",
                1,
            ),
            (
                "fn f(c: bool) i32 {\n    if (c) {\n        return 1;\n    } else {\n        return 2;\n    }\n}\n",
                0,
            ),
            // A switch is never compared, though two of its arms are equal blocks.
            (
                "fn f(e: E) void {\n    switch (e) {\n        .a => {},\n        .b => {},\n        .c => log(e),\n    }\n}\n",
                0,
            ),
        ],
    );
}

#[test]
fn rust_duplicate_branches() {
    check_in(
        duplicate_branches,
        "rust",
        &[
            (
                "fn f(c: bool) -> i32 {\n    if c {\n        1\n    } else {\n        1\n    }\n}\n",
                1,
            ),
            (
                "fn f(c: bool) -> i32 {\n    if c {\n        1\n    } else {\n        2\n    }\n}\n",
                0,
            ),
            // A match is never compared, though two of its arms are equal blocks.
            (
                "pub fn f(x: i32) {\n    match x {\n        1 => {}\n        2 => {}\n        _ => g(x),\n    }\n}\n",
                0,
            ),
        ],
    );
}

// Bash writes a comparison as a binary expression in a test command.
#[test]
fn bash_compares_in_a_test_command() {
    check_in(
        identical_operands,
        "bash",
        &[
            ("f() {\n  [[ $1 == $1 ]]\n}\n", 1),
            ("f() {\n  [[ $1 == $2 ]]\n}\n", 0),
        ],
    );
}

// Bash's no-op is the `:` command with no argument.
#[test]
fn a_bash_colon_does_nothing() {
    check_in(
        empty_bodies,
        "bash",
        &[
            ("f() {\n  :\n}\n", 1),
            ("f() {\n  : \"${X:=1}\"\n}\n", 0),
            ("f() {\n  # Hook.\n  :\n}\n", 0),
        ],
    );
}

// Bash jumps with a `return`, `exit`, `break` or `continue` command.
#[test]
fn a_bash_jump_command_ends_its_block() {
    check_in(
        unreachable_statements,
        "bash",
        &[
            ("f() {\n  return 1\n  g\n}\n", 1),
            ("f() {\n  exit 1\n  g\n}\n", 1),
            ("f() {\n  [ -n \"$1\" ] && return 1\n  g\n}\n", 0),
            ("f() {\n  g\n  return\n}\n", 0),
        ],
    );
}

// A switch arm holds its statements without a body node, and still runs them in order.
#[test]
fn a_jump_in_a_switch_arm_ends_the_arm() {
    check(
        unreachable_statements,
        &[
            (
                "c",
                "int f(int x) { switch (x) { case 1: return 1; g(); } return 0; }",
                1,
            ),
            (
                "cpp",
                "int f(int x) { switch (x) { default: throw 1; g(); } }",
                1,
            ),
            (
                "java",
                "class C { int f(int x) { switch (x) { case 1: return 1; g(); default: h(); } return 0; } }",
                1,
            ),
            (
                "javascript",
                "function f(x) { switch (x) { case 1: return 1; g(); } }",
                1,
            ),
            (
                "typescript",
                "function f(x) { switch (x) { default: return 1; g(); } }",
                1,
            ),
            (
                "php",
                "<?php function f($x) { switch ($x) { case 1: return 1; g(); } }",
                1,
            ),
            (
                "go",
                "package p\nfunc f(x int) int {\n\tswitch x {\n\tcase 1:\n\t\treturn 1\n\t\tg()\n\t}\n\treturn 0\n}\n",
                1,
            ),
        ],
    );
}

#[test]
fn a_return_then_break_in_an_arm_reports_only_code_after_it() {
    check(
        unreachable_statements,
        &[
            // A jump closing an arm after a jump, the `return x; break;` idiom, runs nothing.
            (
                "c",
                "int f(int x) { switch (x) { case 1: return 1; break; } return 0; }",
                0,
            ),
            (
                "java",
                "class C { int f(int x) { switch (x) { default: throw new E(); break; } } }",
                0,
            ),
            // Code after the idiom's jump still reports.
            (
                "c",
                "int f(int x) { switch (x) { case 1: return 1; break; g(); } return 0; }",
                1,
            ),
        ],
    );
}

#[test]
fn falling_out_of_a_switch_arm_ends_nothing() {
    check(
        unreachable_statements,
        &[
            // The next arm is no statement of this one: falling out of an arm ends nothing.
            (
                "c",
                "int f(int x) { switch (x) { case 1: return 1; case 2: g(); } return 0; }",
                0,
            ),
            (
                "javascript",
                "function f(x) { switch (x) { case 1: g(); break; default: h(); } }",
                0,
            ),
        ],
    );
}

#[test]
fn empty_body_leaves_a_bodyless_declaration_alone() {
    check(
        empty_bodies,
        &[
            // A bodyless declaration is a contract, not an empty implementation.
            ("java", "interface I { void accept(Object o); }\n", 0),
            (
                "php",
                "<?php interface I { public function get($id); }\n",
                0,
            ),
            (
                "cpp",
                "struct S { ~S() = default; S(const S&) = delete; };\n",
                0,
            ),
            ("rust", "trait T { fn f(); }\n", 0),
        ],
    );
}

#[test]
fn empty_body_leaves_an_expression_bodied_arrow_alone() {
    check(
        empty_bodies,
        &[
            // A concise arrow has an expression body, which always does work.
            ("javascript", "const f = key => key.toLowerCase();\n", 0),
            (
                "typescript",
                "const f = (m: string) => m.toLowerCase();\n",
                0,
            ),
        ],
    );
}

#[test]
fn empty_body_leaves_signature_level_initialization_alone() {
    check(
        empty_bodies,
        &[
            // Signature-level initialization is a constructor's work.
            (
                "php",
                "<?php class A { public function __construct(public $x) {} }\n",
                0,
            ),
            ("cpp", "struct S { int v_; S(int v) : v_(v) {} };\n", 0),
            (
                "typescript",
                "class A { constructor(private readonly x: number) {} }\n",
                0,
            ),
            (
                "typescript",
                "class A { constructor(readonly x: number) {} }\n",
                0,
            ),
            (
                "typescript",
                "class A { constructor(override x: number) {} }\n",
                0,
            ),
            (
                "typescript",
                "class A {\n  constructor(\n    protected readonly a: A,\n    protected readonly b: B,\n  ) {}\n}\n",
                0,
            ),
        ],
    );
}

#[test]
fn empty_body_leaves_a_bounds_assertion_alone() {
    check_in(
        empty_bodies,
        "rust",
        &[
            // Bounds on a function taking no arguments are a compile-time assertion.
            ("fn assert_send_sync<T: Send + Sync>() {}\n", 0),
            ("fn assert_send<T>() where T: Send {}\n", 0),
        ],
    );
}

#[test]
fn empty_body_across_languages() {
    check(
        empty_bodies,
        &[
            // A present but genuinely empty body is still flagged.
            ("rust", "fn f<T>() {}\n", 1),
            ("rust", "fn f<T: Debug>(x: T) {}\n", 1),
            ("ruby", "def f\nend\n", 1),
            ("cpp", "struct S { void m() {} };\n", 1),
            ("go", "func (s *T) Record() {}\n", 1),
            ("javascript", "const f = () => {};\n", 1),
            (
                "php",
                "<?php class A { public function __construct($x) {} }\n",
                1,
            ),
            ("typescript", "class A { constructor(x: number) {} }\n", 1),
        ],
    );
}

#[test]
fn returns_in_finally_javascript_and_go() {
    check(
        returns_in_finally,
        &[
            (
                "javascript",
                "function f() {\n  try { g(); } finally { return 1; }\n}\n",
                1,
            ),
            (
                "javascript",
                "function f() {\n  try { g(); } finally { cleanup(); }\n}\n",
                0,
            ),
            // A return in a callable nested in the finally belongs to that callable.
            (
                "javascript",
                "function f() {\n  try { g(); } finally { h(function () { return 1; }); }\n}\n",
                0,
            ),
            // No finally construct, no finding.
            ("go", "func f() int {\n  return 0\n}\n", 0),
        ],
    );
}

// A method's receiver is no parameter to drop, whatever its name; a static method and a
// function outside a class have none.
#[test]
fn unused_parameters_skip_a_methods_receiver() {
    check_in(
        unused_parameters,
        "python",
        &[
            ("class A:\n    def f(self, a):\n        return a\n", 0),
            ("class A:\n    def f(this: 'A'):\n        return 1\n", 0),
            (
                "class A:\n    def f(  # note\n        cls, a\n    ):\n        return a\n",
                0,
            ),
            (
                "class A:\n    @classmethod\n    def f(cls, a):\n        return a\n",
                0,
            ),
            (
                "class A:\n    @staticmethod\n    def f(a, b):\n        return a\n",
                1,
            ),
            (
                "class A:\n    @staticmethod\n    def f(a):\n        return 1\n",
                1,
            ),
            (
                "class A:\n    @staticmethod  # pragma: no cover\n    def f(a):\n        return 1\n",
                1,
            ),
            ("def f(self, a):\n    return a\n", 1),
            (
                "class A:\n    def f(self):\n        def g(x):\n            return 1\n        return g\n",
                1,
            ),
        ],
    );
}

#[test]
fn unused_parameters_declared_unused_by_an_attribute() {
    check(
        unused_parameters,
        &[
            // `[[maybe_unused]]` is C++'s declared opt-out, as a leading underscore is.
            (
                "cpp",
                "int f(int a, [[maybe_unused]] int b, [[maybe_unused]] const int *c, [[maybe_unused]] int d = 0) { return a; }",
                0,
            ),
            ("cpp", "int f(int a, [[nodiscard]] int b) { return a; }", 1),
            // C23 took the attribute from C++.
            (
                "c",
                "int f(int a, [[maybe_unused]] int b, [[maybe_unused]] const int **c) { return a; }",
                0,
            ),
            ("c", "int f(int a, [[deprecated]] int b) { return a; }", 1),
            // The attribute is read, not the declaration's text, which holds its comments.
            (
                "c",
                "int f(int a, int /* not [[maybe_unused]] */ b) { return a; }",
                1,
            ),
            (
                "cpp",
                "int f(int a, int /* not [[maybe_unused]] */ b) { return a; }",
                1,
            ),
            (
                "cpp",
                "int f(int a, int /* [[maybe_unused]] */ b = 0) { return a; }",
                1,
            ),
            (
                "c",
                "int f(int a, [[deprecated]] [[maybe_unused]] int b) { return a; }",
                0,
            ),
        ],
    );
}

#[test]
fn unused_parameters_declared_unused_by_a_gnu_attribute() {
    check(
        unused_parameters,
        &[
            // GNU C spells it as an attribute specifier, after the declarator or before it.
            (
                "c",
                "int f(int a, int b __attribute__((unused)), char **c __attribute__ ((__unused__))) { return a; }",
                0,
            ),
            (
                "c",
                "int f(int a, __attribute__((unused)) int b, const int *c __attribute((unused))) { return a; }",
                0,
            ),
            (
                "c",
                "int f(int a, int b __attribute__((aligned(8)))) { return a; }",
                1,
            ),
            (
                "cpp",
                "int f(int a, int b __attribute__((unused)), __attribute__((unused)) int &c) { return a; }",
                0,
            ),
            // A project macro after the name parses as the name, with `b` in a parse error,
            // so the list is left unjudged.
            ("c", "int f(int a, int b UNUSED) { return a; }", 0),
        ],
    );
}

#[test]
fn unused_parameters_declared_unused_by_a_rust_attribute() {
    check_in(
        unused_parameters,
        "rust",
        &[
            // Rust's opt-out is an attribute on the parameter, beside it in the list.
            (
                "fn f(a: i32, #[allow(unused_variables)] b: i32, #[expect(unused)] c: i32) -> i32 { a }",
                0,
            ),
            (
                "fn f(#[allow(unused_variables)] b: i32, /* note */ c: i32, #[cfg(x)] d: i32) -> i32 { 0 }",
                2,
            ),
        ],
    );
}

// Python spells a declaration with no implementation, a Protocol member or an `@overload`,
// as a body holding only `...`, so its parameters are a signature like a bodyless one's.
#[test]
fn unused_parameters_skip_a_python_stub() {
    check_in(
        unused_parameters,
        "python",
        &[
            ("def f(a): ...\n", 0),
            ("def f(a):\n    ...\n", 0),
            ("def f(a):\n    \"\"\"Doc.\"\"\"\n    ...\n", 0),
            ("def f(a):  # pragma: no cover\n    ...\n", 0),
            ("def f(a):\n    ...  # pragma: no cover\n", 0),
            (
                "class P:\n    @overload\n    def g(self, a: int) -> int: ...\n",
                0,
            ),
            ("def f(a):\n    x = 1\n    ...\n", 1),
            ("def f(a):\n    raise NotImplementedError\n", 1),
        ],
    );
}

// Ruby's bare `super` passes the method's every argument on, so each parameter is used, the
// receiver of `super.merge(...)` included. `super()` and `super(a)` pass only what they name.
#[test]
fn unused_parameters_read_rubys_bare_super_as_a_use() {
    check_in(
        unused_parameters,
        "ruby",
        &[
            ("def f(a, b)\n  super\nend\n", 0),
            ("def f(a, &blk)\n  x = super\n  x + 1\nend\n", 0),
            (
                "def f(a)\n  Fiber.new do\n    super\n  end.resume\nend\n",
                0,
            ),
            ("def f(a)\n  super do |x|\n    x\n  end\nend\n", 0),
            ("def f(a, b)\n  c = super()\n  c\nend\n", 2),
            ("def f(a, b)\n  super(a)\nend\n", 1),
            ("def f(a, b)\n  super a\nend\n", 1),
            ("def to_h(opts)\n  super.merge(extra: 1)\nend\n", 0),
            ("def f(opts)\n  super.tap { |h| h }\nend\n", 0),
            ("def f(opts)\n  super.merge(x: 1).freeze\nend\n", 0),
            ("def f(a, b)\n  super(a).merge(x: 1)\nend\n", 1),
        ],
    );
}

#[test]
fn unused_parameters_across_languages() {
    check(
        unused_parameters,
        &[
            ("javascript", "function f(a, b) { return a; }", 1),
            ("javascript", "const f = (a, b) => a;", 1),
            (
                "typescript",
                "function f(a: number, b: number): number { return a; }",
                1,
            ),
            ("go", "func f(a int, b int) int { return a }", 1),
            ("java", "class C { int f(int a, int b) { return a; } }", 1),
            ("c", "int f(int a, int b) { return a; }", 1),
            ("cpp", "int f(int a, int b) { return a; }", 1),
            ("ruby", "def f(a, b)\n  a\nend\n", 1),
            ("rust", "fn f(a: i32, b: i32) -> i32 { a }", 1),
            ("php", "<?php function f($a, $b) { return $a; }", 1),
            ("php", "<?php function f($a, $b) { return $a + $b; }", 0),
        ],
    );
}

#[test]
fn an_object_shorthand_reads_the_parameter_it_names() {
    check(
        unused_parameters,
        &[
            // A shorthand property (`{ name }`) reads the variable it names.
            (
                "javascript",
                "function f(name, args) { return send({ name, args }); }",
                0,
            ),
            (
                "typescript",
                "function f(name: string, args: unknown) { return send({ name, args }); }",
                0,
            ),
        ],
    );
}

#[test]
fn a_nested_parameter_list_belongs_to_no_unit() {
    check(
        unused_parameters,
        &[
            // A parameter list nested in the signature or body belongs to a type or to a
            // closure that is not a unit.
            (
                "typescript",
                "function f(exists: (uri: string) => boolean) { return exists; }",
                0,
            ),
            (
                "typescript",
                "function f(o: { cb(x: number): void }) { return o; }",
                0,
            ),
            (
                "typescript",
                "function f(a: number) { interface I { m(z: number): void } return a; }",
                0,
            ),
            ("c", "int f(int (*cb)(int x)) { return cb(1); }", 0),
            ("cpp", "int f(int (*cb)(int x)) { return cb(1); }", 0),
            ("rust", "fn f(cb: fn(x: i32) -> i32) -> i32 { cb(1) }", 0),
            ("go", "func f(cb func(x int) int) int { return cb(1) }", 0),
            ("php", "<?php function f($a) { return fn($b) => $a; }", 0),
        ],
    );
}

#[test]
fn a_return_type_names_no_parameter() {
    check(
        unused_parameters,
        &[
            // A function type in the return annotation names no parameter of the callable.
            (
                "typescript",
                "function f(v: unknown): v is (...args: any[]) => any { return !!v; }",
                0,
            ),
            (
                "typescript",
                "function f(v: number): (x: number) => number { return (y) => y + v; }",
                0,
            ),
            (
                "typescript",
                "const f = (v: number): { m(z: number): void } => mk(v);",
                0,
            ),
            ("go", "func f(v int) func(x int) int { return g(v) }", 0),
            // A named result is an output, not a parameter.
            ("go", "func f(v int) (n int) { return g(v) }", 0),
            ("rust", "fn f(v: i32) -> fn(x: i32) -> i32 { g(v) }", 0),
        ],
    );
}

#[test]
fn a_parameter_property_and_a_bare_arrow_parameter_are_parameters() {
    check_in(
        unused_parameters,
        "typescript",
        &[
            // A parameter property declares and assigns a field by existing.
            (
                "class A extends B { constructor(private x: number) { super(); } }",
                0,
            ),
            (
                "class A extends B { constructor(x: number) { super(); } }",
                1,
            ),
            // An arrow's bare parameter has no list around it and still belongs to it.
            ("const f = x => 1;", 1),
        ],
    );
}

#[test]
fn unused_parameters_leave_a_bodyless_declaration_alone() {
    check(
        unused_parameters,
        &[
            // A bodyless declaration is a contract; its parameters are its signature.
            ("typescript", "interface I { m(a: number): void; }\n", 0),
            (
                "typescript",
                "abstract class B { abstract m(a: number): void; }\n",
                0,
            ),
            (
                "typescript",
                "function o(a: number): void;\nfunction o(a: any) { return a; }\n",
                0,
            ),
            ("java", "interface I { void accept(Object o); }\n", 0),
            ("c", "int f(int a, int b);\n", 0),
            ("rust", "trait T { fn f(a: i32); }\n", 0),
        ],
    );
}

#[test]
fn a_bash_function_has_no_named_parameters() {
    check(
        unused_parameters,
        &[
            // Bash functions have no named parameters.
            ("bash", "f() {\n  echo hi\n}\n", 0),
        ],
    );
}

#[test]
fn unused_locals_across_languages() {
    check(
        unused_locals,
        &[
            ("javascript", "function f() { const x = 1; return 2; }", 1),
            ("javascript", "function f() { const x = 1; return x; }", 0),
            (
                "typescript",
                "function f(): number { const x = 1; return 2; }",
                1,
            ),
            (
                "javascript",
                "function f() { const paths = list(); send({ paths }); }",
                0,
            ),
            (
                "typescript",
                "function f() { const paths = list(); send({ paths }); }",
                0,
            ),
            ("go", "func f() int {\n  a := 1\n  return 2\n}\n", 1),
            ("java", "class C { int f() { int a = 1; return 2; } }", 1),
            ("c", "int f() { int a = g(); return 0; }", 1),
            ("cpp", "int f() { int a = g(); return 0; }", 1),
            ("ruby", "def f\n  x = 1\n  2\nend\n", 1),
            ("ruby", "def f\n  x = 1\n  x\nend\n", 0),
            ("rust", "fn f() -> i32 {\n  let a = 1;\n  2\n}\n", 1),
            ("rust", "fn f() -> i32 {\n  let a = 1;\n  a\n}\n", 0),
            ("lua", "function f()\n  local x = 1\n  return 2\nend\n", 1),
            ("lua", "function f()\n  local x = 1\n  return x\nend\n", 0),
            // A `<close>` local runs its `__close` as its scope ends, unread; a `<const>`
            // one is a plain local.
            (
                "lua",
                "function f()\n  local h <close> = guard()\n  return 1\nend\n",
                0,
            ),
            (
                "lua",
                "function f()\n  local h <const> = guard()\n  return 1\nend\n",
                1,
            ),
        ],
    );
}

#[test]
fn unused_locals_resolve_bash_expansions_and_dynamic_scope() {
    check_in(
        unused_locals,
        "bash",
        &[
            // A bash variable use is an expansion, resolved like any reference.
            ("f() {\n  local x=1\n  echo \"$x\"\n}\n", 0),
            ("f() {\n  local x=1\n  echo hi\n}\n", 1),
            ("f() {\n  declare x=1 y\n  echo hi\n}\n", 1),
            // Bash scopes variables dynamically: a bare assignment in a function writes the
            // global, `export` exports one, and a command's prefix binds for that command.
            ("f() {\n  PS1=x\n  export E=1\n  IFS=: read -r a\n}\n", 0),
            // The shell reads these itself: word splitting, the locale, `getopts`.
            ("f() {\n  local IFS=: LC_ALL=C OPTIND=1\n  echo $*\n}\n", 0),
            // A local declared without a value is there for a callee to write.
            ("f() {\n  local state line\n  _arguments\n}\n", 0),
        ],
    );
}

#[test]
fn unused_locals_read_no_php_bindings() {
    check(
        unused_locals,
        &[
            // PHP's scopes query captures no local bindings.
            ("php", "<?php function f() { $x = 1; return 2; }", 0),
        ],
    );
}

#[test]
fn broad_catches_across_languages() {
    check(
        broad_catches,
        &[
            (
                "java",
                "class C { void f() { try { g(); } catch (Throwable t) { } } }",
                1,
            ),
            (
                "java",
                "class C { void f() { try { g(); } catch (Exception e) { } } }",
                0,
            ),
            (
                "java",
                "class C { void f() { try { g(); } catch (IOException e) { } } }",
                0,
            ),
            ("cpp", "void f() { try { g(); } catch (...) { } }", 1),
            (
                "cpp",
                "void f() { try { g(); } catch (const std::exception& e) { } }",
                0,
            ),
            ("php", "<?php try { f(); } catch (\\Throwable $e) { }", 1),
            ("php", "<?php try { f(); } catch (Throwable $e) { }", 1),
            ("php", "<?php try { f(); } catch (Exception $e) { }", 0),
            (
                "csharp",
                "class C { void F() { try { G(); } catch { } } }",
                1,
            ),
            (
                "csharp",
                "class C { void F() { try { G(); } catch when (Ok()) { } } }",
                0,
            ),
            (
                "csharp",
                "class C { void F() { try { G(); } catch (IOException) { } } }",
                0,
            ),
            ("swift", "func f() { do { try g() } catch { } }", 0),
            (
                "ruby",
                "begin\n  f\nrescue Exception => e\n  log(e)\nend\n",
                1,
            ),
            ("ruby", "begin\n  f\nrescue => e\n  log(e)\nend\n", 0),
            (
                "ruby",
                "begin\n  f\nrescue StandardError => e\n  log(e)\nend\n",
                0,
            ),
            // An untyped catch is the language's only form, not a choice.
            (
                "javascript",
                "function f() { try { g(); } catch (e) { } }",
                0,
            ),
        ],
    );
}

// A capture's name is out of scope in its `else`, which may declare the name afresh.
#[test]
fn a_zig_capture_reaches_no_else() {
    check_in(
        shadowed_variables,
        "zig",
        &[
            (
                "fn f(o: ?u8) u8 {\n    if (o) |v| {\n        return v;\n    } else {\n        const v = 1;\n        return v;\n    }\n}\n",
                0,
            ),
            (
                "fn f(s: []const u8) []const u8 {\n    if (cut(s, \"a\")) |rest| {\n        return rest;\n    } else if (cut(s, \"b\")) |rest| {\n        return rest;\n    }\n    return s;\n}\n",
                0,
            ),
        ],
    );
}

#[test]
fn shadowed_variables_javascript() {
    check_in(
        shadowed_variables,
        "javascript",
        &[
            (
                "function f() { let x = 1; function g() { let x = 2; return x; } return g() + x; }",
                1,
            ),
            (
                "function f() { let x = 1; function g() { let y = 2; return y; } return g() + x; }",
                0,
            ),
        ],
    );
}

#[test]
fn a_block_binding_shadows_and_a_block_var_does_not() {
    check(
        shadowed_variables,
        &[
            // A block's `let` hides the function's; a `var` in a block is the function's own.
            (
                "javascript",
                "function f() { let x = 1; { let x = 2; x; } x; }",
                1,
            ),
            (
                "typescript",
                "function f() { const x = 1; { const x = 2; x; } x; }",
                1,
            ),
            (
                "javascript",
                "function f() { { let x = 2; x; } { let x = 3; x; } }",
                0,
            ),
            (
                "javascript",
                "function f() { var x = 1; { var x = 2; } x; }",
                0,
            ),
            (
                "javascript",
                "var x = 1; function f() { if (a) { var x = 2; x; } }",
                1,
            ),
        ],
    );
}

#[test]
fn an_outer_variable_declared_later_is_still_shadowed() {
    check_in(
        shadowed_variables,
        "javascript",
        &[
            // An outer variable declared later is unreadable in the block; a function is not.
            (
                "function f() { if (a) { const x = 2; x; } const x = 1; x; }",
                0,
            ),
            (
                "function f() { if (a) { const x = 2; x; } function x() {} }",
                1,
            ),
            (
                "function f() { function g() { const x = 2; x; } const x = 1; }",
                1,
            ),
        ],
    );
}

#[test]
fn a_method_or_field_is_no_outer_binding() {
    check(
        shadowed_variables,
        &[
            // A method or field is no outer binding: a bare name never reaches it.
            (
                "typescript",
                "class S { regex() { return 0; } f() { if (a) { const regex = 1; regex; } } }",
                0,
            ),
            (
                "javascript",
                "class S { x = 0; f() { const x = 1; return x + this.x; } }",
                0,
            ),
            (
                "javascript",
                "const o = { x() {}, f() { const x = 1; return x; } };",
                0,
            ),
            (
                "typescript",
                "class S { constructor(private x: number) {} f() { const x = 1; return x; } }",
                0,
            ),
        ],
    );
}

// A Python method or class attribute is no outer binding for a method's local, since a
// bare name in a method never reaches the class body; a nested function's local still hides
// its function's.
#[test]
fn shadowed_variables_python() {
    check_in(
        shadowed_variables,
        "python",
        &[
            (
                "class S:\n    def x(self):\n        pass\n    def f(self):\n        x = 1\n        return x\n",
                0,
            ),
            (
                "class S:\n    x = 0\n    def f(self):\n        x = 1\n        return x\n",
                0,
            ),
            (
                "def f():\n    x = 1\n    def g():\n        x = 2\n        return x\n    return g, x\n",
                1,
            ),
        ],
    );
}

// `nonlocal` and `global` make an assignment in the function rebind the outer variable, so
// nothing is hidden. The declaration covers only its own function, not one nested in it.
#[test]
fn shadowed_variables_python_nonlocal_and_global() {
    check_in(
        shadowed_variables,
        "python",
        &[
            (
                "def f():\n    x = 1\n    def g():\n        nonlocal x\n        x = 2\n    return g, x\n",
                0,
            ),
            (
                "def f():\n    x = 1\n    def g():\n        nonlocal x\n        if c:\n            x = 2\n    return g, x\n",
                0,
            ),
            ("X = 0\ndef f():\n    global X\n    X = 1\n", 0),
            (
                "def f():\n    x = 1\n    def g():\n        nonlocal x\n        def h():\n            x = 3\n            return x\n        x = 2\n        return h\n    return g, x\n",
                1,
            ),
        ],
    );
}

// A fresh local in a scope nested inside a callable's body hides the callable's parameter.
// Rebinding a parameter in the body itself is one variable, and a nested callable's own
// parameter of the same name is the closure idiom, neither reported.
#[test]
fn shadowed_variables_hide_parameters() {
    check(
        shadowed_variables,
        &[
            (
                "go",
                "func f(x int) int {\n  if c {\n    x := 2\n    return x\n  }\n  return x\n}\n",
                1,
            ),
            ("go", "func f(x int) int {\n  x = 2\n  return x\n}\n", 0),
            (
                "python",
                "def f(x):\n    def g():\n        x = 1\n        return x\n    return g\n",
                1,
            ),
            ("python", "def f(x):\n    x = 1\n    return x\n", 0),
            (
                "python",
                "def f(x):\n    def g(x):\n        x = 1\n        return x\n    return g\n",
                0,
            ),
            ("rust", "fn f(x: i32) -> i32 { let x = x + 1; x }", 0),
            (
                "rust",
                "fn f(x: i32) -> i32 { if c { let x = 2; return x; } x }",
                1,
            ),
            (
                "javascript",
                "function f(x) { if (c) { let x = 2; return x; } return x; }",
                1,
            ),
            ("javascript", "function f(x) { var x = 2; return x; }", 0),
            (
                "javascript",
                "function f(x) { return [1].map((x) => { const y = x; return y; }); }",
                0,
            ),
            ("javascript", "function f(_x) { { let _x = 1; } }", 0),
            ("c", "int f(int x) { { int x = 2; return x; } }", 1),
            (
                "julia",
                "function f(x)\n  let x = 2\n    x\n  end\nend\n",
                1,
            ),
        ],
    );
}

// A Java local never hides a method, which lives apart from the variables; it hides a field.
#[test]
fn shadowed_variables_java() {
    check_in(
        shadowed_variables,
        "java",
        &[
            (
                "class S { int x() { return 0; } void f() { int x = x(); x++; } }",
                0,
            ),
            ("class S { int x; void f() { int x = 1; x++; } }", 1),
        ],
    );
}

// A Go `:=` in a nested block or header hides an outer one, except `err`: re-declaring the
// error in each `if err := ...` is the language's idiom, not a mistake to review. An unread
// `err` is still an unused local.
#[test]
fn shadowed_variables_go() {
    check_in(
        shadowed_variables,
        "go",
        &[
            (
                "func f() {\n  x := g()\n  if x := h(); x {\n  }\n  _ = x\n}\n",
                1,
            ),
            (
                "func f() error {\n  v, err := g()\n  if err := h(v); err != nil {\n    return err\n  }\n  for {\n    err := k()\n    _ = err\n  }\n  return err\n}\n",
                0,
            ),
        ],
    );
    check(
        unused_locals,
        &[("go", "func f() {\n  if err := h(); true {\n  }\n}\n", 1)],
    );
    // A method is no outer binding for a local: only a selector reaches it.
    check(
        shadowed_variables,
        &[(
            "go",
            "type S struct{}\nfunc (s S) n() int { return 0 }\nfunc (s S) f() int {\n  if true {\n    n := s.n()\n    return n\n  }\n  return 0\n}\n",
            0,
        )],
    );
}

// A C struct tag lives apart from the variables, so `struct ctx ctx` hides nothing. A C++
// variable hides a same-named class only from a bare name, which `struct ctx` still reaches.
#[test]
fn a_c_local_named_after_a_struct_tag_shadows_nothing() {
    check(
        shadowed_variables,
        &[
            (
                "c",
                "struct ctx { int v; };\nint f(void) {\n  struct ctx ctx = {0};\n  return ctx.v;\n}\n",
                0,
            ),
            (
                "cpp",
                "struct ctx { int v; };\nint f() {\n  struct ctx ctx = {0};\n  return ctx.v;\n}\n",
                0,
            ),
        ],
    );
}

// A Rust `let` in a nested block hides an outer one bound before it, and nothing it sits in
// the initializer of: the outer name binds only once its statement ends. A method or
// associated const is no outer binding, since a bare name never reaches it; a nested `fn` is.
#[test]
fn shadowed_variables_rust() {
    check_in(
        shadowed_variables,
        "rust",
        &[
            ("fn f() { let x = 1; { let x = 2; x; } x; }", 1),
            ("fn f() { let x = { let x = 2; x }; x; }", 0),
            ("fn f() { { let x = 2; x; } let x = 1; x; }", 0),
            ("impl S { fn x(&self) {} fn f(&self) { let x = 1; x; } }", 0),
            (
                "trait T { fn x(&self) {} fn f(&self) { let x = 1; x; } }",
                0,
            ),
            (
                "impl S { const X: u8 = 0; fn f(&self) { let X = 1; X; } }",
                0,
            ),
            ("impl S { fn f(&self) { fn x() {} { let x = 1; x; } } }", 1),
        ],
    );
}

// A Rust macro's arguments are an opaque token tree: an identifier in it still reads as a
// use, and so does a `{name}` placeholder, or a `name$` width, in a format-family macro's
// string. `{{` is a literal brace, and another macro's string is no template.
#[test]
fn rust_format_strings_read_their_placeholders_as_uses() {
    check_in(
        unused_locals,
        "rust",
        &[
            ("fn f() {\n  let a = 1;\n  println!(\"{}\", a);\n}\n", 0),
            ("fn f() {\n  let a = 1;\n  eprintln!(\"w: {a}\");\n}\n", 0),
            ("fn f() {\n  let a = 1;\n  print!(\"{a:?}\");\n}\n", 0),
            ("fn f() {\n  let w = 3;\n  print!(\"{:>w$}\", 1);\n}\n", 0),
            (
                "fn f() {\n  let p = 3;\n  print!(\"{x:.p$}\", x = 1.0);\n}\n",
                0,
            ),
            ("fn f() {\n  let a = 1;\n  std::println!(r\"{a}\");\n}\n", 0),
            ("fn f() {\n  let a = 1;\n  print!(\"{{a}}\");\n}\n", 1),
            ("fn f() {\n  let a = 1;\n  print!(\"{0}\", 2);\n}\n", 1),
            ("fn f() {\n  let a = 1;\n  other!(\"{a}\");\n}\n", 1),
        ],
    );
}

#[test]
fn a_rust_shorthand_initializer_reads_its_local() {
    check(
        unused_locals,
        &[
            // A shorthand initializer reads the local it names, a same-named field aside.
            (
                "rust",
                "struct S { a: u8 }\nfn f() -> S {\n  let a = 1;\n  S { a }\n}\n",
                0,
            ),
        ],
    );
}

#[test]
fn a_rust_token_tree_reads_default_as_a_keyword() {
    check(
        unused_locals,
        &[
            // A token tree reads `default`, a contextual keyword, as a keyword token.
            (
                "rust",
                "fn f() {\n  let default = 1;\n  assert_eq!(default, 1);\n}\n",
                0,
            ),
        ],
    );
}

#[test]
fn rust_format_strings_read_parameters_as_uses() {
    check_in(
        unused_parameters,
        "rust",
        &[
            ("fn f(a: u8, b: u8) -> String { format!(\"{a}{b}\") }", 0),
            (
                "fn f(o: &mut String, a: u8) { write!(o, \"{a}\").unwrap(); }",
                0,
            ),
            ("fn f(a: u8, b: u8) { assert_eq!(a, 1, \"{b}\"); }", 0),
            ("fn f(a: u8, b: u8) { assert!(a > 1, \"{b} {}\", a); }", 0),
            ("fn f(a: u8) { tracing::warn!(\"{a}\"); }", 0),
            (
                "fn f(a: u8) -> Report { color_eyre::eyre::eyre!(\"{a}\") }",
                0,
            ),
            ("fn f(a: u8, b: u8) -> String { format!(\"{a}\") }", 1),
            // A macro nested in another's arguments is tokens, not an invocation node.
            ("fn f(a: u8) { assert!(g(&format!(\"{a}\"))); }", 0),
            ("fn f(a: u8) { vec![std::format!(\"{a}\")]; }", 0),
            ("fn f(a: u8, b: u8) { vec![other!(\"{b}\"), a]; }", 1),
        ],
    );
}

/// Asserts each `(language, source, name)` case's handler binds `name`, or nothing when
/// `name` is empty.
#[track_caller]
fn assert_catch_names(cases: &[(&str, &str, &str)]) {
    let registry = Registry::new();
    for &(lang, src, expected) in cases {
        let (tree, index) = Indexer::new(registry.language(lang).unwrap()).index(src);
        let names: Vec<&str> = index[ConceptName::CatchName]
            .nodes()
            .iter()
            .map(|&n| tree.text(n, src))
            .collect();
        let expected: Vec<&str> = [expected].into_iter().filter(|e| !e.is_empty()).collect();
        assert_eq!(names, expected, "{lang}: {src}");
    }
}

// A handler names the variable it binds, so a flag on the handler can say which exception
// it drops; a handler binding none tags nothing.
#[test]
fn a_handler_tags_the_variable_it_binds_across_languages() {
    assert_catch_names(&[
        ("javascript", "try { g(); } catch (err) { }", "err"),
        ("javascript", "try { g(); } catch { }", ""),
        ("typescript", "try { g(); } catch (err: unknown) { }", "err"),
        (
            "java",
            "class C { void f() { try { g(); } catch (IOException e) { } } }",
            "e",
        ),
        (
            "java",
            "class C { void f() { try { g(); } catch (A | B e) { } } }",
            "e",
        ),
        ("php", "<?php try { f(); } catch (Exception $e) { }", "$e"),
    ]);
}

#[test]
fn a_cpp_handler_tags_the_variable_it_binds() {
    assert_catch_names(&[
        (
            "cpp",
            "void f() { try { g(); } catch (const std::exception& e) { } }",
            "e",
        ),
        (
            "cpp",
            "void f() { try { g(); } catch (int code) { } }",
            "code",
        ),
        ("cpp", "void f() { try { g(); } catch (...) { } }", ""),
    ]);
}

#[test]
fn a_python_or_julia_handler_tags_the_variable_it_binds() {
    assert_catch_names(&[
        (
            "python",
            "try:\n    g()\nexcept ValueError as e:\n    pass\n",
            "e",
        ),
        (
            "python",
            "try:\n    g()\nexcept ValueError:\n    pass\n",
            "",
        ),
        ("julia", "try\n    g()\ncatch err\nend\n", "err"),
        ("julia", "try\n    g()\ncatch\n    h()\nend\n", ""),
    ]);
}

// A project macro standing in for a qualifier, `xxh_u64 *XXH_RESTRICT acc`, parses with the
// macro as the parameter's name and `acc` in an `ERROR` node. The list's names are then
// not what the author wrote, so none of them is judged.
#[test]
fn a_parameter_list_holding_a_parse_error_is_not_judged() {
    check_in(
        unused_parameters,
        "c",
        &[
            (
                "void f(xxh_u64 *XXH_RESTRICT acc, int n) { (void)acc; return; }",
                0,
            ),
            ("void g(int *a, int n) { return; }", 2),
        ],
    );
}

// A macro after the name, Catch2's `T const& lhs CATCH_ATTR_LIFETIMEBOUND`, parses as the
// declarator, and the real name lands in an `ERROR` node inside the parameter rather than
// beside it in the list.
#[test]
fn a_parameter_holding_a_parse_error_leaves_its_list_unjudged() {
    check_in(
        unused_parameters,
        "cpp",
        &[
            ("int f(T const& lhs ATTR, int n) { return n; }", 0),
            ("int f(int x ATTR, int n) { return n; }", 0),
            ("int f(char *p ATTR, int n) { return n; }", 0),
        ],
    );
    check_in(
        unused_parameters,
        "c",
        &[
            ("int f(int x ATTR, int n) { return n; }", 0),
            ("int f(char *p ATTR, int n) { return n; }", 0),
        ],
    );
}

// A parse error inside a sibling's own parameter list belongs to that list, so the outer
// list is still judged.
#[test]
fn a_parse_error_in_a_nested_parameter_list_leaves_the_outer_list_judged() {
    check_in(
        unused_parameters,
        "cpp",
        &[
            (
                "void m(int a, std::function<void(int)> f = [](int q ATTR) {}) { f(1); }",
                1,
            ),
            ("int g(int x, int (*cb)(int y ATTR)) { return cb(1); }", 1),
        ],
    );
}

// The lists left unjudged are listed with the findings, so the drop is never silent.
#[test]
fn an_unjudged_parameter_list_is_listed_with_the_findings() {
    use deadhead_core::{AnalyzeRequest, Config, ConfigChoice, analyze, closing_notes};
    let dir = tempfile::TempDir::new().unwrap();
    let path = dir.path().join("x.c");
    std::fs::write(
        &path,
        "void f(xxh_u64 *XXH_RESTRICT acc, int n) {\n  return;\n}\nvoid g(int a) {\n  return;\n}\nvoid h(int b ATTR) {\n  return;\n}\nint k(int x, int (*cb)(int y ATTR)) {\n  return cb(1);\n}\n",
    )
    .unwrap();
    std::fs::write(
        dir.path().join("y.cpp"),
        "void m(int a, std::function<void(int)> f = [](int q ATTR) {}) {\n  f(1);\n}\n",
    )
    .unwrap();
    let req = AnalyzeRequest {
        config: ConfigChoice::Given(Config::default()),
        ..AnalyzeRequest {
            scripts: Some(deadhead_lua::LuaHost::builtin()),
            ..AnalyzeRequest::new(vec![dir.path().to_owned()])
        }
    };
    let findings = analyze(&req, &Registry::new()).unwrap().findings;
    let sites: Vec<_> = findings
        .unjudged_parameters()
        .iter()
        .map(|l| (l.line, l.unit.as_str()))
        .collect();
    assert_eq!(sites, [(1, "f"), (7, "h")]);
    let flagged: Vec<_> = findings
        .iter()
        .filter(|f| f.metric == "unused_parameter")
        .map(|f| f.locations[0].line)
        .collect();
    assert_eq!(flagged, [4, 10, 1]);
    let notes = closing_notes(&findings);
    assert!(notes.contains("2 parameter list(s)"), "{notes}");
    assert!(notes.contains("x.c:1"), "{notes}");
}

// A call the language guarantees never returns ends its block as a jump does: Rust's
// panicking macros and Go's `panic` builtin. Library exits such as C's `exit` or Python's
// `sys.exit` are ordinary names a program can rebind, so they end nothing.
#[test]
fn a_call_that_never_returns_ends_its_block() {
    check(
        unreachable_statements,
        &[
            ("rust", "fn f() { panic!(\"x\"); g(); }", 1),
            ("rust", "fn f() { unreachable!(); g(); }", 1),
            ("rust", "fn f() { todo!(); g(); }", 1),
            ("rust", "fn f() { unimplemented!(); g(); }", 1),
            ("rust", "fn f() { println!(\"x\"); g(); }", 0),
            ("rust", "fn f() { if c { panic!(\"x\"); } g(); }", 0),
            ("go", "package p\nfunc f() {\n\tpanic(\"x\")\n\tg()\n}\n", 1),
            ("go", "package p\nfunc f() {\n\tprint(\"x\")\n\tg()\n}\n", 0),
            ("c", "void f(void) { exit(1); g(); }", 0),
            ("python", "def f():\n    sys.exit(1)\n    g()\n", 0),
        ],
    );
}

// A handler whose only statement is the value an empty handler returns anyway, Ruby's `nil`
// or Julia's `nothing`, discards the error as an empty one does.
#[test]
fn a_handler_returning_only_nothing_is_an_empty_catch() {
    check(
        empty_catches,
        &[
            ("ruby", "def f\n  g\nrescue StandardError\n  nil\nend\n", 1),
            ("ruby", "begin\n  g\nrescue IOError => e\n  nil\nend\n", 1),
            (
                "ruby",
                "def f\n  g\nrescue StandardError\n  h\n  nil\nend\n",
                0,
            ),
            ("ruby", "def f\n  nil\nend\n", 0),
            ("julia", "try\n    g()\ncatch\n    nothing\nend\n", 1),
            ("julia", "try\n    g()\ncatch err\n    nothing\nend\n", 1),
            (
                "julia",
                "try\n    g()\ncatch\n    h()\n    nothing\nend\n",
                0,
            ),
        ],
    );
    check(
        empty_bodies,
        &[
            ("ruby", "def f\n  nil\nend\n", 0),
            ("julia", "function f()\n    nothing\nend\n", 0),
        ],
    );
}

// Ruby's arms are `then` and `else` nodes, the `else` keyword inside the node, so arms are
// compared from their first statement.
#[test]
fn ruby_duplicate_branches_read_then_and_else_arms() {
    check_in(
        duplicate_branches,
        "ruby",
        &[
            ("def f(c)\n  if c\n    g\n  else\n    g\n  end\nend\n", 1),
            ("def f(c)\n  if c\n    g\n  else\n    h\n  end\nend\n", 0),
            ("def f(c)\n  if c then g else g end\nend\n", 1),
            (
                "def f(c)\n  unless c\n    g(1)\n  else\n    g(1)\n  end\nend\n",
                1,
            ),
            (
                "def f(x)\n  case x\n  when 1\n    g\n  else\n    g\n  end\nend\n",
                1,
            ),
            ("def f(c)\n  if c\n    g\n  end\nend\n", 0),
        ],
    );
}

// A `using` local is disposed as its scope ends, so it is used without being read. `out var`
// and a pattern's variable bind in the scope around their expression.
#[test]
fn csharp_unused_locals() {
    check_in(
        unused_locals,
        "csharp",
        &[
            ("class K { void F() { var x = 1; } }\n", 1),
            ("class K { void F() { using var r = Open(); } }\n", 0),
            ("class K { int F() { int a = 1, b = 2; return a; } }\n", 1),
            (
                "class K { int F(string s) { if (int.TryParse(s, out var n)) return n; return 0; } }\n",
                0,
            ),
            (
                "class K { int F(object o) { return o is string t ? t.Length : 0; } }\n",
                0,
            ),
            (
                "class K { void F(int[] xs) { foreach (var x in xs) { } } }\n",
                1,
            ),
            (
                "class K { int F() { var (a, b) = (1, 2); return a; } }\n",
                1,
            ),
        ],
    );
}

// An extension method's `this` parameter is its receiver, bound by a call through a value.
// A `params` array is a parameter like any other.
#[test]
fn unused_parameters_skip_a_csharp_extension_receiver() {
    check_in(
        unused_parameters,
        "csharp",
        &[
            ("static class E { static int F(this string s) => 1; }\n", 0),
            ("class K { int F(int a, int b) { return a; } }\n", 1),
            ("class K { int F(params int[] rest) { return 0; } }\n", 1),
            ("class K { int F(int a) => a; }\n", 0),
        ],
    );
}

#[test]
fn a_csharp_catch_without_code_is_empty() {
    check_in(
        empty_catches,
        "csharp",
        &[
            ("class K { void F() { try { G(); } catch { } } }\n", 1),
            (
                "class K { void F() { try { G(); } catch (IOException e) { Log(e); } } }\n",
                0,
            ),
            (
                "class K { void F() { try { G(); } catch {\n // Best effort.\n } } }\n",
                0,
            ),
        ],
    );
}

#[test]
fn a_csharp_jump_statement_ends_its_block() {
    check_in(
        unreachable_statements,
        "csharp",
        &[
            ("class K { void F() { return; G(); } }\n", 1),
            ("class K { void F() { throw new E(); G(); } }\n", 1),
            (
                "class K { IEnumerable<int> F() { yield break; G(); } }\n",
                1,
            ),
            (
                "class K { IEnumerable<int> F() { yield return 1; G(); } }\n",
                0,
            ),
        ],
    );
}

// A switch section holds statements, not a body, so two empty blocks among different
// sections are no duplicate branches.
#[test]
fn csharp_duplicate_branches() {
    check_in(
        duplicate_branches,
        "csharp",
        &[
            (
                "class K { int F(bool c) { if (c) { return 1; } else { return 1; } } }\n",
                1,
            ),
            (
                "class K { int F(bool c) { if (c) { return 1; } else { return 2; } } }\n",
                0,
            ),
            (
                "class K { void F(int e) { switch (e) { case 1: { } break; case 2: { } break; default: G(); break; } } }\n",
                0,
            ),
        ],
    );
}

// An empty constructor taking no parameters sets who may construct the type, `private` to
// forbid it, so it does its work in its signature. One taking parameters drops them.
#[test]
fn a_csharp_empty_parameterless_constructor_is_no_empty_body() {
    check_in(
        empty_bodies,
        "csharp",
        &[
            ("class K { private K() { } }\n", 0),
            ("class K { public K(int n) { } }\n", 1),
            ("class K { public void F() { } }\n", 1),
        ],
    );
}

// `if let`, `guard let`, a `for` item, a tuple's elements and a case pattern's variables
// each bind a local. A case pattern's enum case name, `.s` in `case let .s(l)`, binds none.
#[test]
fn swift_unused_locals() {
    check_in(
        unused_locals,
        "swift",
        &[
            ("func f() { let x = 1 }\n", 1),
            ("func f() -> Int { let a = 1; let b = 2; return a }\n", 1),
            (
                "func f(_ o: Int?) -> Int { if let n = o { return n }; return 0 }\n",
                0,
            ),
            (
                "func f(_ o: Int?) -> Int { guard let n = o else { return 0 }; return n }\n",
                0,
            ),
            ("func f(_ xs: [Int]) { for x in xs { } }\n", 1),
            ("func f() -> Int { let (a, b) = (1, 2); return a }\n", 1),
            (
                "func f(_ r: R) -> Int { switch r { case .b(let x): return x; default: return 0 } }\n",
                0,
            ),
            (
                "func f(_ r: R) -> Int { switch r { case .b(let x): return 0; default: return 1 } }\n",
                1,
            ),
            (
                "func f(_ a: M, _ b: M) -> Bool { switch (a, b) { case let (.s(l), .s(r)): return l == r; default: return false } }\n",
                0,
            ),
            (
                "func f(_ r: R) -> Int { switch r { case let .c(y, z): return y; default: return 0 } }\n",
                1,
            ),
            (
                "func f(_ r: R) -> Int { switch r { case .a(.b(let x)): return 0; default: return 1 } }\n",
                1,
            ),
        ],
    );
}

// A variadic parameter is a parameter like any other; a requirement keeps its parameters.
#[test]
fn swift_unused_parameters() {
    check_in(
        unused_parameters,
        "swift",
        &[
            ("func f(_ a: Int, _ b: Int) -> Int { a }\n", 1),
            ("func f(_ a: Int) -> Int { a }\n", 0),
            ("func f(items: Int...) -> Int { 0 }\n", 1),
            ("protocol P { func f(_ a: Int) }\n", 0),
            ("func f(_ cb: (Int) -> Void) { cb(1) }\n", 0),
        ],
    );
}

#[test]
fn a_swift_catch_without_code_is_empty() {
    check_in(
        empty_catches,
        "swift",
        &[
            ("func f() { do { try g() } catch { } }\n", 1),
            ("func f() { do { try g() } catch let e { log(e) } }\n", 0),
            (
                "func f() { do { try g() } catch {\n // Best effort.\n } }\n",
                0,
            ),
        ],
    );
}

// `#if` and `#else` sit among the statements they guard, so a jump in one branch leaves the
// other reachable. `fatalError` never returns.
#[test]
fn a_swift_jump_statement_ends_its_block() {
    check_in(
        unreachable_statements,
        "swift",
        &[
            ("func f() { return; g() }\n", 1),
            ("func f() throws { throw E.bad; g() }\n", 1),
            ("func f() { fatalError(\"x\"); g() }\n", 1),
            (
                "func f() -> Int {\n#if DEBUG\nreturn 1\n#else\nreturn 2\n#endif\n}\n",
                0,
            ),
            (
                "func f(_ xs: [Int]) { for x in xs { if x > 0 { break }; g() } }\n",
                0,
            ),
        ],
    );
}

// A switch is no `conditional`: its entries hold statements and no body, so comparing the
// bodies inside them would call two identical closures among different entries duplicates.
#[test]
fn swift_duplicate_branches() {
    check_in(
        duplicate_branches,
        "swift",
        &[
            (
                "func f(_ c: Bool) -> Int { if c { return 1 } else { return 1 } }\n",
                1,
            ),
            (
                "func f(_ c: Bool) -> Int { if c { return 1 } else { return 2 } }\n",
                0,
            ),
            (
                "func f(_ e: Int) { switch e { case 1: run { g() }; case 2: run { g() }; default: h() } }\n",
                0,
            ),
        ],
    );
}

// An empty initializer taking no parameters sets who may construct the type, `private` to
// forbid it, so it does its work in its signature. One taking parameters drops them.
#[test]
fn a_swift_empty_parameterless_initializer_is_no_empty_body() {
    check_in(
        empty_bodies,
        "swift",
        &[
            ("struct K { private init() { } }\n", 0),
            ("struct K { init(n: Int) { } }\n", 1),
            ("struct K { func f() { } }\n", 1),
        ],
    );
}

// An optional binding naming the value it unwraps, `if let x`, `if let x = x` or
// `guard let x = self.x`, rebinds that name as Swift's shorthand writes it, so it hides
// nothing. A binding of another value hides the outer name as any local does.
#[test]
fn swift_shadowed_variables() {
    check_in(
        shadowed_variables,
        "swift",
        &[
            (
                "func f(_ x: Int?) -> Int { if let x { return x }; return 0 }\n",
                0,
            ),
            (
                "func f(_ x: Int?) -> Int { if let x = x { return x }; return 0 }\n",
                0,
            ),
            (
                "struct K { var x: Int?\n func f() -> Int { guard let x = self.x else { return 0 }; return x } }\n",
                0,
            ),
            (
                "func f(_ x: Int?, _ y: Int?) -> Int { while let y, let x { return x + y }; return 0 }\n",
                0,
            ),
            (
                "func f(_ x: Int?, _ o: Int?) -> Int { if let x = o { return x }; return 0 }\n",
                1,
            ),
            (
                "struct K { var x: Int?\n func f(_ o: K) -> Int { if let x = o.x { return x }; return 0 } }\n",
                1,
            ),
            (
                "struct K { var x: Int?\n func f() -> Int { guard let x = self.y else { return 0 }; return x } }\n",
                1,
            ),
            (
                "struct K { var x: Int\n func f() -> Int { let x = 2; return x } }\n",
                1,
            ),
        ],
    );
}

// Elixir joins two strings with `<>` and two lists with `++`, and `--` takes a list from
// itself: a doubling and an emptying, none a typo.
#[test]
fn elixir_operators_where_equal_operands_are_ordinary() {
    check_in(
        identical_operands,
        "elixir",
        &[
            ("def f(s), do: s <> s\n", 0),
            ("def f(l), do: l ++ l\n", 0),
            ("def f(l), do: l -- l\n", 0),
            ("def f(x), do: x == x\n", 1),
            ("def f(a), do: a and a\n", 1),
        ],
    );
}

// A parameter is a bare name, one with a default, or the name a pattern binds whole. A
// `do:` body is read as a body, and a head without one declares its parameters.
#[test]
fn elixir_unused_parameters() {
    check_in(
        unused_parameters,
        "elixir",
        &[
            ("def f(a, b), do: a\n", 1),
            ("def f(a, _b), do: a\n", 0),
            ("def f(a, b \\\\ 1), do: a\n", 1),
            ("def f(%{k: v} = m), do: v\n", 1),
            ("def f(%{k: v} = m), do: {v, m}\n", 0),
            ("def f(a, b) do\n  a\nend\n", 1),
            ("def f(a, b) when b > 0, do: a\n", 0),
            ("def f(a, b \\\\ 1)\n", 0),
            ("defp f({:a, _} = alias, env), do: {alias, env}\n", 0),
            ("defp f(ref, ref), do: :ok\n", 0),
            (
                "defmacro m(opts) do\n  quote do\n    @o unquote(opts)\n  end\nend\n",
                0,
            ),
        ],
    );
}

// A pattern binds each name it holds; a pinned `^x` reads one. Binding a name again in the
// same block makes one variable.
#[test]
fn elixir_unused_locals() {
    check_in(
        unused_locals,
        "elixir",
        &[
            ("def f do\n  x = 1\n  2\nend\n", 1),
            ("def f do\n  x = 1\n  x = x + 1\n  x\nend\n", 0),
            ("def f do\n  {:ok, v} = g()\n  1\nend\n", 1),
            ("def f do\n  {:ok, _v} = g()\n  1\nend\n", 0),
            ("def f(x) do\n  ^x = g()\n  1\nend\n", 0),
            (
                "def f do\n  case g() do\n    {:ok, v} -> 1\n  end\nend\n",
                1,
            ),
            ("def f do\n  for x <- g(), do: x\nend\n", 0),
            ("def f do\n  cond do\n    x > 1 -> 1\n  end\nend\n", 0),
            ("def f do\n  alias = g()\n  alias\nend\n", 0),
            ("def f(d) do\n  <<x::binary>> = d\n  x\nend\n", 0),
            (
                "def f(d) do\n  <<_::16, x::binary-size(2)>> = d\n  x\nend\n",
                0,
            ),
            ("def f(d) do\n  <<x::utf8, _::binary>> = d\n  x\nend\n", 0),
            (
                "def f do\n  quote do\n    unquote(c) = g(unquote(c))\n  end\nend\n",
                0,
            ),
            (
                "def f do\n  with u when is_binary(u) <- g(), do: u\nend\n",
                0,
            ),
            ("def f do\n  x = g()\n  @a x\nend\n", 0),
            ("def f(x) do\n  y = -h(x)\n  y\nend\n", 0),
        ],
    );
}

// Elixir rebinds a name by matching it again, in an arm, a `fn` clause or a nested block as in
// a statement, so no binding hides another.
#[test]
fn elixir_rebinding_shadows_nothing() {
    check_in(
        shadowed_variables,
        "elixir",
        &[
            ("def f(x) do\n  case g() do\n    x -> x\n  end\nend\n", 0),
            ("def f(x) do\n  Enum.map(x, fn x -> x end)\nend\n", 0),
            (
                "def f(x, c) do\n  if c do\n    x = x + 1\n    x\n  end\nend\n",
                0,
            ),
            ("def f do\n  y = 1\n  y = y + 1\n  y\nend\n", 0),
        ],
    );
}

// A `rescue`, `else` or `after` block runs after a jump in the `do` part before it.
#[test]
fn elixir_code_after_a_raise_is_unreachable_until_a_handler() {
    check_in(
        unreachable_statements,
        "elixir",
        &[
            ("def f do\n  raise \"x\"\n  1\nend\n", 1),
            ("def f do\n  raise \"x\"\nrescue\n  e -> e\nend\n", 0),
            (
                "def f(c) do\n  if c do\n    raise \"x\"\n  else\n    1\n  end\nend\n",
                0,
            ),
            (
                "def f do\n  g(fn ->\n    throw(:x)\n    1\n  end)\nend\n",
                1,
            ),
            ("def f(x) do\n  x = raise_if(x)\n  x\nend\n", 0),
        ],
    );
}

// The arms of a keyword `if` and of a `case` or `cond` are compared, the last two only with
// an arm matching anything. A `receive` takes the message its arm matches, so its arms are
// never compared. A block `if` holds its `else` inside its `do`, so its arms never are, and a
// `fn` body is no arm.
#[test]
fn elixir_duplicate_branches() {
    check_in(
        duplicate_branches,
        "elixir",
        &[
            ("def f(c), do: if(c, do: g(), else: g())\n", 1),
            ("def f(c), do: if(c, do: g(), else: h())\n", 0),
            (
                "def f(x) do\n  case x do\n    1 -> g()\n    _ -> g()\n  end\nend\n",
                1,
            ),
            (
                "def f(x) do\n  case x do\n    1 -> g()\n    _ -> h()\n  end\nend\n",
                0,
            ),
            (
                "def f(x) do\n  case x do\n    1 -> g()\n    2 -> g()\n  end\nend\n",
                0,
            ),
            (
                "def f(x) do\n  case x do\n    1 -> g()\n    y when y > 2 -> g()\n  end\nend\n",
                0,
            ),
            (
                "def f(x) do\n  case x do\n    1 -> g()\n    true -> g()\n  end\nend\n",
                0,
            ),
            (
                "def f(c, d) do\n  cond do\n    c -> g()\n    d -> g()\n  end\nend\n",
                0,
            ),
            (
                "def f(c) do\n  cond do\n    c -> g()\n    true -> g()\n  end\nend\n",
                1,
            ),
            (
                "def f(c) do\n  cond do\n    c -> g()\n    :else -> g()\n  end\nend\n",
                1,
            ),
            (
                "def f(c) do\n  cond do\n    c -> g()\n    :false -> g()\n  end\nend\n",
                0,
            ),
            (
                "def f do\n  receive do\n    {:a, _} -> g()\n  after\n    0 -> g()\n  end\nend\n",
                0,
            ),
            (
                "def f do\n  receive do\n    {:a, _} -> g()\n  after\n    0 -> h()\n  end\nend\n",
                0,
            ),
            (
                "def f do\n  receive do\n    {:a, _} -> g()\n    {:b, _} -> g()\n  end\nend\n",
                0,
            ),
            (
                "def f do\n  receive do\n    {:a, _} -> g()\n    _ -> g()\n  end\nend\n",
                0,
            ),
            (
                "def f(c, l, m) do\n  if c do\n    Enum.map(l, fn x -> x end)\n  else\n    Enum.map(m, fn x -> x end)\n  end\nend\n",
                0,
            ),
        ],
    );
}

// A `rescue` or `catch` clause is a handler. One returning only `nil` swallows the error.
// `catch kind, value` catches exits when its kind is a variable or `:exit`.
#[test]
fn elixir_handlers() {
    check_in(
        empty_catches,
        "elixir",
        &[
            (
                "def f do\n  try do\n    g()\n  rescue\n    _ -> nil\n  end\nend\n",
                1,
            ),
            (
                "def f do\n  try do\n    g()\n  rescue\n    e -> log(e)\n  end\nend\n",
                0,
            ),
            ("def f do\n  g()\ncatch\n  _, _ -> nil\nend\n", 1),
        ],
    );
    check_in(
        broad_catches,
        "elixir",
        &[
            ("def f do\n  g()\ncatch\n  _, _ -> :error\nend\n", 1),
            ("def f do\n  g()\ncatch\n  :exit, _ -> :error\nend\n", 1),
            ("def f do\n  g()\ncatch\n  :throw, v -> v\nend\n", 0),
            ("def f do\n  g()\ncatch\n  v -> v\nend\n", 0),
            ("def f do\n  g()\nrescue\n  e -> e\nend\n", 0),
            ("def f do\n  g()\ncatch\n  :error, e -> e\nend\n", 0),
        ],
    );
}
