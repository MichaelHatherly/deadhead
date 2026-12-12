use crate::support;

use deadhead_core::{FlatTree, NodeId};
use support::agreement::assert_agrees;

fn parse(language: &tree_sitter::Language, source: &str) -> tree_sitter::Tree {
    let mut parser = tree_sitter::Parser::new();
    parser.set_language(language).unwrap();
    parser.parse(source, None).unwrap()
}

fn julia() -> tree_sitter::Language {
    tree_sitter_julia::LANGUAGE.into()
}

fn python() -> tree_sitter::Language {
    tree_sitter_python::LANGUAGE.into()
}

const JULIA: &str = r#"
module M
"Docs."
function f(x::Int, y=2; z)
    if x > 0 && y < 3
        for i in 1:x
            try
                g(i)
            catch e
            end
        end
    elseif x == 0
        return [i^2 for i in 1:3]
    end
    s = "a $(x) b"
end
end
"#;

const PYTHON: &str = r#"
class A(B):
    """Doc."""
    def f(self, x, *args, **kw):
        if x and not args:
            return [y for y in kw if y]
        try:
            pass
        except Exception as e:
            raise
        lambda q: q + 1
"#;

/// Asserts the flat tree of `source` agrees with its native tree.
fn assert_flattens(language: &tree_sitter::Language, source: &str, label: &str) {
    let tree = parse(language, source);
    assert_agrees(&FlatTree::from_tree(&tree), &tree, label);
}

#[test]
fn flat_tree_agrees_with_the_native_julia_tree() {
    assert_flattens(&julia(), JULIA, "julia");
}

#[test]
fn flat_tree_agrees_with_the_native_python_tree() {
    assert_flattens(&python(), PYTHON, "python");
}

#[test]
fn flat_tree_keeps_error_and_missing_nodes() {
    let source = "def f(:\n    return (1 +\n";
    let tree = parse(&python(), source);
    assert!(tree.root_node().has_error());
    assert_agrees(&FlatTree::from_tree(&tree), &tree, "python with errors");
}

#[test]
fn deep_nesting_does_not_overflow() {
    let depth = 5000;
    let source = format!("x = {}1{}\n", "(".repeat(depth), ")".repeat(depth));
    let tree = parse(&python(), &source);
    let flat = std::thread::Builder::new()
        .stack_size(256 * 1024)
        .spawn(move || FlatTree::from_tree(&tree))
        .unwrap()
        .join()
        .unwrap();
    let tree = parse(&python(), &source);
    assert_agrees(&flat, &tree, "deep python");
    let one = flat
        .descendants(flat.root())
        .find(|&n| flat.kind_name(n) == "integer")
        .unwrap();
    let levels = std::iter::successors(Some(one), |&n| flat.parent(n)).count();
    assert!(levels > depth, "nesting depth {levels}");
}

#[test]
fn text_and_points_read_the_source() {
    let source = "x = 1\nfoo(bar)\n";
    let tree = parse(&python(), source);
    let flat = FlatTree::from_tree(&tree);
    let call = flat
        .descendants(flat.root())
        .find(|&n| flat.kind_name(n) == "call")
        .unwrap();
    assert_eq!(flat.text(call, source), "foo(bar)");
    assert_eq!(flat.start_point(call), tree_sitter::Point::new(1, 0));
    assert_eq!(flat.end_point(call), tree_sitter::Point::new(1, 8));
    assert_eq!(flat.text(flat.root(), source), source);
}

#[test]
fn descendants_cover_a_subtree_only() {
    let source = "def f():\n    a = 1\nb = 2\n";
    let tree = parse(&python(), source);
    let flat = FlatTree::from_tree(&tree);
    let def = flat.first_child(flat.root()).unwrap();
    assert_eq!(flat.kind_name(def), "function_definition");
    let inside: Vec<_> = flat.descendants(def).collect();
    assert_eq!(inside.first(), Some(&def));
    let def_range = flat.byte_range(def);
    for &n in &inside {
        let r = flat.byte_range(n);
        assert!(def_range.start <= r.start && r.end <= def_range.end);
    }
    assert!(inside.iter().all(|&n| flat.text(n, source) != "b = 2"));
    let leaf = *inside.last().unwrap();
    assert_eq!(flat.descendants(leaf).collect::<Vec<_>>(), vec![leaf]);
}

#[test]
fn node_ids_are_preorder_indices() {
    let tree = parse(&python(), "a = 1\n");
    let flat = FlatTree::from_tree(&tree);
    let ids: Vec<_> = flat.descendants(flat.root()).map(NodeId::index).collect();
    assert_eq!(ids, (0..flat.node_count()).collect::<Vec<_>>());
}

#[test]
fn memory_grows_with_the_tree() {
    let small = FlatTree::from_tree(&parse(&python(), "a = 1\n"));
    let big = FlatTree::from_tree(&parse(&python(), &"a = 1\n".repeat(100)));
    assert!(small.memory_bytes() > 0);
    assert!(big.memory_bytes() > small.memory_bytes());
}

#[test]
fn flat_tree_is_send_and_sync() {
    fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<FlatTree>();
    assert_send_sync::<NodeId>();
}
