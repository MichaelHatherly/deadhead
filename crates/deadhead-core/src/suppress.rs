//! Inline suppression directives. A comment in the source accepts a specific finding the
//! author judged fine in context, so deadhead marks it without the author muting the tool or
//! refactoring sound code. A suppressed finding is marked, never dropped.

use std::collections::BTreeSet;
use std::fmt;
use std::sync::{Arc, LazyLock};

use regex::Regex;
use serde::{Deserialize, Serialize};

use crate::flat_tree::{FlatTree, NodeId};
use crate::query_index::ConceptName;
use crate::report::Location;
use crate::rules::{Rule, metric_names, relational};
use crate::units::FileView;

/// Where a directive applies: the lines of the comment it sits in and the line below its
/// last, or the whole file. A single-line comment's `first` and `last` are one line.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum DirectiveScope {
    Comment { first: usize, last: usize },
    File,
}

/// One parsed suppression. `metrics` is the set of metric names it covers, or `None` for
/// every metric.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Directive {
    pub scope: DirectiveScope,
    pub metrics: Option<BTreeSet<String>>,
}

/// A directive naming a metric no active rule or corpus pass reports, most often a typo.
/// The name is dropped and the rest of the directive kept.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnknownMetric {
    pub file: String,
    pub line: usize,
    pub token: String,
}

impl fmt::Display for UnknownMetric {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{}:{}: unknown metric `{}` in suppression directive",
            self.file, self.line, self.token
        )
    }
}

/// A file's directives and the warnings parsing them raised.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Suppressions {
    pub directives: Vec<Directive>,
    pub warnings: Vec<UnknownMetric>,
}

/// `deadhead-ignore` or `deadhead-ignore-file`, with an optional `: metric, metric` list and an
/// optional ` -- reason` the list stops before. Case-insensitive.
///
/// A directive is what a comment says first: only comment punctuation and whitespace may
/// precede it, which keeps a comment about the mechanism from acting as one. The leading
/// class is an allowlist, since a backtick or a quote is what a prose mention puts in front
/// of the token. Multi-line, so a block comment carries a directive on any of its lines.
static DIRECTIVE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?mi)^[\s#/*;=!<>-]*deadhead-ignore(-file)?\b(?:\s*:\s*([\w,\s]+))?")
        .expect("the directive pattern is valid")
});

static SEPARATOR: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"[,\s]+").expect("the separator pattern is valid"));

/// The 1-based source line of `node`'s first character.
pub fn line_of(flat: &FlatTree, node: NodeId) -> usize {
    flat.start_point(node).row + 1
}

/// The 1-based source line of `node`'s last character. A grammar whose comment node takes
/// in its newline ends it at column 0 of the next line, which holds none of it.
fn last_line_of(flat: &FlatTree, node: NodeId) -> usize {
    let end = flat.end_point(node);
    if end.column == 0 && end.row > flat.start_point(node).row {
        end.row
    } else {
        end.row + 1
    }
}

/// Parses a directive's metric list into the names `valid` holds. Names separate on commas
/// or whitespace, so a recognised metric still applies when stray words trail it; each
/// unknown name is returned as a warning at `file:line`.
pub fn parse_metrics(
    list: &str,
    valid: &[&str],
    file: &str,
    line: usize,
) -> (BTreeSet<String>, Vec<UnknownMetric>) {
    let mut metrics = BTreeSet::new();
    let mut warnings = Vec::new();
    for token in SEPARATOR.split(list).filter(|t| !t.is_empty()) {
        if valid.contains(&token) {
            metrics.insert(token.to_owned());
        } else {
            warnings.push(UnknownMetric {
                file: file.to_owned(),
                line,
                token: token.to_owned(),
            });
        }
    }
    (metrics, warnings)
}

