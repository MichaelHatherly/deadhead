//! A user flag rule the rule and finding tests register beside the built-in ones.

use deadhead_core::{Band, ConceptName, Measure, Rule, RuleCx, RuleError, RuleKind, UnitScope};

/// A user flag rule at the given severity: every comment holding `BUG`.
pub struct BugMarker(pub Band);

impl Rule for BugMarker {
    fn name(&self) -> &'static str {
        "bug_marker"
    }

    fn kind(&self) -> RuleKind {
        RuleKind::Flag { severity: self.0 }
    }

    fn scope(&self) -> UnitScope {
        UnitScope::Any
    }

    fn measure(&self, cx: &RuleCx<'_>) -> Result<Measure, RuleError> {
        let view = cx.view();
        Ok(Measure::Hits(
            view.index[ConceptName::Comment]
                .nodes()
                .iter()
                .copied()
                .filter(|&n| view.flat.text(n, view.source).contains("BUG"))
                .collect(),
        ))
    }
}
