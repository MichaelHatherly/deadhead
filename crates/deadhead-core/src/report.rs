//! Findings: a metric reading paired with the sites it covers and both of its scores, the
//! absolute band and the corpus percentile. These types serialise to the one JSON schema
//! every output surface shares, documented in `docs/book/src/reference/json-schema.md`.

// deadhead-ignore-file: dependency_cycle -- deadhead-core is one crate whose modules all `use crate::`, and untangling its cuts is a redesign; every pass names `Finding`, so this file stays in the tangle
use std::cmp::{Ordering, Reverse};
use std::ops::{Index, RangeInclusive};
use std::path::PathBuf;
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::baseline::Ranking;
use crate::config::LanguageBands;
use crate::diff::{in_ranges, intersects};
use crate::flat_tree::NodeId;
use crate::generated::SkippedFile;
use crate::metrics::severity;
use crate::query_index::{ConceptName, Unit};
use crate::rules::{FileMeasures, Measure, Rule, RuleKind, applies};
use crate::scoring::{fires, reading};
use crate::scripts::{ScriptNote, ScriptNoteKind};
use crate::suppress::{Directive, is_suppressed, line_of};
use crate::units::FileView;

/// The schema version [`Findings`] serialises under. Raise it on any change a reader of the
/// JSON would notice.
pub const SCHEMA_VERSION: u32 = 3;

/// A code site: its `file` path, 1-based `line`, the enclosing `unit` name (empty when no
/// name node is found), a `label` saying what this site means to its finding, and the
/// 1-based byte `column` the site starts at, 0 where the site is the whole line.
///
/// A label is evidence, not identity: the ratchet keys a finding on `file` and `unit` alone,
/// so labelling a site never re-reports a finding. Where the label is the identity, the
/// finding puts it in `unit` instead.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct Location {
    pub file: String,
    pub line: usize,
    pub unit: String,
    #[serde(default)]
    pub label: String,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub column: usize,
    /// The callable a flag's site sits in, when the site is not a callable itself: evidence
    /// a reader acts on, never identity, as `label` is.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub within: String,
    /// Whether a directive at this site accepts the finding, set only on a finding that
    /// needs one at every site ([`crate::SiteRule::Every`]) while some site still lacks one.
    #[serde(default, skip_serializing_if = "is_false")]
    pub accepted: bool,
}

#[allow(
    clippy::trivially_copy_pass_by_ref,
    reason = "serde's skip_serializing_if passes a reference"
)]
// deadhead-ignore: unreferenced -- serde names it in a string attribute
fn is_zero(n: &usize) -> bool {
    *n == 0
}

#[allow(
    clippy::trivially_copy_pass_by_ref,
    reason = "serde's skip_serializing_if passes a reference"
)]
// deadhead-ignore: unreferenced -- serde names it in a string attribute
fn is_false(b: &bool) -> bool {
    !*b
}

impl Location {
    /// A whole-line site with no label, the shape every per-unit metric reports.
    pub fn new(file: impl Into<String>, line: usize, unit: impl Into<String>) -> Self {
        Self {
            file: file.into(),
            line,
            unit: unit.into(),
            label: String::new(),
            column: 0,
            within: String::new(),
            accepted: false,
        }
    }
}

/// The absolute band a reading falls in. Every flag is `High`, which is what puts it in the
/// error floor; a scalar fired only by its percentile is `Ok`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Band {
    Ok,
    Warn,
    High,
}

impl Band {
    /// The band as every report writes it, the name its JSON form uses.
    pub fn name(self) -> &'static str {
        match self {
            Band::Ok => "ok",
            Band::Warn => "warn",
            Band::High => "high",
        }
    }
}

/// Whether a finding carries a scalar reading or reports a presence.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FindingKind {
    Scalar,
    Flag,
}

