//! The analysis entry point: resolve the config, collect and digest the corpus, build the
//! baseline, score every file against it, run the corpus passes, and scope the result to a
//! diff when the request names a base. The passes read `CorpusCx` from `corpus_cx` and the
//! diff scope lives in `scope`; this module holds the request, the preparation and the pass
//! registry.
//!
//! Every fan-out collects into a vector in corpus order and the findings sort canonically,
//! so the output is byte-identical at any thread count.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use rayon::prelude::*;
use tracing::info_span;

use crate::back_edge::BackEdge;
use crate::baseline::{Baseline, BaselinePartial, Ranking, WithheldRank};
use crate::clones::{ExactClones, NearClones, covered_clones};
use crate::cohesion::LowCohesion;
use crate::config::{
    Config, ConfigError, ConfigSources, ConfigWarning, IgnoredConfig, LanguageBands,
    OPT_IN_RELATIONAL, Overrides, discover_config, resolve_profiles, resolve_rules,
};
use crate::corpus::{Corpus, CorpusError, CorpusWalk};
use crate::corpus_cx::{CorpusCache, CorpusCx, CorpusPass};
use crate::dependency_cycle::DependencyCycle;
use crate::diff::{Repository, RepositoryError};
use crate::digest::{
    CompiledLanguage, DigestError, DigestKey, FileDigest, QueryCache, ScanRules, StoredSource,
    digest_file, digest_key,
};
use crate::digest_cache::DigestCache;
use crate::distant_definition::DistantDefinition;
use crate::divisible_package::DivisiblePackage;
use crate::generated::SkippedFile;
use crate::hub::Hub;
use crate::ignore::{IgnoreError, IgnoreSet};
use crate::incoherent_package::IncoherentPackage;
use crate::libraries::{
    EmptyLibrary, LibraryDuplicates, LibraryIndices, LibraryNearDuplicates, ScannedCorpus,
    reference_indices,
};
use crate::metrics::{UNUSED_PARAMETER, unjudged_parameter_list};
use crate::naturalness::Unnatural;
use crate::patterns::{PatternQuery, PatternSource, PatternSpec, pattern_dirs, unmatched_patterns};
use crate::placement::Misplaced;
use crate::predicates::PredicateRegistry;
use crate::profile::{GrammarSource, LanguageProfile, path_extension};
use crate::query_index::QueryIndexError;
use crate::reference_cache::ReferenceCache;
use crate::reimplementation::Reimplementations;
use crate::report::{Finding, Findings, Location, Scan, findings_for};
use crate::rules::{Rule, RuleError, RuleSet};
use crate::scattered::Scattered;
use crate::scope::{Scope, scope_clusters};
use crate::scripts::{
    ScriptHost, ScriptNote, ScriptNoteKind, ScriptRules, ScriptedPass, pass_names, script_passes,
    script_predicates, script_rules,
};
use crate::split_audience::SplitAudience;
use crate::suppress::UnknownMetric;
use crate::unreferenced::Unreferenced;

/// Where a scan's config comes from.
#[derive(Clone, Debug)]
#[allow(
    clippy::large_enum_variant,
    reason = "one value per scan, never stored in bulk"
)]
pub enum ConfigChoice {
    /// A resolved config, used as given.
    Given(Config),
    /// The cascade read from these files. A `toplevel` left `None` is the request's
    /// repository's, or with none the first root's directory.
    Discover(ConfigSources),
}

/// One scan: the roots to read, the config and the explicit settings over it, and
/// optionally a git `base` that scopes the findings to the lines changed since it.
#[derive(Clone)]
pub struct AnalyzeRequest<'a> {
    pub roots: Vec<PathBuf>,
    /// A revision; only units and flags on lines changed since it are reported, scored
    /// against the whole corpus. Needs `repository`.
    pub base: Option<String>,
    pub config: ConfigChoice,
    pub overrides: Overrides,
    /// The active rules; `None` is the config's resolution of the built-in and optional
    /// rules and its scripts.
    pub rules: Option<RuleSet>,
    /// A language forced on every file, by name.
    pub language: Option<String>,
    pub repository: Option<&'a dyn Repository>,
    /// What runs the config's scripted rules and corpus passes. A config declaring one fails
    /// the scan without it.
    pub scripts: Option<&'a dyn ScriptHost>,
    /// Worker threads; `None` uses the current rayon pool.
    pub threads: Option<usize>,
    /// Where library indices are cached between scans.
    pub reference_cache: ReferenceCache,
    /// Where file digests are cached between scans; `None` digests every file afresh.
    pub digest_cache: Option<&'a DigestCache>,
    /// The roots are a checkout written for this scan alone, a base revision's. The cache
    /// keys a file's generated-marker verdict by its metadata, which no later walk sees
    /// again, so the walk caches none for them; digests, keyed by content, still are.
    pub checkout: bool,
    /// The general predicates pattern-rule queries may call.
    pub predicates: Arc<PredicateRegistry>,
    /// The directories pattern-rule queries are read from, in cascade order; `None` finds
    /// them beside the config files the scan reads.
    pub pattern_dirs: Option<Vec<PathBuf>>,
}

