//! Is a unit in the right file. A function couples to its own file when it references the
//! file's other top-level names, and to another file when its references resolve there
//! through the corpus graph. A unit that couples more to one other file than to its own has
//! feature envy: it belongs in that file. The neighbourhood the graph's communities draw is
//! the deciding gate, the envy ratio the score, read against an absolute band and the corpus
//! percentile, fired when either trips.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Component, Path};

use rayon::prelude::*;

use crate::config::BandPair;
use crate::corpus_cx::{CorpusCx, CorpusPass};
use crate::corpus_graph::CorpusGraph;
use crate::digest::FileDigest;
use crate::flat_tree::NodeId;
use crate::graph_edges::UnitLookup;
use crate::report::{Finding, Location};
use crate::resolution::SymbolTable;
use crate::rules::relational;
use crate::scoring::{Ranked, Scored, hundredths, scored_findings};

/// A unit needs at least this much cross-file reference mass before envy is meaningful: one
/// stray call to another file is not a reason to move.
pub const MIN_MISPLACED_REFS: f64 = 3.0;

/// The scored candidate set needs this many entries before the envy percentile means
/// anything; under it only the absolute band fires.
pub const MIN_MISPLACED_FILES: usize = 5;

/// How a file-level or unit-level corpus reading is scored: the absolute band, the
/// percentile cut, and how many entries must be scored before the percentile counts.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Reading {
    pub band: BandPair,
    pub cut: f64,
    pub min_files: usize,
}

/// The `:misplaced` pass, on by default.
pub struct Misplaced;

impl CorpusPass for Misplaced {
    // deadhead-ignore: near_duplicate -- CorpusPass wiring: each pass reads its own band and graph into its cluster function
    fn run(&self, cx: &CorpusCx<'_>) -> Vec<Finding> {
        let reading = cx.reading(cx.config.relational().misplaced, MIN_MISPLACED_FILES);
        cx.keep_withheld(cluster_misplaced(
            cx.files,
            cx.test_files(),
            cx.unit_graph(),
            cx.symbols(),
            cx.communities(),
            &reading,
            MIN_MISPLACED_REFS,
        ))
    }
}

/// Units that couple more to another file than to their own, reported as `:misplaced`.
/// `comm` is the community of each node of `graph` over its cross-file reading. The score is
/// the envy percent, the share of a unit's coupling landing in the one other file it leans
/// toward most; the finding's first location is the unit, its second the suggested home. A
/// unit is a candidate only when its cross-file mass reaches `min_refs`, its community is
/// anchored in a file other than its own, and the suggested home is no provider: more other
/// files use it than use the unit's own file. A unit in a file `tests` marks is never a
/// candidate: a test couples to the code it exercises, and its test layout places it.
pub fn cluster_misplaced(
    files: &[FileDigest],
    tests: &[bool],
    graph: &CorpusGraph,
    table: &SymbolTable,
    comm: &[usize],
    reading: &Reading,
    min_refs: f64,
) -> Ranked {
    let own = own_affinity(files, graph);
    let paths = file_paths(files);
    let plurality = community_plurality(graph, comm, |u| paths[u.file].as_str());
    let consumers = file_consumers(graph);
    let users = |file: usize, besides: usize| {
        consumers
            .get(&file)
            .map_or(0, |c| c.len() - usize::from(c.contains(&besides)))
    };
    let mut scored = Vec::new();
    for (&src, mass) in &graph.file_mass {
        let total: f64 = mass.values().sum();
        if !reaches(total, min_refs) {
            continue;
        }
        let Some(target) = dominant(mass.iter().map(|(&f, &w)| (paths[f].as_str(), f, w))) else {
            continue;
        };
        let unit = &graph.units[src];
        if tests[unit.file] || plurality[comm[src]] == paths[unit.file] {
            continue;
        }
        if users(target, unit.file) > users(unit.file, target) {
            continue;
        }
        let envy = mass[&target] / (own[src] + total);
        let home = Location::new(paths[unit.file].as_str(), unit.line, unit.name.as_str());
        scored.push(Scored {
            directives: &files[unit.file].suppressions().directives,
            value: hundredths(envy),
            locations: vec![home, target_location(graph, table, &paths, src, target)],
        });
    }
    scored_findings(
        relational::MISPLACED,
        scored,
        reading.band,
        reading.cut,
        reading.min_files,
        0,
    )
}

