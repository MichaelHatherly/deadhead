//! This file's units belong to several different modules. The cross-file companion to
//! within-file `:low_cohesion`: where cohesion counts the independent concerns inside a file,
//! scattering counts how many other modules pull the file's units away. Communities over the
//! cross-file edges alone would split every layered file, a file's own units never linked to
//! each other, so the within view folds each file's binding edges in: a cohesive file's units
//! settle into one community and only a file whose units are each drawn toward a different
//! other file scatters. Name-based and lexical throughout.

use std::collections::BTreeMap;

use crate::corpus_cx::{CorpusCx, CorpusPass};
use crate::corpus_graph::CorpusGraph;
use crate::digest::FileDigest;
use crate::placement::{Reading, community_plurality, file_paths, label_path};
use crate::report::{Finding, Location};
use crate::rules::relational;
use crate::scoring::{Ranked, Scored, scored_findings};

/// A file with fewer units than this is too small to read as scattered.
pub const MIN_SCATTERED_UNITS: usize = 2;

/// The corpus needs this many scored files before the count percentile means anything;
/// under it only the absolute band fires.
pub const MIN_SCATTERED_FILES: usize = 5;

/// The `:scattered` pass, on by default.
pub struct Scattered;

impl CorpusPass for Scattered {
    // deadhead-ignore: duplicate, near_duplicate -- CorpusPass wiring: each pass reads its own band and graph into its cluster function
    fn run(&self, cx: &CorpusCx<'_>) -> Vec<Finding> {
        let reading = cx.reading(cx.config.relational().scattered, MIN_SCATTERED_FILES);
        cx.keep_withheld(cluster_scattered(
            cx.files,
            cx.test_files(),
            cx.unit_graph(),
            cx.within_communities(),
            &reading,
        ))
    }
}

/// Files whose units are pulled into several other modules, reported as `:scattered`.
/// `comm` is the community of each node of `graph` over its within view, the file-local
/// binding edges folded in. The score is the count of distinct communities a file's units
/// occupy whose plurality anchor is another file. The locations are one representative unit
/// per elsewhere-anchored community, earliest line first, each labelled with the file its
/// community is anchored in. A language with no scopes query is skipped, its functions
/// carrying no bindings to fold in, and so is a file `tests` marks, whose units pull toward
/// the code they exercise.
pub fn cluster_scattered(
    files: &[FileDigest],
    tests: &[bool],
    graph: &CorpusGraph,
    comm: &[usize],
    reading: &Reading,
) -> Ranked {
    let paths = file_paths(files);
    let plurality = community_plurality(graph, comm, |u| paths[u.file].as_str());
    let mut scored = Vec::new();
    for (fi, f) in files.iter().enumerate() {
        let nunits = f.view().units().len();
        if tests[fi] || !f.has_scopes() || nunits < MIN_SCATTERED_UNITS {
            continue;
        }
        let path = paths[fi].as_str();
        // The earliest-line representative node per elsewhere-anchored community.
        let mut reps: BTreeMap<usize, usize> = BTreeMap::new();
        for node in (0..nunits).filter_map(|u| graph.node(fi, u)) {
            let c = comm[node];
            if plurality[c] == path {
                continue;
            }
            let rep = reps.entry(c).or_insert(node);
            if graph.units[node].line < graph.units[*rep].line {
                *rep = node;
            }
        }
        if reps.is_empty() {
            continue;
        }
        let mut nodes: Vec<usize> = reps.into_values().collect();
        nodes.sort_by_key(|&n| (graph.units[n].line, n));
        let locations: Vec<Location> = nodes
            .iter()
            .map(|&n| {
                let u = &graph.units[n];
                Location {
                    label: format!("belongs with {}", label_path(plurality[comm[n]], path)),
                    ..Location::new(path, u.line, u.name.as_str())
                }
            })
            .collect();
        scored.push(Scored {
            directives: &f.suppressions().directives,
            value: locations.len(),
            locations,
        });
    }
    scored_findings(
        relational::SCATTERED,
        scored,
        reading.band,
        reading.cut,
        reading.min_files,
        1,
    )
}
