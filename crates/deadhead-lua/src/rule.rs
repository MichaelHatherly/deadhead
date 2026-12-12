//! Rules a project declares as scripts. A script returns a module table whose `measure`
//! reads one file's tree: a scalar returns one non-negative integer per unit, in
//! `tree:unit_count()` order, and a flag returns the node ids it fires at.

use std::sync::{Arc, LazyLock};

use deadhead_core::{
    FileView, Hosted, Measure, NodeId, Predicate, Rule, RuleCx, RuleError, RuleKind, ScriptHost,
    ScriptPass, ScriptSpec, UnitScope,
};

use crate::bundled::bundled_rule;
use crate::runtime::{load_checked, modules_hash};
use crate::trust::{Trust, Verdict};
use crate::{FileRun, LuaError, LuaPass, LuaPredicate, Script, call_in_run};

/// The script function a rule calls.
const MEASURE: &str = "measure";

/// What a digest measured by the script hashing to `script` read: the script and the
/// modules bundled with this build that it may require.
// deadhead-ignore: low_cohesion -- LuaRule and the LuaHost that builds it; the host only forwards
fn script_key(script: blake3::Hash) -> blake3::Hash {
    let mut h = blake3::Hasher::new();
    h.update(script.as_bytes());
    h.update(modules_hash().as_bytes());
    h.finalize()
}

/// A rule measured by its declared script.
#[derive(Debug)]
pub struct LuaRule {
    spec: ScriptSpec,
    script: Script,
}

impl LuaRule {
    /// The rule `spec` declares, its script run once on this thread, so a script that does
    /// not compile, targets another tree layout or defines no `measure` fails here rather
    /// than at the first file.
    // deadhead-ignore: duplicate -- one constructor per script kind; the shared work is load_checked
    pub fn load(spec: &ScriptSpec) -> Result<Self, RuleError> {
        Ok(Self {
            script: load_checked(spec, MEASURE, RuleError::script)?,
            spec: spec.clone(),
        })
    }

    /// One value per unit, a unit the rule's scope leaves out read as 0 as a built-in's is.
    fn unit_values(&self, view: &FileView<'_>, values: &[f64]) -> Result<Measure, RuleError> {
        let units = view.units();
        if values.len() != units.len() {
            return Err(RuleError::script(
                &self.spec,
                format!(
                    "`measure` returned {} values for {} units",
                    values.len(),
                    units.len()
                ),
            ));
        }
        units
            .iter()
            .zip(values)
            .enumerate()
            .map(|(i, (unit, &v))| {
                let value = whole(v, usize::MAX).ok_or_else(|| {
                    RuleError::script(
                        &self.spec,
                        format!("`measure` returned {v} for unit {i}, not a non-negative integer"),
                    )
                })?;
                let applies = self.spec.scope == UnitScope::Any || view.is_callable(unit);
                Ok(if applies { value } else { 0 })
            })
            .collect::<Result<_, _>>()
            .map(Measure::Units)
    }

    fn hits(&self, view: &FileView<'_>, ids: &[f64]) -> Result<Measure, RuleError> {
        let count = view.flat.node_count();
        ids.iter()
            .map(|&id| {
                whole(id, count - 1)
                    .and_then(|n| u32::try_from(n).ok())
                    .map(NodeId::new)
                    .ok_or_else(|| {
                        RuleError::script(
                            &self.spec,
                            format!(
                                "`measure` returned {id}, not a node id of this {count}-node tree"
                            ),
                        )
                    })
            })
            .collect::<Result<_, _>>()
            .map(Measure::Hits)
    }
}

/// `v` as an integer in `[0, max]`, or `None` when it is fractional, negative, too large
/// or not a number.
pub(crate) fn whole(v: f64, max: usize) -> Option<usize> {
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "the round trip below rejects any value the cast changed"
    )]
    let n = v as usize;
    #[expect(
        clippy::cast_precision_loss,
        clippy::float_cmp,
        reason = "an exact round trip is the integer test"
    )]
    let exact = v >= 0.0 && n as f64 == v;
    (exact && n <= max).then_some(n)
}

impl Rule for LuaRule {
    fn name(&self) -> &str {
        &self.spec.name
    }

    fn kind(&self) -> RuleKind {
        self.spec.kind
    }

    fn scope(&self) -> UnitScope {
        self.spec.scope
    }

    fn script_hash(&self) -> Option<blake3::Hash> {
        Some(script_key(self.spec.hash))
    }

    fn measure(&self, cx: &RuleCx<'_>) -> Result<Measure, RuleError> {
        let view = cx.view();
        let values: Vec<f64> =
            call_in_run(&self.script, MEASURE, FileRun::in_run(view, cx.run()), ())
                .map_err(|e: LuaError| RuleError::script(&self.spec, e.to_string()))?;
        match self.spec.kind {
            RuleKind::Scalar { .. } => self.unit_values(view, &values),
            RuleKind::Flag { .. } => self.hits(view, &values),
        }
    }
}

/// Runs a config's scripted rules, corpus passes and query predicates in LuaJIT, and the
/// flags bundled with deadhead. A script `trust` does not allow is skipped before it is loaded,
/// so none of its code runs, not even the chunk's top level.
#[derive(Clone, Debug, Default)]
pub struct LuaHost {
    trust: Trust,
}

impl LuaHost {
    pub fn new(trust: Trust) -> Self {
        Self { trust }
    }

    /// A host trusting no script: it runs the flags bundled with deadhead and declines every
    /// script a config declares.
    pub fn builtin() -> &'static Self {
        static HOST: LazyLock<LuaHost> = LazyLock::new(LuaHost::default);
        &HOST
    }

    /// `load`'s result under the trust verdict for `spec`, never calling `load` for a
    /// script that may not run.
    fn hosted<T>(
        &self,
        spec: &ScriptSpec,
        load: impl FnOnce() -> Result<T, RuleError>,
    ) -> Result<Hosted<T>, RuleError> {
        Ok(match self.trust.check(spec) {
            Verdict::Trusted => Hosted::Run(load()?),
            Verdict::OptedIn(reason) => Hosted::OptedIn(load()?, reason),
            Verdict::Untrusted(reason) => Hosted::Skipped(reason),
        })
    }
}

impl ScriptHost for LuaHost {
    // deadhead-ignore: near_duplicate -- ScriptHost methods, one per script kind
    fn rule(&self, spec: &ScriptSpec) -> Result<Hosted<Arc<dyn Rule>>, RuleError> {
        self.hosted(spec, || Ok(Arc::new(LuaRule::load(spec)?) as Arc<dyn Rule>))
    }

    fn bundled(&self, name: &str, kind: RuleKind) -> Result<Arc<dyn Rule>, RuleError> {
        bundled_rule(name, kind)
    }

    // deadhead-ignore: duplicate, near_duplicate -- ScriptHost methods, one per script kind
    fn pass(&self, spec: &ScriptSpec) -> Result<Hosted<Arc<dyn ScriptPass>>, RuleError> {
        self.hosted(spec, || {
            Ok(Arc::new(LuaPass::load(spec)?) as Arc<dyn ScriptPass>)
        })
    }

    // deadhead-ignore: near_duplicate, duplicate -- ScriptHost methods, one per script kind
    fn predicate(&self, spec: &ScriptSpec) -> Result<Hosted<Arc<dyn Predicate>>, RuleError> {
        self.hosted(spec, || {
            Ok(Arc::new(LuaPredicate::load(spec)?) as Arc<dyn Predicate>)
        })
    }
}
