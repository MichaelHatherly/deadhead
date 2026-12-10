//! Everything deadhead asks of a git repository, read through libgit2. Nothing shells out,
//! so `--base` and `--since` work where the `git` binary does not.

mod checkout;
mod ranges;

use std::path::{Path, PathBuf};

use deadhead_core::{BaseCorpus, ChangedRanges, IgnoredPaths, Repository, RepositoryError};

/// A git working tree, found from any path inside it. Each call opens the repository
/// afresh, so an edit to the index or refs between calls is always seen.
#[derive(Clone, Debug)]
pub struct GitRepository {
    root: PathBuf,
}

impl GitRepository {
    /// The repository containing `path`, searched for upward from `path` itself when it is
    /// a directory and from its parent otherwise, as `git rev-parse --show-toplevel` does.
    /// A bare file name's parent is the empty path, which is the working directory.
    pub fn discover(path: &Path) -> Result<Self, RepositoryError> {
        let dir = match path.parent() {
            _ if path.is_dir() => path,
            Some(parent) if parent.as_os_str().is_empty() => Path::new("."),
            parent => parent.unwrap_or(path),
        };
        let not_a_repo = || RepositoryError::NotARepository(path.to_owned());
        let repo = git2::Repository::discover(dir).map_err(|_| not_a_repo())?;
        let workdir = repo.workdir().ok_or_else(not_a_repo)?;
        // libgit2 reports the path as opened; resolving it makes relative paths keyed
        // against it agree with ones keyed against a canonicalised scan root.
        let root = dunce::canonicalize(workdir)?;
        Ok(Self { root })
    }

    fn open(&self) -> Result<git2::Repository, RepositoryError> {
        git2::Repository::open(&self.root).map_err(backend)
    }
}

impl Repository for GitRepository {
    fn toplevel(&self) -> &Path {
        &self.root
    }

    fn changed_ranges(&self, base: &str) -> Result<ChangedRanges, RepositoryError> {
        let repo = self.open()?;
        let tree = base_tree(&repo, base, "base")?;
        ranges::changed_ranges(&repo, &tree)
    }

    fn base_corpus(
        &self,
        rev: &str,
        paths: &[PathBuf],
        keyword: &str,
    ) -> Result<BaseCorpus, RepositoryError> {
        let repo = self.open()?;
        let tree = base_tree(&repo, rev, keyword)?;
        checkout::base_corpus(&repo, &tree, &self.root, paths)
    }

    fn ignored_paths(&self) -> Result<Box<dyn IgnoredPaths + '_>, RepositoryError> {
        let repo = self.open()?;
        let index = repo.index().map_err(backend)?;
        Ok(Box::new(Ignored {
            repo,
            index,
            root: &self.root,
        }))
    }
}

/// A repository's ignore rules and index, opened once for a walk over its working tree at
/// `root`.
struct Ignored<'r> {
    repo: git2::Repository,
    index: git2::Index,
    root: &'r Path,
}

impl IgnoredPaths for Ignored<'_> {
    fn is_ignored(&self, path: &Path, is_dir: bool) -> bool {
        let Ok(rel) = path.strip_prefix(self.root) else {
            return false;
        };
        let rel: Vec<_> = rel
            .components()
            .map(|c| c.as_os_str().to_string_lossy())
            .collect();
        let rel = rel.join("/");
        // A trailing slash is how libgit2 is told the path names a directory.
        let asked = if is_dir {
            format!("{rel}/")
        } else {
            rel.clone()
        };
        if !self.repo.is_path_ignored(&asked).unwrap_or(false) {
            return false;
        }
        let tracked = if is_dir {
            self.index.find_prefix(&asked).is_ok()
        } else {
            self.index.get_path(Path::new(&rel), 0).is_some()
        };
        !tracked
    }
}

/// The tree `rev` names, or an error naming the caller's `keyword`. The ref is checked
/// before anything is read, since a broken ref must not degrade into an empty base.
fn base_tree<'r>(
    repo: &'r git2::Repository,
    rev: &str,
    keyword: &str,
) -> Result<git2::Tree<'r>, RepositoryError> {
    repo.revparse_single(&format!("{rev}^{{commit}}"))
        .and_then(|commit| commit.peel_to_tree())
        .map_err(|_| RepositoryError::UnknownRef {
            keyword: keyword.to_owned(),
            rev: rev.to_owned(),
        })
}

fn backend(err: git2::Error) -> RepositoryError {
    RepositoryError::Backend(Box::new(err))
}
