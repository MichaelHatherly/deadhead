//! Tunable thresholds as data. Every band deadhead flags against is an opinion a project may
//! retune from a `.deadhead.toml` without editing source. The corpus floors and model
//! internals stay fixed: they are mechanism, not policy.
//!
//! Configuration is a cascade merged key by key, last wins:
//!
//! ```text
//! built-in defaults -> ~/.config/deadhead/config.toml -> repo .deadhead.toml -> explicit options
//! ```
//!
//! Discovery is source precedence, never spatial scoping: one corpus, one baseline, one set
//! of bands per run, since the corpus-relative score is global and per-subtree bands would
//! be incoherent with it.

use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::Serialize;
use toml::{Table, Value};

use crate::clones::{DEFAULT_MIN_SIZE, DEFAULT_RADIUS_FACTOR, DEFAULT_THRESHOLD, NearSettings};
use crate::cohesion::CohesionFloor;
use crate::corpus::slash_separated;
use crate::generated::SourceLimits;
use crate::ignore::{IgnoreSet, separator_glob};
use crate::libraries::{Library, expand_home, normalize};
use crate::patterns::{PatternKind, PatternRule, PatternSpec};
use crate::profile::{GrammarSource, LanguageProfile, Profiles};
use crate::report::Band;
use crate::rules::{
    BUILTIN_RULES, OPTIONAL_RULES, RELATIONAL_METRICS, Rule, RuleError, RuleKind, RuleSet,
    UnitScope, relational,
};
use crate::scripts::{ScriptHost, ScriptSpec, ScriptStage};

/// The percentile cutoff a corpus-relative metric flags above, absent a config.
pub const DEFAULT_CUT: f64 = 0.95;

/// The relational metrics whose band a `[bands]` key may set. The rest of a `[bands]` table
/// names scalar rules.
pub const RELATIONAL_BANDS: [&str; 11] = [
    relational::UNNATURAL,
    relational::LOW_COHESION,
    relational::SCATTERED,
    relational::SPLIT_AUDIENCE,
    relational::MISPLACED,
    relational::DISTANT_DEFINITION,
    relational::BACK_EDGE,
    relational::DEPENDENCY_CYCLE,
    relational::HUB,
    relational::INCOHERENT_PACKAGE,
    relational::DIVISIBLE_PACKAGE,
];

/// Corpus passes a `[rules]` key may toggle alongside the per-unit rules. The scan gates
/// them itself, so [`resolve_rules`] ignores these names.
pub const TOGGLEABLE_RELATIONAL: [&str; 6] = [
    relational::REIMPLEMENTATION,
    relational::INCOHERENT_PACKAGE,
    relational::DIVISIBLE_PACKAGE,
    relational::DISTANT_DEFINITION,
    relational::LIBRARY_DUPLICATE,
    relational::LIBRARY_NEAR_DUPLICATE,
];

/// The corpus passes that run only when a `[rules]` key turns them on.
pub const OPT_IN_RELATIONAL: [&str; 4] = [
    relational::REIMPLEMENTATION,
    relational::INCOHERENT_PACKAGE,
    relational::DIVISIBLE_PACKAGE,
    relational::DISTANT_DEFINITION,
];

/// The order top-level keys apply in. `[bands]` and `[rules]` check a name against the
/// scalar rules, and a project's own `[patterns]` and `[scripts]` are among them, so those
/// land first whatever order the file writes them in.
const CONFIG_KEY_ORDER: [&str; 18] = [
    "patterns",
    "scripts",
    "languages",
    "libraries",
    "cut",
    "clones",
    "reimplementation",
    "unreferenced",
    "low_cohesion",
    "patterns_dir",
    "ignore",
    "tests",
    "scan_generated",
    "scan_vendored",
    "scan_gitignored",
    "max_file_bytes",
    "bands",
    "rules",
];

/// A `(warn, high)` band.
pub type BandPair = (usize, usize);

/// A malformed config: a band that is not two integers, a `cut` that is not a number, a
/// rule toggle that is not a boolean, an unreadable file. The message is bare; a frontend
/// prefixes its own name.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct ConfigError(String);

impl ConfigError {
    // deadhead-ignore: low_cohesion -- the config types, their loader and its error, each self-contained
    pub(crate) fn new(message: impl Into<String>) -> Self {
        Self(message.into())
    }
}

/// A key the config does not know, ignored. A file written for a newer deadhead still applies
/// the keys this version knows, so an unknown key warns rather than failing.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ConfigWarning {
    pub source: PathBuf,
    /// What kind of key it is, as `band` or `library key`.
    pub kind: &'static str,
    pub name: String,
    /// The `[<table>.<entry>]` entry the key sits in, for a key inside a named table.
    pub entry: Option<String>,
}

impl fmt::Display for ConfigWarning {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "unknown {} `{}`", self.kind, self.name)?;
        if let Some(entry) = &self.entry {
            write!(f, " for `{entry}`")?;
        }
        write!(f, " in {}, ignored", self.source.display())
    }
}

/// The band each relational metric flags against, one field per metric.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct RelationalBands {
    pub unnatural: BandPair,
    pub low_cohesion: BandPair,
    pub scattered: BandPair,
    pub split_audience: BandPair,
    pub misplaced: BandPair,
    pub distant_definition: BandPair,
    pub back_edge: BandPair,
    pub dependency_cycle: BandPair,
    pub hub: BandPair,
    pub incoherent_package: BandPair,
    pub divisible_package: BandPair,
}

impl Default for RelationalBands {
    fn default() -> Self {
        Self {
            unnatural: (400, 500),
            low_cohesion: (4, 6),
            scattered: (7, 10),
            split_audience: (3, 5),
            misplaced: (60, 80),
            distant_definition: (25, 50),
            back_edge: (85, 95),
            dependency_cycle: (5, 10),
            hub: (15, 30),
            incoherent_package: (50, 75),
            divisible_package: (60, 85),
        }
    }
}

impl RelationalBands {
    /// The band of the relational metric `name`, or `None` for any other name.
    pub fn get(&self, name: &str) -> Option<BandPair> {
        let mut copy = *self;
        copy.slot(name).map(|band| *band)
    }

    fn slot(&mut self, name: &str) -> Option<&mut BandPair> {
        let slots = [
            (relational::UNNATURAL, &mut self.unnatural),
            (relational::LOW_COHESION, &mut self.low_cohesion),
            (relational::SCATTERED, &mut self.scattered),
            (relational::SPLIT_AUDIENCE, &mut self.split_audience),
            (relational::MISPLACED, &mut self.misplaced),
            (relational::DISTANT_DEFINITION, &mut self.distant_definition),
            (relational::BACK_EDGE, &mut self.back_edge),
            (relational::DEPENDENCY_CYCLE, &mut self.dependency_cycle),
            (relational::HUB, &mut self.hub),
            (relational::INCOHERENT_PACKAGE, &mut self.incoherent_package),
            (relational::DIVISIBLE_PACKAGE, &mut self.divisible_package),
        ];
        slots
            .into_iter()
            .find(|(n, _)| *n == name)
            .map(|(_, band)| band)
    }
}

/// The per-unit rule bands `[bands.<name>]` tables set, by language or dialect name, then
/// metric. A unit reads its dialect's band, else its language's, else the corpus-wide one.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct LanguageBands(BTreeMap<String, BTreeMap<String, BandPair>>);

