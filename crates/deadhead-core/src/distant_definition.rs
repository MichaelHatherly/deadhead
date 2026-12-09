//! Is a definition near what uses it. `:misplaced` asks whether a unit is in the right file;
//! this asks whether it is in the right place inside one. The score is how many top-level
//! definitions lie between a definition and the nearest unit naming it, so a definition
//! beside a use scores zero. Nearest, not mean or median: a name most of the file reaches for
//! has a use close by wherever it sits, which keeps the rule quiet on a file-wide helper with
//! no ubiquity cut. Distance counts definitions rather than lines, since a reader crossing
//! one long function has crossed one thing.
//!
//! Name-based and lexical, within one file. Off by default: the level a review comment is
//! written at is the level ordinary declaration order sits at, so a project opts in and sets
//! the band to the convention it keeps.

use std::collections::{BTreeMap, HashMap};
use std::ops::Range;

use crate::corpus_cx::{CorpusCx, CorpusPass};
use crate::digest::FileDigest;
use crate::flat_tree::NodeId;
use crate::graph_edges::UnitLookup;
use crate::placement::{Reading, file_paths};
use crate::report::{Finding, Location};
use crate::resolution::SymbolTable;
use crate::rules::relational;
use crate::scoring::{Ranked, Scored, scored_findings};

/// The corpus needs this many scored definitions before the gap percentile means anything;
/// under it only the absolute band fires.
pub const MIN_DISTANT_DEFINITION_DEFS: usize = 5;

/// The `:distant_definition` pass, off by default.
pub struct DistantDefinition;

impl CorpusPass for DistantDefinition {
    // deadhead-ignore: duplicate, near_duplicate -- CorpusPass wiring for the opt-in passes, each with its own band and graph
    fn run(&self, cx: &CorpusCx<'_>) -> Vec<Finding> {
        if !cx
            .config
            .rule_enabled(relational::DISTANT_DEFINITION, false)
        {
            return Vec::new();
        }
        let reading = cx.reading(
            cx.config.relational().distant_definition,
            MIN_DISTANT_DEFINITION_DEFS,
        );
        cx.keep_withheld(cluster_distant_definition(cx.files, cx.symbols(), &reading))
    }
}

/// Each unit's place in the file's sequence of top-level units, indexed as `spans`: a
/// top-level unit takes the next place and a unit nested in one takes its parent's, so a
/// helper defined inside a function is not one more thing a reader scrolls past.
fn toplevel_ordinals(spans: &[Range<usize>]) -> Vec<usize> {
    let mut order: Vec<usize> = (0..spans.len()).collect();
    order.sort_by(|&a, &b| (spans[a].start, spans[b].end).cmp(&(spans[b].start, spans[a].end)));
    let mut ordinals = vec![0; spans.len()];
    let (mut place, mut open_until) = (0, None);
    // Pre-order, so a unit opens before anything nested in it and `open_until` is the end
    // of the top-level unit currently open.
    for i in order {
        if open_until.is_none_or(|end| spans[i].start >= end) {
            place += 1;
            open_until = Some(spans[i].end);
        }
        ordinals[i] = place;
    }
    ordinals
}

/// The nearest use of each of file `fi`'s top-level definitions, keyed by its index in the
/// symbol table: the count of definitions between it and the closest unit naming it, and
/// that unit. A reference inside its definition's own top-level unit measures no distance.
/// Ties go to the earlier unit.
fn nearest_uses(
    fi: usize,
    f: &FileDigest,
    byid: &HashMap<(usize, NodeId), usize>,
) -> BTreeMap<usize, (usize, usize)> {
    let view = f.view();
    let lookup = UnitLookup::new(view);
    let ordinals = toplevel_ordinals(lookup.unit_spans().spans());
    let mut nearest: BTreeMap<usize, (usize, usize)> = BTreeMap::new();
    for &(r, d) in view.index.bindings() {
        let Some(&di) = byid.get(&(fi, d)) else {
            continue;
        };
        let owner = |n: NodeId| lookup.containing_unit(&view.flat.byte_range(n), None);
        let (Some(du), Some(ru)) = (owner(d), owner(r)) else {
            continue;
        };
        let Some(gap) = ordinals[ru].abs_diff(ordinals[du]).checked_sub(1) else {
            continue;
        };
        let best = nearest.entry(di).or_insert((gap, ru));
        if (gap, ru) < *best {
            *best = (gap, ru);
        }
    }
    nearest
}

/// Definitions separated from the code that uses them, reported as `:distant_definition`.
/// The score is the number of top-level definitions between a definition in `table` and the
/// nearest unit in its file referencing it, against `reading.band` and the percentile over
/// every scored definition, read once `reading.min_files` are scored. A definition beside a
/// use scores zero and never reports. The first location is the definition, the second the
/// use nearest it. A language with no scopes query carries no bindings and is skipped.
pub fn cluster_distant_definition(
    files: &[FileDigest],
    table: &SymbolTable,
    reading: &Reading,
) -> Ranked {
    let paths = file_paths(files);
    let byid: HashMap<(usize, NodeId), usize> = table
        .defs
        .iter()
        .enumerate()
        .map(|(i, d)| ((d.file, d.id), i))
        .collect();
    let mut scored = Vec::new();
    for (fi, f) in files.iter().enumerate() {
        if !f.has_scopes() {
            continue;
        }
        let view = f.view();
        for (di, (gap, ru)) in nearest_uses(fi, f, &byid) {
            let d = &table.defs[di];
            let used = &view.units()[ru];
            let path = paths[fi].as_str();
            scored.push(Scored {
                directives: &f.suppressions().directives,
                value: gap,
                locations: vec![
                    Location::new(path, d.line, d.name.as_str()),
                    Location {
                        label: format!("nearest use of {}", d.name),
                        ..Location::new(path, used.firstline(), view.unit_name(used))
                    },
                ],
            });
        }
    }
    scored_findings(
        relational::DISTANT_DEFINITION,
        scored,
        reading.band,
        reading.cut,
        reading.min_files,
        1,
    )
}