impl AnalyzeRequest<'_> {
    /// A request over `roots` that discovers its config from the usual places and sets
    /// nothing else.
    pub fn new(roots: Vec<PathBuf>) -> Self {
        Self {
            roots,
            base: None,
            config: ConfigChoice::Discover(ConfigSources::new(None)),
            overrides: Overrides::default(),
            rules: None,
            language: None,
            repository: None,
            scripts: None,
            threads: None,
            reference_cache: ReferenceCache::Default,
            digest_cache: None,
            checkout: false,
            predicates: PredicateRegistry::builtin(),
            pattern_dirs: None,
        }
    }
}

/// Something a scan noticed that does not stop it.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum AnalyzeWarning {
    Config(ConfigWarning),
    UnknownMetric(UnknownMetric),
    SkippedScript(ScriptNote),
    OptedInScript(ScriptNote),
    EmptyLibrary(EmptyLibrary),
    IgnoredConfig(IgnoredConfig),
}

impl fmt::Display for AnalyzeWarning {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Config(w) => w.fmt(f),
            Self::UnknownMetric(w) => w.fmt(f),
            Self::SkippedScript(s) | Self::OptedInScript(s) => s.fmt(f),
            Self::EmptyLibrary(l) => l.fmt(f),
            Self::IgnoredConfig(c) => c.fmt(f),
        }
    }
}

/// A scan's result: its findings, the warnings it raised, the files it left out because no
/// grammar deadhead ships can parse them, and the per-unit metrics and corpus passes whose rank
/// it withheld as too thin, tied or crowded, which say why such a reading carries no
/// percentile. `covered` holds the
/// exact clones the scan does not report because a larger clone or a near pair around them
/// does, which the gate's ratchet reads at its base revision.
#[derive(Clone, Debug, Default)]
pub struct Analysis {
    pub findings: Findings,
    pub warnings: Vec<AnalyzeWarning>,
    pub skipped: Vec<PathBuf>,
    pub withheld: Vec<WithheldRank>,
    pub covered: Vec<Finding>,
}

impl Analysis {
    /// The skipped files grouped by extension, lowercase and without the dot, in extension
    /// order, so a warning names each extension once.
    pub fn skipped_by_extension(&self) -> BTreeMap<String, Vec<&Path>> {
        let mut grouped: BTreeMap<String, Vec<&Path>> = BTreeMap::new();
        for path in &self.skipped {
            let ext = path_extension(path).unwrap_or_default();
            grouped.entry(ext).or_default().push(path);
        }
        grouped
    }
}