/// One reported issue over one or more locations. A per-file metric fires at one site; a
/// relational one, such as `duplicate`, spans several, and its first location is the
/// anchor the report and the ratchet read as the finding's home.
///
/// `value` is the scalar reading, or the member count of a clone, and `None` for a flag.
/// `percentile` is the corpus rank in `[0, 1]`, `None` when no corpus sample ranks it.
/// `suppressed` marks a finding an inline directive accepted: it stays in the result so the
/// count stays visible. `distance` is a clone cluster's module-graph spread from
/// [`clone_distance`](crate::clone_distance), `None` for every other finding. It orders the
/// report and nothing else: no band, value or gate key reads it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Finding {
    pub metric: String,
    pub kind: FindingKind,
    pub value: Option<i64>,
    pub absolute: Band,
    pub percentile: Option<f64>,
    pub suppressed: bool,
    pub locations: Vec<Location>,
    #[serde(default)]
    pub distance: Option<u8>,
}

impl Finding {
    /// Whether an absolute band fired it, as against its percentile alone: what the language
    /// server, the agent hooks and the MCP server show by default.
    pub fn band_fired(&self) -> bool {
        self.absolute != Band::Ok
    }

    /// Where the finding sorts when read most severe first, lowest first: the error floor,
    /// then warn, then a reading fired by its percentile alone, then one a directive
    /// accepted.
    pub fn severity_rank(&self) -> (bool, Reverse<Band>) {
        (self.suppressed, Reverse(self.absolute))
    }

    /// The first location, the site a report prints the finding at.
    pub fn anchor(&self) -> Option<&Location> {
        self.locations.first()
    }

    /// The canonical report order: every finding without a clone distance first, then the
    /// clone clusters widest spread first, each group by anchor file and line, then metric,
    /// then every location, value, kind, band, suppression and percentile, so two equal sets
    /// of findings always print the same way.
    fn canonical_cmp(&self, other: &Self) -> Ordering {
        let site = |f: &Self| f.anchor().map(|l| (l.file.clone(), l.line));
        let spread = |f: &Self| f.distance.map(Reverse);
        spread(self)
            .cmp(&spread(other))
            .then_with(|| site(self).cmp(&site(other)))
            .then_with(|| self.metric.cmp(&other.metric))
            .then_with(|| self.locations.cmp(&other.locations))
            .then_with(|| self.value.cmp(&other.value))
            .then_with(|| self.kind.cmp(&other.kind))
            .then_with(|| self.absolute.cmp(&other.absolute))
            .then_with(|| self.suppressed.cmp(&other.suppressed))
            .then_with(|| cmp_percentile(self.percentile, other.percentile))
    }
}

fn cmp_percentile(a: Option<f64>, b: Option<f64>) -> Ordering {
    match (a, b) {
        (Some(a), Some(b)) => a.total_cmp(&b),
        _ => a.is_some().cmp(&b.is_some()),
    }
}

/// The result of a scan: its findings in canonical order, the declared pattern rules that
/// matched nothing anywhere in the corpus, the scripted rules that did not run, those that
/// ran only under a run-wide opt-in, and the files the walk left out as generated, vendored
/// or too large. The unmatched and skipped would otherwise read as clean code, and the opted-in as
/// reviewed code.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(into = "FindingsJson", try_from = "FindingsJson")]
pub struct Findings {
    items: Vec<Finding>,
    unmatched: Vec<String>,
    skipped_scripts: Vec<ScriptNote>,
    opted_in_scripts: Vec<ScriptNote>,
    skipped_files: Vec<SkippedFile>,
    unjudged_parameters: Vec<Location>,
}

impl Findings {
    /// Sorts `items` into the canonical order and `unmatched` by name.
    pub fn new(mut items: Vec<Finding>, mut unmatched: Vec<String>) -> Self {
        items.sort_by(Finding::canonical_cmp);
        unmatched.sort();
        Self {
            items,
            unmatched,
            skipped_scripts: Vec::new(),
            opted_in_scripts: Vec::new(),
            skipped_files: Vec::new(),
            unjudged_parameters: Vec::new(),
        }
    }

    /// The same findings, listing `skipped` as the scripted rules that did not run, sorted
    /// by rule.
    #[must_use]
    pub fn with_skipped_scripts(mut self, mut skipped: Vec<ScriptNote>) -> Self {
        skipped.sort();
        self.skipped_scripts = skipped;
        self
    }

