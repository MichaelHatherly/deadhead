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
use crate::linkage::posix_dirname;
use crate::placement::{Partition, Reading, community_plurality, file_paths};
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
        let part = Partition {
            files: cx.files,
            tests: cx.test_files(),
            graph: cx.unit_graph(),
            comm: cx.communities(),
        };
        cx.keep_withheld(cluster_incoherent_packages(&part, &reading))
    }
}

/// Directories whose units mostly belong to communities anchored in other directories,
/// reported as `:incoherent_package`. `part.comm` is the community of each node over its
/// cross-file reading; each community is anchored in the directory holding most of its
/// units. The score is the percentage of a directory's units whose community is anchored
/// elsewhere, against `reading.band` and the percentile over the directories scoring above
/// zero, read once `reading.min_files` directories are scored.
///
/// The locations pair, per elsewhere-anchored community, the directory's earliest unit in
/// it with the unit anchoring that community, the pairs in path then line order of their
/// source units. A directory below [`MIN_INCOHERENT_UNITS`] units is not scored, and one
/// whose units all stay home stays out of the percentile population. A unit in a file
/// `part.tests` marks still anchors a community but counts toward no directory's score.
pub fn cluster_incoherent_packages(part: &Partition<'_>, reading: &Reading) -> Ranked {
    let paths = file_paths(part.files);
    let layout = Layout {
        part: *part,
        paths: &paths,
        plurality: community_plurality(part.graph, part.comm, |u| {
            posix_dirname(paths[u.file].as_str())
        }),
    };
    let anchors = layout.anchors();
    let scored = layout
        .members()
        .iter()
        .filter_map(|(dir, nodes)| layout.score(dir, nodes, &anchors))
        .collect();
    directory_findings(
        relational::INCOHERENT_PACKAGE,
        scored,
        &directives_by_path(part.files, &paths),
        reading.band,
        reading.cut,
        reading.min_files,
    )
}

/// The partitioned units read by directory, each community anchored in the directory
/// holding most of its units.
struct Layout<'a> {
    part: Partition<'a>,
    paths: &'a [String],
    plurality: Vec<&'a str>,
}

impl<'a> Layout<'a> {
    fn dir(&self, node: usize) -> &'a str {
        posix_dirname(self.paths[self.part.graph.units[node].file].as_str())
    }

    fn order(&self, node: usize) -> (&'a str, usize, usize) {
        let u = &self.part.graph.units[node];
        (self.paths[u.file].as_str(), u.line, node)
    }

    fn home(&self, node: usize) -> &'a str {
        self.plurality[self.part.comm[node]]
    }

    /// Per community, its earliest unit inside the directory it is anchored in. Every
    /// community has one: its plurality directory holds at least one of its units.
    fn anchors(&self) -> BTreeMap<usize, usize> {
        let mut anchors = BTreeMap::new();
        for node in 0..self.part.graph.units.len() {
            if self.home(node) == self.dir(node) {
                keep_earliest(&mut anchors, self.part.comm[node], node, |n| self.order(n));
            }
        }
        anchors
    }

    /// Each directory's nodes outside the test files, in node order.
    fn members(&self) -> BTreeMap<&'a str, Vec<usize>> {
        let mut members: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
        for (node, u) in self.part.graph.units.iter().enumerate() {
            let entry = members.entry(self.dir(node)).or_default();
            if !self.part.tests[u.file] {
                entry.push(node);
            }
        }
        members
    }

    /// The score and locations of directory `dir` holding `nodes`, unless it holds too few
    /// units or none of them is anchored elsewhere.
    fn score(
        &self,
        dir: &str,
        nodes: &[usize],
        anchors: &BTreeMap<usize, usize>,
    ) -> Option<(usize, Vec<Location>)> {
        if nodes.len() < MIN_INCOHERENT_UNITS {
            return None;
        }
        let mut reps: BTreeMap<usize, usize> = BTreeMap::new();
        let mut away = 0;
        for &node in nodes.iter().filter(|&&n| self.home(n) != dir) {
            away += 1;
            keep_earliest(&mut reps, self.part.comm[node], node, |n| self.order(n));
        }
        if away == 0 {
            return None;
        }
        let mut sources: Vec<usize> = reps.into_values().collect();
        sources.sort_by_key(|&n| self.order(n));
        let site = |n: usize| {
            let u = &self.part.graph.units[n];
            Location::new(self.paths[u.file].as_str(), u.line, u.name.as_str())
        };
        let locations = sources
            .iter()
            .flat_map(|&n| [site(n), site(anchors[&self.part.comm[n]])])
            .collect();
        Some((percent_of(away, nodes.len()), locations))
    }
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
