//! The script records a scan lists beside its findings, and the host answers and predicate
//! the script tests share.

use std::path::PathBuf;
use std::sync::Arc;

use deadhead_core::{MatchTest, Predicate, PredicateArg, ScriptNote, ScriptNoteKind, ScriptSpec};

/// The script rule `rule` at `script`, listed for `reason`.
fn note(rule: &str, script: &str, reason: &str, kind: ScriptNoteKind) -> ScriptNote {
    ScriptNote {
        rule: rule.to_owned(),
        script: PathBuf::from(script),
        reason: reason.to_owned(),
        kind,
    }
}

/// The script rule `rule` at `script`, which its host declined for `reason`.
pub fn skipped(rule: &str, script: &str, reason: &str) -> ScriptNote {
    note(rule, script, reason, ScriptNoteKind::Skipped)
}

/// The script rule `rule` at `script`, run only under the run-wide opt-in `reason`.
pub fn opted_in(rule: &str, script: &str, reason: &str) -> ScriptNote {
    note(rule, script, reason, ScriptNoteKind::OptedIn)
}

/// `make` over a copy of `spec`, shared as a host hands out a script it runs.
pub fn shared<S>(spec: &ScriptSpec, make: fn(ScriptSpec) -> S) -> Arc<S> {
    Arc::new(make(spec.clone()))
}

/// A query predicate every match passes.
pub struct Holds;

impl Predicate for Holds {
    fn compile(&self, _: &[PredicateArg]) -> Result<MatchTest, String> {
        Ok(Box::new(|_| Ok(true)))
    }
}