    pub fn skipped_scripts(&self) -> &[ScriptNote] {
        &self.skipped_scripts
    }

    /// The same findings, listing `opted_in` as the scripted rules that ran only under a
    /// run-wide opt-in, sorted by rule.
    #[must_use]
    pub fn with_opted_in_scripts(mut self, mut opted_in: Vec<ScriptNote>) -> Self {
        opted_in.sort();
        self.opted_in_scripts = opted_in;
        self
    }

    pub fn opted_in_scripts(&self) -> &[ScriptNote] {
        &self.opted_in_scripts
    }

    /// The same findings, listing `skipped` as the files the walk left out, sorted by path.
    #[must_use]
    pub fn with_skipped_files(mut self, mut skipped: Vec<SkippedFile>) -> Self {
        skipped.sort();
        self.skipped_files = skipped;
        self
    }

    pub fn skipped_files(&self) -> &[SkippedFile] {
        &self.skipped_files
    }

    /// The same findings, listing `sites` as the parameter lists `unused_parameter` left
    /// unjudged because they hold a parse error, sorted.
    #[must_use]
    pub fn with_unjudged_parameters(mut self, mut sites: Vec<Location>) -> Self {
        sites.sort();
        self.unjudged_parameters = sites;
        self
    }

    pub fn unjudged_parameters(&self) -> &[Location] {
        &self.unjudged_parameters
    }

    /// `items` in the canonical order, carrying this set's notes on rules, scripts and files:
    /// a view built from this set names the pattern rules that matched nothing, the scripts
    /// that did not run or ran unreviewed, and the files left out, as this set does.
    #[must_use]
    pub fn with_items(&self, mut items: Vec<Finding>) -> Self {
        items.sort_by(Finding::canonical_cmp);
        Self {
            items,
            unmatched: self.unmatched.clone(),
            skipped_scripts: self.skipped_scripts.clone(),
            opted_in_scripts: self.opted_in_scripts.clone(),
            skipped_files: self.skipped_files.clone(),
            unjudged_parameters: self.unjudged_parameters.clone(),
        }
    }

    pub fn items(&self) -> &[Finding] {
        &self.items
    }

    pub fn unmatched(&self) -> &[String] {
        &self.unmatched
    }

    pub fn iter(&self) -> std::slice::Iter<'_, Finding> {
        self.items.iter()
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// The findings no inline directive suppressed, the set a gate reads.
    #[must_use]
    pub fn active(&self) -> Self {
        self.filtered(|f| !f.suppressed)
    }

    /// The same findings ordered by [`Finding::severity_rank`], for a reader who acts on the
    /// first ones, each rank in the canonical order. [`Findings::new`] restores that order.
    #[must_use]
    pub fn most_severe_first(mut self) -> Self {
        self.items.sort_by_key(Finding::severity_rank);
        self
    }

    /// The findings `keep` admits, with this set's notes on rules and scripts.
    #[must_use]
    pub fn filtered(&self, keep: impl Fn(&Finding) -> bool) -> Self {
        self.with_items(self.items.iter().filter(|f| keep(f)).cloned().collect())
    }
}

impl Index<usize> for Findings {
    type Output = Finding;

    fn index(&self, i: usize) -> &Finding {
        &self.items[i]
    }
}

impl<'a> IntoIterator for &'a Findings {
    type Item = &'a Finding;
    type IntoIter = std::slice::Iter<'a, Finding>;

    fn into_iter(self) -> Self::IntoIter {
        self.items.iter()
    }
}

/// The wire form of [`Findings`], carrying the schema version a reader checks.
#[derive(Serialize, Deserialize)]
struct FindingsJson {
    schema: u32,
    findings: Vec<Finding>,
    unmatched: Vec<String>,
    #[serde(default)]
    skipped_scripts: Vec<ScriptNoteJson>,
    #[serde(default)]
    opted_in_scripts: Vec<ScriptNoteJson>,
    #[serde(default)]
    skipped_files: Vec<SkippedFile>,
    #[serde(default)]
    unjudged_parameters: Vec<Location>,
}

