use crate::support::indexed::{Indexed, index, julia, python};
use deadhead_core::{FileView, NodeId, broad_catches};
use deadhead_testkit::scan::bundled;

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

fn trivial_wrappers(view: &FileView<'_>) -> Vec<NodeId> {
    bundled("trivial_wrapper", view)
}

fn stub_markers(view: &FileView<'_>) -> Vec<NodeId> {
    bundled("stub_marker", view)
}

fn unreachable_statements(view: &FileView<'_>) -> Vec<NodeId> {
    bundled("unreachable_after_jump", view)
}

fn empty_catches(view: &FileView<'_>) -> Vec<NodeId> {
    bundled("empty_catch", view)
}

impl Indexed {
    fn hits(&self, flag: Flag) -> usize {
        flag(&self.view()).len()
    }

    /// Whether the only unit's node has an empty body.
    fn only_empty(&self) -> bool {
        assert_eq!(self.index.units().len(), 1, "{}", self.source);
        bundled("empty_body", &self.view()).contains(&self.index.units()[0].node())
    }
}

/// Asserts `flag` hits each `(source, count)` case `count` times, parsing it with `parse`.
fn assert_hits(parse: fn(&str) -> Indexed, flag: Flag, cases: &[(&str, usize)]) {
    for &(src, want) in cases {
        assert_eq!(parse(src).hits(flag), want, "{src}");
    }
}

#[test]
fn empty_catches_julia() {
    assert_hits(
        julia,
        empty_catches,
        &[
            ("try\n    f()\ncatch\nend\n", 1),
            // An exception variable but no body still swallows the error.
            ("try\n    f()\ncatch e\nend\n", 1),
            ("try\n    f()\ncatch e\n    h(e)\nend\n", 0),
        ],
    );
}

#[test]
fn identical_operands_julia() {
    assert_hits(
        julia,
        identical_operands,
        &[
            // Equal operands almost always mean a mistake.
            ("f(x) = x == x", 1),
            ("f(a) = a && a", 1),
            ("f(x) = x < x", 1),
            // Different operands are fine; the outer comparison fires once, the inner sums do not.
            ("f(x, y) = x == y", 0),
            ("f(a, b) = (a + b) == (a + b)", 1),
            // Doubling and the `x != x` NaN check are ordinary.
            ("f(x) = x + x", 0),
            ("f(x) = x != x", 0),
            // `=>` pairs an identity entry in a canonicalisation table.
            ("f() = Dict(\"Accept\" => \"Accept\")", 0),
            ("f() = (:a => :a)", 0),
        ],
    );
}

#[test]
fn identical_operands_tolerate_reformatting_but_not_renaming() {
    assert_hits(
        julia,
        identical_operands,
        &[
            ("f(a, b) = (a +  b) == (a+b)", 0),
            ("f(a, b) = (a +  b) == (a + \n b)", 1),
        ],
    );
}

#[test]
fn duplicate_branches_julia() {
    assert_hits(
        julia,
        duplicate_branches,
        &[
            // Every arm runs the same code, so the condition decides nothing.
            ("if c\n    a()\nelse\n    a()\nend\n", 1),
            ("if c\n    a()\nelseif d\n    a()\nelse\n    a()\nend\n", 1),
            // Distinct arms are the normal case; a single arm has nothing to compare.
            ("if c\n    a()\nelse\n    b()\nend\n", 0),
            ("if c\n    a()\nend\n", 0),
            ("if c\n    a()\nelseif d\n    b()\nelse\n    a()\nend\n", 0),
        ],
    );
}

#[test]
fn unreachable_statements_julia() {
    assert_hits(
        julia,
        unreachable_statements,
        &[
            // Code after an unconditional return never runs.
            ("function f()\n    return 1\n    g()\nend\n", 1),
            // One finding per block, anchored on the first dead statement.
            ("function f()\n    return 1\n    g()\n    h()\nend\n", 1),
            ("function f()\n    return 1\nend\n", 0),
            // A conditional return leaves the following code reachable.
            ("function f(x)\n    x > 0 && return 1\n    g()\nend\n", 0),
        ],
    );
}