impl LanguageBands {
    /// The band a unit of `language` in `dialect` reads `metric` against, where a table sets
    /// one.
    pub fn get(&self, metric: &str, language: &str, dialect: Option<&str>) -> Option<BandPair> {
        dialect
            .into_iter()
            .chain([language])
            .find_map(|name| self.0.get(name)?.get(metric).copied())
    }

    /// Each table, by the language or dialect it names.
    pub fn tables(&self) -> &BTreeMap<String, BTreeMap<String, BandPair>> {
        &self.0
    }
}

/// The clone-detection thresholds. `min_size` is the named-node floor a clone must reach,
/// `threshold` the near-miss similarity cutoff and `radius_factor` the candidate filter's
/// radius; the `library_` ones are the cross-corpus cutoff, the coverage percent a match
/// needs to gate, and whether the near pass compares blocks as well as whole functions.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct CloneThresholds {
    pub min_size: usize,
    pub threshold: f64,
    pub radius_factor: f64,
    pub library_threshold: f64,
    pub library_gate_coverage: usize,
    pub library_anchor_grain: bool,
}

impl CloneThresholds {
    /// The settings the within-corpus near-miss pass reads.
    pub fn near(&self) -> NearSettings {
        NearSettings {
            min_size: self.min_size,
            threshold: self.threshold,
            radius_factor: self.radius_factor,
        }
    }
}

impl Default for CloneThresholds {
    fn default() -> Self {
        Self {
            min_size: DEFAULT_MIN_SIZE,
            threshold: DEFAULT_THRESHOLD,
            radius_factor: DEFAULT_RADIUS_FACTOR,
            library_threshold: 0.9,
            library_gate_coverage: 50,
            library_anchor_grain: false,
        }
    }
}

/// The reimplementation pass's default overlap cutoff.
pub const DEFAULT_REIMPL_THRESHOLD: f64 = 0.6;

/// One `[languages.<name>]` table: a language read with a grammar deadhead ships and the
/// queries in `queries`, named `<name>.scm` and optionally `<name>.scopes.scm` and
/// `<name>.imports.scm`. `extensions` are lowercase without a leading dot.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct LanguageSpec {
    pub name: String,
    pub grammar: String,
    pub queries: PathBuf,
    pub extensions: Vec<String>,
}

/// The resolved tuning for one analysis. Immutable: built by [`Config::load`] or
/// [`discover_config`] and changed only by [`Config::with_overrides`], which returns a new
/// one.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Config {
    cut: f64,
    bands: BTreeMap<String, BandPair>,
    language_bands: LanguageBands,
    relational: RelationalBands,
    rules: BTreeMap<String, bool>,
    clones: CloneThresholds,
    reimpl_threshold: f64,
    languages: BTreeMap<String, LanguageSpec>,
    patterns: Vec<PatternSpec>,
    scripts: Vec<ScriptSpec>,
    patterns_dir: Option<PathBuf>,
    libraries: Vec<Library>,
    ignore: Vec<String>,
    tests: Vec<String>,
    source_limits: SourceLimits,
    unreferenced_roots: Vec<String>,
    cohesion_floor: CohesionFloor,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            cut: DEFAULT_CUT,
            bands: BTreeMap::new(),
            language_bands: LanguageBands::default(),
            relational: RelationalBands::default(),
            rules: BTreeMap::new(),
            clones: CloneThresholds::default(),
            reimpl_threshold: DEFAULT_REIMPL_THRESHOLD,
            languages: BTreeMap::new(),
            patterns: Vec::new(),
            scripts: Vec::new(),
            patterns_dir: None,
            libraries: Vec::new(),
            ignore: Vec::new(),
            tests: Vec::new(),
            source_limits: SourceLimits::default(),
            unreferenced_roots: Vec::new(),
            cohesion_floor: CohesionFloor::default(),
        }
    }
}

/// A config with the warnings reading it raised, and the `.deadhead.toml` beside the first
/// scanned path that discovery passed over, if one is there.
#[derive(Clone, Debug, PartialEq)]
pub struct Loaded {
    pub config: Config,
    pub warnings: Vec<ConfigWarning>,
    pub ignored: Option<IgnoredConfig>,
}

/// A `.deadhead.toml` beside the first scanned path that the cascade did not read, because a
/// run reads one config, at the repository root: per-directory bands would contradict the
/// corpus-wide percentile. `read` is the repo file the cascade looked for instead.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IgnoredConfig {
    pub path: PathBuf,
    pub read: PathBuf,
}

impl fmt::Display for IgnoredConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let absent = if self.read.is_file() { "" } else { ", absent" };
        write!(
            f,
            "ignoring {}; deadhead reads one config per run, at the repository root ({}{absent}); \
             pass `--config {}` to read it instead",
            self.path.display(),
            self.read.display(),
            self.path.display()
        )
    }
}

/// The settings a caller names directly, the last layer of the cascade. `None` keeps the
/// config's value; `ignore` adds to the configured patterns rather than replacing them.
#[derive(Clone, Debug, Default)]
pub struct Overrides {
    pub cut: Option<f64>,
    pub min_size: Option<usize>,
    pub threshold: Option<f64>,
    pub radius_factor: Option<f64>,
    pub libraries: Option<Vec<Library>>,
    pub ignore: Vec<String>,
}

impl Config {
    /// The built-in defaults overlaid with each file in turn.
    pub fn load(files: &[impl AsRef<Path>]) -> Result<Loaded, ConfigError> {
        let mut loader = Loader::default();
        for file in files {
            let file = file.as_ref();
            let text = fs::read_to_string(file).map_err(|e| {
                ConfigError::new(format!("cannot read config {}: {e}", file.display()))
            })?;
            loader.apply_text(&text, file)?;
        }
        Ok(loader.finish())
    }

    /// The built-in defaults overlaid with one config's text, read as if from `source`,
    /// which relative paths in it resolve against.
    pub fn from_toml(text: &str, source: &Path) -> Result<Loaded, ConfigError> {
        let mut loader = Loader::default();
        loader.apply_text(text, source)?;
        Ok(loader.finish())
    }

    /// This config with the explicit settings in `o` applied over it.
    #[must_use]
    pub fn with_overrides(&self, o: &Overrides) -> Self {
        let mut out = self.clone();
        out.cut = o.cut.unwrap_or(out.cut);
        out.clones.min_size = o.min_size.unwrap_or(out.clones.min_size);
        out.clones.threshold = o.threshold.unwrap_or(out.clones.threshold);
        out.clones.radius_factor = o.radius_factor.unwrap_or(out.clones.radius_factor);
        if let Some(libraries) = &o.libraries {
            out.libraries.clone_from(libraries);
        }
        out.ignore.extend(o.ignore.iter().cloned());
        out
    }

    /// A stable hash of everything this config resolves to, which a [`FileDigest`]'s cache
    /// key carries so a retuned config never reads a digest built under another. It covers
    /// a registered language's query path; the key reads the text the path holds from
    /// [`DigestKey::queries`](crate::DigestKey::queries).
    ///
    /// [`FileDigest`]: crate::FileDigest
    pub fn fingerprint(&self) -> u64 {
        let bytes =
            serde_json::to_vec(self).expect("a config serialises: every map key is a string");
        let hash = blake3::hash(&bytes);
        let mut head = [0; 8];
        head.copy_from_slice(&hash.as_bytes()[..8]);
        u64::from_le_bytes(head)
    }

