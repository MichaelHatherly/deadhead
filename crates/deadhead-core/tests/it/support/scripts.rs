//! The script records a scan lists beside its findings, and the host answers and predicate
//! the script tests share.

use std::path::PathBuf;
use std::sync::Arc;

use deadhead_core::{MatchTest, OptedInScript, Predicate, PredicateArg, ScriptSpec, SkippedScript};

/// The script rule `rule` at `script`, which its host declined for `reason`.
// deadhead-ignore: duplicate -- SkippedScript and OptedInScript hold the same three fields
pub fn skipped(rule: &str, script: &str, reason: &str) -> SkippedScript {
    SkippedScript {
        rule: rule.to_owned(),
        script: PathBuf::from(script),
        reason: reason.to_owned(),
    }
}

/// The script rule `rule` at `script`, run only under the run-wide opt-in `reason`.
// deadhead-ignore: duplicate -- SkippedScript and OptedInScript hold the same three fields
pub fn opted_in(rule: &str, script: &str, reason: &str) -> OptedInScript {
    OptedInScript {
        rule: rule.to_owned(),
        script: PathBuf::from(script),
        reason: reason.to_owned(),
    }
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