/// The other files whose units reference each file's definitions, keyed by file.
fn file_consumers(graph: &CorpusGraph) -> BTreeMap<usize, BTreeSet<usize>> {
    let mut consumers: BTreeMap<usize, BTreeSet<usize>> = BTreeMap::new();
    for (&src, mass) in &graph.file_mass {
        let from = graph.units[src].file;
        for &file in mass.keys().filter(|&&f| f != from) {
            consumers.entry(file).or_default().insert(from);
        }
    }
    consumers
}

/// A reference mass split into fractions sums with a rounding error that depends on the
/// order of the terms, so three references split three ways can sum to just under 3.
const MASS_TOLERANCE: f64 = 1e-9;

/// Whether a summed reference `mass` reaches `floor`, read to within the rounding error.
fn reaches(mass: f64, floor: f64) -> bool {
    mass + MASS_TOLERANCE >= floor
}

/// Every file's path as a finding reports it, indexed as `files`.
pub(crate) fn file_paths(files: &[FileDigest]) -> Vec<String> {
    files
        .iter()
        .map(|f| f.path().to_string_lossy().into_owned())
        .collect()
}

/// Per graph node, how many distinct definitions outside the unit its references resolve to
/// in-file: another function, a file-local type or const. Locals bind inside the unit and say
/// nothing about where it belongs.
fn own_affinity(files: &[FileDigest], graph: &CorpusGraph) -> Vec<f64> {
    let per_file: Vec<Vec<(usize, f64)>> = files
        .par_iter()
        .enumerate()
        .map(|(fi, f)| file_own_affinity(fi, f, graph))
        .collect();
    let mut own = vec![0.0; graph.units.len()];
    for (node, count) in per_file.into_iter().flatten() {
        own[node] += count;
    }
    own
}

fn file_own_affinity(fi: usize, f: &FileDigest, graph: &CorpusGraph) -> Vec<(usize, f64)> {
    let view = f.view();
    if view.units().is_empty() {
        return Vec::new();
    }
    let lookup = UnitLookup::new(view);
    let mut named: BTreeSet<(usize, NodeId)> = BTreeSet::new();
    for &(r, d) in view.index.bindings() {
        let Some(ur) = lookup.containing_callable(&view.flat.byte_range(r), None) else {
            continue;
        };
        if lookup.containing_callable(&view.flat.byte_range(d), None) == Some(ur) {
            continue;
        }
        if let Some(node) = graph.node(fi, ur) {
            named.insert((node, d));
        }
    }
    let mut own: BTreeMap<usize, f64> = BTreeMap::new();
    for (node, _) in named {
        *own.entry(node).or_insert(0.0) += 1.0;
    }
    own.into_iter().collect()
}

/// The value of the entry carrying the greatest weight, ties broken by the smallest key so
/// the choice is deterministic. Each entry is `(key, value, weight)`.
pub(crate) fn dominant<K: Ord, V, W: PartialOrd>(
    entries: impl IntoIterator<Item = (K, V, W)>,
) -> Option<V> {
    let mut sorted: Vec<(K, V, W)> = entries.into_iter().collect();
    sorted.sort_by(|a, b| a.0.cmp(&b.0));
    let mut best: Option<(V, W)> = None;
    for (_, v, w) in sorted {
        if best.as_ref().is_none_or(|(_, bw)| w > *bw) {
            best = Some((v, w));
        }
    }
    best.map(|(v, _)| v)
}

