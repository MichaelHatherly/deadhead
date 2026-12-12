//! Dense ids handed out in the order keys are first seen.

use std::collections::HashMap;
use std::hash::{BuildHasher, Hash};

/// `key`'s id in `ids`, numbering keys from 0 in the order they are first seen.
pub fn first_seen_id<K: Eq + Hash, S: BuildHasher>(
    ids: &mut HashMap<K, usize, S>,
    key: K,
) -> usize {
    let next = ids.len();
    *ids.entry(key).or_insert(next)
}
