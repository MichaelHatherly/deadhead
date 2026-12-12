//! Helpers shared by the Lua tests.

use std::path::{Path, PathBuf};

use deadhead_core::{RuleKind, ScriptSpec, ScriptStage, UnitScope};

/// A sample of deadhead-core's own source: `lib.rs`, whose re-exports reach every module, and
/// fifteen small modules that reference one another, so a corpus of real Rust has
/// cross-file edges, units and measures without digesting all of `src`.
const CORE_SAMPLE: [&str; 16] = [
    "lib.rs",
    "cohesion.rs",
    "community.rs",
    "corpus.rs",
    "diff.rs",
    "distant_definition.rs",
    "fragments.rs",
    "hub.rs",
    "ignore.rs",
    "incoherent_package.rs",
    "profile.rs",
    "scattered.rs",
    "split_audience.rs",
    "suppress.rs",
    "union_find.rs",
    "units.rs",
];

/// The paths of [`CORE_SAMPLE`], sorted.
pub fn core_sample() -> Vec<PathBuf> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../deadhead-core/src");
    let mut paths: Vec<PathBuf> = CORE_SAMPLE.iter().map(|name| dir.join(name)).collect();
    paths.sort();
    paths
}

/// The script `source`, declared in `.deadhead.toml` as `name` at `lint/<name>.lua`, of
/// `kind`, run at `stage` over every unit.
pub fn spec(name: &str, kind: RuleKind, stage: ScriptStage, source: &str) -> ScriptSpec {
    ScriptSpec {
        name: name.to_owned(),
        kind,
        scope: UnitScope::Any,
        stage,
        path: PathBuf::from(format!("lint/{name}.lua")),
        hash: blake3::hash(source.as_bytes()),
        source: source.into(),
        description: None,
        origin: PathBuf::from(".deadhead.toml"),
    }
}

pub fn assert_contains(text: &str, parts: &[&str]) {
    for part in parts {
        assert!(text.contains(part), "{part:?} missing from {text}");
    }
}
