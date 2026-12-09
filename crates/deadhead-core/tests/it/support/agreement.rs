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

/// Panics naming the first node where `flat` and `tree` disagree.
pub fn assert_agrees(flat: &FlatTree, tree: &tree_sitter::Tree, label: &str) {
    let native = native_preorder(tree);
    assert_eq!(flat.node_count(), native.len(), "{label}: node count");
    let index: HashMap<usize, NodeId> = native
        .iter()
        .enumerate()
        .map(|(i, n)| (n.id(), NodeId::new(u32::try_from(i).unwrap())))
        .collect();
    let id_of = |n: Option<tree_sitter::Node<'_>>| n.map(|n| index[&n.id()]);
    assert_eq!(flat.root(), NodeId::new(0), "{label}: root");
    assert_eq!(flat.parent(flat.root()), None, "{label}: root parent");
    let mut walked = Vec::new();
    for (i, node) in native.iter().enumerate() {
        let id = NodeId::new(u32::try_from(i).unwrap());
        walked.push(id);
        let at = format!("{label}: node {i} ({})", node.kind());
        assert_eq!(flat.id_of(*node), id, "{at} id_of");
        assert_eq!(flat.kind(id), node.kind_id(), "{at} kind id");
        assert_eq!(flat.kind_name(id), node.kind(), "{at} kind name");
        assert_eq!(flat.is_named(id), node.is_named(), "{at} named");
        assert_eq!(flat.byte_range(id), node.byte_range(), "{at} bytes");
        assert_eq!(flat.start_point(id), node.start_position(), "{at} start");
        assert_eq!(flat.end_point(id), node.end_position(), "{at} end");
        assert_eq!(
            flat.first_child(id),
            id_of(node.child(0)),
            "{at} first child"
        );
        // Native `next_sibling` skips a zero-width sibling (a MISSING node, an empty block)
        // that ends where the node does; the flat tree follows the child list instead. Parents
        // are checked from the child list too, since native `parent` is linear in depth.
        let native_children: Vec<_> = (0..node.child_count())
            .map(|c| index[&node.child(c).unwrap().id()])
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
            .map(|c| index[&node.named_child(u32::try_from(c).unwrap()).unwrap().id()])
            .collect();
        assert_eq!(named, native_named, "{at} named children");
    }
    let descendants: Vec<_> = flat.descendants(flat.root()).collect();
    assert_eq!(descendants, walked, "{label}: pre-order");
}