/// The wire form of a [`ScriptNote`], whose kind the list holding it names.
#[derive(Serialize, Deserialize)]
struct ScriptNoteJson {
    rule: String,
    script: PathBuf,
    reason: String,
}

impl From<ScriptNote> for ScriptNoteJson {
    fn from(n: ScriptNote) -> Self {
        Self {
            rule: n.rule,
            script: n.script,
            reason: n.reason,
        }
    }
}

impl ScriptNoteJson {
    fn notes(json: Vec<Self>, kind: ScriptNoteKind) -> Vec<ScriptNote> {
        json.into_iter()
            .map(|n| ScriptNote {
                rule: n.rule,
                script: n.script,
                reason: n.reason,
                kind,
            })
            .collect()
    }
}

impl From<Findings> for FindingsJson {
    fn from(fs: Findings) -> Self {
        Self {
            schema: SCHEMA_VERSION,
            findings: fs.items,
            unmatched: fs.unmatched,
            skipped_scripts: fs.skipped_scripts.into_iter().map(Into::into).collect(),
            opted_in_scripts: fs.opted_in_scripts.into_iter().map(Into::into).collect(),
            skipped_files: fs.skipped_files,
            unjudged_parameters: fs.unjudged_parameters,
        }
    }
}

impl TryFrom<FindingsJson> for Findings {
    type Error = String;

    fn try_from(json: FindingsJson) -> Result<Self, String> {
        if json.schema != SCHEMA_VERSION {
            return Err(format!(
                "findings JSON is schema {}, this build reads schema {SCHEMA_VERSION}",
                json.schema
            ));
        }
        Ok(Self::new(json.findings, json.unmatched)
            .with_skipped_scripts(ScriptNoteJson::notes(
                json.skipped_scripts,
                ScriptNoteKind::Skipped,
            ))
            .with_opted_in_scripts(ScriptNoteJson::notes(
                json.opted_in_scripts,
                ScriptNoteKind::OptedIn,
            ))
            .with_skipped_files(json.skipped_files)
            .with_unjudged_parameters(json.unjudged_parameters))
    }
}

/// The fixed context for scoring one file: its path as reported, its language and dialect,
/// the bands its language's tables set, its view and every active rule's reading of it, the
/// corpus ranking (`None` reads the absolute bands alone), the changed line ranges that
/// restrict findings to a diff (`None` for the whole file), and the directives parsed from
/// its source.
#[derive(Clone, Copy)]
pub struct Scan<'a> {
    pub file: &'a str,
    pub language: &'a str,
    pub dialect: Option<&'a str>,
    pub language_bands: &'a LanguageBands,
    pub view: FileView<'a>,
    pub rules: &'a [Arc<dyn Rule>],
    pub measures: &'a FileMeasures,
    pub ranking: Option<&'a Ranking<'a>>,
    pub within: Option<&'a [RangeInclusive<usize>]>,
    pub directives: &'a [Directive],
}

impl Scan<'_> {
    fn spans_change(&self, first: usize, last: usize) -> bool {
        self.within.is_none_or(|r| intersects(r, first, last))
    }

    fn touches(&self, line: usize) -> bool {
        self.within.is_none_or(|r| in_ranges(r, line))
    }

    fn finding(&self, line: usize, unit: &str, metric: &str, score: Score) -> Finding {
        self.finding_at(Location::new(self.file, line, unit), metric, score)
    }

    fn finding_at(&self, site: Location, metric: &str, score: Score) -> Finding {
        Finding {
            metric: metric.to_owned(),
            kind: score.kind,
            value: score.value.map(reading),
            absolute: score.absolute,
            percentile: score.percentile,
            suppressed: is_suppressed(self.directives, site.line, metric),
            locations: vec![site],
            distance: None,
        }
    }
}

/// What a per-file finding reports beyond its site.
#[derive(Clone, Copy)]
struct Score {
    kind: FindingKind,
    value: Option<usize>,
    absolute: Band,
    percentile: Option<f64>,
}