    /// The percentile cutoff a corpus-relative metric flags above.
    pub fn cut(&self) -> f64 {
        self.cut
    }

    /// Scalar rule bands the config overrides, by metric name.
    pub fn bands(&self) -> &BTreeMap<String, BandPair> {
        &self.bands
    }

    /// The `(warn, high)` band `metric` is judged against: the config's override, else a
    /// relational metric's band, a built-in or optional rule's default, or a declared pattern
    /// or script rule's own. `None` for a flag and for a metric with no band.
    pub fn band(&self, metric: &str) -> Option<BandPair> {
        let scalar = |kind| match kind {
            RuleKind::Scalar { band } => Some(band),
            RuleKind::Flag { .. } => None,
        };
        if let Some(&band) = self.bands.get(metric) {
            return Some(band);
        }
        if let Some(band) = self.relational.get(metric) {
            return Some(band);
        }
        if let Some(rule) = BUILTIN_RULES
            .iter()
            .chain(&OPTIONAL_RULES)
            .find(|r| r.name() == metric)
        {
            return scalar(rule.kind());
        }
        if let Some(p) = self.patterns.iter().find(|p| p.name == metric) {
            return match p.kind {
                PatternKind::Scalar { band } => Some(band),
                PatternKind::Flag => None,
            };
        }
        self.scripts
            .iter()
            .find(|s| s.name == metric)
            .and_then(|s| scalar(s.kind))
    }

    /// The band a unit of `language` in `dialect` is judged against for `metric`: its
    /// `[bands.<dialect>]` or `[bands.<language>]` table's, else [`Self::band`].
    pub fn band_in(&self, metric: &str, language: &str, dialect: Option<&str>) -> Option<BandPair> {
        self.language_bands
            .get(metric, language, dialect)
            .or_else(|| self.band(metric))
    }

    pub fn language_bands(&self) -> &LanguageBands {
        &self.language_bands
    }

    pub fn relational(&self) -> &RelationalBands {
        &self.relational
    }

    /// Rules the config turns on or off, by name.
    pub fn rules(&self) -> &BTreeMap<String, bool> {
        &self.rules
    }

    /// Whether the config enables `name`, given whether it is on by default.
    pub fn rule_enabled(&self, name: &str, default: bool) -> bool {
        self.rules.get(name).copied().unwrap_or(default)
    }

    pub fn clones(&self) -> &CloneThresholds {
        &self.clones
    }

    pub fn reimpl_threshold(&self) -> f64 {
        self.reimpl_threshold
    }

    /// The size a file must reach before `low_cohesion` reads it.
    pub fn cohesion_floor(&self) -> &CohesionFloor {
        &self.cohesion_floor
    }

    /// The languages the config registers, by name.
    pub fn languages(&self) -> &BTreeMap<String, LanguageSpec> {
        &self.languages
    }

    /// The pattern rules the config declares, sorted by name.
    pub fn patterns(&self) -> &[PatternSpec] {
        &self.patterns
    }

    /// The scripted rules the config declares, sorted by name.
    pub fn scripts(&self) -> &[ScriptSpec] {
        &self.scripts
    }

    /// Where the pattern queries are read from, when the config names a directory.
    pub fn patterns_dir(&self) -> Option<&Path> {
        self.patterns_dir.as_deref()
    }

    /// The reference corpora the config declares, sorted by name.
    pub fn libraries(&self) -> &[Library] {
        &self.libraries
    }

    /// Gitignore-style patterns dropping paths from the scan.
    pub fn ignore(&self) -> &[String] {
        &self.ignore
    }

    /// Gitignore-style patterns marking test files beyond each language's conventions.
    pub fn tests(&self) -> &[String] {
        &self.tests
    }

    /// Whether the walk reads generated files, and the size past which it reads no file.
    pub fn source_limits(&self) -> SourceLimits {
        self.source_limits
    }

    /// Definitions `unreferenced` treats as reached: entry points called from outside the
    /// scanned roots.
    pub fn unreferenced_roots(&self) -> &[String] {
        &self.unreferenced_roots
    }
}

/// The files a cascade reads besides the built-in defaults.
#[derive(Clone, Debug, Default)]
pub struct ConfigSources {
    /// The user-global config, normally [`global_config_path`].
    pub global: Option<PathBuf>,
    /// The roots' git toplevel, where the repo `.deadhead.toml` lives.
    pub toplevel: Option<PathBuf>,
    /// A file read in place of the repo one, which must exist.
    pub explicit: Option<PathBuf>,
}

impl ConfigSources {
    /// The user-global config where XDG puts it, a repo at `toplevel`, no explicit file.
    pub fn new(toplevel: Option<PathBuf>) -> Self {
        Self {
            global: global_config_path(),
            toplevel,
            explicit: None,
        }
    }
}

/// The resolved config for analysing `roots`: the built-in defaults overlaid with the
/// user-global file, then either the explicit file or the repo `.deadhead.toml`. The repo
/// file is looked for at the toplevel, or outside a repository in the first root's own
/// directory. A missing discovered file is skipped; a missing explicit one is an error.
pub fn discover_config(
    roots: &[impl AsRef<Path>],
    sources: &ConfigSources,
) -> Result<Loaded, ConfigError> {
    let mut files = Vec::new();
    if let Some(global) = &sources.global
        && global.is_file()
    {
        files.push(global.clone());
    }
    if let Some(explicit) = &sources.explicit {
        if !explicit.is_file() {
            return Err(ConfigError::new(format!(
                "config file not found: {}",
                explicit.display()
            )));
        }
        files.push(explicit.clone());
        return Config::load(&files);
    }
    let Some(repo) = repo_config_dir(roots, sources.toplevel.as_deref()).map(|d| config_in(&d))
    else {
        return Config::load(&files);
    };
    if repo.is_file() {
        files.push(repo.clone());
    }
    let mut loaded = Config::load(&files)?;
    loaded.ignored = beside_first_root(roots)
        .map(|d| config_in(&d))
        .filter(|beside| beside.is_file() && !same_file(beside, &repo))
        .map(|path| IgnoredConfig { path, read: repo });
    Ok(loaded)
}

fn config_in(dir: &Path) -> PathBuf {
    dir.join(".deadhead.toml")
}

fn same_file(a: &Path, b: &Path) -> bool {
    match (dunce::canonicalize(a), dunce::canonicalize(b)) {
        (Ok(a), Ok(b)) => a == b,
        _ => a == b,
    }
}

/// The first root's own directory, or its parent for a file: where a config outside a
/// repository is read from, and where a user expects one inside it.
fn beside_first_root(roots: &[impl AsRef<Path>]) -> Option<PathBuf> {
    let first = roots.first()?.as_ref();
    if first.is_dir() {
        Some(first.to_owned())
    } else {
        first.parent().map(Path::to_owned)
    }
}

pub(crate) fn repo_config_dir(
    roots: &[impl AsRef<Path>],
    toplevel: Option<&Path>,
) -> Option<PathBuf> {
    match toplevel {
        Some(top) => roots.first().map(|_| top.to_owned()),
        None => beside_first_root(roots),
    }
}

