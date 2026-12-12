//! The inward layout question. `:misplaced`, `:scattered` and `:incoherent_package` ask
//! whether code belongs somewhere else; a directory whose contents all belong where they are
//! can still hold several independent groups that never became subdirectories.
//!
//! The substrate is the file graph induced on one directory's direct children: a child file
//! is one node, a child directory one node with everything under it contracted in, so one
//! rule covers a directory of files dividing into folders and a directory of subdirectories
//! grouping under new parents. Groups are extracted, not partitioned: what no folder claims
//! stays at the top level. A finding proposes one level and stops. The directory comes from
//! the path, never a declared module, and a group is who references whom by name.

use std::collections::{BTreeMap, BTreeSet};

use crate::community::communities;
use crate::corpus_cx::{CorpusCx, CorpusPass};
use crate::corpus_graph::Adjacency;
use crate::digest::FileDigest;
use crate::file_graph::FileGraph;
use crate::linkage::posix_dirname;
use crate::placement::{Reading, file_paths};
use crate::report::{Finding, Location};
use crate::rules::relational;
use crate::scoring::{Ranked, directives_by_path, directory_findings, hundredths};

/// How many children a group needs before it reads as a folder rather than a family.
pub const MIN_DIVISIBLE_GROUP: usize = 5;

/// A directory small enough to read at a glance does not want subdirectories whatever its
/// shape, so the question does not apply below this many children.
pub const MIN_DIVISIBLE_NODES: usize = 12;

/// The share of children that must carry a resolved reference before the directory is
/// scored. A child with no edges is either independent or a reference the resolver missed,
/// and nothing syntactic tells the two apart, so the rule declines.
pub const MIN_DIVISIBLE_LINKED: f64 = 0.75;

/// The share of the directory a proposal has to place: extracting five children from fifty
/// helps nobody, and any small disconnected clique reaches a perfect ratio.
pub const MIN_DIVISIBLE_PLACED: f64 = 0.25;

/// A lone proposed folder may not cover more than this much of the directory: one group
/// holding everything is a rename, not a split.
pub const MAX_SOLE_FOLDER: f64 = 0.7;

/// The share of its siblings a child may be reached by before it is dropped from the
/// reading, the per-directory analog of the corpus ubiquity cut. Settled on constructed
/// directories whose factoring is known, since any corpus statistic a cut improves is
/// circular.
pub const DIRECTORY_UBIQUITY: f64 = 0.8;

/// The corpus needs this many scored directories before the percentile means anything;
/// under it only the absolute band fires.
pub const MIN_DIVISIBLE_DIRS: usize = 5;

/// Files naming the directory they sit in: moving one into a subdirectory renames the
/// module, so they are never offered as folder members.
pub const MODULE_ROOT_FILES: [&str; 6] = [
    "lib.rs",
    "mod.rs",
    "__init__.py",
    "index.ts",
    "index.js",
    "package-info.java",
];

/// One group of a directory's children cohesive enough to be a candidate subdirectory.
/// `members` holds the child indices, sorted; `ratio` is the share of the reference weight
/// its members carry inside the directory that stays inside the group.
#[derive(Clone, Debug, PartialEq)]
pub struct FolderCandidate {
    pub members: Vec<usize>,
    pub ratio: f64,
}

/// One directory's direct children as graph nodes. `names` holds the child paths, sorted;
/// `files` the file-graph nodes each child contracts, in path order; `adj` the undirected
/// weight between children, summing every file edge whose ends land in two different
/// children.
#[derive(Clone, Debug, PartialEq)]
pub struct ChildGraph {
    pub names: Vec<String>,
    pub files: Vec<Vec<usize>>,
    pub adj: Adjacency,
}

/// A directory the question applies to: its children and the candidate folders, best ratio
/// first.
#[derive(Clone, Debug, PartialEq)]
pub struct DirectoryReading {
    pub graph: ChildGraph,
    pub candidates: Vec<FolderCandidate>,
}

impl DirectoryReading {
    /// The locations of `dir`'s finding: the directory, then each candidate folder whose ratio
    /// reaches `warn`, each site the earliest file by path its children contract.
    fn locations(&self, dir: &str, paths: &[String], fg: &FileGraph, warn: usize) -> Vec<Location> {
        let cg = &self.graph;
        let site = |children: &[usize], label: String| {
            let node = children
                .iter()
                .map(|&c| cg.files[c][0])
                .min_by(|&a, &b| paths[a].cmp(&paths[b]))
                .unwrap_or(0);
            Location {
                label,
                ..Location::new(paths[node].as_str(), fg.first_line[node], "")
            }
        };
        let folders: Vec<&FolderCandidate> = self
            .candidates
            .iter()
            .filter(|c| hundredths(c.ratio) >= warn)
            .collect();
        let placed: usize = folders.iter().map(|c| c.members.len()).sum();
        let all: Vec<usize> = (0..cg.names.len()).collect();
        let mut locations = vec![site(
            &all,
            format!("{dir}, {placed} of {} children placed", cg.names.len()),
        )];
        for folder in folders {
            locations.push(site(
                &folder.members,
                format!(
                    "{} children, {}% internal",
                    folder.members.len(),
                    hundredths(folder.ratio)
                ),
            ));
        }
        locations
    }
}

