//! Rules a project writes as scripts. A `[scripts.<name>]` table declares the rule, its
//! kind and the script that measures it; a [`ScriptHost`] turns the declaration into a
//! [`Rule`] the scan runs like a built-in, a corpus pass, or a predicate pattern queries
//! call, or declines it. `deadhead-core` runs no script itself, so a scan that meets a
//! declaration with no host to run it fails rather than dropping the rule, and a declined
//! one is reported as skipped.

use std::fmt;
use std::path::PathBuf;
use std::sync::Arc;

use serde::{Deserialize, Serialize, Serializer};

use crate::config::Config;
use crate::corpus_cx::CorpusCx;
use crate::predicates::{Declined, Predicate, PredicateRegistry};
use crate::report::{Finding, FindingKind, Location};
use crate::rules::{Rule, RuleError, RuleKind, RuleSet, UnitScope};
use crate::scoring::{Scored, scored_findings};
use crate::suppress::is_suppressed;

/// One `[scripts.<name>]` declaration, with the script's text as the config read it. The
/// text is read once, when the config loads, so the hash a digest is keyed by is the hash
/// of the text that runs.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ScriptSpec {
    pub name: String,
    pub kind: RuleKind,
    pub scope: UnitScope,
    pub stage: ScriptStage,
    /// The script's path, absolute or resolved against the declaring config file.
    pub path: PathBuf,
    #[serde(serialize_with = "hex")]
    pub hash: blake3::Hash,
    #[serde(skip)]
    pub source: Arc<str>,
    /// What the rule reports, as its declaration words it. Kept out of the serialised
    /// form, which the config fingerprint hashes, so rewording it keeps every digest.
    #[serde(skip)]
    pub description: Option<String>,
    /// The config file that declared it, so a trust check can tell a repo's script from a
    /// user-global one.
    #[serde(skip)]
    pub origin: PathBuf,
}

/// When a script runs: per file as a rule, once over the whole corpus as a pass, or per
/// match as a predicate a pattern query calls as `#<name>?`. A predicate reports nothing of
/// its own, so its spec's kind and scope are never read.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ScriptStage {
    #[default]
    File,
    Corpus,
    Predicate,
}

impl ScriptSpec {
    /// The name a pattern query calls a predicate script by.
    pub fn predicate_name(&self) -> String {
        format!("{}?", self.name)
    }
}

// deadhead-ignore: unreferenced -- serde names it in a string attribute
fn hex<S: Serializer>(hash: &blake3::Hash, s: S) -> Result<S::Ok, S::Error> {
    s.serialize_str(&hash.to_hex())
}

/// What a host makes of one declaration: the rule or pass to run, the same run under an
/// opt-in that waived the host's usual check, with the reason, or the reason it will not
/// run the script, such as a repository script nobody has trusted.
pub enum Hosted<T> {
    Run(T),
    OptedIn(T, String),
    Skipped(String),
}

/// What runs a script. `rule` loads a per-file script and returns the rule over it, `pass` a
/// corpus pass's, `predicate` a query predicate's; each declines it with a reason or fails
/// with an error naming the declaration and the script. `bundled` loads the script a
/// built-in rule named `name` is measured by, which ships with the host and so is never
/// declined.
pub trait ScriptHost: Sync {
    fn rule(&self, spec: &ScriptSpec) -> Result<Hosted<Arc<dyn Rule>>, RuleError>;
    fn bundled(&self, name: &str, kind: RuleKind) -> Result<Arc<dyn Rule>, RuleError>;
    fn pass(&self, spec: &ScriptSpec) -> Result<Hosted<Arc<dyn ScriptPass>>, RuleError>;
    fn predicate(&self, spec: &ScriptSpec) -> Result<Hosted<Arc<dyn Predicate>>, RuleError>;
}