#[test]
fn unreachable_statements_anchor_on_the_first_dead_statement() {
    let i = julia("function f()\n    return 1\n    g()\n    h()\nend\n");
    let hits = unreachable_statements(&i.view());
    assert_eq!(i.flat.start_point(hits[0]).row + 1, 3);
}

#[test]
fn redundant_logic_python() {
    assert_hits(
        python,
        identical_operands,
        &[
            ("x = a == a", 1),
            ("x = a + a", 0),
            // A chained comparison is one n-ary node, not a binary pair.
            ("x = a == b == a", 0),
            ("x = lo <= x <= lo", 0),
        ],
    );
    assert_hits(
        python,
        duplicate_branches,
        &[
            ("if c:\n    a()\nelse:\n    a()\n", 1),
            ("if c:\n    a()\nelse:\n    b()\n", 0),
        ],
    );
    assert_hits(
        python,
        unreachable_statements,
        &[("def f():\n    return 1\n    g()\n", 1)],
    );
}

#[test]
fn stub_markers_julia() {
    assert_hits(
        julia,
        stub_markers,
        &[
            ("function f()\n    # TODO: implement\n    1\nend\n", 1),
            ("# FIXME later\nx = 1\n", 1),
            ("function f()\n    # ordinary note\n    1\nend\n", 0),
        ],
    );
}

#[test]
fn stub_markers_match_whole_words_in_any_case() {
    assert_hits(
        julia,
        stub_markers,
        &[
            ("# todo: later\nx = 1\n", 1),
            ("# hack_around and TODOS\nx = 1\n", 0),
            ("# (XXX)\nx = 1\n", 1),
        ],
    );
}

// A word boundary is read by Unicode: a letter in any script continues the word, and
// punctuation outside ASCII ends it.
#[test]
fn stub_markers_read_word_boundaries_past_ascii() {
    assert_hits(
        julia,
        stub_markers,
        &[
            ("# TODO修复\nx = 1\n", 0),
            ("# éTODO\nx = 1\n", 0),
            ("# TODO：修复\nx = 1\n", 1),
            ("# «FIXME»\nx = 1\n", 1),
        ],
    );
}

#[test]
fn stub_markers_python() {
    assert_hits(
        python,
        stub_markers,
        &[("def s():\n    # TODO: x\n    return 1\n", 1)],
    );
}

#[test]
fn empty_body_julia() {
    assert!(julia("function g()\nend\n").only_empty());
    assert!(!julia("function g()\n    1\nend\n").only_empty());
    // A short-form def's expression body always does work.
    assert!(!julia("f(x) = x + 1\n").only_empty());
    // A bare `function f end` is a forward declaration, a contract.
    assert!(!julia("function f end\n").only_empty());
    // A zero-argument method with an empty body is a real empty implementation.
    assert!(julia("function f() end\n").only_empty());
    // A `where`-qualified empty method keeps its call signature.
    assert!(julia("function f(x) where T end\n").only_empty());
}

#[test]
fn empty_body_python() {
    // A pass-only body is an empty stub even though pass is a statement.
    assert!(python("def e():\n    pass\n").only_empty());
    assert!(!python("def e():\n    return 1\n").only_empty());
}

#[test]
fn empty_catches_python() {
    assert_hits(
        python,
        empty_catches,
        &[
            ("try:\n    f()\nexcept:\n    pass\n", 1),
            ("try:\n    f()\nexcept Exception as e:\n    h(e)\n", 0),
        ],
    );
}

