//! A corpus pass's cluster function run over a digested corpus.

use deadhead_core::{Config, CorpusCx, FileDigest, Finding, Ranked, Reading};

/// A reading of `band` at the default 0.95 cut, read once `min_files` are scored.
pub fn reading(band: (usize, usize), min_files: usize) -> Reading {
    Reading {
        band,
        cut: 0.95,
        min_files,
    }
}

/// `cluster`'s findings over `files` under the default config and `reading`.
pub fn pass_findings(
    files: &[FileDigest],
    reading: &Reading,
    cluster: impl FnOnce(&CorpusCx<'_>, &Reading) -> Ranked,
) -> Vec<Finding> {
    let config = Config::default();
    cluster(&CorpusCx::new(files, &config, &[]), reading).findings
}