/// The user-global config path under the process's XDG config home.
pub fn global_config_path() -> Option<PathBuf> {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    xdg_config_path(
        std::env::var_os("XDG_CONFIG_HOME").as_deref(),
        home.as_deref(),
    )
}

/// `<xdg>/deadhead/config.toml`, falling back to the XDG default `~/.config` when `xdg` is
/// unset or empty; `None` when neither is known.
pub fn xdg_config_path(xdg: Option<&OsStr>, home: Option<&Path>) -> Option<PathBuf> {
    let base = match xdg.filter(|x| !x.is_empty()) {
        Some(x) => PathBuf::from(x),
        None => home?.join(".config"),
    };
    Some(base.join("deadhead").join("config.toml"))
}

/// The active rule set `config` selects: [`BUILTIN_RULES`] minus the names it disables,
/// plus the [`OPTIONAL_RULES`] it enables, each scalar's band replaced by the config's
/// override where it sets one, then one rule per `[patterns.<name>]` declaration it does not
/// disable. With no config the result is the built-in set. `host` loads the flags bundled as
/// scripts, and an active one with no host is an error.
pub fn resolve_rules(config: &Config, host: Option<&dyn ScriptHost>) -> Result<RuleSet, RuleError> {
    let mut out: RuleSet = Vec::new();
    for (rules, default_on) in [(&BUILTIN_RULES[..], true), (&OPTIONAL_RULES[..], false)] {
        for rule in rules
            .iter()
            .filter(|r| config.rule_enabled(r.name(), default_on))
        {
            let rule = match config.bands.get(rule.name()) {
                Some(&band) => rule.with_band(band),
                None => *rule,
            };
            out.push(rule.resolve(host)?);
        }
    }
    for spec in &config.patterns {
        if config.rule_enabled(&spec.name, true) {
            let rule = PatternRule::new(spec);
            out.push(Arc::new(match config.bands.get(&spec.name) {
                Some(&band) => rule.with_band(band),
                None => rule,
            }));
        }
    }
    Ok(out)
}

/// The languages `config` selects: `base` with each registered language laid over it,
/// reading the queries it names. A registered language's grammar must be one `base` ships,
/// and each `[bands.<name>]` table must name a language or dialect the result reads.
pub fn resolve_profiles<'a, G: GrammarSource + ?Sized>(
    config: &Config,
    base: &'a G,
) -> Result<Profiles<'a, G>, ConfigError> {
    let overlay = config
        .languages
        .values()
        .map(|spec| registered_profile(spec, base))
        .collect::<Result<_, _>>()?;
    let profiles = Profiles::new(base, overlay);
    check_language_bands(config, &profiles)?;
    Ok(profiles)
}

/// Whether every `[bands.<name>]` table in `config` names a language or dialect `profiles`
/// reads. A table naming neither would judge no file, so it is an error.
fn check_language_bands<G: GrammarSource + ?Sized>(
    config: &Config,
    profiles: &Profiles<'_, G>,
) -> Result<(), ConfigError> {
    let known = |name: &str| profiles.language(name).is_some() || profiles.dialect(name).is_some();
    match config.language_bands.0.keys().find(|name| !known(name)) {
        Some(name) => Err(ConfigError::new(format!(
            "`[bands.{name}]` names no language or dialect deadhead reads, such as \
             `typescript` or `tsx`"
        ))),
        None => Ok(()),
    }
}

fn registered_profile<G: GrammarSource + ?Sized>(
    spec: &LanguageSpec,
    base: &G,
) -> Result<LanguageProfile, ConfigError> {
    let grammar = base.language(&spec.grammar).ok_or_else(|| {
        ConfigError::new(format!(
            "language `{}` names grammar `{}`, which deadhead does not ship",
            spec.name, spec.grammar
        ))
    })?;
    let read = |suffix: &str, required: bool| -> Result<Option<String>, ConfigError> {
        let path = spec.queries.join(format!("{}{suffix}", spec.name));
        match fs::read_to_string(&path) {
            Ok(text) => Ok(Some(text)),
            Err(_) if !required && !path.exists() => Ok(None),
            Err(e) => Err(ConfigError::new(format!(
                "language `{}`: cannot read {}: {e}",
                spec.name,
                path.display()
            ))),
        }
    };
    let query = read(".scm", true)?.unwrap_or_default();
    let mut profile = LanguageProfile::new(spec.name.clone(), &[], grammar.language.clone(), query);
    profile.extensions = spec.extensions.iter().cloned().map(Into::into).collect();
    profile.scopes = read(".scopes.scm", false)?.map(Into::into);
    profile.imports = read(".imports.scm", false)?.map(Into::into);
    profile.line_comments.clone_from(&grammar.line_comments);
    profile.block_comment.clone_from(&grammar.block_comment);
    profile.file_opener.clone_from(&grammar.file_opener);
    Ok(profile)
}

// --- Reading one layer ------------------------------------------------------------------

#[derive(Default)]
struct Loader {
    config: Config,
    warnings: Vec<ConfigWarning>,
}

impl Loader {
    fn finish(self) -> Loaded {
        Loaded {
            config: self.config,
            warnings: self.warnings,
            ignored: None,
        }
    }

    fn warn(&mut self, source: &Path, kind: &'static str, name: &str, entry: Option<&str>) {
        self.warnings.push(ConfigWarning {
            source: source.to_owned(),
            kind,
            name: name.to_owned(),
            entry: entry.map(str::to_owned),
        });
    }

    fn apply_text(&mut self, text: &str, source: &Path) -> Result<(), ConfigError> {
        let table: Table = text
            .parse()
            .map_err(|e| ConfigError::new(format!("{}: {e}", source.display())))?;
        for key in CONFIG_KEY_ORDER {
            if let Some(value) = table.get(key) {
                self.apply_key(key, value, source)?;
            }
        }
        for key in table.keys() {
            if !CONFIG_KEY_ORDER.contains(&key.as_str()) {
                self.warn(source, "key", key, None);
            }
        }
        Ok(())
    }

    fn apply_key(&mut self, key: &str, value: &Value, source: &Path) -> Result<(), ConfigError> {
        let c = &mut self.config;
        match key {
            "cut" => c.cut = cut(value, key, source)?,
            "patterns_dir" => c.patterns_dir = Some(config_path(value, key, source)?),
            "ignore" => c.ignore = string_list(value, key, source)?,
            "tests" => c.tests = path_patterns(value, key, source)?,
            "scan_generated" => c.source_limits.scan_generated = boolean(value, key, source)?,
            "scan_vendored" => c.source_limits.scan_vendored = boolean(value, key, source)?,
            "scan_gitignored" => c.source_limits.scan_gitignored = boolean(value, key, source)?,
            "max_file_bytes" => {
                let bytes = integer(value, key, source)?;
                c.source_limits.max_file_bytes = u64::try_from(bytes).unwrap_or(u64::MAX);
            }
            _ => self.apply_table(key, table(value, key, source)?, source)?,
        }
        Ok(())
    }

    fn apply_table(&mut self, key: &str, table: &Table, source: &Path) -> Result<(), ConfigError> {
        match key {
            "clones" => self.apply_clones(table, source),
            "reimplementation" => self.apply_reimplementation(table, source),
            "unreferenced" => self.apply_unreferenced(table, source),
            "low_cohesion" => self.apply_low_cohesion(table, source),
            "bands" => self.apply_bands(table, source),
            "rules" => self.apply_rules(table, source),
            _ => self.apply_declarations(key, table, source),
        }
    }

