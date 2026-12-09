//! Lint rules as values. A rule pairs a metric name with what measures it, so the active
//! rule set is a value a scan carries rather than a fixed set of constants. The built-ins
//! wrap the metrics and flags, some of the flags as scripts a [`ScriptHost`] bundles; a
//! caller appends their own.

use std::cell::OnceCell;
use std::collections::BTreeSet;
use std::ops::Index;
use std::path::PathBuf;
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::flags::broad_catches;
use crate::flat_tree::NodeId;
use crate::graph_edges::callees_by_unit;
use crate::metrics::{
    boolean_complexity, cognitive_complexity, cyclomatic, function_length, local_count,
    nesting_depth, npath, parameter_count, return_count,
};
use crate::predicates::next_run;
use crate::query_index::Unit;
use crate::report::{Band, FindingKind};
use crate::scripts::{ScriptHost, ScriptSpec};
use crate::units::FileView;

/// What a rule reports. A scalar carries its `(warn, high)` band and is scored against it
/// and the corpus percentile. A flag reports presence at the absolute `severity` its
/// findings carry: every built-in flag is `High`, which puts it in the error floor.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum RuleKind {
    Scalar { band: (usize, usize) },
    Flag { severity: Band },
}

impl RuleKind {
    // deadhead-ignore: low_cohesion -- the rule catalogue: independent rule kinds and set helpers
    pub fn finding_kind(self) -> FindingKind {
        match self {
            Self::Scalar { .. } => FindingKind::Scalar,
            Self::Flag { .. } => FindingKind::Flag,
        }
    }
}

/// Which units a scalar rule measures. A `Callable` rule asks about a definition, its
/// signature or the distance to a boundary an author drew, and top-level code has neither,
/// so a band calibrated on definitions is never read there.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum UnitScope {
    #[default]
    Any,
    Callable,
}

/// One rule's reading of a file. A scalar gives one value per unit, indexed as
/// [`FileView::units`]; a value for a unit its scope excludes is never read. A flag gives
/// the nodes it fires at, one finding each.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Measure {
    Units(Vec<usize>),
    Hits(Vec<NodeId>),
}

/// One lint rule. `name` is the metric its findings report under and the name an inline
/// `deadhead-ignore` accepts. `measure` reads a whole file at once, so a rule needing a
/// file-wide pass, such as the callee sets, pays for it once rather than per unit. A rule
/// read from a script reports the script's content hash, which a digest is keyed by.
pub trait Rule: Send + Sync {
    fn name(&self) -> &str;
    fn kind(&self) -> RuleKind;
    fn scope(&self) -> UnitScope;
    fn measure(&self, cx: &RuleCx<'_>) -> Result<Measure, RuleError>;

    fn script_hash(&self) -> Option<blake3::Hash> {
        None
    }
}

/// The per-file context rules measure against: the file's view, plus readings several
/// rules or units share, computed on first use.
pub struct RuleCx<'a> {
    view: FileView<'a>,
    run: u64,
    callees: OnceCell<Vec<BTreeSet<&'a str>>>,
}

impl<'a> RuleCx<'a> {
    pub fn new(view: FileView<'a>) -> Self {
        Self {
            view,
            run: next_run(),
            callees: OnceCell::new(),
        }
    }

    pub fn view(&self) -> &FileView<'a> {
        &self.view
    }

    /// A number naming this context's view and no other, so a script host can keep what it
    /// built for the file from one rule to the next.
    pub fn run(&self) -> u64 {
        self.run
    }

    /// Each unit's distinct callee names, as [`callees_by_unit`] computes them.
    pub fn callees(&self) -> &[BTreeSet<&'a str>] {
        self.callees.get_or_init(|| callees_by_unit(&self.view))
    }
}

/// Whether `rule` measures `unit`: every unit for an `Any` rule, only a definition for a
/// `Callable` one.
pub fn applies(rule: &dyn Rule, view: &FileView<'_>, unit: &Unit) -> bool {
    scope_applies(rule.scope(), view, unit)
}

fn scope_applies(scope: UnitScope, view: &FileView<'_>, unit: &Unit) -> bool {
    scope == UnitScope::Any || view.is_callable(unit)
}

/// The active rules of one kind, in order.
pub fn rules_of_kind(
    rules: &[Arc<dyn Rule>],
    kind: FindingKind,
) -> impl Iterator<Item = &Arc<dyn Rule>> {
    rules
        .iter()
        .filter(move |r| r.kind().finding_kind() == kind)
}

/// A rule set as a scan carries it.
pub type RuleSet = Vec<Arc<dyn Rule>>;

