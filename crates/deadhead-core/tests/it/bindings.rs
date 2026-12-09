use crate::support::indexed::{Indexed, JULIA_QUERY, julia, python};
use crate::support::queries as Q;
use deadhead_core::{DefKind, Definition, FlatTree, NodeId, QueryIndex};

type Site = (String, usize);

fn site(flat: &FlatTree, n: NodeId, source: &str) -> Site {
    (
        flat.text(n, source).trim().to_owned(),
        flat.start_point(n).row + 1,
    )
}

/// Each binding as `(ref_text, ref_line) => (def_text, def_line)`, sorted.
fn pairs(flat: &FlatTree, pairs: &[(NodeId, NodeId)], source: &str) -> Vec<(Site, Site)> {
    let mut out: Vec<_> = pairs
        .iter()
        .map(|&(r, d)| (site(flat, r, source), site(flat, d, source)))
        .collect();
    out.sort();
    out
}

fn s(text: &str, line: usize) -> Site {
    (text.to_owned(), line)
}

#[test]
fn bindings_link_sibling_functions_through_a_shared_file_local_name() {
    let src = "function helper(x)\n    x + 1\nend\nfunction f(a)\n    helper(a)\nend\nfunction g(b)\n    helper(b)\nend\n";
    let Indexed { flat, index: i, .. } = julia(src);
    // Both calls resolve to the one definition on line 1. Parameters are not captured, and
    // the definition itself is never bound as a reference.
    assert_eq!(
        pairs(&flat, i.bindings(), src),
        [
            (s("helper", 5), s("helper", 1)),
            (s("helper", 8), s("helper", 1))
        ]
    );
}

#[test]
fn bindings_keep_same_named_locals_in_separate_functions_apart() {
    let src = "function a()\n    tmp = 1\n    tmp + 1\nend\nfunction b()\n    tmp = 2\n    tmp + 2\nend\n";
    let Indexed { flat, index: i, .. } = julia(src);
    assert_eq!(
        pairs(&flat, i.bindings(), src),
        [(s("tmp", 3), s("tmp", 2)), (s("tmp", 7), s("tmp", 6))]
    );
}

#[test]
fn bindings_resolve_const_and_type_references_not_free_names() {
    let src = "const FOO = 1\nstruct Box\n    v\nend\nuse(x) = Box(x) + FOO + push!(x, FOO)\n";
    let Indexed { flat, index: i, .. } = julia(src);
    // `push!` is external, so it stays unbound; `FOO` is referenced twice.
    assert_eq!(
        pairs(&flat, i.bindings(), src),
        [
            (s("Box", 5), s("Box", 2)),
            (s("FOO", 5), s("FOO", 1)),
            (s("FOO", 5), s("FOO", 1)),
        ]
    );
}

#[test]
fn bindings_link_a_sibling_call_python() {
    let src = "def helper(x):\n    return x + 1\ndef f(a):\n    return helper(a)\n";
    let Indexed { flat, index: i, .. } = python(src);
    assert!(pairs(&flat, i.bindings(), src).contains(&(s("helper", 4), s("helper", 1))));
}

#[test]
fn bindings_read_a_quoted_annotation_only_under_a_type_python() {
    // `#has-ancestor?` admits the annotation's string and rejects the plain string literal.
    let src = "class Node:\n    pass\ndef f(x: \"Node\"):\n    return \"Node\"\n";
    let Indexed { flat, index: i, .. } = python(src);
    assert_eq!(
        pairs(&flat, i.bindings(), src),
        [(s("Node", 3), s("Node", 1))]
    );
}

#[test]
fn scope_captures_record_definition_kinds_julia() {
    let src = "const K = 1\nfunction f(n)\n    for i in 1:n\n        acc = i\n    end\nend\n";
    let Indexed { flat, index: i, .. } = julia(src);
    let caps = i.scope_captures();
    let mut defs = caps.definitions().to_vec();
    defs.sort_by_key(Definition::node);
    let kinds: Vec<_> = defs
        .iter()
        .map(|d| (flat.text(d.node(), src), d.kind()))
        .collect();
    assert_eq!(
        kinds,
        [
            ("K", DefKind::Const),
            ("f", DefKind::Function),
            ("i", DefKind::Local),
            ("acc", DefKind::Assign),
        ]
    );
    assert!(caps.is_definition(caps.definitions()[0].node()));
    assert!(DefKind::Function.is_hoisted() && !DefKind::Assign.is_hoisted());
    assert!(DefKind::Local.is_local() && DefKind::Assign.is_local());
    assert!(!caps.references().is_empty());
}

#[test]
fn a_file_without_a_scopes_query_binds_nothing() {
    let src = "helper(x) = x\nf(a) = helper(a)\n";
    let language: tree_sitter::Language = tree_sitter_julia::LANGUAGE.into();
    let mut parser = tree_sitter::Parser::new();
    parser.set_language(&language).unwrap();
    let tree = parser.parse(src, None).unwrap();
    let flat = FlatTree::from_tree(&tree);
    let query = Q::concept(&language, JULIA_QUERY);
    let i = QueryIndex::build(&tree, &flat, query, None, src);
    assert!(i.bindings().is_empty());
    assert!(i.scope_captures().references().is_empty());
}
