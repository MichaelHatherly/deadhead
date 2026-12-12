//! The inputs the benches read, each overridable from the environment.

use std::path::{Path, PathBuf};

use crate::fixtures::corpus_dir;

/// `DEADHEAD_BENCH_DIR`, else the fixture corpus.
pub fn fixture_corpus() -> PathBuf {
    env_path_or("DEADHEAD_BENCH_DIR", corpus_dir())
}

/// `DEADHEAD_BENCH_CORPUS`, else deadhead-core's own source.
pub fn rust_corpus() -> PathBuf {
    env_path_or(
        "DEADHEAD_BENCH_CORPUS",
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../deadhead-core/src"),
    )
}

fn env_path_or(var: &str, default: PathBuf) -> PathBuf {
    std::env::var_os(var).map_or(default, PathBuf::from)
}
