//! Project code a library already holds exactly.

use std::collections::{HashMap, HashSet};

use rayon::prelude::*;

use super::finding::{RefMatch, coverage_percent, library_finding, sort_library_findings};
use super::{ReferenceIndex, library_pass_runs};
use crate::clones::{anchor_floor, unit_subtrees};
use crate::corpus_cx::{CorpusCx, CorpusPass};
use crate::digest::FileDigest;
use crate::flat_tree::NodeId;
use crate::report::{Finding, Location};
use crate::rules::relational;
use crate::suppress::is_suppressed;
use crate::units::FileView;

/// The `:library_duplicate` pass, on by default and inert with no library configured.
pub struct LibraryDuplicates;

impl CorpusPass for LibraryDuplicates {
    fn run(&self, cx: &CorpusCx<'_>) -> Vec<Finding> {
        if !library_pass_runs(cx, relational::LIBRARY_DUPLICATE) {
            return Vec::new();
        }
        let c = cx.config.clones();
        cluster_library_duplicates(
            cx.files,
            cx.references,
            c.min_size,
            c.library_gate_coverage,
            &|l| cx.in_scope_at(l),
        )
    }
}

/// Project code whose shape a library already holds exactly, one `:library_duplicate` per
/// surviving project anchor. Every anchor is looked up by language and hash in each
/// [`ReferenceIndex`], so shapes never cross grammars, and only the largest redundant region
/// is reported, not again each block inside it, unless the larger region's site fails
/// `kept`, the diff scope, when the region inside it reports in its place. The value is
/// coverage of the project's enclosing unit. A hash lookup per anchor, so the cost does not grow with the libraries,
/// which is what lets this pass gate. Suppressed by `deadhead-ignore: library_duplicate`.
pub fn cluster_library_duplicates(
    files: &[FileDigest],
    references: &[ReferenceIndex],
    min_size: usize,
    gate_coverage: usize,
    kept: &(dyn Fn(&Location) -> bool + Sync),
) -> Vec<Finding> {
    let mut findings: Vec<Finding> = files
        .par_iter()
        .map(|f| file_library_duplicates(f, references, min_size, gate_coverage, kept))
        .collect::<Vec<_>>()
        .concat();
    sort_library_findings(&mut findings);
    findings
}

fn file_library_duplicates(
    f: &FileDigest,
    references: &[ReferenceIndex],
    min_size: usize,
    gate_coverage: usize,
    kept: &(dyn Fn(&Location) -> bool + Sync),
) -> Vec<Finding> {
    let view = f.view();
    let path = f.path().to_string_lossy();
    let directives = &f.suppressions().directives;
    let hashes = f.subtrees();
    let mut out = Vec::new();
    for unit in view.units() {
        let st = unit_subtrees(&view, unit);
        let total = st.len();
        let mut indexed: HashSet<NodeId> = HashSet::new();
        let mut hits: HashMap<NodeId, Vec<RefMatch<'_>>> = HashMap::new();
        for &node in &st {
            if anchor_floor(&view, node, min_size).is_none_or(|floor| hashes.size(node) < floor) {
                continue;
            }
            indexed.insert(node);
            let coverage = coverage_percent(hashes.size(node), total);
            let found: Vec<RefMatch<'_>> = references
                .iter()
                .flat_map(|r| {
                    r.matching(f.language(), hashes.hash(node))
                        .iter()
                        .map(move |&i| RefMatch {
                            library: r.library(),
                            anchor: &r.anchors()[i],
                            coverage,
                        })
                })
                .collect();
            if !found.is_empty() {
                hits.insert(node, found);
            }
        }
        let site = |node: NodeId| {
            let line = view.flat.start_point(node).row + 1;
            Location::new(path.as_ref(), line, view.unit_name(unit))
        };
        let matched: HashSet<NodeId> = hits.keys().copied().collect();
        // Pre-order, so a region's enclosing anchor is decided before it.
        let mut covered: HashSet<NodeId> = HashSet::new();
        for &node in &st {
            let Some(found) = hits.remove(&node) else {
                continue;
            };
            if let Some(p) = matched_parent(&view, node, &indexed, &matched)
                && (covered.contains(&p) || kept(&site(p)))
            {
                covered.insert(node);
                continue;
            }
            let location = site(node);
            let line = location.line;
            out.push(library_finding(
                relational::LIBRARY_DUPLICATE,
                location,
                found,
                is_suppressed(directives, line, relational::LIBRARY_DUPLICATE),
                Some(gate_coverage),
            ));
        }
    }
    out
}

/// A matched anchor's nearest enclosing anchor when that matched too, in which case the
/// larger redundant region is the finding and this one sits inside it.
///
/// The nearest enclosing anchor alone settles it because exact matching is monotone
/// downward: equal hashes mean every anchor below the project's has an equal counterpart
/// in the library, which indexes blocks as well as functions, so it matched too. Index only
/// whole functions on the library side and this shortcut becomes wrong, silently.
fn matched_parent(
    view: &FileView<'_>,
    node: NodeId,
    indexed: &HashSet<NodeId>,
    matched: &HashSet<NodeId>,
) -> Option<NodeId> {
    std::iter::successors(view.flat.parent(node), |&p| view.flat.parent(p))
        .find(|p| indexed.contains(p))
        .filter(|p| matched.contains(p))
}