/// A corpus pass a script declares. It reads the corpus once, after every file is digested,
/// and returns readings; the scan scores, suppresses and scopes them as it does a built-in
/// pass's, under the declaration's name and shape.
pub trait ScriptPass: Send + Sync {
    fn read(&self, cx: &CorpusCx<'_>) -> Result<Vec<PassReading>, RuleError>;
}

/// One reading of a scripted pass: a scalar's value, `None` for a flag, and the sites it
/// names, the first being the one a directive covers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PassReading {
    pub value: Option<usize>,
    pub sites: Vec<PassSite>,
}

/// A site in the scanned corpus: the index of its file in [`CorpusCx::files`], a 1-based
/// line, the unit it names (or `""`) and the evidence label (or `""`). A file is named by
/// index, so a pass can only ever report a file the scan read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PassSite {
    pub file: usize,
    pub line: usize,
    pub unit: String,
    pub label: String,
}

/// A pass its host agreed to run, with the declaration it reports under.
#[derive(Clone)]
pub struct ScriptedPass {
    pub spec: ScriptSpec,
    pub pass: Arc<dyn ScriptPass>,
}

/// A scripted pass's readings reach the percentile once it returns this many, the floor most
/// built-in corpus passes read their percentile at.
pub const MIN_PASS_READINGS: usize = 5;

impl ScriptedPass {
    /// The pass's findings over `cx`, each reading scored as [`scored_findings`] scores a
    /// built-in's (a scalar) or reported at the declared severity (a flag), and marked when
    /// a directive in the file of its first site accepts it. A reading whose shape does not
    /// fit the declaration is an error naming the pass, as a script error is.
    pub fn findings(&self, cx: &CorpusCx<'_>) -> Result<Vec<Finding>, RuleError> {
        let name = self.spec.name.as_str();
        let mut scored = Vec::new();
        let mut out = Vec::new();
        for (i, reading) in self.pass.read(cx)?.into_iter().enumerate() {
            let (anchor, locations) = self.locations(cx, i, reading.sites)?;
            let directives = &cx.files[anchor].suppressions().directives;
            match (self.spec.kind, reading.value) {
                (RuleKind::Scalar { .. }, Some(value)) => scored.push(Scored {
                    directives,
                    value,
                    locations,
                }),
                (RuleKind::Flag { severity }, None) => out.push(Finding {
                    metric: name.to_owned(),
                    kind: FindingKind::Flag,
                    value: None,
                    absolute: severity,
                    percentile: None,
                    suppressed: is_suppressed(directives, locations[0].line, name),
                    locations,
                    distance: None,
                }),
                (RuleKind::Scalar { .. }, None) => {
                    return Err(self.error(format!("reading {i} of a scalar pass has no value")));
                }
                (RuleKind::Flag { .. }, Some(v)) => {
                    return Err(self.error(format!(
                        "reading {i} of a flag pass has a value ({v}); a flag has none"
                    )));
                }
            }
        }
        if let RuleKind::Scalar { band } = self.spec.kind {
            let reading = cx.reading(band, MIN_PASS_READINGS);
            out = cx.keep_withheld(scored_findings(name, scored, &reading, 0));
        }
        Ok(out)
    }

    /// Reading `i`'s sites as locations, never empty, with the index of the file the first
    /// names.
    fn locations(
        &self,
        cx: &CorpusCx<'_>,
        i: usize,
        sites: Vec<PassSite>,
    ) -> Result<(usize, Vec<Location>), RuleError> {
        let Some(anchor) = sites.first().map(|s| s.file) else {
            return Err(self.error(format!("reading {i} names no site")));
        };
        let locations = sites
            .into_iter()
            .map(|site| {
                let Some(f) = cx.files.get(site.file) else {
                    return Err(self.error(format!(
                        "reading {i} names file {}, and the corpus holds {}",
                        site.file,
                        cx.files.len()
                    )));
                };
                if site.line == 0 {
                    return Err(self.error(format!("reading {i} names line 0; lines start at 1")));
                }
                Ok(Location {
                    label: site.label,
                    ..Location::new(f.path().to_string_lossy(), site.line, site.unit)
                })
            })
            .collect::<Result<_, _>>()?;
        Ok((anchor, locations))
    }

