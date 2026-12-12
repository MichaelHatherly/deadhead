//! User-authored lint rules as a second query family. A rule is declared once in
//! `.deadhead.toml`, language-independently, and realised per language by a
//! `<lang>.patterns.scm` query. The declaration carries what the finding says and how loud
//! it is; the query carries the shape, written against concrete node types on purpose,
//! since being language-specific is the point. The concept query and a pattern query never
//! merge, so metric code never learns a node type.
//!
//! A pattern query's captures name rules, with two conventions on top:
//!
//! - `@rule.not` subtracts its matches from `@rule`, by node identity;
//! - `@_name` is a helper a predicate needed something to reference, never a rule.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock};

use regex::Regex;
use serde::{Deserialize, Serialize};
use tree_sitter::{
    CaptureQuantifier, Language, Query, QueryCursor, QueryError, QueryErrorKind, QueryMatch,
    StreamingIterator,
};

use crate::config::{BandPair, Config, ConfigError, ConfigSources, repo_config_dir};
use crate::flat_tree::{FlatTree, NodeId, ParsedFile};
use crate::fragments::{
    ExpandedQuery, check_fragment_names, collect_fragments, expand_fragments, line_at_offset,
};
use crate::predicates::{
    FileRun, PredicateError, PredicateRegistry, TreePredicates, compile_query, next_run,
};
use crate::profile::LanguageProfile;
use crate::query_index::{QueryIndex, Unit};
use crate::report::Band;
use crate::rules::{Measure, Rule, RuleCx, RuleError, RuleKind, UnitScope};
use crate::units::FileView;

/// What a pattern rule reports: presence, or a per-unit count of its matches scored
/// against `band` as a built-in scalar is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum PatternKind {
    Flag,
    Scalar { band: (usize, usize) },
}

/// One `[patterns.<name>]` declaration. `severity` defaults to `Warn`, which keeps a new
/// rule out of the error floor until the project promotes it. A `guard` rule is one whose
/// silence is the result it was written for, so matching nothing is not reported.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct PatternSpec {
    pub name: String,
    pub message: String,
    pub severity: Band,
    pub kind: PatternKind,
    pub guard: bool,
    pub scope: UnitScope,
}

// --- where the queries live ---------------------------------------------------------

/// The repo's pattern directory, under the directory its `.deadhead.toml` is found in.
pub const DEFAULT_PATTERNS_DIR: &str = ".deadhead/patterns";

/// The directories holding `<lang>.patterns.scm`, in cascade order: the user-global one
/// beside `sources.global`, then the repo's, so a rule both define resolves to the repo's.
/// The repo's is the config's `patterns_dir` when it sets one, else
/// [`DEFAULT_PATTERNS_DIR`] where the repo config is looked for. A directory that does not
/// exist is left out.
pub fn pattern_dirs(
    config: &Config,
    sources: &ConfigSources,
    roots: &[impl AsRef<Path>],
) -> Vec<PathBuf> {
    let global = sources
        .global
        .as_deref()
        .and_then(Path::parent)
        .map(|dir| dir.join("patterns"));
    let repo = match config.patterns_dir() {
        Some(dir) => Some(dir.to_owned()),
        None => repo_config_dir(roots, sources.toplevel.as_deref())
            .map(|dir| dir.join(DEFAULT_PATTERNS_DIR)),
    };
    [global, repo]
        .into_iter()
        .flatten()
        .filter(|d| d.is_dir())
        .collect()
}

// --- compiling a rule query ---------------------------------------------------------

/// The prefix marking a capture as a predicate helper rather than a rule.
const HELPER_PREFIX: char = '_';

/// The suffix marking a capture as subtracting from the rule of the same name.
const NOT_SUFFIX: &str = ".not";

/// A predicate call in query text, `(#name? ...`. Read off the text because a predicate
/// tree-sitter would record without complaint is only found out at match time otherwise.
static PREDICATE_CALL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\(\s*#([\w!?.-]+)").expect("the predicate call pattern compiles")
});

/// What a capture contributes: nothing, or its node to a rule's hits or exclusions, by the
/// rule's index in the query's declared rules.
#[derive(Clone, Copy, Debug)]
enum CaptureRole {
    Helper,
    Hit(usize),
    Excluded(usize),
}

/// The rule a capture name belongs to and whether it subtracts, or `None` for a helper.
fn capture_rule(name: &str) -> Option<(&str, bool)> {
    if name.starts_with(HELPER_PREFIX) {
        return None;
    }
    Some(match name.strip_suffix(NOT_SUFFIX) {
        Some(rule) => (rule, true),
        None => (name, false),
    })
}

