//! Within-file cohesion. A file's functions form a graph: two are linked when they reference
//! a common file-local binding, a helper, type or constant defined in the same file, the
//! within view of the corpus unit graph. A file that breaks into several disconnected
//! components holds that many independent concerns, the LCOM4 reading of low cohesion. The
//! signal stays syntactic and within one file, linking on a resolved binding, never a symbol
//! across files.

use serde::Serialize;

use crate::corpus_cx::{CorpusCx, CorpusPass};
use crate::corpus_graph::{Adjacency, CorpusGraph, components};
use crate::digest::FileDigest;
use crate::placement::Reading;
use crate::report::{Finding, Location};
use crate::rules::relational;
use crate::scoring::{Ranked, Scored, scored_findings};

/// A file with fewer units than this cannot split, whatever the configured floor.
pub const MIN_COHESION_UNITS: usize = 2;

/// The size a file must reach before its split counts as low cohesion: a handful of short
/// helpers sharing no name is a helper file, and splitting it would buy the reader nothing.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct CohesionFloor {
    pub min_units: usize,
    pub min_lines: usize,
}

impl Default for CohesionFloor {
    fn default() -> Self {
        Self {
            min_units: 5,
            min_lines: 40,
        }
    }
}

impl CohesionFloor {
    /// Whether a file of `units` units over `lines` lines is too small to read.
    fn withholds(&self, units: usize, lines: usize) -> bool {
        units < self.min_units.max(MIN_COHESION_UNITS) || lines < self.min_lines
    }
}

/// The corpus needs this many scored files before its component-count percentile means
/// anything; under it only the absolute band fires.
pub const MIN_COHESION_FILES: usize = 5;

/// The `:low_cohesion` pass, on by default.
pub struct LowCohesion;

impl CorpusPass for LowCohesion {
    // deadhead-ignore: near_duplicate -- CorpusPass wiring: each pass reads its own band and graph into its cluster function
    fn run(&self, cx: &CorpusCx<'_>) -> Vec<Finding> {
        let reading = cx.reading(cx.config.relational().low_cohesion, MIN_COHESION_FILES);
        cx.keep_withheld(cluster_low_cohesion(
            cx.files,
            cx.test_files(),
            cx.unit_graph(),
            cx.within_adjacency(),
            &reading,
            cx.config.cohesion_floor(),
        ))
    }
}

/// Files whose functions split into several independent components, reported as
/// `:low_cohesion`. `within` is `graph`'s within view, [`CorpusGraph::adjacency`] with the
/// binding links folded in; restricted to one file's nodes its cross-file edges drop out, so
/// the component count is the file's independent concerns. The locations are one
/// representative function per component. A file below `floor` is too small to read and
/// enters neither the findings nor the baseline. A language with no scopes query is
/// skipped, its functions carrying no bindings to link, and so is a file `tests` marks, a set
/// of independent tests by design.
pub fn cluster_low_cohesion(
    files: &[FileDigest],
    tests: &[bool],
    graph: &CorpusGraph,
    within: &Adjacency,
    reading: &Reading,
    floor: &CohesionFloor,
) -> Ranked {
    let mut scored = Vec::new();
    for (fi, f) in files.iter().enumerate() {
        if tests[fi] || !f.has_scopes() {
            continue;
        }
        let nodes: Vec<usize> = (0..f.view().units().len())
            .filter_map(|u| graph.node(fi, u))
            .collect();
        if floor.withholds(nodes.len(), f.source().lines().count()) {
            continue;
        }
        let path = f.path().to_string_lossy();
        let locations: Vec<Location> = component_reps(graph, components(within, &nodes))
            .into_iter()
            .map(|n| {
                Location::new(
                    path.as_ref(),
                    graph.units[n].line,
                    graph.units[n].name.as_str(),
                )
            })
            .collect();
        scored.push(Scored {
            directives: &f.suppressions().directives,
            value: locations.len(),
            locations,
        });
    }
    scored_findings(
        relational::LOW_COHESION,
        scored,
        reading.band,
        reading.cut,
        reading.min_files,
        1,
    )
}

/// A representative node per component, earliest line first: per component its
/// earliest-line node, ties broken by the smaller node.
fn component_reps(graph: &CorpusGraph, comps: Vec<Vec<usize>>) -> Vec<usize> {
    let key = |n: usize| (graph.units[n].line, n);
    let mut reps: Vec<usize> = comps
        .into_iter()
        .filter_map(|group| group.into_iter().min_by_key(|&n| key(n)))
        .collect();
    reps.sort_by_key(|&n| key(n));
    reps
}