/// The per-file findings of one scan. A scalar fires when it breaches its absolute band
/// or, given a ranking, lands at or above the cut percentile. A flag fires on presence, at
/// its rule's severity. A diff-scoped scan reports only units overlapping a changed range
/// and flags on a changed line. Suppressed findings are kept and marked.
pub fn findings_for(scan: &Scan<'_>) -> Vec<Finding> {
    let mut out = Vec::new();
    for (i, unit) in scan.view.units().iter().enumerate() {
        if scan.spans_change(unit.firstline(), unit.lastline()) {
            unit_findings(&mut out, scan, i, unit);
        }
    }
    flag_findings(&mut out, scan);
    out
}

/// One finding per scalar rule that measures `unit`, the `i`th unit, and fires.
fn unit_findings(out: &mut Vec<Finding>, scan: &Scan<'_>, i: usize, unit: &Unit) {
    let name = scan.view.unit_name(unit);
    let cut = scan.ranking.map_or(f64::INFINITY, Ranking::cut);
    for (k, rule) in scan.rules.iter().enumerate() {
        let (RuleKind::Scalar { band }, Measure::Units(values)) = (rule.kind(), &scan.measures[k])
        else {
            continue;
        };
        if !applies(rule.as_ref(), &scan.view, unit) {
            continue;
        }
        let value = values[i];
        let band = scan
            .language_bands
            .get(rule.name(), scan.language, scan.dialect)
            .unwrap_or(band);
        let absolute = severity(value, band);
        let percentile = scan
            .ranking
            .and_then(|r| r.percentile(scan.language, rule.name(), value));
        if fires(absolute, percentile, cut) {
            let score = Score {
                kind: FindingKind::Scalar,
                value: Some(value),
                absolute,
                percentile,
            };
            out.push(scan.finding(unit.firstline(), name, rule.name(), score));
        }
    }
}

/// One finding per flag hit on a reported line, at its rule's severity, sited at the column
/// the hit starts. A hit that is itself a callable is labelled with its name as its unit;
/// any other names the innermost callable holding it as `within`. A hit that is a binding's
/// name, a scope definition or a `@parameter_name`, carries that name as its label, and a
/// `@catch` handler the variable it binds; any other carries no label.
fn flag_findings(out: &mut Vec<Finding>, scan: &Scan<'_>) {
    let view = &scan.view;
    let callables = view.callables();
    for (k, rule) in scan.rules.iter().enumerate() {
        let (RuleKind::Flag { severity }, Measure::Hits(hits)) = (rule.kind(), &scan.measures[k])
        else {
            continue;
        };
        let score = Score {
            kind: FindingKind::Flag,
            value: None,
            absolute: severity,
            percentile: None,
        };
        for &node in hits {
            let line = line_of(view.flat, node);
            if !scan.touches(line) {
                continue;
            }
            let is_callable = view.index.is_function(node);
            let unit = if is_callable {
                view.node_name(node)
            } else {
                ""
            };
            let within = callables
                .innermost(&view.flat.byte_range(node))
                .filter(|_| !is_callable)
                .map_or("", |i| view.unit_name(callables.unit(i)));
            let site = Location {
                label: flag_subject(view, node).to_owned(),
                column: view.flat.start_point(node).column + 1,
                within: within.to_owned(),
                ..Location::new(scan.file, line, unit)
            };
            out.push(scan.finding_at(site, rule.name(), score));
        }
    }
}

/// What a flag hit is about, by name: the binding it names, or the `@catch_name` variable a
/// `@catch` handler binds, the first in its subtree since it precedes the handler's body;
/// `""` for any other hit.
fn flag_subject<'a>(view: &FileView<'a>, node: NodeId) -> &'a str {
    let index = view.index;
    if index.scope_captures().is_definition(node)
        || index[ConceptName::ParameterName].contains(node)
    {
        return view.trimmed(node);
    }
    if !index[ConceptName::Catch].contains(node) {
        return "";
    }
    let names = &index[ConceptName::CatchName];
    (node.get()..view.flat.subtree_end(node))
        .map(NodeId::new)
        .find(|&n| names.contains(n))
        .map_or("", |n| view.trimmed(n))
}
