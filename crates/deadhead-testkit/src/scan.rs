//! Scans and rules set up as deadhead runs them, for tests that read their output.

use std::path::Path;

use deadhead_core::{
    AnalyzeRequest, Band, Config, ConfigChoice, FileView, Measure, NodeId, RuleCx, RuleKind,
    ScriptHost,
};
use deadhead_lua::LuaHost;

/// A request over `roots` under the built-in defaults and bundled scripts, reading no
/// config file.
pub fn request(roots: &[&Path]) -> AnalyzeRequest<'static> {
    AnalyzeRequest {
        config: ConfigChoice::Given(Config::default()),
        ..AnalyzeRequest {
            scripts: Some(LuaHost::builtin()),
            ..AnalyzeRequest::new(roots.iter().map(|r| r.to_path_buf()).collect())
        }
    }
}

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