type UnitValue = fn(&RuleCx<'_>, usize) -> usize;
type FlagHits = fn(&FileView<'_>) -> Vec<NodeId>;

#[derive(Clone, Copy)]
enum BuiltinMeasure {
    Scalar {
        band: (usize, usize),
        scope: UnitScope,
        value: UnitValue,
    },
    Flag(FlagHits),
    /// A flag measured by the script of that name a [`ScriptHost`] bundles.
    Bundled,
}

/// A rule over one of the built-in metrics or flags. A bundled flag is measured by a script
/// shipped with the host, so only [`BuiltinRule::resolve`] makes it a rule a scan can run.
#[derive(Clone, Copy)]
pub struct BuiltinRule {
    name: &'static str,
    measure: BuiltinMeasure,
}

impl BuiltinRule {
    /// This rule with its band replaced, when it is a scalar; a flag carries no band and
    /// comes back unchanged. Everything else, its unit scope included, is kept.
    #[must_use]
    pub fn with_band(self, band: (usize, usize)) -> Self {
        match self.measure {
            BuiltinMeasure::Scalar { scope, value, .. } => Self {
                measure: BuiltinMeasure::Scalar { band, scope, value },
                ..self
            },
            BuiltinMeasure::Flag(_) | BuiltinMeasure::Bundled => self,
        }
    }

    /// The rule a scan runs for this one: itself, or for a bundled flag the rule `host`
    /// loads from the script it bundles. A bundled flag with no host is an error, since
    /// dropping it would report a clean scan for a rule that never ran.
    pub fn resolve(self, host: Option<&dyn ScriptHost>) -> Result<Arc<dyn Rule>, RuleError> {
        match self.measure {
            BuiltinMeasure::Bundled => match host {
                Some(host) => host.bundled(self.name, self.kind()),
                None => Err(RuleError::Unhosted {
                    rule: self.name.to_owned(),
                }),
            },
            _ => Ok(Arc::new(self)),
        }
    }
}

impl std::fmt::Debug for BuiltinRule {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BuiltinRule")
            .field("name", &self.name)
            .field("kind", &self.kind())
            .field("scope", &self.scope())
            .finish_non_exhaustive()
    }
}

impl Rule for BuiltinRule {
    fn name(&self) -> &str {
        self.name
    }

    fn kind(&self) -> RuleKind {
        match self.measure {
            BuiltinMeasure::Scalar { band, .. } => RuleKind::Scalar { band },
            BuiltinMeasure::Flag(_) | BuiltinMeasure::Bundled => RuleKind::Flag {
                severity: Band::High,
            },
        }
    }

    fn scope(&self) -> UnitScope {
        match self.measure {
            BuiltinMeasure::Scalar { scope, .. } => scope,
            BuiltinMeasure::Flag(_) | BuiltinMeasure::Bundled => UnitScope::Any,
        }
    }

    fn measure(&self, cx: &RuleCx<'_>) -> Result<Measure, RuleError> {
        Ok(match self.measure {
            BuiltinMeasure::Scalar { scope, value, .. } => Measure::Units(
                cx.view()
                    .units()
                    .iter()
                    .enumerate()
                    .map(|(i, u)| {
                        if scope_applies(scope, cx.view(), u) {
                            value(cx, i)
                        } else {
                            0
                        }
                    })
                    .collect(),
            ),
            BuiltinMeasure::Flag(hits) => Measure::Hits(hits(cx.view())),
            BuiltinMeasure::Bundled => {
                return Err(RuleError::Unhosted {
                    rule: self.name.to_owned(),
                });
            }
        })
    }
}

const fn scalar(
    name: &'static str,
    band: (usize, usize),
    scope: UnitScope,
    value: UnitValue,
) -> BuiltinRule {
    BuiltinRule {
        name,
        measure: BuiltinMeasure::Scalar { band, scope, value },
    }
}

const fn flag(name: &'static str, hits: FlagHits) -> BuiltinRule {
    BuiltinRule {
        name,
        measure: BuiltinMeasure::Flag(hits),
    }
}

const fn bundled(name: &'static str) -> BuiltinRule {
    BuiltinRule {
        name,
        measure: BuiltinMeasure::Bundled,
    }
}

/// Adapts a per-unit metric to the per-file context.
macro_rules! per_unit {
    ($metric:path) => {{
        fn value(cx: &RuleCx<'_>, i: usize) -> usize {
            $metric(cx.view(), &cx.view().units()[i])
        }
        value
    }};
}

fn length_value(cx: &RuleCx<'_>, i: usize) -> usize {
    function_length(cx.view(), &cx.view().units()[i])
}

fn fan_out_value(cx: &RuleCx<'_>, i: usize) -> usize {
    cx.callees()[i].len()
}

/// The default rule set, in report order. Scalar bands are fixed `(warn, high)` targets
/// drawn from common complexity guidance, so a uniformly weak codebase has a standard to
/// improve toward rather than only its own median.
pub static BUILTIN_RULES: [BuiltinRule; 15] = [
    scalar(
        "cyclomatic",
        (11, 21),
        UnitScope::Any,
        per_unit!(cyclomatic),
    ),
    scalar(
        "cognitive_complexity",
        (15, 25),
        UnitScope::Any,
        per_unit!(cognitive_complexity),
    ),
    scalar(
        "function_length",
        (50, 100),
        UnitScope::Callable,
        length_value,
    ),
    scalar(
        "nesting_depth",
        (4, 6),
        UnitScope::Any,
        per_unit!(nesting_depth),
    ),
    scalar(
        "parameter_count",
        (5, 8),
        UnitScope::Callable,
        per_unit!(parameter_count),
    ),
    scalar(
        "boolean_complexity",
        (4, 6),
        UnitScope::Any,
        per_unit!(boolean_complexity),
    ),
    bundled("identical_operands"),
    bundled("duplicate_branches"),
    bundled("empty_body"),
    bundled("empty_catch"),
    bundled("stub_marker"),
    bundled("return_in_finally"),
    bundled("unused_parameter"),
    bundled("unused_local"),
    flag("broad_catch", broad_catches),
];

/// Rules a caller opts into. `return_count`, `npath` and `local_count` want per-project
/// band tuning; `trivial_wrapper` has a higher false-positive rate; `shadowed_variable`
/// reads name collisions some idioms make routine; and `fan_out` cannot separate a smell
/// from a legitimate orchestrator by any fixed band.
pub static OPTIONAL_RULES: [BuiltinRule; 7] = [
    scalar(
        "return_count",
        (4, 8),
        UnitScope::Callable,
        per_unit!(return_count),
    ),
    bundled("trivial_wrapper"),
    bundled("unreachable_after_jump"),
    scalar("npath", (200, 1000), UnitScope::Any, per_unit!(npath)),
    scalar(
        "local_count",
        (10, 15),
        UnitScope::Callable,
        per_unit!(local_count),
    ),
    bundled("shadowed_variable"),
    scalar("fan_out", (12, 20), UnitScope::Any, fan_out_value),
];

/// [`BUILTIN_RULES`] as a rule set, the bundled flags loaded through `host`.
pub fn builtin_rules(host: &dyn ScriptHost) -> Result<RuleSet, RuleError> {
    BUILTIN_RULES
        .iter()
        .map(|r| r.resolve(Some(host)))
        .collect()
}

/// The metric names corpus passes emit, which no [`Rule`] carries. Each pass names its
/// metric through these constants, so the set a directive is validated against derives from
/// the declaration the emit sites read.
pub mod relational {
    pub const DUPLICATE: &str = "duplicate";
    pub const NEAR_DUPLICATE: &str = "near_duplicate";
    pub const LIBRARY_DUPLICATE: &str = "library_duplicate";
    pub const LIBRARY_NEAR_DUPLICATE: &str = "library_near_duplicate";
    pub const UNNATURAL: &str = "unnatural";
    pub const LOW_COHESION: &str = "low_cohesion";
    pub const SCATTERED: &str = "scattered";
    pub const SPLIT_AUDIENCE: &str = "split_audience";
    pub const MISPLACED: &str = "misplaced";
    pub const DISTANT_DEFINITION: &str = "distant_definition";
    pub const UNREFERENCED: &str = "unreferenced";
    pub const REIMPLEMENTATION: &str = "reimplementation";
    pub const BACK_EDGE: &str = "back_edge";
    pub const DEPENDENCY_CYCLE: &str = "dependency_cycle";
    pub const HUB: &str = "hub";
    pub const INCOHERENT_PACKAGE: &str = "incoherent_package";
    pub const DIVISIBLE_PACKAGE: &str = "divisible_package";
}

/// Every name in [`relational`].
pub const RELATIONAL_METRICS: [&str; 17] = [
    relational::DUPLICATE,
    relational::NEAR_DUPLICATE,
    relational::LIBRARY_DUPLICATE,
    relational::LIBRARY_NEAR_DUPLICATE,
    relational::UNNATURAL,
    relational::LOW_COHESION,
    relational::SCATTERED,
    relational::SPLIT_AUDIENCE,
    relational::MISPLACED,
    relational::DISTANT_DEFINITION,
    relational::UNREFERENCED,
    relational::REIMPLEMENTATION,
    relational::BACK_EDGE,
    relational::DEPENDENCY_CYCLE,
    relational::HUB,
    relational::INCOHERENT_PACKAGE,
    relational::DIVISIBLE_PACKAGE,
];

/// The metric names a directive may name: the active rules, then the relational metrics.
pub fn metric_names(rules: &[Arc<dyn Rule>]) -> Vec<&str> {
    rules
        .iter()
        .map(|r| r.name())
        .chain(RELATIONAL_METRICS)
        .collect()
}

/// Why a rule's reading of a file cannot be used.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum RuleError {
    #[error("rule `{rule}` measured {got} where its kind needs {expected}")]
    Shape {
        rule: String,
        expected: String,
        got: String,
    },
    /// A scripted rule's script failed or returned something its kind cannot read.
    #[error("rule `{rule}` (script {}): {message}", script.display())]
    Script {
        rule: String,
        script: PathBuf,
        message: String,
    },
    /// A scripted corpus pass's script failed or returned readings its shape cannot take.
    #[error("corpus pass `{pass}` (script {}): {message}", script.display())]
    Pass {
        pass: String,
        script: PathBuf,
        message: String,
    },
    /// A built-in rule is measured by a script its host bundles, and the scan had no host.
    #[error(
        "rule `{rule}` is measured by a script bundled with deadhead, and this scan was given no script host to run it"
    )]
    Unhosted { rule: String },
    /// A scripted query predicate's script failed to load, or failed or answered something
    /// other than a boolean for a match. `predicate` is the name a query calls, `?` and all.
    #[error("predicate `#{predicate}` (script {}): {message}", script.display())]
    Predicate {
        predicate: String,
        script: PathBuf,
        message: String,
    },
}

