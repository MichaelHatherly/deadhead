//! The finding both library passes emit: a project site a library covers, its evidence in
//! the label, and the band that decides whether the match reaches the gate.

use super::RefAnchor;
use crate::report::{Band, Finding, FindingKind, Location};
use crate::rules::relational;

/// The coverage percent a match against a public whole library function needs before it
/// reports `High` and reaches the gate, the default of `[clones] library_gate_coverage`.
/// Below half, importing instead is an edit inside a function you keep, a suggestion and
/// not a violation.
pub const DEFAULT_LIBRARY_GATE_COVERAGE: usize = 50;

/// References a finding's label names before it falls back to a count.
pub const LIBRARY_EVIDENCE_MAX: usize = 3;

/// One library anchor a project site matched, and what that match costs the project: the
/// evidence a label is built from, and the reason a finding needs no second `Location`.
#[derive(Clone, Debug)]
pub(crate) struct RefMatch<'r> {
    pub library: &'r str,
    pub anchor: &'r RefAnchor,
    pub coverage: i64,
}

/// How much of the project's enclosing unit the matched region is, as a percent, rounded
/// half to even. The denominator is always the project side: the question is how much of
/// this function of mine a library already holds.
pub(crate) fn coverage_percent(matched: usize, unit: usize) -> i64 {
    if unit == 0 {
        return 0;
    }
    #[allow(clippy::cast_precision_loss, clippy::cast_possible_truncation)]
    let percent = (100.0 * matched as f64 / unit as f64).round_ties_even() as i64;
    percent
}

/// One reference as a label names it: the library-qualified symbol, whether it can be
/// imported, and where it sits relative to the library's root.
fn reference_note(m: &RefMatch<'_>) -> String {
    let a = m.anchor;
    let dot = if a.symbol.is_empty() { "" } else { "." };
    let kind = if a.public { "public" } else { "internal" };
    format!(
        "{}{dot}{} {kind}, {}:{}",
        m.library, a.symbol, a.file, a.line
    )
}

/// A finding's evidence as a label: the best references named, the rest counted. Every
/// library fact lives here rather than in a second `Location`, since a location outside the
/// corpus has no place in a diff scope and would put a version slug into the ratchet key.
fn evidence_label(matches: &[RefMatch<'_>]) -> String {
    let shown = matches.len().min(LIBRARY_EVIDENCE_MAX);
    let mut parts: Vec<String> = matches[..shown].iter().map(reference_note).collect();
    if matches.len() > shown {
        parts.push(format!("+{} more", matches.len() - shown));
    }
    parts.join("; ")
}

/// The library rule a finding reports under: `:library_duplicate`, which gates at its
/// coverage, or `:library_near_duplicate`, which never gates.
#[derive(Clone, Copy, Debug)]
pub(crate) enum LibraryRule {
    Duplicate { gate_coverage: usize },
    NearDuplicate,
}

/// One `rule` finding for a project site a library covers, the emission both library
/// passes share. Evidence ranks public before internal, whole functions before blocks,
/// then by coverage, then by library and site, so the order is fixed.
///
/// The band is the one place publicness and granularity combine. A match against a public
/// whole library function at or above the rule's gate coverage names a function to call
/// instead, so it reports `High` and reaches the gate; everything else warns. The value is
/// the best-ranked match's coverage, so the number and the band always describe the same
/// match.
pub(crate) fn library_finding(
    rule: LibraryRule,
    site: Location,
    mut matches: Vec<RefMatch<'_>>,
    suppressed: bool,
) -> Finding {
    matches.sort_by(|x, y| {
        let key = |m: &RefMatch<'_>| (!m.anchor.public, !m.anchor.whole_unit, -m.coverage);
        key(x)
            .cmp(&key(y))
            .then_with(|| x.library.cmp(y.library))
            .then_with(|| x.anchor.file.cmp(&y.anchor.file))
            .then_with(|| x.anchor.line.cmp(&y.anchor.line))
    });
    let best = &matches[0];
    let (metric, gate_coverage) = match rule {
        LibraryRule::Duplicate { gate_coverage } => {
            (relational::LIBRARY_DUPLICATE, Some(gate_coverage))
        }
        LibraryRule::NearDuplicate => (relational::LIBRARY_NEAR_DUPLICATE, None),
    };
    let gates = gate_coverage.is_some_and(|g| {
        best.anchor.public
            && best.anchor.whole_unit
            && best.coverage >= i64::try_from(g).unwrap_or(i64::MAX)
    });
    Finding {
        metric: metric.to_owned(),
        kind: FindingKind::Flag,
        value: Some(best.coverage),
        absolute: if gates { Band::High } else { Band::Warn },
        percentile: None,
        suppressed,
        locations: vec![Location {
            label: evidence_label(&matches),
            ..site
        }],
        distance: None,
    }
}

/// Findings in the order both library passes report: the costliest redundancy first, then
/// by site.
pub(crate) fn sort_library_findings(findings: &mut [Finding]) {
    findings.sort_by(|a, b| {
        let (x, y) = (&a.locations[0], &b.locations[0]);
        b.value
            .cmp(&a.value)
            .then_with(|| (&x.file, x.line).cmp(&(&y.file, y.line)))
    });
}