/// The group holding the most units in each community, indexed by community label: the
/// module the neighbourhood is anchored in. `key` names a unit's group, its file for the
/// per-file passes. A unit whose community is anchored in another group is one the graph
/// would move there. Ties go to the smallest key.
pub(crate) fn community_plurality<'k>(
    graph: &CorpusGraph,
    comm: &[usize],
    key: impl Fn(&crate::corpus_graph::CorpusUnit) -> &'k str,
) -> Vec<&'k str> {
    let ncomm = comm.iter().max().map_or(0, |&c| c + 1);
    let mut counts: Vec<BTreeMap<&'k str, usize>> = vec![BTreeMap::new(); ncomm];
    for (u, &c) in graph.units.iter().zip(comm) {
        *counts[c].entry(key(u)).or_insert(0) += 1;
    }
    counts
        .into_iter()
        .map(|groups| dominant(groups.into_iter().map(|(g, n)| (g, g, n))).unwrap_or(""))
        .collect()
}

/// The path of `target` as a label in `from`'s file reads it: relative to that file's
/// directory, so a label names a neighbour rather than repeating the corpus root. Read
/// lexically over the two paths, which share the form the scan collected them in, and
/// `/`-separated as the paths findings report are.
pub(crate) fn label_path(target: &str, from: &str) -> String {
    let to = parts(Path::new(target));
    let dir = parts(Path::new(from).parent().unwrap_or(Path::new("")));
    let common = to.iter().zip(&dir).take_while(|(a, b)| a == b).count();
    let up = (common..dir.len()).map(|_| "..".into());
    let down = to[common..].iter().map(|c| c.as_os_str().to_string_lossy());
    let out: Vec<_> = up.chain(down).collect();
    if out.is_empty() {
        ".".to_owned()
    } else {
        out.join("/")
    }
}

/// A path's components with every `.` dropped.
fn parts(p: &Path) -> Vec<Component<'_>> {
    p.components()
        .filter(|c| !matches!(c, Component::CurDir))
        .collect()
}

/// The location to point at in the target file. The file is the suggested home and the
/// finding's identity; which definition there leads is evidence that shifts with unrelated
/// edits, so its name goes in the label, which the gate's `fkey` never reads: the unit there
/// the source references most, or, when its envy is toward a type or const rather than a
/// unit, the first definition the symbol table holds for that file.
fn target_location(
    graph: &CorpusGraph,
    table: &SymbolTable,
    paths: &[String],
    src: usize,
    file: usize,
) -> Location {
    let mut best: Option<(usize, f64)> = None;
    for (&(_, d), &w) in graph.edges.range((src, 0)..=(src, usize::MAX)) {
        if graph.units[d].file == file && best.is_none_or(|(_, bw)| w > bw) {
            best = Some((d, w));
        }
    }
    let lead = best
        .map(|(d, _)| (graph.units[d].line, graph.units[d].name.as_str()))
        .or_else(|| {
            table
                .defs
                .iter()
                .find(|d| d.file == file)
                .map(|d| (d.line, d.name.as_str()))
        });
    match lead {
        Some((line, name)) => Location {
            label: format!("most referenced: {name}"),
            ..Location::new(paths[file].as_str(), line, "")
        },
        None => Location::new(paths[file].as_str(), 0, ""),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn label_path_reads_the_target_from_the_source_directory() {
        assert_eq!(label_path("a.jl", "foo.jl"), "a.jl");
        assert_eq!(label_path("src/a.jl", "src/foo.jl"), "a.jl");
        assert_eq!(label_path("src/x/a.jl", "src/y/foo.jl"), "../x/a.jl");
        assert_eq!(label_path("/r/a.jl", "/r/src/foo.jl"), "../a.jl");
    }

    #[test]
    fn reaches_reads_a_split_mass_whatever_order_it_summed_in() {
        let (whole, third) = (2.333_333_333_333_333, 1.0 / 3.0);
        assert!(third + third + whole < 3.0);
        assert!(reaches(third + third + whole, 3.0));
        assert!(reaches(whole + third + third, 3.0));
        assert!(!reaches(2.9, 3.0));
    }

    #[test]
    fn dominant_breaks_a_tie_by_the_smallest_key() {
        assert_eq!(dominant([("b", 2, 3.0), ("a", 1, 3.0)]), Some(1));
        assert_eq!(dominant([("b", 2, 4.0), ("a", 1, 3.0)]), Some(2));
        assert_eq!(dominant::<&str, i32, f64>([]), None);
    }
}
