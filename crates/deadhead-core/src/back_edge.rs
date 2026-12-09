//! Dependencies running against the grain the code itself established. The file graph
//! contracted by directory gives the traffic between two directories in each direction; when
//! one direction carries almost all of it the code has settled on a layering, and each
//! reference going the other way runs against it: an import to drop and a definition to
//! move. The grain comes from the corpus, never from a declared layer map.
//!
//! Higher dominance is worse. A pair at 60/40 couples both ways in earnest, a cycle rather
//! than a violated grain; a pair at 98/2 is an established direction with a few references
//! running backwards. Name-based and lexical like the rest of placement.

use std::collections::{BTreeMap, BTreeSet};

use crate::baseline::{WithheldRank, pass_withheld, withheld_rank};
use crate::corpus_cx::{CorpusCx, CorpusPass};
use crate::digest::FileDigest;
use crate::file_graph::{FileGraph, ModuleGraph};
use crate::placement::Reading;
use crate::report::{Band, Finding, FindingKind, Location};
use crate::resolution::{CorpusReference, ResolvedLinkage, SymbolTable};
use crate::rules::relational;
use crate::scoring::{Ranked, by_value, fires, two_scores};
use crate::suppress::{is_suppressed, line_of};

/// The majority direction needs at least this much traffic before the pair has a grain to
/// violate: a handful of references each way is no settled direction.
pub const BACK_EDGE_MIN_MAJOR: usize = 10;

/// The widest minority side, in file edges, that still names a bounded edit. A pair spread
/// wider reports below `:high` whatever its dominance, so one architectural observation
/// cannot become a burst of gate errors. Measured: of seventeen calibration pairs at the
/// high threshold, sixteen spread over one to four edges and one over fourteen.
pub const BACK_EDGE_EDGE_CAP: usize = 5;

/// The corpus needs this many bidirectional directory pairs before the dominance percentile
/// means anything; under it only the absolute band fires.
pub const MIN_BACK_EDGE_PAIRS: usize = 5;

/// The `:back_edge` pass, on by default.
pub struct BackEdge;

impl CorpusPass for BackEdge {
    // deadhead-ignore: duplicate, near_duplicate -- CorpusPass wiring: each pass reads its own band and graph into its cluster function
    fn run(&self, cx: &CorpusCx<'_>) -> Vec<Finding> {
        let reading = cx.reading(cx.config.relational().back_edge, MIN_BACK_EDGE_PAIRS);
        cx.keep_withheld(cluster_back_edge(
            cx.files,
            cx.file_graph(),
            cx.symbols(),
            cx.linkage(),
            &reading,
            BACK_EDGE_MIN_MAJOR,
        ))
    }
}

/// References running against a directory pair's established direction, reported as
/// `:back_edge`. A pair of directories coupled both ways, whose majority direction carries
/// `min_major` references, scores the dominance percent `100 * major / (major + minor)`,
/// against `reading.band` and the percentile over every such pair, withheld under
/// `reading.min_files` pairs or when the dominances tie or crowd at the cut. One finding per
/// file edge in the minority direction, since the edit is to an edge.
///
/// A pair whose minority side spans more than [`BACK_EDGE_EDGE_CAP`] file edges reports
/// below `:high`: dominance is a ratio and never bounds the size of the edit.
///
/// The locations are the edge's import statements first, then every reference site across
/// it, so a diff adding a use of an already-imported name still scopes the finding in. The
/// ratchet keys on that set, so one more reference across a back edge re-reports it, which
/// is the worsening the ratchet exists to catch.
pub fn cluster_back_edge(
    files: &[FileDigest],
    fg: &FileGraph,
    table: &SymbolTable,
    linkage: &ResolvedLinkage,
    reading: &Reading,
    min_major: usize,
) -> Ranked {
    let (flagged, withheld) = flagged_edges(fg, &dominated_pairs(&fg.modules, min_major), reading);
    if flagged.is_empty() {
        return Ranked {
            findings: Vec::new(),
            withheld,
        };
    }

    let wanted: BTreeSet<(usize, usize)> = flagged.iter().map(|f| f.edge).collect();
    let mut sites = edge_reference_sites(files, table, &wanted, &linkage.references);
    let findings = flagged
        .into_iter()
        .map(|flag| {
            let FlaggedEdge {
                edge,
                dominance,
                absolute,
                percentile,
            } = flag;
            let mut locations = fg.edges[&edge].declared.clone();
            // A name the import statement brings in is a reference on the statement's line.
            let sites = sites.remove(&edge).unwrap_or_default();
            let undeclared: Vec<Location> = sites
                .into_iter()
                .filter(|s| !locations.contains(s))
                .collect();
            locations.extend(undeclared);
            let suppressed = is_suppressed(
                &files[edge.0].suppressions().directives,
                locations[0].line,
                relational::BACK_EDGE,
            );
            Finding {
                metric: relational::BACK_EDGE.to_owned(),
                kind: FindingKind::Scalar,
                value: Some(i64::try_from(dominance).unwrap_or(i64::MAX)),
                absolute,
                percentile,
                suppressed,
                locations,
                distance: None,
            }
        })
        .collect();
    Ranked {
        findings: by_value(findings),
        withheld,
    }
}