    /// Each named entry of the `languages`, `libraries`, `scripts` or `patterns` table.
    fn apply_declarations(
        &mut self,
        key: &str,
        entries: &Table,
        source: &Path,
    ) -> Result<(), ConfigError> {
        for (name, entry) in entries {
            let entry = table(entry, &format!("{key}.{name}"), source)?;
            match key {
                "languages" => self.apply_language(name, entry, source)?,
                "libraries" => self.apply_library(name, entry, source)?,
                "scripts" => self.apply_script(name, entry, source)?,
                _ => self.apply_pattern(name, entry, source)?,
            }
        }
        Ok(())
    }

    /// A relational name lands in its own band, a scalar rule's in the overrides, a table in
    /// the language bands, anything else warns and is dropped.
    fn apply_bands(&mut self, table: &Table, source: &Path) -> Result<(), ConfigError> {
        for (name, value) in table {
            if let Value::Table(bands) = value {
                self.apply_language_bands(name, bands, source)?;
            } else if let Some(slot) = self.config.relational.slot(name) {
                *slot = band(value, name, source)?;
            // deadhead-ignore: duplicate -- parallel readers of the [bands] and [rules] tables
            } else if is_scalar_rule(name, &self.config) {
                let band = band(value, name, source)?;
                self.config.bands.insert(name.clone(), band);
            } else {
                self.warn(source, "band", name, None);
            }
        }
        Ok(())
    }

    /// A `[bands.<language>]` table. Only a per-unit rule is judged in one file's language;
    /// a corpus metric reads every language at once, so naming one is an error.
    fn apply_language_bands(
        &mut self,
        language: &str,
        table: &Table,
        source: &Path,
    ) -> Result<(), ConfigError> {
        let entry = format!("bands.{language}");
        for (name, value) in table {
            if is_unit_scalar_rule(name, &self.config) {
                let band = band(value, name, source)?;
                let bands = &mut self.config.language_bands.0;
                bands
                    .entry(language.to_owned())
                    .or_default()
                    .insert(name.clone(), band);
            } else if is_scalar_rule(name, &self.config)
                || RELATIONAL_BANDS.contains(&name.as_str())
            {
                return Err(ConfigError::new(format!(
                    "`[{entry}]` in {} sets `{name}`, a corpus metric; a language's bands set \
                     only per-unit rules",
                    source.display()
                )));
            } else {
                self.warn(source, "band", name, Some(&entry));
            }
        }
        Ok(())
    }

    fn apply_rules(&mut self, table: &Table, source: &Path) -> Result<(), ConfigError> {
        for (name, value) in table {
            // deadhead-ignore: duplicate -- parallel readers of the [bands] and [rules] tables
            if is_rule_name(name, &self.config) {
                let on = boolean(value, name, source)?;
                self.config.rules.insert(name.clone(), on);
            } else {
                self.warn(source, "rule", name, None);
            }
        }
        Ok(())
    }

    /// The library thresholds live here rather than in a table of their own: a `[library]`
    /// a letter away from `[libraries]` is the typo that would silently drop a setting.
    fn apply_clones(&mut self, table: &Table, source: &Path) -> Result<(), ConfigError> {
        let c = &mut self.config.clones;
        let mut unknown = Vec::new();
        for (key, value) in table {
            match key.as_str() {
                "min_size" => c.min_size = integer(value, key, source)?,
                "threshold" => c.threshold = fraction(value, key, source)?,
                "radius_factor" => c.radius_factor = non_negative(value, key, source)?,
                "library_threshold" => c.library_threshold = fraction(value, key, source)?,
                "library_gate_coverage" => c.library_gate_coverage = integer(value, key, source)?,
                "library_anchor_grain" => c.library_anchor_grain = boolean(value, key, source)?,
                _ => unknown.push(key),
            }
        }
        for key in unknown {
            self.warn(source, "clones key", key, None);
        }
        Ok(())
    }

    fn apply_reimplementation(&mut self, table: &Table, source: &Path) -> Result<(), ConfigError> {
        for (key, value) in table {
            if key == "threshold" {
                self.config.reimpl_threshold = fraction(value, key, source)?;
            } else {
                self.warn(source, "reimplementation key", key, None);
            }
        }
        Ok(())
    }

    fn apply_low_cohesion(&mut self, table: &Table, source: &Path) -> Result<(), ConfigError> {
        let floor = &mut self.config.cohesion_floor;
        let mut unknown = Vec::new();
        for (key, value) in table {
            match key.as_str() {
                "min_units" => floor.min_units = integer(value, key, source)?,
                "min_lines" => floor.min_lines = integer(value, key, source)?,
                _ => unknown.push(key),
            }
        }
        for key in unknown {
            self.warn(source, "low_cohesion key", key, None);
        }
        Ok(())
    }

    fn apply_unreferenced(&mut self, table: &Table, source: &Path) -> Result<(), ConfigError> {
        for (key, value) in table {
            if key == "roots" {
                self.config.unreferenced_roots = string_list(value, "unreferenced.roots", source)?;
            } else {
                self.warn(source, "unreferenced key", key, None);
            }
        }
        Ok(())
    }

    /// Only `queries` is required: `grammar` defaults to the language's name, so retuning a
    /// shipped language's queries is a two-line table, and an override of a shipped
    /// language keeps the extensions that one claims.
    fn apply_language(
        &mut self,
        name: &str,
        table: &Table,
        source: &Path,
    ) -> Result<(), ConfigError> {
        let mut grammar = name.to_owned();
        let mut queries = None;
        let mut extensions = Vec::new();
        for (key, value) in table {
            let full = format!("languages.{name}.{key}");
            match key.as_str() {
                "grammar" => grammar = string(value, &full, source)?,
                "queries" => queries = Some(config_path(value, &full, source)?),
                "extensions" => {
                    extensions = string_list(value, &full, source)?
                        .iter()
                        .map(|e| e.trim_start_matches('.').to_lowercase())
                        .collect();
                }
                _ => self.warn(source, "language key", key, Some(name)),
            }
        }
        if names_a_directory(&grammar) {
            return Err(ConfigError::new(format!(
                "language `{name}` in {} names grammar `{grammar}`, a directory; deadhead's \
                 grammars are compiled in and cannot be loaded from disk, so `grammar` must \
                 name a language deadhead ships",
                source.display()
            )));
        }
        let Some(queries) = queries else {
            return Err(ConfigError::new(format!(
                "language `{name}` in {} needs a `queries` directory",
                source.display()
            )));
        };
        self.config.languages.insert(
            name.to_owned(),
            LanguageSpec {
                name: name.to_owned(),
                grammar,
                queries,
                extensions,
            },
        );
        Ok(())
    }

