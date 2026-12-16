//! A revision's tree written into a temporary directory, restricted to the scanned paths.
//! Blobs are read straight from the object database, so no worktree is touched and no
//! index is mutated.

use std::fs;
use std::path::{Component, Path, PathBuf};

use deadhead_core::{BaseCorpus, RepositoryError};
use git2::{FileMode, ObjectType, TreeEntry, TreeWalkMode, TreeWalkResult};
use tempfile::TempDir;

use crate::{backend, ranges};

/// `paths` as they stood in `tree`, written under a fresh tempdir at their positions
/// relative to `root`. The corpus is scoped to `paths`, never the whole tree: a whole-tree
/// base would give the base a different corpus from the working tree's, shifting the
/// baseline and every graph built over it. A path absent from `tree`, or outside `root`,
/// is dropped. A file renamed since `tree` into one of `paths` is read at the path it had,
/// and the corpus carries the renames, so the base's findings in it can be matched.
pub(crate) fn base_corpus(
    repo: &git2::Repository,
    tree: &git2::Tree<'_>,
    root: &Path,
    paths: &[PathBuf],
) -> Result<BaseCorpus, RepositoryError> {
    let mut wanted = Vec::new();
    let mut rels = Vec::new();
    for path in paths {
        let path = dunce::canonicalize(path)?;
        if let Some(rel) = repo_relative(&path, root) {
            wanted.push(path);
            rels.push(rel);
        }
    }
    let renames = ranges::renames(&ranges::worktree_diff(repo, tree)?);
    let sources: Vec<String> = renames
        .iter()
        .filter(|(old, new)| {
            rels.iter().any(|r| under(new, r)) && !rels.iter().any(|r| under(old, r))
        })
        .map(|(old, _)| old.clone())
        .collect();
    wanted.extend(sources.iter().map(|old| root.join(old)));
    rels.extend(sources);
    let dir = TempDir::new()?;
    // macOS maps the temp directory through a symlink; resolve it so paths keyed against
    // the base root line up with the working tree's.
    let troot = dunce::canonicalize(dir.path())?;
    write_tree(repo, tree, &rels, &troot)?;
    let corpus = BaseCorpus::new(dir, troot).with_renames(renames);
    let tpaths = wanted
        .iter()
        .filter_map(|path| corpus.place(path, root))
        .filter(|p| p.exists())
        .collect();
    Ok(corpus.with_paths(tpaths))
}

/// `path` relative to `root`, `/`-separated as git names tree entries, with `.` for the
/// root itself.
fn repo_relative(path: &Path, root: &Path) -> Option<String> {
    let rel = path.strip_prefix(root).ok()?;
    let parts: Vec<_> = rel
        .components()
        .filter_map(|c| match c {
            Component::Normal(s) => Some(s.to_string_lossy()),
            _ => None,
        })
        .collect();
    Some(if parts.is_empty() {
        ".".to_owned()
    } else {
        parts.join("/")
    })
}

/// Whether `path` is `rel` itself or sits beneath it.
fn under(path: &str, rel: &str) -> bool {
    rel == "."
        || path == rel
        || path
            .strip_prefix(rel)
            .is_some_and(|rest| rest.starts_with('/'))
}

/// Writes every blob of `tree` lying under one of `rels` into `dest`, and every project
/// config and `.gitattributes` in a directory above one: a TypeScript or JavaScript config
/// there decides how the scanned files' imports resolve, and a `.gitattributes` which of
/// them a walk from a root above leaves out as generated or vendored. A subtree that cannot
/// hold a wanted path is skipped rather than walked, so scoping a scan to one folder does
/// not read every blob in the repository.
fn write_tree(
    repo: &git2::Repository,
    tree: &git2::Tree<'_>,
    rels: &[String],
    dest: &Path,
) -> Result<(), RepositoryError> {
    let mut failure = None;
    let walked = tree.walk(TreeWalkMode::PreOrder, |dir, entry| {
        let path = format!("{dir}{}", String::from_utf8_lossy(entry.name_bytes()));
        if entry.kind() == Some(ObjectType::Tree) {
            return if may_hold_wanted(&path, rels) {
                TreeWalkResult::Ok
            } else {
                TreeWalkResult::Skip
            };
        }
        if !is_wanted_blob(dir, &path, rels) {
            return TreeWalkResult::Ok;
        }
        match write_entry(repo, entry, &dest.join(&path)) {
            Ok(()) => TreeWalkResult::Ok,
            Err(err) => {
                failure = Some(err);
                TreeWalkResult::Abort
            }
        }
    });
    match failure {
        Some(err) => Err(err),
        None => walked.map_err(backend),
    }
}

/// Whether the subtree at `path` lies under one of `rels` or holds one of them.
fn may_hold_wanted(path: &str, rels: &[String]) -> bool {
    rels.iter().any(|r| under(path, r) || under(r, path))
}

/// Whether the blob at `path`, in the directory `dir`, lies under one of `rels`, or is a
/// project config or `.gitattributes` in a directory above one.
fn is_wanted_blob(dir: &str, path: &str, rels: &[String]) -> bool {
    let parent = dir.strip_suffix('/').unwrap_or(".");
    let config = is_project_config(path) || path.rsplit('/').next() == Some(".gitattributes");
    let config_above = config && rels.iter().any(|r| under(r, parent));
    config_above || rels.iter().any(|r| under(path, r))
}

/// Whether `path` names a TypeScript or JavaScript project config, `tsconfig.json` and
/// the `tsconfig.*.json` files such a config extends, or their `jsconfig` forms.
fn is_project_config(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path);
    let json = Path::new(name)
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("json"));
    json && (name.starts_with("tsconfig") || name.starts_with("jsconfig"))
}

/// One tree entry written to `dest`. A symlink's blob is its target, so it is recreated
/// as a link. A commit entry is a submodule, whose content lives in another repository
/// and is not part of this corpus.
fn write_entry(
    repo: &git2::Repository,
    entry: &TreeEntry<'_>,
    dest: &Path,
) -> Result<(), RepositoryError> {
    let mode = entry.filemode();
    if mode == i32::from(FileMode::Commit) {
        return Ok(());
    }
    let blob = repo.find_blob(entry.id()).map_err(backend)?;
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent)?;
    }
    if mode == i32::from(FileMode::Link) {
        write_link(blob.content(), dest)?;
    } else {
        fs::write(dest, blob.content())?;
        if mode == i32::from(FileMode::BlobExecutable) {
            make_executable(dest)?;
        }
    }
    Ok(())
}

#[cfg(unix)]
fn write_link(target: &[u8], dest: &Path) -> std::io::Result<()> {
    use std::os::unix::ffi::OsStrExt;
    std::os::unix::fs::symlink(std::ffi::OsStr::from_bytes(target), dest)
}

/// Where links need privileges, the link is written as the file git checks out when
/// `core.symlinks` is off: one holding its target.
#[cfg(not(unix))]
fn write_link(target: &[u8], dest: &Path) -> std::io::Result<()> {
    fs::write(dest, target)
}

#[cfg(unix)]
fn make_executable(dest: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(dest, fs::Permissions::from_mode(0o755))
}

#[cfg(not(unix))]
#[allow(
    clippy::unnecessary_wraps,
    reason = "matches the unix `make_executable`, which can fail"
)]
fn make_executable(_dest: &Path) -> std::io::Result<()> {
    Ok(())
}
