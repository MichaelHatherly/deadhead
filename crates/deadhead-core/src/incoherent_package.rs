//! A directory whose contents belong somewhere else. Placement reads the corpus graph's
//! communities per unit and `:scattered` per file; this reads them per directory, the level a
//! repo declares its layout at. When most of a directory's units sit in communities anchored
//! in other directories, the declared structure and the coupling disagree.
//!
//! It reads the filtered unit graph's communities, the ones `:misplaced` reads: community
//! detection needs the cross-cutting cut, or a shared helper collapses the corpus into one
//! community and no directory is anchored anywhere. The finding proposes a rearrangement
//! rather than a bounded edit and overlaps `:scattered`, so it ships off by default and never
//! reaches the gate floor. The directory is read from the path, never a declared module.

use std::collections::BTreeMap;

use crate::corpus_cx::{CorpusCx, CorpusPass};
use crate::corpus_graph::{CorpusGraph, CorpusUnit};
use crate::digest::FileDigest;
use crate::linkage::posix_dirname;
use crate::placement::{Reading, community_plurality, file_paths};
use crate::report::{Finding, Location};
use crate::rules::relational;
use crate::scoring::{Ranked, directives_by_path, directory_findings, percent_of};

/// A directory holding fewer units than this is not scored: a percentage over one or two
/// units can only read 0, 50 or 100.
pub const MIN_INCOHERENT_UNITS: usize = 3;

/// The corpus needs this many scored directories before the percentile means anything;
/// under it only the absolute band fires.
pub const MIN_INCOHERENT_DIRS: usize = 5;

/// The `:incoherent_package` pass, off by default.
pub struct IncoherentPackage;

impl CorpusPass for IncoherentPackage {
    fn run(&self, cx: &CorpusCx<'_>) -> Vec<Finding> {
        if !cx
            .config
            .rule_enabled(relational::INCOHERENT_PACKAGE, false)
        {
            return Vec::new();
        }
        let reading = cx.reading(
            cx.config.relational().incoherent_package,
            MIN_INCOHERENT_DIRS,
        );
        cx.keep_withheld(cluster_incoherent_packages(
            cx.files,
            cx.test_files(),
            cx.unit_graph(),
            cx.communities(),
            &reading,
        ))
    }
}

/// Directories whose units mostly belong to communities anchored in other directories,
/// reported as `:incoherent_package`. `comm` is the community of each node of `graph` over
/// its cross-file reading; each community is anchored in the directory holding most of its
/// units. The score is the percentage of a directory's units whose community is anchored
/// elsewhere, against `reading.band` and the percentile over the directories scoring above
/// zero, read once `reading.min_files` directories are scored.
///
/// The locations pair, per elsewhere-anchored community, the directory's earliest unit in
/// it with the unit anchoring that community, the pairs in path then line order of their
/// source units. A directory below [`MIN_INCOHERENT_UNITS`] units is not scored, and one
/// whose units all stay home stays out of the percentile population. A unit in a file
/// `tests` marks still anchors a community but counts toward no directory's score.
pub fn cluster_incoherent_packages(
    files: &[FileDigest],
    tests: &[bool],
    graph: &CorpusGraph,
    comm: &[usize],
    reading: &Reading,
) -> Ranked {
    let paths = file_paths(files);
    let dir_of = |u: &CorpusUnit| posix_dirname(paths[u.file].as_str());
    let order = |n: usize| (paths[graph.units[n].file].as_str(), graph.units[n].line, n);
    let plurality = community_plurality(graph, comm, dir_of);
    // Per community, its earliest unit inside the directory it is anchored in. Every
    // community has one: its plurality directory holds at least one of its units.
    let mut anchors: BTreeMap<usize, usize> = BTreeMap::new();
    let mut members: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
    for (node, u) in graph.units.iter().enumerate() {
        members.entry(dir_of(u)).or_default().push(node);
        if plurality[comm[node]] == dir_of(u) {
            keep_earliest(&mut anchors, comm[node], node, order);
        }
    }
    let mut scored = Vec::new();
    for (dir, nodes) in &members {
        let nodes: Vec<usize> = nodes
            .iter()
            .copied()
            .filter(|&n| !tests[graph.units[n].file])
            .collect();
        if nodes.len() < MIN_INCOHERENT_UNITS {
            continue;
        }
        let mut reps: BTreeMap<usize, usize> = BTreeMap::new();
        let mut away = 0;
        for &node in &nodes {
            if plurality[comm[node]] != *dir {
                away += 1;
                keep_earliest(&mut reps, comm[node], node, order);
            }
        }
        if away == 0 {
            continue;
        }
        let mut sources: Vec<usize> = reps.into_values().collect();
        sources.sort_by_key(|&n| order(n));
        let site = |n: usize| {
            let u = &graph.units[n];
            Location::new(paths[u.file].as_str(), u.line, u.name.as_str())
        };
        let locations = sources
            .iter()
            .flat_map(|&n| [site(n), site(anchors[&comm[n]])])
            .collect();
        scored.push((percent_of(away, nodes.len()), locations));
    }
    directory_findings(
        relational::INCOHERENT_PACKAGE,
        scored,
        &directives_by_path(files, &paths),
        reading.band,
        reading.cut,
        reading.min_files,
    )
}

/// Records `node` as the representative of `key` when it precedes the current one by
/// `order`.
fn keep_earliest<O: Ord>(
    reps: &mut BTreeMap<usize, usize>,
    key: usize,
    node: usize,
    order: impl Fn(usize) -> O,
) {
    let rep = reps.entry(key).or_insert(node);
    if order(node) < order(*rep) {
        *rep = node;
    }
}
