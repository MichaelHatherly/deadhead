//! Checks a `FlatTree` node for node against the native tree it was flattened from. Shared
//! with deadhead-grammars' all-language test through `#[path]`.

use std::collections::HashMap;

use deadhead_core::{FlatTree, NodeId};

/// Native nodes in pre-order, walked with a cursor so a deep tree cannot overflow the stack.
fn native_preorder(tree: &tree_sitter::Tree) -> Vec<tree_sitter::Node<'_>> {
    let mut nodes = Vec::new();
    let mut cursor = tree.walk();
    'walk: loop {
        nodes.push(cursor.node());
        if cursor.goto_first_child() {
            continue;
        }
        while !cursor.goto_next_sibling() {
            if !cursor.goto_parent() {
                break 'walk;
            }
        }
    }
    nodes
}

/// A native tree's nodes in pre-order, and the flat tree id each node maps to.
struct Preorder<'t> {
    nodes: Vec<tree_sitter::Node<'t>>,
    ids: HashMap<usize, NodeId>,
}

impl<'t> Preorder<'t> {
    fn new(tree: &'t tree_sitter::Tree) -> Self {
        let nodes = native_preorder(tree);
        let ids = nodes
            .iter()
            .enumerate()
            .map(|(i, n)| (n.id(), flat_id(i)))
            .collect();
        Self { nodes, ids }
    }

    fn id(&self, node: tree_sitter::Node<'_>) -> NodeId {
        self.ids[&node.id()]
    }
}

/// The flat tree id of the `i`th node in pre-order.
fn flat_id(i: usize) -> NodeId {
    NodeId::new(u32::try_from(i).unwrap())
}

/// Panics naming the first node where `flat` and `tree` disagree.
pub fn assert_agrees(flat: &FlatTree, tree: &tree_sitter::Tree, label: &str) {
    let native = Preorder::new(tree);
    assert_eq!(flat.node_count(), native.nodes.len(), "{label}: node count");
    assert_eq!(flat.root(), NodeId::new(0), "{label}: root");
    assert_eq!(flat.parent(flat.root()), None, "{label}: root parent");
    for (i, &node) in native.nodes.iter().enumerate() {
        let at = format!("{label}: node {i} ({})", node.kind());
        assert_node_agrees(flat, node, flat_id(i), &at);
        assert_links_agree(flat, &native, node, &at);
    }
    let walked: Vec<_> = (0..native.nodes.len()).map(flat_id).collect();
    let descendants: Vec<_> = flat.descendants(flat.root()).collect();
    assert_eq!(descendants, walked, "{label}: pre-order");
}

/// Panics, naming `at`, where flat node `id` and `node` disagree on their own fields.
fn assert_node_agrees(flat: &FlatTree, node: tree_sitter::Node<'_>, id: NodeId, at: &str) {
    assert_eq!(flat.id_of(node), id, "{at} id_of");
    assert_eq!(flat.kind(id), node.kind_id(), "{at} kind id");
    assert_eq!(flat.kind_name(id), node.kind(), "{at} kind name");
    assert_eq!(flat.is_named(id), node.is_named(), "{at} named");
    assert_eq!(flat.byte_range(id), node.byte_range(), "{at} bytes");
    assert_eq!(flat.start_point(id), node.start_position(), "{at} start");
    assert_eq!(flat.end_point(id), node.end_position(), "{at} end");
}

/// Panics, naming `at`, where the flat tree and `node` disagree on its children and their
/// sibling and parent links.
fn assert_links_agree(
    flat: &FlatTree,
    native: &Preorder<'_>,
    node: tree_sitter::Node<'_>,
    at: &str,
) {
    let id = native.id(node);
    assert_eq!(
        flat.first_child(id),
        node.child(0).map(|c| native.id(c)),
        "{at} first child"
    );
    // Native `next_sibling` skips a zero-width sibling (a MISSING node, an empty block)
    // that ends where the node does; the flat tree follows the child list instead. Parents
    // are checked from the child list too, since native `parent` is linear in depth.
    let native_children: Vec<_> = (0..node.child_count())
        .map(|c| native.id(node.child(c).unwrap()))
        .collect();
    for pair in native_children.windows(2) {
        assert_eq!(
            flat.next_sibling(pair[0]),
            Some(pair[1]),
            "{at} sibling link"
        );
    }
    if let Some(&last) = native_children.last() {
        assert_eq!(flat.next_sibling(last), None, "{at} last child");
    }
    for &child in &native_children {
        assert_eq!(flat.parent(child), Some(id), "{at} parent of a child");
    }
    let children: Vec<_> = flat.children(id).collect();
    assert_eq!(children, native_children, "{at} children");
    let named: Vec<_> = flat.named_children(id).collect();
    let native_named: Vec<_> = (0..node.named_child_count())
        .map(|c| native.id(node.named_child(u32::try_from(c).unwrap()).unwrap()))
        .collect();
    assert_eq!(named, native_named, "{at} named children");
}