#[test]
fn unused_parameters_julia() {
    assert_hits(
        julia,
        unused_parameters,
        &[
            // A parameter no expression in the body references is dead weight.
            ("function f(x, y)\n    return x\nend\n", 1),
            ("function f(x, y)\n    return x + y\nend\n", 0),
            ("f(x, y) = x\n", 1),
            ("f(x, y) = x + y\n", 0),
            // A typed parameter is matched by its name; a dispatch-only one has no name.
            ("function f(x::Int, y::Int)\n    return x\nend\n", 1),
            ("f(x, ::Int) = x\n", 0),
            // Keyword, default and slurp parameters count like any other.
            ("function f(x; verbose = false)\n    return x\nend\n", 1),
            ("function f(x, y = 1)\n    return x\nend\n", 1),
            ("function f(x, rest...)\n    return x\nend\n", 1),
            // A leading underscore is the deliberate-unused convention.
            ("function f(x, _unused)\n    return x\nend\n", 0),
            // A use inside a nested closure is a use.
            ("function f(x)\n    return () -> x + 1\nend\n", 0),
            // An arrow closure is not a unit; a nested short-form def is, with its own parameters.
            ("function f(a)\n    g = (b) -> 1\n    return g(a)\nend\n", 0),
            (
                "function f(a)\n    helper(b) = 1\n    return helper(a)\nend\n",
                1,
            ),
            (
                "function f(a)\n    helper(b) = b + 1\n    return helper(a)\nend\n",
                0,
            ),
            // Empty and bodyless functions are already the empty_body finding.
            ("function f(x) end\n", 0),
            ("function f end\n", 0),
        ],
    );
}

#[test]
fn unused_parameters_python() {
    assert_hits(
        python,
        unused_parameters,
        &[
            ("def f(a, b):\n    return a\n", 1),
            ("def f(a, b):\n    return a + b\n", 0),
            ("def f(a, b=1):\n    return a\n", 1),
        ],
    );
}

#[test]
fn unused_parameters_need_a_scopes_query() {
    // Uses are read from the scopes query's references, so without one every named
    // parameter would read as dead. The pass skips instead.
    let query = "(function_definition) @function\n(block) @body\n(parameters) @parameter\n\
                 (parameters (identifier) @parameter_name)\n(identifier) @name\n";
    let i = index(
        "python",
        &tree_sitter_python::LANGUAGE.into(),
        query,
        "def f(a, b):\n    return a + b\n",
    );
    assert_eq!(i.hits(unused_parameters), 0);
}

// A local nothing reads is a leftover.
#[test]
fn unused_locals_flag_a_local_nothing_reads_julia() {
    assert_hits(
        julia,
        unused_locals,
        &[
            ("function f()\n    x = 1\n    y = 2\n    return x\nend\n", 1),
            ("function f()\n    x = 1\n    return x\nend\n", 0),
        ],
    );
}

// Reassignment is one variable, flagged once when never read.
#[test]
fn unused_locals_read_a_reassignment_as_one_variable_julia() {
    assert_hits(
        julia,
        unused_locals,
        &[
            ("function f()\n    x = 1\n    x = 2\n    return 3\nend\n", 1),
            ("function f()\n    x = 1\n    x = 2\n    return x\nend\n", 0),
        ],
    );
}

// An unused loop binding is flagged; the underscore convention escapes.
#[test]
fn unused_locals_flag_a_loop_binding_but_not_an_underscore_julia() {
    assert_hits(
        julia,
        unused_locals,
        &[
            (
                "function f(n)\n    for i in 1:n\n        g()\n    end\n    return n\nend\n",
                1,
            ),
            (
                "function f(n)\n    for _ in 1:n\n        g()\n    end\n    return n\nend\n",
                0,
            ),
            ("function f()\n    _tmp = g()\n    return 1\nend\n", 0),
        ],
    );
}

// A top-level binding belongs to `unreferenced`, not here.
#[test]
fn unused_locals_leave_a_top_level_binding_out_julia() {
    assert_hits(julia, unused_locals, &[("x = 1\n", 0)]);
}

// Assignment-shaped non-bindings never flag: a keyword argument, a NamedTuple field.
#[test]
fn unused_locals_skip_assignment_shaped_non_bindings_julia() {
    assert_hits(
        julia,
        unused_locals,
        &[
            (
                "function f(xs)\n    sort!(xs; by = abs)\n    return xs\nend\n",
                0,
            ),
            ("function f()\n    return (added = true, cur = 1)\nend\n", 0),
        ],
    );
}

