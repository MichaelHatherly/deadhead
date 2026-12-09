//! Throwaway repositories built with libgit2, so the suite runs where no `git` is installed.

#![allow(dead_code, reason = "each test binary uses a different part")]

use std::fs;
use std::path::{Path, PathBuf};

use git2::{IndexAddOption, Oid, Signature};
use tempfile::TempDir;

/// A fresh repository with an empty `src/`, returning the guard and both paths.
pub fn gitrepo() -> (TempDir, PathBuf, PathBuf) {
    let dir = TempDir::new().unwrap();
    git2::Repository::init(dir.path()).unwrap();
    let src = dir.path().join("src");
    fs::create_dir(&src).unwrap();
    let root = dir.path().to_owned();
    (dir, root, src)
}

/// Stages every change in the working tree, deletions included, and commits it.
pub fn commit_all(root: &Path, message: &str) -> Oid {
    let repo = git2::Repository::open(root).unwrap();
    let mut index = repo.index().unwrap();
    index.add_all(["*"], IndexAddOption::DEFAULT, None).unwrap();
    index.update_all(["*"], None).unwrap();
    index.write().unwrap();
    let tree = repo.find_tree(index.write_tree().unwrap()).unwrap();
    let sig = Signature::now("t", "t@example.com").unwrap();
    let parent = repo.head().ok().map(|h| h.peel_to_commit().unwrap());
    let parents: Vec<_> = parent.iter().collect();
    repo.commit(Some("HEAD"), &sig, &sig, message, &tree, &parents)
        .unwrap()
}