/// The `:divisible_package` pass, off by default.
pub struct DivisiblePackage;

impl CorpusPass for DivisiblePackage {
    // deadhead-ignore: duplicate -- CorpusPass wiring for the opt-in passes, each with its own band and graph
    fn run(&self, cx: &CorpusCx<'_>) -> Vec<Finding> {
        if !cx.config.rule_enabled(relational::DIVISIBLE_PACKAGE, false) {
            return Vec::new();
        }
        let reading = cx.reading(cx.config.relational().divisible_package, MIN_DIVISIBLE_DIRS);
        cx.keep_withheld(cluster_divisible_packages(
            cx.files,
            cx.file_graph(),
            &reading,
        ))
    }
}

/// The child of `dir` holding `file`: the file itself when it sits directly in `dir`, else
/// the ancestor directory that does. `None` outside `dir`.
fn child_of<'p>(file: &'p str, dir: &str) -> Option<&'p str> {
    let mut parent = posix_dirname(file);
    if parent == dir {
        return Some(file);
    }
    while !parent.is_empty() && parent != posix_dirname(parent) {
        let up = posix_dirname(parent);
        if up == dir {
            return Some(parent);
        }
        parent = up;
    }
    None
}

/// The file graph induced on `dir`'s direct children, `paths` naming each node of `fg`. A
/// child directory is one node holding every file beneath it, and the two directions of a
/// pair sum into one weight. An edge inside one child is a question asked one level down.
pub fn child_graph(paths: &[String], fg: &FileGraph, dir: &str) -> ChildGraph {
    let owner: Vec<Option<&str>> = paths.iter().map(|p| child_of(p, dir)).collect();
    let names: Vec<String> = owner
        .iter()
        .flatten()
        .copied()
        .collect::<BTreeSet<&str>>()
        .into_iter()
        .map(str::to_owned)
        .collect();
    let index = |child: &str| names.binary_search_by(|n| n.as_str().cmp(child)).ok();
    let slot: Vec<Option<usize>> = owner.iter().map(|c| c.and_then(index)).collect();
    let mut files = vec![Vec::new(); names.len()];
    for (node, &child) in slot.iter().enumerate() {
        if let Some(i) = child {
            files[i].push(node);
        }
    }
    for nodes in &mut files {
        nodes.sort_by(|&a, &b| paths[a].cmp(&paths[b]));
    }
    let mut adj: Adjacency = vec![BTreeMap::new(); names.len()];
    for (&(src, dst), edge) in &fg.edges {
        let (Some(a), Some(b)) = (slot[src], slot[dst]) else {
            continue;
        };
        if a == b {
            continue;
        }
        #[allow(
            clippy::cast_precision_loss,
            reason = "a reference count is far below 2^52"
        )]
        let w = edge.weight as f64;
        *adj[a].entry(b).or_insert(0.0) += w;
        *adj[b].entry(a).or_insert(0.0) += w;
    }
    ChildGraph { names, files, adj }
}

/// The children a proposal can move and the subgraph on them: every child but those most of
/// the directory reaches for and those naming the directory itself. The kept children come
/// back in their original numbering beside the renumbered adjacency. Fewer than two movable
/// children leave nothing to divide, and come back empty.
pub fn movable_children(cg: &ChildGraph) -> (Vec<usize>, Adjacency) {
    let limit = 3.max(floor_share(
        DIRECTORY_UBIQUITY,
        cg.names.len().saturating_sub(1),
    ));
    let keep: Vec<usize> = (0..cg.names.len())
        .filter(|&i| {
            let base = cg.names[i].rsplit('/').next().unwrap_or("");
            cg.adj[i].len() <= limit && !MODULE_ROOT_FILES.contains(&base)
        })
        .collect();
    if keep.len() < 2 {
        return (Vec::new(), Vec::new());
    }
    let position: BTreeMap<usize, usize> = keep.iter().enumerate().map(|(i, &c)| (c, i)).collect();
    let sub = keep
        .iter()
        .map(|&child| {
            cg.adj[child]
                .iter()
                .filter_map(|(n, &w)| position.get(n).map(|&p| (p, w)))
                .collect()
        })
        .collect();
    (keep, sub)
}

/// The candidate folders of one partition, best ratio first. A group below the size floor
/// is not a folder, and one whose members carry no reference has no ratio to report.
fn folder_candidates(adj: &Adjacency, labels: &[usize], keep: &[usize]) -> Vec<FolderCandidate> {
    let mut members: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for (i, &label) in labels.iter().enumerate() {
        members.entry(label).or_default().push(i);
    }
    let mut out = Vec::new();
    for group in members.values() {
        if group.len() < MIN_DIVISIBLE_GROUP {
            continue;
        }
        let Some(ratio) = internal_ratio(adj, group) else {
            continue;
        };
        let mut members: Vec<usize> = group.iter().map(|&i| keep[i]).collect();
        members.sort_unstable();
        out.push(FolderCandidate { members, ratio });
    }
    out.sort_by(|a, b| {
        b.ratio
            .total_cmp(&a.ratio)
            .then_with(|| a.members.cmp(&b.members))
    });
    out
}