/// Why a scan cannot run.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum AnalyzeError {
    #[error(transparent)]
    Config(#[from] ConfigError),
    #[error(transparent)]
    Ignore(#[from] IgnoreError),
    #[error(transparent)]
    Corpus(#[from] CorpusError),
    #[error("unknown language `{0}`")]
    UnknownLanguage(String),
    /// The causes of `Query` and `Read` are part of their messages, so they are not also
    /// chained as sources.
    #[error("the {language} query does not compile: {error}")]
    Query {
        language: String,
        error: QueryIndexError,
    },
    #[error("{}: {error}", path.display())]
    Read { path: PathBuf, error: io::Error },
    #[error(transparent)]
    Digest(#[from] DigestError),
    /// A scripted rule could not be loaded.
    #[error(transparent)]
    Rule(#[from] RuleError),
    #[error(transparent)]
    Repository(#[from] RepositoryError),
    /// A git option was given with no repository to answer it.
    #[error("`{0}` needs a git repository")]
    NoRepository(&'static str),
    #[error("cannot start the thread pool: {0}")]
    Threads(#[from] rayon::ThreadPoolBuildError),
}

/// The corpus passes in report order, each under the name its timing span carries.
static CORPUS_PASSES: [(&str, &dyn CorpusPass); 17] = [
    ("duplicate", &ExactClones),
    ("near_duplicate", &NearClones),
    ("reimplementation", &Reimplementations),
    ("library_duplicate", &LibraryDuplicates),
    ("library_near_duplicate", &LibraryNearDuplicates),
    ("unnatural", &Unnatural),
    ("low_cohesion", &LowCohesion),
    ("misplaced", &Misplaced),
    ("distant_definition", &DistantDefinition),
    ("scattered", &Scattered),
    ("unreferenced", &Unreferenced),
    ("split_audience", &SplitAudience),
    ("incoherent_package", &IncoherentPackage),
    ("divisible_package", &DivisiblePackage),
    ("back_edge", &BackEdge),
    ("dependency_cycle", &DependencyCycle),
    ("hub", &Hub),
];

/// Analyzes the files under `request.roots`. Every unit gets the active scalar rules and
/// every file the flag rules, each scalar scored against its absolute band and against
/// the corpus's own distribution, built from every file the scan reads. Inline
/// `deadhead-ignore` directives mark the findings they accept.
///
/// With `request.base`, only units and flags on lines changed since that revision are
/// reported, still scored against the whole corpus.
pub fn analyze(
    request: &AnalyzeRequest<'_>,
    grammars: &(impl GrammarSource + Sync),
) -> Result<Analysis, AnalyzeError> {
    in_pool(request.threads, || run(request, grammars))
}

/// `f` run on a pool of `threads` workers, or on the current pool when `None`.
pub(crate) fn in_pool<T: Send>(
    threads: Option<usize>,
    f: impl FnOnce() -> Result<T, AnalyzeError> + Send,
) -> Result<T, AnalyzeError> {
    match threads {
        Some(n) => rayon::ThreadPoolBuilder::new()
            .num_threads(n)
            .build()?
            .install(f),
        None => f(),
    }
}

/// A request resolved up to reading its files: the config, the active rules and scripted
/// passes, and the collected corpus with each file's compiled language. [`analyze`] digests
/// every file against it; a warm caller resolves one per update and keeps each digest whose
/// [`Self::key`] still matches.
pub struct PreparedScan {
    pub(crate) config: Config,
    pub(crate) rules: RuleSet,
    /// The scripted corpus passes the host loaded, and every scripted pass's name, which a
    /// directive may name.
    passes: Vec<ScriptedPass>,
    pass_names: Vec<String>,
    /// The pattern rules a declined predicate left out of the scan.
    declined_patterns: BTreeSet<String>,
    /// The scripts the host declined, and those it ran untrusted on the run's say-so.
    skipped_scripts: Vec<ScriptNote>,
    opted_in_scripts: Vec<ScriptNote>,
    /// Config and script warnings; each digest adds its own directive warnings.
    warnings: Vec<AnalyzeWarning>,
    /// Every collected file, those no shipped grammar parses, and those the walk left out as
    /// generated, vendored or too large.
    paths: Vec<PathBuf>,
    skipped: Vec<PathBuf>,
    skipped_files: Vec<SkippedFile>,
    languages: Vec<CompiledLanguage>,
    /// The files to digest, in corpus order.
    entries: Vec<Entry>,
}

/// What the corpus stages read of a scan besides its digests and the request. Two scans with
/// equal inputs over the same digests in the same order score the same, unless the stages
/// also read outside the corpus: a configured library is read from disk, and a `base` ref
/// from git.
#[derive(Clone, Debug, PartialEq)]
pub struct ScanInputs {
    fingerprint: u64,
    paths: Vec<PathBuf>,
    skipped: Vec<PathBuf>,
    skipped_files: Vec<SkippedFile>,
    warnings: Vec<AnalyzeWarning>,
    skipped_scripts: Vec<ScriptNote>,
    opted_in_scripts: Vec<ScriptNote>,
}

impl PreparedScan {
    pub fn config(&self) -> &Config {
        &self.config
    }

    /// What the corpus stages read of this scan besides its digests.
    pub fn inputs(&self) -> ScanInputs {
        ScanInputs {
            fingerprint: self.config.fingerprint(),
            paths: self.paths.clone(),
            skipped: self.skipped.clone(),
            skipped_files: self.skipped_files.clone(),
            warnings: self.warnings.clone(),
            skipped_scripts: self.skipped_scripts.clone(),
            opted_in_scripts: self.opted_in_scripts.clone(),
        }
    }

    /// Whether scoring this scan under `request` reads anything outside its digests and
    /// [`Self::inputs`]: a configured library, or the diff against a `base` ref.
    pub fn reads_outside_corpus(&self, request: &AnalyzeRequest<'_>) -> bool {
        request.base.is_some() || !self.config.libraries().is_empty()
    }

    pub fn rules(&self) -> &[Arc<dyn Rule>] {
        &self.rules
    }

    /// How many files the scan digests.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Keeps only the files at or under one of `scopes`, so a scan prepared over the request's
    /// roots reads part of its corpus with the roots' ignore patterns and attributes.
    pub fn retain_under(&mut self, scopes: &[PathBuf]) {
        let under = |path: &Path| scopes.iter().any(|s| path.starts_with(s));
        self.entries.retain(|(path, _)| under(path));
        self.paths.retain(|path| under(path));
        self.skipped.retain(|path| under(path));
        self.skipped_files.retain(|file| under(&file.path));
    }

    /// The path of the `file`th file to digest, as the scan collected it.
    pub fn path(&self, file: usize) -> &Path {
        &self.entries[file].0
    }

    /// The key a digest of the `file`th file with bytes hashing to `content` carries under
    /// this scan. A digest holding this key reads the same as a fresh one.
    pub fn key(&self, file: usize, content: blake3::Hash) -> DigestKey {
        let language = &self.languages[self.entries[file].1];
        digest_key(language, &self.rules, self.config.fingerprint(), content)
    }

    /// The `file`th file's bytes.
    pub fn read(&self, file: usize) -> Result<Vec<u8>, AnalyzeError> {
        let path = self.path(file);
        fs::read(path).map_err(|error| AnalyzeError::Read {
            path: path.to_owned(),
            error,
        })
    }

    /// The `file`th file digested from `bytes`.
    pub fn digest(&self, file: usize, bytes: &[u8]) -> Result<FileDigest, AnalyzeError> {
        let (path, slot) = &self.entries[file];
        let language = &self.languages[*slot];
        let config = self.config.fingerprint();
        Ok(digest_file(
            language,
            ScanRules {
                rules: &self.rules,
                passes: &self.pass_names,
                config,
            },
            path,
            bytes,
        )?)
    }
}

/// Where a digest came from: read back from the on-disk cache, or parsed and measured.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DigestSource {
    Cache,
    Parse,
}

impl PreparedScan {
    /// The `file`th file's digest from `bytes`, read back from `cache` when it holds one
    /// under this scan's key, else digested and written to it.
    pub fn load_or_digest(
        &self,
        file: usize,
        bytes: &[u8],
        cache: Option<&DigestCache>,
    ) -> Result<(FileDigest, DigestSource), AnalyzeError> {
        let Some(cache) = cache else {
            return Ok((self.digest(file, bytes)?, DigestSource::Parse));
        };
        let key = self.key(file, blake3::hash(bytes));
        let names = self.rules.iter().map(|r| r.name());
        let entry = cache.entry_key(&key, names, &self.pass_names);
        let (path, slot) = &self.entries[file];
        let stored = StoredSource {
            path,
            source: bytes,
            language: &self.languages[*slot],
            key,
        };
        let loaded = info_span!("cache_load").in_scope(|| cache.load(&entry, stored));
        if let Some(digest) = loaded {
            return Ok((digest, DigestSource::Cache));
        }
        let digest = self.digest(file, bytes)?;
        info_span!("cache_store").in_scope(|| cache.store(&entry, &digest));
        Ok((digest, DigestSource::Parse))
    }
}

/// Resolves the request's config, rules and scripts, collects its corpus, and compiles each
/// language the corpus reaches.
pub fn prepare_scan(
    request: &AnalyzeRequest<'_>,
    grammars: &impl GrammarSource,
    queries: &mut QueryCache,
) -> Result<PreparedScan, AnalyzeError> {
    let _span = info_span!("prepare_scan").entered();
    let config_span = info_span!("config").entered();
    let mut warnings = Vec::new();
    let config = resolve_config(request, &mut warnings)?;
    let mut scripted = load_scripts(request, &config)?;
    let profiles = resolve_profiles(&config, grammars)?;
    drop(config_span);
    let corpus = walk_corpus(request, &config, &profiles)?;
    let patterns = PatternSource {
        dirs: resolve_pattern_dirs(request, &config),
        specs: config.patterns().to_vec(),
        registry: Arc::clone(&scripted.predicates),
    };
    let compiled = CompiledSet {
        patterns: Some(&patterns),
        queries: Some(queries),
        ..CompiledSet::default()
    };
    let (languages, entries) = info_span!("compile")
        .in_scope(|| assign_languages(&corpus.files, request, &profiles, compiled))?;
    queries.remember(&languages);
    let declined_patterns = scripted.decline(declined_patterns(&languages, &scripted.predicates));
    warnings.extend(scripted.warnings());
    // A declined rule is still declared, so a directive naming it is no typo.
    let mut named = pass_names(&config);
    named.extend(scripted.declined_rules);
    named.extend(declined_patterns.iter().cloned());
    Ok(PreparedScan {
        pass_names: named,
        config,
        rules: scripted.rules,
        passes: scripted.passes,
        skipped_scripts: scripted.skipped,
        opted_in_scripts: scripted.opted_in,
        warnings,
        paths: corpus.files,
        skipped: corpus.skipped,
        skipped_files: corpus.skipped_files,
        languages,
        entries,
        declined_patterns,
    })
}

/// The request's corpus, walked under `config`'s ignore patterns and source limits with
/// the languages `profiles` claims.
fn walk_corpus(
    request: &AnalyzeRequest<'_>,
    config: &Config,
    profiles: &impl GrammarSource,
) -> Result<Corpus, AnalyzeError> {
    let ignore = IgnoreSet::new(config.ignore())?;
    let limits = config.source_limits();
    info_span!("walk").in_scope(|| {
        let git = match request.repository {
            Some(repo) if !limits.scan_gitignored => Some(repo.ignored_paths()?),
            _ => None,
        };
        CorpusWalk::new(&ignore, &limits, profiles)
            .with_language(request.language.as_deref())
            .with_cache(request.digest_cache.filter(|_| !request.checkout))
            .with_git(git.as_deref())
            .collect(&request.roots)
            .map_err(AnalyzeError::from)
    })
}

/// A request's corpus digested under its prepared scan: what every corpus-wide reading
/// starts from, one digest per file the scan digests.
pub(crate) struct Digested {
    pub(crate) scan: PreparedScan,
    pub(crate) files: Vec<FileDigest>,
}

/// Prepares the request's scan and digests every file across the pool. The first failure in
/// corpus order is returned, so the error does not depend on which thread reached a file
/// first.
pub(crate) fn digest_corpus(
    request: &AnalyzeRequest<'_>,
    grammars: &impl GrammarSource,
) -> Result<Digested, AnalyzeError> {
    let scan = prepare_scan(request, grammars, &mut QueryCache::default())?;
    let digest_span = info_span!("digest");
    let _entered = digest_span.enter();
    let results: Vec<Result<FileDigest, AnalyzeError>> = (0..scan.len())
        .into_par_iter()
        .map(|i| {
            // Entered on the worker too, so each file's steps sum into rows under `digest`.
            let _entered = digest_span.enter();
            let bytes = info_span!("read").in_scope(|| scan.read(i))?;
            Ok(scan.load_or_digest(i, &bytes, request.digest_cache)?.0)
        })
        .collect();
    let files = results.into_iter().collect::<Result<_, _>>()?;
    Ok(Digested { scan, files })
}

/// What a scan's scripts add: the rules it runs (the request's own, or the config's
/// built-in and scripted ones), the config's scripted passes, the predicates its pattern
/// queries may call, and the scripts the host declined or ran only under an opt-in.
struct Scripted {
    rules: RuleSet,
    passes: Vec<ScriptedPass>,
    predicates: Arc<PredicateRegistry>,
    skipped: Vec<ScriptNote>,
    /// The per-file scripted rules among `skipped`, which a directive may still name.
    declined_rules: Vec<String>,
    opted_in: Vec<ScriptNote>,
}

impl Scripted {
    /// Leaves out the pattern rules a `declined` predicate holds back, listing each among the
    /// skipped scripts, and returns their names. Sorts both script lists for the report.
    fn decline(&mut self, declined: Vec<ScriptNote>) -> BTreeSet<String> {
        self.rules
            .retain(|r| declined.iter().all(|d| d.rule != r.name()));
        let names = declined.iter().map(|d| d.rule.clone()).collect();
        self.skipped.extend(declined);
        self.skipped.sort();
        self.opted_in.sort();
        names
    }

    /// A warning for each script the host declined, then each it ran on an opt-in.
    fn warnings(&self) -> impl Iterator<Item = AnalyzeWarning> + '_ {
        let skipped = self
            .skipped
            .iter()
            .cloned()
            .map(AnalyzeWarning::SkippedScript);
        let opted_in = self
            .opted_in
            .iter()
            .cloned()
            .map(AnalyzeWarning::OptedInScript);
        skipped.chain(opted_in)
    }
}

fn load_scripts(request: &AnalyzeRequest<'_>, config: &Config) -> Result<Scripted, RuleError> {
    // A declared script with no host is a more specific error than a bundled built-in flag
    // with none, so every declaration is resolved before the built-ins. A request naming its
    // own rules runs no scripted rule.
    let declared = match request.rules {
        Some(_) => ScriptRules::default(),
        None => script_rules(config, request.scripts)?,
    };
    let passes = script_passes(config, request.scripts)?;
    let predicates = script_predicates(config, request.scripts, &request.predicates)?;
    let mut rules = match &request.rules {
        Some(rules) => rules.clone(),
        None => resolve_rules(config, request.scripts)?,
    };
    rules.extend(declared.rules);
    let declined_rules = declared.skipped.iter().map(|s| s.rule.clone()).collect();
    let skipped = [declared.skipped, passes.skipped, predicates.skipped].concat();
    let opted_in = [declared.opted_in, passes.opted_in, predicates.opted_in].concat();
    Ok(Scripted {
        rules,
        passes: passes.passes,
        predicates: predicates.registry,
        skipped,
        declined_rules,
        opted_in,
    })
}

/// The pattern rules a declined predicate leaves out of the scan, each listed with the
/// predicate's script and why it did not run. A rule left out in one language is left out
/// of every one: a rule reporting in some languages and silent in others would read as a
/// clean result where it never ran.
pub(crate) fn declined_patterns<'a>(
    languages: impl IntoIterator<Item = &'a CompiledLanguage>,
    registry: &PredicateRegistry,
) -> Vec<ScriptNote> {
    let mut by_rule: BTreeMap<&str, &str> = BTreeMap::new();
    let queries = languages.into_iter().flat_map(CompiledLanguage::patterns);
    for (rule, predicate) in queries.flat_map(PatternQuery::declined_rules) {
        by_rule.entry(rule).or_insert(predicate);
    }
    by_rule
        .into_iter()
        .filter_map(|(rule, predicate)| {
            let declined = registry.declined().get(predicate)?;
            Some(ScriptNote {
                rule: rule.to_owned(),
                script: declined.script.clone(),
                reason: format!(
                    "its query calls `#{predicate}`, which did not run: {}",
                    declined.reason
                ),
                kind: ScriptNoteKind::Skipped,
            })
        })
        .collect()
}

fn run(
    request: &AnalyzeRequest<'_>,
    grammars: &impl GrammarSource,
) -> Result<Analysis, AnalyzeError> {
    let Digested { scan, files } = digest_corpus(request, grammars)?;
    let cache = CorpusStart {
        cache: None,
        pair_store: request.digest_cache,
    };
    scan.score(request, grammars, &files, cache)
}

/// Where a scan's corpus passes start from: what a warm caller kept in memory, and the
/// on-disk cache a one-shot scan reads the near-clone pairs back from.
#[derive(Clone, Copy)]
struct CorpusStart<'a> {
    cache: Option<&'a CorpusCache>,
    pair_store: Option<&'a DigestCache>,
}

impl PreparedScan {
    /// The corpus stages of [`analyze`] over `files`, one digest per file of this scan in
    /// its order: the baseline, every file's findings, the corpus passes and the diff scope.
    /// The corpus passes start from what `cache` holds when given. Runs on the current rayon
    /// pool.
    pub fn analyze_digests(
        self,
        request: &AnalyzeRequest<'_>,
        grammars: &impl GrammarSource,
        files: &[FileDigest],
        cache: Option<&CorpusCache>,
    ) -> Result<Analysis, AnalyzeError> {
        let start = CorpusStart {
            cache,
            pair_store: None,
        };
        self.score(request, grammars, files, start)
    }

    /// [`Self::analyze_digests`], its corpus passes starting from `start`.
    fn score(
        mut self,
        request: &AnalyzeRequest<'_>,
        grammars: &impl GrammarSource,
        files: &[FileDigest],
        start: CorpusStart<'_>,
    ) -> Result<Analysis, AnalyzeError> {
        assert_eq!(files.len(), self.len(), "one digest per file of the scan");
        let unknown = files.iter().flat_map(|f| f.suppressions().warnings.iter());
        let libraries = self.library_references(request, grammars, files)?;
        let empty = libraries.empty.into_iter();
        let warnings = unknown.cloned().map(AnalyzeWarning::UnknownMetric);
        self.warnings
            .extend(warnings.chain(empty.map(AnalyzeWarning::EmptyLibrary)));
        let baseline_span = info_span!("baseline").entered();
        let baseline = corpus_baseline(files, &self.rules);
        let ranking = baseline.ranking(self.config.cut());
        let mut withheld = ranking.withheld();
        drop(baseline_span);
        let scope = Scope::requested(request, files)?;
        let bands = self.config.language_bands();
        let mut findings = every_file_finding(files, &self.rules, bands, &ranking, scope.as_ref());
        let cx = CorpusCx::new(files, &self.config, &self.rules)
            .with_references(&libraries.indices)
            .with_roots(&request.roots)
            .with_cache(start.cache)
            .with_pair_store(start.pair_store)
            .with_scope(scope.as_ref());
        findings.extend(corpus_findings(&cx, &self.passes, scope.as_ref())?);
        withheld.extend(cx.withheld());
        let covered = covered_clones(&cx);
        let ran = ran_patterns(&self.config, &self.declined_patterns);
        let unmatched = info_span!("unmatched_patterns")
            .in_scope(|| unmatched_patterns(files.iter().map(|f| f.index().patterns()), &ran));
        let findings = info_span!("sort").in_scope(|| Findings::new(findings, unmatched));
        Ok(Analysis {
            findings: findings
                .with_skipped_scripts(self.skipped_scripts)
                .with_opted_in_scripts(self.opted_in_scripts)
                .with_skipped_files(self.skipped_files)
                .with_unjudged_parameters(unjudged_parameters(files, &self.rules, scope.as_ref())),
            warnings: self.warnings,
            skipped: self.skipped,
            withheld,
            covered,
        })
    }

    /// The configured libraries indexed for a scan of `files`, and each library that holds
    /// no file.
    fn library_references(
        &self,
        request: &AnalyzeRequest<'_>,
        grammars: &impl GrammarSource,
        files: &[FileDigest],
    ) -> Result<LibraryIndices, AnalyzeError> {
        let profiles = resolve_profiles(&self.config, grammars)?;
        let scanned = ScannedCorpus {
            paths: &self.paths,
            languages: files.iter().map(FileDigest::language).collect(),
        };
        info_span!("reference_indices").in_scope(|| {
            reference_indices(&self.config, &scanned, &profiles, &request.reference_cache)
        })
    }
}

/// Every file's own findings against `ranking`, kept to `scope`, in corpus order.
fn every_file_finding(
    files: &[FileDigest],
    rules: &[Arc<dyn Rule>],
    bands: &LanguageBands,
    ranking: &Ranking<'_>,
    scope: Option<&Scope>,
) -> Vec<Finding> {
    info_span!("file_findings").in_scope(|| {
        files
            .par_iter()
            .map(|f| file_findings(f, rules, bands, ranking, scope))
            .collect::<Vec<_>>()
            .concat()
    })
}

/// The config's pattern rules no declined predicate held back, the ones the scan ran.
fn ran_patterns(config: &Config, declined: &BTreeSet<String>) -> Vec<PatternSpec> {
    config
        .patterns()
        .iter()
        .filter(|p| !declined.contains(&p.name))
        .cloned()
        .collect()
}

/// The parameter lists `unused_parameter` left unjudged for a parse error, at the list's
/// line, kept to `scope`. None when the rule is off.
fn unjudged_parameters(
    files: &[FileDigest],
    rules: &[Arc<dyn Rule>],
    scope: Option<&Scope>,
) -> Vec<Location> {
    if !rules.iter().any(|r| r.name() == UNUSED_PARAMETER) {
        return Vec::new();
    }
    files
        .par_iter()
        .flat_map_iter(|f| {
            let view = f.view();
            let path = f.path().to_string_lossy().into_owned();
            view.units()
                .iter()
                .filter(|u| unjudged_parameter_list(&view, u))
                .map(|u| Location::new(&path, u.firstline(), view.unit_name(u)))
                .collect::<Vec<_>>()
        })
        .filter(|l| scope.is_none_or(|s| s.contains(l)))
        .collect()
}

/// The corpus distribution of every file's measures, the baseline the percentile reads.
fn corpus_baseline(files: &[FileDigest], rules: &RuleSet) -> Baseline {
    files
        .par_iter()
        .fold(BaselinePartial::default, |mut partial, f| {
            partial.add_samples(f.language(), &f.view(), rules, f.measures());
            partial
        })
        .reduce(BaselinePartial::default, |mut a, b| {
            a.merge(b);
            a
        })
        .finish()
}

/// The findings of every built-in corpus pass, then every scripted one, each pass's
/// clusters kept to `scope` when given.
fn corpus_findings(
    cx: &CorpusCx<'_>,
    scripted_passes: &[ScriptedPass],
    scope: Option<&Scope>,
) -> Result<Vec<Finding>, AnalyzeError> {
    let mut findings = Vec::new();
    for (name, pass) in CORPUS_PASSES {
        let on = !OPT_IN_RELATIONAL.contains(&name) || cx.config.rule_enabled(name, false);
        let found = info_span!("pass", phase = name)
            .in_scope(|| if on { pass.run(cx) } else { Vec::new() });
        findings.extend(scope_clusters(found, scope));
    }
    for pass in scripted_passes {
        let found =
            info_span!("pass", phase = pass.spec.name.as_str()).in_scope(|| pass.findings(cx))?;
        findings.extend(scope_clusters(found, scope));
    }
    Ok(findings)
}

/// The directories the request reads pattern queries from: as given, or beside the config
/// files it reads. A given config reads no user-global directory, since nothing says where
/// the user-global config is.
pub(crate) fn resolve_pattern_dirs(request: &AnalyzeRequest<'_>, config: &Config) -> Vec<PathBuf> {
    if let Some(dirs) = &request.pattern_dirs {
        return dirs.clone();
    }
    let toplevel = || request.repository.map(|r| r.toplevel().to_owned());
    let sources = match &request.config {
        ConfigChoice::Discover(sources) => ConfigSources {
            toplevel: sources.toplevel.clone().or_else(toplevel),
            ..sources.clone()
        },
        ConfigChoice::Given(_) => ConfigSources {
            global: None,
            toplevel: toplevel(),
            explicit: None,
        },
    };
    pattern_dirs(config, &sources, &request.roots)
}

/// The request's config, discovered or as given, with its overrides applied.
pub(crate) fn resolve_config(
    request: &AnalyzeRequest<'_>,
    warnings: &mut Vec<AnalyzeWarning>,
) -> Result<Config, AnalyzeError> {
    let config = match &request.config {
        ConfigChoice::Given(config) => config.clone(),
        ConfigChoice::Discover(sources) => {
            let mut sources = sources.clone();
            if sources.toplevel.is_none() {
                sources.toplevel = request.repository.map(|r| r.toplevel().to_owned());
            }
            let loaded = discover_config(&request.roots, &sources)?;
            warnings.extend(loaded.warnings.into_iter().map(AnalyzeWarning::Config));
            warnings.extend(loaded.ignored.map(AnalyzeWarning::IgnoredConfig));
            loaded.config
        }
    };
    Ok(config.with_overrides(&request.overrides))
}

/// A file to digest and the index of its compiled language.
type Entry = (PathBuf, usize);

/// Each file paired with the index of its compiled language, and the languages compiled
/// once each in first-seen order. A forced language applies to every file, in the dialect
/// the file's extension names when it has one; otherwise a file takes the language its
/// extension names.
fn assign_languages(
    files: &[PathBuf],
    request: &AnalyzeRequest<'_>,
    profiles: &impl GrammarSource,
    mut compiled: CompiledSet<'_>,
) -> Result<(Vec<CompiledLanguage>, Vec<Entry>), AnalyzeError> {
    let forced = match request.language.as_deref() {
        Some(name) => Some(
            profiles
                .language(&name.to_lowercase())
                .ok_or_else(|| AnalyzeError::UnknownLanguage(name.to_owned()))?,
        ),
        None => None,
    };
    let mut entries = Vec::new();
    for path in files {
        let by_extension = profiles.for_path(path);
        let profile = match forced {
            Some(forced) => by_extension
                .filter(|p| p.name == forced.name)
                .unwrap_or(forced),
            None => match by_extension {
                Some(p) => p,
                None => continue,
            },
        };
        entries.push((path.clone(), compiled.slot(profile)?));
    }
    Ok((compiled.languages, entries))
}

/// The profiles a scan reaches, each compiled once in first-seen order and keyed by
/// [`LanguageProfile::id`], so two dialects of one language compile apart.
#[derive(Default)]
pub(crate) struct CompiledSet<'p> {
    pub(crate) languages: Vec<CompiledLanguage>,
    slots: BTreeMap<(String, Option<String>), usize>,
    /// The pattern rules a scanned file runs; `None` for a library, which runs none.
    patterns: Option<&'p PatternSource>,
    queries: Option<&'p mut QueryCache>,
}

impl CompiledSet<'_> {
    /// The index of `profile`'s compiled language, compiling it on first sight.
    pub(crate) fn slot(&mut self, profile: &LanguageProfile) -> Result<usize, AnalyzeError> {
        let (name, dialect) = profile.id();
        let key = (name.to_owned(), dialect.map(str::to_owned));
        if let Some(&slot) = self.slots.get(&key) {
            return Ok(slot);
        }
        let cached = self
            .queries
            .as_mut()
            .and_then(|cache| cache.lookup(profile));
        let mut language = match cached {
            Some(language) => language,
            None => compile(profile)?,
        };
        if let Some(patterns) = self.patterns {
            language = language.with_patterns(patterns.queries_for(profile)?);
        }
        self.languages.push(language);
        self.slots.insert(key, self.languages.len() - 1);
        Ok(self.languages.len() - 1)
    }
}

pub(crate) fn compile(profile: &LanguageProfile) -> Result<CompiledLanguage, AnalyzeError> {
    CompiledLanguage::new(profile.clone()).map_err(|error| AnalyzeError::Query {
        language: profile.name.to_string(),
        error,
    })
}

/// One file's per-unit and flag findings. Under a scope, a file with no changed line
/// reports nothing and the rest report only what touches a changed line.
fn file_findings(
    f: &FileDigest,
    rules: &[Arc<dyn Rule>],
    language_bands: &LanguageBands,
    ranking: &Ranking<'_>,
    scope: Option<&Scope>,
) -> Vec<Finding> {
    let file = f.path().to_string_lossy();
    let within = match scope {
        None => None,
        Some(scope) => match scope.ranges_of(&file) {
            Some(ranges) => Some(ranges),
            None => return Vec::new(),
        },
    };
    findings_for(&Scan {
        file: &file,
        language: f.language(),
        dialect: f.dialect(),
        language_bands,
        view: f.view(),
        rules,
        measures: f.measures(),
        ranking: Some(ranking),
        within,
        directives: &f.suppressions().directives,
    })
}