/// A minority-direction file edge of a pair that fires, with the pair's scores.
struct FlaggedEdge {
    edge: (usize, usize),
    dominance: usize,
    absolute: Band,
    percentile: Option<f64>,
}

/// Each file edge in the minority direction of a `scored` pair that fires, in pair order,
/// and why the dominances carry no rank when they do not. A pair spread over more than
/// [`BACK_EDGE_EDGE_CAP`] edges reports below `:high`.
fn flagged_edges(
    fg: &FileGraph,
    scored: &[(usize, usize, usize)],
    reading: &Reading,
) -> (Vec<FlaggedEdge>, Option<WithheldRank>) {
    let mut dominances: Vec<usize> = scored.iter().map(|p| p.2).collect();
    dominances.sort_unstable();
    let cause = withheld_rank(&dominances, reading.min_files, reading.cut);
    let ranks = cause.is_none();
    let mut flagged = Vec::new();
    for &(minority, majority, dominance) in scored {
        let (absolute, pct) = two_scores(dominance, &dominances, reading.band, ranks);
        if !fires(absolute, pct, reading.cut) {
            continue;
        }
        let edges = minority_edges(fg, minority, majority);
        // Spread this wide, the pair proposes no single edit: demoted, never dropped.
        let reported = if edges.len() > BACK_EDGE_EDGE_CAP && absolute == Band::High {
            Band::Warn
        } else {
            absolute
        };
        flagged.extend(edges.into_iter().map(|edge| FlaggedEdge {
            edge,
            dominance,
            absolute: reported,
            percentile: pct,
        }));
    }
    let withheld = pass_withheld(relational::BACK_EDGE, &dominances, cause);
    (flagged, withheld)
}

/// Every directory pair coupled in both directions, as `(minority, majority, dominance)`,
/// keeping only pairs whose majority direction carries `min_major` references. Each pair is
/// visited once from its lower group; an even split takes the lower group as the minority.
fn dominated_pairs(mg: &ModuleGraph, min_major: usize) -> Vec<(usize, usize, usize)> {
    let mut out = Vec::new();
    for (&(a, b), &forward) in &mg.edges {
        if a >= b {
            continue;
        }
        let Some(&back) = mg.edges.get(&(b, a)) else {
            continue;
        };
        let (major, minor) = (forward.max(back), forward.min(back));
        if major < min_major {
            continue;
        }
        let (minority, majority) = if forward <= back { (a, b) } else { (b, a) };
        out.push((minority, majority, dominance(major, minor)));
    }
    out
}

/// `100 * major / (major + minor)` as a whole percent, rounding half to even.
#[allow(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "reference counts are far below 2^52 and the percent lies in [50, 100]"
)]
fn dominance(major: usize, minor: usize) -> usize {
    ((100 * major) as f64 / (major + minor) as f64).round_ties_even() as usize
}

/// The file edges running from one group into another, in order.
fn minority_edges(fg: &FileGraph, minority: usize, majority: usize) -> Vec<(usize, usize)> {
    let sources: BTreeSet<usize> = fg.modules.members[minority].iter().copied().collect();
    let targets: BTreeSet<usize> = fg.modules.members[majority].iter().copied().collect();
    fg.edges
        .keys()
        .filter(|(s, t)| sources.contains(s) && targets.contains(t))
        .copied()
        .collect()
}

/// Every reference site behind each of the `wanted` file edges, read off the same resolved
/// references the graph was built from, sorted by line then unit. A reference matching
/// several definitions in one target file names that edge once.
fn edge_reference_sites(
    files: &[FileDigest],
    table: &SymbolTable,
    wanted: &BTreeSet<(usize, usize)>,
    references: &[CorpusReference],
) -> BTreeMap<(usize, usize), Vec<Location>> {
    let sources: BTreeSet<usize> = wanted.iter().map(|e| e.0).collect();
    let mut out: BTreeMap<(usize, usize), Vec<Location>> = BTreeMap::new();
    for r in references.iter().filter(|r| sources.contains(&r.file)) {
        let f = &files[r.file];
        for &di in &r.candidates {
            let edge = (r.file, table.defs[di].file);
            if !wanted.contains(&edge) {
                continue;
            }
            let view = f.view();
            let unit = r
                .reference
                .unit
                .map_or("", |u| view.unit_name(&view.units()[u]));
            out.entry(edge).or_default().push(Location::new(
                f.path().to_string_lossy(),
                line_of(f.tree(), r.reference.id),
                unit,
            ));
        }
    }
    for locations in out.values_mut() {
        locations.sort_by(|a, b| (a.line, &a.unit).cmp(&(b.line, &b.unit)));
        locations.dedup();
    }
    out
}
