//! Project code a library already holds exactly.

use std::collections::{HashMap, HashSet};

use rayon::prelude::*;

use super::finding::{
    LibraryRule, RefMatch, coverage_percent, library_finding, sort_library_findings,
};
use super::{LibraryScan, library_pass_runs};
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
        let kept = |l: &Location| cx.in_scope_at(l);
        let scan = LibraryScan {
            references: cx.references,
            clones: cx.config.clones(),
            kept: &kept,
        };
        cluster_library_duplicates(cx.files, &scan)
    }
}

/// Project code whose shape a library already holds exactly, one `:library_duplicate` per
/// surviving project anchor. Every anchor is looked up by language and hash in each
/// [`ReferenceIndex`] of `scan`, so shapes never cross grammars, and only the largest
/// redundant region is reported, not again each block inside it, unless the larger region's
/// site fails `scan.kept`, the diff scope, when the region inside it reports in its place. The value is
/// coverage of the project's enclosing unit. A hash lookup per anchor, so the cost does not grow with the libraries,
/// which is what lets this pass gate. Suppressed by `deadhead-ignore: library_duplicate`.
pub fn cluster_library_duplicates(files: &[FileDigest], scan: &LibraryScan<'_>) -> Vec<Finding> {
    let mut findings: Vec<Finding> = files
        .par_iter()
        .map(|f| scan.exact_findings(f))
        .collect::<Vec<_>>()
        .concat();
    sort_library_findings(&mut findings);
    findings
}

impl<'a> LibraryScan<'a> {
    fn exact_findings(&self, f: &FileDigest) -> Vec<Finding> {
        let view = f.view();
        let path = f.path().to_string_lossy();
        let directives = &f.suppressions().directives;
        let mut out = Vec::new();
        for unit in view.units() {
            let st = unit_subtrees(&view, unit);
            let (indexed, mut hits) = self.unit_hits(f, &view, &st);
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
                    && (covered.contains(&p) || (self.kept)(&site(p)))
                {
                    covered.insert(node);
                    continue;
                }
                let location = site(node);
                let line = location.line;
                let rule = LibraryRule::Duplicate {
                    gate_coverage: self.clones.library_gate_coverage,
                };
                let suppressed = is_suppressed(directives, line, relational::LIBRARY_DUPLICATE);
                out.push(library_finding(rule, location, found, suppressed));
            }
        }
        out
    }

    /// The anchors among a unit's subtrees `st` large enough to index, and the library
    /// matches of each that matched.
    fn unit_hits(
        &self,
        f: &FileDigest,
        view: &FileView<'_>,
        st: &[NodeId],
    ) -> (HashSet<NodeId>, HashMap<NodeId, Vec<RefMatch<'a>>>) {
        let hashes = f.subtrees();
        let mut indexed: HashSet<NodeId> = HashSet::new();
        let mut hits: HashMap<NodeId, Vec<RefMatch<'a>>> = HashMap::new();
        for &node in st {
            if anchor_floor(view, node, self.clones.min_size)
                .is_none_or(|floor| hashes.size(node) < floor)
            {
                continue;
            }
            indexed.insert(node);
            let coverage = coverage_percent(hashes.size(node), st.len());
            let found = self.matching(f.language(), hashes.hash(node), coverage);
            if !found.is_empty() {
                hits.insert(node, found);
            }
        }
        (indexed, hits)
    }

    /// Every library anchor of `language` hashing to `hash`, each covering `coverage`.
    fn matching(&self, language: &str, hash: u64, coverage: i64) -> Vec<RefMatch<'a>> {
        self.references
            .iter()
            .flat_map(|r| {
                r.matching(language, hash).iter().map(move |&i| RefMatch {
                    library: r.library(),
                    anchor: &r.anchors()[i],
                    coverage,
                })
            })
            .collect()
    }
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
