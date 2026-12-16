//! Diff-scoping vocabulary: the changed line ranges of a file, 1-based and inclusive, that
//! restrict a scan to what an edit touched, and the [`Repository`] that reads them from a
//! revision. Core never learns which version control system answers.

use std::collections::BTreeMap;
use std::ops::RangeInclusive;
use std::path::{Path, PathBuf};

use tempfile::TempDir;

/// The lines `start..=end` of one file, 1-based.
pub type LineRange = RangeInclusive<usize>;

/// The lines each file added or changed, sorted and disjoint, keyed by the file's
/// `/`-separated path relative to the repository toplevel. A file that added no line has
/// no entry.
pub type ChangedRanges = BTreeMap<String, Vec<LineRange>>;

/// Whether the lines `a..=b` overlap any of `ranges`.
pub fn intersects(ranges: &[LineRange], a: usize, b: usize) -> bool {
    ranges.iter().any(|r| a <= *r.end() && b >= *r.start())
}

/// Whether `line` falls in any of `ranges`.
pub fn in_ranges(ranges: &[LineRange], line: usize) -> bool {
    ranges.iter().any(|r| r.contains(&line))
}

/// `lines` merged into sorted, disjoint runs of consecutive line numbers.
pub fn coalesce_lines(lines: &[usize]) -> Vec<LineRange> {
    let mut sorted = lines.to_vec();
    sorted.sort_unstable();
    sorted.dedup();
    let mut ranges: Vec<LineRange> = Vec::new();
    for x in sorted {
        match ranges.last_mut() {
            Some(last) if *last.end() + 1 == x => *last = *last.start()..=x,
            _ => ranges.push(x..=x),
        }
    }
    ranges
}

/// A failure reading a repository.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum RepositoryError {
    /// A revision that resolves to no commit. `keyword` names the caller's own option, so
    /// the message points at what the user typed.
    #[error("`{keyword}` ref not found: {rev}")]
    UnknownRef { keyword: String, rev: String },
    #[error("no repository contains {}", .0.display())]
    NotARepository(PathBuf),
    #[error("{0}")]
    Io(#[from] std::io::Error),
    /// The version control backend failed for a reason of its own.
    #[error("{0}")]
    Backend(Box<dyn std::error::Error + Send + Sync>),
}

/// The scanned paths as they stood at a revision, materialised into a temporary
/// directory that lives as long as this value. `root` is the directory's resolved path,
/// and `paths` the subset of the requested paths that existed at the revision, each under
/// `root` at its repo-relative position, along with the files a working-tree file was
/// renamed from.
#[derive(Debug)]
pub struct BaseCorpus {
    _dir: TempDir,
    root: PathBuf,
    paths: Vec<PathBuf>,
    renames: BTreeMap<String, String>,
}

impl BaseCorpus {
    /// A corpus over `dir`, whose resolved path is `root`.
    pub fn new(dir: TempDir, root: PathBuf) -> Self {
        Self {
            _dir: dir,
            root,
            paths: Vec::new(),
            renames: BTreeMap::new(),
        }
    }

    /// The corpus with `paths`, each placed in the checkout by [`BaseCorpus::place`].
    #[must_use]
    pub fn with_paths(self, paths: Vec<PathBuf>) -> Self {
        Self { paths, ..self }
    }

    /// The corpus with `renames`, each file's repo-relative path at the revision mapped to
    /// its path in the working tree.
    #[must_use]
    pub fn with_renames(self, renames: BTreeMap<String, String>) -> Self {
        Self { renames, ..self }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn paths(&self) -> &[PathBuf] {
        &self.paths
    }

    /// Where `path`, a resolved path in the working tree whose top level is `toplevel`, sits
    /// in the checkout, or `None` outside `toplevel`.
    pub fn place(&self, path: &Path, toplevel: &Path) -> Option<PathBuf> {
        let rel = path.strip_prefix(toplevel).ok()?;
        Some(self.root.components().chain(rel.components()).collect())
    }

    /// Each file renamed since the revision, its repo-relative path then mapped to its
    /// path in the working tree.
    pub fn renames(&self) -> &BTreeMap<String, String> {
        &self.renames
    }
}

/// The paths a working tree's version control leaves out, as git's ignore rules read them.
pub trait IgnoredPaths {
    /// Whether `path`, a resolved path in the working tree, is ignored: a directory when
    /// `is_dir`, else a file. A path the index tracks, or a directory holding one, never is.
    fn is_ignored(&self, path: &Path, is_dir: bool) -> bool;
}

impl<F: Fn(&Path, bool) -> bool> IgnoredPaths for F {
    fn is_ignored(&self, path: &Path, is_dir: bool) -> bool {
        self(path, is_dir)
    }
}

/// Everything deadhead asks of a version-controlled working tree.
pub trait Repository: Send + Sync {
    /// The working tree's root, resolved. Every repo-relative path is keyed against it.
    fn toplevel(&self) -> &Path;

    /// The lines each file added or changed between `base` and the working tree, the
    /// question `git diff <base>` answers, with the index folded in and renames detected,
    /// and every line of each untracked file that is not ignored.
    fn changed_ranges(&self, base: &str) -> Result<ChangedRanges, RepositoryError>;

    /// `paths` as they stood at `rev`, written into a temporary directory. A path absent at
    /// `rev` is dropped. A file renamed since `rev` into one of `paths` is written at the
    /// path it had, and the corpus carries every rename. An unknown `rev` errors naming `keyword`, the option it came from,
    /// since a broken ref must not read as an empty base where everything is new.
    fn base_corpus(
        &self,
        rev: &str,
        paths: &[PathBuf],
        keyword: &str,
    ) -> Result<BaseCorpus, RepositoryError>;

    /// The working tree's ignore rules and index, read once for a walk.
    fn ignored_paths(&self) -> Result<Box<dyn IgnoredPaths + '_>, RepositoryError>;
}
