//! How a corpus-relational pass turns a measured value into findings. Every such pass reads
//! the same two scores, a fixed band and a corpus percentile, and emits on the same rule.

use std::collections::BTreeMap;

use crate::baseline::{Withheld, WithheldRank, pass_withheld, rank, withheld_rank};
use crate::digest::FileDigest;
use crate::metrics::severity;
use crate::report::{Band, Finding, FindingKind, Location};
use crate::suppress::{Directive, is_suppressed};

/// The two scores one value carries: its band against the fixed `band`, and its percentile
/// among `counts`, the sorted values of everything scored alongside it. The percentile is
/// `None` unless `enough` were scored to rank against, so a thin corpus is read on the
/// absolute band alone.
pub fn two_scores(
    value: usize,
    counts: &[usize],
    band: (usize, usize),
    enough: bool,
) -> (Band, Option<f64>) {
    let pct = enough.then(|| rank(counts, value));
    (severity(value, band), pct)
}

/// How many entries a corpus pass scores before it ranks a reading, and what it counts, for
/// each built-in pass whose percentile has such a floor. Under it the pass reads its
/// absolute band alone, so a finding of that metric with no percentile was scored on a
/// corpus that gave the pass fewer. `None` for a metric with no floor.
pub fn rank_floor(metric: &str) -> Option<(usize, &'static str)> {
    RANK_FLOORS
        .iter()
        .find(|(m, ..)| *m == metric)
        .map(|&(_, floor, counted)| (floor, counted))
}

/// Each pass's metric, its rank floor, and what the floor counts.
const RANK_FLOORS: &[(&str, usize, &str)] = {
    use crate::rules::relational as r;
    &[
        (
            r::LOW_COHESION,
            crate::cohesion::MIN_COHESION_FILES,
            "files",
        ),
        (r::SCATTERED, crate::scattered::MIN_SCATTERED_FILES, "files"),
        (
            r::SPLIT_AUDIENCE,
            crate::split_audience::MIN_AUDIENCE_FILES,
            "files",
        ),
        (r::HUB, crate::hub::MIN_HUB_CORPUS_FILES, "files"),
        (r::MISPLACED, crate::placement::MIN_MISPLACED_FILES, "units"),
        (
            r::DISTANT_DEFINITION,
            crate::distant_definition::MIN_DISTANT_DEFINITION_DEFS,
            "definitions",
        ),
        (
            r::BACK_EDGE,
            crate::back_edge::MIN_BACK_EDGE_PAIRS,
            "directory pairs",
        ),
        (
            r::DEPENDENCY_CYCLE,
            crate::dependency_cycle::MIN_CYCLE_COMPONENTS,
            "cycles",
        ),
        (
            r::INCOHERENT_PACKAGE,
            crate::incoherent_package::MIN_INCOHERENT_DIRS,
            "directories",
        ),
        (
            r::DIVISIBLE_PACKAGE,
            crate::divisible_package::MIN_DIVISIBLE_DIRS,
            "directories",
        ),
    ]
};

/// Whether a reading is reported: either score trips, the absolute band or the corpus rank.
/// Absolute alone misses an outlier in a uniformly weak corpus, and the rank alone calls
/// that corpus fine.
pub fn fires(absolute: Band, pct: Option<f64>, cut: f64) -> bool {
    absolute != Band::Ok || pct.is_some_and(|p| p >= cut)
}

/// A corpus pass's findings, and why it read its metric on the band alone when it did.
#[derive(Clone, Debug, Default)]
pub struct Ranked {
    pub findings: Vec<Finding>,
    pub withheld: Option<WithheldRank>,
}

/// One file's reading for [`scored_findings`]: its value, the locations to report it at
/// (never empty; the first is the site a directive covers), and the file's directives.
#[derive(Clone, Debug)]
pub struct Scored<'a> {
    pub directives: &'a [Directive],
    pub value: usize,
    pub locations: Vec<Location>,
}

/// One `metric` finding per entry of `scored` that fires, the emission the file-level
/// corpus passes share. The percentile is read only once `min_files` entries were scored,
/// and not when their readings tie or crowd at the cut, as the per-unit percentile is not.
/// An entry below `min_reported` names nothing to act on: it counts toward the percentile
/// of the others but never emits. Findings come back by descending value, then file and
/// line.
pub fn scored_findings(
    metric: &str,
    scored: Vec<Scored<'_>>,
    band: (usize, usize),
    cut: f64,
    min_files: usize,
    min_reported: usize,
) -> Ranked {
    let scale = Scale::new(sorted(scored.iter().map(|s| s.value)), band, cut, min_files);
    let findings = scored
        .into_iter()
        .filter(|s| s.value >= min_reported)
        .filter_map(|s| {
            let suppressed = is_suppressed(s.directives, s.locations[0].line, metric);
            scale.emit(metric, s.value, s.locations, suppressed)
        })
        .collect();
    scale.ranked(metric, by_value(findings))
}