/// The share of `group`'s reference weight over `adj` that stays inside it, or `None` when
/// its members carry no reference.
fn internal_ratio(adj: &Adjacency, group: &[usize]) -> Option<f64> {
    let set: BTreeSet<usize> = group.iter().copied().collect();
    let (mut inside, mut crossing) = (0.0, 0.0);
    for &i in group {
        for (j, &w) in &adj[i] {
            if set.contains(j) {
                inside += w / 2.0;
            } else {
                crossing += w;
            }
        }
    }
    let total = inside + crossing;
    (total > 0.0).then(|| inside / total)
}

/// One directory's reading, or `None` when the question does not apply to it: below
/// [`MIN_DIVISIBLE_NODES`] children, under [`MIN_DIVISIBLE_LINKED`] of them carrying a
/// reference, candidates placing under [`MIN_DIVISIBLE_PLACED`] of it, or a single
/// candidate covering more than [`MAX_SOLE_FOLDER`].
pub fn read_divisible(paths: &[String], fg: &FileGraph, dir: &str) -> Option<DirectoryReading> {
    let cg = child_graph(paths, fg, dir);
    let n = cg.names.len();
    if n < MIN_DIVISIBLE_NODES {
        return None;
    }
    // Coverage is read before any child is dropped: a ubiquitous child is linked by
    // definition, and counting it unlinked would make a coupled directory abstain.
    let linked = cg.adj.iter().filter(|a| !a.is_empty()).count();
    if !at_least(linked, MIN_DIVISIBLE_LINKED, n) {
        return None;
    }
    let (keep, sub) = movable_children(&cg);
    if keep.is_empty() {
        return None;
    }
    let candidates = folder_candidates(&sub, &communities(&sub), &keep);
    let placed: usize = candidates.iter().map(|c| c.members.len()).sum();
    if candidates.is_empty() || !at_least(placed, MIN_DIVISIBLE_PLACED, n) {
        return None;
    }
    if candidates.len() == 1 && exceeds(candidates[0].members.len(), MAX_SOLE_FOLDER, n) {
        return None;
    }
    Some(DirectoryReading {
        graph: cg,
        candidates,
    })
}

/// Whether `count >= share * whole`.
#[allow(
    clippy::cast_precision_loss,
    reason = "child counts are far below 2^52"
)]
fn at_least(count: usize, share: f64, whole: usize) -> bool {
    count as f64 >= share * whole as f64
}

/// Whether `count > share * whole`.
#[allow(
    clippy::cast_precision_loss,
    reason = "child counts are far below 2^52"
)]
fn exceeds(count: usize, share: f64, whole: usize) -> bool {
    count as f64 > share * whole as f64
}

/// `floor(share * whole)`.
#[allow(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "child counts are far below 2^52 and the share is positive"
)]
fn floor_share(share: f64, whole: usize) -> usize {
    (share * whole as f64).floor() as usize
}

/// Every directory the corpus declares, each file's own directory and its ancestors, sorted.
/// An ancestor holding only subdirectories is the sibling-grouping case, reachable only from
/// above.
fn corpus_directories(paths: &[String]) -> BTreeSet<&str> {
    let mut dirs = BTreeSet::new();
    for path in paths {
        let mut d = posix_dirname(path);
        while !d.is_empty() && d != "/" && d != "." && dirs.insert(d) {
            d = posix_dirname(d);
        }
    }
    dirs
}

/// Directories holding groups of children that could become subdirectories, reported as
/// `:divisible_package`. The score is the best candidate folder's internal ratio as a
/// percent, against `reading.band` and the percentile over the directories the question
/// applies to, read once `reading.min_files` are scored.
///
/// The first location stands for the directory, labelled with how many of its children the
/// proposal places; one location per proposed folder follows, best ratio first, each the
/// earliest file the folder holds, labelled with its size and ratio. A folder is proposed
/// when its ratio reaches the band's warn edge, so a directory firing on the percentile
/// alone carries the directory and no proposal. Each site is a file at its first unit,
/// carrying no unit name.
pub fn cluster_divisible_packages(
    files: &[FileDigest],
    fg: &FileGraph,
    reading: &Reading,
) -> Ranked {
    let paths = file_paths(files);
    let mut scored = Vec::new();
    for dir in corpus_directories(&paths) {
        let Some(read) = read_divisible(&paths, fg, dir) else {
            continue;
        };
        let locations = read.locations(dir, &paths, fg, reading.band.0);
        scored.push((hundredths(read.candidates[0].ratio), locations));
    }
    directory_findings(
        relational::DIVISIBLE_PACKAGE,
        scored,
        &directives_by_path(files, &paths),
        reading.band,
        reading.cut,
        reading.min_files,
    )
}
