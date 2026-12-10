//! A diff scope for the corpus-pass tests: a repository stub whose working tree changed
//! the given lines against any base.
#![allow(dead_code, reason = "each test binary uses a different subset")]

use std::path::{Path, PathBuf};

use deadhead_core::{
    BaseCorpus, ChangedRanges, IgnoredPaths, LineRange, Repository, RepositoryError,
};

/// A repository rooted at `root` whose working tree changed exactly `ranges`, keyed by
/// root-relative path.
pub struct StubRepository {
    root: PathBuf,
    ranges: ChangedRanges,
}

impl StubRepository {
    pub fn new(root: &Path, ranges: &[(&str, LineRange)]) -> Self {
        let mut changed = ChangedRanges::new();
        for (path, lines) in ranges {
            changed
                .entry((*path).to_owned())
                .or_default()
                .push(lines.clone());
        }
        Self {
            root: root.to_owned(),
            ranges: changed,
        }
    }
}

impl Repository for StubRepository {
    fn toplevel(&self) -> &Path {
        &self.root
    }

    fn changed_ranges(&self, _base: &str) -> Result<ChangedRanges, RepositoryError> {
        Ok(self.ranges.clone())
    }

    fn base_corpus(&self, _: &str, _: &[PathBuf], _: &str) -> Result<BaseCorpus, RepositoryError> {
        unimplemented!("scoping never reads a base corpus")
    }

    fn ignored_paths(&self) -> Result<Box<dyn IgnoredPaths + '_>, RepositoryError> {
        Ok(Box::new(|_: &Path, _: bool| false))
    }
}