    /// `path` or `paths`, at least one required, with `ignore` optional. Paths expand `~`,
    /// resolve against the config file's own directory, and glob.
    fn apply_library(
        &mut self,
        name: &str,
        table: &Table,
        source: &Path,
    ) -> Result<(), ConfigError> {
        let mut roots = Vec::new();
        let mut ignore = Vec::new();
        for (key, value) in table {
            let full = format!("libraries.{name}.{key}");
            match key.as_str() {
                "path" => {
                    roots.extend(library_dirs(&string(value, &full, source)?, &full, source)?);
                }
                "paths" => {
                    for p in string_list(value, &full, source)? {
                        roots.extend(library_dirs(&p, &full, source)?);
                    }
                }
                "ignore" => ignore.extend(string_list(value, &full, source)?),
                _ => self.warn(source, "library key", key, Some(name)),
            }
        }
        if roots.is_empty() {
            return Err(ConfigError::new(format!(
                "library `{name}` in {} needs a `path` or `paths`",
                source.display()
            )));
        }
        let library = Library::new(name, &roots, ignore).map_err(|e| {
            ConfigError::new(format!("library `{name}` in {}: {e}", source.display()))
        })?;
        upsert(&mut self.config.libraries, library, |l| l.name().to_owned());
        Ok(())
    }

    /// Only `message` is required. A value the author clearly meant to set but got wrong,
    /// an unknown severity, is an error; guessing would be worse than stopping.
    fn apply_pattern(
        &mut self,
        name: &str,
        table: &Table,
        source: &Path,
    ) -> Result<(), ConfigError> {
        let declared = Declaration {
            what: "pattern",
            rule: name,
            source,
        };
        let mut message = String::new();
        let mut shape = Shape::default();
        let mut guard = false;
        for (key, value) in table {
            let full = format!("patterns.{name}.{key}");
            match key.as_str() {
                "message" => message = string(value, &full, source)?,
                "guard" => guard = boolean(value, &full, source)?,
                _ => {
                    if !shape.read(key, value, declared)? {
                        self.warn(source, "pattern key", key, Some(name));
                    }
                }
            }
        }
        if message.is_empty() {
            return Err(ConfigError::new(format!(
                "pattern `{name}` in {} needs a `message`",
                source.display()
            )));
        }
        let kind = match shape.band(declared)? {
            None => PatternKind::Flag,
            Some(band) => PatternKind::Scalar { band },
        };
        let spec = PatternSpec {
            name: name.to_owned(),
            message,
            severity: shape.severity.unwrap_or(Band::Warn),
            kind,
            guard,
            scope: shape.scope.unwrap_or_default(),
        };
        upsert(&mut self.config.patterns, spec, |s| s.name.clone());
        Ok(())
    }

    /// Only `script` is required, a path resolved against this file and read now, so the
    /// hash the scan is keyed by is that of the text that runs. A flag's `severity` defaults
    /// to `warn`, as a pattern's does; a scalar's band decides its severity, so a scalar
    /// naming one is an error.
    fn apply_script(
        &mut self,
        name: &str,
        table: &Table,
        source: &Path,
    ) -> Result<(), ConfigError> {
        let shown = source.display();
        self.check_script_name(name, source)?;
        let mut keys = self.read_script_keys(name, table, source)?;
        keys.check_predicate(name, source)?;
        let Some(path) = keys.path.take() else {
            return Err(ConfigError::new(format!(
                "script `{name}` in {shown} needs a `script` path"
            )));
        };
        let kind = keys.kind(name, source)?;
        let ScriptKeys {
            shape,
            stage,
            description,
            ..
        } = keys;
        let text = fs::read_to_string(&path).map_err(|e| {
            ConfigError::new(format!(
                "script `{name}` in {shown}: cannot read {}: {e}",
                path.display()
            ))
        })?;
        let spec = ScriptSpec {
            name: name.to_owned(),
            kind,
            scope: shape.scope.unwrap_or_default(),
            stage,
            path,
            hash: blake3::hash(text.as_bytes()),
            source: text.into(),
            description,
            origin: source.to_owned(),
        };
        upsert(&mut self.config.scripts, spec, |s| s.name.clone());
        Ok(())
    }

    /// A script's name must be one a `deadhead-ignore` directive can spell, and no other
    /// rule's.
    fn check_script_name(&self, name: &str, source: &Path) -> Result<(), ConfigError> {
        let shown = source.display();
        if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
            return Err(ConfigError::new(format!(
                "script `{name}` in {shown}: a rule name is ASCII letters, digits and `_`, \
                 the names a `deadhead-ignore` directive can spell"
            )));
        }
        if is_taken(name, &self.config.patterns) {
            return Err(ConfigError::new(format!(
                "script `{name}` in {shown} takes the name of a built-in rule, a relational \
                 metric or a pattern"
            )));
        }
        Ok(())
    }

    /// The keys of script `name`'s table, warning on any it does not know.
    fn read_script_keys<'t>(
        &mut self,
        name: &str,
        table: &'t Table,
        source: &Path,
    ) -> Result<ScriptKeys<'t>, ConfigError> {
        let declared = Declaration {
            what: "script",
            rule: name,
            source,
        };
        let mut keys = ScriptKeys::default();
        for (key, value) in table {
            match key.as_str() {
                "script" => {
                    keys.path = Some(config_path(
                        value,
                        &format!("scripts.{name}.script"),
                        source,
                    )?);
                }
                "description" => {
                    let full = format!("scripts.{name}.description");
                    keys.description = Some(string(value, &full, source)?);
                }
                "stage" => {
                    let stages = ["file", "corpus", "predicate"];
                    keys.stage = match declared_symbol(value, &stages, key, declared)? {
                        "corpus" => ScriptStage::Corpus,
                        "predicate" => ScriptStage::Predicate,
                        _ => ScriptStage::File,
                    };
                }
                _ if keys.shape.read(key, value, declared)? => {
                    keys.shape_key.get_or_insert(key);
                }
                _ => self.warn(source, "script key", key, Some(name)),
            }
        }
        Ok(keys)
    }
}

/// What a script declaration's table says, before the checks that span several keys.
#[derive(Default)]
struct ScriptKeys<'t> {
    shape: Shape,
    /// The first shape key the table names, which a predicate must not.
    shape_key: Option<&'t String>,
    path: Option<PathBuf>,
    stage: ScriptStage,
    description: Option<String>,
}

impl ScriptKeys<'_> {
    /// A predicate reports nothing of its own, so it names no shape key.
    fn check_predicate(&self, name: &str, source: &Path) -> Result<(), ConfigError> {
        match (self.stage, self.shape_key) {
            (ScriptStage::Predicate, Some(key)) => Err(ConfigError::new(format!(
                "script `{name}` in {} is a predicate, which reports nothing of its own \
                 and cannot carry a `{key}`",
                source.display()
            ))),
            _ => Ok(()),
        }
    }

    /// The kind of rule script `name` declares. A flag's `severity` defaults to `warn`; a
    /// scalar's band sets its severity, and a corpus pass reads no units so names no scope.
    fn kind(&self, name: &str, source: &Path) -> Result<RuleKind, ConfigError> {
        let shown = source.display();
        let kind = match (
            self.shape.band(Declaration {
                what: "script",
                rule: name,
                source,
            })?,
            self.shape.severity,
        ) {
            (None, severity) => RuleKind::Flag {
                severity: severity.unwrap_or(Band::Warn),
            },
            (Some(band), None) => RuleKind::Scalar { band },
            (Some(_), Some(_)) => {
                return Err(ConfigError::new(format!(
                    "script `{name}` in {shown} is a scalar, whose band sets its severity, \
                     and cannot carry a `severity`"
                )));
            }
        };
        if self.stage == ScriptStage::Corpus && self.shape.scope.is_some() {
            return Err(ConfigError::new(format!(
                "script `{name}` in {shown} is a corpus pass, which reads no units of its own \
                 and cannot carry a `scope`"
            )));
        }
        Ok(kind)
    }
}

