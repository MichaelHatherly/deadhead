//! Readings of a flat tree and its index that tests compare against expected values.

use std::collections::BTreeMap;

use deadhead_core::{FileView, FlatTree, NodeId, binding_groups};

/// A node as its trimmed text and 1-based start line.
pub type Site = (String, usize);

/// `n` as a [`Site`].
pub fn site(flat: &FlatTree, n: NodeId, source: &str) -> Site {
    (
        flat.text(n, source).trim().to_owned(),
        flat.start_point(n).row + 1,
    )
}

/// The callables `binding_groups` joins into components, as unit indices: each component
/// ascending, the components ordered by their first member.
pub fn callable_components(view: &FileView<'_>, ubiquity: f64) -> Vec<Vec<usize>> {
    let units = view.units();
    let mut root: Vec<usize> = (0..units.len()).collect();
    for group in binding_groups(view, ubiquity) {
        let members: Vec<_> = group
            .into_iter()
            .filter(|&u| view.is_callable(&units[u]))
            .collect();
        for w in members.windows(2) {
            let (a, b) = (find(&root, w[0]), find(&root, w[1]));
            root[a.max(b)] = a.min(b);
        }
    }
    let mut out: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for (u, unit) in units.iter().enumerate() {
        if view.is_callable(unit) {
            out.entry(find(&root, u)).or_default().push(u);
        }
    }
    out.into_values().collect()
}

/// The union-find root of `x`.
fn find(root: &[usize], mut x: usize) -> usize {
    while root[x] != x {
        x = root[x];
    }
    x
}

/// The per-node reads a metric makes, summed: kind, named flag and byte span.
pub fn node_reads(flat: &FlatTree, n: NodeId) -> usize {
    let bytes = flat.byte_range(n);
    usize::from(flat.kind(n)) + usize::from(flat.is_named(n)) + bytes.end - bytes.start
}

/// [`node_reads`] summed over every node of `flat` in id order, the walk the benches time.
pub fn flat_walk(flat: &FlatTree) -> usize {
    flat.descendants(flat.root())
        .map(|n| node_reads(flat, n))
        .sum()
}
