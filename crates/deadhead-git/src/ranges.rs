//! A revision's tree diffed against the working tree, read as the new-side lines each
//! file added.

use std::collections::BTreeMap;

use deadhead_core::{ChangedRanges, RepositoryError, coalesce_lines};
use git2::{Delta, Diff, DiffFile, DiffFindOptions, DiffOptions, Patch};

use crate::backend;

/// The lines each file added between `tree` and the working tree, read off
/// [`worktree_diff`]. A file adding no line, a pure deletion or a binary change with no
/// hunks, gets no entry.
pub(crate) fn changed_ranges(
    repo: &git2::Repository,
    tree: &git2::Tree<'_>,
) -> Result<ChangedRanges, RepositoryError> {
    let diff = worktree_diff(repo, tree)?;
    let mut out = ChangedRanges::new();
    for i in 0..diff.deltas().len() {
        let Some(patch) = Patch::from_diff(&diff, i).map_err(backend)? else {
            continue;
        };
        let added = added_lines(&patch)?;
        if added.is_empty() {
            continue;
        }
        if let Some(rel) = patch.delta().new_file().path_bytes() {
            let rel = String::from_utf8_lossy(rel).into_owned();
            out.insert(rel, coalesce_lines(&added));
        }
    }
    Ok(out)
}

/// `tree` diffed against the working tree with the index folded in, as `git diff <rev>`
/// reads it, so a staged file is in scope. An untracked file that is not ignored is in scope
/// too, every line of it, where `git diff` leaves it out: an agent's new file is the
/// commonest change there is. Renames are paired first, as `git diff` does by default, so a
/// moved file contributes only the lines its move changed; an untracked file pairs too, so a
/// move made without `git add` reads as the move it is.
pub(crate) fn worktree_diff<'r>(
    repo: &'r git2::Repository,
    tree: &git2::Tree<'_>,
) -> Result<Diff<'r>, RepositoryError> {
    let mut opts = DiffOptions::new();
    opts.include_untracked(true)
        .recurse_untracked_dirs(true)
        .show_untracked_content(true);
    let mut diff = repo
        .diff_tree_to_workdir_with_index(Some(tree), Some(&mut opts))
        .map_err(backend)?;
    diff.find_similar(Some(
        DiffFindOptions::new().renames(true).for_untracked(true),
    ))
    .map_err(backend)?;
    Ok(diff)
}

/// Each renamed file's path in the tree `diff` started from, mapped to its path in the
/// working tree.
pub(crate) fn renames(diff: &Diff<'_>) -> BTreeMap<String, String> {
    let path = |f: DiffFile<'_>| {
        f.path_bytes()
            .map(|p| String::from_utf8_lossy(p).into_owned())
    };
    diff.deltas()
        .filter(|d| d.status() == Delta::Renamed)
        .filter_map(|d| Some((path(d.old_file())?, path(d.new_file())?)))
        .collect()
}

/// The new-side line numbers `patch` adds.
fn added_lines(patch: &Patch<'_>) -> Result<Vec<usize>, RepositoryError> {
    let mut added = Vec::new();
    for hunk in 0..patch.num_hunks() {
        let lines = patch.num_lines_in_hunk(hunk).map_err(backend)?;
        for l in 0..lines {
            let line = patch.line_in_hunk(hunk, l).map_err(backend)?;
            if line.origin() == '+'
                && let Some(n) = line.new_lineno()
            {
                added.push(n as usize);
            }
        }
    }
    Ok(added)
}
