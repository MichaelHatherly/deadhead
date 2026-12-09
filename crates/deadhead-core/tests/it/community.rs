//! Community detection: one level of Louvain local moving per connected component. Ports the
//! adjacency-level item of Dendro.jl's `test/corpus_graph.jl` and checks small graphs whose
//! partition is known.

use std::collections::{BTreeMap, BTreeSet};

use deadhead_core::{Adjacency, ModuleGraph, communities};

fn adjacency(n: usize, links: &[(usize, usize, f64)]) -> Adjacency {
    let mut adj = vec![BTreeMap::new(); n];
    for &(a, b, w) in links {
        adj[a].insert(b, w);
        adj[b].insert(a, w);
    }
    adj
}

/// The partition the first `n` nodes fall into, as a set of groups, so it compares across
/// runs that number the communities differently.
fn grouping(comm: &[usize], n: usize) -> BTreeSet<BTreeSet<usize>> {
    (0..n)
        .map(|i| (0..n).filter(|&j| comm[j] == comm[i]).collect())
        .collect()
}

#[test]
fn communities_of_one_component_ignore_the_rest_of_the_graph() {
    // A heavy cluster round node 0, a light one round node 7, and node 9 leaning 3 on the
    // heavy and 2 on the light. Which community node 9 joins turns on the modularity
    // penalty, so a detached part of the graph must not decide it.
    let build = |npad: usize| {
        let mut links: Vec<(usize, usize, f64)> = (1..7).map(|k| (0, k, 4.0)).collect();
        links.extend([(7, 8, 1.0), (9, 0, 3.0), (9, 7, 2.0)]);
        links.extend((0..npad).map(|i| (10 + 2 * i, 11 + 2 * i, 20.0)));
        adjacency(10 + 2 * npad, &links)
    };
    let alone = grouping(&communities(&build(0)), 10);
    let expected: BTreeSet<BTreeSet<usize>> =
        [(0..7).collect(), (7..10).collect()].into_iter().collect();
    assert_eq!(alone, expected);
    for npad in [1, 5, 20] {
        assert_eq!(
            grouping(&communities(&build(npad)), 10),
            alone,
            "npad {npad}"
        );
    }
}

#[test]
fn two_triangles_joined_by_a_bridge_split_at_the_bridge() {
    let adj = adjacency(
        6,
        &[
            (0, 1, 1.0),
            (1, 2, 1.0),
            (0, 2, 1.0),
            (3, 4, 1.0),
            (4, 5, 1.0),
            (3, 5, 1.0),
            (2, 3, 1.0),
        ],
    );
    assert_eq!(communities(&adj), [0, 0, 0, 1, 1, 1]);
}

#[test]
fn an_isolated_node_is_its_own_community() {
    let adj = adjacency(4, &[(1, 3, 1.0)]);
    assert_eq!(communities(&adj), [0, 1, 2, 1]);
}

#[test]
fn labels_are_contiguous_in_first_seen_order() {
    // Node 0 settles into the community labelled by node 2, node 1 stays apart; the labels
    // still read 0, 1, 0 in node order.
    let adj = adjacency(3, &[(0, 2, 1.0)]);
    assert_eq!(communities(&adj), [0, 1, 0]);
    assert_eq!(communities(&Vec::new()), [] as [usize; 0]);
}

#[test]
fn module_communities_group_directories_that_couple() {
    // a and b reference each other heavily, c and d likewise, with one light edge across.
    let mg = ModuleGraph {
        groups: ["a", "b", "c", "d"].map(String::from).to_vec(),
        members: vec![vec![0], vec![1], vec![2], vec![3]],
        edges: [
            ((0, 1), 5),
            ((1, 0), 4),
            ((2, 3), 6),
            ((3, 2), 2),
            ((1, 2), 1),
        ]
        .into_iter()
        .collect(),
    };
    assert_eq!(mg.communities(), [0, 0, 1, 1]);
}