/// A pattern or script declaration being read, as its errors name it: what it declares, its
/// name and the file declaring it.
#[derive(Clone, Copy)]
struct Declaration<'a> {
    what: &'a str,
    rule: &'a str,
    source: &'a Path,
}

impl fmt::Display for Declaration<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{} `{}` in {}",
            self.what,
            self.rule,
            self.source.display()
        )
    }
}

/// The keys a pattern and a script declaration share: what the rule reports and which
/// units it reads.
#[derive(Default)]
struct Shape {
    severity: Option<Band>,
    scalar: bool,
    band: Option<BandPair>,
    /// `None` when the declaration names no scope, which a corpus pass must not.
    scope: Option<UnitScope>,
}

impl Shape {
    /// Reads `key` of `declared`, returning whether it is a shape key.
    fn read(
        &mut self,
        key: &str,
        value: &Value,
        declared: Declaration<'_>,
    ) -> Result<bool, ConfigError> {
        let symbol = |allowed| declared_symbol(value, allowed, key, declared);
        let Declaration { what, rule, source } = declared;
        match key {
            // deadhead-ignore: duplicate -- two enum-valued keys read the same way
            "severity" => {
                self.severity = Some(match symbol(&["warn", "high"])? {
                    "high" => Band::High,
                    _ => Band::Warn,
                });
            }
            "kind" => self.scalar = symbol(&["flag", "scalar"])? == "scalar",
            "band" => self.band = Some(band(value, &format!("{what}s.{rule}.{key}"), source)?),
            // deadhead-ignore: duplicate -- two enum-valued keys read the same way
            "scope" => {
                self.scope = Some(match symbol(&["any", "callable"])? {
                    "callable" => UnitScope::Callable,
                    _ => UnitScope::Any,
                });
            }
            _ => return Ok(false),
        }
        Ok(true)
    }

    /// The band of a scalar, `None` for a flag. A flag naming a band, a scalar without one,
    /// or a band starting below 1, which would score a unit holding nothing, is an error.
    fn band(&self, declared: Declaration<'_>) -> Result<Option<BandPair>, ConfigError> {
        match (self.scalar, self.band) {
            (false, None) => Ok(None),
            (false, Some(_)) => Err(ConfigError::new(format!(
                "{declared} is a flag and cannot carry a `band`"
            ))),
            (true, None) => Err(ConfigError::new(format!(
                "{declared} is a scalar and needs a `band`"
            ))),
            (true, Some((lo, _))) if lo < 1 => Err(ConfigError::new(format!(
                "band for {declared} must start at 1 or higher, got {lo}"
            ))),
            (true, Some(band)) => Ok(Some(band)),
        }
    }
}

/// Replaces the entry of the same name, or inserts in name order.
fn upsert<T>(items: &mut Vec<T>, item: T, name: impl Fn(&T) -> String) {
    let key = name(&item);
    match items.binary_search_by(|x| name(x).cmp(&key)) {
        Ok(i) => items[i] = item,
        Err(i) => items.insert(i, item),
    }
}

impl Config {
    /// Whether a pattern or script declared so far reports `name` as a scalar, counting
    /// only scripts of `stage` when given.
    fn is_scalar_declared(&self, name: &str, stage: Option<ScriptStage>) -> bool {
        let pattern =
            |p: &PatternSpec| p.name == name && matches!(p.kind, PatternKind::Scalar { .. });
        let script = |s: &ScriptSpec| match stage {
            Some(stage) => s.declares_scalar(name, stage),
            None => s.name == name && matches!(s.kind, RuleKind::Scalar { .. }),
        };
        self.patterns.iter().any(pattern) || self.scripts.iter().any(script)
    }

    /// Whether a pattern or a script other than a predicate declared so far reports `name`.
    fn is_rule_declared(&self, name: &str) -> bool {
        let script = |s: &ScriptSpec| s.name == name && s.stage != ScriptStage::Predicate;
        self.patterns.iter().any(|p| p.name == name) || self.scripts.iter().any(script)
    }
}

/// Every scalar rule, built-in or optional, plus the scalar patterns and scripts declared
/// so far.
fn is_scalar_rule(name: &str, config: &Config) -> bool {
    is_builtin_scalar(name) || config.is_scalar_declared(name, None)
}

fn is_builtin_scalar(name: &str) -> bool {
    BUILTIN_RULES
        .iter()
        .chain(&OPTIONAL_RULES)
        .any(|r| r.name() == name && matches!(r.kind(), RuleKind::Scalar { .. }))
}

/// Every scalar rule a scan judges unit by unit: built-in or optional, plus the scalar
/// patterns and file-stage scripts declared so far.
fn is_unit_scalar_rule(name: &str, config: &Config) -> bool {
    is_builtin_scalar(name) || config.is_scalar_declared(name, Some(ScriptStage::File))
}

/// Every rule a `[rules]` key may toggle: built-in or optional, the toggleable corpus
/// passes, and the patterns and scripts declared so far, predicates aside.
fn is_rule_name(name: &str, config: &Config) -> bool {
    let rule = BUILTIN_RULES
        .iter()
        .chain(&OPTIONAL_RULES)
        .any(|r| r.name() == name);
    rule || TOGGLEABLE_RELATIONAL.contains(&name) || config.is_rule_declared(name)
}

/// Whether a built-in or optional rule, a relational metric or a pattern already reports
/// under `name`, so a script declaring it would make two rules share one metric.
fn is_taken(name: &str, patterns: &[PatternSpec]) -> bool {
    BUILTIN_RULES
        .iter()
        .chain(&OPTIONAL_RULES)
        .any(|r| r.name() == name)
        || RELATIONAL_METRICS.contains(&name)
        || patterns.iter().any(|p| p.name == name)
}

/// Whether a `grammar` value names a path rather than a language: Dendro.jl loaded a
/// grammar repository from one, which a statically linked grammar set cannot.
fn names_a_directory(grammar: &str) -> bool {
    grammar.contains(['/', '\\']) || grammar.starts_with(['.', '~'])
}

// --- Coercing values ---------------------------------------------------------------------

fn float(value: &Value, key: &str, source: &Path) -> Result<f64, ConfigError> {
    match value {
        Value::Float(f) => Ok(*f),
        #[expect(
            clippy::cast_precision_loss,
            reason = "a config number is far below 2^52"
        )]
        Value::Integer(i) => Ok(*i as f64),
        _ => Err(ConfigError::new(format!(
            "`{key}` in {} must be a number, got {value}",
            source.display()
        ))),
    }
}

/// A number from 0 to 1, such as a percentile cut or a similarity threshold. Outside that
/// range the reading it tunes fires on everything or on nothing.
fn fraction(value: &Value, key: &str, source: &Path) -> Result<f64, ConfigError> {
    let f = float(value, key, source)?;
    if (0.0..=1.0).contains(&f) {
        return Ok(f);
    }
    Err(ConfigError::new(format!(
        "`{key}` in {} must be between 0 and 1, got {value}",
        source.display()
    )))
}

