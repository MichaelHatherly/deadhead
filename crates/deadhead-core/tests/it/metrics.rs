use crate::support::indexed::{Indexed, julia, python};
use deadhead_core::{
    Band, FileView, NPATH_CAP, Unit, boolean_complexity, cognitive_complexity, cyclomatic, fan_out,
    function_length, has_control, local_count, nesting_depth, npath, parameter_count, return_count,
    severity,
};

impl Indexed {
    fn units(&self) -> &[Unit] {
        self.index.units()
    }

    /// The only unit, asserting there is one.
    fn only(&self) -> &Unit {
        assert_eq!(self.units().len(), 1, "{}", self.source);
        &self.units()[0]
    }

    /// The unit starting on line 1, the outer function of a nested pair.
    fn outer(&self) -> &Unit {
        self.first_starting_on_line_one(true)
    }

    /// The first unit not starting on line 1.
    fn inner(&self) -> &Unit {
        self.first_starting_on_line_one(false)
    }

    /// The first unit whose start on line 1 is `on_line_one`.
    fn first_starting_on_line_one(&self, on_line_one: bool) -> &Unit {
        self.units()
            .iter()
            .find(|u| (u.firstline() == 1) == on_line_one)
            .unwrap()
    }

    fn named(&self, name: &str) -> &Unit {
        let v = self.view();
        self.units()
            .iter()
            .find(|u| v.unit_name(u) == name)
            .unwrap()
    }

    fn metric(&self, f: Metric, u: &Unit) -> usize {
        f(&self.view(), u)
    }
}