/// One compiled `<lang>.patterns.scm`: the query, its predicates, what each capture
/// contributes, the rules it declares, and the rules a higher-priority location already
/// declares, whose captures here are dropped.
#[derive(Debug)]
pub struct PatternQuery {
    query: Query,
    predicates: TreePredicates,
    roles: Vec<CaptureRole>,
    rules: Vec<String>,
    shadowed: BTreeSet<String>,
    /// The rules a pattern calling a declined predicate reports, each with the predicate.
    declined: BTreeMap<String, String>,
    /// The hash of the query's text, what a digest's key reads.
    text: blake3::Hash,
}

impl PatternQuery {
    pub fn text_hash(&self) -> blake3::Hash {
        self.text
    }

    /// Every rule the query declares, helpers and `.not` suffixes folded away, sorted.
    /// Read off the compiled query, so a rule that matches nothing in a given file is still
    /// known to be declared there.
    pub fn declared_rules(&self) -> &[String] {
        &self.rules
    }

    /// Per declared rule, whether this query reports it: not shadowed by a higher-priority
    /// location, and not declined.
    fn live(&self) -> Vec<bool> {
        self.rules
            .iter()
            .map(|r| !self.shadowed.contains(r) && !self.declined.contains_key(r))
            .collect()
    }

    /// The rules this query cannot report, by name, each with the declined predicate one
    /// of its patterns calls. Such a rule is left out of every file the query runs over.
    pub fn declined_rules(&self) -> &BTreeMap<String, String> {
        &self.declined
    }
}

/// What a pattern query compiles against: the `[patterns.<name>]` declarations its
/// captures must name, and the predicates its patterns may call.
#[derive(Clone, Copy)]
pub struct PatternCx<'a> {
    pub specs: &'a [PatternSpec],
    pub registry: &'a PredicateRegistry,
}

/// Compiles one `<lang>.patterns.scm`, reporting a malformed query as a [`ConfigError`]
/// naming `path` and the line, or the fragment an error falls inside.
///
/// Fragments are expanded first. Every predicate the text calls must be one tree-sitter
/// evaluates or `cx.registry` holds: an unknown one would otherwise reject every match, and a
/// rule using it would read as clean code.
pub fn compile_pattern_query(
    language: &Language,
    source: &str,
    path: &Path,
    cx: PatternCx<'_>,
) -> Result<PatternQuery, ConfigError> {
    let PatternCx { specs, registry } = cx;
    check_fragment_names(&collect_fragments(source, path)?, specs, path)?;
    let expanded = expand_fragments(source, path)?;
    check_predicates(expanded.text(), path, registry)?;
    let (query, any_text) =
        compile_query(language, expanded.text()).map_err(|e| query_error(&e, &expanded, path))?;
    let predicates = TreePredicates::new(&query, &any_text, registry)
        .map_err(|e| ConfigError::new(format!("{}: {e}", path.display())))?;
    let mut rules: Vec<String> = query
        .capture_names()
        .iter()
        .filter_map(|n| capture_rule(n))
        .map(|(rule, _)| rule.to_owned())
        .collect();
    rules.sort();
    rules.dedup();
    let declined = declined_rules(&query, &predicates);
    Ok(PatternQuery {
        roles: capture_roles(&query, &rules),
        query,
        predicates,
        rules,
        shadowed: BTreeSet::new(),
        declined,
        text: blake3::hash(source.as_bytes()),
    })
}

/// Every rule a pattern calling a declined predicate captures, with the predicate. A
/// rule's other patterns are left out with it: reporting only the shapes that still run
/// would read as the whole rule finding less.
fn declined_rules(query: &Query, predicates: &TreePredicates) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    for (pattern, predicate) in predicates.declined() {
        let quantifiers = query.capture_quantifiers(pattern);
        for (name, q) in query.capture_names().iter().zip(quantifiers) {
            if *q == CaptureQuantifier::Zero {
                continue;
            }
            if let Some((rule, _)) = capture_rule(name) {
                out.entry(rule.to_owned())
                    .or_insert_with(|| predicate.to_owned());
            }
        }
    }
    out
}

