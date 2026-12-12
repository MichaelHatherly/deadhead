use crate::support::indexed::{Indexed, JULIA_QUERY, julia, python};
use crate::support::queries as Q;
use deadhead_core::{DefKind, Definition, FlatTree, ParsedFile, QueryIndex};
use deadhead_testkit::tree::{Site, site};

/// Each binding of `source`, indexed by `indexed`, as `(ref_text, ref_line) =>
/// (def_text, def_line)`, sorted.
fn bound(indexed: fn(&str) -> Indexed, source: &str) -> Vec<(Site, Site)> {
    let Indexed { flat, index, .. } = indexed(source);
    let mut out: Vec<_> = index
        .bindings()
        .iter()
        .map(|&(r, d)| (site(&flat, r, source), site(&flat, d, source)))
        .collect();
    out.sort();
    out
}

/// A reference to `name` on `ref_line` bound to its definition on `def_line`.
fn binds(name: &str, ref_line: usize, def_line: usize) -> (Site, Site) {
    ((name.to_owned(), ref_line), (name.to_owned(), def_line))
}

/// Asserts the bindings of the Julia `source` are exactly the references to `name`, each
/// `(ref_line, def_line)` of `lines`.
fn assert_julia_binds_only(source: &str, name: &str, lines: &[(usize, usize)]) {
    let expected: Vec<_> = lines.iter().map(|&(r, d)| binds(name, r, d)).collect();
    assert_eq!(bound(julia, source), expected, "{source}");
}

#[test]
fn bindings_link_sibling_functions_through_a_shared_file_local_name() {
    let src = "function helper(x)\n    x + 1\nend\nfunction f(a)\n    helper(a)\nend\nfunction g(b)\n    helper(b)\nend\n";
    // Both calls resolve to the one definition on line 1. Parameters are not captured, and
    // the definition itself is never bound as a reference.
    assert_julia_binds_only(src, "helper", &[(5, 1), (8, 1)]);
}

#[test]
fn bindings_keep_same_named_locals_in_separate_functions_apart() {
    let src = "function a()\n    tmp = 1\n    tmp + 1\nend\nfunction b()\n    tmp = 2\n    tmp + 2\nend\n";
    assert_julia_binds_only(src, "tmp", &[(3, 2), (7, 6)]);
}

#[test]
fn bindings_resolve_const_and_type_references_not_free_names() {
    let src = "const FOO = 1\nstruct Box\n    v\nend\nuse(x) = Box(x) + FOO + push!(x, FOO)\n";
    // `push!` is external, so it stays unbound; `FOO` is referenced twice.
    assert_eq!(
        bound(julia, src),
        [binds("Box", 5, 2), binds("FOO", 5, 1), binds("FOO", 5, 1)]
    );
}

#[test]
fn bindings_link_a_sibling_call_python() {
    let src = "def helper(x):\n    return x + 1\ndef f(a):\n    return helper(a)\n";
    assert!(bound(python, src).contains(&binds("helper", 4, 1)));
}

#[test]
fn bindings_read_a_quoted_annotation_only_under_a_type_python() {
    // `#has-ancestor?` admits the annotation's string and rejects the plain string literal.
    let src = "class Node:\n    pass\ndef f(x: \"Node\"):\n    return \"Node\"\n";
    assert_eq!(bound(python, src), [binds("Node", 3, 1)]);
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
    assert_ne!(caps.references(), []);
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
    let i = QueryIndex::build(
        ParsedFile {
            tree: &tree,
            flat: &flat,
            source: src,
        },
        query,
        None,
    );
    assert_eq!(i.bindings(), []);
    assert_eq!(i.scope_captures().references(), []);
}