/// One `metric` finding per directory entry of `scored` that fires, the emission the two
/// directory passes share. Each entry is a value and its locations, the first standing for
/// the directory and being the site a directive covers; `directives` are keyed by path,
/// since a directory has none of its own. The percentile is read only once `min_dirs`
/// directories were scored. Findings come back by descending value, then
/// file and line.
pub fn directory_findings(
    metric: &str,
    scored: Vec<(usize, Vec<Location>)>,
    directives: &BTreeMap<String, Vec<Directive>>,
    band: (usize, usize),
    cut: f64,
    min_dirs: usize,
) -> Ranked {
    let scale = Scale::new(sorted(scored.iter().map(|(v, _)| *v)), band, cut, min_dirs);
    let findings = scored
        .into_iter()
        .filter_map(|(value, locations)| {
            let anchor = &locations[0];
            let suppressed = directives
                .get(&anchor.file)
                .is_some_and(|d| is_suppressed(d, anchor.line, metric));
            scale.emit(metric, value, locations, suppressed)
        })
        .collect();
    scale.ranked(metric, by_value(findings))
}

/// What every entry of one pass is scored against.
struct Scale {
    counts: Vec<usize>,
    band: (usize, usize),
    cut: f64,
    withheld: Option<Withheld>,
}

impl Scale {
    /// The scale over `counts`, sorted, its rank withheld on the rule the per-unit
    /// percentile reads, under `floor` readings or when they tie or crowd at `cut`.
    fn new(counts: Vec<usize>, band: (usize, usize), cut: f64, floor: usize) -> Self {
        let withheld = withheld_rank(&counts, floor, cut);
        Self {
            counts,
            band,
            cut,
            withheld,
        }
    }

    fn ranked(&self, metric: &str, findings: Vec<Finding>) -> Ranked {
        Ranked {
            findings,
            withheld: pass_withheld(metric, &self.counts, self.withheld),
        }
    }

    fn emit(
        &self,
        metric: &str,
        value: usize,
        locations: Vec<Location>,
        suppressed: bool,
    ) -> Option<Finding> {
        let (absolute, percentile) =
            two_scores(value, &self.counts, self.band, self.withheld.is_none());
        fires(absolute, percentile, self.cut).then(|| Finding {
            metric: metric.to_owned(),
            kind: FindingKind::Scalar,
            value: Some(reading(value)),
            absolute,
            percentile,
            suppressed,
            locations,
            distance: None,
        })
    }
}

fn sorted(values: impl Iterator<Item = usize>) -> Vec<usize> {
    let mut counts: Vec<usize> = values.collect();
    counts.sort_unstable();
    counts
}

pub(crate) fn by_value(mut findings: Vec<Finding>) -> Vec<Finding> {
    findings.sort_by(|a, b| {
        let (x, y) = (&a.locations[0], &b.locations[0]);
        b.value
            .cmp(&a.value)
            .then_with(|| x.file.cmp(&y.file))
            .then_with(|| x.line.cmp(&y.line))
    });
    findings
}

/// A reading as a finding's value. Readings are counts far below `i64::MAX`; `npath`
/// saturates at a billion.
pub(crate) fn reading(value: usize) -> i64 {
    i64::try_from(value).unwrap_or(i64::MAX)
}

/// Each file's directives keyed by its path as `paths` gives it, the lookup
/// [`directory_findings`] reads.
pub(crate) fn directives_by_path(
    files: &[FileDigest],
    paths: &[String],
) -> BTreeMap<String, Vec<Directive>> {
    files
        .iter()
        .zip(paths)
        .map(|(f, p)| (p.clone(), f.suppressions().directives.clone()))
        .collect()
}

/// `x` in whole hundredths, rounding half to even: a share as a percent, a cross-entropy in
/// bits as centibits. `x` is non-negative and small, a share in [0, 1] or a cross-entropy
/// bounded by the vocabulary's log.
pub(crate) fn hundredths(x: f64) -> usize {
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "`x` is non-negative and small, so its hundredths fit any integer"
    )]
    let h = (100.0 * x).round_ties_even() as usize;
    h
}

/// `part` of `whole` as a whole percent, `100 * part / whole` rounding half to even.
pub(crate) fn percent_of(part: usize, whole: usize) -> usize {
    #[allow(
        clippy::cast_precision_loss,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "counts are far below 2^52 and the part never exceeds the whole"
    )]
    let p = (100.0 * part as f64 / whole as f64).round_ties_even() as usize;
    p
}