    fn error(&self, message: String) -> RuleError {
        RuleError::pass(&self.spec, message)
    }
}

/// A scripted rule a report lists beside its findings, for the reason `kind` names.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct ScriptNote<K> {
    pub rule: String,
    pub script: PathBuf,
    pub reason: String,
    #[serde(skip)]
    pub kind: K,
}

/// A script its host declined to run, so it measured nothing. A report lists it, since a
/// rule that never ran would otherwise read as a clean result.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct Skipped;

/// A script its host ran only under an opt-in that waived its usual check, such as a run
/// trusting a repository whose scripts nobody has reviewed. A report lists it, so a run
/// that executed unreviewed code says so.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct OptedIn;

pub type SkippedScript = ScriptNote<Skipped>;
pub type OptedInScript = ScriptNote<OptedIn>;

impl fmt::Display for SkippedScript {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "rule `{}` (script {}) did not run: {}",
            self.rule,
            self.script.display(),
            self.reason
        )
    }
}

impl fmt::Display for OptedInScript {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "rule `{}` (script {}) ran without recorded trust: {}",
            self.rule,
            self.script.display(),
            self.reason
        )
    }
}

/// The rules a config's scripts declare, the ones the host declined, and the ones it ran
/// only under an opt-in.
#[derive(Default)]
pub struct ScriptRules {
    pub rules: RuleSet,
    pub skipped: Vec<SkippedScript>,
    pub opted_in: Vec<OptedInScript>,
}

/// The corpus passes a config's scripts declare, the ones the host declined, and the ones
/// it ran only under an opt-in.
#[derive(Default)]
pub struct ScriptPasses {
    pub passes: Vec<ScriptedPass>,
    pub skipped: Vec<SkippedScript>,
    pub opted_in: Vec<OptedInScript>,
}

/// The predicates a config's scripts declare, registered over the registry a scan was
/// given; the ones the host declined, marked declined there so a query calling one still
/// compiles; and the ones it ran only under an opt-in.
pub struct ScriptPredicates {
    pub registry: Arc<PredicateRegistry>,
    pub skipped: Vec<SkippedScript>,
    pub opted_in: Vec<OptedInScript>,
}

/// `base` with `config`'s predicate scripts added through `host`, each under
/// [`ScriptSpec::predicate_name`]. `base` itself is shared unchanged when the config
/// declares none.
pub fn script_predicates(
    config: &Config,
    host: Option<&dyn ScriptHost>,
    base: &Arc<PredicateRegistry>,
) -> Result<ScriptPredicates, RuleError> {
    let loaded = hosted(config, host, ScriptStage::Predicate, |host, spec| {
        host.predicate(spec)
    })?;
    let registry = if loaded.run.is_empty() && loaded.skipped.is_empty() {
        Arc::clone(base)
    } else {
        let mut registry = (**base).clone();
        for (spec, predicate) in loaded.run {
            registry.insert(spec.predicate_name(), predicate);
        }
        for s in &loaded.skipped {
            let declined = Declined {
                script: s.script.clone(),
                reason: s.reason.clone(),
            };
            registry.decline(format!("{}?", s.rule), declined);
        }
        Arc::new(registry)
    };
    Ok(ScriptPredicates {
        registry,
        skipped: loaded.skipped,
        opted_in: loaded.opted_in,
    })
}

