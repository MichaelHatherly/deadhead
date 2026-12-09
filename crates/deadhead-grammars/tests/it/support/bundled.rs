//! The flags deadhead bundles as Lua scripts, measured as a scan measures them.

use deadhead_core::{Band, FileView, Measure, NodeId, RuleCx, RuleKind, ScriptHost};
use deadhead_lua::LuaHost;

/// The nodes the flag bundled as the script `name` fires at.
pub fn bundled(name: &str, view: &FileView<'_>) -> Vec<NodeId> {
    let kind = RuleKind::Flag {
        severity: Band::High,
    };
    let rule = LuaHost::builtin().bundled(name, kind).unwrap();
    match rule.measure(&RuleCx::new(*view)).unwrap() {
        Measure::Hits(hits) => hits,
        Measure::Units(_) => panic!("{name} is a flag"),
    }
}
