//! Where a clone cluster's copies sit relative to each other, read off the file graph's
//! directory contraction and its communities, and the ranking of clone findings by it.

use std::collections::HashMap;

use crate::digest::FileDigest;
use crate::file_graph::FileGraph;
use crate::report::Finding;

/// Where each corpus file sits in the module graph: its directory node in the file graph's
/// contraction, and the community each directory falls in. Everything [`clone_distance`]
/// reads, resolved once so every clone pass over a corpus shares one community
/// optimisation. Read off the same contraction `:back_edge` reads the grain between, so a
/// clone's distance and a back edge's grain are measured over the same groups.
#[derive(Clone, Debug)]
pub struct ModulePlacement {
    module_of: HashMap<String, usize>,
    community: Vec<usize>,
}

impl ModulePlacement {
    pub fn new(files: &[FileDigest], fg: &FileGraph) -> Self {
        let module_of = fg
            .modules
            .members
            .iter()
            .enumerate()
            .flat_map(|(g, members)| {
                members
                    .iter()
                    .map(move |&i| (files[i].path().to_string_lossy().into_owned(), g))
            })
            .collect();
        Self {
            module_of,
            community: fg.modules.communities(),
        }
    }
}

/// How far apart a clone cluster's members sit: `0` within one file, `1` within one
/// directory, `2` within one community of directories, `3` across communities.
///
/// Two copies inside one file are an edit one reader makes in one sitting. Two copies
/// either side of a community boundary are a missing abstraction: parts of the system that
/// do not otherwise couple each built the same thing. The levels nest, so the widest gap
/// between any two members is the level the cluster reads at.
pub fn clone_distance(f: &Finding, placement: &ModulePlacement) -> u8 {
    let file = &f.locations[0].file;
    if f.locations.iter().all(|l| l.file == *file) {
        return 0;
    }
    let module = |file: &str| placement.module_of[file];
    let first = module(file);
    if f.locations.iter().all(|l| module(&l.file) == first) {
        return 1;
    }
    let community = placement.community[first];
    if f.locations
        .iter()
        .all(|l| placement.community[module(&l.file)] == community)
    {
        2
    } else {
        3
    }
}

/// Records each clone finding's [`clone_distance`] in its `distance` and re-ranks the
/// findings widest spread first, stably, so a pass's own order still decides ties inside
/// one distance. The report orders clone clusters by that distance too.
///
/// Ranking only: every finding's value, band and locations come through untouched, so the
/// result is a permutation. The gate depends on that, since `:duplicate` sits at the `High`
/// band inside the floor [`errors`](crate::errors) returns and the ratchet keys a finding by
/// its metric and sites, never its distance.
pub fn rank_clones(findings: &mut [Finding], placement: &ModulePlacement) {
    for f in findings.iter_mut() {
        f.distance = Some(clone_distance(f, placement));
    }
    findings.sort_by_key(|f| std::cmp::Reverse(f.distance));
}
