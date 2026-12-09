//! The find half of a union-find over `0..n`, where `parent[i] == i` marks a root. Callers
//! do their own union, since which root survives a join is theirs to choose.

/// The root of `i`'s set, halving the path on the way up.
pub(crate) fn find(parent: &mut [usize], mut i: usize) -> usize {
    while parent[i] != i {
        parent[i] = parent[parent[i]];
        i = parent[i];
    }
    i
}