type Metric = fn(&FileView<'_>, &Unit) -> usize;

/// `metric` over the only unit of `i`.
fn only(i: &Indexed, metric: Metric) -> usize {
    i.metric(metric, i.only())
}

/// `metric` over the first unit of `i`.
fn first(i: &Indexed, metric: Metric) -> usize {
    i.metric(metric, &i.units()[0])
}

/// Asserts `metric` reads the only unit of each `(source, value)` case at `value`, parsing
/// it with `parse`.
fn assert_reads(parse: fn(&str) -> Indexed, metric: Metric, cases: &[(&str, usize)]) {
    for &(src, want) in cases {
        assert_eq!(only(&parse(src), metric), want, "{src}");
    }
}

#[test]
fn cyclomatic_julia() {
    // A straight-line function has complexity 1.
    //
    // if(+1) && (+1) for(+1) while(+1) elseif(+1) ||(+1) ternary(+1) catch(+1) over a base
    // of 1 gives 9. The comprehension guard is not a decision point.
    let src = "function f(x, y)
    if x > 0 && y > 0
        for i in 1:x
            while i > 0
                i -= 1
            end
        end
    elseif x < 0 || y < 0
        z = x > 0 ? 1 : 2
    end
    try
        g()
    catch e
        h()
    end
    return [i for i in 1:x if i > 2]
end
";
    assert_reads(
        julia,
        cyclomatic,
        &[("function f(x)\n    x + 1\nend\n", 1), (src, 9)],
    );
}

#[test]
fn cyclomatic_on_a_short_form_def_julia() {
    let i = julia("f(x) = x > 0 ? x : -x\n");
    assert_eq!(only(&i, cyclomatic), 2); // base + ternary
    assert_eq!(function_length(&i.view(), i.only()), 1);
}

#[test]
fn nested_functions_do_not_inflate_the_enclosing_unit_julia() {
    // `outer` owns one `for`; the closure's `if` and `&&` belong to the closure.
    let i = julia(
        "function outer(xs)
    for x in xs
        g = function (y)
            if y > 0 && y < 10
                return y
            end
        end
    end
    return xs
end
",
    );
    assert_eq!(i.metric(cyclomatic, i.outer()), 2); // base + for
    assert_eq!(i.metric(nesting_depth, i.outer()), 1); // the for only
    assert_eq!(i.metric(cyclomatic, i.inner()), 3); // base + if + &&
    assert_eq!(i.metric(nesting_depth, i.inner()), 1); // the if only
}

#[test]
fn nested_short_form_def_is_its_own_unit_julia() {
    let i = julia("function outer(x)\n    inner(y) = y > 0 ? y : -y\n    return inner(x)\nend\n");
    assert_eq!(i.units().len(), 2);
    // The nested def's ternary belongs to inner, so it never inflates outer.
    assert_eq!(i.metric(cyclomatic, i.named("outer")), 1);
    assert_eq!(i.metric(nesting_depth, i.named("outer")), 0);
    assert_eq!(i.metric(cyclomatic, i.named("inner")), 2);
}

#[test]
fn function_length_julia() {
    let i = julia("function f(x)\n    y = x + 1\n    return y\nend\n");
    assert_eq!(function_length(&i.view(), i.only()), 4);
}

#[test]
fn nesting_depth_julia() {
    let src = "function f(x)
    if x > 0
        for i in 1:x
            while i > 0
                i -= 1
            end
        end
    end
end
";
    assert_reads(
        julia,
        nesting_depth,
        &[("function f(x)\n    x + 1\nend\n", 0), (src, 3)],
    );
}

#[test]
fn parameter_count_julia() {
    assert_reads(
        julia,
        parameter_count,
        &[
            ("function f(x, y, z)\n    x\nend\n", 3),
            ("function g()\n    0\nend\n", 0),
            // Type annotations on parameters still count as one parameter each.
            ("function h(a::Int, b)\n    a\nend\n", 2),
            // Keyword arguments are named at the call site, so only the positional parameters
            // before the `;` separator count.
            ("function k(a, b::Int; c=1, d=2)\n    a\nend\n", 2),
            // A keyword-only signature has no positional parameters.
            ("function m(; a=1, b=2)\n    a\nend\n", 0),
            // A line comment among the parameters is not a parameter.
            ("function n(  # a note\n    a, b, c, d,\n)\n    a\nend\n", 4),
            // A block comment between parameters likewise does not count.
            ("function p(a, #= inline =# b, c)\n    a\nend\n", 3),
        ],
    );
}

#[test]
fn parameter_count_reads_no_signature_from_top_level_code_julia() {
    // Julia spells a call's arguments as an `argument_list` too; top-level code has no
    // signature to read.
    assert_eq!(only(&julia("g(a, b, c, d, e, f)\n"), parameter_count), 0);
}

#[test]
fn parameter_count_counts_only_positional_params_python() {
    assert_reads(
        python,
        parameter_count,
        &[
            // `*args`, `**kwargs`, and the keyword-only params after a bare `*` are named at the
            // call site, so they do not count.
            ("def f(self, a, b, *args, **kwargs):\n    pass\n", 3),
            ("def f(a, *, b):\n    pass\n", 1),
            ("def f(a, **kwargs):\n    pass\n", 1),
            // An annotated splat (`*args: T`) wraps the splat in a typed parameter; it still opens
            // the keyword region.
            (
                "def f(self, a, *args: int, b: str, **kwargs: int):\n    pass\n",
                2,
            ),
            // A receiver (`self`/`cls`) is positional and counts.
            ("def f(self, a, b, c, d, e):\n    pass\n", 6),
            // A comment inside the parameter list is not a parameter.
            ("def f(  # a note\n    a, b, c, d,\n):\n    pass\n", 4),
        ],
    );
}

#[test]
fn boolean_complexity_julia() {
    assert_reads(
        julia,
        boolean_complexity,
        &[
            ("function f(a)\n    return a\nend\n", 0),
            // Four operands joined by three operators is one expression of size 3.
            (
                "function f(a, b, c, d)\n    return a && b && c && d\nend\n",
                3,
            ),
            // Two separate two-operator conditions: the max is 2, not 4.
            (
                "function f(a, b, c, d, e, f)\n    if a && b && c\n        x = 1\n    end\n    if d && e && f\n        y = 2\n    end\nend\n",
                2,
            ),
        ],
    );
}

#[test]
fn return_count_julia() {
    let src = "function f(x)\n    if x > 0\n        return 1\n    end\n    if x < 0\n        return 2\n    end\n    return 3\nend\n";
    assert_eq!(only(&julia(src), return_count), 3);
    // A nested function's return belongs to the nested unit, not the enclosing one.
    let i = julia(
        "function outer(x)\n    g = function (y)\n        return y\n    end\n    return x\nend\n",
    );
    assert_eq!(i.metric(return_count, i.outer()), 1);
}

// Straight-line code breaks the flow nowhere.
#[test]
fn cognitive_complexity_of_straight_line_code_is_zero_julia() {
    assert_reads(
        julia,
        cognitive_complexity,
        &[("function f(x)\n    x + 1\nend\n", 0)],
    );
}

// Three ifs nested three deep cost 1 + 2 + 3: each adds one plus its nesting.
#[test]
fn cognitive_complexity_charges_each_if_its_nesting_julia() {
    let src = "function f(x)
    if x > 0
        if x > 1
            if x > 2
                g()
            end
        end
    end
end
";
    assert_reads(julia, cognitive_complexity, &[(src, 6)]);
}

// A boolean run adds one however long; an operator change starts a new run.
#[test]
fn cognitive_complexity_charges_each_boolean_run_once_julia() {
    assert_reads(
        julia,
        cognitive_complexity,
        &[
            (
                "function f(a, b, c)\n    if a && b && c\n        g()\n    end\nend\n",
                2,
            ),
            (
                "function f(a, b, c)\n    if a && b || c\n        g()\n    end\nend\n",
                3,
            ),
        ],
    );
}

// for (1), if under the loop (2), catch at the top (1): a try adds no nesting.
#[test]
fn cognitive_complexity_nests_under_a_loop_but_not_a_try_julia() {
    let src = "function f(xs)
    for x in xs
        if x > 0
            g(x)
        end
    end
    try
        h()
    catch e
        r()
    end
end
";
    assert_reads(julia, cognitive_complexity, &[(src, 4)]);
}

// A nested function carries its own complexity, not the enclosing unit's.
#[test]
fn cognitive_complexity_leaves_a_nested_function_to_it_julia() {
    let i = julia(
        "function outer(xs)
    g = function (y)
        if y > 0 && y < 10
            return y
        end
    end
    for x in xs
        g(x)
    end
end
",
    );
    assert_eq!(i.metric(cognitive_complexity, i.outer()), 1);
}

#[test]
fn cognitive_complexity_scores_else_if_chains_flat() {
    // Each condition in an if/else-if chain is a flat +1, not 1 + 2 + 2.
    let jl =
        julia("function f(x)\n if x>0\n a()\n elseif x>1\n b()\n elseif x>2\n c()\n end\nend\n");
    assert_eq!(only(&jl, cognitive_complexity), 3);
    // Each arm is still an independent path for cyclomatic.
    assert_eq!(only(&jl, cyclomatic), 4);

    // Python's dedicated `elif_clause` scores the same way.
    let py = python(
        "def f(x):\n    if x>0:\n        a()\n    elif x>1:\n        b()\n    elif x>2:\n        c()\n",
    );
    assert_eq!(only(&py, cognitive_complexity), 3);

    // A decision nested under the chain still pays the nesting penalty: if(1) +
    // elseif(1) + for(2).
    let nested =
        julia("function f(x)\n if x>0\n a()\n elseif x>1\n for i in 1:x\n g(i)\n end\n end\nend\n");
    assert_eq!(only(&nested, cognitive_complexity), 4);
}

// A straight-line function has one path.
#[test]
fn npath_of_straight_line_code_is_one_julia() {
    assert_reads(julia, npath, &[("function f(x)\n    x + 1\nend\n", 1)]);
}

#[test]
fn npath_counts_an_ifs_branches_and_its_fall_through_julia() {
    assert_reads(
        julia,
        npath,
        &[
            // if without else: NP(then) + B(cond) + 1.
            (
                "function f(x)\n    if x > 0\n        a()\n    end\nend\n",
                2,
            ),
            // if/elseif/else is exhaustive: no fall-through path.
            (
                "function f(x)\n    if x > 0\n        a()\n    elseif x < 0\n        b()\n    else\n        c()\n    end\nend\n",
                3,
            ),
            // if/elseif without a final else keeps the fall-through path.
            (
                "function f(x)\n    if x > 0\n        a()\n    elseif x < 0\n        b()\n    elseif x == 0\n        c()\n    end\nend\n",
                4,
            ),
        ],
    );
}

#[test]
fn npath_counts_loop_ternary_and_try_paths_julia() {
    assert_reads(
        julia,
        npath,
        &[
            // A loop adds the skip-the-loop path; a for-each has no boolean guard.
            (
                "function f(x)\n    while x > 0\n        a()\n    end\nend\n",
                2,
            ),
            (
                "function f(xs)\n    for x in xs\n        a()\n    end\nend\n",
                2,
            ),
            // A ternary: NP(then) + NP(else) + B(cond).
            ("function f(x)\n    y = x > 0 ? a() : b()\nend\n", 2),
            // try/catch/finally: NP(try) + NP(catch) + NP(finally).
            (
                "function f()\n    try\n        a()\n    catch e\n        b()\n    finally\n        c()\n    end\nend\n",
                3,
            ),
        ],
    );
}

#[test]
fn npath_adds_conditions_and_multiplies_statements_julia() {
    assert_reads(
        julia,
        npath,
        &[
            // Each && / || in a condition adds one path.
            (
                "function f(x)\n    if x > 0 && x < 10 || x == 20\n        a()\n    end\nend\n",
                4,
            ),
            // Sequential statements multiply.
            (
                "function f(x)\n    if x > 0\n        a()\n    end\n    if x < 0\n        b()\n    end\nend\n",
                4,
            ),
        ],
    );
}

#[test]
fn npath_grows_exponentially_where_cyclomatic_grows_linearly_julia() {
    let src = format!(
        "function f(x)\n{}end\n",
        "    if x > 0\n        a()\n    end\n".repeat(10)
    );
    let i = julia(&src);
    assert_eq!(only(&i, npath), 1024);
    assert_eq!(only(&i, cyclomatic), 11);
}

#[test]
fn npath_leaves_a_nested_functions_branches_to_it_julia() {
    let i = julia(
        "function outer(xs)\n    g = function (y)\n        if y > 0\n            return y\n        end\n    end\n    if length(xs) > 0\n        h()\n    end\nend\n",
    );
    assert_eq!(i.metric(npath, i.outer()), 2);
}

#[test]
fn npath_saturates_at_the_cap_julia() {
    let src = format!(
        "function f(x)\n{}end\n",
        "    if x > 0\n        a()\n    end\n".repeat(35)
    );
    assert_eq!(only(&julia(&src), npath), NPATH_CAP);
}

#[test]
fn npath_python() {
    let cases = [
        (
            "def f(x):\n    match x:\n        case 1:\n            a()\n        case _:\n            b()\n",
            2,
        ),
        (
            "def f(x):\n    try:\n        a()\n    except E:\n        b()\n    finally:\n        c()\n",
            3,
        ),
        // The ternary condition sits in the middle (`a if c else b`); its `and` still counts.
        ("def f(x):\n    return a() if x>0 and x<9 else b()\n", 3),
    ];
    for (src, want) in cases {
        assert_eq!(only(&python(src), npath), want, "{src}");
    }
}

#[test]
fn python_scalar_metrics() {
    let i = python(
        "def f(x, y):\n    if x > 0 and y > 0:\n        for i in range(x):\n            while i > 0:\n                i -= 1\n    elif x < 0 or y < 0:\n        z = 1 if x > 0 else 2\n    try:\n        g()\n    except Exception as e:\n        h()\n    return [i for i in range(x) if i > 2]\n",
    );
    // if(+1) and(+1) for(+1) while(+1) elif(+1) or(+1) ternary(+1) except(+1)
    assert_eq!(only(&i, cyclomatic), 9);
    assert_eq!(only(&i, parameter_count), 2);
    assert_eq!(only(&i, nesting_depth), 3);
}

#[test]
fn has_control_agrees_with_cyclomatic_and_nesting() {
    for src in [
        "function f(x)\n    x + 1\nend\n",
        "function f(x)\n    x > 0 && g()\nend\n",
        "function f(x)\n    try\n        g()\n    finally\n        h()\n    end\nend\n",
        "function f(x)\n    g = function (y)\n        y > 0 ? 1 : 2\n    end\nend\n",
    ] {
        let i = julia(src);
        let v = i.view();
        let u = i.outer();
        let want = cyclomatic(&v, u) > 1 || nesting_depth(&v, u) > 0;
        assert_eq!(u.nodes().iter().any(|&n| has_control(&v, n)), want, "{src}");
    }
}

#[test]
fn severity_classifies_against_a_band() {
    assert_eq!(severity(10, (11, 21)), Band::Ok);
    assert_eq!(severity(11, (11, 21)), Band::Warn);
    assert_eq!(severity(21, (11, 21)), Band::High);
}

#[test]
fn local_count_julia() {
    let lc = |src: &str| first(&julia(src), local_count);
    // Plain locals, loop bindings, and locals in nested soft scopes.
    assert_eq!(
        lc(
            "function f(n)\n    a = 1\n    b = 2\n    for i in 1:n\n        c = i\n    end\n    return a + b\nend\n"
        ),
        4
    );
    // A rebinding is the same variable.
    assert_eq!(
        lc("function f()\n    x = 1\n    x = 2\n    return x\nend\n"),
        1
    );
    // Parameters are not locals.
    assert_eq!(lc("function f(x, y)\n    return x + y\nend\n"), 0);
}

#[test]
fn local_count_leaves_discards_and_nested_bindings_out_python() {
    let i = python("def f():\n    a = 1\n    _ = 2\n    def g():\n        b = 3\n    return a\n");
    assert_eq!(i.metric(local_count, i.named("f")), 1);
    assert_eq!(i.metric(local_count, i.named("g")), 1);
}

#[test]
fn local_count_python() {
    let i = python("def f():\n    a = 1\n    b = 2\n    return a + b\n");
    assert_eq!(first(&i, local_count), 2);
}

#[test]
fn fan_out_julia() {
    let fo = |src: &str| first(&julia(src), fan_out);
    // Distinct callables invoked, repeats counted once.
    assert_eq!(fo("function f(x)\n    a(x)\n    b(x)\n    a(x)\nend\n"), 2);
    // A qualified call counts by its final name.
    assert_eq!(
        fo("function f(x)\n    g(x)\n    Base.push!(x, 1)\nend\n"),
        2
    );
    // Recursion is not fan-out, and the signature's own call shape never counts.
    assert_eq!(
        fo("function f(x)\n    return x <= 1 ? 1 : f(x - 1)\nend\n"),
        0
    );
    assert_eq!(fo("function f()\n    return 1\nend\n"), 0);
    // A nested unit's calls belong to it.
    assert_eq!(
        fo("function f(a)\n    helper(b) = g(h(b))\n    return helper(a)\nend\n"),
        1
    );
}
