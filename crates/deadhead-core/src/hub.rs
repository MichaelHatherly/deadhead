//! The Crossing anti-pattern, read off the file graph. A file both depending on much of the
//! corpus and depended on by much of it propagates every change in either direction. Fan-in
//! alone is every utility and fan-out alone every orchestrator, so the conjunction is the
//! whole signal and `min(fan_in, fan_out)` over distinct files the whole score.
//!
//! The proposal is the split: a hub whose definitions serve audiences sharing no consumer
//! names one representative per audience. A hub whose consumers all reach the whole file
//! carries the file alone, a warning with no proposal. Name-based and lexical: a consumer is
//! who references the name, never who dispatches to it.

use crate::corpus_cx::{CorpusCx, CorpusPass};
use crate::digest::FileDigest;
use crate::file_graph::FileGraph;
use crate::placement::{Reading, file_paths};
use crate::report::{Finding, Location};
use crate::resolution::{ResolvedLinkage, SymbolTable};
use crate::rules::relational;
use crate::scoring::{Ranked, Scored, scored_findings};
use crate::split_audience::{audience_components, audience_location};

/// How many consumer files a group of definitions must reach between them to read as an
/// audience worth splitting off. The hub's own floor, since a split proposed to a reader is
/// held to more than a group counted into `:split_audience`'s score.
pub const MIN_AUDIENCE_CONSUMERS: usize = 2;

/// The corpus needs this many files before a crossing count means anything: below it every
/// file touches most of the others. Gates the whole rule, and also the percentile, which
/// needs this many crossing files to rank against.
pub const MIN_HUB_CORPUS_FILES: usize = 20;

/// The `:hub` pass, on by default.
pub struct Hub;

impl CorpusPass for Hub {
    // deadhead-ignore: near_duplicate, duplicate -- CorpusPass wiring: each pass reads its own band and graph into its cluster function
    fn run(&self, cx: &CorpusCx<'_>) -> Vec<Finding> {
        let reading = cx.reading(cx.config.relational().hub, MIN_HUB_CORPUS_FILES);
        cx.keep_withheld(cluster_hub(
            cx.files,
            cx.file_graph(),
            cx.symbols(),
            cx.linkage(),
            &reading,
        ))
    }
}

/// Files both depending on much of the corpus and depended on by much of it, reported as
/// `:hub`. The score is `min(fan_in, fan_out)` over the distinct files an edge of `fg`
/// joins, against `reading.band` and the percentile over the files that cross at all. A
/// corpus below `reading.min_files` files is not scored, and the percentile is withheld
/// until that many files cross.
///
/// The first location is the file at its first unit, carrying no unit name. When the
/// file's consumed definitions fall into two or more audiences (groups linked by a shared
/// consumer file, each above the audience floors) one labelled representative per
/// audience follows, earliest line first: the proposed split. The ratchet identifies a hub
/// by its file, so a consumer change reshaping the audiences reports again only when the
/// score rises.
pub fn cluster_hub(
    files: &[FileDigest],
    fg: &FileGraph,
    table: &SymbolTable,
    linkage: &ResolvedLinkage,
    reading: &Reading,
) -> Ranked {
    if fg.len() < reading.min_files {
        return Ranked::default();
    }
    let paths = file_paths(files);
    let scored = crossing_scores(fg)
        .into_iter()
        .map(|(node, value)| {
            let path = paths[node].as_str();
            let defs = &linkage.consumers[node];
            let mut locations = vec![Location::new(path, fg.first_line[node], "")];
            let reps: Vec<Location> = audience_components(defs, table, MIN_AUDIENCE_CONSUMERS)
                .iter()
                .map(|group| audience_location(path, group, defs, table, &paths))
                .collect();
            if reps.len() > 1 {
                locations.extend(reps);
            }
            Scored {
                directives: &files[node].suppressions().directives,
                value,
                locations,
            }
        })
        .collect();
    scored_findings(
        relational::HUB,
        scored,
        reading.band,
        reading.cut,
        reading.min_files,
        0,
    )
}

/// Each file that crosses at all, as `(node, min(fan_in, fan_out))` in node order. A file
/// with no edge in one direction is left out of the scored population entirely.
fn crossing_scores(fg: &FileGraph) -> Vec<(usize, usize)> {
    let mut fan_in = vec![0; fg.len()];
    let mut fan_out = vec![0; fg.len()];
    for &(src, dst) in fg.edges.keys() {
        fan_out[src] += 1;
        fan_in[dst] += 1;
    }
    (0..fg.len())
        .map(|node| (node, fan_in[node].min(fan_out[node])))
        .filter(|&(_, value)| value > 0)
        .collect()
}
