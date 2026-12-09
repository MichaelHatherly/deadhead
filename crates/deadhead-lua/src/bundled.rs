//! The scripts built-in flags are measured by. They ship inside the binary, so they run
//! without a trust check, and they load and run through [`LuaRule`] as a project's scripts
//! do. A project cannot declare a script under a built-in rule's name: the config refuses
//! it, so a metric name means the same reading in every repository.

use std::path::PathBuf;
use std::sync::Arc;

use deadhead_core::{Rule, RuleError, RuleKind, ScriptSpec, ScriptStage, UnitScope};

use crate::LuaRule;

/// Each bundled script by the rule it measures.
const BUNDLED: [(&str, &str); 11] = [
    ("empty_catch", include_str!("../lua/flags/empty_catch.lua")),
    (
        "return_in_finally",
        include_str!("../lua/flags/return_in_finally.lua"),
    ),
    (
        "unreachable_after_jump",
        include_str!("../lua/flags/unreachable_after_jump.lua"),
    ),
    ("stub_marker", include_str!("../lua/flags/stub_marker.lua")),
    (
        "trivial_wrapper",
        include_str!("../lua/flags/trivial_wrapper.lua"),
    ),
    ("empty_body", include_str!("../lua/flags/empty_body.lua")),
    (
        "duplicate_branches",
        include_str!("../lua/flags/duplicate_branches.lua"),
    ),
    (
        "identical_operands",
        include_str!("../lua/flags/identical_operands.lua"),
    ),
    (
        "unused_local",
        include_str!("../lua/flags/unused_local.lua"),
    ),
    (
        "shadowed_variable",
        include_str!("../lua/flags/shadowed_variable.lua"),
    ),
    (
        "unused_parameter",
        include_str!("../lua/flags/unused_parameter.lua"),
    ),
];

/// The rule `name` as its bundled script measures it, reporting as `kind`.
pub(crate) fn bundled_rule(name: &str, kind: RuleKind) -> Result<Arc<dyn Rule>, RuleError> {
    let path = PathBuf::from(format!("deadhead/flags/{name}.lua"));
    let Some(&(_, source)) = BUNDLED.iter().find(|(n, _)| *n == name) else {
        return Err(RuleError::Script {
            rule: name.to_owned(),
            script: path,
            message: "no script of that name is bundled with this build".to_owned(),
        });
    };
    let spec = ScriptSpec {
        name: name.to_owned(),
        kind,
        scope: UnitScope::Any,
        stage: ScriptStage::File,
        path,
        hash: blake3::hash(source.as_bytes()),
        source: source.into(),
        origin: PathBuf::new(),
        description: None,
    };
    Ok(Arc::new(LuaRule::load(&spec)?))
}