/// A percentile cutoff: 0 or more, where above 1 no percentile reaches it and only the
/// absolute bands fire. A negative cut equals 0 and a NaN one silently fires nothing.
fn cut(value: &Value, key: &str, source: &Path) -> Result<f64, ConfigError> {
    let f = float(value, key, source)?;
    if f >= 0.0 {
        return Ok(f);
    }
    Err(ConfigError::new(format!(
        "`{key}` in {} must be 0 or more, got {value}",
        source.display()
    )))
}

/// A finite number of 0 or more.
fn non_negative(value: &Value, key: &str, source: &Path) -> Result<f64, ConfigError> {
    let f = float(value, key, source)?;
    if f.is_finite() && f >= 0.0 {
        return Ok(f);
    }
    Err(ConfigError::new(format!(
        "`{key}` in {} must be a non-negative number, got {value}",
        source.display()
    )))
}

fn integer(value: &Value, key: &str, source: &Path) -> Result<usize, ConfigError> {
    match value {
        Value::Integer(i) => usize::try_from(*i).map_err(|_| {
            ConfigError::new(format!(
                "`{key}` in {} must be a non-negative integer, got {value}",
                source.display()
            ))
        }),
        _ => Err(ConfigError::new(format!(
            "`{key}` in {} must be an integer, got {value}",
            source.display()
        ))),
    }
}

fn boolean(value: &Value, key: &str, source: &Path) -> Result<bool, ConfigError> {
    value.as_bool().ok_or_else(|| {
        ConfigError::new(format!(
            "`{key}` in {} must be true or false, got {value}",
            source.display()
        ))
    })
}

fn table<'v>(value: &'v Value, key: &str, source: &Path) -> Result<&'v Table, ConfigError> {
    value
        .as_table()
        .ok_or_else(|| ConfigError::new(format!("`{key}` in {} must be a table", source.display())))
}

fn string(value: &Value, key: &str, source: &Path) -> Result<String, ConfigError> {
    value.as_str().map(str::to_owned).ok_or_else(|| {
        ConfigError::new(format!(
            "`{key}` in {} must be a string, got {value}",
            source.display()
        ))
    })
}

/// An array of gitignore-style patterns, each checked to compile.
fn path_patterns(value: &Value, key: &str, source: &Path) -> Result<Vec<String>, ConfigError> {
    let patterns = string_list(value, key, source)?;
    IgnoreSet::new(&patterns)
        .map_err(|e| ConfigError::new(format!("`{key}` in {}: {e}", source.display())))?;
    Ok(patterns)
}

fn string_list(value: &Value, key: &str, source: &Path) -> Result<Vec<String>, ConfigError> {
    let error = || {
        ConfigError::new(format!(
            "`{key}` in {} must be an array of strings, got {value}",
            source.display()
        ))
    };
    value
        .as_array()
        .ok_or_else(error)?
        .iter()
        .map(|s| s.as_str().map(str::to_owned).ok_or_else(error))
        .collect()
}

/// A `[warn, high]` array.
fn band(value: &Value, name: &str, source: &Path) -> Result<BandPair, ConfigError> {
    if let Some([Value::Integer(lo), Value::Integer(hi)]) = value.as_array().map(Vec::as_slice)
        && let (Ok(lo), Ok(hi)) = (usize::try_from(*lo), usize::try_from(*hi))
    {
        if lo > hi {
            return Err(ConfigError::new(format!(
                "band `{name}` in {} must have warn at or below high, got {value}",
                source.display()
            )));
        }
        return Ok((lo, hi));
    }
    Err(ConfigError::new(format!(
        "band `{name}` in {} must be two integers [warn, high], got {value}",
        source.display()
    )))
}

/// One of a fixed set of words. Unlike an unknown key, a bad value is an error.
fn declared_symbol<'w>(
    value: &Value,
    allowed: &[&'w str],
    key: &str,
    declared: Declaration<'_>,
) -> Result<&'w str, ConfigError> {
    let Some(word) = value.as_str() else {
        return Err(ConfigError::new(format!(
            "`{key}` for {declared} must be a string, got {value}"
        )));
    };
    allowed.iter().copied().find(|a| *a == word).ok_or_else(|| {
        let names: Vec<_> = allowed.iter().map(|a| format!("`{a}`")).collect();
        ConfigError::new(format!(
            "`{key}` for {declared} must be one of {}, got `{word}`",
            names.join(", ")
        ))
    })
}

/// A path read from a config file, resolved against that file's own directory: `deadhead`
/// may run from any subdirectory, so a relative path stored verbatim would resolve against
/// whichever one the caller happened to be in.
fn config_path(value: &Value, key: &str, source: &Path) -> Result<PathBuf, ConfigError> {
    Ok(resolve_against(
        Path::new(&string(value, key, source)?),
        source,
    ))
}

fn resolve_against(path: &Path, source: &Path) -> PathBuf {
    if path.is_absolute() {
        path.to_owned()
    } else {
        slash_separated(&normalize(
            &source.parent().unwrap_or(Path::new("")).join(path),
        ))
    }
}

/// The directories a configured library path names. A `*` in a component expands as a
/// filesystem glob, which is what lets a depot path survive a version bump. `**` is refused:
/// recursive globbing over a package depot indexes gigabytes by accident. A path matching
/// nothing is an error, unlike an unknown key: a library resolving to nothing silently
/// turns its gate off.
fn library_dirs(raw: &str, key: &str, source: &Path) -> Result<Vec<PathBuf>, ConfigError> {
    let shown = source.display();
    if raw.contains("**") {
        return Err(ConfigError::new(format!(
            "`{key}` in {shown} may use one `*` per path component, not `**`"
        )));
    }
    let path = resolve_against(&expand_home(Path::new(raw)), source);
    let mut parts = path.components();
    let mut dirs: Vec<PathBuf> = parts
        .next()
        .map(|c| PathBuf::from(c.as_os_str()))
        .into_iter()
        .collect();
    for part in parts {
        let part = part.as_os_str().to_string_lossy();
        let mut next = Vec::new();
        for dir in &dirs {
            next.extend(glob_entries(dir, &part, key, source)?);
        }
        dirs = next;
    }
    dirs.retain(|d| d.is_dir());
    if dirs.is_empty() {
        return Err(ConfigError::new(format!(
            "`{key}` in {shown} matched no directory: {}",
            path.display()
        )));
    }
    Ok(dirs)
}

/// The entries of `dir` one path component names, in name order. A component without a `*`
/// is taken literally, so a path that never globs costs no directory listing.
fn glob_entries(
    dir: &Path,
    part: &str,
    key: &str,
    source: &Path,
) -> Result<Vec<PathBuf>, ConfigError> {
    if !part.contains('*') {
        return Ok(vec![dir.join(part)]);
    }
    if !dir.is_dir() {
        return Ok(Vec::new());
    }
    let shown = source.display();
    let glob =
        separator_glob(part).map_err(|e| ConfigError::new(format!("`{key}` in {shown}: {e}")))?;
    let mut names: Vec<_> = fs::read_dir(dir)
        .and_then(Iterator::collect::<Result<Vec<_>, _>>)
        .map_err(|e| ConfigError::new(format!("`{key}` in {shown}: {}: {e}", dir.display())))?
        .into_iter()
        .map(|e| e.file_name())
        .collect();
    names.sort();
    Ok(names
        .into_iter()
        .filter(|n| glob.is_match(Path::new(n)))
        .map(|n| dir.join(n))
        .collect())
}