/// A query that failed to compile as a [`ConfigError`] naming where in the source at `path`
/// it failed, through `expanded`'s fragments, and the name it did not know.
fn query_error(e: &QueryError, expanded: &ExpandedQuery, path: &Path) -> ConfigError {
    let site = match e.kind {
        QueryErrorKind::Predicate => {
            format!("line {} of {}: {}", e.row + 1, path.display(), e.message)
        }
        _ => expanded.error_site(e.offset, path),
    };
    let name = e.message.trim_matches('"');
    let unknown = match e.kind {
        QueryErrorKind::NodeType => format!(": the grammar has no node type `{name}`"),
        QueryErrorKind::Field => format!(": the grammar has no field `{name}`"),
        QueryErrorKind::Capture => format!(": the pattern has no capture `@{name}`"),
        _ => String::new(),
    };
    ConfigError::new(format!("{} error at {site}{unknown}", error_kind(&e.kind)))
}

/// What each of `query`'s captures contributes, a rule's index into the sorted `rules`
/// for a hit or an exclusion.
fn capture_roles(query: &Query, rules: &[String]) -> Vec<CaptureRole> {
    query
        .capture_names()
        .iter()
        .map(|n| match capture_rule(n) {
            None => CaptureRole::Helper,
            Some((rule, negated)) => {
                let i = rules
                    .binary_search_by(|r| r.as_str().cmp(rule))
                    .expect("every capture's rule was collected");
                if negated {
                    CaptureRole::Excluded(i)
                } else {
                    CaptureRole::Hit(i)
                }
            }
        })
        .collect()
}

fn error_kind(kind: &QueryErrorKind) -> &'static str {
    match kind {
        QueryErrorKind::Syntax => "syntax",
        QueryErrorKind::NodeType => "node type",
        QueryErrorKind::Field => "field",
        QueryErrorKind::Capture => "capture",
        QueryErrorKind::Predicate => "predicate",
        QueryErrorKind::Structure => "structure",
        QueryErrorKind::Language => "language",
    }
}

/// Rejects a predicate the scan cannot evaluate, naming the alternatives.
fn check_predicates(
    text: &str,
    path: &Path,
    registry: &PredicateRegistry,
) -> Result<(), ConfigError> {
    for caps in PREDICATE_CALL.captures_iter(text) {
        let name = &caps[1];
        if registry.knows(name) {
            continue;
        }
        let at = caps.get(0).expect("group 0 always participates").start();
        return Err(ConfigError::new(format!(
            "unknown predicate `#{name}` at line {} of {}. Available: {}",
            line_at_offset(text, at),
            path.display(),
            registry.names().join(", ")
        )));
    }
    Ok(())
}

/// Rejects a capture naming a rule no `[patterns.<name>]` table declares. Inferring the
/// declaration would turn a typo'd capture into a rule reporting under a name nobody
/// wrote, and a helper that lost its `_` into a rule firing wherever its predicate looked.
pub fn check_declared_rules(
    query: &PatternQuery,
    specs: &[PatternSpec],
    path: &Path,
) -> Result<(), ConfigError> {
    for name in query.query.capture_names() {
        let Some((rule, _)) = capture_rule(name) else {
            continue;
        };
        if specs.iter().all(|s| s.name != rule) {
            return Err(ConfigError::new(format!(
                "capture `@{name}` in {} names no declared rule. Add a `[patterns.{rule}]` \
                 table, or prefix the capture with `_` if it is a predicate helper",
                path.display()
            )));
        }
    }
    Ok(())
}

/// Every pattern query for `profile`'s language, lowest priority first, each carrying the
/// rules a later location declares. Empty when no directory holds a file for the language,
/// which is ordinary: a rule is realised per grammar, and no project writes every grammar.
pub fn build_pattern_queries(
    profile: &LanguageProfile,
    dirs: &[PathBuf],
    cx: PatternCx<'_>,
) -> Result<Vec<PatternQuery>, ConfigError> {
    let mut found = Vec::new();
    for dir in dirs {
        let path = dir.join(format!("{}.patterns.scm", profile.name));
        if !path.is_file() {
            continue;
        }
        let source = fs::read_to_string(&path).map_err(|e| {
            ConfigError::new(format!("cannot read pattern query {}: {e}", path.display()))
        })?;
        let query = compile_pattern_query(&profile.language, &source, &path, cx)?;
        check_declared_rules(&query, cx.specs, &path)?;
        found.push(query);
    }
    // Backwards, so each query learns what the higher-priority locations already claim.
    let mut claimed = BTreeSet::new();
    for query in found.iter_mut().rev() {
        query.shadowed.clone_from(&claimed);
        claimed.extend(query.rules.iter().cloned());
    }
    Ok(found)
}