/// Every `deadhead-ignore` directive in the file's comments, in source order. Named metrics
/// are validated against the active `rules`, the relational metrics and the scripted corpus
/// passes `passes`; an unknown name is dropped and reported in the warnings.
pub fn suppressions(
    view: &FileView<'_>,
    file: &str,
    rules: &[Arc<dyn Rule>],
    passes: &[String],
) -> Suppressions {
    let mut valid = metric_names(rules);
    valid.extend(passes.iter().map(String::as_str));
    let mut out = Suppressions::default();
    for &comment in view.index[ConceptName::Comment].nodes() {
        let line = line_of(view.flat, comment);
        let last = last_line_of(view.flat, comment);
        for m in DIRECTIVE.captures_iter(view.flat.text(comment, view.source)) {
            let scope = if m.get(1).is_some() {
                DirectiveScope::File
            } else {
                DirectiveScope::Comment { first: line, last }
            };
            let metrics = m.get(2).map(|list| {
                let (metrics, warnings) = parse_metrics(list.as_str(), &valid, file, line);
                out.warnings.extend(warnings);
                metrics
            });
            out.directives.push(Directive { scope, metrics });
        }
    }
    out
}

/// A directive accepting `metric`, written as a line comment opening with `line_comment`,
/// such as `// deadhead-ignore: duplicate`; the bare directive when the language declares no
/// line comment.
pub fn directive_example(metric: &str, line_comment: Option<&str>) -> String {
    match line_comment {
        Some(token) => format!("{token} deadhead-ignore: {metric}"),
        None => format!("deadhead-ignore: {metric}"),
    }
}

/// Where a directive has to sit to accept a finding that names several sites.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SiteRule {
    /// The first site, the one the pass anchors the finding on.
    First,
    /// Any one site: the finding is one structure, and which sites it lists moves with
    /// edits elsewhere in it.
    Any,
    /// Every site: each is a separate copy, so a directive accepts the copies present when
    /// it was written and a copy added later reports.
    Every,
}

/// The [`SiteRule`] a `metric` finding with several sites is accepted by.
pub fn site_rule(metric: &str) -> SiteRule {
    match metric {
        relational::DEPENDENCY_CYCLE | relational::REIMPLEMENTATION => SiteRule::Any,
        relational::DUPLICATE | relational::NEAR_DUPLICATE => SiteRule::Every,
        _ => SiteRule::First,
    }
}

/// One clause stating where a directive accepting a `metric` finding with several sites
/// goes, as the agent hooks and `explain` word it.
pub fn site_rule_note(metric: &str) -> String {
    match site_rule(metric) {
        SiteRule::First => format!("a directive at its first site accepts a {metric} finding"),
        SiteRule::Any => {
            format!("a directive at any one of its sites accepts a {metric} finding")
        }
        SiteRule::Every => format!(
            "only a directive at every one of its sites accepts a {metric} finding, so a copy \
             added later reports again"
        ),
    }
}

/// Whether a finding needing a directive at every site is accepted, given which of
/// `sites` carry one. A partly accepted finding stays reported and marks the sites that
/// carry one, so the report can name the rest.
pub(crate) fn accept_every(sites: &mut [Location], accepted: &[bool]) -> bool {
    if accepted.iter().all(|&a| a) {
        return true;
    }
    if accepted.iter().any(|&a| a) {
        for (site, &a) in sites.iter_mut().zip(accepted) {
            site.accepted = a;
        }
    }
    false
}

/// Whether a directive accepts `metric` at `line`: file scope, a line of its comment, or the
/// line directly below the comment, with a metric set that is `None` or names `metric`.
pub fn is_suppressed(directives: &[Directive], line: usize, metric: &str) -> bool {
    directives.iter().any(|d| {
        let covers = match d.scope {
            DirectiveScope::File => true,
            DirectiveScope::Comment { first, last } => (first..=last + 1).contains(&line),
        };
        covers && d.metrics.as_ref().is_none_or(|m| m.contains(metric))
    })
}