impl RuleError {
    /// Scripted rule `spec`'s failure.
    // deadhead-ignore: duplicate -- one constructor per script variant; the fields match by design
    pub fn script(spec: &ScriptSpec, message: String) -> Self {
        Self::Script {
            rule: spec.name.clone(),
            script: spec.path.clone(),
            message,
        }
    }

    /// Scripted corpus pass `spec`'s failure.
    // deadhead-ignore: duplicate -- one constructor per script variant; the fields match by design
    pub fn pass(spec: &ScriptSpec, message: String) -> Self {
        Self::Pass {
            pass: spec.name.clone(),
            script: spec.path.clone(),
            message,
        }
    }

    /// Scripted query predicate `spec`'s failure.
    pub fn predicate(spec: &ScriptSpec, message: String) -> Self {
        Self::Predicate {
            predicate: spec.predicate_name(),
            script: spec.path.clone(),
            message,
        }
    }
}

/// Every active rule's reading of one file, indexed as the rule set it was measured with.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileMeasures(Vec<Measure>);

impl Index<usize> for FileMeasures {
    type Output = Measure;

    fn index(&self, i: usize) -> &Measure {
        &self.0[i]
    }
}

impl FileMeasures {
    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

/// Measures every rule over one file. A reading that does not fit its rule's kind, hits
/// from a scalar or a value count other than the file's unit count, is an error here, so
/// nothing downstream has to tolerate it.
pub fn measure_file(
    view: &FileView<'_>,
    rules: &[Arc<dyn Rule>],
) -> Result<FileMeasures, RuleError> {
    let cx = RuleCx::new(*view);
    let units = view.units().len();
    rules
        .iter()
        .map(|rule| {
            let measure = rule.measure(&cx)?;
            let fits = match (&measure, rule.kind()) {
                (Measure::Units(values), RuleKind::Scalar { .. }) => values.len() == units,
                (Measure::Hits(_), RuleKind::Flag { .. }) => true,
                _ => false,
            };
            if fits {
                Ok(measure)
            } else {
                Err(RuleError::Shape {
                    rule: rule.name().to_owned(),
                    expected: match rule.kind() {
                        RuleKind::Scalar { .. } => format!("one value for each of {units} units"),
                        RuleKind::Flag { .. } => "hits".to_owned(),
                    },
                    got: match &measure {
                        Measure::Units(values) => format!("{} unit values", values.len()),
                        Measure::Hits(hits) => format!("{} hits", hits.len()),
                    },
                })
            }
        })
        .collect::<Result<_, _>>()
        .map(FileMeasures)
}