/// Where a scan reads its pattern rules from: the directories in cascade order, the
/// declarations, and the predicates their queries may call.
#[derive(Clone, Debug)]
pub struct PatternSource {
    pub dirs: Vec<PathBuf>,
    pub specs: Vec<PatternSpec>,
    pub registry: Arc<PredicateRegistry>,
}

impl PatternSource {
    /// `profile`'s pattern queries; none when no rule is declared, so a scan of a project
    /// with no pattern rules pays nothing for them.
    pub fn queries_for(&self, profile: &LanguageProfile) -> Result<Vec<PatternQuery>, ConfigError> {
        if self.specs.is_empty() {
            return Ok(Vec::new());
        }
        let cx = PatternCx {
            specs: &self.specs,
            registry: &self.registry,
        };
        build_pattern_queries(profile, &self.dirs, cx)
    }
}

// --- bucketing a rule's matches -----------------------------------------------------

/// One rule's captures in one file: what its query matched, and what its `.not` patterns
/// cancelled. Both sorted, each node once.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PatternBucket {
    hits: Vec<NodeId>,
    excluded: Vec<NodeId>,
}

impl PatternBucket {
    /// The nodes the rule reports: its hits less its exclusions, in pre-order.
    pub fn reported(&self) -> impl Iterator<Item = NodeId> + '_ {
        self.hits
            .iter()
            .copied()
            .filter(|n| self.excluded.binary_search(n).is_err())
    }

    fn reports(&self, n: NodeId) -> bool {
        self.hits.binary_search(&n).is_ok() && self.excluded.binary_search(&n).is_err()
    }
}

/// Every pattern rule's captures in one file, by rule name. A rule with a query for the
/// file's language has a bucket even when it matched nothing, which is what tells a rule
/// that ran and found nothing from one that never ran.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PatternIndex {
    buckets: BTreeMap<String, PatternBucket>,
}

impl PatternIndex {
    /// The nodes rule `rule` reports in this file, in pre-order. Empty when the rule has no
    /// query for the language.
    pub fn hits(&self, rule: &str) -> Vec<NodeId> {
        self.buckets
            .get(rule)
            .map_or_default(|b| b.reported().collect())
    }

    pub fn bucket(&self, rule: &str) -> Option<&PatternBucket> {
        self.buckets.get(rule)
    }

    /// The rules that had a query to run against this file.
    pub fn rules(&self) -> impl Iterator<Item = &str> {
        self.buckets.keys().map(String::as_str)
    }

    /// Whether `rule`'s query matched anything here, before its exclusions.
    pub fn matched(&self, rule: &str) -> bool {
        self.buckets.get(rule).is_some_and(|b| !b.hits.is_empty())
    }
}

/// Runs every query over `file` and buckets each capture by rule, skipping the rules a
/// higher-priority location declares and those a declined predicate leaves out. Several
/// patterns sharing a capture name accumulate into one bucket, which is how one rule
/// carries several shapes. `index` is the file's concept index, which a predicate may read;
/// a predicate that fails fails the indexing.
pub fn index_patterns(
    file: ParsedFile<'_>,
    index: Option<&QueryIndex>,
    queries: &[PatternQuery],
) -> Result<PatternIndex, PredicateError> {
    let ParsedFile { tree, flat, source } = file;
    let mut buckets: BTreeMap<String, PatternBucket> = BTreeMap::new();
    let mut cursor = QueryCursor::new();
    let file = index.map(|index| FileRun {
        index,
        run: next_run(),
    });
    for pq in queries {
        let live = pq.live();
        let mut local = vec![PatternBucket::default(); pq.rules.len()];
        let mut matches = cursor.matches(&pq.query, tree.root_node(), source.as_bytes());
        while let Some(m) = matches.next() {
            if pq.predicates.holds(m, flat, source, file)? {
                pq.bucket_captures(m, &live, flat, &mut local);
            }
        }
        for ((rule, bucket), live) in pq.rules.iter().zip(local).zip(live) {
            if live {
                let into = buckets.entry(rule.clone()).or_default();
                into.hits.extend(bucket.hits);
                into.excluded.extend(bucket.excluded);
            }
        }
    }
    for bucket in buckets.values_mut() {
        for nodes in [&mut bucket.hits, &mut bucket.excluded] {
            nodes.sort_unstable();
            nodes.dedup();
        }
    }
    Ok(PatternIndex { buckets })
}

