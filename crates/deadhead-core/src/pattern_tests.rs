//! Testing a rule against fixtures.
//!
//! Everything else in the pattern layer catches a rule that is malformed: tree-sitter a
//! node type the grammar lacks, the predicate registry a predicate it does not know, the
//! declared-rule check a typo'd capture, and the zero-match report a rule that never
//! fires. None of them catches a rule that fires on the wrong thing.
//!
//! A fixture pins both directions. A line marked `deadhead-expect: <rule>` must be reported
//! by that rule; a line not marked must not be. Checking for false positives is the point:
//! asserting only that a rule matched something would pass for a rule matching everything.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;

use crate::analyze::{AnalyzeError, compile, declined_patterns};
use crate::config::{Config, resolve_profiles};
use crate::corpus::slash_separated;
use crate::digest::{CompiledLanguage, ScanRules, digest_file};
use crate::flat_tree::FlatTree;
use crate::patterns::{PatternCx, build_pattern_queries};
use crate::predicates::PredicateRegistry;
use crate::profile::{GrammarSource, LanguageProfile};
use crate::query_index::{ConceptName, QueryIndex};
use crate::scripts::SkippedScript;
use crate::suppress::line_of;

/// An expectation marker in a fixture comment, `deadhead-expect: rule[, rule]`. The same
/// shape as a `deadhead-ignore` directive pointed the other way, and read from the start of a
/// comment for the same reason: a fixture that explains what it marks names its own rules
/// in prose, and prose is not a marker.
static EXPECT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^[\s#/*;=!<>-]*deadhead-expect\b(?:\s*:\s*([\w,\s]+))?")
        .expect("the expectation pattern is valid")
});

static SEPARATOR: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"[,\s]+").expect("the separator pattern is valid"));

/// Which way a fixture and a rule disagree.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum FailureKind {
    /// A marked line the rule did not report.
    Missed,
    /// An unmarked line the rule reported.
    Unexpected,
}

/// One disagreement between a fixture and what a rule did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PatternTestFailure {
    pub file: PathBuf,
    pub line: usize,
    pub rule: String,
    pub kind: FailureKind,
}

impl fmt::Display for PatternTestFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let what = match self.kind {
            FailureKind::Missed => "expected but not matched",
            FailureKind::Unexpected => "matched but not expected",
        };
        write!(
            f,
            "{}:{}  {}  {what}",
            self.file.display(),
            self.line,
            self.rule
        )
    }
}

/// What testing the pattern rules found: each disagreement between a fixture and its rule,
/// and the rules left untested because a predicate their query calls was declined, each
/// with the predicate's script and why.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PatternTests {
    pub failures: Vec<PatternTestFailure>,
    pub skipped: Vec<SkippedScript>,
}

/// Runs every declared pattern rule against the fixtures in its pattern directories and
/// reports where a fixture and the rule disagree, fixture by fixture in directory order.
///
/// Fixtures live in a `tests/` folder beside the queries, one file per language named
/// `<language>.<extension>`, and mark the lines a rule must match with a
/// `deadhead-expect: <rule>` comment. A marker sits on the line it describes. A marked line
/// the rule did not match is a miss; an unmarked line it did match is a false positive.
/// Both fail.
///
/// What a fixture pins is what the query matched, for either kind of rule. A scalar rule's
/// band and percentile are deadhead's own scoring and are tested elsewhere, so a scalar
/// fixture marks the lines its occurrences sit on as a flag fixture does.
///
/// A rule with no fixture is not a failure. Requiring one would be friction on writing a
/// two-line house rule, and the zero-match report already catches the rule that never
/// fires. A rule whose query calls a predicate `registry` declined is not tested in any
/// fixture, as a scan leaves it out of every file, and is listed instead.
pub fn check_patterns(
    config: &Config,
    dirs: &[PathBuf],
    grammars: &impl GrammarSource,
    registry: &PredicateRegistry,
) -> Result<PatternTests, AnalyzeError> {
    if config.patterns().is_empty() {
        return Ok(PatternTests::default());
    }
    let profiles = resolve_profiles(config, grammars)?;
    let mut compiled = Vec::new();
    for dir in dirs {
        for (path, profile) in fixtures(&dir.join("tests"), &profiles)? {
            let queries = build_pattern_queries(
                profile,
                dirs,
                PatternCx {
                    specs: config.patterns(),
                    registry,
                },
            )?;
            if !queries.is_empty() {
                compiled.push((path, compile(profile)?.with_patterns(queries)));
            }
        }
    }
    let languages: Vec<&CompiledLanguage> = compiled.iter().map(|(_, l)| l).collect();
    let skipped = declined_patterns(languages, registry);
    let mut failures = Vec::new();
    for (path, language) in &compiled {
        let bytes = fs::read(path).map_err(|error| AnalyzeError::Read {
            path: path.clone(),
            error,
        })?;
        let digest = digest_file(language, ScanRules::default(), path, &bytes)?;
        failures.extend(
            check_fixture(path, digest.tree(), digest.index(), digest.source())
                .into_iter()
                .filter(|f| skipped.iter().all(|s| s.rule != f.rule)),
        );
    }
    Ok(PatternTests { failures, skipped })
}

