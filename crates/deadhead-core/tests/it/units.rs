use crate::support::indexed::{Indexed, julia, python};
use deadhead_core::ConceptName;

impl Indexed {
    fn names(&self) -> Vec<&str> {
        let v = self.view();
        self.index.units().iter().map(|u| v.unit_name(u)).collect()
    }
}

fn lines(i: &Indexed) -> Vec<(usize, usize)> {
    i.index
        .units()
        .iter()
        .map(|u| (u.firstline(), u.lastline()))
        .collect()
}

fn callable(i: &Indexed) -> Vec<bool> {
    let v = i.view();
    i.index.units().iter().map(|u| v.is_callable(u)).collect()
}

#[test]
fn function_units_julia() {
    let i = julia("function f(x)\n    x + 1\nend\nfunction g()\n    0\nend\n");
    let units = i.index.units();
    assert_eq!(units.len(), 2);
    assert_eq!(i.flat.kind_name(units[0].node()), "function_definition");
    assert_eq!(lines(&i), [(1, 3), (4, 6)]);
}

#[test]
fn unit_span_covers_first_to_last_node() {
    let src = "x = 1\ny = 2\nfunction f()\n    0\nend\n";
    let i = julia(src);
    let v = i.view();
    let spans: Vec<_> = i
        .index
        .units()
        .iter()
        .map(|u| &src[v.unit_span(u)])
        .collect();
    assert_eq!(spans, ["x = 1\ny = 2", "function f()\n    0\nend"]);
}

#[test]
fn short_form_function_units_julia() {
    let i = julia("f(x) = x + 1\ng(x)::Int = x\nh(x) where {T} = x\n");
    assert_eq!(i.names(), ["f", "g", "h"]);
    assert_eq!(lines(&i), [(1, 1), (2, 2), (3, 3)]);
}

#[test]
fn non_definition_assignments_are_not_callable_units_julia() {
    let i = julia("x = 5\nk::T = nothing\na, b = t\n");
    // They are top-level code, so they are a unit; none of them is a definition.
    assert!(!i.index.units().is_empty());
    assert!(callable(&i).iter().all(|&c| !c));
}

#[test]
fn qualified_definitions_are_named_by_their_final_component_julia() {
    let name = |src: &str| {
        let i = julia(src);
        assert_eq!(i.index.units().len(), 1, "{src}");
        i.names()[0].to_owned()
    };
    // A qualified method is labelled by the method, not the module the lexical scan
    // reaches first, through the `where` and `::T` wrappers too.
    assert_eq!(name("function Base.relpath(x)\n    x\nend\n"), "relpath");
    assert_eq!(
        name("Missings.disallowmissing(df) = df\n"),
        "disallowmissing"
    );
    assert_eq!(name("function Base.show(io, x)\n    x\nend\n"), "show");
    assert_eq!(name("CC.foo(x::T) where {T} = x\n"), "foo");
    // An unqualified definition is unchanged.
    assert_eq!(name("function g(a, b)\n    a\nend\n"), "g");
    assert_eq!(name("h(x) = x + 1\n"), "h");
}

#[test]
fn nested_short_form_def_is_its_own_unit_julia() {
    let i = julia("function outer(x)\n    inner(y) = y > 0 ? y : -y\n    return inner(x)\nend\n");
    assert_eq!(i.names(), ["outer", "inner"]);
    let v = i.view();
    let decisions = |u| {
        v.unit_own_nodes(u)
            .filter(|&n| i.index[ConceptName::Decision].contains(n))
            .count()
    };
    // The nested def's ternary belongs to inner, so it never inflates outer.
    let units = i.index.units();
    assert_eq!(decisions(&units[0]), 0);
    assert_eq!(decisions(&units[1]), 1);
}

#[test]
fn own_nodes_skip_nested_callables_and_keep_the_unit_root() {
    let src = "function outer(x)\n    inner(y) = y\n    z = 1\n    return inner(x)\nend\n";
    let i = julia(src);
    let v = i.view();
    let units = i.index.units();
    let outer: Vec<_> = v.own_nodes(units[0].node()).collect();
    let inner = units[1].node();
    assert_eq!(outer[0], units[0].node());
    assert!(outer.iter().all(|&n| n != inner));
    // Exactly the outer subtree less the inner one: nothing else is dropped.
    let whole = i.flat.descendants(units[0].node()).count();
    let nested = i.flat.descendants(inner).count();
    assert_eq!(outer.len(), whole - nested);
    // The inner unit still reads its own subtree from its own root.
    assert_eq!(v.own_nodes(inner).count(), nested);
}

#[test]
fn a_run_of_several_nodes_is_not_a_callable_unit() {
    let i = julia("x = 1\nfunction f(y)\n    y\nend\nz = x + 1\n");
    // The definition splits the top-level code either side of it into two runs.
    let sizes: Vec<_> = i.index.units().iter().map(|u| u.nodes().len()).collect();
    assert_eq!(sizes, [1, 1, 1]);
    assert_eq!(callable(&i), [false, true, false]);
}

#[test]
fn top_level_code_becomes_a_unit_in_runs_between_definitions() {
    let i = julia("using X\na = 1\nfunction f(y)\n    y\nend\nb = 2\nstruct S end\nc = 3\n");
    assert_eq!(lines(&i), [(1, 2), (3, 5), (6, 6), (8, 8)]);
    assert_eq!(callable(&i), [false, true, false, false]);
    assert_eq!(i.index.units()[0].nodes().len(), 2);
}

#[test]
fn a_language_with_no_toplevel_capture_grows_no_top_level_units() {
    let i = python("import os\nx = 1\ndef f():\n    return x\n");
    assert!(callable(&i).iter().all(|&c| c));
}

#[test]
fn a_function_body_is_never_read_for_a_name() {
    // `f` holds no def_name of its own; its body's identifiers are uses, not its name.
    let i = python("def f():\n    return x\n");
    assert_eq!(i.names(), ["f"]);
    let v = i.view();
    let body = v.function_body(i.index.units()[0].node()).unwrap();
    assert_eq!(i.flat.text(body, &i.source), "return x");
}