/// The rules `config`'s per-file scripts declare, through `host`: each one `[rules]` leaves
/// on, with a scalar's band replaced where `[bands]` sets one. A declaration with no host to
/// run it is an error, since dropping it would report a clean scan for a rule that never ran.
pub fn script_rules(
    config: &Config,
    host: Option<&dyn ScriptHost>,
) -> Result<ScriptRules, RuleError> {
    let loaded = hosted(config, host, ScriptStage::File, |host, spec| {
        host.rule(spec)
    })?;
    Ok(ScriptRules {
        rules: loaded.run.into_iter().map(|(_, rule)| rule).collect(),
        skipped: loaded.skipped,
        opted_in: loaded.opted_in,
    })
}

/// The corpus passes `config`'s scripts declare, through `host`, resolved as
/// [`script_rules`] resolves rules.
pub fn script_passes(
    config: &Config,
    host: Option<&dyn ScriptHost>,
) -> Result<ScriptPasses, RuleError> {
    let loaded = hosted(config, host, ScriptStage::Corpus, |host, spec| {
        host.pass(spec)
    })?;
    Ok(ScriptPasses {
        passes: loaded
            .run
            .into_iter()
            .map(|(spec, pass)| ScriptedPass { spec, pass })
            .collect(),
        skipped: loaded.skipped,
        opted_in: loaded.opted_in,
    })
}

/// The declarations of `stage` that `[rules]` leaves on, banded by `[bands]`, each loaded by
/// `load` or declined, with those that loaded only under an opt-in listed too.
struct Loaded<T> {
    run: Vec<(ScriptSpec, T)>,
    skipped: Vec<SkippedScript>,
    opted_in: Vec<OptedInScript>,
}

fn hosted<T>(
    config: &Config,
    host: Option<&dyn ScriptHost>,
    stage: ScriptStage,
    load: impl Fn(&dyn ScriptHost, &ScriptSpec) -> Result<Hosted<T>, RuleError>,
) -> Result<Loaded<T>, RuleError> {
    let mut loaded = Loaded {
        run: Vec::new(),
        skipped: Vec::new(),
        opted_in: Vec::new(),
    };
    for spec in config.scripts().iter().filter(|s| s.stage == stage) {
        if !config.rule_enabled(&spec.name, true) {
            continue;
        }
        let Some(host) = host else {
            return Err(no_host(spec));
        };
        let mut spec = spec.clone();
        if let (RuleKind::Scalar { .. }, Some(&band)) = (spec.kind, config.bands().get(&spec.name))
        {
            spec.kind = RuleKind::Scalar { band };
        }
        match load(host, &spec)? {
            Hosted::Run(t) => loaded.run.push((spec, t)),
            Hosted::OptedIn(t, reason) => {
                loaded.opted_in.push(OptedInScript {
                    rule: spec.name.clone(),
                    script: spec.path.clone(),
                    reason,
                    kind: OptedIn,
                });
                loaded.run.push((spec, t));
            }
            Hosted::Skipped(reason) => loaded.skipped.push(SkippedScript {
                rule: spec.name,
                script: spec.path,
                reason,
                kind: Skipped,
            }),
        }
    }
    Ok(loaded)
}

/// The error a scan with no script host to run `spec` fails with, worded for its stage.
fn no_host(spec: &ScriptSpec) -> RuleError {
    let (name, script) = (spec.name.clone(), spec.path.clone());
    let message = "this scan was given no script host to run it".to_owned();
    match spec.stage {
        ScriptStage::File => RuleError::Script {
            rule: name,
            script,
            message,
        },
        ScriptStage::Corpus => RuleError::Pass {
            pass: name,
            script,
            message,
        },
        ScriptStage::Predicate => RuleError::Predicate {
            predicate: spec.predicate_name(),
            script,
            message,
        },
    }
}

/// The names of the corpus passes `config` declares and `[rules]` leaves on, run or
/// declined: names a `deadhead-ignore` directive may spell.
pub fn pass_names(config: &Config) -> Vec<String> {
    config
        .scripts()
        .iter()
        .filter(|s| s.stage == ScriptStage::Corpus && config.rule_enabled(&s.name, true))
        .map(|s| s.name.clone())
        .collect()
}