/// The fixtures in `dir`, sorted by path, each with the language it is written in: a file
/// whose extension names a language and whose stem is that language's name.
fn fixtures<'p>(
    dir: &Path,
    profiles: &'p impl GrammarSource,
) -> Result<Vec<(PathBuf, &'p LanguageProfile)>, AnalyzeError> {
    if !dir.is_dir() {
        return Ok(Vec::new());
    }
    let read_err = |error| AnalyzeError::Read {
        path: dir.to_owned(),
        error,
    };
    let mut paths = Vec::new();
    for entry in fs::read_dir(dir).map_err(read_err)? {
        let path = entry.map_err(read_err)?.path();
        if path.is_file() {
            paths.push(slash_separated(&path));
        }
    }
    paths.sort();
    Ok(paths
        .into_iter()
        .filter_map(|path| {
            let profile = profiles.for_path(&path)?;
            let stem = path.file_stem()?.to_str()?;
            (stem == profile.name).then_some((path, profile))
        })
        .collect())
}

/// Compares one digested fixture against every rule that had a query for its language.
fn check_fixture(
    path: &Path,
    tree: &FlatTree,
    index: &QueryIndex,
    source: &str,
) -> Vec<PatternTestFailure> {
    let expected = expectations(tree, index, source);
    let mut out = Vec::new();
    for rule in index.patterns().rules() {
        let actual: BTreeSet<usize> = index
            .patterns()
            .hits(rule)
            .into_iter()
            .map(|n| line_of(tree, n))
            .collect();
        let want: BTreeSet<usize> = expected
            .iter()
            .filter(|(_, rules)| rules.contains(rule))
            .map(|(&line, _)| line)
            .collect();
        let failure = |line: usize, kind| PatternTestFailure {
            file: path.to_owned(),
            line,
            rule: rule.to_owned(),
            kind,
        };
        out.extend(
            want.difference(&actual)
                .map(|&l| failure(l, FailureKind::Missed)),
        );
        out.extend(
            actual
                .difference(&want)
                .map(|&l| failure(l, FailureKind::Unexpected)),
        );
    }
    out
}

/// The rules each fixture line expects, read off the comment nodes rather than the raw
/// text, so a marker inside a string literal is not mistaken for one. A marker covers the
/// line its comment starts on.
fn expectations(
    tree: &FlatTree,
    index: &QueryIndex,
    source: &str,
) -> BTreeMap<usize, BTreeSet<String>> {
    let mut out: BTreeMap<usize, BTreeSet<String>> = BTreeMap::new();
    for &comment in index[ConceptName::Comment].nodes() {
        let Some(m) = EXPECT.captures(tree.text(comment, source)) else {
            continue;
        };
        let names: Vec<String> = m.get(1).map_or_default(|listed| {
            SEPARATOR
                .split(listed.as_str())
                .filter(|t| !t.is_empty())
                .map(str::to_owned)
                .collect()
        });
        out.entry(line_of(tree, comment)).or_default().extend(names);
    }
    out
}