// Rebinding an enclosing local from a nested scope is the same variable.
#[test]
fn unused_locals_read_a_nested_rebinding_as_the_same_variable_julia() {
    assert_hits(
        julia,
        unused_locals,
        &[(
            "function f(xs)\n    best = 0\n    for x in xs\n        best = x\n    end\n    return best\nend\n",
            0,
        )],
    );
}

#[test]
fn unused_locals_python() {
    assert_hits(
        python,
        unused_locals,
        &[
            ("def f():\n    x = 1\n    return 2\n", 1),
            ("def f():\n    x = 1\n    return x\n", 0),
        ],
    );
}

#[test]
fn broad_catches_python_and_julia() {
    assert_hits(
        python,
        broad_catches,
        &[
            // Only handlers that swallow interrupts and exits, not the merely-wide tier.
            ("try:\n    f()\nexcept:\n    pass\n", 1),
            ("try:\n    f()\nexcept BaseException:\n    pass\n", 1),
            ("try:\n    f()\nexcept Exception:\n    pass\n", 0),
            ("try:\n    f()\nexcept ValueError:\n    pass\n", 0),
            ("try:\n    f()\nexcept BaseException as e:\n    log(e)\n", 1),
        ],
    );
    // An untyped catch is the language's only form, not a choice.
    assert_hits(
        julia,
        broad_catches,
        &[(
            "function f()\n    try\n        g()\n    catch e\n    end\nend\n",
            0,
        )],
    );
}

#[test]
fn shadowed_variables_julia() {
    assert_hits(
        julia,
        shadowed_variables,
        &[
            // A loop binding or a `let` over an existing local hides the outer one.
            (
                "function f(n)\n    x = 1\n    for x in 1:n\n        g(x)\n    end\n    return x\nend\n",
                1,
            ),
            (
                "function f()\n    y = 1\n    let y = 2\n        g(y)\n    end\n    return y\nend\n",
                1,
            ),
            // A plain assignment inside a loop rebinds the enclosing local.
            (
                "function f(xs)\n    best = 0\n    for x in xs\n        best = x\n    end\n    return best\nend\n",
                0,
            ),
            // Distinct names shadow nothing; underscores opt out.
            (
                "function f(n)\n    x = 1\n    for i in 1:n\n        g(i)\n    end\n    return x\nend\n",
                0,
            ),
            (
                "function f()\n    _x = 1\n    let _x = 2\n        g(_x)\n    end\n    return 1\nend\n",
                0,
            ),
        ],
    );
}

#[test]
fn shadowed_variables_python() {
    assert_hits(
        python,
        shadowed_variables,
        &[
            // A nested function's local hiding an enclosing local.
            (
                "def f():\n    x = 1\n    def g():\n        x = 2\n        return x\n    return g() + x\n",
                1,
            ),
            (
                "def f():\n    x = 1\n    def g():\n        y = 2\n        return y\n    return g() + x\n",
                0,
            ),
        ],
    );
}

#[test]
fn trivial_wrappers_julia() {
    assert_hits(
        julia,
        trivial_wrappers,
        &[
            ("function f(x)\n    g(x)\nend\n", 1),
            ("function f(x)\n    return g(x)\nend\n", 1),
            ("function f(x)\n    y = g(x)\n    return y + 1\nend\n", 0),
            // A short-form def whose expression is one delegating call is a wrapper.
            ("f(x) = g(x)\n", 1),
            ("f(x) = x + 1\n", 0),
        ],
    );
}

#[test]
fn a_top_level_binding_is_not_an_unused_local() {
    // `spare` is bound at top level and never read: `unreferenced`'s question.
    let i = julia("used = 1\nspare = 2\nprintln(used)\n");
    assert_ne!(i.index.units(), []);
    assert_eq!(i.hits(unused_locals), 0);
    assert_eq!(i.hits(unused_parameters), 0);
}
