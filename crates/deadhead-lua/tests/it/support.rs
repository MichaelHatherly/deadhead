//! Helpers shared by the Lua tests.

use std::path::{Path, PathBuf};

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