impl PatternQuery {
    /// Files each of a match's captures into `local`, the bucket of the rule it names, as a
    /// hit or an exclusion. Helper captures and rules `live` leaves out file nothing.
    fn bucket_captures(
        &self,
        m: &QueryMatch<'_, '_>,
        live: &[bool],
        flat: &FlatTree,
        local: &mut [PatternBucket],
    ) {
        for cap in m.captures() {
            let (rule, excluded) = match self.roles[cap.index as usize] {
                CaptureRole::Helper => continue,
                CaptureRole::Hit(r) => (r, false),
                CaptureRole::Excluded(r) => (r, true),
            };
            if !live[rule] {
                continue;
            }
            let bucket = &mut local[rule];
            let nodes = if excluded {
                &mut bucket.excluded
            } else {
                &mut bucket.hits
            };
            nodes.push(flat.id_of(cap.node));
        }
    }
}

// --- from a declaration to a rule ---------------------------------------------------

/// How many times rule `rule` matched inside `unit`, not counting nested callables, so a
/// closure's matches stay off the enclosing function as every built-in scalar's do.
pub fn pattern_count(view: &FileView<'_>, unit: &Unit, rule: &str) -> usize {
    let Some(bucket) = view.index.patterns().bucket(rule) else {
        return 0;
    };
    view.unit_own_nodes(unit)
        .filter(|&n| bucket.reports(n))
        .count()
}

/// The [`Rule`] one [`PatternSpec`] declares. A flag reports each node it matched at the
/// spec's severity; a scalar counts its matches per unit, scored against its band and the
/// corpus percentile as a built-in scalar is. Suppression, diff scoping, the gate and the
/// ratchet then need nothing further.
#[derive(Clone, Debug)]
pub struct PatternRule {
    name: String,
    kind: RuleKind,
    scope: UnitScope,
}

impl PatternRule {
    pub fn new(spec: &PatternSpec) -> Self {
        Self {
            name: spec.name.clone(),
            kind: match spec.kind {
                PatternKind::Flag => RuleKind::Flag {
                    severity: spec.severity,
                },
                PatternKind::Scalar { band } => RuleKind::Scalar { band },
            },
            scope: spec.scope,
        }
    }

    /// This rule with its band replaced, when it is a scalar.
    #[must_use]
    pub fn with_band(mut self, band: BandPair) -> Self {
        if let RuleKind::Scalar { .. } = self.kind {
            self.kind = RuleKind::Scalar { band };
        }
        self
    }
}

impl Rule for PatternRule {
    fn name(&self) -> &str {
        &self.name
    }

    fn kind(&self) -> RuleKind {
        self.kind
    }

    fn scope(&self) -> UnitScope {
        self.scope
    }

    fn measure(&self, cx: &RuleCx<'_>) -> Result<Measure, RuleError> {
        let view = cx.view();
        Ok(match self.kind {
            RuleKind::Flag { .. } => Measure::Hits(view.index.patterns().hits(&self.name)),
            RuleKind::Scalar { .. } => Measure::Units(
                view.units()
                    .iter()
                    .map(|u| {
                        if self.scope == UnitScope::Any || view.is_callable(u) {
                            pattern_count(view, u, &self.name)
                        } else {
                            0
                        }
                    })
                    .collect(),
            ),
        })
    }
}

// --- rules that matched nothing -----------------------------------------------------

/// The declared rules that matched nothing anywhere in the corpus, sorted by name.
///
/// A query that compiles and names a shape the code never holds reads as clean code; this
/// is the only place that notices. A rule is reported only where the corpus holds a file
/// its query ran against, and never when it declares `guard = true`: a guard's silence is
/// the result it was written for, and nothing in a query tells that apart from a broken
/// one, so the declaration does.
pub fn unmatched_patterns<'a>(
    indices: impl IntoIterator<Item = &'a PatternIndex>,
    specs: &[PatternSpec],
) -> Vec<String> {
    if specs.is_empty() {
        return Vec::new();
    }
    let mut reachable = BTreeSet::new();
    let mut matched = BTreeSet::new();
    for index in indices {
        for rule in index.rules() {
            reachable.insert(rule);
            if index.matched(rule) {
                matched.insert(rule);
            }
        }
    }
    let mut out: Vec<String> = specs
        .iter()
        .filter(|s| {
            !s.guard && reachable.contains(s.name.as_str()) && !matched.contains(s.name.as_str())
        })
        .map(|s| s.name.clone())
        .collect();
    out.sort();
    out
}
